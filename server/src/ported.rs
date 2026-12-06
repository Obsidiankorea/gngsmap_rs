//! 옮긴 읽기(GET) 경로의 공통 틀 — 통과가 확실하고 답을 만들 수 있을 때만 Rust 가 답하고,
//! 나머지(다른 방법 · 로그인 판단 · 없는 자료 · 오류)는 전부 파이썬 판으로 넘긴다.

use std::net::SocketAddr;

use axum::{
    extract::Request,
    http::{HeaderValue, Method, header},
    response::{IntoResponse, Response},
};
use rusqlite::Connection;
use serde_json::Value;

use crate::{
    AppState,
    auth::{self, User},
    db::Db,
    proxy, setting,
};

/// 파이썬 판 main.SEC_HEAD
const SEC_HEAD: [(&str, &str); 4] = [
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "SAMEORIGIN"),
    ("referrer-policy", "strict-origin-when-cross-origin"),
    (
        "permissions-policy",
        "geolocation=(), microphone=(), payment=()",
    ),
];

/// `make` 가 `Ok(None)` 이면 '여기서 답할 것이 아니다' — 오류 응답(404 · 422)도 파이썬 판이 만든다.
/// 답이 사용자에 따라 달라지지 않는 경로용 — 유효한 접속이면 된다(`auth::may_read`).
pub async fn read<F>(app: AppState, peer: SocketAddr, req: Request, make: F) -> Response
where
    F: FnOnce(&Db, &Connection) -> anyhow::Result<Option<Response>> + Send + 'static,
{
    serve(app, peer, req, Gate::Session, move |db, con, _| {
        make(db, con)
    })
    .await
}

/// 답이 로그인한 사람(아이디 · 역할 · 시군)에 따라 달라지는 경로용 — 파이썬 판 `decide` 가 그 사람으로
/// 통과시킬 것이 확실할 때만(`auth::user`) `make` 를 부른다.
pub async fn read_as<F>(app: AppState, peer: SocketAddr, req: Request, make: F) -> Response
where
    F: FnOnce(&Db, &Connection, &User) -> anyhow::Result<Option<Response>> + Send + 'static,
{
    serve(app, peer, req, Gate::User, move |db, con, u| match u {
        Some(u) => make(db, con, u),
        None => Ok(None),
    })
    .await
}

enum Gate {
    Session,
    User,
}

async fn serve<F>(app: AppState, peer: SocketAddr, req: Request, gate: Gate, make: F) -> Response
where
    F: FnOnce(&Db, &Connection, Option<&User>) -> anyhow::Result<Option<Response>> + Send + 'static,
{
    // Range 요청은 파이썬 판(FileResponse)이 처리한다 — 파이썬 판 없이(GN_NO_PYTHON)는 Range 를 무시하고 전부(200)
    if req.method() == Method::GET
        && (crate::nopy::on() || !req.headers().contains_key(header::RANGE))
        && let Some(db) = app.db.clone()
    {
        let headers = req.headers().clone();
        let method = req.method().clone();
        let path = req.uri().path().to_owned();
        let at = path.clone();
        let job = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Response>> {
            let con = db.open()?;
            let who = match gate {
                Gate::Session => {
                    if !auth::may_read(&con, &headers)? {
                        return Ok(None);
                    }
                    None
                }
                Gate::User => match auth::user(&con, &headers, &method, &at)? {
                    Some(u) => Some(u),
                    None => return Ok(None),
                },
            };
            // '서버에서 받기'(origin server · mix)면 파이썬 판이 다른 서버로 넘긴다 — 모든 옮긴 경로에서 그 판단을 맡긴다
            if !setting::origin_local(&con)? {
                return Ok(None);
            }
            make(&db, &con, who.as_ref())
        });
        match job.await {
            Ok(Ok(Some(res))) => return stamp(res),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!(%path, error = %e, "못 읽어 파이썬 판으로 넘긴다"),
            Err(e) => tracing::warn!(%path, error = %e, "처리 실패 — 파이썬 판으로 넘긴다"),
        }
    }
    proxy::send(&app.up, peer, req).await
}

/// `read` 와 같은 문(GET · Range 없음 · 유효한 접속 · 받는 곳 local)만 — 답은 부르는 쪽이 비동기로 만든다(보고서 서버 묻기).
/// (요청을 빌려 기다리지 않게 — Body 는 Sync 가 아니다) 방법 · 머리글은 미리 떼어 준다.
pub async fn allowed(app: &AppState, method: Method, headers: axum::http::HeaderMap) -> bool {
    if method != Method::GET || (headers.contains_key(header::RANGE) && !crate::nopy::on()) {
        return false;
    }
    let Some(db) = app.db.clone() else {
        return false;
    };
    let job = tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
        let con = db.open()?;
        Ok(auth::may_read(&con, &headers)? && setting::origin_local(&con)?)
    });
    match job.await {
        Ok(Ok(ok)) => ok,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "못 읽어 파이썬 판으로 넘긴다");
            false
        }
        Err(e) => {
            tracing::warn!(error = %e, "처리 실패 — 파이썬 판으로 넘긴다");
            false
        }
    }
}

pub fn json(body: &Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

pub fn stamp(mut res: Response) -> Response {
    let h = res.headers_mut();
    for (k, v) in SEC_HEAD {
        h.insert(k, HeaderValue::from_static(v));
    }
    // 누가 답했나 — 비교기가 '넘긴 것'을 '옮긴 것'으로 세지 않게
    h.insert("x-gn-by", HeaderValue::from_static("rust"));
    res
}
