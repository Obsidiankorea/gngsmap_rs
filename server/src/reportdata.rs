//! 보고서 서버(재난상황보고서 · jaenan-weather 와 그 Rust 판)용 읽기 경로 — `GET /api/report-data/*`.
//! 계약(요청 · 응답 꼴 · 이름)은 docs/REPORT-DATA.md. 파이썬 판에 없던 경로라 넘길 곳이 없다 — 늘 Rust 가 답한다.
//! 모두 **요청 때만** 일한다(새 상시 수집 · 새 보관 없음 — 사용자 결정 2026-12-07).
//!
//! 문: `/api/kma/raw` 와 같은 `raw::admitted`(받는 곳 local + 접속 쿠키 또는 기계 열쇠 `X-GN-Key` = `GN_API_KEY`).
//! 통과 못 하면 401. GET 밖은 405.
//!
//! | 경로 | 출처 |
//! |---|---|
//! | `aws-hourly` | DB `obs_hourly`(rain 수집기 — 경남 56지점 정시, 보관 `retention.obs_days`). `format=awsh` 면 기상청 awsh.php 글 꼴(awsh.rs) |
//! | `tide` | 조위 메모리(`GN_TIDE`)의 앞날 예측 곡선(10분), 그 밖의 날은 요청 때 한 번 받아 넘김 — 공공데이터포털 조위 API 와 같은 인자 · 응답 꼴 |
//! | `nuri` · `nuri/img` | DB `nuri_img`(gn-collect `nuri` — 날씨누리 특보 · 예비특보 지도 · 날씨해설 그림, 7일) |
//! | `slide-img` | 산사태 수집(`GN_SANSATAI`)이 받아 둔 원본 등급 그림 → 요청 상자 · 크기 PNG(slide.rs) |
//! | `vworld-tile` | 브이월드 WMTS 타일 — 요청 때 대시보드 키로, 메모리 200장 · 1시간(vworld.rs) |

mod awsh;
mod slide;
pub mod vworld;

use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{Local, NaiveDateTime, TimeDelta, Timelike};
use rusqlite::{Connection, OptionalExtension, types::ValueRef};
use serde_json::{Value, json};

use crate::{
    AppState, auth, query, raw,
    watch::sansatai::risk::{GradeSet, Grades},
};

/// aws-hourly 한 번에 낼 수 있는 시간(31일)
pub const AWS_MAX_HOURS: i64 = 24 * 31;
/// nuri 지난 것 훑기 최대(보관이 7일)
pub const NURI_MAX_HOURS: i64 = 24 * 7;

fn json_res(code: StatusCode, v: &Value) -> Response {
    (
        code,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        v.to_string(),
    )
        .into_response()
}

fn bad(msg: &str) -> Response {
    raw::detail(StatusCode::BAD_REQUEST, msg)
}

/// 문 — None 이면 통과
async fn gate(app: &AppState, method: &Method, headers: &HeaderMap) -> Option<Response> {
    gate_with(app, method, headers, auth::machine_key().as_deref()).await
}

async fn gate_with(
    app: &AppState,
    method: &Method,
    headers: &HeaderMap,
    mine: Option<&str>,
) -> Option<Response> {
    if method != Method::GET {
        return Some(raw::detail(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method Not Allowed",
        ));
    }
    if !raw::admit(app, headers, mine).await {
        return Some(raw::detail(
            StatusCode::UNAUTHORIZED,
            "기계 열쇠(X-GN-Key)가 필요하다",
        ));
    }
    None
}

/// 'YYYYMMDDHHMM'(ASCII 12자리)
fn tm12(s: &str) -> Option<NaiveDateTime> {
    (s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").ok())
        .flatten()
}

fn fmt12(t: NaiveDateTime) -> String {
    t.format("%Y%m%d%H%M").to_string()
}

/// 'YYYY-MM-DD HH:MM' → 'YYYYMMDDHHMM'(그 꼴이 아니면 그대로)
fn db_to12(s: &str) -> String {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").map_or_else(|_| s.to_owned(), fmt12)
}

fn now_min() -> NaiveDateTime {
    let n = Local::now().naive_local();
    n.with_second(0)
        .and_then(|n| n.with_nanosecond(0))
        .unwrap_or(n)
}

/// 정수 — 없으면 기본값, 0..=hi 밖 · 숫자 아님은 None
fn int_in(v: Option<&String>, default: i64, hi: i64) -> Option<i64> {
    match v {
        None => Some(default),
        Some(s) if !s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse().ok().filter(|n| (0..=hi).contains(n))
        }
        Some(_) => None,
    }
}

async fn with_db<F>(app: &AppState, make: F) -> Response
where
    F: FnOnce(&Connection) -> anyhow::Result<Response> + Send + 'static,
{
    let Some(db) = app.db.clone() else {
        return raw::detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let job = tokio::task::spawn_blocking(move || -> anyhow::Result<Response> {
        let con = db.open()?;
        make(&con)
    });
    match job.await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "보고서 자료를 못 읽었다");
            raw::detail(StatusCode::INTERNAL_SERVER_ERROR, "자료를 못 읽었다")
        }
        Err(_) => raw::detail(StatusCode::INTERNAL_SERVER_ERROR, "자료를 못 읽었다"),
    }
}

fn num(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) if f.is_finite() => json!(f),
        _ => Value::Null,
    }
}

fn txt(v: ValueRef<'_>) -> String {
    match v {
        ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Integer(i) => i.to_string(),
        _ => String::new(),
    }
}

// ── aws-hourly ──────────────────────────────────────────────────────

/// 시간 창 — (처음, 끝, 정시가 아닌 `tm` 인가). `tm`(awsh.php 처럼 한 정시) · `tm1`/`tm2` · `from`/`to` 가운데 하나.
fn aws_window(
    q: &HashMap<&str, String>,
) -> Result<(NaiveDateTime, NaiveDateTime, bool), &'static str> {
    if let Some(s) = q.get("tm") {
        if ["from", "to", "tm1", "tm2"]
            .iter()
            .any(|k| q.contains_key(k))
        {
            return Err("tm 은 from · to · tm1 · tm2 와 같이 쓰지 않는다");
        }
        let t = tm12(s).ok_or("tm 은 YYYYMMDDHHMM")?;
        return Ok((t, t, t.minute() != 0));
    }
    let one = |a: &str, b: &str| -> Result<Option<&String>, &'static str> {
        match (q.get(a), q.get(b)) {
            (Some(_), Some(_)) => Err("from · tm1(또는 to · tm2)은 하나만"),
            (x, y) => Ok(x.or(y)),
        }
    };
    let from = one("from", "tm1")?
        .and_then(|s| tm12(s))
        .ok_or("from(tm1) 은 YYYYMMDDHH00(정시)")?;
    let to = match one("to", "tm2")? {
        Some(s) => tm12(s).ok_or("to(tm2) 는 YYYYMMDDHH00(정시)")?,
        None => {
            let n = now_min();
            n.with_minute(0).unwrap_or(n)
        }
    };
    if from.minute() != 0 || to.minute() != 0 {
        return Err("from · to 는 정시(분 00)");
    }
    if to < from || (to - from).num_hours() > AWS_MAX_HOURS {
        return Err("to 는 from 뒤 31일(744시간) 안");
    }
    Ok((from, to, false))
}

fn awsh_text(code: StatusCode, text: String, missing: &[String]) -> Response {
    let mut r = (
        code,
        [
            // 기상청 typ01 과 같은 글자 표기(글은 ASCII 만이라 UTF-8 로 읽어도 같다)
            (header::CONTENT_TYPE, "text/plain; charset=euc-kr"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        text,
    )
        .into_response();
    if !missing.is_empty() {
        let h = r.headers_mut();
        h.insert(
            "x-gn-missing-count",
            header::HeaderValue::from(missing.len()),
        );
        let list = missing
            .iter()
            .take(48)
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        if let Ok(v) = header::HeaderValue::from_str(&list) {
            h.insert("x-gn-missing", v);
        }
    }
    r
}

/// `GET /api/report-data/aws-hourly?from=YYYYMMDDHH00[&to=YYYYMMDDHH00][&stn=155,255][&format=json|awsh][&var=RN|TA]`
/// (또는 `tm=YYYYMMDDHH00` 한 정시 · `tm1`/`tm2`). `format=awsh` 면 기상청 awsh.php 글 꼴(reportdata/awsh.rs).
pub async fn aws_hourly(State(app): State<AppState>, req: Request) -> Response {
    if let Some(r) = gate(&app, req.method(), req.headers()).await {
        return r;
    }
    let Some(q) = query::params(
        req.uri().query(),
        &["from", "to", "tm", "tm1", "tm2", "stn", "format", "var"],
    ) else {
        return bad("쿼리를 못 읽었다(같은 이름 둘 · UTF-8 아님)");
    };
    let awsh_var = match q.get("format").map(String::as_str) {
        None | Some("json") => None,
        Some("awsh") => match awsh::Var::parse(q.get("var").map(String::as_str)) {
            Some(v) => Some(v),
            None => {
                return bad(
                    "var 는 없음 · RN · TA 만(대시보드가 저장하지 않는 요소는 /api/kma/pass 로)",
                );
            }
        },
        Some(_) => return bad("format 은 json · awsh"),
    };
    let (from, to, off_hour) = match aws_window(&q) {
        Ok(w) => w,
        Err(m) => return bad(m),
    };
    if off_hour && awsh_var.is_none() {
        return bad("tm 은 정시(분 00)");
    }
    let stns: Vec<String> = match q.get("stn").map(String::as_str) {
        None | Some("0") => Vec::new(),
        Some(s) => {
            let v: Vec<String> = s.split(',').map(|x| x.trim().to_owned()).collect();
            if v.len() > 60
                || v.iter()
                    .any(|x| x.is_empty() || x.len() > 6 || !x.bytes().all(|b| b.is_ascii_digit()))
            {
                return bad("stn 은 지점 번호를 쉼표로(60개까지, 0 = 모두)");
            }
            v
        }
    };
    if let Some(var) = awsh_var
        && off_hour
    {
        // 기상청 awsh.php 는 정시만 준다 — 분을 주면 머리줄만(0행). 같은 답.
        return awsh_text(StatusCode::OK, awsh::render(var, &[]), &[]);
    }
    with_db(&app, move |con| {
        let (a, b) = (
            from.format("%Y-%m-%d %H:%M").to_string(),
            to.format("%Y-%m-%d %H:%M").to_string(),
        );
        let mut st = con.prepare(
            "SELECT stn, tm, rn_hr1, rn_day, ta, ws, wd, hm, quality FROM obs_hourly
             WHERE tm >= ?1 AND tm <= ?2 ORDER BY tm, CAST(stn AS INTEGER), stn",
        )?;
        let oldest: Option<String> = con
            .query_row("SELECT MIN(tm) FROM obs_hourly", [], |r| r.get(0))
            .optional()?
            .flatten();
        let mut it = st.query([&a, &b])?;
        if let Some(var) = awsh_var {
            let f = |v: ValueRef<'_>| match v {
                ValueRef::Integer(i) => Some(i as f64),
                ValueRef::Real(f) => Some(f),
                _ => None,
            };
            let mut rows = Vec::new();
            let mut have = std::collections::BTreeSet::new();
            while let Some(r) = it.next()? {
                if txt(r.get_ref(8)?) == "fetch_failed" {
                    continue;
                }
                let tm_s = txt(r.get_ref(1)?);
                let Ok(tm) = NaiveDateTime::parse_from_str(&tm_s, "%Y-%m-%d %H:%M") else {
                    continue;
                };
                have.insert(tm);
                let stn = txt(r.get_ref(0)?);
                if !stns.is_empty() && !stns.contains(&stn) {
                    continue;
                }
                rows.push(awsh::Row {
                    stn,
                    tm,
                    rn_hr1: f(r.get_ref(2)?),
                    rn_day: f(r.get_ref(3)?),
                    ta: f(r.get_ref(4)?),
                    ws: f(r.get_ref(5)?),
                    wd: f(r.get_ref(6)?),
                    hm: f(r.get_ref(7)?),
                });
            }
            let mut missing = Vec::new();
            let mut t = from;
            while t <= to {
                if !have.contains(&t) {
                    missing.push(fmt12(t));
                }
                t += TimeDelta::hours(1);
            }
            if have.is_empty() {
                let old = oldest.map_or_else(|| "없음".to_owned(), |o| db_to12(&o));
                return Ok(raw::detail(
                    StatusCode::NOT_FOUND,
                    &format!(
                        "대시보드에 그 정시 관측이 없다({}~{}, 남은 가장 오래된 정시 {old}) — /api/kma/pass 나 직접 길로",
                        fmt12(from),
                        fmt12(to)
                    ),
                ));
            }
            return Ok(awsh_text(StatusCode::OK, awsh::render(var, &rows), &missing));
        }
        let mut rows = Vec::new();
        while let Some(r) = it.next()? {
            let stn = txt(r.get_ref(0)?);
            if !stns.is_empty() && !stns.contains(&stn) {
                continue;
            }
            rows.push(json!({
                "stn": stn,
                "tm": db_to12(&txt(r.get_ref(1)?)),
                "rn_hr1": num(r.get_ref(2)?),
                "rn_day": num(r.get_ref(3)?),
                "ta": num(r.get_ref(4)?),
                "ws": num(r.get_ref(5)?),
                "wd": num(r.get_ref(6)?),
                "hm": num(r.get_ref(7)?),
                "quality": txt(r.get_ref(8)?),
            }));
        }
        Ok(json_res(
            StatusCode::OK,
            &json!({
                "from": fmt12(from),
                "to": fmt12(to),
                "oldest": oldest.map(|o| db_to12(&o)),
                "rows": rows,
            }),
        ))
    })
    .await
}

// ── tide ────────────────────────────────────────────────────────────

/// 메모리 밖 날을 요청 때 받아 줄 수 있는 범위(오늘에서 앞뒤 날 수)
pub const TIDE_FETCH_DAYS: i64 = 400;

/// `GET /api/report-data/tide?obsCode=DT_0062&reqDate=YYYYMMDD` — 공공데이터포털 `GetSurveyTideLevelApiService`(type=json,
/// min=10) 응답과 같은 꼴(`header.resultCode` · `body.items.item[{obsvtrNm, obsrvnDt, bscTdlvHgt, tdlvHgt}]`)로 그날 곡선(10분)을 낸다.
/// 보고서 쪽은 주소 앞부분만 바꾸면 같은 코드로 읽는다(`serviceKey` · `type` · `numOfRows` · `pageNo` 는 받고 버린다, `min` 은 10 만).
/// 조위 수집 메모리(어제 ~ 8일 뒤 예측, 실측은 null)에 그날이 있으면 그것, 없으면 **요청 때 한 번** 대시보드 키로 받아 넘긴다
/// — 오늘 ± [`TIDE_FETCH_DAYS`]일, 저장하지 않는다, 실측 `bscTdlvHgt` 도 받은 그대로.
pub async fn tide(State(app): State<AppState>, req: Request) -> Response {
    if let Some(r) = gate(&app, req.method(), req.headers()).await {
        return r;
    }
    let Some(q) = query::params(req.uri().query(), &["obsCode", "reqDate", "min"]) else {
        return bad("쿼리를 못 읽었다(같은 이름 둘 · UTF-8 아님)");
    };
    let Some(t) = app.tide.clone() else {
        return raw::detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "조위 수집이 꺼져 있다(GN_TIDE)",
        );
    };
    let codes: Vec<&str> = crate::tide::Tide::codes().map(|(c, _)| c).collect();
    let Some(code) = q
        .get("obsCode")
        .and_then(|c| crate::tide::Tide::codes().find(|(k, _)| *k == c.as_str()))
    else {
        return bad(&format!("obsCode 는 {} 가운데 하나", codes.join(" · ")));
    };
    if q.get("min").is_some_and(|m| m != "10") {
        return bad("min 은 10 만(하루 144개)");
    }
    let Some(date) = q
        .get("reqDate")
        .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y%m%d").ok())
    else {
        return bad("reqDate 는 YYYYMMDD");
    };
    let want = date.format("%Y%m%d").to_string();
    let (code, name) = code;
    // (YYYYMMDDHHMM, 실측, 예측)
    let mem: Vec<(String, Option<f64>, Option<f64>)> = t
        .curve(code)
        .map(|(_, _, curve)| {
            curve
                .into_iter()
                .filter(|(tm, _)| tm.starts_with(&want))
                .map(|(tm, v)| (tm, None, v))
                .collect()
        })
        .unwrap_or_default();
    let pts = if mem.is_empty() {
        let today = Local::now().date_naive();
        if (date - today).num_days().abs() > TIDE_FETCH_DAYS {
            return raw::detail(
                StatusCode::NOT_FOUND,
                &format!(
                    "그날은 받지 않는다 — 대시보드가 내는 범위는 오늘 ±{TIDE_FETCH_DAYS}일({} ~ {})",
                    (today - TimeDelta::days(TIDE_FETCH_DAYS)).format("%Y%m%d"),
                    (today + TimeDelta::days(TIDE_FETCH_DAYS)).format("%Y%m%d"),
                ),
            );
        }
        match t.fetch_day(code, date).await {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, code, "보고서용 조위를 요청 때 못 받았다");
                let mut r = raw::detail(
                    StatusCode::BAD_GATEWAY,
                    &format!("조위 API 를 못 불렀다: {e}"),
                );
                r.headers_mut().insert(
                    header::HeaderName::from_static("x-gn-upstream-fail"),
                    header::HeaderValue::from_static("1"),
                );
                return r;
            }
        }
    } else {
        mem
    };
    let items: Vec<Value> = pts
        .into_iter()
        .filter(|(tm, _, _)| tm.starts_with(&want))
        .filter_map(|(tm, o, p)| {
            let t = NaiveDateTime::parse_from_str(&tm, "%Y%m%d%H%M").ok()?;
            Some(json!({
                "obsvtrNm": name,
                "obsrvnDt": t.format("%Y-%m-%d %H:%M").to_string(),
                "bscTdlvHgt": o,
                "tdlvHgt": p,
            }))
        })
        .collect();
    if items.is_empty() {
        return raw::detail(StatusCode::NOT_FOUND, "조위 API 가 그날 곡선을 주지 않았다");
    }
    json_res(
        StatusCode::OK,
        &json!({
            "header": {"resultCode": "00", "resultMsg": "NORMAL_SERVICE"},
            "body": {
                "items": {"item": items},
                "numOfRows": items.len(),
                "pageNo": 1,
                "totalCount": items.len(),
                "type": "json",
            },
        }),
    )
}

// ── nuri ────────────────────────────────────────────────────────────

const NURI_KINDS: [&str; 3] = ["warn", "pre", "cmt"];

fn nuri_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let name = txt(r.get_ref(0)?);
    Ok(json!({
        "kind": txt(r.get_ref(1)?),
        "name": name,
        "path": txt(r.get_ref(6)?),
        "alt": txt(r.get_ref(2)?),
        "issued": txt(r.get_ref(3)?),
        "at": txt(r.get_ref(4)?),
        "bytes": r.get::<_, i64>(5)?,
        "url": format!("/api/report-data/nuri/img?name={name}"),
    }))
}

/// `GET /api/report-data/nuri[?kind=warn|pre|cmt][&at=YYYYMMDDHHMM][&hours=0]`
pub async fn nuri(State(app): State<AppState>, req: Request) -> Response {
    if let Some(r) = gate(&app, req.method(), req.headers()).await {
        return r;
    }
    let Some(q) = query::params(req.uri().query(), &["kind", "at", "hours"]) else {
        return bad("쿼리를 못 읽었다(같은 이름 둘 · UTF-8 아님)");
    };
    let kinds: Vec<&'static str> = match q.get("kind") {
        None => NURI_KINDS.to_vec(),
        Some(k) => match NURI_KINDS.iter().find(|x| **x == k.as_str()) {
            Some(x) => vec![*x],
            None => return bad("kind 는 warn · pre · cmt"),
        },
    };
    let at = match q.get("at") {
        Some(s) => match tm12(s) {
            Some(t) => t,
            None => return bad("at 은 YYYYMMDDHHMM"),
        },
        None => now_min(),
    };
    let Some(hours) = int_in(q.get("hours"), 0, NURI_MAX_HOURS) else {
        return bad("hours 는 0~168");
    };
    with_db(&app, move |con| {
        let cols = "SELECT name, kind, alt, issued, at, length(body), path FROM nuri_img";
        let top = fmt12(at);
        let mut out = Vec::new();
        for k in kinds {
            if hours == 0 {
                let got = con
                    .query_row(
                        &format!(
                            "{cols} WHERE kind=?1 AND at<=?2 ORDER BY at DESC, name DESC LIMIT 1"
                        ),
                        [k, &top],
                        nuri_row,
                    )
                    .optional()?;
                out.extend(got);
            } else {
                let low = fmt12(at - TimeDelta::hours(hours));
                let mut st = con.prepare(&format!(
                    "{cols} WHERE kind=?1 AND at<=?2 AND at>=?3 ORDER BY at DESC, name DESC"
                ))?;
                for v in st.query_map([k, &top, &low], nuri_row)? {
                    out.push(v?);
                }
            }
        }
        Ok(json_res(
            StatusCode::OK,
            &json!({ "at": top, "images": out }),
        ))
    })
    .await
}

/// `GET /api/report-data/nuri/img?name=KTKO50_…png` — 받은 그림 그대로
pub async fn nuri_img(State(app): State<AppState>, req: Request) -> Response {
    if let Some(r) = gate(&app, req.method(), req.headers()).await {
        return r;
    }
    let Some(name) = query::params(req.uri().query(), &["name"])
        .and_then(|q| q.get("name").cloned())
        .filter(|n| {
            !n.is_empty()
                && n.len() <= 120
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-')
        })
    else {
        return bad("name 은 그림 파일 이름");
    };
    with_db(&app, move |con| {
        let got: Option<(String, Vec<u8>)> = con
            .query_row(
                "SELECT ctype, body FROM nuri_img WHERE name=?1",
                [&name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match got {
            None => raw::detail(StatusCode::NOT_FOUND, "받아 둔 그림이 없다"),
            Some((ctype, body)) => {
                let ctype = if ctype.is_ascii() && !ctype.contains(['\r', '\n']) {
                    ctype
                } else {
                    "application/octet-stream".into()
                };
                (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, ctype),
                        // 이름이 같으면 내용도 같다(날씨누리 파일 이름에 발표 시각이 든다)
                        (header::CACHE_CONTROL, "private, max-age=86400".into()),
                    ],
                    body,
                )
                    .into_response()
            }
        })
    })
    .await
}

// ── slide-img ───────────────────────────────────────────────────────

/// 마지막으로 푼 원본 등급(분석 시각, 등급) — 같은 분석을 거듭 물을 때 PNG 를 다시 풀지 않는다
static SLIDE_LAST: std::sync::Mutex<Option<(String, Arc<Grades>)>> = std::sync::Mutex::new(None);

pub(crate) fn slide_grades(
    store: &std::path::Path,
    anal: &str,
) -> Result<Option<Arc<Grades>>, String> {
    let path = store.join(format!("raw_{anal}.png"));
    let key = path.display().to_string();
    // 하루 지나 지운 원본은 기억에 있어도 내지 않는다
    if !path.is_file() {
        return Ok(None);
    }
    {
        let last = SLIDE_LAST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((a, g)) = last.as_ref()
            && *a == key
        {
            return Ok(Some(g.clone()));
        }
    }
    let Ok(png) = std::fs::read(&path) else {
        return Ok(None);
    };
    let g = Arc::new(crate::watch::sansatai::risk::grade_image(&png)?);
    if (g.w, g.h) != crate::watch::sansatai::risk::raw_size() {
        return Err(format!("원본 등급 그림 크기가 다르다({}×{})", g.w, g.h));
    }
    *SLIDE_LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((key, g.clone()));
    Ok(Some(g))
}

/// `GET /api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=1252&h=1611[&g=1,2,3][&srs=4326|3857][&anal=YYYYMMDDHH]`
/// — 받아 둔 산림청 등급으로 그 상자(웹 메르카토르) · 크기의 투명 PNG(reportdata/slide.rs).
pub async fn slide_img(State(app): State<AppState>, req: Request) -> Response {
    slide_with(&app, req, |anal| {
        crate::watch::sansatai::SWITCH
            .get()
            .map(|s| (s.store(), s.pick_anal(anal)))
    })
    .await
}

/// 출처(`src` — 산사태 수집이 꺼졌으면 None, 아니면 (저장 폴더, 고른 분석 시각))를 밖에서 받는 몸통 — 시험이 가짜 폴더를 넣는다
async fn slide_with(
    app: &AppState,
    req: Request,
    src: impl FnOnce(Option<String>) -> Option<(std::path::PathBuf, Option<String>)>,
) -> Response {
    if let Some(r) = gate(app, req.method(), req.headers()).await {
        return r;
    }
    let Some(q) = query::params(req.uri().query(), &["bbox", "w", "h", "g", "srs", "anal"]) else {
        return bad("쿼리를 못 읽었다(같은 이름 둘 · UTF-8 아님)");
    };
    let srs = q.get("srs").map_or("4326", String::as_str);
    let Some(m) = q.get("bbox").and_then(|b| slide::parse_bbox(b, srs)) else {
        return bad(
            "bbox 는 왼,아래,오른,위(srs=4326 경위도 기본 · 3857 미터), srs 는 4326 · 3857",
        );
    };
    let side = |k: &str| {
        q.get(k)
            .filter(|s| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| (1..=slide::MAX_SIDE).contains(n))
    };
    let (Some(w), Some(h)) = (side("w"), side("h")) else {
        return bad("w · h 는 1~4096 픽셀");
    };
    if w * h > slide::MAX_PIXELS {
        return bad("w × h 는 8M 픽셀까지");
    }
    let keep = match q.get("g") {
        None => GradeSet::upto(5),
        Some(g) => match GradeSet::parse(g) {
            Some(k) => k,
            None => return bad("g 는 1~5 등급을 쉼표로(겹침 없이)"),
        },
    };
    let anal = match q.get("anal") {
        None => None,
        Some(a) if a.len() == 10 && a.bytes().all(|b| b.is_ascii_digit()) => Some(a.clone()),
        Some(_) => return bad("anal 은 YYYYMMDDHH"),
    };
    if let Err(e) = slide::covers(m) {
        return raw::detail(StatusCode::NOT_FOUND, &e);
    }
    let Some((store, anal)) = src(anal) else {
        return raw::detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "산사태 수집이 꺼져 있다(GN_SANSATAI)",
        );
    };
    let Some(anal) = anal else {
        return raw::detail(StatusCode::NOT_FOUND, "받아 둔 산림청 위험도가 아직 없다");
    };
    let job = tokio::task::spawn_blocking(move || -> Result<Response, String> {
        let Some(g) = slide_grades(&store, &anal)? else {
            return Ok(raw::detail(
                StatusCode::NOT_FOUND,
                &format!("그 분석({anal})의 산림청 원본 등급 그림이 없다(하루만 둔다)"),
            ));
        };
        let png = slide::render(&g, m, w, h, keep)?;
        let mut r = (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "private, max-age=600"),
            ],
            png,
        )
            .into_response();
        if let Ok(v) = header::HeaderValue::from_str(&anal) {
            r.headers_mut().insert("x-anal", v);
        }
        Ok(r)
    });
    match job.await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "산사태 그림을 못 그렸다");
            raw::detail(StatusCode::INTERNAL_SERVER_ERROR, "산사태 그림을 못 그렸다")
        }
        Err(_) => raw::detail(StatusCode::INTERNAL_SERVER_ERROR, "산사태 그림을 못 그렸다"),
    }
}

// ── vworld-tile ─────────────────────────────────────────────────────

/// `GET /api/report-data/vworld-tile?layer=Satellite&z=10&x=873&y=401` — 브이월드 WMTS 타일 그대로(reportdata/vworld.rs).
/// x = 열(TileCol), y = 행(TileRow) — 브이월드 주소 `…/{layer}/{z}/{y}/{x}.{ext}` 의 차례와 다르니 주의.
pub async fn vworld_tile(State(app): State<AppState>, req: Request) -> Response {
    if let Some(r) = gate(&app, req.method(), req.headers()).await {
        return r;
    }
    let Some(q) = query::params(req.uri().query(), &["layer", "z", "x", "y"]) else {
        return bad("쿼리를 못 읽었다(같은 이름 둘 · UTF-8 아님)");
    };
    let g = |k: &str| q.get(k).map_or("", String::as_str);
    let t = match vworld::Tile::parse(g("layer"), g("z"), g("x"), g("y")) {
        Ok(t) => t,
        Err(m) => return bad(m),
    };
    let Some(v) = vworld::SWITCH.get().cloned() else {
        return raw::detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "브이월드 타일 길이 꺼져 있다(GN_VWORLD_TILE_URL)",
        );
    };
    v.tile(t).await
}

#[cfg(test)]
mod tests;
