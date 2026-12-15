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
        let Some((hours, bangjae, tail, end)) = params(query.as_deref()) else {
            return Ok(None); // 422 등은 파이썬 판이 만든다
        };
        if !setting::origin_local(con)? {
            return Ok(None);
        }
        // 지난 기간 조회 — 그 끝 정시까지 있는 그대로(진행 중 칸 · 깊이 늘리기 · 채우기 없이)
        // 끝을 주었으면(지금 정시여도) 진행 중 칸을 붙이지 않는다
        let tail = tail && end.is_none();
        let Ok(end) = past_end(end, clock::now()) else {
            return Ok(None);
        };
        if let Some(e) = end {
            let Some(off) = Off::load(con)? else {
                return Ok(None);
            };
            let out = if bangjae {
                rain_bangjae(con, hours, e, false, &off, None)?
            } else {
                Some(rain_kma(con, hours, e, false, &off)?)
            };
            return Ok(out.map(|o| ported::json(&o)));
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
            rain_bangjae(con, hours, now, tail, &off, None)?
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

/// 지난 기간 조회는 며칠 앞까지 — 서버 obs_hourly 보관(30일)에 맞춘다. 화면(03c-past.js PAST_DAYS)은 30일
const END_DAYS: i64 = 31;

/// (hours, src=bangjae 인가, tail, end) — end = 지난 기간 조회의 마지막 정시 'YYYYMMDDHH'(없으면 지금)
fn params(q: Option<&str>) -> Option<(i64, bool, bool, Option<NaiveDateTime>)> {
    let p = query::params(q, &["hours", "src", "tail", "end"])?;
    let hours = query::int(p.get("hours"), 12, 1, HOURS_MAX)?;
    let bangjae = match p.get("src").map(String::as_str) {
        None | Some("kma") => false,
        Some("bangjae") => true,
        Some(_) => return None,
    };
    let end = match p.get("end") {
        None => None,
        Some(e) => Some(NaiveDateTime::parse_from_str(&format!("{e}00"), "%Y%m%d%H%M").ok()?),
    };
    Some((hours, bangjae, query::flag(p.get("tail"), true)?, end))
}

/// 지난 기간의 끝 — 앞으로 간 시각이면 지금(None), 너무 오래면 받지 않는다(Err)
fn past_end(end: Option<NaiveDateTime>, now: NaiveDateTime) -> Result<Option<NaiveDateTime>, ()> {
    match end {
        Some(e) if e < now - Duration::days(END_DAYS) => Err(()),
        Some(e) if hour_floor(e) < hour_floor(now) => Ok(Some(hour_floor(e))),
        _ => Ok(None),
    }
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

    let mut st = con.prepare("SELECT DISTINCT tm FROM obs_hourly WHERE tm BETWEEN ?1 AND ?2")?;
    let have = st
        .query_map([lo, hi], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // 정시 직후(기상청 정시자료가 들어오기 전 몇 분) 마지막 칸이 비면 매분은 받은 앞 정시부터 잇는다 —
    // 그러지 않으면 직전 1시간 비가 카드에서만 빠진다(지리산 04:02 카드 1.5 · 지도 2.5, 사용자 2026-12-16)
    let covered = usize::from(
        tail && slots.len() >= 2 && !have.contains(hi) && have.contains(&slots[slots.len() - 2]),
    );
    let after = &slots[slots.len() - 1 - covered];
    let (minute_tm, minute, m60) = if tail {
        minute_tail(con, after)?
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
        let (sum, mut bad) = sum_bad(&d);
        if partial {
            bad = bad.saturating_sub(covered); // 매분 칸이 메운 빈 정시 칸은 빠진 자료가 아니다
        }
        out.push(json!({
            "stn": s.stn, "name": s.name, "sigun": s.sigun, "org": "kma",
            "rep": regions::is_rep(&s.sigun, &s.stn),
            "d": d,
            "m60": if partial { m60.get(&s.stn).copied().flatten() } else { None },
            "sum": sum, "bad": bad,
        }));
    }

    let mut missing = slots.iter().filter(|s| !have.contains(s)).count();
    if partial {
        missing = missing.saturating_sub(covered);
    }
    Ok(json!({
        "labels": labels, "hours": hours, "src": "kma",
        "src_label": "기상청 AWS", "count": out.len(),
        "base_hour": &hi[11..16],
        "minute_tm": minute_tm.as_deref().map(clock_hm),
        "missing": missing,
        "covered": if partial { covered } else { 0 },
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
    kma: Option<&Value>,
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
    if rows.is_empty() && !crate::nopy::on() && kma.is_none() {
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

    // 기상청 지점은 스방이 아니라 기상청 값(obs_hourly · 매분 보강)으로.
    // 행망 PC 받는 곳 모드는 기상청 자료를 이 PC DB 에 쌓지 않는다 — 서버(gisang.day)가 준 같은 칸의 기상청 답을 쓰고,
    // 못 받았거나 칸이 안 맞으면(서버와 이 PC 의 정시가 어긋남) 이 PC DB 로 물러선다
    let k = match kma.filter(|k| kma_fits(k, &slots)) {
        Some(k) => k.clone(),
        None => rain_kma(con, hours, now, tail, off)?,
    };
    let kp = k["minute_tm"].as_str().is_some_and(|t| !t.is_empty());
    // 기상청 매분 칸이 메운 빈 정시 칸 수(정시자료가 들어오기 전) — 빠진 자료로 세지 않는다
    let kc = if partial && kp {
        k["covered"].as_u64().unwrap_or(0) as usize
    } else {
        0
    };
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
        let bad = bad.saturating_sub(kc);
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

/// 자가 점검(origin.rs) — 지금 `hours` 칸에 서버 기상청 답이 맞나(맞으면 그걸 쓰고, 아니면 이 PC DB 로 물러선다)
pub(crate) fn kma_fits_now(k: &Value, hours: i64) -> bool {
    let s: Vec<String> = slots(hours, clock::now()).into_iter().map(stamp).collect();
    kma_fits(k, &s)
}

/// 서버가 준 기상청 답(`src=kma`)을 스방 칸에 끼워도 되나 — 마지막 정시가 같고 칸 수 · 줄마다 값 수가 모자라지 않을 때만
fn kma_fits(k: &Value, slots: &[String]) -> bool {
    let n = slots.len();
    let (Some(last), Some(labels), Some(rows)) =
        (slots.last(), k["labels"].as_array(), k["rows"].as_array())
    else {
        return false;
    };
    k["base_hour"].as_str() == last.get(11..16)
        && labels.len() >= n
        && !rows.is_empty()
        && rows
            .iter()
            .all(|r| r["d"].as_array().is_some_and(|d| d.len() >= n))
}

/// 스방 물음(`src=bangjae`)이면 같은 물음을 기상청(`src=kma`)으로 바꾼 쿼리 — 받는 곳 모드가 서버에 기상청 칸을 물을 때(origin.rs)
pub(crate) fn kma_query(query: Option<&str>) -> Option<String> {
    let (_, bangjae, _, _) = params(query)?;
    if !bangjae {
        return None;
    }
    Some(
        query?
            .split('&')
            .map(|kv| if kv == "src=bangjae" { "src=kma" } else { kv })
            .collect::<Vec<_>>()
            .join("&"),
    )
}

/// PC 대시보드 'gisang.day 에서 받기' + 스방(origin.rs) — `/api/rain?src=bangjae` 만 이 PC DB 에서 답한다(나머지는 서버로).
/// `kma` = 서버에 물은 같은 칸의 기상청 답(못 받았으면 None — 이 PC DB 로). 스방 요청이 아니거나 답을 못 만들면 None(서버에 묻는다)
pub(crate) fn bangjae_local(
    con: &Connection,
    query: Option<&str>,
    kma: Option<&Value>,
) -> anyhow::Result<Option<Value>> {
    let Some((hours, true, tail, end)) = params(query) else {
        return Ok(None);
    };
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    let now = clock::now();
    let tail = tail && end.is_none(); // 끝을 주었으면(지금 정시여도) 진행 중 칸 없이
    let Ok(end) = past_end(end, now) else {
        return Ok(None);
    };
    let Some(e) = end else {
        return Ok(rain_bangjae(con, hours, now, tail, &off, kma)?);
    };
    // 지난 기간 — 이 PC 에 없는 날은 스방 수집 고리에 부탁하고(하루씩 받는다) 받는 중이라고 알린다(화면이 다시 묻는다)
    let want = days_wanted(con, hours, e, now.date())?;
    let filling = !want.is_empty() && gn_collect::bangjae::want_days(want);
    let mut out = rain_bangjae(con, hours, e, false, &off, kma)?;
    if filling && let Some(o) = out.as_mut() {
        o["filling"] = Value::Bool(true);
    }
    Ok(out)
}

/// 이 기간 가운데 이 PC 에 다 받아 두지 않은 지난 날 — 그 날이 끝난 뒤에 받은 줄이 하나도 없거나(수집기와 같은 잣대),
/// 24시 가운데 빈 시각이 있으면(옛 보관 정리가 그날 앞부분만 잘라 낸 날 등). 스방에도 빈 시각이 있는 날을 거듭 받지 않는 것은
/// 수집 쪽(gn_collect::bangjae DONE)이 막는다.
/// 오늘은 수집 고리가 10분마다 받으니 뺀다. 스방 칸 '그 시 끝' 이라 정시 칸 하나 앞(-1시간)의 날을 본다
fn days_wanted(
    con: &Connection,
    hours: i64,
    end: NaiveDateTime,
    today: chrono::NaiveDate,
) -> rusqlite::Result<Vec<chrono::NaiveDate>> {
    let mut days: Vec<chrono::NaiveDate> = slots(hours, end)
        .into_iter()
        .map(|t| (t - Duration::hours(1)).date())
        .filter(|d| *d < today)
        .collect();
    days.dedup();
    let mut st = con.prepare(
        "SELECT SUM(fetched_at >= ?3), COUNT(DISTINCT tm) FROM bangjae_hourly WHERE tm BETWEEN ?1 AND ?2",
    )?;
    let mut out = vec![];
    for d in days {
        let (late, hours): (Option<i64>, i64) = st.query_row(
            rusqlite::params![
                d.format("%Y-%m-%d 00:00").to_string(),
                d.format("%Y-%m-%d 23:59").to_string(),
                (d + Duration::days(1)).format("%Y-%m-%d 00:00").to_string(),
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if late.unwrap_or(0) == 0 || hours < 24 {
            out.push(d);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{days_wanted, kma_fits, kma_query, params, past_end};
    use chrono::{NaiveDate, NaiveDateTime};
    use rusqlite::Connection;
    use serde_json::json;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn 지난_기간_끝은_지난_정시만() {
        let now = t("2026-12-11 21:37");
        assert_eq!(past_end(None, now), Ok(None));
        assert_eq!(past_end(Some(t("2026-12-11 21:00")), now), Ok(None)); // 지금 정시 = 실황
        assert_eq!(past_end(Some(t("2026-12-12 03:00")), now), Ok(None));
        assert_eq!(
            past_end(Some(t("2026-12-01 06:00")), now),
            Ok(Some(t("2026-12-01 06:00")))
        );
        assert_eq!(past_end(Some(t("2026-10-01 06:00")), now), Err(()));
        assert_eq!(past_end(Some(t("2026-11-09 06:00")), now), Err(())); // 31일 넘게 앞 — 서버 기상청 보관 밖
    }

    #[test]
    fn 정시자료_오기_전이면_매분은_앞_정시부터() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE setting(key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE obs_hourly(stn TEXT, tm TEXT, rn_hr1 REAL, rn_day REAL, ta REAL, quality TEXT, fetched_at TEXT);
             CREATE TABLE obs_minute(stn TEXT, tm TEXT, rn_60m REAL, rn_day REAL, quality TEXT, fetched_at TEXT);",
        )
        .unwrap();
        let stn = crate::regions::STATIONS[0].stn.clone();
        let put = |sql: &str, tm: &str, a: f64, b: f64| {
            con.execute(sql, rusqlite::params![stn, tm, a, b]).unwrap();
        };
        let hr = "INSERT INTO obs_hourly VALUES(?1,?2,?3,?4,NULL,'ok','x')";
        put(hr, "2026-12-16 02:00", 0.5, 0.5);
        put(hr, "2026-12-16 03:00", 0.5, 1.0);
        // 04시 정시자료(03~04시 1.0)는 아직 — 매분 04:02 일강수 2.0
        put(
            "INSERT INTO obs_minute VALUES(?1,?2,?3,?4,'ok','x')",
            "2026-12-16 04:02",
            1.0,
            2.0,
        );
        let off = super::Off::load(&con).unwrap().unwrap();
        let v = super::rain_kma(&con, 3, t("2026-12-16 04:02"), true, &off).unwrap();
        let r = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["stn"] == json!(stn))
            .unwrap();
        assert_eq!(r["d"], json!([0.5, 0.5, null, 1.0]));
        assert_eq!(r["sum"], json!(2.0));
        assert_eq!(r["bad"], json!(0));
        assert_eq!(v["missing"], json!(0));
        assert_eq!(v["covered"], json!(1));
        // 04시 정시자료가 들어오면 보통대로 04:00 뒤 매분만
        put(hr, "2026-12-16 04:00", 1.0, 2.0);
        let v = super::rain_kma(&con, 3, t("2026-12-16 04:02"), true, &off).unwrap();
        let r = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["stn"] == json!(stn))
            .unwrap();
        assert_eq!(r["d"], json!([0.5, 0.5, 1.0, 0.0]));
        assert_eq!(r["sum"], json!(2.0));
        assert_eq!(v["covered"], json!(0));
    }

    #[test]
    fn 받아_두지_않은_지난_날만_부탁한다() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE bangjae_hourly(tm TEXT, stn TEXT, name TEXT, sigun TEXT, mm REAL, fetched_at TEXT);
             INSERT INTO bangjae_hourly VALUES('2026-12-03 05:00','1','a','창원',0,'2026-12-03 12:00');",
        )
        .unwrap();
        let ins = |day: &str, from: u32| {
            for h in from..24 {
                con.execute(
                    "INSERT INTO bangjae_hourly VALUES(?1,'1','a','창원',0,?2)",
                    rusqlite::params![format!("{day} {h:02}:00"), "2026-12-05 00:10"],
                )
                .unwrap();
            }
        };
        ins("2026-11-30", 0); // 다 받음
        ins("2026-12-02", 0); // 다 받음
        ins("2026-12-01", 5); // 그날이 끝난 뒤 받았지만 앞 5시간이 빈다(옛 정리가 잘라 낸 날)
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        // 11-30 23시 ~ 12-04 06시 칸 → 스방 날 11-30 · 12-01 · 02 · 03 · 04. 03 은 그날 안에 받아 덜 찼다, 04 는 오늘
        let want = days_wanted(&con, 80, t("2026-12-04 06:00"), d("2026-12-04")).unwrap();
        assert_eq!(want, vec![d("2026-12-01"), d("2026-12-03")]);
    }

    #[test]
    fn 스방_물음만_기상청으로_바꾼다() {
        assert_eq!(
            kma_query(Some("hours=72&src=bangjae")).as_deref(),
            Some("hours=72&src=kma")
        );
        assert_eq!(
            kma_query(Some("src=bangjae&tail=0&hours=12")).as_deref(),
            Some("src=kma&tail=0&hours=12")
        );
        // 기상청 물음 · 잘못된 물음 · 물음 없음은 서버에 따로 묻지 않는다
        assert_eq!(kma_query(Some("hours=72&src=kma")), None);
        assert_eq!(kma_query(Some("hours=72")), None);
        assert_eq!(kma_query(Some("hours=0&src=bangjae")), None);
        assert_eq!(kma_query(None), None);
    }

    #[test]
    fn 서버_기상청_답은_칸이_맞을_때만_쓴다() {
        let slots: Vec<String> = ["2026-12-11 18:00", "2026-12-11 19:00"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let ok = json!({"base_hour": "19:00", "labels": ["18", "19", "19:43"],
            "rows": [{"d": [0.0, 1.5, 0.5]}, {"d": [null, 0.0]}]});
        assert!(kma_fits(&ok, &slots));
        let mut late = ok.clone();
        late["base_hour"] = json!("20:00"); // 서버가 한 정시 앞섰다 — 칸이 밀린다
        assert!(!kma_fits(&late, &slots));
        let mut short = ok.clone();
        short["rows"][1]["d"] = json!([0.0]);
        assert!(!kma_fits(&short, &slots));
        let mut empty = ok.clone();
        empty["rows"] = json!([]);
        assert!(!kma_fits(&empty, &slots));
        assert!(!kma_fits(&json!({"detail": "오류"}), &slots));
    }

    #[test]
    fn query() {
        assert_eq!(params(None), Some((12, false, true, None)));
        assert_eq!(
            params(Some("hours=48&src=bangjae&tail=0")),
            Some((48, true, false, None))
        );
        assert_eq!(
            params(Some("hours=24&end=2026120106")).map(|p| p.3),
            Some(NaiveDateTime::parse_from_str("202612010600", "%Y%m%d%H%M").ok())
        );
        assert_eq!(params(Some("end=20261301")), None);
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
