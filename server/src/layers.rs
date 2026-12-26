//! 지도 · 게시판 읽기 경로 — 파이썬 판 DB · state 파일을 그대로 읽어 내주는 것들.
//!
//! - GET /api/snow — snow.latest(): 가장 새 적설 스냅샷 + 지점마다 그 시각의 기온(ta)
//! - GET /api/bangjae — queries.bangjae_rain(): 스방 시군 평균 강수량
//! - GET /api/posts · /api/posts/popup — posts.all_posts · popups
//! - GET /api/sansatai/history — sansatai.history · risk_history
//! - GET /api/safety/flood — state/cache/safety_flood.json 그대로
//! - GET /api/slide/vuln — data/geo/slide_vuln.json(사본) 그대로

use std::{collections::HashMap, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use chrono::{NaiveDateTime, TimeDelta};
use rusqlite::{Connection, OptionalExtension, types::Value as Sql};
use serde_json::{Map, Value, json};

use crate::{
    AppState, ported,
    pyval::{cell, query_one, row, sql_truthy},
};

/// server/data/geo/slide_vuln.json(이 저장소가 원본, 바이너리에 넣는다).
const SLIDE_VULN: &str = include_str!("../data/geo/slide_vuln.json");

fn no_store(v: &Value) -> Response {
    let mut res = ported::json(v);
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn raw_json(body: String) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

// ── 적설 ────────────────────────────────────────────────────────────

pub async fn snow(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        let Some(mut v) = snow_latest(con)? else {
            return Ok(None);
        };
        snow_ta(con, &mut v)?;
        Ok(Some(no_store(&v)))
    })
    .await
}

/// 적설 지점마다 그 시각의 기온 `ta`(℃)와 그 값의 정시 `ta_tm`.
/// 정시 관측(obs_hourly)은 적설보다 몇 분 늦게 들어온다 — 아직 없으면 두 시간 전까지의 가장 새 값을,
/// 그보다 묵은 값은 붙이지 않는다(지금 어는지 보려는 값이다).
fn snow_ta(con: &Connection, v: &mut Value) -> rusqlite::Result<()> {
    let at = v
        .get("tm")
        .and_then(Value::as_str)
        .and_then(|t| NaiveDateTime::parse_from_str(t, "%Y%m%d%H%M").ok());
    let Some((at, list)) = at.zip(v.get_mut("stations").and_then(Value::as_array_mut)) else {
        return Ok(());
    };
    let hour = |h| {
        (at - TimeDelta::hours(h))
            .format("%Y-%m-%d %H:00")
            .to_string()
    };
    let mut ta: HashMap<String, (String, f64)> = HashMap::new();
    let mut q = con.prepare(
        "SELECT stn, tm, ta FROM obs_hourly \
         WHERE ta IS NOT NULL AND tm >= ?1 AND tm <= ?2 ORDER BY tm",
    )?;
    for r in q.query_map([hour(2), hour(0)], |r| {
        Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))
    })? {
        let (stn, x): (String, (String, f64)) = r?;
        if -50.0 < x.1 && x.1 < 60.0 {
            ta.insert(stn, x); // 시각 차례라 새 값이 남는다
        }
    }
    for s in list.iter_mut().filter_map(Value::as_object_mut) {
        let got = s.get("stn").and_then(Value::as_str).and_then(|n| ta.get(n));
        if let Some((tm, t)) = got {
            s.insert("ta".into(), json!(t));
            s.insert("ta_tm".into(), json!(tm));
        }
    }
    Ok(())
}

pub(crate) fn snow_latest(con: &Connection) -> anyhow::Result<Option<Value>> {
    let got = con
        .query_row(
            "SELECT fetched_at, payload FROM snapshot WHERE kind='snow' ORDER BY base_time DESC LIMIT 1",
            [],
            |r| Ok((cell(r.get_ref(0)?), r.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((fetched_at, payload)) = got else {
        return Ok(Some(json!({
            "active": false, "stations": [], "siguns": {}, "alert": [], "fetched_at": null,
        })));
    };
    // {**data, "fetched_at": …} — data 가 묶음이 아니거나 serde 가 못 읽으면(NaN 등) 파이썬 판으로
    let (Some(fetched_at), Ok(Value::Object(mut data))) =
        (fetched_at, serde_json::from_str::<Value>(&payload))
    else {
        return Ok(None);
    };
    data.insert("fetched_at".into(), fetched_at);
    Ok(Some(Value::Object(data)))
}

// ── 스방 ────────────────────────────────────────────────────────────

pub async fn bangjae(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(bangjae_rain(con)?.map(|v| ported::json(&v)))
    })
    .await
}

/// `GET /api/bangjae/state` — 스방 수집 진행(이 PC 가 모을 때만 on=true)
pub async fn bangjae_state() -> Response {
    ported::json(&gn_collect::bangjae::progress())
}

pub(crate) fn bangjae_rain(con: &Connection) -> anyhow::Result<Option<Value>> {
    let tm: Sql = con.query_row("SELECT MAX(tm) AS t FROM bangjae_rain", [], |r| r.get(0))?;
    if !sql_truthy(&tm) {
        return Ok(Some(
            json!({"tm": null, "period": null, "source": "경남 AWS", "rows": []}),
        ));
    }
    let Some(tm_json) = cell((&tm).into()) else {
        return Ok(None);
    };
    let got = con
        .prepare(
            "SELECT sigun, mm, daw_name, daw_mm, fr, to_date, hour, fetched_at \
             FROM bangjae_rain WHERE tm=?1 ORDER BY mm DESC, sigun",
        )?
        .query_map([&tm], |r| {
            Ok(row(r)?.zip(Some(sql_truthy(&r.get::<_, Sql>(2)?))))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let Some(got) = got.into_iter().collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    let first = got.first().map(|(r, _)| r);
    let rows: Vec<Value> = got
        .iter()
        .map(|(r, has_daw)| {
            json!({"sigun": r["sigun"], "mm": r["mm"],
                   "daw": has_daw.then(|| json!({"name": r["daw_name"], "mm": r["daw_mm"]}))})
        })
        .collect();
    Ok(Some(json!({
        "tm": tm_json,
        "fetched_at": first.map(|r| &r["fetched_at"]),
        "period": first.map(|r| json!({"fr": r["fr"], "to": r["to_date"], "hour": r["hour"]})),
        "source": "경남 AWS(경남 스마트 통합 방재시스템) 시군 평균",
        "rows": rows,
    })))
}

// ── 게시판 ──────────────────────────────────────────────────────────

/// 파이썬 판 posts.STATUS
const STATUS: [(&str, &str); 4] = [
    ("open", "접수"),
    ("doing", "작업 중"),
    ("done", "반영함"),
    ("no", "보류"),
];
const POST_COLS: &str =
    "SELECT id, kind, title, body, author, created, status, reply, popup, updated FROM post";

pub async fn posts(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        let Some(rows) = post_rows(
            con,
            &format!("{POST_COLS} WHERE gone=0 ORDER BY id DESC LIMIT 300"),
        )?
        else {
            return Ok(None);
        };
        let of = |k: &str| -> Vec<Value> {
            rows.iter()
                .filter(|r| r["kind"] == k)
                .cloned()
                .map(Value::Object)
                .collect()
        };
        let status: Map<String, Value> = STATUS
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).into()))
            .collect();
        Ok(Some(no_store(
            &json!({"notice": of("notice"), "request": of("request"), "status": status}),
        )))
    })
    .await
}

pub async fn popups(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        let sql = format!(
            "{POST_COLS} WHERE gone=0 AND kind='notice' AND popup=1 ORDER BY id DESC LIMIT 5"
        );
        Ok(post_rows(con, &sql)?.map(|rows| no_store(&json!({"rows": rows}))))
    })
    .await
}

/// 파이썬 판 posts._row — popup 은 참 · 거짓, status_name 을 붙인다.
pub(crate) fn post_rows(
    con: &Connection,
    sql: &str,
) -> rusqlite::Result<Option<Vec<Map<String, Value>>>> {
    let got = con
        .prepare(sql)?
        .query_map([], |r| {
            Ok(row(r)?.zip(Some(sql_truthy(&r.get::<_, Sql>(8)?))))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(got
        .into_iter()
        .map(|o| {
            o.map(|(mut d, popup)| {
                d.insert("popup".into(), popup.into());
                let name = match &d["status"] {
                    Value::String(s) => STATUS
                        .iter()
                        .find(|(k, _)| k == s)
                        .map_or_else(|| s.clone().into(), |(_, n)| (*n).into()),
                    v => v.clone(),
                };
                d.insert("status_name".into(), name);
                d
            })
        })
        .collect())
}

// ── 산사태 이력 ─────────────────────────────────────────────────────

pub async fn sansatai_history(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |_, con| {
        let q = query.as_deref();
        // 둘 다 하나씩, 모양이 맞을 때만 — 빠짐 · 틀림(422)은 파이썬 판
        let (Some(Some(fr)), Some(Some(to))) = (query_one(q, "fr"), query_one(q, "to")) else {
            return Ok(None);
        };
        if !(hour_or_day(&fr) && hour_or_day(&to)) {
            return Ok(None);
        }
        let f = if fr.len() > 10 { fr } else { fr + " 00" };
        let t = if to.len() > 10 { to } else { to + " 23" };
        let compact = |s: &str| s.replace(['-', ' '], "");
        let (Some(pred), Some(risk)) = (
            history(con, &f, &t)?,
            risk_history(con, &compact(&f), &compact(&t))?,
        ) else {
            return Ok(None);
        };
        Ok(Some(ported::json(&json!({"pred": pred, "risk": risk}))))
    })
    .await
}

/// `^\d{4}-\d\d-\d\d( \d\d)?$` 중 ASCII 숫자만(유니코드 숫자 · 끝 줄바꿈은 파이썬 판이 따진다)
fn hour_or_day(s: &str) -> bool {
    let b = s.as_bytes();
    let d = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    matches!(b.len(), 10 | 13)
        && d(0..4)
        && b[4] == b'-'
        && d(5..7)
        && b[7] == b'-'
        && d(8..10)
        && (b.len() == 10 || (b[10] == b' ' && d(11..13)))
}

fn history(con: &Connection, fr: &str, to: &str) -> rusqlite::Result<Option<Vec<Value>>> {
    let got = con
        .prepare(
            "SELECT * FROM sansatai_pred WHERE anal BETWEEN ?1 AND ?2 ORDER BY anal, sigun, kind",
        )?
        .query_map([fr, to], |r| Ok(row(r)?.zip(Some(r.get::<_, Sql>("emd")?))))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(got
        .into_iter()
        .map(|o| {
            let (mut d, emd) = o?;
            let list: Vec<&str> = match &emd {
                Sql::Text(s) if !s.is_empty() => s.split(',').collect(),
                e if !sql_truthy(e) => Vec::new(),
                _ => return None, // 글자가 아닌 참 값 — 파이썬 판 .split 오류
            };
            d.insert("emd".into(), list.into());
            Some(Value::Object(d))
        })
        .collect())
}

fn risk_history(con: &Connection, fr: &str, to: &str) -> rusqlite::Result<Option<Vec<Value>>> {
    let got = con
        .prepare(
            "SELECT anal, gn, sigun FROM sansatai_risk WHERE anal BETWEEN ?1 AND ?2 ORDER BY anal",
        )?
        .query_map([fr, to], |r| {
            Ok((
                cell(r.get_ref(0)?),
                r.get::<_, Sql>(1)?,
                r.get::<_, Sql>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let load = |v: &Sql| match v {
        Sql::Text(s) => serde_json::from_str::<Value>(s).ok(),
        _ => None,
    };
    Ok(got
        .into_iter()
        .map(|(anal, gn, sigun)| {
            Some(json!({"anal": anal?, "gn": load(&gn)?, "sigun": load(&sigun)?}))
        })
        .collect())
}

// ── 파일 그대로 ─────────────────────────────────────────────────────

pub async fn flood(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |db, _| {
        let body = match std::fs::read(db.cache.join("safety_flood.json")) {
            // read_text("utf-8") — 줄바꿈을 \n 으로 바꿔 읽는다. 깨진 글자는 파이썬 판 500
            Ok(b) => match String::from_utf8(b) {
                Ok(s) => s.replace("\r\n", "\n").replace('\r', "\n"),
                Err(_) => return Ok(None),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "[]".to_owned(),
            // 권한 등 — 파이썬 판(다른 사용자)은 읽을 수 있을지 모른다
            Err(_) => return Ok(None),
        };
        Ok(Some(raw_json(body)))
    })
    .await
}

pub async fn slide_vuln(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, _| {
        Ok(Some(raw_json(SLIDE_VULN.to_owned())))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_gets_temperature() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE obs_hourly (stn TEXT, tm TEXT, ta REAL);
             INSERT INTO obs_hourly VALUES
               ('935', '2026-12-21 00:00', 0.9), ('935', '2026-12-21 01:00', 0.3),
               ('872', '2026-12-20 23:00', -8.0), ('872', '2026-12-21 01:00', NULL),
               ('284', '2026-12-20 22:00', -2.7), ('946', '2026-12-21 02:00', -4.4),
               ('285', '2026-12-21 01:00', -99.9);",
        )
        .unwrap();
        let mut v = json!({"tm": "202612210100", "stations": [
            {"stn": "935"}, {"stn": "872"}, {"stn": "284"}, {"stn": "946"}, {"stn": "285"}]});
        snow_ta(&con, &mut v).unwrap();
        let s = &v["stations"];
        assert_eq!(
            (&s[0]["ta"], &s[0]["ta_tm"]),
            (&json!(0.3), &json!("2026-12-21 01:00"))
        );
        // 그 시각 값이 없으면 두 시간 전까지의 새 값 — 자정을 넘어도
        assert_eq!(
            (&s[1]["ta"], &s[1]["ta_tm"]),
            (&json!(-8.0), &json!("2026-12-20 23:00"))
        );
        // 더 묵은 값 · 적설보다 나중 값 · 엉뚱한 값은 붙이지 않는다
        for i in 2..5 {
            assert!(s[i].get("ta").is_none(), "{}", s[i]);
        }
        // 눈이 없을 때의 빈 답(시각 없음)은 그대로
        let empty = json!({"active": false, "stations": [], "fetched_at": null});
        let mut v = empty.clone();
        snow_ta(&con, &mut v).unwrap();
        assert_eq!(v, empty);
    }

    #[test]
    fn slide_vuln_parses() {
        // server/data/geo/slide_vuln.json — 이 저장소가 원본이다
        assert!(serde_json::from_str::<Value>(SLIDE_VULN).is_ok());
    }

    #[test]
    fn history_params() {
        for ok in ["2026-01-02", "2026-01-02 05"] {
            assert!(hour_or_day(ok), "{ok}");
        }
        for bad in [
            "2026-1-02",
            "2026-01-02 5",
            "2026-01-02T05",
            "2026-01-02 05\n",
            "２026-01-02",
            "",
        ] {
            assert!(!hour_or_day(bad), "{bad}");
        }
    }
}
