//! GET /api/short — 파이썬 판 queries.short: 권역 · 시군별 단기예보 강수량 분포(오늘 · 내일 · 모레).

use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
};

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use chrono::{Duration, NaiveDateTime};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{
    AppState, clock, ported,
    py::round1,
    regions::{ORDER, SIGUN_XY, ZONES},
    setting,
};

/// 기상청 예상강수량 문구의 범위들
const RAIN_BINS: [(i64, i64); 11] = [
    (5, 10),
    (5, 20),
    (10, 40),
    (20, 60),
    (30, 80),
    (50, 100),
    (80, 150),
    (100, 200),
    (150, 300),
    (200, 400),
    (300, 500),
];
const DAYNAME: [&str; 3] = ["오늘", "내일", "모레"];

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        if !setting::origin_local(con)? {
            return Ok(None);
        }
        Ok(short(con, clock::now())?.map(|v| ported::json(&v)))
    })
    .await
}

/// 선형 보간 백분위 — vals 는 정렬돼 있어야 한다.
fn pct(vals: &[f64], p: f64) -> f64 {
    if vals.len() == 1 {
        return vals[0];
    }
    let k = (vals.len() - 1) as f64 * p;
    let lo = k as usize;
    let hi = (lo + 1).min(vals.len() - 1);
    vals[lo] + (vals[hi] - vals[lo]) * (k - lo as f64)
}

pub fn rain_phrase(lo: f64, hi: f64) -> String {
    if hi < 0.5 {
        return "없음".into();
    }
    if hi < 1.0 {
        return "1 미만".into();
    }
    if hi < 5.0 {
        return "5 미만".into();
    }
    let lo = lo.max(5.0);
    let last = RAIN_BINS[RAIN_BINS.len() - 1].1;
    if hi > last as f64 {
        return format!("{last} 이상");
    }
    // 다 담는 범위 가운데 가장 좁은 것 — 없으면 덜 담기는 양이 가장 작은 것(첫 최소)
    let key = |&(a, b): &(i64, i64)| {
        (
            (a as f64 - lo).max(0.0) + (hi - b as f64).max(0.0),
            (b - a) as f64,
            -a as f64,
        )
    };
    let mut best = RAIN_BINS[0];
    for bin in &RAIN_BINS[1..] {
        if key(bin).partial_cmp(&key(&best)) == Some(std::cmp::Ordering::Less) {
            best = *bin;
        }
    }
    format!("{}~{}", best.0, best.1)
}

fn dist(vals: &[Option<f64>]) -> Option<Map<String, Value>> {
    let mut v: Vec<f64> = vals.iter().flatten().copied().collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut m = Map::new();
    m.insert("n".into(), json!(v.len()));
    m.insert("min".into(), json!(round1(v[0])));
    for (k, p) in [
        ("p10", 0.1),
        ("p20", 0.2),
        ("p50", 0.5),
        ("p80", 0.8),
        ("p90", 0.9),
        ("p95", 0.95),
    ] {
        m.insert(k.into(), json!(round1(pct(&v, p))));
    }
    m.insert("max".into(), json!(round1(v[v.len() - 1])));
    Some(m)
}

/// 그날 — PCP 대상시각 H 는 (H-1)~H 시의 양이라 00시 값은 전날 몫이다. 읽을 수 없는 시각은 None.
fn day_of(tmef: &str) -> Option<String> {
    if tmef.len() != 10 || !tmef.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let t = NaiveDateTime::parse_from_str(&format!("{tmef}00"), "%Y%m%d%H%M").ok()?;
    Some((t - Duration::hours(1)).format("%Y%m%d").to_string())
}

#[derive(Default)]
struct Day {
    pcp: HashMap<(i64, i64), f64>,
    hours: BTreeSet<String>,
}

/// {날짜: 칸마다 합 · 든 시각} — None 이면 읽을 수 없는 시각이 있다(파이썬 판은 오류).
fn cells(
    con: &Connection,
    tmfc: &str,
    hours: Option<&BTreeSet<String>>,
) -> rusqlite::Result<Option<HashMap<String, Day>>> {
    let mut out: HashMap<String, Day> = HashMap::new();
    let mut st =
        con.prepare("SELECT tmef, x, y, val FROM fcst_short WHERE tmfc=?1 AND var='PCP'")?;
    let rows = st.query_map([tmfc], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<f64>>(3)?,
        ))
    })?;
    for r in rows {
        let (tmef, x, y, val) = r?;
        if hours.is_some_and(|h| !h.contains(&tmef)) {
            continue;
        }
        let Some(day) = day_of(&tmef) else {
            return Ok(None);
        };
        let d = out.entry(day).or_default();
        d.hours.insert(tmef);
        if let Some(v) = val {
            *d.pcp.entry((x, y)).or_insert(0.0) += v;
        }
    }
    Ok(Some(out))
}

struct Group {
    name: String,
    members: Vec<String>,
    band: &'static str,
    parent: Option<&'static str>,
    xy: Vec<(i64, i64)>,
}

fn groups() -> Vec<(&'static str, Vec<Group>)> {
    let none = Vec::new();
    let zone = ZONES
        .iter()
        .map(|(name, sigs, band, parent)| {
            let mut xy = Vec::new();
            for c in sigs.iter().flat_map(|s| SIGUN_XY.get(*s).unwrap_or(&none)) {
                if !xy.contains(c) {
                    xy.push(*c);
                }
            }
            Group {
                name: (*name).into(),
                members: sigs.iter().map(|s| (*s).into()).collect(),
                band,
                parent: *parent,
                xy,
            }
        })
        .collect();
    let sigun = ORDER
        .iter()
        .filter_map(|s| {
            Some(Group {
                name: (*s).into(),
                members: vec![(*s).into()],
                band: "",
                parent: None,
                xy: SIGUN_XY.get(*s)?.clone(),
            })
        })
        .collect();
    vec![("zone", zone), ("sigun", sigun)]
}

/// 묶음마다 줄 — 날짜마다 {"pcp": 분포 | null}
fn stats(cells: &HashMap<String, Day>, groups: &[Group], days: &[String]) -> Vec<Value> {
    groups
        .iter()
        .map(|g| {
            let per: Map<String, Value> = days
                .iter()
                .map(|d| {
                    let pcp = cells.get(d).filter(|c| !c.hours.is_empty()).and_then(|c| {
                        let vals: Vec<Option<f64>> =
                            g.xy.iter().map(|xy| c.pcp.get(xy).copied()).collect();
                        let mut m = dist(&vals)?;
                        let (p20, p80) = (m["p20"].as_f64()?, m["p80"].as_f64()?);
                        m.insert("text".into(), json!(rain_phrase(p20, p80)));
                        Some(Value::Object(m))
                    });
                    (d.clone(), json!({"pcp": pcp}))
                })
                .collect();
            json!({"name": g.name, "members": g.members, "band": g.band, "parent": g.parent,
                   "cells": g.xy.len(), "days": per})
        })
        .collect()
}

struct Run {
    tmfc: String,
    complete: bool,
    fetched_at: Value,
}

fn short(con: &Connection, now: NaiveDateTime) -> rusqlite::Result<Option<Value>> {
    let today = now.date();
    let days: Vec<String> = (0..3)
        .map(|i| (today + Duration::days(i)).format("%Y%m%d").to_string())
        .collect();
    let runs = con
        .prepare(
            // 칸이 있는 발표만 — 기상청이 끊긴 동안의 빈 발표가 세 번 쌓이면 받아 둔 예보가 가려졌다(2026-12-27)
            "SELECT r.tmfc, r.complete, r.fetched_at FROM fcst_short_run r
               WHERE EXISTS (SELECT 1 FROM fcst_short f WHERE f.tmfc = r.tmfc) ORDER BY r.tmfc DESC",
        )?
        .query_map([], |r| {
            Ok(Run {
                tmfc: r.get(0)?,
                complete: r.get::<_, i64>(1)? != 0,
                fetched_at: Value::String(r.get(2)?),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // 다 받은 가장 최근 발표분 — 없으면 받는 중인 것이라도
    let done: Vec<&Run> = runs.iter().filter(|r| r.complete).collect();
    let Some(cur) = done.first().copied().or(runs.first()) else {
        return Ok(Some(
            json!({"tmfc": null, "prev_tmfc": null, "days": [], "zone": [], "sigun": []}),
        ));
    };
    let prev = done.iter().find(|r| r.tmfc < cur.tmfc);
    let Some(cells_now) = cells(con, &cur.tmfc, None)? else {
        return Ok(None);
    };
    let hours: BTreeSet<String> = cells_now
        .values()
        .flat_map(|c| c.hours.iter().cloned())
        .collect();
    let cells_prev = match prev {
        Some(p) => match cells(con, &p.tmfc, Some(&hours))? {
            Some(c) => Some(c),
            None => return Ok(None),
        },
        None => None,
    };

    let mut out = Map::new();
    for (by, gs) in groups() {
        let mut rows = stats(&cells_now, &gs, &days);
        // 직전 발표 대비 — 중앙값의 차(같은 시간대끼리)
        if let Some(pc) = &cells_prev {
            let prows = stats(pc, &gs, &days);
            for (row, prow) in rows.iter_mut().zip(&prows) {
                for d in &days {
                    let b = &prow["days"][d]["pcp"];
                    let a = &mut row["days"][d]["pcp"];
                    if a.is_object() && b.is_object() {
                        let diff = |k: &str| {
                            round1(
                                a[k].as_f64().unwrap_or_default()
                                    - b[k].as_f64().unwrap_or_default(),
                            )
                        };
                        let (dd, d95) = (diff("p50"), diff("p95"));
                        a["d"] = json!(dd);
                        a["d95"] = json!(d95);
                    }
                }
            }
        }
        out.insert(by.into(), Value::Array(rows));
    }

    let dinfo: Vec<Value> = days
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let hs: Vec<&String> = cells_now
                .get(d)
                .map(|c| c.hours.iter().collect())
                .unwrap_or_default();
            let hour = |s: &str| s[8..10].parse::<i64>().unwrap_or_default();
            json!({"day": d, "label": DAYNAME[i],
                   "from": hs.first().map(|h| format!("{:02}", hour(h) - 1)),
                   "to": hs.last().map(|h| format!("{:02}", match hour(h) { 0 => 24, x => x })),
                   "hours": hs.len()})
        })
        .collect();
    out.insert("tmfc".into(), json!(cur.tmfc));
    out.insert("complete".into(), json!(cur.complete));
    out.insert("fetched_at".into(), cur.fetched_at.clone());
    out.insert("prev_tmfc".into(), json!(prev.map(|p| &p.tmfc)));
    out.insert("days".into(), json!(dinfo));
    Ok(Some(Value::Object(out)))
}

#[cfg(test)]
mod tests {
    use super::{day_of, pct, rain_phrase};

    #[test]
    fn phrases_like_python() {
        // 파이썬 queries.rain_phrase 로 잰 값
        for (lo, hi, want) in [
            (0.0, 0.4, "없음"),
            (0.0, 0.5, "1 미만"),
            (0.0, 4.9, "5 미만"),
            (6.0, 9.0, "5~10"),
            (12.0, 18.0, "5~20"),
            (74.0, 104.0, "50~100"),
            (0.0, 30.0, "10~40"),
            (300.0, 500.0, "300~500"),
            (0.0, 501.0, "500 이상"),
            (45.0, 85.0, "50~100"),
        ] {
            assert_eq!(rain_phrase(lo, hi), want, "{lo} {hi}");
        }
        assert_eq!(pct(&[1.0, 2.0, 4.0], 0.95), 3.8);
        assert_eq!(day_of("2026010100").as_deref(), Some("20251231"));
        assert_eq!(day_of("2026010101").as_deref(), Some("20260101"));
        assert_eq!(day_of("20260101"), None);
    }
}
