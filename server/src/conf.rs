//! 설정 읽기 — 파이썬 판 main.api_settings_get · api_saver_get.
//!
//! - GET /api/settings — {qpf: qpf.cfg(), frames: len(qpf.frame_efs), publish: db.publish_stats(), intervals: intervals()}
//! - GET /api/settings/saver — {**saver(), intervals, base: base_intervals()}
//!
//! 둘 다 관리자 전용 묶음(auth.ADMIN_ONLY)이지만 읽기(GET)는 누구나 — 바꾸기만 관리자다.
//! 저장된 값의 모양이 파이썬 판에서 오류가 나거나(묶음 아님 · 숫자 아님) `int()` 모양이 애매하면(글) 넘긴다.

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{
    AppState, ported,
    pyval::{cell, truthy},
    setting,
};

/// 파이썬 판 config.INTERVALS(초)
const INTERVALS: [(&str, i64); 12] = [
    ("alerts", 60),
    ("rain", 600),
    ("minute", 60),
    ("forecast", 600),
    ("qpf", 60),
    ("bangjae", 600),
    ("short", 600),
    ("grid", 600),
    ("odam", 600),
    ("snow", 600),
    ("prefetch", 600),
    ("tide", 600),
];
/// 파이썬 판 config.QPF
const QPF: [(&str, i64); 4] = [("step", 10), ("ahead", 360), ("size", 1800), ("keep", 3)];

/// 이만큼 넘는 장수는 파이썬 판이 목록을 실제로 만든다(느림 · 메모리) — 넘긴다.
const FRAMES_MAX: i64 = 1_000_000;

pub async fn settings(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(settings_body(con)?.map(|v| ported::json(&v)))
    })
    .await
}

pub async fn saver(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(saver_body(con)?.map(|v| ported::json(&v)))
    })
    .await
}

fn defaults(xs: &[(&str, i64)]) -> Map<String, Value> {
    xs.iter()
        .map(|(k, v)| ((*k).to_owned(), json!(v)))
        .collect()
}

/// `db.get_setting(key, 묶음 기본값)` 을 묶음으로 쓰는 곳 — 묶음이 아닌 값은 파이썬 판에서 오류(TypeError)라 None.
fn merged(
    con: &Connection,
    key: &str,
    base: &[(&str, i64)],
) -> rusqlite::Result<Option<Map<String, Value>>> {
    let mut out = defaults(base);
    match setting::get_py(con, key)? {
        Some(None) => {}
        Some(Some(Value::Object(v))) => out.extend(v),
        _ => return Ok(None),
    }
    Ok(Some(out))
}

/// 파이썬 `int(x)` 중 모양이 분명한 것 — 정수 · 참거짓 · 유한 실수(0 쪽으로 자른다). 글 등은 None.
fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite() && f.abs() < 1e15)
                .map(|f| f.trunc() as i64)
        }),
        _ => None,
    }
}

/// `base_intervals()` — `{**INTERVALS, **get_setting("intervals", INTERVALS)}`
fn base_intervals(con: &Connection) -> rusqlite::Result<Option<Map<String, Value>>> {
    merged(con, "intervals", &INTERVALS)
}

struct Saver {
    cfg: Map<String, Value>,
    on: bool,
    min: i64,
    alerts: bool,
}

/// `saver()` — {"on": False, "min": 5, "alerts": False, **(get_setting("api_saver", {}) or {})}, min 은 1~60.
fn saver_cfg(con: &Connection) -> rusqlite::Result<Option<Saver>> {
    let mut cfg = Map::new();
    cfg.insert("on".into(), json!(false));
    cfg.insert("min".into(), json!(5));
    cfg.insert("alerts".into(), json!(false));
    match setting::get_py(con, "api_saver")? {
        Some(None) => {}
        Some(Some(Value::Object(v))) => cfg.extend(v),
        Some(Some(v)) if !truthy(&v) => {}
        _ => return Ok(None), // 묶음이 아닌 참값 — `**` 가 TypeError
    }
    let Some(min) = py_int(&cfg["min"]) else {
        return Ok(None);
    };
    let min = min.clamp(1, 60);
    cfg.insert("min".into(), json!(min));
    Ok(Some(Saver {
        on: truthy(&cfg["on"]),
        alerts: truthy(&cfg["alerts"]),
        min,
        cfg,
    }))
}

/// `intervals()` — 절약 모드면 min 분보다 짧은 주기를 min 분으로(alerts 는 sv.alerts 일 때만).
pub(crate) fn intervals(con: &Connection) -> rusqlite::Result<Option<Map<String, Value>>> {
    let (Some(cur), Some(sv)) = (base_intervals(con)?, saver_cfg(con)?) else {
        return Ok(None);
    };
    if !sv.on {
        return Ok(Some(cur));
    }
    let m = sv.min * 60;
    let mut out = Map::new();
    for (k, v) in cur {
        let keep = k == "alerts" && !sv.alerts;
        let got = if keep {
            v
        } else {
            // max(v, m) — m 이 더 클 때만 m(같으면 v 그대로). 숫자가 아니면 파이썬 판 TypeError
            let bigger = match &v {
                Value::Number(n) => match n.as_i64() {
                    Some(i) => m > i,
                    None => match n.as_f64() {
                        Some(f) => (m as f64) > f,
                        None => return Ok(None),
                    },
                },
                _ => return Ok(None),
            };
            if bigger { json!(m) } else { v }
        };
        out.insert(k, got);
    }
    Ok(Some(out))
}

/// `db.publish_stats()` — 최근 60개 발표 지연의 최소 · 최대 · 가운데 · 90%.
pub(crate) fn publish_stats(con: &Connection) -> rusqlite::Result<Option<Value>> {
    let got = con
        .prepare("SELECT delay_min FROM qpf_publish ORDER BY tmfc DESC LIMIT 60")?
        .query_map([], |r| Ok(cell(r.get_ref(0)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = Vec::with_capacity(got.len());
    for v in got {
        // 숫자만 — None · 글이 섞이면 파이썬 판 sort 가 TypeError
        let key = match &v {
            Some(Value::Number(n)) => match n.as_i64() {
                Some(i) if i.unsigned_abs() <= 1 << 53 => i as f64,
                Some(_) => return Ok(None),
                None => n.as_f64().unwrap_or(f64::NAN),
            },
            _ => return Ok(None),
        };
        rows.push((key, v));
    }
    if rows.is_empty() {
        return Ok(Some(json!({"n": 0})));
    }
    // 파이썬 sort 는 안정 정렬 — 같은 값(5 와 5.0)은 원래 차례
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = rows.len();
    let at = |i: usize| rows[i].1.clone();
    Ok(Some(json!({
        "n": n, "min": at(0), "max": at(n - 1),
        "p50": at(n / 2), "p90": at((n as f64 * 0.9) as usize),
    })))
}

/// `qpf.cfg()` — `get_setting("qpf", QPF)`(묶음이면 기본값 위에). 묶음이 아닌 저장 값은 None(넘긴다).
pub(crate) fn qpf_cfg(con: &Connection) -> rusqlite::Result<Option<Map<String, Value>>> {
    merged(con, "qpf", &QPF)
}

fn settings_body(con: &Connection) -> rusqlite::Result<Option<Value>> {
    let Some(c) = merged(con, "qpf", &QPF)? else {
        return Ok(None);
    };
    // frame_efs — step = max(10, int(step) // 10 * 10), range(step, int(ahead) + 1, step)
    let (Some(step), Some(ahead)) = (py_int(&c["step"]), py_int(&c["ahead"])) else {
        return Ok(None);
    };
    let step = (step.div_euclid(10) * 10).max(10);
    let span = ahead + 1 - step;
    let frames = if span > 0 {
        (span + step - 1) / step
    } else {
        0
    };
    if frames > FRAMES_MAX {
        return Ok(None);
    }
    let (Some(publish), Some(iv)) = (publish_stats(con)?, intervals(con)?) else {
        return Ok(None);
    };
    Ok(Some(
        json!({"qpf": c, "frames": frames, "publish": publish, "intervals": iv}),
    ))
}

pub(crate) fn saver_body(con: &Connection) -> rusqlite::Result<Option<Value>> {
    let (Some(sv), Some(iv), Some(base)) = (saver_cfg(con)?, intervals(con)?, base_intervals(con)?)
    else {
        return Ok(None);
    };
    let mut out = sv.cfg;
    out.insert("intervals".into(), Value::Object(iv));
    out.insert("base".into(), Value::Object(base));
    Ok(Some(Value::Object(out)))
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;
    use serde_json::json;

    use super::{saver_body, settings_body};

    fn con() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE qpf_publish (tmfc TEXT PRIMARY KEY, detected_at TEXT NOT NULL, delay_min REAL NOT NULL);",
        )
        .unwrap();
        con
    }

    fn put(con: &Connection, k: &str, v: &str) {
        con.execute("INSERT OR REPLACE INTO setting VALUES (?1, ?2)", [k, v])
            .unwrap();
    }

    #[test]
    fn defaults_then_saved() {
        let c = con();
        let s = settings_body(&c).unwrap().unwrap();
        assert_eq!(s["frames"], 36);
        assert_eq!(s["publish"], json!({"n": 0}));
        assert_eq!(s["intervals"]["qpf"], 60);
        assert_eq!(
            s["qpf"],
            json!({"step": 10, "ahead": 360, "size": 1800, "keep": 3})
        );
        put(&c, "qpf", r#"{"step": 25, "ahead": 180.9, "x": 1}"#);
        // step 25 → 20, range(20, 181, 20) → 9장
        assert_eq!(settings_body(&c).unwrap().unwrap()["frames"], 9);
        put(&c, "qpf", r#"{"step": -5, "ahead": 5}"#);
        assert_eq!(settings_body(&c).unwrap().unwrap()["frames"], 0);
        for odd in [
            r#"[1]"#,
            r#"{"step": "10"}"#,
            r#"{"ahead": null}"#,
            "NaN",
            r#"{"ahead": 99999999999}"#,
        ] {
            put(&c, "qpf", odd);
            assert_eq!(settings_body(&c).unwrap(), None, "{odd}");
        }
        put(&c, "qpf", "not json");
        assert_eq!(
            settings_body(&c).unwrap(),
            None,
            "파이썬 판은 기본값 — 애매해 넘긴다"
        );
    }

    #[test]
    fn publish() {
        let c = con();
        for (i, d) in [3.5, 1.0, 9.0, 1.0, 2.25].iter().enumerate() {
            c.execute(
                "INSERT INTO qpf_publish VALUES (?1, 'x', ?2)",
                rusqlite::params![format!("t{i}"), d],
            )
            .unwrap();
        }
        assert_eq!(
            settings_body(&c).unwrap().unwrap()["publish"],
            json!({"n": 5, "min": 1.0, "max": 9.0, "p50": 2.25, "p90": 9.0})
        );
    }

    #[test]
    fn saver_mode() {
        let c = con();
        let s = saver_body(&c).unwrap().unwrap();
        assert_eq!(
            (s["on"].clone(), s["min"].clone(), s["alerts"].clone()),
            (json!(false), json!(5), json!(false))
        );
        assert_eq!(s["intervals"], s["base"]);
        put(&c, "api_saver", r#"{"on": 1, "min": 99.7, "extra": "x"}"#);
        put(
            &c,
            "intervals",
            r#"{"rain": 7200, "qpf": 3600.0, "grid": 3599.5, "new": 30}"#,
        );
        let s = saver_body(&c).unwrap().unwrap();
        assert_eq!(s["min"], 60);
        assert_eq!(s["extra"], "x");
        let iv = &s["intervals"];
        assert_eq!(
            (
                iv["alerts"].clone(),
                iv["rain"].clone(),
                iv["qpf"].clone(),
                iv["grid"].clone(),
                iv["new"].clone()
            ),
            (
                json!(60),
                json!(7200),
                json!(3600.0),
                json!(3600),
                json!(3600)
            )
        );
        assert_eq!(s["base"]["grid"], 3599.5);
        put(&c, "api_saver", r#"{"on": true, "min": 1, "alerts": true}"#);
        assert_eq!(saver_body(&c).unwrap().unwrap()["intervals"]["alerts"], 60);
        put(&c, "api_saver", r#"{"on": true, "min": 2, "alerts": true}"#);
        assert_eq!(saver_body(&c).unwrap().unwrap()["intervals"]["alerts"], 120);
        for odd in [r#"{"min": "5"}"#, r#"[1]"#, r#""on""#] {
            put(&c, "api_saver", odd);
            assert_eq!(saver_body(&c).unwrap(), None, "{odd}");
        }
        for falsy in ["null", "[]", "0", "\"\""] {
            put(&c, "api_saver", falsy);
            assert_eq!(saver_body(&c).unwrap().unwrap()["on"], false, "{falsy}");
        }
        put(&c, "api_saver", r#"{"on": true}"#);
        put(&c, "intervals", r#"{"rain": "x"}"#);
        assert_eq!(saver_body(&c).unwrap(), None);
        put(&c, "api_saver", r#"{"on": false}"#);
        assert_eq!(saver_body(&c).unwrap().unwrap()["intervals"]["rain"], "x");
        put(&c, "intervals", "[1]");
        assert_eq!(saver_body(&c).unwrap(), None);
    }
}
