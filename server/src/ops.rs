//! 설정 › 시스템 · 관리 — 파이썬 판 없이(`GN_NO_PYTHON=1`) Rust 가 직접 하는 일. `nopy::defined` 가 넘기던 자리에서 먼저 부른다.
//!
//! | 경로 | Rust 판 |
//! |---|---|
//! | `GET`/`PUT /api/keys` · `GET /api/keydoc/{slug}` | `keys.rs` — 상태는 배포 환경변수 + 키 파일(`GN_KEYS_FILE`), 쓰기는 그 파일(다시 켤 때 반영). 운영 서버(`GN_KEYS_WIN=1`)는 화면 값이 이기고 저장하면 스스로 다시 켜진다(`keys/win.rs`) |
//! | `GET /api/docs` · `/api/docs/view` | `docs.rs` — `GN_DOCS` 폴더 |
//! | `POST /api/storage/cleanup?days=` | 파이썬 판 maint.cleanup 그대로 — 수집기의 `maint::cleanup_now`(같은 지우기 · VACUUM) + 앞뒤 크기 |
//! | `GET`/`POST /api/server-update` | 파이썬 판 serverupdate 그대로 — `state/update/status.json` 을 읽고 `request` · `check` 파일로 부탁(언레이드 예약 작업이 집어 간다) |
//! | `PUT /api/origin` | 받는 곳 설정 쓰기 — Rust 판은 서버라 `local` 만(주소는 바꿔 둘 수 있다). `server` · `mix` 는 400 |

use axum::{
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::Local;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{AppState, db::Db, docs, keys, ported};

fn detail(code: StatusCode, msg: &str) -> Response {
    let mut res = ported::json(&json!({"detail": msg}));
    *res.status_mut() = code;
    res
}

/// 쿼리 값 하나(여럿이면 마지막 — FastAPI 처럼)
fn query_one(q: Option<&str>, key: &str) -> Option<String> {
    form_urlencoded::parse(q.unwrap_or("").as_bytes())
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .last()
}

async fn body_obj(req: Request) -> Result<Map<String, Value>, Response> {
    let Ok(bytes) = axum::body::to_bytes(req.into_body(), 1 << 20).await else {
        return Err(detail(StatusCode::BAD_REQUEST, "본문을 읽지 못했다"));
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(o)) => Ok(o),
        _ => Err(detail(StatusCode::UNPROCESSABLE_ENTITY, "본문은 JSON 묶음")),
    }
}

/// 파이썬 `str(body.get(k) or "")`
fn text(o: &Map<String, Value>, k: &str) -> String {
    match o.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if crate::setting::truthy(v) => v.to_string(),
        _ => String::new(),
    }
}

/// 이 경로가 여기 것이면 Ok(답), 아니면 요청을 돌려준다
pub async fn route(
    app: &AppState,
    method: &str,
    path: &str,
    req: Request,
) -> Result<Response, Box<Request>> {
    Ok(match (method, path) {
        ("GET", "/api/keys") => ported::json(&keys::body()),
        ("PUT", "/api/keys") => keys_put(app, req).await,
        ("GET", p) if p.starts_with("/api/keydoc/") => {
            let raw = &p["/api/keydoc/".len()..];
            let slug = percent_decode(raw);
            match slug.as_deref().and_then(keys::keydoc) {
                Some(t) => (
                    [(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("text/plain; charset=utf-8"),
                    )],
                    t,
                )
                    .into_response(),
                None => detail(StatusCode::NOT_FOUND, "Not Found"),
            }
        }
        ("GET", "/api/docs") => {
            let d = keys::docs();
            match tokio::task::spawn_blocking(move || docs::listing(d.as_deref())).await {
                Ok(v) => ported::json(&v),
                Err(_) => detail(StatusCode::INTERNAL_SERVER_ERROR, "문서 목록을 읽지 못했다"),
            }
        }
        ("GET", "/api/docs/view") => {
            let Some(rel) = query_one(req.uri().query(), "path") else {
                return Ok(detail(StatusCode::UNPROCESSABLE_ENTITY, "path 가 필요하다"));
            };
            let d = keys::docs();
            match tokio::task::spawn_blocking(move || docs::view(d.as_deref(), &rel)).await {
                Ok(Some(v)) => ported::json(&v),
                Ok(None) => detail(StatusCode::NOT_FOUND, "없는 문서"),
                Err(_) => detail(StatusCode::INTERNAL_SERVER_ERROR, "문서를 읽지 못했다"),
            }
        }
        ("POST", "/api/storage/cleanup") => {
            let Some(db) = app.db.clone() else {
                return Ok(detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다"));
            };
            let days = match query_one(req.uri().query(), "days") {
                None => None,
                Some(v) => match v.trim().parse::<i64>() {
                    Ok(d) => Some(d),
                    Err(_) => {
                        return Ok(detail(StatusCode::UNPROCESSABLE_ENTITY, "days 는 정수"));
                    }
                },
            };
            match tokio::task::spawn_blocking(move || cleanup(&db, days)).await {
                Ok(Ok(v)) => ported::json(&v),
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "손 정리 실패");
                    detail(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("정리하지 못했다 — {e}"),
                    )
                }
                Err(_) => detail(StatusCode::INTERNAL_SERVER_ERROR, "정리하지 못했다"),
            }
        }
        ("GET", "/api/server-update") => {
            let Some(db) = app.db.clone() else {
                return Ok(detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다"));
            };
            ported::json(&update_status(&db.state.join("update")))
        }
        ("POST", "/api/server-update") => {
            let Some(db) = app.db.clone() else {
                return Ok(detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다"));
            };
            let bytes = axum::body::to_bytes(req.into_body(), 1 << 20)
                .await
                .unwrap_or_default();
            // body: dict | None — 빈 본문이면 deploy
            let action = match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(o)) => text(&o, "action"),
                _ if bytes.is_empty() => String::new(),
                Ok(Value::Null) => String::new(),
                _ => return Ok(detail(StatusCode::UNPROCESSABLE_ENTITY, "본문은 JSON 묶음")),
            };
            let action = if action.is_empty() {
                "deploy".into()
            } else {
                action
            };
            match update_ask(&db.state.join("update"), &action) {
                Ok(v) => ported::json(&v),
                Err((code, msg)) => detail(code, &msg),
            }
        }
        ("PUT", "/api/origin") => {
            let Some(db) = app.db.clone() else {
                return Ok(detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다"));
            };
            let body = match body_obj(req).await {
                Ok(b) => b,
                Err(r) => return Ok(r),
            };
            let got =
                tokio::task::spawn_blocking(move || -> anyhow::Result<Result<Value, String>> {
                    let con = db.open_rw()?;
                    origin_put(&con, &body)
                })
                .await;
            match got {
                Ok(Ok(Ok(v))) => ported::json(&v),
                Ok(Ok(Err(msg))) => detail(StatusCode::BAD_REQUEST, &msg),
                _ => detail(StatusCode::INTERNAL_SERVER_ERROR, "받는 곳을 쓰지 못했다"),
            }
        }
        _ => return Err(Box::new(req)),
    })
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

async fn keys_put(app: &AppState, req: Request) -> Response {
    let body = match body_obj(req).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let (name, value) = (text(&body, "name"), text(&body, "value"));
    if keys::win::on() {
        return keys_put_win(app, name, value).await;
    }
    let f = keys::file();
    let got = tokio::task::spawn_blocking(move || keys::save(f.as_deref(), &name, &value)).await;
    match got {
        Ok(Ok(())) => {
            let mut v = keys::body();
            v["restart"] = json!(true);
            ported::json(&v)
        }
        Ok(Err(keys::SaveErr::Bad(m))) => detail(StatusCode::BAD_REQUEST, &m),
        Ok(Err(keys::SaveErr::NoFile)) => detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "키 파일(GN_KEYS_FILE)을 고르지 않았다 — 키는 배포 설정(환경변수)에서 넣는다",
        ),
        Ok(Err(keys::SaveErr::Io(k))) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("파일에 쓰지 못했다 — {k}"),
        ),
        Err(_) => detail(StatusCode::INTERNAL_SERVER_ERROR, "파일에 쓰지 못했다"),
    }
}

/// 운영 서버(`GN_KEYS_WIN=1`) — 기상청 키는 받아 주는 주소를 먼저 묻고, 저장한 뒤 바뀐 것이 있으면 답하고 나서 스스로 다시 켠다
async fn keys_put_win(app: &AppState, name: String, value: String) -> Response {
    let value = value.trim().to_owned();
    let (mut base, mut note) = (None, String::new());
    if name == keys::win::KMA && !value.is_empty() {
        if let Err(m) = keys::win::check(&name, &value) {
            return detail(StatusCode::BAD_REQUEST, &m);
        }
        match keys::win::pick(&value).await {
            Ok(p) => (base, note) = (p.base, p.note),
            Err(m) => return detail(StatusCode::BAD_REQUEST, &m),
        }
    }
    let (n, v) = (name.clone(), value.clone());
    let got = tokio::task::spawn_blocking(move || keys::win::save(&n, &v, base.as_deref())).await;
    match got {
        Ok(Ok(s)) => {
            if s.restart {
                keys::win::restart(app.out.clone());
            }
            let mut b = keys::body();
            b["saved"] = json!(name);
            b["restart"] = json!(s.restart);
            b["tail"] = json!(keys::win::tail_of(&name, &value));
            b["msg"] = json!(if s.note.is_empty() { note } else { s.note });
            ported::json(&b)
        }
        Ok(Err(keys::SaveErr::Bad(m))) => detail(StatusCode::BAD_REQUEST, &m),
        Ok(Err(keys::SaveErr::NoFile)) => detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "키를 둘 자리(GN_KEYS_FILE)가 없다",
        ),
        Ok(Err(keys::SaveErr::Io(k))) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("나스의 키 폴더(gn-monitor-rs/keys)에 쓰지 못했다({k}) — 쓰던 키는 그대로다"),
        ),
        Err(_) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "키를 쓰지 못했다 — 쓰던 키는 그대로다",
        ),
    }
}

// ── 저장공간 정리 ────────────────────────────────────────────────────

fn total(v: &Value) -> u64 {
    v["total_bytes"].as_u64().unwrap_or(0)
}

/// 파이썬 판 maint.cleanup(days) — {removed, orphan_dirs, freed_bytes, before, after, usage}
pub fn cleanup(db: &Db, days: Option<i64>) -> anyhow::Result<Value> {
    let before = crate::nopy::storage(db)?;
    let st = gn_collect::store::Store::open(&db.state)?;
    let rep = gn_collect::maint::cleanup_now(&st, days, Local::now().naive_local())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    drop(st);
    let after = crate::nopy::storage(db)?;
    let removed: Map<String, Value> = rep
        .removed
        .iter()
        .map(|(k, n)| (k.clone(), json!(n)))
        .collect();
    let what = serde_json::to_string(&removed).unwrap_or_default();
    tracing::warn!(removed = %what, "손 정리(POST /api/storage/cleanup)");
    Ok(json!({
        "removed": removed, "orphan_dirs": rep.orphan_dirs,
        "freed_bytes": total(&before).saturating_sub(total(&after)),
        "before": total(&before), "after": total(&after), "usage": after,
    }))
}

// ── 서버 갱신(state/update) ──────────────────────────────────────────

const STALE_S: u64 = 5 * 60;

/// 파이썬 판 serverupdate.status
pub fn update_status(d: &std::path::Path) -> Value {
    let p = d.join("status.json");
    let Ok(meta) = std::fs::metadata(&p) else {
        return json!({"available": false,
            "reason": "서버 갱신 장치(updater.sh 예약 작업)가 없다 — 언레이드 서버에서만"});
    };
    let mut j = match std::fs::read(&p)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    let age = meta
        .modified()
        .ok()
        .and_then(|m| m.elapsed().ok())
        .map_or(0, |e| e.as_secs());
    let version = std::env::var("APP_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .map(Value::String)
        .or_else(|| j.get("running").cloned())
        .unwrap_or(Value::Null);
    j.insert("available".into(), json!(true));
    j.insert("version".into(), version);
    j.insert("requested".into(), json!(d.join("request").exists()));
    j.insert("checking".into(), json!(d.join("check").exists()));
    j.insert("updater_age_s".into(), json!(age));
    j.insert("updater_stale".into(), json!(age > STALE_S));
    Value::Object(j)
}

/// 파이썬 판 serverupdate.ask — 파일 하나를 둔다(1분 안에 예약 작업이 집어 간다)
pub fn update_ask(d: &std::path::Path, action: &str) -> Result<Value, (StatusCode, String)> {
    let name = match action {
        "deploy" => "request",
        "check" => "check",
        _ => return Err((StatusCode::BAD_REQUEST, "action 은 deploy | check".into())),
    };
    if !d.join("status.json").exists() {
        return Err((StatusCode::NOT_FOUND, "서버 갱신 장치가 없다".into()));
    }
    let stamp = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    std::fs::write(d.join(name), stamp).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("부탁 파일을 쓰지 못했다 — {}", e.kind()),
        )
    })?;
    Ok(update_status(d))
}

// ── 받는 곳 ─────────────────────────────────────────────────────────

/// 파이썬 판 origin.check_url — http(s)://호스트[:포트] 만
fn check_url(url: &str) -> Result<String, String> {
    let bad = || "서버 주소는 http://주소:포트 꼴이어야 한다".to_string();
    let (scheme, rest) = url.trim().split_once("://").ok_or_else(bad)?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(bad());
    }
    let netloc = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = netloc.rsplit('@').next().unwrap_or("");
    let host = if let Some(r) = host.strip_prefix('[') {
        r.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return Err(bad());
    }
    Ok(format!("{scheme}://{netloc}"))
}

/// PUT /api/origin — Ok(Ok(응답)) · Ok(Err(400 글))
pub fn origin_put(
    con: &Connection,
    body: &Map<String, Value>,
) -> anyhow::Result<Result<Value, String>> {
    let mut url = "https://gisang.day".to_string();
    if let Some(Value::Object(o)) = crate::setting::get(con, "origin")?
        && let Some(Value::String(u)) = o.get("url")
    {
        url = u.clone();
    }
    if let Some(u) = body.get("url") {
        let s = match u {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        url = match check_url(&s) {
            Ok(u) => u,
            Err(m) => return Ok(Err(m)),
        };
    }
    if let Some(m) = body.get("mode") {
        match m.as_str() {
            Some("local") => {}
            Some("server" | "mix") => {
                return Ok(Err(
                    "Rust 판은 서버다 — 받는 곳은 local(이 서버가 직접 수집)만 고른다".into(),
                ));
            }
            _ => return Ok(Err("mode 는 local · server · mix 중 하나".into())),
        }
    }
    // 파이썬 판 때 고른 server · mix 가 남아 있어도 쓰면서 local 로 바로잡는다(Rust 판은 늘 직접 수집)
    let c = json!({"mode": "local", "url": url});
    con.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES('origin', ?1)",
        [format!("{{\"mode\": \"local\", \"url\": {}}}", json!(url))],
    )?;
    let mut out = c;
    out["collecting"] = json!(true);
    Ok(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("gn-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn server_update_files() {
        let d = tmp("upd");
        assert_eq!(update_status(&d)["available"], false);
        assert_eq!(
            update_ask(&d, "deploy").unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        std::fs::write(
            d.join("status.json"),
            r#"{"running": "abc1234", "latest": "def"}"#,
        )
        .unwrap();
        assert_eq!(
            update_ask(&d, "nope").unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        let v = update_ask(&d, "check").unwrap();
        assert_eq!(v["available"], true);
        assert_eq!(v["checking"], true);
        assert_eq!(v["requested"], false);
        assert_eq!(v["latest"], "def");
        assert_eq!(v["updater_stale"], false);
        let v = update_ask(&d, "deploy").unwrap();
        assert_eq!(v["requested"], true);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn origin_local_only() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO setting VALUES('origin', '{\"mode\": \"mix\", \"url\": \"https://gisang.day\"}');",
        )
        .unwrap();
        let o = |v: Value| v.as_object().unwrap().clone();
        assert!(
            origin_put(&con, &o(json!({"mode": "server"})))
                .unwrap()
                .is_err()
        );
        assert!(origin_put(&con, &o(json!({"mode": "x"}))).unwrap().is_err());
        assert!(
            origin_put(&con, &o(json!({"url": "ftp://a"})))
                .unwrap()
                .is_err()
        );
        let v = origin_put(
            &con,
            &o(json!({"url": "HTTP://10.0.0.2:8000/x?y", "mode": "local"})),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            v,
            json!({"mode": "local", "url": "http://10.0.0.2:8000", "collecting": true})
        );
        let s: String = con
            .query_row("SELECT value FROM setting WHERE key='origin'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(s, r#"{"mode": "local", "url": "http://10.0.0.2:8000"}"#);
    }

    #[test]
    fn cleanup_on_fresh_state() {
        let d = tmp("clean");
        let db = Db::new(d.clone());
        crate::schema::init(&db).unwrap();
        {
            let con = db.open_rw().unwrap();
            con.execute_batch(
                "INSERT INTO obs_hourly(stn, tm, quality, fetched_at) VALUES('1', '2000-01-01 00:00', 'ok', 'x');
                 INSERT INTO obs_hourly(stn, tm, quality, fetched_at) VALUES('1', '2999-01-01 00:00', 'ok', 'x');",
            )
            .unwrap();
        }
        let v = cleanup(&db, Some(5)).unwrap();
        assert_eq!(v["removed"]["obs_hourly"], 1);
        assert!(v["usage"]["tables"].is_array());
        let n: i64 = db
            .open()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM obs_hourly", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn decode() {
        assert_eq!(
            percent_decode("00-%EB%AA%A9%EB%A1%9D").as_deref(),
            Some("00-목록")
        );
        assert_eq!(percent_decode("%zz"), None);
    }
}
