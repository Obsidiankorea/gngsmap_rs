//! GET /api/minute — 파이썬 판 queries.minute_top: 지금 가장 세게 오는 곳(15분 · 60분 상위).

use std::{collections::HashMap, net::SocketAddr, sync::LazyLock};

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    response::Response,
};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::{AppState, ported, sites::Off};

/// server/data/aws_stations.json(이 저장소가 원본, 바이너리에 넣는다).
pub(crate) const STATIONS_JSON: &str = include_str!("../data/aws_stations.json");

/// 지점번호 → (이름, 시군)
static STATIONS: LazyLock<HashMap<String, (String, String)>> = LazyLock::new(|| {
    let v: Value = serde_json::from_str(STATIONS_JSON).unwrap_or_default();
    let text = |s: &Value, k: &str| s[k].as_str().unwrap_or_default().to_owned();
    v["stations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| (text(s, "stn"), (text(s, "name"), text(s, "sigun"))))
        .collect()
});

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |_, con| {
        let Some(n) = count(query.as_deref()) else {
            return Ok(None); // 422 등은 파이썬 판이 만든다
        };
        Ok(top_both(con, n)?.map(|v| ported::json(&v)))
    })
    .await
}

/// `n` — 없으면 8, 1~20 의 숫자만, 또는 `all`(경남 매분자료 지점 전부 — 모바일 시군별 60분 · 15분의 지점 기준).
/// 그 밖(부호 · 인코딩 · 범위 밖)은 None. 여럿이면 마지막 것.
fn count(query: Option<&str>) -> Option<usize> {
    let q = query.unwrap_or("");
    if q.contains(['%', '+']) {
        return None;
    }
    let last = q
        .split('&')
        .map(|kv| kv.split_once('=').unwrap_or((kv, "")))
        .filter(|(k, _)| *k == "n")
        .map(|(_, v)| v)
        .next_back();
    match last {
        None => Some(8),
        Some("all") => Some(usize::MAX),
        Some(v) if v.bytes().all(|b| b.is_ascii_digit()) => {
            v.parse().ok().filter(|n| (1..=20).contains(n))
        }
        Some(_) => None,
    }
}

/// 그 값이 **실제로 든** 가장 최근 시각의 상위 n곳. `key` 는 아래 두 칸 이름만 온다.
fn top(
    con: &Connection,
    key: &'static str,
    n: usize,
    off: &Off,
) -> rusqlite::Result<(Option<String>, Vec<Value>)> {
    let tm: Option<String> = con.query_row(
        &format!("SELECT MAX(tm) AS tm FROM obs_minute WHERE {key} IS NOT NULL AND quality='ok'"),
        [],
        |r| r.get(0),
    )?;
    let Some(tm) = tm.filter(|t| !t.is_empty()) else {
        return Ok((None, Vec::new()));
    };
    let mut rows = con
        .prepare(&format!(
            "SELECT stn, {key} FROM obs_minute WHERE tm=?1 AND quality='ok'"
        ))?
        .query_map([&tm], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter_map(|(stn, mm)| mm.map(|mm| (stn, mm)))
        .filter(|(stn, _)| !off.contains(stn))
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)); // 안정 정렬(파이썬과 같게)
    let out = rows
        .into_iter()
        .take(n)
        .map(|(stn, mm)| {
            let (name, sigun) = STATIONS
                .get(&stn)
                .map_or((stn.as_str(), ""), |(n, s)| (n.as_str(), s.as_str()));
            // rep — 그 시군 대표지점이면 true(모바일 '시군 대표지점' 기준)
            json!({"stn": stn, "name": name, "sigun": sigun, "mm": mm, "rep": crate::regions::is_rep(sigun, &stn)})
        })
        .collect();
    Ok((Some(tm), out))
}

fn top_both(con: &Connection, n: usize) -> rusqlite::Result<Option<Value>> {
    // 설정 모양이 이상하면(파이썬 판은 오류) 파이썬 판으로
    let Some(off) = Off::load(con)? else {
        return Ok(None);
    };
    let (tm15, r15) = top(con, "rn_15m", n, &off)?;
    let (tm60, r60) = top(con, "rn_60m", n, &off)?;
    let clock = |t: &Option<String>| {
        t.as_ref()
            .map(|t| t.chars().skip(11).take(5).collect::<String>())
    };
    let newest = tm15.clone().max(tm60.clone());
    Ok(Some(
        // at — 날짜까지 든 시각. tm 은 시 · 분뿐이라 하루 넘게 끊겨도 화면이 묵은 줄 몰랐다(tm 은 폰 · 옛 화면이 그대로 쓴다)
        json!({"tm": clock(&newest), "at": newest, "n": if n == usize::MAX { json!("all") } else { json!(n) }, "src": "기상청 매분자료",
              "tm15": clock(&tm15), "tm60": clock(&tm60), "r15": r15, "r60": r60}),
    ))
}

#[cfg(test)]
mod tests {
    use super::{STATIONS, STATIONS_JSON, count, top_both};

    #[test]
    fn at_has_date() {
        let con = rusqlite::Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE setting (key TEXT, value TEXT);
             CREATE TABLE obs_minute(stn TEXT, tm TEXT, rn_15m REAL, rn_60m REAL, quality TEXT);",
        )
        .unwrap();
        // 한 줄도 없으면 시각도 없다 — 화면이 '비 없음'과 가른다
        let v = top_both(&con, 20).unwrap().unwrap();
        assert!(v["at"].is_null() && v["tm"].is_null());
        assert_eq!(v["r60"].as_array().unwrap().len(), 0);
        con.execute_batch(
            "INSERT INTO obs_minute VALUES('155','2026-12-26 17:16',0.5,1.5,'ok');
             INSERT INTO obs_minute VALUES('155','2026-12-26 17:17',0.0,1.0,'ok');",
        )
        .unwrap();
        let v = top_both(&con, 20).unwrap().unwrap();
        assert_eq!(v["at"], "2026-12-26 17:17");
        // 있던 칸은 그대로
        for k in ["tm", "tm15", "tm60"] {
            assert_eq!(v[k], "17:17", "{k}");
        }
        assert_eq!(v["r60"][0]["mm"], 1.0);
    }

    #[test]
    fn stations_parse() {
        // server/data/aws_stations.json — 이 저장소가 원본이다
        let v: serde_json::Value = serde_json::from_str(STATIONS_JSON).unwrap();
        assert!(v.as_object().is_some_and(|o| !o.is_empty()));
        assert!(STATIONS.contains_key("155"));
    }

    #[test]
    fn count_param() {
        assert_eq!(count(None), Some(8));
        assert_eq!(count(Some("x=1")), Some(8));
        assert_eq!(count(Some("n=3&n=20")), Some(20));
        // 전부 — 모바일 지점 기준(시군별 다우 · 대표 · 시군 상관없이)
        assert_eq!(count(Some("n=all")), Some(usize::MAX));
        assert_eq!(count(Some("n=all&n=3")), Some(3));
        for q in [
            "n=0", "n=21", "n=", "n", "n=-1", "n=+3", "n=a", "n=%33", "n=ALL", "n=all1",
        ] {
            assert_eq!(count(Some(q)), None, "{q}");
        }
    }
}
