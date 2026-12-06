//! 재난상황보고서 서버(jaenan)가 기상청 대신 부르는 세 경로 — `GET /api/alerts/raw` · `/api/kma/raw` · (스위치 뒤) `/api/kma/pass`.
//!
//! 보고서 서버는 이 셋을 **기계 열쇠**(`X-GN-Key`)로 부른다. 파이썬 판 `auth.decide` 는 그 열쇠를 자기 `GN_API_KEY`
//! (환경변수, 없으면 키 파일)와 견준다 — Rust 는 키 파일을 읽지 않으므로 그 값을 모른다. 그래서 통과를 **증명할 수 있을 때만** 답한다(`admitted`):
//!
//! 1. 받는 곳이 local(파이썬 판 `from_server` 가 다른 서버로 넘기지 않는다).
//! 2. 유효한 접속 쿠키(`auth::may_read`) — 그러면 decide 는 열쇠가 맞든 틀리든 통과다(맞으면 MACHINE, 틀리면 쿠키로).
//! 3. 쿠키로 증명이 안 되고 `X-GN-Key` 가 있으면 **파이썬 판에 같은 머리로 묻는다**(`machine`): 쿠키만 뺀 같은 머리글 ·
//!    같은 손님 줄(X-Forwarded-For) · 같은 Host 로 `GET /api/kma/raw?path=` 를 보내, 처리기까지 닿은 404 `보관하지 않는 자료`
//!    가 오면 통과다. decide 는 쿠키를 보기 **전에** 이 컴퓨터 · 계정 없음 · 기계 열쇠로 통과시키고, 이 경로들은 쿠키와 상관없는
//!    갈래만 탄다 — 물은 답이 통과면 진짜 요청도 통과다(그 사이 열쇠를 바꾸는 몇 ms 만 남는다).
//! 4. 나머지는 파이썬 판으로 넘긴다(401 · 403 · 이 컴퓨터 · 계정 없는 서버 등).
//!
//! 세 경로 모두 답이 사람에 따라 달라지지 않는다(처리기가 `request.state.user` 를 보지 않는다).
//! 갈아타기(5단계) 때는 3 을 Rust 의 `GN_API_KEY`(환경변수) 견주기로 바꾼다 — PORTING.md '남은 일' 4.

pub mod euc;
pub mod pass;

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use flate2::{Decompress, FlushDecompress, Status};
use rusqlite::{Connection, OptionalExtension, types::ValueRef};

use crate::{
    AppState, auth, clock,
    cpyjson::{self, Val},
    ported, proxy, query, setting,
};

/// 파이썬 판 kma.RAW_PATHS — 받은 그대로 30시간 두는 기상청 원문.
pub const RAW_PATHS: [&str; 3] = [
    "/api/typ01/cgi-bin/url/nph-aws2_min",
    "/api/typ01/cgi-bin/url/nph-dfs_vsrt_grd",
    "/api/typ01/url/sfc_aws_day.php",
];

/// 파이썬 판 main.ALERT_RAW_KEYS
const ALERT_RAW_KEYS: [&str; 10] = [
    "REG_UP",
    "REG_UP_KO",
    "REG_ID",
    "REG_KO",
    "TM_FC",
    "TM_EF",
    "WRN",
    "LVL",
    "CMD",
    "ED_TM",
];

/// 묻기(3)에 쓰는 경로 — 처리기는 DB 도 바깥도 부르지 않고 404 를 낸다(`path` 가 비었다).
const PROBE: &str = "/api/kma/raw?path=";
const PROBE_DETAIL: &str = "보관하지 않는 자료";

/// FastAPI HTTPException 의 JSON(`{"detail": …}`).
pub(crate) fn detail(code: StatusCode, msg: &str) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({ "detail": msg }).to_string(),
    )
        .into_response()
}

/// 파이썬 판 decide 가 이 GET 을 통과시킬 것이 확실한가(위 1~3). 아니면 false(→ 파이썬 판).
pub(crate) async fn admitted(app: &AppState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    let Some(db) = app.db.clone() else {
        return false;
    };
    let h = headers.clone();
    let job = tokio::task::spawn_blocking(move || -> anyhow::Result<(bool, bool)> {
        let con = db.open()?;
        Ok((setting::origin_local(&con)?, auth::may_read(&con, &h)?))
    });
    let (local, session) = match job.await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "로그인을 못 읽어 파이썬 판으로 넘긴다");
            return false;
        }
        Err(e) => {
            tracing::warn!(error = %e, "로그인 확인 실패 — 파이썬 판으로 넘긴다");
            return false;
        }
    };
    if !local {
        return false;
    }
    if session {
        return true;
    }
    headers.contains_key("x-gn-key") && machine(app, peer, headers).await
}

/// 기계 열쇠 — 파이썬 판에 쿠키만 뺀 같은 머리로 묻는다(위 3).
async fn machine(app: &AppState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    let mut h = headers.clone();
    h.remove(header::COOKIE);
    let Some((status, body)) = proxy::probe(&app.up, peer, &h, PROBE).await else {
        return false;
    };
    status == 404
        && serde_json::from_slice::<serde_json::Value>(&body)
            .is_ok_and(|v| v == serde_json::json!({ "detail": PROBE_DETAIL }))
}

/// 쿼리 — 날것이 ASCII 일 때만(starlette 는 날 바이트를 latin-1 로 읽는다), 같은 이름 둘 · UTF-8 아님은 None.
fn ask(
    req: &Request,
    known: &[&'static str],
) -> Option<std::collections::HashMap<&'static str, String>> {
    let q = req.uri().query();
    if !q.unwrap_or("").is_ascii() {
        return None;
    }
    query::params(q, known)
}

async fn answer<F>(app: AppState, peer: SocketAddr, req: Request, make: F) -> Response
where
    F: FnOnce(&Connection) -> anyhow::Result<Option<Response>> + Send + 'static,
{
    if let Some(db) = app.db.clone() {
        let path = req.uri().path().to_owned();
        let job = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Response>> {
            let con = db.open()?;
            make(&con)
        });
        match job.await {
            Ok(Ok(Some(res))) => return ported::stamp(res),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!(%path, error = %e, "못 읽어 파이썬 판으로 넘긴다"),
            Err(e) => tracing::warn!(%path, error = %e, "처리 실패 — 파이썬 판으로 넘긴다"),
        }
    }
    proxy::send(&app.up, peer, req).await
}

// ── /api/alerts/raw ─────────────────────────────────────────────────

/// `tm` — 비었으면 지금, 12자리 ASCII 숫자면 그 시각(틀린 날짜는 400). 그 밖(파이썬 `strptime` 이 달리 읽을 수 있는 꼴 ·
/// 유니코드 숫자 등)은 None(넘김).
#[derive(Debug, PartialEq)]
enum Tm {
    Now,
    At(NaiveDateTime),
    Bad,
}

fn tm(s: &str) -> Option<Tm> {
    if s.is_empty() {
        return Some(Tm::Now);
    }
    if s.len() != 12 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // 열두 자리면 파이썬 정규식의 첫 맞음은 두 자리씩이다(한 자리 갈래로 맞으면 글자가 남아 ValueError)
    let n = |a: usize, b: usize| s[a..b].parse::<u32>().ok();
    let (y, m, d, h, mi) = (n(0, 4)?, n(4, 6)?, n(6, 8)?, n(8, 10)?, n(10, 12)?);
    let at = NaiveDate::from_ymd_opt(i32::try_from(y).ok()?, m, d)
        .and_then(|day| day.and_hms_opt(h, mi, 0))
        .filter(|_| y >= 1); // 파이썬 datetime 은 1년부터
    Some(at.map_or(Tm::Bad, Tm::At))
}

/// 파이썬 판 db.alert_raw_at — 그 시각 (받은 때, 본문). 그 시각 3분 안에 특보를 받은 기록이 없거나 원자료를 두기 시작하기 전이면 None.
fn alert_raw_at(con: &Connection, t: NaiveDateTime) -> rusqlite::Result<Option<(String, String)>> {
    let hi = t.format("%Y-%m-%d %H:%M").to_string();
    let lo = (t - Duration::minutes(3))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let first: Option<String> =
        con.query_row("SELECT MIN(at) AS a FROM alert_raw", [], |r| r.get(0))?;
    let pair = |r: &rusqlite::Row| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?));
    if first.as_ref().is_none_or(|f| hi < *f) {
        return con
            .query_row("SELECT at, body FROM alert_raw_bf WHERE at=?1", [&hi], pair)
            .optional();
    }
    let seen = con
        .query_row(
            "SELECT 1 FROM snapshot WHERE kind='alerts' AND base_time BETWEEN ?1 AND ?2 LIMIT 1",
            [&lo, &hi],
            |_| Ok(()),
        )
        .optional()?;
    if seen.is_none() {
        return Ok(None);
    }
    con.query_row(
        "SELECT at, body FROM alert_raw WHERE at<=?1 ORDER BY at DESC LIMIT 1",
        [&hi],
        pair,
    )
    .optional()
}

/// 기상청 wrn_now_data(disp=0) 글 모양(euc-kr). 파이썬 판과 같은 바이트를 장담 못 하면 None.
fn alert_text(at: &str, body: &str) -> Option<Response> {
    // X-GN-Alert-At 머리 — starlette 는 latin-1 로 쓴다(그 밖은 500), 제어 글자는 넘긴다
    if !at.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return None;
    }
    let rows = cpyjson::loads(body).ok()?;
    if rows.has_lone() {
        return None;
    }
    let Val::List(rows) = rows else {
        return None; // dict 를 돌면 열쇠 글의 .get → AttributeError(500)
    };
    let mut lines = vec![
        "#START7777".to_owned(),
        format!("# gn-monitor 특보 원자료 — {at} 에 받은 것"),
    ];
    for r in &rows {
        if !matches!(r, Val::Obj(_)) {
            return None;
        }
        let cells: Vec<String> = ALERT_RAW_KEYS
            .iter()
            .map(|k| r.get(k).map_or_else(String::new, Val::py_str))
            .collect();
        lines.push(cells.join(", ") + "=");
    }
    lines.push("#7777END".to_owned());
    let bytes = euc::encode(&lines.join("\n"))?;
    Some(
        (
            [
                (header::CONTENT_TYPE, "text/plain; charset=euc-kr"),
                (header::HeaderName::from_static("x-gn-alert-at"), at),
            ],
            bytes,
        )
            .into_response(),
    )
}

/// `GET /api/alerts/raw?tm=YYYYMMDDHHMM`
pub async fn alerts_raw(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let asked = (req.method() == Method::GET)
        .then(|| ask(&req, &["tm"]))
        .flatten()
        .and_then(|p| tm(p.get("tm").map_or("", String::as_str)));
    let Some(asked) = asked else {
        return proxy::send(&app.up, peer, req).await;
    };
    if !admitted(&app, peer, req.headers()).await {
        return proxy::send(&app.up, peer, req).await;
    }
    answer(app, peer, req, move |con| {
        let now = clock::now();
        let t = match asked {
            Tm::Bad => return Ok(Some(detail(StatusCode::BAD_REQUEST, "tm=YYYYMMDDHHMM"))),
            Tm::At(t) => t.min(now),
            Tm::Now => now,
        };
        // 1000년 앞은 파이썬 strftime 이 %Y 를 채우지 않는다(같은 열쇠를 장담 못 함)
        if t.year() < 1000 {
            return Ok(None);
        }
        match alert_raw_at(con, t)? {
            None => Ok(Some(detail(
                StatusCode::NOT_FOUND,
                "그 시각 특보 수집 기록이 없다",
            ))),
            Some((at, body)) => Ok(alert_text(&at, &body)),
        }
    })
    .await
}

// ── /api/kma/raw ────────────────────────────────────────────────────

/// 파이썬 `zlib.decompress` — 끝난 뒤 남은 바이트는 버린다(파이썬도), 모자라거나 깨졌으면 None(파이썬 판 500).
fn inflate(z: &[u8]) -> Option<Vec<u8>> {
    let mut d = Decompress::new(true);
    let mut out: Vec<u8> = Vec::with_capacity(z.len().saturating_mul(4).min(1 << 24));
    loop {
        out.reserve(out.len().max(64 * 1024));
        let (i, o) = (d.total_in(), d.total_out());
        let rest = z.get(usize::try_from(i).ok()?..)?;
        match d.decompress_vec(rest, &mut out, FlushDecompress::None) {
            Ok(Status::StreamEnd) => return Some(out),
            Ok(_) if d.total_in() == i && d.total_out() == o => return None,
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

/// starlette `Response(media_type=…)` — `text/` 로 시작하고 charset 이 없으면 `; charset=utf-8` 을 붙인다.
pub(crate) fn media(ctype: &str) -> String {
    let mt = if ctype.is_empty() {
        "text/plain"
    } else {
        ctype
    };
    if mt.starts_with("text/") && !mt.to_lowercase().contains("charset=") {
        format!("{mt}; charset=utf-8")
    } else {
        mt.to_owned()
    }
}

/// 머리에 그대로 실을 수 있는 content-type — 보이는 ASCII(속 빈칸은 됨), 앞뒤 빈칸 없음.
pub(crate) fn plain_ctype(s: &str) -> bool {
    s.bytes().all(|b| (0x20..0x7f).contains(&b)) && s.trim() == s
}

/// `GET /api/kma/raw?path=…&q=…`
pub async fn kma_raw(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let asked = (req.method() == Method::GET)
        .then(|| ask(&req, &["path", "q"]))
        .flatten()
        .and_then(|p| {
            Some((
                p.get("path")?.clone(),
                p.get("q").cloned().unwrap_or_default(),
            ))
        });
    let Some((path, q)) = asked else {
        return proxy::send(&app.up, peer, req).await; // path 빠짐(422) 등
    };
    if !admitted(&app, peer, req.headers()).await {
        return proxy::send(&app.up, peer, req).await;
    }
    answer(app, peer, req, move |con| {
        if !RAW_PATHS.contains(&path.as_str()) {
            return Ok(Some(detail(StatusCode::NOT_FOUND, PROBE_DETAIL)));
        }
        let got = con
            .query_row(
                "SELECT ctype, body FROM kma_raw WHERE key=?1",
                [format!("{path}?{q}")],
                |r| {
                    let ctype = match r.get_ref(0)? {
                        ValueRef::Text(t) => std::str::from_utf8(t).ok().map(str::to_owned),
                        _ => None,
                    };
                    let body = match r.get_ref(1)? {
                        ValueRef::Blob(b) => Some(b.to_vec()),
                        _ => None, // 글이면 zlib.decompress(str) TypeError
                    };
                    Ok((ctype, body))
                },
            )
            .optional()?;
        let Some((ctype, body)) = got else {
            return Ok(Some(detail(StatusCode::NOT_FOUND, "받아 둔 원문이 없다")));
        };
        let (Some(ctype), Some(z)) = (ctype, body) else {
            return Ok(None);
        };
        if !plain_ctype(&ctype) {
            return Ok(None);
        }
        let Some(body) = inflate(&z) else {
            return Ok(None);
        };
        Ok(Some(
            ([(header::CONTENT_TYPE, media(&ctype))], body).into_response(),
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use chrono::NaiveDate;
    use rusqlite::Connection;

    use super::{Tm, alert_raw_at, alert_text, inflate, media, plain_ctype, tm};

    #[test]
    fn tm_like_strptime() {
        let at = |y, m, d, h, mi| {
            Tm::At(
                NaiveDate::from_ymd_opt(y, m, d)
                    .unwrap()
                    .and_hms_opt(h, mi, 0)
                    .unwrap(),
            )
        };
        assert_eq!(tm(""), Some(Tm::Now));
        assert_eq!(tm("202612051050"), Some(at(2026, 12, 5, 10, 50)));
        assert_eq!(tm("202402292359"), Some(at(2024, 2, 29, 23, 59)));
        // 파이썬 strptime 이 ValueError(400) 를 내는 열두 자리
        for bad in [
            "202613011200",
            "202602300000",
            "202312320000",
            "202612052400",
            "202612051060",
            "000012051050",
            "202600051050",
            "202612001050",
            "202302290000",
        ] {
            assert_eq!(tm(bad), Some(Tm::Bad), "{bad}");
        }
        // 파이썬 판이 달리 읽을 수 있는 꼴 — 넘긴다
        for odd in [
            "2026120510",
            "2026120510500",
            " 202612051050",
            "２０２６12051050",
            "2026-12-0510",
        ] {
            assert_eq!(tm(odd), None, "{odd}");
        }
    }

    fn db() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE alert_raw (at TEXT PRIMARY KEY, body TEXT NOT NULL);
             CREATE TABLE alert_raw_bf (at TEXT PRIMARY KEY, body TEXT NOT NULL);
             CREATE TABLE snapshot (kind TEXT NOT NULL, base_time TEXT NOT NULL, fetched_at TEXT NOT NULL, payload TEXT NOT NULL,
               PRIMARY KEY (kind, base_time));",
        )
        .unwrap();
        con
    }

    #[test]
    fn raw_at_like_python() {
        let con = db();
        let t = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        // 원자료가 없으면 채워 넣은 10분 시각과 꼭 같을 때만
        con.execute_batch("INSERT INTO alert_raw_bf VALUES ('2026-12-05 10:50', 'bf')")
            .unwrap();
        assert_eq!(
            alert_raw_at(&con, t("2026-12-05 10:50")).unwrap(),
            Some(("2026-12-05 10:50".into(), "bf".into()))
        );
        assert_eq!(alert_raw_at(&con, t("2026-12-05 10:51")).unwrap(), None);
        con.execute_batch(
            "INSERT INTO alert_raw VALUES ('2026-12-05 11:00', 'a'), ('2026-12-05 11:30', 'b');
             INSERT INTO snapshot VALUES ('alerts', '2026-12-05 11:33', '', '{}');",
        )
        .unwrap();
        // 처음 원자료 앞은 여전히 채워 넣기 표
        assert_eq!(
            alert_raw_at(&con, t("2026-12-05 10:50"))
                .unwrap()
                .unwrap()
                .1,
            "bf"
        );
        // 3분 안에 받은 기록이 있어야
        assert_eq!(alert_raw_at(&con, t("2026-12-05 11:32")).unwrap(), None);
        assert_eq!(
            alert_raw_at(&con, t("2026-12-05 11:35"))
                .unwrap()
                .unwrap()
                .1,
            "b"
        );
        assert_eq!(alert_raw_at(&con, t("2026-12-05 11:37")).unwrap(), None);
    }

    #[tokio::test]
    async fn alert_text_like_python() {
        let body = r#"[{"REG_UP": "L1000000", "REG_KO": "창원", "TM_FC": 202612051000, "LVL": null, "CMD": 1.5, "X": 1},
                       {"WRN": "호우", "ED_TM": [1, "a"], "REG_ID": {"k": true}}]"#;
        let res = alert_text("2026-12-05 10:00", body).unwrap();
        assert_eq!(res.headers()["content-type"], "text/plain; charset=euc-kr");
        assert_eq!(res.headers()["x-gn-alert-at"], "2026-12-05 10:00");
        // 파이썬 판 글(utf-8 로 견준 뒤 euc-kr 바이트는 euc 시험이 본다)
        let want = "#START7777\n# gn-monitor 특보 원자료 — 2026-12-05 10:00 에 받은 것\n\
                    L1000000, , , 창원, 202612051000, , , None, 1.5, =\n\
                    , , {'k': True}, , , , 호우, , , [1, 'a']=\n#7777END";
        let got = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        assert_eq!(got.to_vec(), super::euc::encode(want).unwrap());
        // 넘기는 꼴: dict · 목록 속 글 · KS X 1001 밖 글자 · 머리에 못 싣는 시각
        assert!(alert_text("t", r#"{"a": 1}"#).is_none());
        assert!(alert_text("t", "[1]").is_none());
        assert!(alert_text("t", r#"[{"REG_KO": "똠"}]"#).is_none());
        assert!(alert_text("t", r#"[{"REG_KO": "\ud800"}]"#).is_none());
        assert!(alert_text("시각", "[]").is_none());
        assert!(alert_text("t", "[").is_none());
    }

    #[test]
    fn inflate_like_zlib() {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        e.write_all(&data).unwrap();
        let z = e.finish().unwrap();
        assert_eq!(inflate(&z).unwrap(), data);
        let mut junk = z.clone();
        junk.extend_from_slice(b"junk");
        assert_eq!(inflate(&junk).unwrap(), data); // 파이썬도 남은 것을 버린다
        assert!(inflate(&z[..z.len() - 2]).is_none()); // incomplete or truncated stream
        assert!(inflate(b"not zlib").is_none());
        assert!(inflate(b"").is_none());
    }

    #[test]
    fn media_like_starlette() {
        assert_eq!(media(""), "text/plain; charset=utf-8");
        assert_eq!(media("text/plain"), "text/plain; charset=utf-8");
        assert_eq!(
            media("text/plain;charset=euc-kr"),
            "text/plain;charset=euc-kr"
        );
        assert_eq!(media("text/csv; CHARSET=x"), "text/csv; CHARSET=x");
        assert_eq!(media("TEXT/x"), "TEXT/x");
        assert_eq!(
            media("application/octet-stream"),
            "application/octet-stream"
        );
        assert!(plain_ctype("text/plain; charset=euc-kr"));
        assert!(!plain_ctype(" text/plain"));
        assert!(!plain_ctype("text/plain\r\nx: y"));
        assert!(!plain_ctype("text/평문"));
    }
}
