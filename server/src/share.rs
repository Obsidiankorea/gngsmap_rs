//! 태풍 브리핑 공유 링크 — 파이썬 판 main.share_page · share_data(app/share.py `path`).
//!
//! - `GET /t/{token}` — 링크가 있으면 화면 파일 t.html(`server/data/static/t.html` 사본, 시험이 원본과 바이트로 견준다).
//! - `GET /t/{token}/data.json` — `state/share/<token>.json` 그대로.
//!
//! auth.OPEN('/t/') 이라 로그인 · 받는 곳(from_server 는 /api/ 만) 판단이 없다 — 누구에게나 같은 답이다.
//! Rust 가 답하지 않고 넘기는 것: GET 아닌 것(HEAD 포함) · Range(FileResponse 가 자른다) · 인코딩된 경로(%XX) ·
//! 토큰 꼴이 아님 · 링크 없음(404 글은 파이썬 판이) · 시연판(GN_DEMO · GN_SNAP — 그 판 state 는 사본) · state 없음.
//! FileResponse 의 ETag · Last-Modified · Accept-Ranges 머리는 붙이지 않는다(grid 경계 파일 · qpf 그림과 같은 약속).
//!
//! `POST /api/reports/brief-sample`(GN_REPORTS=1 · GN_WRITE=1 — write.rs 문을 지난 뒤, 관리자) — 파이썬 판 share.sample:
//! `state/share/typhoon-brief-sample.json` 에 가상 브리핑 자료(`server/data/samples/typhoon_brief.json` 사본)를 다시 쓰고
//! `{"ok": true, "share": "<GN_PUBLIC_URL>/t/typhoon-brief-sample"}`. 파이썬 판 링크 앞은 키 파일의 PUBLIC_URL — Rust 는 GN_PUBLIC_URL.

use std::{net::SocketAddr, path::Path};

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{Method, header},
    response::{IntoResponse, Response},
};

use crate::{
    AppState, ported, proxy,
    write::{Out, internal, ok},
};

/// app/web/static/t.html 사본 — 파이썬 판은 부를 때마다 그 파일을 읽는다
const PAGE: &[u8] = include_bytes!("../data/static/t.html");

/// app/samples/typhoon_brief.json 사본(가상 4기관 자료)
const BRIEF_SAMPLE: &[u8] = include_bytes!("../data/samples/typhoon_brief.json");
const SAMPLE_TOKEN: &str = "typhoon-brief-sample";

/// 파이썬 판 share.sample — 부를 때마다 다시 써서 30일 지우기에 걸리지 않게. 폴더 · 파일을 못 만들면 500(파이썬 판 OSError).
pub(crate) fn brief_sample(state: &Path, public_url: &str) -> Out {
    let dir = state.join("share");
    let wrote = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(format!("{SAMPLE_TOKEN}.json")), BRIEF_SAMPLE));
    match wrote {
        Ok(()) => {
            ok(&serde_json::json!({"ok": true, "share": format!("{public_url}/t/{SAMPLE_TOKEN}")}))
        }
        Err(_) => internal(),
    }
}

/// 파이썬 판 share.OK — `^[A-Za-z0-9_-]{12,32}$`(경로에는 줄바꿈이 %0A 로만 오므로 `$` 의 끝 줄바꿈은 생각할 것 없다)
fn token_ok(t: &str) -> bool {
    (12..=32).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 시연판(파이썬 판 config.DEMO) — 그 판의 state 는 사본이라 Rust 의 GN_STATE 와 다르다
fn demo() -> bool {
    ["GN_DEMO", "GN_SNAP"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

/// 공유 자료 파일 — 파이썬 판 share.path(꼴이 맞고 파일이 있으면).
fn shared(state: &Path, tok: &str) -> Option<std::path::PathBuf> {
    if !token_ok(tok) {
        return None;
    }
    let p = state.join("share").join(format!("{tok}.json"));
    p.is_file().then_some(p)
}

#[derive(Clone, Copy)]
enum Kind {
    Page,
    Data,
}

/// 답할 수 있으면 응답, 아니면 None(파이썬 판).
fn answer(state: &Path, path: &str) -> Option<Response> {
    let rest = path.strip_prefix("/t/")?;
    let (tok, kind) = match rest.strip_suffix("/data.json") {
        Some(t) => (t, Kind::Data),
        None => (rest, Kind::Page),
    };
    if tok.contains(['/', '%']) {
        return None;
    }
    let file = shared(state, tok)?;
    Some(match kind {
        // no_cache_html 미들웨어가 text/html 의 Cache-Control 을 바꾼다
        Kind::Page => (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache, must-revalidate"),
            ],
            PAGE,
        )
            .into_response(),
        Kind::Data => (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "private, max-age=600"),
            ],
            std::fs::read(file).ok()?,
        )
            .into_response(),
    })
}

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if req.method() == Method::GET
        && !req.headers().contains_key(header::RANGE)
        && !demo()
        && let Some(db) = app.db.as_ref()
    {
        let state = db.state.clone();
        let path = req.uri().path().to_owned();
        match tokio::task::spawn_blocking(move || answer(&state, &path)).await {
            Ok(Some(res)) => return ported::stamp(res),
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "공유 링크 처리 실패 — 파이썬 판으로 넘긴다"),
        }
    }
    proxy::send(&app.up, peer, req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_is_html() {
        // server/data/static/t.html 을 바이너리에 넣는다
        assert!(std::str::from_utf8(PAGE).is_ok_and(|s| s.starts_with("<!doctype html>")));
    }

    #[test]
    fn brief_sample_parses_and_serves() {
        // server/data/samples/typhoon_brief.json — 이 저장소가 원본이다
        assert!(serde_json::from_slice::<serde_json::Value>(BRIEF_SAMPLE).is_ok());
        let dir = std::env::temp_dir().join(format!("gn-brief-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let Out::Sec(r) = brief_sample(&dir, "http://x.test") else {
            panic!("200 이어야 한다")
        };
        assert_eq!(r.status(), 200);
        assert_eq!(
            std::fs::read(dir.join("share/typhoon-brief-sample.json")).unwrap(),
            BRIEF_SAMPLE
        );
        // share 가 파일이면 파이썬 판 mkdir FileExistsError(500)
        std::fs::remove_dir_all(dir.join("share")).unwrap();
        std::fs::write(dir.join("share"), b"x").unwrap();
        assert!(matches!(brief_sample(&dir, "http://x.test"), Out::Bare(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn token_shape_is_share_ok() {
        for ok in ["abcdefghijkl", "A-_0123456789", &"x".repeat(32)] {
            assert!(token_ok(ok), "{ok}");
        }
        for bad in [
            "abcdefghijk",
            &"x".repeat(33),
            "abcdefghijk.",
            "abcdefghijk\n",
            "가나다라마바사아자차카타",
            "abcdefghijk%41",
        ] {
            assert!(!token_ok(bad), "{bad}");
        }
    }

    #[test]
    fn answers_only_existing_links() {
        let dir = std::env::temp_dir().join(format!("gn-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("share/typhoon-brief-sample.json.d")).unwrap();
        std::fs::write(dir.join("share/abcdefghijkl.json"), b"{\"frames\":[]}").unwrap();
        std::fs::rename(
            dir.join("share/typhoon-brief-sample.json.d"),
            dir.join("share/zzzzzzzzzzzz.json"),
        )
        .unwrap();
        assert!(answer(&dir, "/t/abcdefghijkl").is_some());
        assert!(answer(&dir, "/t/abcdefghijkl/data.json").is_some());
        // 폴더 · 없는 것 · 꼴이 아님 · 인코딩 · 더 깊은 경로는 파이썬 판(404)
        for p in [
            "/t/zzzzzzzzzzzz",
            "/t/nonexistent00",
            "/t/short",
            "/t/abcdefghijk%6C",
            "/t/abcdefghijkl/x/data.json",
            "/t/abcdefghijkl/",
        ] {
            assert!(answer(&dir, p).is_none(), "{p}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
