//! GET /api/rain — 파이썬 판 main.api_rain · queries.rain(기상청 AWS) · queries._rain_bangjae(스방).
//!
//! 파이썬 판은 이 요청에서 **쓰기도 한다** — 보관 깊이를 늘리고(rain.want_depth), 빈 시각이 있으면 수집기를 돌려
//! `filling` 을 붙인다. Rust 는 읽기 전용이라 깊이가 늘어날 요청 · 빈 시각(missing > 0)이 있는 답은 파이썬 판으로 넘긴다.

use std::{collections::HashMap, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    response::Response,
};
use chrono::{Duration, NaiveDateTime, NaiveTime, Timelike};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::{
    AppState, clock, ported,
    py::{self, round1},
    query,
    regions::{self, STATIONS},
    setting,
    sites::{self, Off},
};

/// gridview.ACC_SPAN_MAX — 24 × (7 + 1)
const HOURS_MAX: i64 = 192;
/// collectors/rain.py DEPTH_DEFAULT · DEPTH_MAX
const DEPTH_DEFAULT: i64 = 26;
const DEPTH_MAX: i64 = 200;
/// bangjae.LAG_MINUTES
const LAG_MINUTES: i64 = 5;

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |db, con| {
        let Some((hours, bangjae, tail)) = params(query.as_deref()) else {
            return Ok(None); // 422 등은 파이썬 판이 만든다
        };
        if !setting::origin_local(con)? {
            return Ok(None);
        }
        // 운영 수집 고리(GN_COLLECT_ALL=1)가 켜졌으면 파이썬 판처럼 Rust 가 깊이를 늘리고 채운다(runner.rs)
        let runner = crate::runner::SWITCH.get();
        let grew = match runner {
            Some(_) => match crate::runner::want_depth(db, con, hours)? {
                Some(g) => g,
                None => return Ok(None),
            },
            // 파이썬 판 없이(수집기가 따로 돈다) — 깊이 늘리기 · 채우기 없이 있는 그대로 답한다
            None if crate::nopy::on() => false,
            None if grows(con, hours)? => return Ok(None),
            None => false,
        };
        let Some(off) = Off::load(con)? else {
            return Ok(None);
        };
        let now = clock::now();
        let out = if bangjae {
            rain_bangjae(con, hours, now, tail, &off)?
        } else {
            Some(rain_kma(con, hours, now, tail, &off)?)
        };
        // 빈 시각이 있으면 파이썬 판은 수집기를 돌리고 filling 을 붙인다(이미 도는 중이면 겹쳐 부르지 않는다).
        // 스방(bangjae)은 Rust 판에 수집기가 없다 — 채우지 않고 빈 시각 그대로 답한다
        Ok(match runner {
            None => out
                .filter(|o| crate::nopy::on() || o["missing"] == 0)
                .map(|o| ported::json(&o)),
            Some(r) => out.map(|mut o| {
                if !bangjae && (grew || o["missing"] != 0) && !r.busy("rain") {
                    r.fill("rain");
                    o["filling"] = Value::Bool(true);
                }
                ported::json(&o)
            }),
        })
    })
    .await
}

/// (hours, src=bangjae 인가, tail)
fn params(q: Option<&str>) -> Option<(i64, bool, bool)> {
    let p = query::params(q, &["hours", "src", "tail"])?;
    let hours = query::int(p.get("hours"), 12, 1, HOURS_MAX)?;
    let bangjae = match p.get("src").map(String::as_str) {
        None | Some("kma") => false,
        Some("bangjae") => true,
        Some(_) => return None,
    };
    Some((hours, bangjae, query::flag(p.get("tail"), true)?))
}

/// 파이썬 판 rain.want_depth 가 보관 깊이를 늘릴(설정을 쓸) 요청인가. 깊이 값이 이상하면(파이썬 판이 오류) 그것도 true.
fn grows(con: &Connection, hours: i64) -> rusqlite::Result<bool> {
    let cur = match setting::get(con, "rain_depth")? {
        None => DEPTH_DEFAULT,
        Some(v) => match v.as_i64() {
            Some(n) => n,
            None => return Ok(true),
        },
    };
    Ok(DEPTH_MAX.min(hours + 2) > cur)
}

fn hour_floor(t: NaiveDateTime) -> NaiveDateTime {
    t.date()
        .and_time(NaiveTime::from_hms_opt(t.hour(), 0, 0).unwrap_or_default())
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%d %H:00").to_string()
}

/// 기상청 표기 정시 칸들(오래된 것부터) — 파이썬 판 queries._slots
fn slots(hours: i64, now: NaiveDateTime) -> Vec<NaiveDateTime> {
    let top = hour_floor(now);
    (0..hours).rev().map(|i| top - Duration::hours(i)).collect()
}

fn clock_hm(s: &str) -> String {
    s.chars().skip(11).take(5).collect()
}

/// 값 칸 → (합, 빈 칸 수)
fn sum_bad(d: &[Option<f64>]) -> (f64, usize) {
    let ok: Vec<f64> = d.iter().flatten().copied().collect();
    (round1(py::sum(ok.iter().copied())), d.len() - ok.len())
}

type Tail = (
    Option<String>,
    HashMap<String, Option<f64>>,
    HashMap<String, Option<f64>>,
);

/// 정시 `after` 뒤 ~ 가장 최근 매분자료까지 지점마다 온 비 — 파이썬 판 queries.minute_tail(at 없이).
fn minute_tail(con: &Connection, after: &str) -> rusqlite::Result<Tail> {
    let tm: Option<String> =
        con.query_row("SELECT MAX(tm) AS tm FROM obs_minute", [], |r| r.get(0))?;
    let Some(tm) = tm.filter(|t| !t.is_empty() && t.as_str() > after) else {
        return Ok((None, HashMap::new(), HashMap::new()));
    };
    let mut base: HashMap<String, f64> = HashMap::new();
    let mut st = con.prepare("SELECT stn, rn_day FROM obs_hourly WHERE tm=?1 AND quality='ok'")?;
    for r in st.query_map([after], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?))
    })? {
        if let (stn, Some(v)) = r? {
            base.insert(stn, v);
        }
    }
    let mut st = con.prepare("SELECT stn, rn_day FROM obs_minute WHERE tm=?1 AND quality='ok'")?;
    let on_hour = format!("{}00", after.chars().take(14).collect::<String>());
    for r in st.query_map([on_hour], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?))
    })? {
        if let (stn, Some(v)) = r? {
            base.entry(stn).or_insert(v);
        }
    }
    let (mut tail, mut m60) = (HashMap::new(), HashMap::new());
    let mut st = con.prepare("SELECT stn, rn_day, rn_60m, quality FROM obs_minute WHERE tm=?1")?;
    let rows = st.query_map([&tm], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<f64>>(1)?,
            r.get::<_, Option<f64>>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for r in rows {
        let (stn, cur, rn60, quality) = r?;
        let ok = quality == "ok";
        // RN_DAY 는 01시에 0 으로 돌아간다 — 줄었으면 자정을 넘은 것이라 버린다
        let inc = match (ok, base.get(&stn), cur) {
            (true, Some(&b), Some(c)) if c >= b => Some(round1(c - b)),
            _ => None,
        };
        tail.insert(stn.clone(), inc);
        m60.insert(stn, if ok { rn60 } else { None });
    }
    Ok((Some(tm), tail, m60))
}

/// 기상청 AWS 56개소 — 파이썬 판 queries.rain(src='kma').
fn rain_kma(
    con: &Connection,
    hours: i64,
    now: NaiveDateTime,
    tail: bool,
    off: &Off,
) -> rusqlite::Result<Value> {
    let slots: Vec<String> = slots(hours, now).into_iter().map(stamp).collect();
    let (lo, hi) = (&slots[0], &slots[slots.len() - 1]);
    let mut series: HashMap<String, HashMap<String, Option<f64>>> = HashMap::new();
    let mut st =
        con.prepare("SELECT stn, tm, rn_hr1, quality FROM obs_hourly WHERE tm BETWEEN ?1 AND ?2")?;
    let rows = st.query_map([lo, hi], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<f64>>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for r in rows {
        let (stn, tm, v, q) = r?;
        series
            .entry(stn)
            .or_default()
            .insert(tm, if q == "ok" { v } else { None });
    }

    let (minute_tm, minute, m60) = if tail {
        minute_tail(con, hi)?
    } else {
        (None, HashMap::new(), HashMap::new())
    };
    let mut labels: Vec<String> = slots.iter().map(|s| s[11..13].to_owned()).collect();
    let partial = minute_tm.is_some();
    if let Some(t) = &minute_tm {
        labels.push(clock_hm(t));
    }

    let mut out = Vec::new();
    for s in STATIONS.iter().filter(|s| !off.contains(&s.stn)) {
        let mine = series.get(&s.stn);
        let mut d: Vec<Option<f64>> = slots
            .iter()
            .map(|t| mine.and_then(|m| m.get(t).copied().flatten()))
            .collect();
        if partial {
            d.push(minute.get(&s.stn).copied().flatten());
        }
        let (sum, bad) = sum_bad(&d);
        out.push(json!({
            "stn": s.stn, "name": s.name, "sigun": s.sigun, "org": "kma",
            "rep": regions::is_rep(&s.sigun, &s.stn),
            "d": d,
            "m60": if partial { m60.get(&s.stn).copied().flatten() } else { None },
            "sum": sum, "bad": bad,
        }));
    }

    let mut st = con.prepare("SELECT DISTINCT tm FROM obs_hourly WHERE tm BETWEEN ?1 AND ?2")?;
    let have = st
        .query_map([lo, hi], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let missing = slots.iter().filter(|s| !have.contains(s)).count();
    Ok(json!({
        "labels": labels, "hours": hours, "src": "kma",
        "src_label": "기상청 AWS", "count": out.len(),
        "base_hour": &hi[11..16],
        "minute_tm": minute_tm.as_deref().map(clock_hm),
        "missing": missing,
        "rows": out,
    }))
}

/// 스방 지점 한 곳 — 이름 · 시군 · {스방 시각: 값}
struct Bj {
    stn: String,
    name: String,
    sigun_raw: String,
    v: HashMap<String, Option<f64>>,
}

/// 스방 265개소 + 기상청 — 파이썬 판 queries._rain_bangjae. None 이면 파이썬 판으로 넘긴다
/// (스방 자료가 없음 — 늘 빈 시각이 있어 파이썬 판이 수집기를 돈다 · 줄 차례가 DB 읽는 차례에 달린 경우 · 위치를 못 만듦).
fn rain_bangjae(
    con: &Connection,
    hours: i64,
    now: NaiveDateTime,
    tail: bool,
    off: &Off,
) -> rusqlite::Result<Option<Value>> {
    let slot_t = slots(hours, now);
    let slots: Vec<String> = slot_t.iter().copied().map(stamp).collect();
    let back: Vec<String> = slot_t
        .iter()
        .map(|t| stamp(*t - Duration::hours(1)))
        .collect();
    // bangjae.as_of — 지금 - 5분, 자정을 넘어 어제로 가지 않게
    let midnight = now.date().and_time(NaiveTime::MIN);
    let base = (now - Duration::minutes(LAG_MINUTES)).max(midnight);
    let live = stamp(now);
    let need: Vec<&String> = back.iter().chain([&live]).collect();
    let marks = vec!["?"; need.len()].join(",");

    let mut rows: Vec<Bj> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut st = con.prepare(&format!(
        "SELECT tm, stn, name, sigun, mm FROM bangjae_hourly WHERE tm IN ({marks})"
    ))?;
    let got = st.query_map(rusqlite::params_from_iter(&need), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<f64>>(4)?,
        ))
    })?;
    for r in got {
        let (tm, stn, name, sigun, mm) = r?;
        match at.get(&stn) {
            Some(&i) => {
                let b = &mut rows[i];
                // 이름 · 시군이 시각마다 다르면 '마지막 줄'이 DB 읽는 차례에 달린다
                if (b.name != name || b.sigun_raw != sigun) && !crate::nopy::on() {
                    return Ok(None);
                }
                b.v.insert(tm, mm);
            }
            None => {
                at.insert(stn.clone(), rows.len());
                rows.push(Bj {
                    stn,
                    name,
                    sigun_raw: sigun,
                    v: HashMap::from([(tm, mm)]),
                });
            }
        }
    }
    // 파이썬 판 없이는 스방을 수집하지 않아 이 표가 비는 것이 보통이다 — 기상청 지점만으로 답한다(missing = 칸 수)
    if rows.is_empty() && !crate::nopy::on() {
        return Ok(None); // 파이썬 판: missing = 칸 수 → 수집기 · filling
    }

    let partial = tail && rows.iter().any(|b| matches!(b.v.get(&live), Some(Some(_))));
    let mut labels: Vec<String> = slots.iter().map(|s| s[11..13].to_owned()).collect();
    if partial {
        labels.push(base.format("%H:%M").to_string());
    }

    let mut out: Vec<Value> = Vec::new();
    let mut seen: Vec<(usize, String)> = Vec::new();
    for b in rows.iter().filter(|b| !regions::is_kma(&b.stn)) {
        let sigun = sites::sigun_of(&b.stn, &b.sigun_raw);
        let org = sites::org_of(&b.name, &sigun, false);
        if off.contains(&sites::off_key(&b.stn, &b.name, &sigun, &org)) {
            continue;
        }
        // 정렬 열쇠(시군 차례, 이름)가 같은 경남 지점이 둘이면 줄 차례가 DB 읽는 차례에 달린다
        let key = (regions::order_index(&sigun), b.name.clone());
        if seen.contains(&key) {
            if crate::nopy::on() {
                continue;
            }
            return Ok(None);
        }
        seen.push(key);
        let mut d: Vec<Option<f64>> = back.iter().map(|t| b.v.get(t).copied().flatten()).collect();
        if partial {
            d.push(b.v.get(&live).copied().flatten());
        }
        let Some(pos) = sites::position(&b.stn, &b.name, &sigun) else {
            if crate::nopy::on() {
                continue;
            }
            return Ok(None);
        };
        let (sum, bad) = sum_bad(&d);
        out.push(json!({
            "stn": b.stn, "name": b.name, "sigun": sigun,
            "rep": regions::is_rep(&sigun, &b.stn),
            "d": d, "m60": null, "sum": sum, "bad": bad,
            "org": org, "pos": pos,
        }));
    }

    // 기상청 지점은 스방이 아니라 기상청 값(obs_hourly · 매분 보강)으로
    let k = rain_kma(con, hours, now, tail, off)?;
    let kp = k["minute_tm"].as_str().is_some_and(|t| !t.is_empty());
    for r in k["rows"].as_array().into_iter().flatten() {
        let full: Vec<Option<f64>> = r["d"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Value::as_f64)
            .collect();
        let mut d = full[..slots.len()].to_vec();
        if partial {
            d.push(if kp {
                full.last().copied().flatten()
            } else {
                None
            });
        }
        let (sum, bad) = sum_bad(&d);
        let mut r = r.clone();
        r["d"] = json!(d);
        r["sum"] = json!(sum);
        r["bad"] = json!(bad);
        if !(partial && kp) {
            r["m60"] = Value::Null;
        }
        r["pos"] = Value::Null;
        out.push(r);
    }
    out.sort_by_key(|r| {
        (
            regions::order_index(r["sigun"].as_str().unwrap_or_default()),
            r["name"].as_str().unwrap_or_default().to_owned(),
        )
    });

    let mut st = con.prepare(&format!(
        "SELECT DISTINCT tm FROM bangjae_hourly WHERE tm IN ({marks})"
    ))?;
    let have = st
        .query_map(rusqlite::params_from_iter(&need), |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let missing = back.iter().filter(|t| !have.contains(t)).count();
    Ok(Some(json!({
        "labels": labels, "hours": hours, "src": "bangjae",
        "src_label": format!("경남+기상청 AWS {}개소", out.len()), "count": out.len(),
        "base_hour": &slots[slots.len() - 1][11..16],
        "minute_tm": if partial { Some(base.format("%H:%M").to_string()) } else { None },
        "missing": missing,
        "rows": out,
    })))
}

/// PC 대시보드 'gisang.day 에서 받기' + 스방(origin.rs) — `/api/rain?src=bangjae` 만 이 PC DB 에서 답한다(나머지는 서버로).
/// 스방 요청이 아니거나 답을 못 만들면 None(서버에 묻는다)
pub(crate) fn bangjae_local(
    con: &Connection,
    query: Option<&str>,
) -> anyhow::Result<Option<Value>> {
    let Some((hours, true, tail)) = params(query) else {
        return Ok(None);
    };
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    Ok(rain_bangjae(con, hours, clock::now(), tail, &off)?)
}

#[cfg(test)]
mod tests {
    use super::params;

    #[test]
    fn query() {
        assert_eq!(params(None), Some((12, false, true)));
        assert_eq!(
            params(Some("hours=48&src=bangjae&tail=0")),
            Some((48, true, false))
        );
        for q in [
            "hours=0",
            "hours=193",
            "src=KMA",
            "tail=yes",
            "hours=1&hours=2",
            "src=",
        ] {
            assert_eq!(params(Some(q)), None, "{q}");
        }
    }
}
