//! GET /api/alerts — 파이썬 판 queries.alerts(): 가장 새 특보 스냅샷.

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::{AppState, ported};

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(Some(ported::json(&latest(con)?)))
    })
    .await
}

fn latest(con: &Connection) -> anyhow::Result<Value> {
    let row = con
        .query_row(
            "SELECT base_time, fetched_at, payload FROM snapshot WHERE kind='alerts' \
             ORDER BY base_time DESC LIMIT 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    Ok(match row {
        Some((base_time, fetched_at, payload)) => json!({
            "base_time": base_time,
            "fetched_at": fetched_at,
            "data": serde_json::from_str::<Value>(&payload)?,
        }),
        None => json!({
            "base_time": null,
            "fetched_at": null,
            "data": {"groups": [], "pending": []},
        }),
    })
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue, header};
    use rusqlite::Connection;
    use serde_json::json;

    use super::latest;
    use crate::auth::may_read;

    fn db() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE snapshot (kind TEXT, base_time TEXT, fetched_at TEXT, payload TEXT);
             CREATE TABLE app_user (id INTEGER, login TEXT, role TEXT, sigun TEXT, active INTEGER, must_change INTEGER);
             CREATE TABLE app_session (token_hash TEXT, user_id INTEGER, expires TEXT);",
        )
        .unwrap();
        con
    }

    fn cookie(v: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_str(v).unwrap());
        h
    }

    #[test]
    fn empty_then_newest() {
        let con = db();
        assert_eq!(
            latest(&con).unwrap(),
            json!({"base_time": null, "fetched_at": null, "data": {"groups": [], "pending": []}})
        );
        con.execute_batch(
            "INSERT INTO snapshot VALUES ('alerts','2026-01-02','b','{\"n\":2}');
             INSERT INTO snapshot VALUES ('alerts','2026-01-01','a','{\"n\":1}');
             INSERT INTO snapshot VALUES ('snow','2026-01-03','c','{}');",
        )
        .unwrap();
        assert_eq!(latest(&con).unwrap()["data"], json!({"n": 2}));
    }

    #[test]
    fn only_live_sessions_pass() {
        let con = db();
        // sha256("abc")
        let h = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        con.execute_batch("INSERT INTO app_user VALUES (1,'a','do',NULL,1,0)")
            .unwrap();
        con.execute(
            "INSERT INTO app_session VALUES (?1,1,'2999-01-01 00:00:00')",
            [h],
        )
        .unwrap();
        let ok = |c: &str| may_read(&con, &cookie(c)).unwrap();
        assert!(ok("a=1; gn_sess=abc"));
        assert!(!ok("gn_sess=abd"));
        assert!(!ok("gn_sess=abc; gn_sess=zzz"));
        assert!(!may_read(&con, &HeaderMap::new()).unwrap());
        for change in [
            "UPDATE app_user SET must_change=1",
            "UPDATE app_user SET must_change=0, active=0",
            "UPDATE app_user SET active=1; UPDATE app_session SET expires='2000-01-01 00:00:00'",
        ] {
            con.execute_batch(change).unwrap();
            assert!(!ok("gn_sess=abc"), "{change}");
        }
    }
}
