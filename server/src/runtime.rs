//! 파이썬 판 프로세스 메모리 값을 보는 읽기 — `state/runtime.json`(파이썬 판 main.runtime_write, 12-06 monitoring rs-support).
//!
//! - GET /api/status — {collect: queries.status(), poll: POLL_DEFAULT, reports_busy: REP_BUSY, intervals: intervals(), qpf: qpf.cfg(), publish}
//! - GET /api/origin — {**origin.cfg(), collecting: _collecting()}
//!
//! 메모리 값(보고서 기다리는 수 · 스케줄러가 도는가 · 굳히기 일)은 파이썬 판이 바뀔 때마다 · 30초마다 적는 파일에서 읽는다.
//! 파일이 없음(옛 파이썬 판) · 90초보다 오래됨 · 모양이 다름 · 시연 서버면 넘긴다. 바깥 호출 스위치(GN_REPORTS=1)가 켜져 있으면
//! Rust 가 보고서 서버를 기다리는 수가 파이썬 판 파일에 없으므로 /api/status 는 넘긴다.

use std::{
    net::SocketAddr,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{AppState, conf, cpyjson, ported, pyval::cell, setting};

/// 이보다 오래된 파일은 믿지 않는다(파이썬 판은 30초마다 다시 쓴다 — 꺼졌거나 옛 판으로 바뀐 것)
const FRESH_SECS: f64 = 90.0;

/// 파이썬 판 config.POLL_DEFAULT
const POLL: [(&str, i64); 7] = [
    ("rain", 600),
    ("forecast", 600),
    ("alerts", 60),
    ("qpf", 600),
    ("bangjae", 600),
    ("short", 1800),
    ("map", 300),
];

/// runtime.json 에서 쓰는 칸.
#[derive(Debug, PartialEq)]
pub struct Runtime {
    reports_busy: i64,
    collecting: bool,
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// 파일을 읽어 믿을 수 있으면 Some. 파이썬 판 시연 서버(demo · snap)가 적은 파일은 None.
pub fn read(state: &Path, now: f64) -> Option<Runtime> {
    let text = std::fs::read_to_string(state.join("runtime.json")).ok()?;
    let Value::Object(d) = serde_json::from_str::<Value>(&text).ok()? else {
        return None;
    };
    let at = d.get("at")?.as_f64()?;
    if d.get("v")?.as_i64()? != 1 || !(now - FRESH_SECS..=now + 5.0).contains(&at) {
        return None;
    }
    if d.get("demo")? != &Value::Bool(false) || !d.get("snap")?.is_null() {
        return None;
    }
    Some(Runtime {
        reports_busy: d.get("reports_busy")?.as_i64()?,
        collecting: d.get("collecting")?.as_bool()?,
    })
}

fn current(state: &Path) -> Option<Runtime> {
    // 파이썬 판 없이(GN_NO_PYTHON) — 파이썬 판 메모리 값 대신 Rust 의 것: 보고서 기다림은 세지 않는다(0) · 수집은 수집기가 돈다(참)
    if crate::nopy::on() {
        return Some(Runtime {
            reports_busy: 0,
            collecting: true,
        });
    }
    read(state, now_secs())
}

/// 파이썬 판이 상황판단 묶음의 시간 기억을 껐다고 적었나 — GN_AI_NOCACHE=1(monitoring rs-judge-support)이면 runtime.json `ai_nocache` 가 참.
/// 파일을 믿을 수 없거나(없음 · 낡음 · 시연) 칸이 없으면(옛 판) 거짓.
pub(crate) fn ai_nocache(state: &Path) -> bool {
    current(state).is_some()
        && std::fs::read_to_string(state.join("runtime.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|d| d.get("ai_nocache") == Some(&Value::Bool(true)))
}

pub async fn status(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // 보고서 창을 Rust 가 맡으면(GN_REPORTS=1) 그 기다림 수가 파이썬 판 파일에 없다
    let rust_reports = app.out.is_some() && !crate::nopy::on();
    ported::read(app, peer, req, move |db, con| {
        if rust_reports {
            return Ok(None);
        }
        let Some(rt) = current(&db.state) else {
            return Ok(None);
        };
        Ok(status_body(con, &rt)?.map(|v| ported::json(&v)))
    })
    .await
}

pub async fn origin(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |db, con| {
        let Some(rt) = current(&db.state) else {
            return Ok(None);
        };
        Ok(origin_body(con, &rt)?.map(|v| ported::json(&v)))
    })
    .await
}

/// queries.status() — collect_log 줄마다 {ok_at, tried_at, ok: bool(ok), detail}
fn collect(con: &Connection) -> rusqlite::Result<Option<Map<String, Value>>> {
    let mut st = con.prepare("SELECT kind, ok_at, tried_at, ok, detail FROM collect_log")?;
    let mut rows = st.query([])?;
    let mut out = Map::new();
    while let Some(r) = rows.next()? {
        // 열쇠는 글이어야 한다(파이썬 판 JSON 이 str(…) 로 바꾸는 꼴은 넘긴다)
        let Some(Value::String(kind)) = cell(r.get_ref(0)?) else {
            return Ok(None);
        };
        let ok = crate::pyval::sql_truthy(&r.get::<_, rusqlite::types::Value>(3)?);
        let (Some(ok_at), Some(tried_at), Some(detail)) = (
            cell(r.get_ref(1)?),
            cell(r.get_ref(2)?),
            cell(r.get_ref(4)?),
        ) else {
            return Ok(None);
        };
        out.insert(
            kind,
            json!({"ok_at": ok_at, "tried_at": tried_at, "ok": ok, "detail": detail}),
        );
    }
    Ok(Some(out))
}

fn status_body(con: &Connection, rt: &Runtime) -> rusqlite::Result<Option<Value>> {
    let (Some(collect), Some(iv), Some(qpf), Some(publish)) = (
        collect(con)?,
        conf::intervals(con)?,
        conf::qpf_cfg(con)?,
        conf::publish_stats(con)?,
    ) else {
        return Ok(None);
    };
    let poll: Map<String, Value> = POLL.iter().map(|(k, v)| ((*k).into(), json!(v))).collect();
    Ok(Some(json!({
        "collect": collect, "poll": poll, "reports_busy": rt.reports_busy,
        "intervals": iv, "qpf": qpf, "publish": publish,
    })))
}

/// origin.cfg() — {**DEFAULT, **(get_setting("origin", {}) or {})}, mode 가 MODES 밖이면 local
fn origin_body(con: &Connection, rt: &Runtime) -> rusqlite::Result<Option<Value>> {
    let mut c = Map::new();
    c.insert("mode".into(), json!("local"));
    c.insert("url".into(), json!("https://gisang.day"));
    match setting::get_py(con, "origin")? {
        Some(None) => {}
        Some(Some(Value::Object(v))) => c.extend(v),
        Some(Some(v)) if !setting::truthy(&v) => {}
        _ => return Ok(None), // 묶음 아닌 참값(TypeError) · 못 읽는 글(파이썬 판은 기본값 — 애매)
    }
    // `c.get("mode") not in MODES` — 묶음 · 목록 mode 는 TypeError(500)
    let mode_ok = match c.get("mode") {
        Some(Value::String(m)) => ["local", "server", "mix"].contains(&m.as_str()),
        Some(Value::Array(_) | Value::Object(_)) => return Ok(None),
        _ => false,
    };
    // 파이썬 판 없이(GN_NO_PYTHON) — Rust 판은 서버라 늘 직접 수집(파이썬 판 때 고른 server · mix 는 보지 않는다, ops.rs)
    if !mode_ok || crate::nopy::on() {
        c.insert("mode".into(), json!("local"));
    }
    c.insert("collecting".into(), json!(rt.collecting));
    Ok(Some(Value::Object(c)))
}

/// 파이썬 `json.loads` 값 → 응답 JSON. 파이썬 판 응답이 500 을 낼 값(nan · inf · 짝 없는 서로게이트) · 64비트 밖 정수는 None.
pub(crate) fn to_json_val(v: &cpyjson::Val) -> Option<Value> {
    use cpyjson::Val;
    Some(match v {
        Val::Null => Value::Null,
        Val::Bool(b) => Value::Bool(*b),
        Val::Int(s) => match (s.parse::<i64>(), s.parse::<u64>()) {
            (Ok(i), _) => json!(i),
            (_, Ok(u)) => json!(u),
            _ => return None,
        },
        Val::Float(f) => serde_json::Number::from_f64(*f).map(Value::Number)?,
        Val::Str(_) if v.has_lone() => return None,
        Val::Str(s) => Value::String(s.clone()),
        Val::List(xs) => Value::Array(xs.iter().map(to_json_val).collect::<Option<_>>()?),
        Val::Obj(kv) => {
            if v.has_lone() {
                return None;
            }
            let mut m = Map::new();
            for (k, x) in kv {
                m.insert(k.clone(), to_json_val(x)?);
            }
            Value::Object(m)
        }
    })
}

#[cfg(test)]
mod tests;
