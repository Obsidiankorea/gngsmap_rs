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

pub async fn root(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let to = location(req.uri().query());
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
}
