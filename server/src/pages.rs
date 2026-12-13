//! 화면 첫 주소 — 파이썬 판 main.root_to_map: `GET /` · `/index.html` → 307 `/map.html`(쿼리 그대로).
//!
//! 종합 대시보드(index.html)는 폐기 — 지도 화면으로 보낸다. 로그인 판단은 다른 옮긴 읽기와 같다(`ported::read` — 유효한 접속일 때만,
//! 로그인 없음 303 · 이 컴퓨터 · 기계 열쇠 등은 파이썬 판). 위치 머리는 starlette RedirectResponse 처럼
//! `quote(url, safe=":/%#?=@[]!$&'()*+,;")` — ASCII 밖 바이트가 든 쿼리는 넘긴다(starlette 는 latin-1 로 읽어 다시 utf-8 로 누른다).

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::{AppState, ported};

/// 파이썬 `urllib.parse.quote(s, safe=":/%#?=@[]!$&'()*+,;")` — ASCII 만(아니면 None).
fn quote(s: &str) -> Option<String> {
    if !s.is_ascii() {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~:/%#?=@[]!$&'()*+,;".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Some(out)
}

/// `/map.html` + (`?` + 쿼리, 쿼리가 비어 있지 않으면)
fn location(query: Option<&str>) -> Option<String> {
    match query.filter(|q| !q.is_empty()) {
        Some(q) => quote(&format!("/map.html?{q}")),
        None => Some("/map.html".to_owned()),
    }
}

/// 휴대폰(User-Agent 에 Mobi · iPhone, iPad 는 빼고)이고 「PC 화면으로」를 고르지 않았으면(쿠키 `gn_desktop=1` 없음) 모바일 화면으로.
/// 브라우저 스크립트(map.html 머리)만으로는 탭 복원 · 데스크톱 사이트 요청 등에서 놓쳐서(사용자 2026-12-13) 서버가 먼저 본다
pub(crate) fn phone(headers: &axum::http::HeaderMap) -> bool {
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let desktop = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|c| c.split(';'))
        .any(|c| c.trim() == "gn_desktop=1");
    (ua.contains("Mobi") || ua.contains("iPhone")) && !ua.contains("iPad") && !desktop
}

pub async fn root(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let q = req.uri().query().filter(|q| !q.is_empty());
    let to = if q.is_none() && phone(req.headers()) {
        Some("/m.html".to_owned())
    } else {
        location(q)
    };
    ported::read(app, peer, req, move |_, _| {
        Ok(to.map(|to| {
            (
                StatusCode::TEMPORARY_REDIRECT,
                [
                    (header::LOCATION, to),
                    (header::CONTENT_LENGTH, "0".to_owned()),
                ],
            )
                .into_response()
        }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_like_starlette() {
        assert_eq!(location(None).unwrap(), "/map.html");
        assert_eq!(location(Some("")).unwrap(), "/map.html");
        assert_eq!(
            location(Some("show=a&demo=1")).unwrap(),
            "/map.html?show=a&demo=1"
        );
        // 파이썬 3.13 quote(..., safe=":/%#?=@[]!$&'()*+,;") 로 잰 값
        assert_eq!(
            location(Some("a=%EA%B0%80|b\"c{d}^`<>\\ ~")).unwrap(),
            "/map.html?a=%EA%B0%80%7Cb%22c%7Bd%7D%5E%60%3C%3E%5C%20~"
        );
        assert!(location(Some("a=가")).is_none());
    }

    #[test]
    fn 휴대폰이면_모바일() {
        let h = |ua: &str, cookie: &str| {
            let mut m = axum::http::HeaderMap::new();
            m.insert(header::USER_AGENT, ua.parse().unwrap());
            if !cookie.is_empty() {
                m.insert(header::COOKIE, cookie.parse().unwrap());
            }
            phone(&m)
        };
        let android = "Mozilla/5.0 (Linux; Android 14; SM-S918N) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36";
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
        let ipad = "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
        let pc = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
        assert!(h(android, "") && h(iphone, "a=1"));
        assert!(!h(ipad, "") && !h(pc, ""));
        assert!(
            !h(android, "x=1; gn_desktop=1"),
            "PC 화면으로를 고른 휴대폰"
        );
        assert!(h(android, "gn_desktop=0"));
    }
}
