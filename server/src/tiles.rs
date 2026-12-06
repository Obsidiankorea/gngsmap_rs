//! 지형 · 건물 확대 조각 — `GET /terrain/t/{layer}/{z}/{x}/{y}.png`(파이썬 판 main.terrain_tile).
//! **파이썬 판 없이(GN_NO_PYTHON=1)만** 쓴다(`nopy::defined` 가 묻는다).
//!
//! 조각 폴더는 `GN_TERRAIN`(언레이드: `$PY/terrain` 을 읽기 전용으로 붙인다). 없거나 그 조각이 없으면 투명 1px, 하루 캐시.

use std::path::PathBuf;

use axum::{
    extract::Request,
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::ported;

fn detail(code: StatusCode, msg: &str) -> Response {
    let mut res = ported::json(&json!({"detail": msg}));
    *res.status_mut() = code;
    res
}

fn percent(s: &str) -> String {
    let b: Vec<u8> = percent_decode(s.as_bytes());
    String::from_utf8_lossy(&b).into_owned()
}

fn percent_decode(s: &[u8]) -> Vec<u8> {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%'
            && i + 3 <= s.len()
            && let (Some(a), Some(b)) = (hex(s[i + 1]), hex(s[i + 2]))
        {
            out.push(a * 16 + b);
            i += 3;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// 빈 조각 — 투명 1px(파이썬 판 _BLANK_PNG)
const BLANK_PNG: &[u8; 68] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x04\x00\x00\x00\xb5\x1c\x0c\x02\x00\x00\x00\x0b\x49\x44\x41\x54\x78\x9c\x63\x60\x60\x00\x00\x00\x03\x00\x01\xb8\xad\x3a\x63\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

/// FastAPI `int` 경로 조각 — 앞뒤 공백 · 부호 · 앞 0 을 받아 정수로
fn path_int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, d) = match t.as_bytes().first()? {
        b'-' => (true, &t[1..]),
        b'+' => (false, &t[1..]),
        _ => (false, t),
    };
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: i64 = d.parse().ok()?;
    Some(if neg { -v } else { v })
}

/// GET /terrain/t/{layer}/{z}/{x}/{y}.png — 지형 · 건물 확대 조각(GN_TERRAIN 폴더, 없으면 투명), 하루 캐시
fn terrain_tile(path: &str) -> Option<Response> {
    let rest = path.strip_prefix("/terrain/t/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [layer, z, x, yf] = parts.as_slice() else {
        return None;
    };
    let y = yf.strip_suffix(".png").filter(|y| !y.is_empty())?;
    let (Some(z), Some(x), Some(y)) = (
        path_int(&percent(z)),
        path_int(&percent(x)),
        path_int(&percent(y)),
    ) else {
        return Some(detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "z · x · y 는 정수",
        ));
    };
    let layer = percent(layer);
    if !matches!(layer.as_str(), "relief" | "low" | "bldg") {
        return Some(detail(StatusCode::NOT_FOUND, "Not Found"));
    }
    let cache = (header::CACHE_CONTROL, "public, max-age=86400");
    let file = std::env::var_os("GN_TERRAIN")
        .filter(|p| !p.is_empty())
        .map(|p| {
            PathBuf::from(p)
                .join(&layer)
                .join(z.to_string())
                .join(x.to_string())
                .join(format!("{y}.png"))
        })
        .filter(|p| p.is_file())
        .and_then(|p| std::fs::read(p).ok());
    let body = file.unwrap_or_else(|| BLANK_PNG.to_vec());
    Some(([(header::CONTENT_TYPE, "image/png"), cache], body).into_response())
}

/// 넘기던 자리(`nopy::defined`)가 묻는다 — 조각 경로면 답, 아니면 None(요청은 돌려준다)
#[allow(clippy::result_large_err)]
pub fn answer(req: Request) -> Result<Response, Request> {
    if req.method() == Method::GET && req.uri().path().starts_with("/terrain/t/") {
        let path = req.uri().path().to_owned();
        return terrain_tile(&path).ok_or(req);
    }
    Err(req)
}

#[cfg(test)]
mod tests {
    use super::{BLANK_PNG, path_int, percent, terrain_tile};

    #[test]
    fn decode() {
        assert_eq!(percent("a%2Db"), "a-b");
    }

    #[test]
    fn tiles() {
        assert_eq!(path_int("012"), Some(12));
        assert_eq!(path_int("-3"), Some(-3));
        assert_eq!(path_int("x"), None);
        assert!(terrain_tile("/terrain/t/relief/1/2/3.png").is_some());
        assert_eq!(
            terrain_tile("/terrain/t/nope/1/2/3.png").unwrap().status(),
            404
        );
        assert_eq!(
            terrain_tile("/terrain/t/relief/a/2/3.png")
                .unwrap()
                .status(),
            422
        );
        assert!(terrain_tile("/terrain/t/relief/1/2.png").is_none());
        // 파이썬 판 _BLANK_PNG 와 같은 바이트
        let hex: String = BLANK_PNG.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c020000000b49444154789c636060000000030001b8ad3a630000000049454e44ae426082"
        );
    }
}
