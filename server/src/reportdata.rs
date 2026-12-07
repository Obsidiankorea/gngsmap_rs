//! 보고서 서버(재난상황보고서 · jaenan-weather 와 그 Rust 판)용 읽기 경로 — `GET /api/report-data/*`.
//! 계약(요청 · 응답 꼴 · 이름)은 docs/REPORT-DATA.md. 파이썬 판에 없던 경로라 넘길 곳이 없다 — 늘 Rust 가 답한다.
//!
//! 문: `/api/kma/raw` 와 같은 `raw::admitted`(받는 곳 local + 접속 쿠키 또는 기계 열쇠 `X-GN-Key` = `GN_API_KEY`).
//! 통과 못 하면 401. GET 밖은 405.
//!
//! | 경로 | 출처 |
//! |---|---|
//! | `aws-hourly` | DB `obs_hourly`(rain 수집기 — 경남 56지점 정시, 보관 `retention.obs_days`) |
//! | `tide` | 조위 메모리(`GN_TIDE`)의 앞날 예측 곡선(10분) — 공공데이터포털 조위 API 와 같은 인자 · 응답 꼴 |
//! | `nuri` · `nuri/img` | DB `nuri_img`(gn-collect `nuri` — 날씨누리 특보 · 예비특보 지도 · 날씨해설 그림, 7일) |

use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{Local, NaiveDateTime, TimeDelta, Timelike};
use rusqlite::{Connection, OptionalExtension, types::ValueRef};
use serde_json::{Value, json};

use crate::{AppState, auth, query, raw};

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

/// `GET /api/report-data/aws-hourly?from=YYYYMMDDHH00[&to=YYYYMMDDHH00][&stn=155,255]`
pub async fn aws_hourly(State(app): State<AppState>, req: Request) -> Response {
    if let Some(r) = gate(&app, req.method(), req.headers()).await {
        return r;
    }
    let Some(q) = query::params(req.uri().query(), &["from", "to", "stn"]) else {
        return bad("쿼리를 못 읽었다(같은 이름 둘 · UTF-8 아님)");
    };
    let Some(from) = q.get("from").and_then(|s| tm12(s)) else {
        return bad("from 은 YYYYMMDDHH00(정시)");
    };
    let to = match q.get("to") {
        Some(s) => match tm12(s) {
            Some(t) => t,
            None => return bad("to 는 YYYYMMDDHH00(정시)"),
        },
        None => {
            let n = now_min();
            n.with_minute(0).unwrap_or(n)
        }
    };
    if from.minute() != 0 || to.minute() != 0 {
        return bad("from · to 는 정시(분 00)");
    }
    if to < from || (to - from).num_hours() > AWS_MAX_HOURS {
        return bad("to 는 from 뒤 31일(744시간) 안");
    }
    let stns: Vec<String> = match q.get("stn") {
        None => Vec::new(),
        Some(s) => {
            let v: Vec<String> = s.split(',').map(|x| x.trim().to_owned()).collect();
            if v.len() > 60
                || v.iter()
                    .any(|x| x.is_empty() || x.len() > 6 || !x.bytes().all(|b| b.is_ascii_digit()))
            {
                return bad("stn 은 지점 번호를 쉼표로(60개까지)");
            }
            v
        }
    };
    with_db(&app, move |con| {
        let (a, b) = (
            from.format("%Y-%m-%d %H:%M").to_string(),
            to.format("%Y-%m-%d %H:%M").to_string(),
        );
        let mut st = con.prepare(
            "SELECT stn, tm, rn_hr1, rn_day, ta, ws, wd, hm, quality FROM obs_hourly
             WHERE tm >= ?1 AND tm <= ?2 ORDER BY tm, CAST(stn AS INTEGER), stn",
        )?;
        let mut rows = Vec::new();
        let mut it = st.query([&a, &b])?;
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
        let oldest: Option<String> = con
            .query_row("SELECT MIN(tm) FROM obs_hourly", [], |r| r.get(0))
            .optional()?
            .flatten();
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

/// `GET /api/report-data/tide?obsCode=DT_0062&reqDate=YYYYMMDD` — 공공데이터포털 `GetSurveyTideLevelApiService`(type=json,
/// min=10) 응답과 같은 꼴(`header.resultCode` · `body.items.item[{obsrvnDt, tdlvHgt}]`)로 그날 예측 곡선(10분)을 낸다.
/// 보고서 쪽은 주소만 바꾸면 같은 코드로 읽는다(`serviceKey` · `type` · `min` · `numOfRows` · `pageNo` 는 받고 버린다).
/// 실측(`bscTdlvHgt`)은 내지 않는다(null) — 보고서는 예측만 쓴다.
pub async fn tide(State(app): State<AppState>, req: Request) -> Response {
    if let Some(r) = gate(&app, req.method(), req.headers()).await {
        return r;
    }
    let Some(q) = query::params(req.uri().query(), &["obsCode", "reqDate"]) else {
        return bad("쿼리를 못 읽었다(같은 이름 둘 · UTF-8 아님)");
    };
    let Some(t) = app.tide.clone() else {
        return raw::detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "조위 수집이 꺼져 있다(GN_TIDE)",
        );
    };
    let codes: Vec<&str> = crate::tide::Tide::codes().map(|(c, _)| c).collect();
    let Some(code) = q.get("obsCode").filter(|c| codes.contains(&c.as_str())) else {
        return bad(&format!("obsCode 는 {} 가운데 하나", codes.join(" · ")));
    };
    let Some(date) = q
        .get("reqDate")
        .filter(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y%m%d").ok())
    else {
        return bad("reqDate 는 YYYYMMDD");
    };
    let Some((name, _day, curve)) = t.curve(code) else {
        return raw::detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "아직 받은 조위 예측이 없다",
        );
    };
    let want = date.format("%Y%m%d").to_string();
    let items: Vec<Value> = curve
        .into_iter()
        .filter(|(tm, _)| tm.starts_with(&want))
        .filter_map(|(tm, v)| {
            let t = NaiveDateTime::parse_from_str(&tm, "%Y%m%d%H%M").ok()?;
            Some(json!({
                "obsvtrNm": name,
                "obsrvnDt": t.format("%Y-%m-%d %H:%M").to_string(),
                "bscTdlvHgt": Value::Null,
                "tdlvHgt": v,
            }))
        })
        .collect();
    if items.is_empty() {
        return raw::detail(
            StatusCode::NOT_FOUND,
            "그날 예측이 없다(받아 둔 것은 어제 ~ 8일 뒤)",
        );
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

#[cfg(test)]
mod tests;
