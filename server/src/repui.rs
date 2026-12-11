//! 보고서 앱 화면 중계 — gisang.day `/rep/…` → 보고서 서버(`GN_REPORT_URL`, jaenan_rs gn-report-server).
//!
//! 보고서 창은 PC 앱(기상재난관리)과 **같은 화면 파일**을 띄운다(jaenan_rs `webui/static` — 서버가 `/ui/…` 로 준다).
//! 화면이 부르는 것은 `webui/static/web.js` 가 `<뿌리>/api/ui/{이름}` 으로 보낸다 — 여기서 뿌리는 `/rep/`.
//! 넘기는 것: `ui/…`(화면 파일, GET) · `api/ui/ev`(진행 소식, GET) · `api/ui/{이름}`(POST) · `files/{이름}`(만든 파일, GET)
//! · `release/status.json` 과 `release/app/` 의 PC 판 설치 파일(GET — 설정 › PC 판 내려받기, 보고서 서버가 GitHub 릴리즈를 받아 둔 것).
//! 로그인은 앞 문(nopy gate)이 이미 걸었고, 여기서 한 번 더 본다(`auth::may_read`). 보고서 서버 토큰은 여기서 붙인다(화면은 모른다).

use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::{AppState, auth};

/// 설정 › PC 판 내려받기 — 보고서 서버 배포 거울(`/release/app/`)에서 넘겨도 되는 설치 파일
const PC_FILES: [&str; 4] = [
    "JaenanGisang-win-Setup.exe",
    "JaenanGisang-win-Portable.zip",
    "JaenanGisang-osx-Setup.pkg",
    "JaenanGisang-osx-Portable.zip",
];

/// 화면이 보내는 본문 한도 — 인자 몇 개(옵션 · 제목)
const BODY_MAX: usize = 1024 * 1024;

fn plain(code: StatusCode, msg: &str) -> Response {
    (code, [(header::CACHE_CONTROL, "no-store")], msg.to_owned()).into_response()
}

/// 넘겨도 되는 길인가 — (길, 오래 걸리는 것인가)
fn allowed(method: &Method, rest: &str) -> Option<bool> {
    let safe =
        |s: &str| !s.is_empty() && !s.split('/').any(|c| c.is_empty() || c == "." || c == "..");
    match (method, rest) {
        (&Method::GET, r) if r.starts_with("ui/") && safe(&r[3..]) => Some(false),
        (&Method::GET, "api/ui/ev") => Some(false),
        (&Method::POST, r)
            if r.starts_with("api/ui/") && safe(&r[7..]) && !r[7..].contains('/') =>
        {
            Some(false)
        }
        (&Method::GET, r) if r.starts_with("files/") && safe(&r[6..]) && !r[6..].contains('/') => {
            Some(true)
        }
        (&Method::GET, "release/status.json") => Some(false),
        (&Method::GET, r)
            if r.strip_prefix("release/app/")
                .is_some_and(|f| PC_FILES.contains(&f)) =>
        {
            Some(true)
        }
        _ => None,
    }
}

pub async fn handle(State(app): State<AppState>, req: Request) -> Response {
    let Some(out) = app.out.clone() else {
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "보고서 서버 연결(GN_REPORTS)이 꺼져 있다",
        );
    };
    let Some(db) = app.db.clone() else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let (parts, body) = req.into_parts();
    let path = parts.uri.path();
    let rest = path.strip_prefix("/rep/").unwrap_or("");
    if path == "/rep" || path == "/rep/" {
        return (
            StatusCode::SEE_OTHER,
            [(header::LOCATION, "/rep/ui/index.html")],
        )
            .into_response();
    }
    let Some(long) = allowed(&parts.method, rest) else {
        return plain(StatusCode::NOT_FOUND, "없는 주소");
    };
    let h = parts.headers.clone();
    let ok = tokio::task::spawn_blocking(move || auth::may_read(&db.open()?, &h)).await;
    if !matches!(ok, Ok(Ok(true))) {
        return plain(StatusCode::UNAUTHORIZED, "로그인이 필요합니다");
    }
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else {
        return plain(StatusCode::PAYLOAD_TOO_LARGE, "본문이 너무 큽니다");
    };
    let mut url = format!("{}/{rest}", out.report.trim_end_matches('/'));
    if let Some(q) = parts.uri.query() {
        url.push('?');
        url.push_str(q);
    }
    let client = if long { &out.long } else { &out.short };
    let mut rb = client
        .request(parts.method.clone(), &url)
        .header(header::AUTHORIZATION, out.bearer());
    if parts.method == Method::POST {
        rb = rb
            .header(header::CONTENT_TYPE, "application/json")
            .body(bytes.to_vec());
    }
    let r = match rb.send().await {
        Ok(r) => r,
        Err(e) => {
            return plain(
                StatusCode::BAD_GATEWAY,
                &format!(
                    "보고서 서버에 닿지 않는다 — {}",
                    out.mask(&crate::outbound::httpx_text(&e))
                ),
            );
        }
    };
    let st = StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let keep = [header::CONTENT_TYPE, header::CONTENT_DISPOSITION];
    let hs: Vec<(header::HeaderName, HeaderValue)> = keep
        .iter()
        .filter_map(|k| r.headers().get(k).map(|v| (k.clone(), v.clone())))
        .collect();
    let b = match r.bytes().await {
        Ok(b) => b,
        Err(e) => {
            return plain(
                StatusCode::BAD_GATEWAY,
                &format!(
                    "보고서 서버 답을 다 받지 못했다 — {}",
                    out.mask(&crate::outbound::httpx_text(&e))
                ),
            );
        }
    };
    let mut resp = Response::builder()
        .status(st)
        .header(header::CACHE_CONTROL, "no-store");
    for (k, v) in hs {
        resp = resp.header(k, v);
    }
    resp.body(Body::from(b))
        .unwrap_or_else(|_| plain(StatusCode::BAD_GATEWAY, "답을 만들지 못했다"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_four_paths() {
        assert_eq!(allowed(&Method::GET, "ui/index.html"), Some(false));
        assert_eq!(allowed(&Method::GET, "ui/panels/opt_kit.js"), Some(false));
        assert_eq!(allowed(&Method::GET, "api/ui/ev"), Some(false));
        assert_eq!(allowed(&Method::POST, "api/ui/init"), Some(false));
        assert_eq!(allowed(&Method::GET, "files/a.hwp"), Some(true));
        assert_eq!(allowed(&Method::GET, "ui/../api/run/weather"), None);
        assert_eq!(allowed(&Method::GET, "ui//x"), None);
        assert_eq!(allowed(&Method::POST, "api/ui/a/b"), None);
        assert_eq!(allowed(&Method::GET, "api/run/weather"), None);
        assert_eq!(allowed(&Method::POST, "api/settings"), None);
        assert_eq!(allowed(&Method::GET, "files/../x"), None);
        assert_eq!(allowed(&Method::DELETE, "api/ui/init"), None);
        assert_eq!(allowed(&Method::GET, "release/status.json"), Some(false));
        assert_eq!(
            allowed(&Method::GET, "release/app/JaenanGisang-win-Setup.exe"),
            Some(true)
        );
        assert_eq!(
            allowed(&Method::GET, "release/app/JaenanGisang-osx-Setup.pkg"),
            Some(true)
        );
        assert_eq!(allowed(&Method::GET, "release/app/releases.win.json"), None);
        assert_eq!(
            allowed(&Method::GET, "release/dashboard/gn-dashboard-win.zip"),
            None
        );
        assert_eq!(
            allowed(&Method::POST, "release/app/JaenanGisang-win-Setup.exe"),
            None
        );
    }
}
