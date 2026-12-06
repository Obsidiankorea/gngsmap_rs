//! 담아 둔 재현 사례 — `GET /api/demo` · `GET /api/demo/{사례}`(화면의 '재현 사례 — 지난 호우', 경로 이름은 화면 그대로).
//! 없앤 시연 서버(굳힌 state 로 돌던 판)와는 다른 것이다 — 이 사례는 실황 서버 화면이 받아 그린다.
//!
//! 사례 파일은 `server/data/cases/<사례>.json`(바이너리에 넣는다). 사례를 더하면 `CASES` 도 고친다.
//! 표에 없는 이름(파이썬 판은 그 자리에서 받아 만들거나 404, 또는 같은 폴더의 다른 파일)은 넘긴다.

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Path, Request, State, rejection::PathRejection},
    http::header,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use crate::{AppState, ported, proxy};

struct Case {
    slug: &'static str,
    title: &'static str,
    note: &'static str,
    fake: bool,
    scale: f64,
    body: &'static str,
}

/// 같은 폴더의 상황판단회의 문구 후보(server/data/cases/meeting_phrases.json) — 파이썬 판 load 가 이 이름으로도 읽는다
const PHRASES: &str = include_str!("../data/cases/meeting_phrases.json");

/// 파이썬 판 demo.CASES 차례 그대로
const CASES: [Case; 3] = [
    Case {
        slug: "20260828",
        title: "2026.8.28. 경남 호우",
        note: "김해 율하 123.5㎜/일, 창원 111.0㎜/일. 8.27. 11시 진영 47.5㎜/시.",
        fake: false,
        scale: 1.0,
        body: include_str!("../data/cases/20260828.json"),
    },
    Case {
        slug: "20260828peak",
        title: "2026.8.28. 11시 — 한창 올 때",
        note: "봉우리에서 끊은 화면. 그 시각 발표된 초단기예측이 함께 담겼다.",
        fake: false,
        scale: 1.0,
        body: include_str!("../data/cases/20260828peak.json"),
    },
    Case {
        slug: "20260828x2",
        title: "2026.8.28. 호우 ×2 (가상)",
        note: "같은 사례의 실측값을 두 배로 키운 시연용. 실제 발생한 값이 아니다.",
        fake: true,
        scale: 2.0,
        body: include_str!("../data/cases/20260828x2.json"),
    },
];

fn listing() -> Value {
    Value::Array(
        CASES
            .iter()
            .map(|c| {
                json!({"slug": c.slug, "title": c.title, "note": c.note, "fake": c.fake,
                       "scale": c.scale, "ready": true, "bytes": c.body.len()})
            })
            .collect(),
    )
}

pub async fn list(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, _| {
        Ok(Some(ported::json(&json!({"cases": listing()}))))
    })
    .await
}

pub async fn one(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    slug: Result<Path<String>, PathRejection>,
    req: Request,
) -> Response {
    // 깨진 %XX 등 — axum 의 400 이 아니라 파이썬 판 답으로
    let Ok(Path(slug)) = slug else {
        return proxy::send(&app.up, peer, req).await;
    };
    ported::read(app, peer, req, move |_, _| {
        // JSONResponse(json.loads(파일)) — 값이 같으면 되므로 파일 글을 그대로 낸다
        let body = CASES.iter().find(|c| c.slug == slug).map(|c| c.body);
        // 파이썬 판 없이(GN_NO_PYTHON) — 같은 폴더의 다른 파일(load 가 읽는다)도, 없으면 404(만들기는 기상청을 부른다 — 표의 사례는 다 있다)
        let body = match body {
            None if crate::nopy::on() && slug == "meeting_phrases" => Some(PHRASES),
            None if crate::nopy::on() => {
                let mut r = ported::json(&json!({"detail": format!("모르는 사례: {slug}")}));
                *r.status_mut() = axum::http::StatusCode::NOT_FOUND;
                return Ok(Some(r));
            }
            b => b,
        };
        Ok(body.map(|b| ([(header::CONTENT_TYPE, "application/json")], b).into_response()))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::CASES;

    #[test]
    fn cases_parse() {
        // server/data/cases — 이 저장소가 원본이다. 화면(JSONResponse allow_nan=False)이 받을 수 있는 값이어야 한다(NaN 은 serde 도 못 읽는다)
        for c in &CASES {
            serde_json::from_str::<serde_json::Value>(c.body).unwrap();
            assert_eq!(c.fake, c.scale != 1.0, "{}", c.slug);
        }
        serde_json::from_str::<serde_json::Value>(super::PHRASES).unwrap();
    }
}
