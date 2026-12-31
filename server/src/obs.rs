//! GET /api/heat · /api/cold — 파이썬 판 app/heat.py · app/cold.py 의 status(): 시군별 기온 · 바람 · 습도(기상청 AWS 정시).

use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
    sync::LazyLock,
};

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::{
    AppState, ported,
    pyval::{Off, head, round1},
};

/// 관제순(파이썬 판 domain.regions.ORDER)
pub(crate) const ORDER: [&str; 18] = [
    "창원", "진주", "통영", "사천", "김해", "밀양", "거제", "양산", "의령", "함안", "창녕", "고성",
    "남해", "하동", "산청", "함양", "거창", "합천",
];
const SPAN: usize = 24;

/// 지점번호 → (이름, 시군) — 파이썬 판 queries.STN_NAME · STN_SIGUN. 사본이 원본과 같은지는 minute.rs 시험이 본다.
static STN: LazyLock<HashMap<String, (String, String)>> = LazyLock::new(|| {
    let v: Value =
        serde_json::from_str(include_str!("../data/aws_stations.json")).unwrap_or_default();
    let text = |s: &Value, k: &str| s[k].as_str().unwrap_or_default().to_owned();
    v["stations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| (text(s, "stn"), (text(s, "name"), text(s, "sigun"))))
        .collect()
});

/// 경남 AWS 의 (이름, 시군)
pub(crate) fn site(stn: &str) -> Option<(&'static str, &'static str)> {
    STN.get(stn).map(|s| (s.0.as_str(), s.1.as_str()))
}

fn name(stn: &str) -> &str {
    STN.get(stn).map_or("", |s| s.0.as_str())
}

pub async fn heat(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(heat_status(con)?.map(|v| ported::json(&v)))
    })
    .await
}

pub async fn cold(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(cold_status(con)?.map(|v| ported::json(&v)))
    })
    .await
}

fn newest(con: &Connection) -> rusqlite::Result<Option<String>> {
    let tm: Option<String> = con.query_row(
        "SELECT MAX(tm) AS tm FROM obs_hourly WHERE ta IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    Ok(tm.filter(|t| !t.is_empty()))
}

// ── 폭염 ────────────────────────────────────────────────────────────

fn heat_status(con: &Connection) -> anyhow::Result<Option<Value>> {
    let Some(tm) = newest(con)? else {
        return Ok(Some(heat_build(&[])));
    };
    let obs = con
        .prepare(
            "SELECT stn, tm, ta FROM obs_hourly WHERE ta IS NOT NULL AND tm >= datetime(?1, '-1 day')",
        )?
        .query_map([&tm], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, f64)>>>()?;
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    let obs: Vec<_> = obs
        .into_iter()
        .filter(|(stn, _, ta)| {
            STN.contains_key(stn) && !off.contains(stn) && -50.0 < *ta && *ta < 60.0
        })
        .collect();
    Ok(Some(heat_build(&obs)))
}

/// 파이썬 판 heat.build — 걸러 낸 (지점, 시각, 기온).
fn heat_build(obs: &[(String, String, f64)]) -> Value {
    let all: BTreeSet<&str> = obs.iter().map(|o| o.1.as_str()).collect();
    let tms: Vec<&str> = all
        .iter()
        .copied()
        .skip(all.len().saturating_sub(SPAN))
        .collect();
    let Some(&last) = tms.last() else {
        return json!({"tm": null, "n": 0, "rows": []});
    };
    let prev = tms.len().checked_sub(2).map(|i| tms[i]);
    // 시군 → 시각 → (최고, 지점) — 같은 값이면 먼저 온 지점
    let mut at: HashMap<&str, HashMap<&str, (f64, &str)>> = HashMap::new();
    for (stn, tm, ta) in obs {
        let c = at.entry(STN[stn].1.as_str()).or_default();
        if tms.contains(&tm.as_str()) && c.get(tm.as_str()).is_none_or(|v| *ta > v.0) {
            c.insert(tm, (*ta, stn));
        }
    }
    let rows: Vec<Value> = ORDER
        .iter()
        .filter_map(|sig| {
            let c = at.get(sig)?;
            let &(ta, stn) = c.get(last)?;
            let hi = c
                .iter()
                .filter(|(t, _)| head(t, 10) == head(last, 10))
                .map(|(_, v)| v.0)
                .fold(f64::NEG_INFINITY, f64::max);
            let dt = prev.and_then(|p| c.get(p)).map(|v| round1(ta - v.0));
            let d: Vec<Option<f64>> = tms.iter().map(|t| c.get(t).map(|v| v.0)).collect();
            Some(json!({"sigun": sig, "stn": name(stn), "ta": ta, "hi": hi, "dt": dt, "d": d}))
        })
        .collect();
    let n = obs
        .iter()
        .filter(|o| o.1 == last)
        .map(|o| o.0.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    json!({"tm": last, "n": n, "rows": rows})
}

// ── 겨울 ────────────────────────────────────────────────────────────

const MORNING: u32 = 9;
const R: f64 = 0.7;

type ColdObs = (String, String, Option<f64>, Option<f64>, Option<f64>);

fn cold_status(con: &Connection) -> anyhow::Result<Option<Value>> {
    let Some(tm) = newest(con)? else {
        return Ok(Some(json!({"tm": null, "n": 0, "rows": []})));
    };
    let obs = con
        .prepare(
            "SELECT stn, tm, ta, ws, hm FROM obs_hourly \
             WHERE tm >= datetime(?1, '-5 days', 'start of day')",
        )?
        .query_map([&tm], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<rusqlite::Result<Vec<ColdObs>>>()?;
    let gust = con
        .prepare(
            "SELECT stn, MAX(wss) AS g FROM obs_minute WHERE wss IS NOT NULL AND tm > \
             (SELECT strftime('%Y-%m-%d %H:%M', MAX(tm), '-60 minutes') FROM obs_minute WHERE wss IS NOT NULL) \
             GROUP BY stn",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<HashMap<String, f64>>>()?;
    // inf 는 파이썬 판이 JSON 으로 못 써 500 이 날 수 있다 — 넘긴다
    let finite = |v: &Option<f64>| v.is_none_or(f64::is_finite);
    if !obs
        .iter()
        .all(|o| finite(&o.2) && finite(&o.3) && finite(&o.4))
        || !gust.values().all(|g| g.is_finite())
    {
        return Ok(None);
    }
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    let obs: Vec<_> = obs
        .into_iter()
        .filter(|o| STN.contains_key(&o.0) && !off.contains(&o.0))
        .collect();
    Ok(cold_build(&obs, &gust))
}

/// 파이썬 판 cold.feel — 겨울 체감온도(기상청 식).
fn feel(ta: f64, ws: Option<f64>) -> f64 {
    match ws {
        Some(ws) if ta <= 10.0 && ws >= 1.3 => {
            let v = (ws * 3.6).powf(0.16);
            round1(13.12 + 0.6215 * ta - 11.37 * v + 0.3965 * v * ta)
        }
        _ => ta,
    }
}

/// 파이썬 판 cold.effective_hm — 실효습도. 하루라도 비면 None.
fn effective_hm(days: &[Option<f64>]) -> Option<f64> {
    let mut sum = 0.0;
    for (i, h) in days.iter().enumerate() {
        sum += (*h)? * R.powf(i as f64);
    }
    Some(round1((1.0 - R) * sum))
}

fn levels(
    tmin: Option<f64>,
    drop: Option<f64>,
    ws: Option<f64>,
    wss: Option<f64>,
    he: Option<f64>,
) -> Value {
    let dropped = |n: f64, t: f64| drop.is_some_and(|d| d >= n) && tmin.is_some_and(|m| m <= t);
    let cold = match tmin {
        None => "",
        Some(m) if m <= -15.0 || dropped(15.0, 3.0) => "warn",
        Some(m) if m <= -12.0 || dropped(10.0, 3.0) => "watch",
        Some(m) if m <= -9.0 || dropped(7.0, 5.0) => "near",
        Some(_) => "",
    };
    let (w, g) = (ws.unwrap_or(0.0), wss.unwrap_or(0.0));
    let wind = if w >= 21.0 || g >= 26.0 {
        "warn"
    } else if w >= 14.0 || g >= 20.0 {
        "watch"
    } else if w >= 10.0 || g >= 15.0 {
        "near"
    } else {
        ""
    };
    let dry = match he {
        None => "",
        Some(h) if h <= 25.0 => "warn",
        Some(h) if h <= 35.0 => "watch",
        Some(h) if h <= 45.0 => "near",
        Some(_) => "",
    };
    json!({"cold": cold, "wind": wind, "dry": dry})
}

/// 'YYYY-MM-DD' → 그날부터 0~4일 전 날짜. 파이썬 판 strptime 이 읽는 모양 중 분명한 것만(아니면 None — 넘긴다).
fn days_back(day: &str) -> Option<Vec<String>> {
    let b = day.as_bytes();
    let digits = |r: std::ops::Range<usize>| -> Option<i64> {
        let s = day.get(r)?;
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let mdays = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1000..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > mdays[m as usize - 1] {
        return None;
    }
    // 그레고리력 날 수(Howard Hinnant days_from_civil · civil_from_days, 0000-03-01 기준)
    let civil = |y: i64, m: i64, d: i64| {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy
    };
    let back = |z: i64| {
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}-{m:02}-{d:02}")
    };
    let z = civil(y, m, d);
    Some((0..5).map(|i| back(z - i)).collect())
}

#[derive(Default)]
struct Stn<'a> {
    ta: HashMap<&'a str, f64>,
    hm: HashMap<&'a str, Vec<f64>>,
    now: Option<(Option<f64>, Option<f64>, Option<f64>)>,
}

struct ColdRow<'a> {
    stn: &'a str,
    ta: f64,
    feel: f64,
    ws: Option<f64>,
    wss: Option<f64>,
    hm: Option<f64>,
    he: Option<f64>,
    tmin: Option<f64>,
    drop: Option<f64>,
    d: Vec<Option<f64>>,
}

/// 같은 값이면 먼저 온 것 — 파이썬 min(key=) · max(key=)
fn pick<'r, 'a>(
    v: &'r [ColdRow<'a>],
    key: impl Fn(&ColdRow<'a>) -> Option<f64>,
    better: fn(f64, f64) -> bool,
) -> Option<&'r ColdRow<'a>> {
    let mut best: Option<(&ColdRow<'a>, f64)> = None;
    for r in v {
        if let Some(x) = key(r)
            && best.is_none_or(|(_, b)| better(x, b))
        {
            best = Some((r, x));
        }
    }
    best.map(|b| b.0)
}

fn cold_build(obs: &[ColdObs], gust: &HashMap<String, f64>) -> Option<Value> {
    let all: BTreeSet<&str> = obs
        .iter()
        .filter(|o| o.2.is_some())
        .map(|o| o.1.as_str())
        .collect();
    let Some(&last) = all.last() else {
        return Some(json!({"tm": null, "n": 0, "rows": []}));
    };
    let days = days_back(head(last, 10))?;
    let (today, yday) = (days[0].as_str(), days[1].as_str());
    let span: Vec<&str> = all
        .iter()
        .copied()
        .skip(all.len().saturating_sub(SPAN))
        .collect();

    let mut order: Vec<&str> = Vec::new();
    let mut st: HashMap<&str, Stn> = HashMap::new();
    for (stn, tm, ta, ws, hm) in obs {
        let s = st.entry(stn).or_insert_with(|| {
            order.push(stn);
            Stn::default()
        });
        if let Some(t) = ta.filter(|t| -50.0 < *t && *t < 50.0) {
            s.ta.insert(tm, t);
        }
        if let Some(h) = hm.filter(|h| (0.0..=100.0).contains(h)) {
            s.hm.entry(head(tm, 10)).or_default().push(h);
        }
        if tm == last {
            s.now = Some((*ta, *ws, *hm));
        }
    }

    // 아침(0~9시) 최저 — 시각 칸이 두 자리 숫자가 아니면 파이썬 판 int() 가 다르게 굴 수 있어 넘긴다
    let morning = |s: &Stn, day: &str| -> Option<Option<f64>> {
        let mut v: Option<f64> = None;
        for (tm, t) in &s.ta {
            if head(tm, 10) != day {
                continue;
            }
            let hh = tm.chars().skip(11).take(2).collect::<String>();
            if hh.len() != 2 || !hh.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if hh.parse::<u32>().ok()? <= MORNING {
                v = Some(v.map_or(*t, |m| m.min(*t)));
            }
        }
        Some(v)
    };

    let mut by: HashMap<&str, Vec<ColdRow>> = HashMap::new();
    let mut n = 0;
    for stn in &order {
        let s = &st[stn];
        let Some((Some(ta), ws, hm_now)) = s.now else {
            continue;
        };
        n += 1;
        let (tmin, tmin_y) = (morning(s, today)?, morning(s, yday)?);
        let means: Vec<Option<f64>> = days
            .iter()
            .map(|d| {
                s.hm.get(d.as_str())
                    .map(|v| round1(v.iter().sum::<f64>() / v.len() as f64))
            })
            .collect();
        by.entry(STN[*stn].1.as_str()).or_default().push(ColdRow {
            stn,
            ta,
            feel: feel(ta, ws),
            ws,
            wss: gust.get(*stn).copied(),
            hm: hm_now,
            he: effective_hm(&means),
            tmin,
            drop: tmin.zip(tmin_y).map(|(t, y)| round1(y - t)),
            d: span.iter().map(|t| s.ta.get(t).copied()).collect(),
        });
    }

    let lo = |a: f64, b: f64| a < b;
    let hi = |a: f64, b: f64| a > b;
    let rows: Vec<Value> = ORDER
        .iter()
        .filter_map(|sig| {
            let v = by.get(sig).filter(|v| !v.is_empty())?;
            let c = pick(v, |r| Some(r.ta), lo)?;
            let f = pick(v, |r| Some(r.feel), lo);
            let w = pick(v, |r| r.ws, hi);
            let g = pick(v, |r| r.wss, hi);
            let h = pick(v, |r| r.he, lo);
            let m = pick(v, |r| r.tmin, lo);
            let dr = pick(v, |r| r.drop, hi);
            let hm = pick(v, |r| r.hm, lo).and_then(|r| r.hm);
            let d: Vec<Option<f64>> = (0..span.len())
                .map(|i| v.iter().filter_map(|r| r.d[i]).reduce(f64::min))
                .collect();
            let (ws, wss, he) = (
                w.and_then(|r| r.ws),
                g.and_then(|r| r.wss),
                h.and_then(|r| r.he),
            );
            let (tmin, drop) = (m.and_then(|r| r.tmin), dr.and_then(|r| r.drop));
            Some(json!({
                "sigun": sig, "stn": name(c.stn), "ta": c.ta,
                "feel": f.map(|r| r.feel), "ws": ws, "ws_stn": w.map(|r| name(r.stn)),
                "wss": wss, "hm": hm, "he": he, "he_stn": h.map(|r| name(r.stn)),
                "tmin": tmin, "drop": drop, "d": d,
                "lv": levels(tmin, drop, ws, wss, he),
            }))
        })
        .collect();
    let he_ready = rows.iter().any(|r| !r["he"].is_null());
    Some(json!({"tm": last, "n": n, "rows": rows, "he_ready": he_ready}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_back() {
        assert_eq!(
            days_back("2024-03-02").unwrap(),
            [
                "2024-03-02",
                "2024-03-01",
                "2024-02-29",
                "2024-02-28",
                "2024-02-27"
            ]
        );
        assert_eq!(days_back("2026-01-02").unwrap()[3], "2025-12-30");
        for bad in [
            "2026-02-30",
            "2026-1-05",
            "0999-01-01",
            "2026-13-01",
            "abcd-ef-gh",
        ] {
            assert!(days_back(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn feel_and_humidity() {
        assert_eq!(feel(12.0, Some(5.0)), 12.0);
        assert_eq!(feel(0.0, Some(1.0)), 0.0);
        assert_eq!(feel(0.0, None), 0.0);
        // python3: round(13.12 + 0.6215*-3 - 11.37*(5*3.6)**0.16 + 0.3965*(5*3.6)**0.16*-3, 1)
        assert_eq!(feel(-3.0, Some(5.0)), -8.7);
        assert_eq!(effective_hm(&[Some(50.0); 5]), Some(41.6));
        assert_eq!(
            effective_hm(&[Some(50.0), None, Some(1.0), Some(1.0), Some(1.0)]),
            None
        );
    }
}
