//! 행망 PC 자가 점검 보고 — 행망 PC(받는 곳 모드, origin.rs)가 스스로 상태를 세어 gisang.day 에 보낸다.
//! 행망으로 들어오는 길은 만들지 않는다. 행망 PC 가 서버로 '보내기만' 하고, NAS 세션 · 관리자는 서버에서 읽는다.
//!
//! - 서버(gisang.day): `POST /api/pc/report` — 머리 `x-gn-report-key` 가 서버 환경 `GN_PC_REPORT_KEY` 와 맞을 때만.
//!   기계 열쇠(`GN_API_KEY`) · 로그인과 별개로 이 경로 하나만 통과한다(가장 바깥 층 — 로그인 문보다 먼저).
//!   본문 JSON ≤ 64KB, `pc` 필수, pc 마다 1분에 1번(넘으면 429). 표 `pc_report` — pc 마다 최근 14일 · 500건만.
//!   `GET /api/pc/report?pc=&n=` — 기계 열쇠 또는 도 · 관리자 계정. 최근 n건(기본 1, 최대 50).
//! - 행망 PC: `GET /api/pc/selfcheck`(이 PC 에서만) — 점검 JSON. 열쇠가 있으면 켠 뒤 2분, 그 뒤 30분마다 같은 것을 서버로.
//!   **숫자와 상태만** — 스방 관측값(mm)은 넣지 않는다(행망 내부 자료 반출 방지). 로그 끝 줄은 'key' 가 든 줄을 뺀다.
//! - 열쇠 값은 로그 · 오류 글에 내지 않는다.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration as StdDuration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::{RawQuery, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chrono::{Duration, NaiveDate};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::{AppState, auth, clock};

pub const PATH: &str = "/api/pc/report";
/// 본문 한도(보내는 쪽도 이보다 작게 자른다)
pub const MAX_BODY: usize = 64 * 1024;
const KEEP_DAYS: i64 = 14;
const KEEP_N: i64 = 500;
const MIN_GAP: StdDuration = StdDuration::from_secs(60);
const HEADER: &str = "x-gn-report-key";

const TABLE: &str = "CREATE TABLE IF NOT EXISTS pc_report (
  pc TEXT NOT NULL, at TEXT NOT NULL, version TEXT, body TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS pc_report_pc_at ON pc_report(pc, at);";

fn detail(code: StatusCode, msg: &str) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "application/json")],
        json!({ "detail": msg }).to_string(),
    )
        .into_response()
}

// ── 서버 쪽 ─────────────────────────────────────────────────────────

/// 서버의 보고 열쇠(`GN_PC_REPORT_KEY`) — 없으면 아무도 통과하지 않는다
fn server_key() -> Option<String> {
    std::env::var("GN_PC_REPORT_KEY")
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
}

/// 머리 열쇠가 `mine` 과 맞나(일정 시간 견주기). `mine` 이 None 이면 늘 false
fn key_ok(h: &HeaderMap, mine: Option<&str>) -> bool {
    match (h.get(HEADER), mine) {
        (Some(k), Some(m)) => auth::same(k.as_bytes(), m.as_bytes()),
        _ => false,
    }
}

/// 본문 — 64KB 넘으면 413(Content-Length 를 먼저 보고, 없거나 속여도 읽다가 끊는다)
async fn read_body(h: &HeaderMap, body: Body) -> Result<Bytes, StatusCode> {
    let len = h
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok());
    if len.is_some_and(|n| n > MAX_BODY) {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    axum::body::to_bytes(body, MAX_BODY)
        .await
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)
}

/// 본문 → (pc, version). JSON 객체가 아니거나 pc 가 비었으면(또는 64자 넘음) Err
fn parse(b: &[u8]) -> Result<(String, Value), &'static str> {
    let v: Value = serde_json::from_slice(b).map_err(|_| "본문이 JSON 이 아니다")?;
    if !v.is_object() {
        return Err("본문이 JSON 객체가 아니다");
    }
    let pc = v["pc"].as_str().map(str::trim).unwrap_or_default();
    if pc.is_empty() || pc.chars().count() > 64 {
        return Err("pc(이름)가 없다");
    }
    Ok((pc.to_owned(), v))
}

/// pc 마다 1분에 1번 — 통과하면 그 시각을 적는다
#[derive(Default)]
struct Pace(Mutex<HashMap<String, Instant>>);

impl Pace {
    fn allow(&self, pc: &str, now: Instant) -> bool {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(pc).is_some_and(|t| now.duration_since(*t) < MIN_GAP) {
            return false;
        }
        if m.len() > 1000 {
            m.retain(|_, t| now.duration_since(*t) < MIN_GAP);
        }
        m.insert(pc.to_owned(), now);
        true
    }
}

static PACE: LazyLock<Pace> = LazyLock::new(Pace::default);

/// 저장하고 그 pc 의 오래된 것(14일 · 500건 넘는 것)을 지운다
fn store(con: &Connection, pc: &str, at: &str, v: &Value) -> rusqlite::Result<()> {
    con.execute_batch(TABLE)?;
    let cut = (clock::now() - Duration::days(KEEP_DAYS))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    con.execute(
        "INSERT INTO pc_report(pc, at, version, body) VALUES(?1, ?2, ?3, ?4)",
        rusqlite::params![pc, at, v["version"].as_str(), v.to_string()],
    )?;
    con.execute(
        "DELETE FROM pc_report WHERE pc = ?1 AND (at < ?2 OR rowid NOT IN
           (SELECT rowid FROM pc_report WHERE pc = ?1 ORDER BY at DESC, rowid DESC LIMIT ?3))",
        rusqlite::params![pc, cut, KEEP_N],
    )?;
    Ok(())
}

/// 최근 n건(pc 가 없으면 모든 pc 의 최근 n건씩)
fn recent(con: &Connection, pc: Option<&str>, n: i64) -> rusqlite::Result<Vec<Value>> {
    con.execute_batch(TABLE)?;
    let pcs: Vec<String> = match pc {
        Some(p) => vec![p.to_owned()],
        None => con
            .prepare("SELECT DISTINCT pc FROM pc_report ORDER BY pc")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
    };
    let mut st = con.prepare(
        "SELECT at, version, body FROM pc_report WHERE pc = ?1 ORDER BY at DESC, rowid DESC LIMIT ?2",
    )?;
    let mut out = Vec::new();
    for p in pcs {
        let got = st.query_map(rusqlite::params![p, n], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for g in got {
            let (at, version, body) = g?;
            let body = serde_json::from_str(&body).unwrap_or(Value::String(body));
            out.push(json!({ "pc": p, "at": at, "version": version, "body": body }));
        }
    }
    Ok(out)
}

/// 가장 바깥 층 — `POST /api/pc/report` 만 여기서 답한다(로그인 · 쓰기 문 앞). 나머지는 그대로 안으로
pub async fn post_layer(State(app): State<AppState>, req: Request, next: Next) -> Response {
    if req.method() != Method::POST || req.uri().path() != PATH {
        return next.run(req).await;
    }
    let (parts, body) = req.into_parts();
    if !key_ok(&parts.headers, server_key().as_deref()) {
        return detail(StatusCode::UNAUTHORIZED, "보고 열쇠가 없거나 틀렸다");
    }
    let b = match read_body(&parts.headers, body).await {
        Ok(b) => b,
        Err(c) => return detail(c, "보고가 64KB 를 넘는다"),
    };
    let (pc, v) = match parse(&b) {
        Ok(x) => x,
        Err(m) => return detail(StatusCode::BAD_REQUEST, m),
    };
    if !PACE.allow(&pc, Instant::now()) {
        return detail(StatusCode::TOO_MANY_REQUESTS, "같은 PC 는 1분에 한 번만");
    }
    let Some(db) = app.db.clone() else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let at = clock::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let at2 = at.clone();
    let done = tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
        let con = db.open_rw()?;
        store(&con, &pc, &at2, &v)
    })
    .await;
    match done {
        Ok(Ok(())) => crate::ported::json(&json!({ "ok": true, "at": at })),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "PC 자가 점검 보고를 저장하지 못했다");
            detail(StatusCode::INTERNAL_SERVER_ERROR, "저장하지 못했다")
        }
        Err(_) => detail(StatusCode::INTERNAL_SERVER_ERROR, "저장하지 못했다"),
    }
}

/// GET /api/pc/report?pc=&n= — 기계 열쇠(도) 또는 도 · 관리자 계정
pub async fn get_route(
    State(app): State<AppState>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let mut pc = None;
    let mut n = 1i64;
    for (k, v) in form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        match &*k {
            "pc" if !v.trim().is_empty() => pc = Some(v.trim().to_owned()),
            "n" => match v.parse::<i64>() {
                Ok(x) if (1..=50).contains(&x) => n = x,
                _ => return detail(StatusCode::BAD_REQUEST, "n 은 1~50"),
            },
            _ => {}
        }
    }
    let Some(db) = app.db.clone() else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let got = tokio::task::spawn_blocking(move || -> rusqlite::Result<Option<Vec<Value>>> {
        let con = db.open_rw()?;
        let ok = auth::user(&con, &headers, &Method::GET, PATH)?
            .is_some_and(|u| matches!(u.role, auth::Role::Admin | auth::Role::Do));
        if !ok {
            return Ok(None);
        }
        recent(&con, pc.as_deref(), n).map(Some)
    })
    .await;
    match got {
        Ok(Ok(Some(r))) => crate::ported::json(&json!({ "reports": r })),
        Ok(Ok(None)) => detail(StatusCode::FORBIDDEN, "기계 열쇠 또는 도 · 관리자 계정만"),
        _ => detail(StatusCode::INTERNAL_SERVER_ERROR, "읽지 못했다"),
    }
}

// ── 행망 PC 쪽(받는 곳 모드) ─────────────────────────────────────────

static START: OnceLock<Instant> = OnceLock::new();
static REACH_OK: AtomicU64 = AtomicU64::new(0);
static REACH_FAIL: AtomicU64 = AtomicU64::new(0);
static LAST_FAIL: Mutex<Option<(String, String)>> = Mutex::new(None);

/// 켠 시각(uptime 셈)
pub(crate) fn started() {
    START.get_or_init(Instant::now);
}

/// 서버 기상청 칸(kma_rows) 받기 결과 — 실패면 상태(코드 또는 '연결')와 시각을 남긴다
pub(crate) fn note_reach(ok: bool, status: &str) {
    if ok {
        REACH_OK.fetch_add(1, Ordering::Relaxed);
    } else {
        REACH_FAIL.fetch_add(1, Ordering::Relaxed);
        let at = clock::now().format("%Y-%m-%d %H:%M:%S").to_string();
        *LAST_FAIL.lock().unwrap_or_else(|e| e.into_inner()) = Some((at, status.to_owned()));
    }
}

pub(crate) fn reach() -> Value {
    let last = LAST_FAIL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .map(|(at, status)| json!({ "at": at, "status": status }));
    json!({
        "ok": REACH_OK.load(Ordering::Relaxed),
        "fail": REACH_FAIL.load(Ordering::Relaxed),
        "last_fail": last,
    })
}

/// PC 이름 — GN_PC_NAME, 없으면 COMPUTERNAME(윈도) · HOSTNAME
pub(crate) fn pc_name() -> String {
    ["GN_PC_NAME", "COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
        .map_or_else(|| "pc".to_owned(), |v| v.trim().to_owned())
}

/// 묶음 폴더(GN_STATIC 의 위 — gn-dashboard)
fn prog_dir() -> Option<PathBuf> {
    std::env::var_os("GN_STATIC").and_then(|s| PathBuf::from(s).parent().map(Path::to_path_buf))
}

/// 대시보드 판(gn-dashboard VERSION)
fn version() -> Option<String> {
    let v = prog_dir().and_then(|d| std::fs::read_to_string(d.join("VERSION")).ok());
    v.or_else(|| std::env::var("APP_VERSION").ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// 대시보드 기록(런처가 `dashboard\dashboard.log` 로 받는다) — GN_LOG_FILE 이 있으면 그것
fn log_file() -> Option<PathBuf> {
    std::env::var_os("GN_LOG_FILE")
        .map(PathBuf::from)
        .or_else(|| Some(prog_dir()?.parent()?.join("dashboard.log")))
}

/// 보고 열쇠 — 환경 `GN_PC_REPORT_KEY`, 없으면 런처와 같은 키 파일 차례(GISANG_KEYS → ~/.gisang/api_keys.txt →
/// 앱 폴더 api_keys.txt)에서 그 이름 줄. 런처가 GN_STATE 처럼 환경을 덮어써도 키 파일 한 줄이면 된다
pub(crate) fn pc_key() -> Option<String> {
    if let Some(k) = std::env::var("GN_PC_REPORT_KEY")
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
    {
        return Some(k);
    }
    let mut files: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("GISANG_KEYS") {
        files.push(p.into());
    }
    if let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        files.push(PathBuf::from(h).join(".gisang").join("api_keys.txt"));
    }
    if let Some(root) = prog_dir().and_then(|d| Some(d.parent()?.parent()?.to_path_buf())) {
        files.push(root.join("api_keys.txt"));
    }
    let f = files.into_iter().find(|p| p.exists())?;
    let text = String::from_utf8_lossy(&std::fs::read(f).ok()?).into_owned();
    crate::keys::parse(text.trim_start_matches('\u{feff}'))
        .into_iter()
        .find(|(k, _)| k == "GN_PC_REPORT_KEY")
        .map(|(_, v)| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// 로그 끝 n줄 — 'key' 가 든 줄은 뺀다(열쇠는 원래 찍지 않지만 한 번 더). 줄마다 300자까지
fn log_tail(p: &Path, n: usize) -> Vec<String> {
    let Ok(b) = std::fs::read(p) else {
        return Vec::new();
    };
    let b = &b[b.len().saturating_sub(64 * 1024)..];
    let text = String::from_utf8_lossy(b);
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.to_lowercase().contains("key"))
        .map(|l| l.chars().take(300).collect())
        .collect();
    let cut = lines.len().saturating_sub(n);
    lines.drain(..cut);
    lines
}

/// 스방 수집 · 저장 상태 — 숫자와 상태만(관측값 없음)
pub(crate) fn db_check(con: &Connection, today: NaiveDate) -> rusqlite::Result<Value> {
    let collect = con
        .query_row(
            "SELECT ok, ok_at, tried_at, detail FROM collect_log WHERE kind = 'bangjae'",
            [],
            |r| {
                let ok = r.get::<_, i64>(0)? != 0;
                // 성공 글에는 관측값('최다 함안군 0.9mm')이 든다 — 실패 글만, 그것도 mm 가 없을 때만 싣는다
                let d: Option<String> = r
                    .get::<_, Option<String>>(3)?
                    .filter(|d| !ok && !d.contains("mm"));
                Ok(json!({
                    "ok": ok,
                    "ok_at": r.get::<_, Option<String>>(1)?,
                    "tried_at": r.get::<_, Option<String>>(2)?,
                    "detail": d.map(|d| d.chars().take(120).collect::<String>()),
                }))
            },
        )
        .optional()?;
    let latest: Option<String> =
        con.query_row("SELECT MAX(tm) FROM bangjae_hourly", [], |r| r.get(0))?;
    let mut st = con.prepare(
        "SELECT COUNT(*), IFNULL(MAX(c), 0) FROM
           (SELECT tm, COUNT(*) c FROM bangjae_hourly WHERE tm BETWEEN ?1 AND ?2 GROUP BY tm)",
    )?;
    let mut days = Vec::new();
    for i in (0..8).rev() {
        let d = today - Duration::days(i);
        let (hours, stations): (i64, i64) = st.query_row(
            rusqlite::params![
                d.format("%Y-%m-%d 00:00").to_string(),
                d.format("%Y-%m-%d 23:59").to_string()
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        days.push(json!({ "day": d.format("%Y-%m-%d").to_string(), "hours": hours, "stations": stations }));
    }
    Ok(json!({ "collect": collect, "latest_tm": latest, "days": days }))
}

/// `/api/rain?src=bangjae&hours=24` 답의 칸별 결측 수 — 값(mm)은 옮기지 않는다
pub(crate) fn rain_check(v: &Value, kma_from: &str) -> Value {
    let rows = v["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    let is_kma = |r: &Value| r["org"].as_str() == Some("kma");
    let cols = rows
        .iter()
        .filter_map(|r| r["d"].as_array().map(Vec::len))
        .max()
        .unwrap_or(0);
    let labels = v["labels"].as_array();
    let miss = |kma: bool, i: usize| {
        rows.iter()
            .filter(|r| is_kma(r) == kma)
            .filter(|r| r["d"].get(i).is_none_or(Value::is_null))
            .count()
    };
    let per: Vec<Value> = (0..cols)
        .map(|i| {
            json!({
                "label": labels.and_then(|l| l.get(i)).cloned().unwrap_or(Value::Null),
                "gn_miss": miss(false, i),
                "kma_miss": miss(true, i),
            })
        })
        .collect();
    json!({
        "cols": cols,
        "base_hour": v["base_hour"],
        "minute_tm": v["minute_tm"],
        "bangjae_hours_missing": v["missing"],
        "n_gn": rows.iter().filter(|r| !is_kma(r)).count(),
        "n_kma": rows.iter().filter(|r| is_kma(r)).count(),
        "kma_from": kma_from,
        "per_col": per,
    })
}

/// 점검 JSON 의 뼈대(이 PC · 판 · 시각 · state). 나머지(bangjae · rain24 · reach)는 origin.rs 가 채운다
pub(crate) fn base(origin: &str, state: Option<&Path>) -> Value {
    let st = state.map(|s| {
        let real = std::fs::canonicalize(s)
            .ok()
            .map(|p| p.display().to_string());
        let db = std::fs::metadata(s.join("gnweather.db"))
            .ok()
            .map(|m| m.len());
        let mut v = json!({ "path": s.display().to_string(), "real": real, "db_bytes": db });
        if real.as_deref().is_some_and(in_current) {
            v["warn"] = json!(
                "state 가 앱 폴더(current) 안 실제 폴더 — 앱 업데이트 때 복사 · 유실될 수 있다"
            );
        }
        v
    });
    json!({
        "pc": pc_name(),
        "version": version(),
        "at": clock::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "uptime_s": START.get().map(|t| t.elapsed().as_secs()),
        "origin": origin,
        "state": st,
        "reach": reach(),
        "log_tail": log_file().map(|p| log_tail(&p, 30)).unwrap_or_default(),
    })
}

/// 실제 경로가 Velopack 앱 폴더(…\current\…) 안인가
fn in_current(real: &str) -> bool {
    real.split(['\\', '/'])
        .any(|c| c.eq_ignore_ascii_case("current"))
}

/// 64KB 안으로 — 넘으면 로그 줄을 앞에서부터 뺀다(그래도 넘으면 로그를 비우고 칸별 결측을 뺀다)
pub(crate) fn cap(v: &mut Value) {
    let limit = MAX_BODY - 1024;
    while v.to_string().len() > limit {
        if let Some(l) = v["log_tail"].as_array_mut()
            && !l.is_empty()
        {
            l.remove(0);
            continue;
        }
        if v["rain24"].get("per_col").is_some() {
            v["rain24"]["per_col"] = Value::Null;
            continue;
        }
        break;
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue, header};
    use rusqlite::Connection;
    use serde_json::{Value, json};

    use super::*;

    fn hk(k: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(HEADER, HeaderValue::from_str(k).unwrap());
        h
    }

    #[test]
    fn 열쇠가_없거나_틀리면_통과하지_않는다() {
        assert!(!key_ok(&HeaderMap::new(), Some("k1")), "머리 없음");
        assert!(!key_ok(&hk("k2"), Some("k1")), "틀림");
        assert!(!key_ok(&hk("k1"), None), "서버에 열쇠가 없으면 아무도");
        assert!(!key_ok(&hk(""), None));
        assert!(key_ok(&hk("k1"), Some("k1")));
        // 기계 열쇠 머리로는 안 된다(이 경로만의 열쇠)
        let mut h = HeaderMap::new();
        h.insert("x-gn-key", HeaderValue::from_static("k1"));
        assert!(!key_ok(&h, Some("k1")));
    }

    #[tokio::test]
    async fn 본문이_64kb_를_넘으면_413() {
        let big = vec![b'x'; MAX_BODY + 1];
        let got = read_body(&HeaderMap::new(), Body::from(big.clone())).await;
        assert_eq!(
            got.unwrap_err(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "길이 머리 없이도 읽다가 끊는다"
        );
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(MAX_BODY + 1));
        let got = read_body(&h, Body::from("{}")).await;
        assert_eq!(
            got.unwrap_err(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "길이 머리만 보고"
        );
        let ok = read_body(&HeaderMap::new(), Body::from(vec![b'x'; MAX_BODY])).await;
        assert_eq!(ok.unwrap().len(), MAX_BODY);
    }

    #[test]
    fn pc_가_없으면_받지_않는다() {
        assert!(parse(b"[]").is_err());
        assert!(parse(b"not json").is_err());
        assert!(parse(br#"{"pc":"  "}"#).is_err());
        assert_eq!(parse(br#"{"pc":" HM-1 "}"#).unwrap().0, "HM-1");
    }

    #[test]
    fn 같은_pc_는_1분에_한_번() {
        let p = Pace::default();
        let t = Instant::now();
        assert!(p.allow("a", t));
        assert!(!p.allow("a", t + StdDuration::from_secs(59)), "429");
        assert!(
            p.allow("b", t + StdDuration::from_secs(1)),
            "다른 PC 는 따로"
        );
        assert!(p.allow("a", t + StdDuration::from_secs(61)));
    }

    #[test]
    fn 저장하고_오래된_것을_잘라낸다() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(TABLE).unwrap();
        // 15일 전 것 하나 — 다음 저장 때 지워진다
        con.execute(
            "INSERT INTO pc_report VALUES('a', '2000-01-01 00:00:00', 'v0', '{}')",
            [],
        )
        .unwrap();
        for i in 0..(KEEP_N + 3) {
            let at = format!("2099-01-01 00:{:02}:{:02}", i / 60, i % 60);
            store(&con, "a", &at, &json!({"pc": "a", "version": "v1", "i": i})).unwrap();
        }
        store(&con, "b", "2099-01-01 00:00:00", &json!({"pc": "b"})).unwrap();
        let n: i64 = con
            .query_row("SELECT COUNT(*) FROM pc_report WHERE pc='a'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, KEEP_N, "pc 마다 500건");
        let old: i64 = con
            .query_row(
                "SELECT COUNT(*) FROM pc_report WHERE at < '2001'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(old, 0, "14일 넘은 것");
        let r = recent(&con, Some("a"), 2).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["body"]["i"], KEEP_N + 2, "가장 최근 것부터");
        assert_eq!(r[0]["version"], "v1");
        assert_eq!(
            recent(&con, None, 1).unwrap().len(),
            2,
            "pc 없이 — pc 마다 하나씩"
        );
    }

    fn bangjae_db() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE bangjae_hourly(tm TEXT, stn TEXT, name TEXT, sigun TEXT, mm REAL, fetched_at TEXT);
             CREATE TABLE collect_log(kind TEXT PRIMARY KEY, ok_at TEXT, tried_at TEXT, ok INTEGER NOT NULL DEFAULT 0, detail TEXT);
             INSERT INTO collect_log VALUES('bangjae','2026-12-11 21:50','2026-12-11 22:00',1,'최다 함안군 98.7mm · 시간강우 216곳');",
        )
        .unwrap();
        for h in 0..23 {
            for s in 0..3 {
                con.execute(
                    "INSERT INTO bangjae_hourly VALUES(?1, ?2, 'n', '창원시', 98.7, '')",
                    rusqlite::params![format!("2026-12-10 {h:02}:00"), format!("S{s}")],
                )
                .unwrap();
            }
        }
        con
    }

    /// 점검 JSON 에 관측값(mm)이 실리지 않는다 — 값으로 넣은 98.7 · 12.3 이 어디에도 없어야
    fn no_mm(v: &Value) {
        let s = v.to_string();
        assert!(
            !s.contains("98.7") && !s.contains("12.3"),
            "관측값이 실렸다: {s}"
        );
    }

    #[test]
    fn 점검은_숫자와_상태만() {
        let con = bangjae_db();
        let d = db_check(&con, NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()).unwrap();
        assert_eq!(d["collect"]["ok"], true);
        assert!(
            d["collect"]["detail"].is_null(),
            "성공 글(관측값 든)은 싣지 않는다"
        );
        assert_eq!(d["latest_tm"], "2026-12-10 22:00");
        let days = d["days"].as_array().unwrap();
        assert_eq!(days.len(), 8);
        assert_eq!(
            days[6],
            json!({"day": "2026-12-10", "hours": 23, "stations": 3}),
            "빈 시각 하나"
        );
        assert_eq!(days[7]["hours"], 0, "오늘은 아직");
        no_mm(&d);

        let rain = json!({
            "labels": ["21시", "22시"], "base_hour": "22:00", "minute_tm": null, "missing": 1,
            "rows": [
                {"org": "gn", "d": [12.3, null], "sum": 12.3, "name": "a"},
                {"org": "gn", "d": [null, null], "sum": null, "name": "b"},
                {"org": "kma", "d": [98.7, 12.3], "sum": 111.0, "name": "c"},
            ]
        });
        let r = rain_check(&rain, "server");
        assert_eq!(
            (r["cols"].as_u64(), r["n_gn"].as_u64(), r["n_kma"].as_u64()),
            (Some(2), Some(2), Some(1))
        );
        assert_eq!(
            r["per_col"][0],
            json!({"label": "21시", "gn_miss": 1, "kma_miss": 0})
        );
        assert_eq!(
            r["per_col"][1],
            json!({"label": "22시", "gn_miss": 2, "kma_miss": 0})
        );
        assert_eq!(r["kma_from"], "server");
        no_mm(&r);
        assert!(!r.to_string().contains("111"), "합계도 싣지 않는다");

        let mut b = base("https://gisang.day", None);
        b["bangjae"] = d;
        b["rain24"] = r;
        for k in ["pc", "at", "origin", "reach", "log_tail"] {
            assert!(b.get(k).is_some(), "{k}");
        }
        no_mm(&b);
    }

    #[test]
    fn state_가_앱_폴더_안이면_알린다() {
        assert!(in_current(
            r"C:\Users\a\AppData\Local\JaenanGisang\current\dashboard\state"
        ));
        assert!(!in_current(r"C:\Users\a\AppData\Local\JaenanGisang\state"));
        assert!(!in_current("/tmp/currently/state"));
    }

    #[test]
    fn 로그는_끝_줄만_열쇠_줄은_빼고() {
        let dir = std::env::temp_dir().join(format!("pccheck-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("dashboard.log");
        let mut text = String::new();
        for i in 0..40 {
            text.push_str(&format!("line {i}\n"));
        }
        text.push_str("GN_ORIGIN_KEY 없음\nlast\n");
        std::fs::write(&p, text).unwrap();
        let t = log_tail(&p, 30);
        assert_eq!(t.len(), 30);
        assert_eq!(t.last().unwrap(), "last");
        assert!(t.iter().all(|l| !l.to_lowercase().contains("key")));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn 크기를_64kb_안으로_자른다() {
        let mut v =
            json!({"pc": "a", "log_tail": vec!["x".repeat(300); 400], "rain24": {"per_col": []}});
        cap(&mut v);
        assert!(v.to_string().len() <= MAX_BODY - 1024);
        assert!(
            !v["log_tail"].as_array().unwrap().is_empty(),
            "필요한 만큼만 뺀다"
        );
    }
}
