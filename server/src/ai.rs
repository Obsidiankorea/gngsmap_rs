//! 상황판단 모드 읽기 중 계산 · 위키 없이 DB 만 읽는 둘 — 파이썬 판 main.api_ai_decisions · api_ai_shrt_emd.
//!
//! - GET /api/ai/decisions?sigun=&limit= — 판단 기록(지운 것 빼고) 새것부터
//! - GET /api/ai/shrt_emd?sigun=&start= — queries.short_emd: 읍면동별 단기예보 1시간 강수(start 뒤 ~ 내일 24시)
//!
//! 쿼리 값이 둘 이상 · 빠짐(422) · 정수 모양이 애매함 · 깨진 %XX 면 넘긴다.

use std::{collections::HashMap, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use chrono::{Duration, NaiveDateTime};
use rusqlite::{Connection, OptionalExtension, types::Value as Sql};
use serde_json::{Map, Value, json};

use crate::{
    AppState, clock, ported,
    pyval::{cell, plain_int, query_one, row},
    regions::SIGUN_EMD,
};

/// 쿼리 값 하나 — 둘 이상이거나 깨진 %XX(대체 글자)면 None.
fn param(query: Option<&str>, key: &str) -> Option<Option<String>> {
    query_one(query, key).filter(|v| v.as_deref().is_none_or(|s| !s.contains('\u{fffd}')))
}

// ── 판단 기록 ───────────────────────────────────────────────────────

pub async fn decisions(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let query = req.uri().query().map(str::to_owned);
    ported::read(app, peer, req, move |_, con| {
        let q = query.as_deref();
        let (Some(sigun), Some(limit)) = (param(q, "sigun"), param(q, "limit")) else {
            return Ok(None);
        };
        let limit = match limit {
            None => 50,
            Some(s) => match plain_int(&s) {
                Some(n) => n,
                None => return Ok(None),
            },
        };
        Ok(decision_rows(con, sigun.as_deref(), limit)?.map(|v| ported::json(&v)))
    })
    .await
}

pub(crate) fn decision_rows(
    con: &Connection,
    sigun: Option<&str>,
    limit: i64,
) -> rusqlite::Result<Option<Value>> {
    let limit = limit.clamp(1, 500);
    let mut sql = "SELECT * FROM decision WHERE gone IS NULL".to_owned();
    let mut args: Vec<Sql> = Vec::new();
    // `if sigun:` — 빈 글은 거르지 않는다
    if let Some(s) = sigun.filter(|s| !s.is_empty()) {
        sql.push_str(" AND sigun=?");
        args.push(Sql::Text(s.to_owned()));
    }
    sql.push_str(" ORDER BY id DESC LIMIT ?");
    args.push(Sql::Integer(limit));
    let got = con
        .prepare(&sql)?
        .query_map(rusqlite::params_from_iter(args), row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // 못 옮기는 칸(inf · 바이트)이 하나라도 있으면 넘긴다
    Ok(got
        .into_iter()
        .map(|r| r.map(Value::Object))
        .collect::<Option<Vec<_>>>()
        .map(|rows| json!({"rows": rows})))
}

// ── 읍면동 단기예보 ─────────────────────────────────────────────────

pub async fn shrt_emd(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let query = req.uri().query().map(str::to_owned);
    ported::read(app, peer, req, move |_, con| {
        let q = query.as_deref();
        // 둘 다 꼭 있어야 한다(없으면 파이썬 판 422)
        let (Some(Some(sigun)), Some(Some(start))) = (param(q, "sigun"), param(q, "start")) else {
            return Ok(None);
        };
        Ok(short_emd(con, &sigun, &start, clock::now())?.map(|v| ported::json(&v)))
    })
    .await
}

/// 파이썬 `t[a:b]` — ASCII 글에서만 부른다.
fn sl(t: &str, a: usize, b: usize) -> &str {
    &t[a.min(t.len())..b.min(t.len())]
}

pub(crate) fn short_emd(
    con: &Connection,
    sigun: &str,
    start: &str,
    now: NaiveDateTime,
) -> rusqlite::Result<Option<Value>> {
    let mut xy: HashMap<(i64, i64), Vec<&str>> = HashMap::new();
    for (c, emd) in SIGUN_EMD.get(sigun).into_iter().flatten() {
        xy.entry(*c).or_default().push(emd);
    }
    let d0 = now.date().and_time(chrono::NaiveTime::MIN);
    let end = (d0 + Duration::days(2)).format("%Y%m%d%H").to_string();
    let pick = |sql: &str| con.query_row(sql, [], |r| r.get::<_, Sql>(0)).optional();
    let run = match pick(
        "SELECT tmfc FROM fcst_short_run WHERE complete=1 ORDER BY tmfc DESC LIMIT 1",
    )? {
        Some(t) => Some(t),
        None => pick("SELECT tmfc FROM fcst_short_run ORDER BY tmfc DESC LIMIT 1")?,
    };
    let Some(run) = run.filter(|_| !xy.is_empty()) else {
        return Ok(Some(json!({"tmfc": null, "labels": [], "emd": {}})));
    };
    let Some(tmfc) = cell((&run).into()) else {
        return Ok(None);
    };
    let got = con
        .prepare(
            "SELECT tmef, x, y, val FROM fcst_short WHERE tmfc=?1 AND var='PCP' AND tmef>?2 AND tmef<=?3",
        )?
        .query_map(
            rusqlite::params![run, start, end],
            |r| Ok((r.get::<_, Sql>(0)?, r.get::<_, Sql>(1)?, r.get::<_, Sql>(2)?, r.get::<_, Sql>(3)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = Vec::with_capacity(got.len());
    for (tmef, x, y, val) in got {
        // 글자 시각 · 정수 칸 · 숫자(또는 빈) 값만 — 그 밖은 파이썬 판 셈(정렬 · 자르기 · 칸 짝짓기)이 애매하다
        let (Sql::Text(tmef), Sql::Integer(x), Sql::Integer(y)) = (tmef, x, y) else {
            return Ok(None);
        };
        if !tmef.is_ascii() {
            return Ok(None);
        }
        // r["val"] or 0.0
        let val = match val {
            Sql::Null => json!(0.0),
            Sql::Integer(0) => json!(0.0),
            Sql::Integer(i) => json!(i),
            Sql::Real(0.0) => json!(0.0),
            Sql::Real(f) if f.is_finite() => json!(f),
            _ => return Ok(None),
        };
        rows.push((tmef, (x, y), val));
    }
    let mut tmefs: Vec<String> = rows.iter().map(|(t, _, _)| t.clone()).collect();
    tmefs.sort();
    tmefs.dedup();
    let idx: HashMap<&str, usize> = tmefs
        .iter()
        .enumerate()
        .map(|(i, t)| (t.as_str(), i))
        .collect();
    let mut emd: Map<String, Value> = Map::new();
    for (tmef, c, val) in &rows {
        for name in xy.get(c).into_iter().flatten() {
            let slot = emd
                .entry(*name)
                .or_insert_with(|| Value::Array(vec![json!(0.0); tmefs.len()]));
            if let Value::Array(a) = slot {
                a[idx[tmef.as_str()]] = val.clone();
            }
        }
    }
    let today = d0.format("%Y%m%d").to_string();
    let tomorrow = (d0 + Duration::days(1)).format("%Y%m%d").to_string();
    let labels: Vec<String> = tmefs
        .iter()
        .map(|t| {
            let day = match sl(t, 0, 8) {
                d if d == today => String::new(),
                d if d == tomorrow => "내일 ".to_owned(),
                _ => format!("{}일 ", sl(t, 6, 8)),
            };
            format!("{day}{}", sl(t, 8, 10))
        })
        .collect();
    Ok(Some(
        json!({"tmfc": tmfc, "tmefs": tmefs, "labels": labels, "emd": emd}),
    ))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDateTime;
    use rusqlite::Connection;
    use serde_json::json;

    use super::{decision_rows, short_emd};
    use crate::regions::SIGUN_EMD;

    #[test]
    fn decisions() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE decision (id INTEGER PRIMARY KEY AUTOINCREMENT, at TEXT NOT NULL, sigun TEXT NOT NULL,
               emd TEXT, fam TEXT, stage TEXT, act TEXT NOT NULL, pct INTEGER, eta TEXT, note TEXT, who TEXT, gone TEXT);
             INSERT INTO decision (at, sigun, act, pct) VALUES ('a', '창원', '메모', 90), ('b', '거제', '보류', NULL),
               ('c', '창원', '지움', NULL);
             UPDATE decision SET gone='x' WHERE id=3;",
        )
        .unwrap();
        let ids = |v: serde_json::Value| -> Vec<i64> {
            v["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].as_i64().unwrap())
                .collect()
        };
        assert_eq!(ids(decision_rows(&con, None, 50).unwrap().unwrap()), [2, 1]);
        assert_eq!(
            ids(decision_rows(&con, Some(""), -5).unwrap().unwrap()),
            [2]
        );
        assert_eq!(
            ids(decision_rows(&con, Some("창원"), 9999).unwrap().unwrap()),
            [1]
        );
        let one = decision_rows(&con, Some("창원"), 1).unwrap().unwrap();
        assert_eq!(one["rows"][0]["pct"], 90);
        assert_eq!(one["rows"][0]["gone"], json!(null));
    }

    #[test]
    fn short_emd_rows() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE fcst_short (tmfc TEXT, tmef TEXT, var TEXT, x INTEGER, y INTEGER, val REAL, fetched_at TEXT);
             CREATE TABLE fcst_short_run (tmfc TEXT PRIMARY KEY, complete INTEGER, fetched_at TEXT);",
        )
        .unwrap();
        let now = NaiveDateTime::parse_from_str("2026-07-01 14:37", "%Y-%m-%d %H:%M").unwrap();
        let empty = json!({"tmfc": null, "labels": [], "emd": {}});
        assert_eq!(
            short_emd(&con, "창원", "2026070100", now).unwrap().unwrap(),
            empty
        );
        con.execute_batch(
            "INSERT INTO fcst_short_run VALUES ('2026070111', 0, 'x'), ('2026070108', 1, 'x');",
        )
        .unwrap();
        assert_eq!(
            short_emd(&con, "없는시군", "2026070100", now)
                .unwrap()
                .unwrap(),
            empty
        );
        let ((x, y), name) = &SIGUN_EMD["창원"][0];
        for (tmef, val) in [
            ("2026070115", "1.5"),
            ("2026070203", "NULL"),
            ("2026070300", "2"),
            ("2026070301", "9"),
        ] {
            con.execute(
                &format!(
                    "INSERT INTO fcst_short VALUES ('2026070108', ?1, 'PCP', ?2, ?3, {val}, 'x')"
                ),
                rusqlite::params![tmef, x, y],
            )
            .unwrap();
        }
        let got = short_emd(&con, "창원", "2026070114", now).unwrap().unwrap();
        assert_eq!(got["tmfc"], "2026070108", "다 받은 발표분");
        assert_eq!(
            got["tmefs"],
            json!(["2026070115", "2026070203", "2026070300"])
        );
        assert_eq!(got["labels"], json!(["15", "내일 03", "03일 00"]));
        assert_eq!(got["emd"][name], json!([1.5, 0.0, 2.0]));
        con.execute_batch("UPDATE fcst_short SET x='a' WHERE tmef='2026070115'")
            .unwrap();
        assert_eq!(short_emd(&con, "창원", "2026070114", now).unwrap(), None);
    }
}
