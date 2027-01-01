//! 파이썬 판 없이 — `GN_NO_PYTHON=1`(정확히 이 글, **기본 꺼짐**). 갈아타기(5단계 — 파이썬 판을 끈 뒤) 전용.
//!
//! 켜면 Rust 는 파이썬 판(:8000)에 **아무것도 넘기지도 묻지도 않는다**:
//! - 문(`gate`) — 모든 요청에 파이썬 판 need_login(auth.decide 전부 · 기계 열쇠는 Rust 의 `GN_API_KEY`)을 건다. 401 · 403 · 303 을 Rust 가 낸다.
//!   통과한 '이 컴퓨터' · 기계 열쇠 · 계정 없는 서버는 안쪽 머리(`x-gn-nopy`, 프로세스마다 다른 값)로 옮긴 읽기 경로에 알린다(`auth::may_read` · `user`).
//! - '파이썬 판과 같음을 증명할 때만' 문(runtime.json `ai_nocache` · 위키 비우기 증명 · 판정값 막 바뀜 · 받는 곳 server/mix · Range)은 없애고
//!   Rust 가 지금 센 값으로 답한다. 하천 · 조위 · 산사태 · 지구 좌표는 Rust 메모리(켜기가 그 스위치를 강제한다 — `start`).
//! - 넘기던 자리(`proxy::send`)는 `refuse` — 정한 답(아래 표) · 405 · 404 · 503(Rust 가 이 요청에 답하지 못함).
//!   파이썬 판에 묻던 자리(`proxy::probe` · `machine_get`)는 None(묻지 않는다).
//!
//! 표는 docs/PORTING.md '파이썬 판 없이' 절.

use std::{net::SocketAddr, path::Path, sync::OnceLock};

use axum::{
    extract::{ConnectInfo, Request},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};

use crate::{AppState, auth, ported, runtime::to_json_val, write};

/// 안쪽 머리 — 문이 통과시킨 손님 종류(손님이 보낸 같은 이름 머리는 문이 지운다)
const PASS: &str = "x-gn-nopy";

struct NoPy {
    app: AppState,
    /// 안쪽 머리 값의 앞(프로세스마다 다르다)
    nonce: String,
    key: Option<String>,
}

static NOPY: OnceLock<NoPy> = OnceLock::new();

/// 스위치(`GN_NO_PYTHON=1`) — 켜기 전에도 읽는다(프로세스 동안 같다)
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("GN_NO_PYTHON").as_deref() == Ok("1"))
}

/// 꺼진 스위치를 가른다 — (있어야 뜨는 것, 없어도 뜨되 적어 둘 것). PC 가 스스로 모을 때(`pc`)는 앞 둘(state · 쓰기)만 꼭 있으면 된다:
/// 나머지는 PC 에 없는 폴더 · 키라 그 층만 비운다. 나스가 멈춘 날 지도가 아예 안 뜨는 것보다 낫다
fn missing(need: &[(&'static str, bool)], pc: bool) -> (Vec<&'static str>, Vec<&'static str>) {
    let off = |l: &[(&'static str, bool)]| -> Vec<&'static str> {
        l.iter().filter(|(_, ok)| !ok).map(|(n, _)| *n).collect()
    };
    let (must, rest) = need.split_at(if pc { 2 } else { need.len() });
    (off(must), off(rest))
}

/// 켜기 — 꺼져 있으면 아무것도 하지 않는다. 켰는데 Rust 가 혼자 답하는 데 필요한 스위치가 꺼져 있으면 **뜨지 않는다**([`missing`]).
pub fn start(app: &AppState, writes: bool) -> anyhow::Result<()> {
    if !on() {
        return Ok(());
    }
    let need: [(&str, bool); 8] = [
        ("GN_STATE(쓸 수 있는 state)", app.db.is_some()),
        ("GN_WRITE=1", writes),
        (
            "GN_AI_WIKI=1(+ GN_WIKI)",
            crate::wiki::SWITCH.get().is_some(),
        ),
        ("GN_TIDE=1", app.tide.is_some()),
        ("GN_RIVER=1", crate::river::SWITCH.get().is_some()),
        (
            "GN_ITS=1(하천 응답의 도로)",
            crate::its::SWITCH.get().is_some(),
        ),
        ("GN_SAFETY=1", crate::safety::SWITCH.get().is_some()),
        ("GN_GEOCODE=1", crate::geocode::SWITCH.get().is_some()),
    ];
    let (stop, blank) = missing(&need, crate::via::own());
    if !stop.is_empty() {
        anyhow::bail!(
            "GN_NO_PYTHON=1 인데 같이 켜야 할 스위치가 꺼져 있다: {}",
            stop.join(" · ")
        );
    }
    if !blank.is_empty() {
        tracing::warn!(
            "이 PC 가 스스로 모으는 대시보드 — 꺼진 스위치의 층은 비어 있다: {}",
            blank.join(" · ")
        );
    }
    let opt: [(&str, bool); 7] = [
        (
            "GN_COLLECT_ALL=1(서버 안 수집 — 끄면 수집기 컨테이너가 따로 돌아야 한다)",
            crate::runner::SWITCH.get().is_some(),
        ),
        ("GN_REPORTS=1(보고서 창)", app.out.is_some()),
        (
            "GN_REPORTS_TICK=1(17시 대기)",
            app.out.as_ref().is_some_and(|o| o.tick),
        ),
        (
            "GN_AIWATCH=1(AI 알림)",
            crate::aiwatch::SWITCH.get().is_some(),
        ),
        ("GN_LAW=1(법령 감시)", crate::watch::LAW.get().is_some()),
        (
            "GN_SANSATAI=1(산림청 산사태)",
            crate::watch::sansatai::SWITCH.get().is_some(),
        ),
        (
            "GN_KMA_PASS=1(기상청 대신 받기)",
            crate::raw::pass::SWITCH.get().is_some(),
        ),
    ];
    for (n, ok) in opt {
        if !ok {
            tracing::warn!(
                "파이썬 판 없이 — {n} 꺼짐: 그 경로는 503(Rust 가 답하지 못함)으로 답한다"
            );
        }
    }
    let mut raw = [0u8; 16];
    getrandom::getrandom(&mut raw).map_err(|e| anyhow::anyhow!("난수를 얻지 못했다: {e}"))?;
    let nonce: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let key = std::env::var("GN_API_KEY")
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty());
    let _ = NOPY.set(NoPy {
        app: app.clone(),
        nonce,
        key,
    });
    tracing::warn!(
        "파이썬 판 없이(GN_NO_PYTHON=1) — 넘기기를 하지 않는다: 옮기지 않은 경로는 정한 답 · 404 · 503"
    );
    Ok(())
}

// ── 문 ──────────────────────────────────────────────────────────────

/// 문이 통과시킨 손님 — 옮긴 읽기 경로가 쿠키 접속 대신 받는다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passed {
    /// auth.LOCAL — 이 컴퓨터(관리자)
    Local,
    /// auth.MACHINE — 기계 열쇠(도, GET 만)
    Machine,
    /// 계정 없는 서버 · OPEN 경로(사용자 None)
    Nobody,
}

impl Passed {
    /// `auth::user` 가 줄 사용자. 계정 없는 서버는 아이디 없는 관리자(파이썬 판 사용자 None — `u.get("role", "admin")` ·
    /// 시군 제한 없음 · 화면 기억 열쇠 없음)
    pub fn user(self) -> Option<auth::User> {
        match self {
            Self::Local => Some(auth::User {
                id: 0,
                login: "local".into(),
                role: auth::Role::Admin,
                sigun: None,
            }),
            Self::Machine => Some(auth::User {
                id: 0,
                login: "machine".into(),
                role: auth::Role::Do,
                sigun: None,
            }),
            Self::Nobody => Some(auth::User {
                id: 0,
                login: String::new(),
                role: auth::Role::Admin,
                sigun: None,
            }),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Machine => "machine",
            Self::Nobody => "nobody",
        }
    }
}

/// 문이 단 안쪽 머리 — 켜져 있고 값이 이 프로세스 것일 때만
pub fn passed(h: &HeaderMap) -> Option<Passed> {
    let n = NOPY.get()?;
    let v = h.get(PASS)?.to_str().ok()?;
    let (nonce, kind) = v.split_once(':')?;
    if nonce != n.nonce {
        return None;
    }
    match kind {
        "local" => Some(Passed::Local),
        "machine" => Some(Passed::Machine),
        "nobody" => Some(Passed::Nobody),
        _ => None,
    }
}

/// 문을 지난 손님(요청 extensions) — `refuse` 가 관리자 전용 답에 쓴다
#[derive(Clone, Debug)]
enum Caller {
    Pass(Passed),
    User { role: String, login: String },
}

/// 일정 시간 견주기(`hmac.compare_digest` 처럼 — 길이는 드러난다)
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn detail(code: StatusCode, msg: &str) -> Response {
    let mut res = ported::json(&json!({"detail": msg}));
    *res.status_mut() = code;
    res
}

/// 파이썬 판 `quote(s, safe="")`
fn quote_all(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 모든 요청의 문(main 이 켜졌을 때만 가장 바깥에 단다) — 파이썬 판 need_login.
pub async fn gate(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Response {
    req.headers_mut().remove(PASS);
    let Some(n) = NOPY.get() else {
        return detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "파이썬 판 없이 — 켜지 않았다",
        );
    };
    let Some(db) = n.app.db.clone() else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let (h, method, path) = (
        req.headers().clone(),
        req.method().as_str().to_owned(),
        req.uri().path().to_owned(),
    );
    let key_ok = match (h.get("x-gn-key"), &n.key) {
        (Some(k), Some(mine)) => same(k.as_bytes(), mine.as_bytes()),
        _ => false,
    };
    let (m2, p2) = (method.clone(), path.clone());
    let got = tokio::task::spawn_blocking(move || {
        let con = db.open_rw()?;
        write::need_login(&con, &h, peer, &m2, &p2, key_ok)
    })
    .await;
    let caller = match got {
        Ok(Ok(write::Login::Pass(w))) => match w {
            write::Who::Nobody => Caller::Pass(Passed::Nobody),
            write::Who::Local => Caller::Pass(Passed::Local),
            write::Who::User(a) => Caller::User {
                role: a.role,
                login: a.login,
            },
        },
        Ok(Ok(write::Login::Machine)) => Caller::Pass(Passed::Machine),
        Ok(Ok(write::Login::Deny(401))) => {
            if path.starts_with("/api/") || method != "GET" {
                return (
                    StatusCode::UNAUTHORIZED,
                    [(header::CONTENT_TYPE, "application/json")],
                    json!({"detail": "로그인이 필요하다"}).to_string(),
                )
                    .into_response();
            }
            let nxt = match req.uri().query() {
                Some(q) => format!("{path}?{q}"),
                None => path.clone(),
            };
            let to = format!("/login.html?next={}", quote_all(&nxt));
            return (StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response();
        }
        Ok(Ok(write::Login::Deny(_))) => {
            return (
                StatusCode::FORBIDDEN,
                [(header::CONTENT_TYPE, "application/json")],
                json!({"detail": "이 계정으로는 할 수 없다"}).to_string(),
            )
                .into_response();
        }
        Ok(Err(e)) => {
            tracing::warn!(%path, error = %e, "파이썬 판 없이 — 로그인 판단 실패");
            return detail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "로그인 판단을 하지 못했다",
            );
        }
        Err(_) => {
            return detail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "로그인 판단을 하지 못했다",
            );
        }
    };
    if let Caller::Pass(p) = &caller
        && let Ok(v) = HeaderValue::from_str(&format!("{}:{}", n.nonce, p.name()))
    {
        req.headers_mut().insert(PASS, v);
    }
    req.extensions_mut().insert(caller);
    next.run(req).await
}

// ── Rust 메모리(하천 · 산사태 · 조위) ──────────────────────────────────

/// 파이썬 판 `/api/river`(+ road) · `/api/safety` · `/api/tide` 가 내던 메모리 값 — Rust 의 그 스위치 메모리. 끝없는 수 · 못 읽음이면 None.
pub(crate) async fn mem() -> Option<(Value, Value, Value)> {
    let n = NOPY.get()?;
    let r = crate::river::SWITCH.get()?.clone();
    let mut st = r.status();
    let road = crate::its::SWITCH.get()?.clone().status_async().await?;
    if let crate::cpyjson::Val::Obj(items) = &mut st {
        items.push(("road".into(), road));
    }
    let river = to_json_val(&st)?;
    let (s, db) = (crate::safety::SWITCH.get()?.clone(), n.app.db.clone()?);
    let safety = tokio::task::spawn_blocking(move || s.status(&db.open()?))
        .await
        .ok()?
        .ok()?;
    let safety = to_json_val(&safety)?;
    let tide = to_json_val(&n.app.tide.as_ref()?.status())?;
    Some((river, safety, tide))
}

// ── 넘기던 자리 ──────────────────────────────────────────────────────

/// 파이썬 판 경로 표(app/main.py · app/reply.py 의 `@app.…` · `@router.…`) — 없는 경로(404)와 방법 다름(405)을 가른다
const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/rain"),
    ("GET", "/api/forecast"),
    ("GET", "/api/short"),
    ("GET", "/api/minute"),
    ("GET", "/api/alerts"),
    ("GET", "/api/qpf"),
    ("GET", "/api/qpf/legend"),
    ("GET", "/api/qpf/{}/{}.png"),
    ("GET", "/api/grid/meta"),
    ("GET", "/api/grid/flow"),
    ("GET", "/api/bivar"),
    ("GET", "/api/grid/cases"),
    ("GET", "/api/grid/case/{}"),
    ("GET", "/api/grid/sigun"),
    ("GET", "/api/grid/stations"),
    ("GET", "/api/grid/acctable"),
    ("GET", "/api/grid/emd"),
    ("GET", "/api/grid/emdday"),
    ("GET", "/api/grid/testrain"),
    ("GET", "/api/grid/geo/{}"),
    ("GET", "/api/grid/{}"),
    ("PUT", "/api/settings/map"),
    ("GET", "/api/server-update"),
    ("POST", "/api/server-update"),
    ("GET", "/api/ai/shrt_emd"),
    ("GET", "/api/ai/decisions"),
    ("POST", "/api/ai/decisions"),
    ("GET", "/api/events"),
    ("GET", "/api/events/{}"),
    ("DELETE", "/api/ai/decisions/{}"),
    ("GET", "/api/contacts"),
    ("POST", "/api/reply/ask"),
    ("GET", "/api/reply/list"),
    ("GET", "/api/reply/board"),
    ("GET", "/api/reply/history"),
    ("GET", "/api/field/actions"),
    ("GET", "/api/wiki/page"),
    ("GET", "/api/wiki/src"),
    ("POST", "/api/wiki/note"),
    ("GET", "/api/districts"),
    ("GET", "/api/districts/all"),
    ("GET", "/api/districts/geo"),
    ("PUT", "/api/districts/geo"),
    ("GET", "/api/districts/shapes"),
    ("GET", "/api/geocode"),
    ("POST", "/api/geocode"),
    ("GET", "/api/settings/contacts-pin"),
    ("PUT", "/api/settings/contacts-pin"),
    ("GET", "/api/judge"),
    ("GET", "/api/ai/situation"),
    ("GET", "/api/ai/emdwin"),
    ("GET", "/api/law"),
    ("POST", "/api/law/run"),
    ("POST", "/api/rhwp/run"),
    ("GET", "/api/heat"),
    ("GET", "/api/cold"),
    ("GET", "/api/wind"),
    ("GET", "/api/temp"),
    ("GET", "/api/temp/stations"),
    ("GET", "/api/snow"),
    ("GET", "/api/tide"),
    ("GET", "/api/river"),
    ("GET", "/api/safety"),
    ("PUT", "/api/settings/slide"),
    ("GET", "/api/slide/vuln"),
    ("GET", "/api/safety/flood"),
    ("GET", "/api/sansatai"),
    ("GET", "/api/sansatai/risk.png"),
    ("GET", "/api/sansatai/at"),
    ("GET", "/api/sansatai/history"),
    ("GET", "/api/keys"),
    ("GET", "/api/keydoc/{}"),
    ("PUT", "/api/keys"),
    ("GET", "/api/ai/sigunstage"),
    ("PUT", "/api/ai/sigunstage"),
    ("PUT", "/api/ai/task"),
    ("GET", "/api/ai/watch"),
    ("GET", "/api/ai/ante"),
    ("GET", "/api/ai/report"),
    ("POST", "/api/ai/wiki/reset"),
    ("GET", "/api/settings/ai-wiki"),
    ("PUT", "/api/settings/ai-wiki"),
    ("GET", "/api/ai/ladder-list"),
    ("GET", "/api/ai/rules"),
    ("GET", "/api/settings/ai-llm"),
    ("PUT", "/api/settings/ai-llm"),
    ("POST", "/api/settings/ai-llm/start"),
    ("GET", "/api/settings/ai-alert"),
    ("PUT", "/api/settings/ai-alert"),
    ("GET", "/api/reports"),
    ("GET", "/api/reports/progress"),
    ("POST", "/api/reports/run"),
    ("PUT", "/api/reports/layout"),
    ("DELETE", "/api/reports/layout"),
    ("PUT", "/api/reports/meta/{}"),
    ("POST", "/api/reports/brief-sample"),
    ("GET", "/api/reports/sample/{}"),
    ("GET", "/api/reports/sample/{}/{}.png"),
    ("GET", "/t/{}"),
    ("GET", "/t/{}/data.json"),
    ("GET", "/api/reports/phrases"),
    ("GET", "/api/reports/wait"),
    ("POST", "/api/reports/wait"),
    ("DELETE", "/api/reports/wait"),
    ("GET", "/api/reports/wait/file"),
    ("GET", "/api/reports/logos"),
    ("PUT", "/api/reports/logos/selected"),
    ("POST", "/api/reports/logos"),
    ("GET", "/api/reports/logos/img"),
    ("POST", "/api/ai/alert-test"),
    ("POST", "/api/ai/ask"),
    ("GET", "/api/aws/match"),
    ("GET", "/api/bangjae"),
    ("GET", "/api/storage"),
    ("POST", "/api/storage/cleanup"),
    ("PUT", "/api/settings/retention"),
    ("GET", "/api/demo"),
    ("GET", "/api/demo/{}"),
    ("GET", "/api/update"),
    ("POST", "/api/update/pull"),
    ("POST", "/api/update/restart"),
    ("GET", "/api/admin/mem"),
    ("GET", "/api/status"),
    ("GET", "/api/settings"),
    ("PUT", "/api/settings/qpf"),
    ("PUT", "/api/settings/intervals"),
    ("GET", "/api/settings/saver"),
    ("PUT", "/api/settings/saver"),
    ("POST", "/api/refresh/{}"),
    ("GET", "/api/alerts/raw"),
    ("GET", "/api/kma/raw"),
    ("GET", "/api/kma/pass"),
    ("GET", "/api/clock.js"),
    ("GET", "/api/origin"),
    ("PUT", "/api/origin"),
    ("POST", "/api/origin/test"),
    ("GET", "/"),
    ("GET", "/index.html"),
    ("GET", "/map.html"),
    ("GET", "/terrain/t/{}/{}/{}/{}.png"),
    ("POST", "/api/auth/login"),
    ("POST", "/api/auth/logout"),
    ("GET", "/api/prefs.js"),
    ("GET", "/api/posts"),
    ("GET", "/api/docs"),
    ("GET", "/api/docs/view"),
    ("GET", "/api/posts/popup"),
    ("POST", "/api/posts"),
    ("PUT", "/api/posts/{}"),
    ("PUT", "/api/prefs"),
    ("PUT", "/api/prefs/default"),
    ("GET", "/api/auth/me"),
    ("POST", "/api/auth/password"),
    ("POST", "/api/auth/signup"),
    ("POST", "/api/auth/setup"),
    ("GET", "/api/auth/users"),
    ("POST", "/api/auth/users"),
    ("DELETE", "/api/auth/users/{}"),
    ("PUT", "/api/auth/users/{}"),
    // app/reply.py router
    ("GET", "/r/{}"),
    ("GET", "/r/{}/data"),
    ("GET", "/r/{}/gauge"),
    ("POST", "/r/{}"),
    ("POST", "/r/{}/seen"),
    ("POST", "/r/{}/stamp"),
    ("POST", "/r/{}/note"),
    ("POST", "/r/{}/join"),
    ("POST", "/r/{}/leave"),
    ("GET", "/r/{}/photo/{}"),
];

/// 경로 틀(`{}` = 한 조각, `{}.png` = .png 로 끝나는 한 조각)에 맞나
fn fits(pat: &str, path: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (pat.split('/').collect(), path.split('/').collect());
    a.len() == b.len()
        && a.iter().zip(&b).all(|(p, s)| match p.strip_prefix("{}") {
            Some(suffix) => {
                s.len() > suffix.len()
                    && s.ends_with(suffix)
                    && (suffix.is_empty() || !s.is_empty())
            }
            None => p == s,
        })
}

/// 넘기던 자리 — 정한 답 · 405 · 404 · 503. 문(`gate`)을 지난 요청만 온다.
pub async fn refuse(peer: SocketAddr, req: Request) -> Response {
    let Some(n) = NOPY.get() else {
        return detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "파이썬 판 없이 — 켜지 않았다",
        );
    };
    let caller = req.extensions().get::<Caller>().cloned();
    let Some(caller) = caller else {
        // 문을 지나지 않았다(있을 수 없다 — main 이 늘 단다)
        return detail(StatusCode::SERVICE_UNAVAILABLE, "문을 지나지 않은 요청");
    };
    let (method, path) = (req.method().clone(), req.uri().path().to_owned());
    // 꼭 있어야 할 쿼리가 빠짐 — FastAPI 처럼 422(cutover.rs)
    if let Some(res) = crate::cutover::missing_query(&method, &path, req.uri().query()) {
        return ported::stamp(res);
    }
    if let Some(res) = defined(n, &caller, peer, req, &method, &path).await {
        return ported::stamp(res);
    }
    let same_path = ROUTES.iter().filter(|(_, p)| fits(p, &path));
    let mut any = false;
    for (m, _) in same_path {
        any = true;
        if *m == method.as_str() {
            if crate::via::self_run() && wiki_only(&path) {
                return ported::stamp(no_judge());
            }
            tracing::info!(%method, %path, "파이썬 판 없이 — Rust 가 답하지 못한 요청(503)");
            return ported::stamp(detail(
                StatusCode::SERVICE_UNAVAILABLE,
                "이 요청은 Rust 판이 답하지 못했다(파이썬 판 없이 도는 중 — GN_NO_PYTHON)",
            ));
        }
    }
    if any {
        return ported::stamp(detail(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed"));
    }
    if path.starts_with("/api/") {
        return ported::stamp(detail(StatusCode::NOT_FOUND, "Not Found"));
    }
    ported::stamp((StatusCode::NOT_FOUND, "Not Found").into_response())
}

/// 나스 위키의 기준으로만 답하는 것 — 상황판단 · AI · 위키. 나스가 멈춰 스스로 모으는 PC 에는 위키가 없다
fn wiki_only(path: &str) -> bool {
    path == "/api/judge" || path.starts_with("/api/ai/") || path.starts_with("/api/wiki/")
}

/// 그 PC 가 상황판단 · AI 에 하는 답 — `off` 는 다시 물어도 같다는 뜻(화면이 곧바로 되풀이해 묻지 않는다)
fn no_judge() -> Response {
    let mut res = ported::json(&json!({
        "detail": "나스가 멈춰 이 PC 가 모으는 동안에는 판정을 하지 못한다(기준이 나스 위키에 있다)",
        "off": true,
    }));
    *res.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    res
}

/// 넘기던 경로 중 Rust 가 새로 정한 답(PORTING.md '파이썬 판 없이'). 이 경로가 아니면 None.
async fn defined(
    n: &NoPy,
    caller: &Caller,
    peer: SocketAddr,
    req: Request,
    method: &Method,
    path: &str,
) -> Option<Response> {
    // 지형 · 건물 확대 조각 — tiles.rs
    let req = match crate::tiles::answer(req) {
        Ok(res) => return Some(res),
        Err(req) => req,
    };
    let m = method.as_str();
    // 키 · 문서 · 정리 · 서버 갱신 · 받는 곳 쓰기 — ops.rs
    let req = match crate::ops::route(&n.app, m, path, req).await {
        Ok(res) => return Some(res),
        Err(req) => *req,
    };
    Some(match (m, path) {
        ("GET", "/api/admin/mem") => {
            // `u.get("role", "admin")` — 계정 없는 서버(사용자 None)도 관리자로 본다(파이썬 판 그대로)
            let ok = match caller {
                Caller::Pass(p) => !matches!(p, Passed::Machine),
                Caller::User { role, .. } => role == "admin",
            };
            if !ok {
                return Some(detail(StatusCode::FORBIDDEN, "관리자만"));
            }
            let mut res = ported::json(&json!({
                "rss_mb": rss_mb(), "caches": [], "by": "rust", "pid": std::process::id(),
            }));
            res.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            res
        }
        ("GET", "/api/update") => ported::json(&json!({
            "available": false, "version": version(), "reason": "Rust 판 — 이 PC 갱신(git)은 없다, 서버 배포 장치가 갱신한다",
        })),
        ("POST", "/api/update/pull" | "/api/update/restart") => detail(
            StatusCode::NOT_FOUND,
            "Rust 판은 스스로 받거나 다시 뜨지 않는다 — 배포 장치가 한다",
        ),
        ("GET", "/api/storage") => {
            let db = n.app.db.clone()?;
            match tokio::task::spawn_blocking(move || storage(&db)).await {
                Ok(Ok(v)) => ported::json(&v),
                _ => detail(StatusCode::INTERNAL_SERVER_ERROR, "저장공간을 세지 못했다"),
            }
        }
        ("POST", p) if p.starts_with("/api/refresh/") => detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "수동 조회 — 이 수집기는 Rust 서버가 돌리지 않는다(수집기가 주기대로 받는다). 조위는 그대로 된다",
        ),
        // AI 답변(LLM) — crate::llm(바깥 호출 · 프로그램 띄우기는 GN_LLM=1 뒤)
        ("GET", "/api/settings/ai-llm") => crate::llm::settings_get(&n.app).await,
        ("PUT", "/api/settings/ai-llm") => crate::llm::settings_put(&n.app, req).await,
        ("POST", "/api/settings/ai-llm/start") => crate::llm::settings_start(&n.app).await,
        ("PUT", "/api/settings/ai-wiki") => crate::wiki::nopy_put(peer, req).await,
        ("POST", "/api/ai/ask") => {
            let (login, local) = match caller {
                Caller::Pass(p) => (None, *p == Passed::Local),
                Caller::User { login, .. } => (Some(login.as_str()), false),
            };
            crate::llm::ask_route(&n.app, peer, login, local, req).await
        }
        ("GET", "/api/aws/match") => detail(
            StatusCode::NOT_IMPLEMENTED,
            "AWS 짝짓기 점검은 Rust 판에 없다 — 스방(내부망) 수집을 옮기지 않았다(사용자 결정 12-04)",
        ),
        ("POST", "/api/origin/test") => detail(
            StatusCode::NOT_IMPLEMENTED,
            "Rust 판은 늘 이 서버의 자료를 쓴다(받는 곳 local) — 다른 서버에서 받기는 없다",
        ),
        ("GET", "/api/districts/all") => {
            let db = n.app.db.clone()?;
            let Some((river, safety, _)) = mem().await else {
                return Some(detail(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "하천 · 산사태 값을 못 얻었다",
                ));
            };
            let got = tokio::task::spawn_blocking(move || {
                let con = db.open()?;
                crate::geocode::districts_all(&con, &db.cache, &river, &safety)
            })
            .await;
            match got {
                Ok(Ok(Some(v))) => ported::json(&v),
                _ => return None,
            }
        }
        ("PUT", "/api/districts/geo") => {
            // 관리자 전용(ADMIN_ONLY)은 문이 이미 걸렀다 — 계정 없는 서버 · 이 컴퓨터는 통과
            let db = n.app.db.clone()?;
            let Ok(bytes) = axum::body::to_bytes(req.into_body(), 1 << 20).await else {
                return Some(detail(StatusCode::BAD_REQUEST, "본문을 읽지 못했다"));
            };
            let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&bytes) else {
                return Some(detail(StatusCode::UNPROCESSABLE_ENTITY, "본문은 JSON 묶음"));
            };
            let got = tokio::task::spawn_blocking(move || {
                let con = db.open_rw()?;
                crate::geocode::put_manual(&con, &body)
            })
            .await;
            match got {
                Ok(Ok((code, v))) => {
                    let mut res = ported::json(&v);
                    *res.status_mut() = StatusCode::from_u16(code).unwrap_or(StatusCode::OK);
                    res
                }
                _ => detail(StatusCode::INTERNAL_SERVER_ERROR, "좌표를 쓰지 못했다"),
            }
        }
        _ => return None,
    })
}

fn version() -> String {
    std::env::var("APP_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("gn-server {}", env!("CARGO_PKG_VERSION")))
}

/// 이 프로세스 RSS(MB, 소수 한 자리) — /proc 이 없으면 null
fn rss_mb() -> Value {
    let Ok(s) = std::fs::read_to_string("/proc/self/status") else {
        return Value::Null;
    };
    s.lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
        .map_or(Value::Null, |kb| json!((kb / 1024.0 * 10.0).round() / 10.0))
}

/// (바이트, 파일 수) — 파이썬 판 maint._dir_bytes(`rglob("*")` 의 파일) · gridstore.usage(`*.u16.gz`)
fn dir_bytes(p: &Path, suffix: Option<&str>) -> (u64, u64) {
    let (mut tot, mut n) = (0, 0);
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(m) = std::fs::metadata(&path) else {
                continue;
            };
            if m.is_dir() {
                stack.push(path);
            } else if m.is_file()
                && suffix.is_none_or(|s| e.file_name().to_string_lossy().ends_with(s))
            {
                tot += m.len();
                n += 1;
            }
        }
    }
    (tot, n)
}

/// 파이썬 판 maint.usage — 설정창 '저장공간'
pub(crate) fn storage(db: &crate::db::Db) -> anyhow::Result<Value> {
    let dbf = db.state.join("gnweather.db");
    let mut db_bytes = 0;
    for suf in ["", "-wal", "-shm"] {
        let mut p = dbf.clone().into_os_string();
        p.push(suf);
        if let Ok(m) = std::fs::metadata(&p) {
            db_bytes += m.len();
        }
    }
    let (img_bytes, img_files) = dir_bytes(&db.cache.join("qpf"), None);
    let (grid_bytes, grid_files) = dir_bytes(&db.cache.join("grid"), Some(".u16.gz"));
    let con = db.open()?;
    let mut tables = Vec::new();
    for (t, col) in [
        ("obs_hourly", Some("tm")),
        ("obs_minute", Some("tm")),
        ("bangjae_hourly", Some("tm")),
        ("bangjae_rain", Some("tm")),
        ("bangjae_temp", Some("tm")),
        ("fcst_rn1", None),
        ("fcst_short", None),
        ("fcst_temp", None),
        ("qpf_frame", None),
        ("snapshot", None),
        ("collect_log", None),
    ] {
        let Ok(rows) = con.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| {
            r.get::<_, i64>(0)
        }) else {
            continue; // 아직 없는 표
        };
        let mut span = Value::Null;
        if let Some(c) = col {
            let ab: Option<(Option<String>, Option<String>)> = con
                .query_row(&format!("SELECT MIN({c}), MAX({c}) FROM {t}"), [], |r| {
                    Ok((r.get(0).ok(), r.get(1).ok()))
                })
                .ok();
            if let Some((Some(a), Some(b))) = ab
                && !a.is_empty()
            {
                let cut = |s: &str| s.chars().take(16).collect::<String>();
                span = json!([cut(&a), cut(&b)]);
            }
        }
        tables.push(json!({"table": t, "rows": rows, "span": span}));
    }
    let qpf_tmfc: i64 = con
        .query_row("SELECT COUNT(DISTINCT tmfc) FROM qpf_frame", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    // maint.cfg() — RETENTION_DEFAULT 위에 저장된 묶음
    let mut retention: Map<String, Value> = [
        ("obs_days", json!(30)),
        ("log_days", json!(30)),
        ("auto", json!(true)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    if let Some(Value::Object(o)) = crate::setting::get(&con, "retention")? {
        retention.extend(o);
    }
    Ok(json!({
        "db_bytes": db_bytes, "img_bytes": img_bytes, "img_files": img_files,
        "grid_bytes": grid_bytes, "grid_files": grid_files,
        "total_bytes": db_bytes + img_bytes + grid_bytes,
        "tables": tables, "qpf_tmfc": qpf_tmfc, "retention": retention,
    }))
}

#[cfg(test)]
mod tests {
    use super::{ROUTES, StatusCode, Value, fits, missing, no_judge, quote_all, same, wiki_only};

    /// PC 앱(dashlocal.rs)이 주는 스위치만으로 뜬다 — 서버는 앞처럼 하나라도 꺼져 있으면 뜨지 않는다
    #[test]
    fn 스스로_모으는_피시는_없는_층만_비운다() {
        let need = [
            ("GN_STATE", true),
            ("GN_WRITE=1", true),
            ("GN_RIVER=1", true),
            ("GN_ITS=1", false),
        ];
        assert_eq!(missing(&need, false), (vec!["GN_ITS=1"], vec![]));
        assert_eq!(missing(&need, true), (vec![], vec!["GN_ITS=1"]));
        let bare = [("GN_STATE", false), ("GN_WRITE=1", true)];
        assert_eq!(missing(&bare, true), (vec!["GN_STATE"], vec![]));
    }

    /// 스스로 모으는 PC — 위키가 있어야 하는 것만 쉬운 글로, 다시 묻지 않아도 된다는 표지와 함께
    #[tokio::test]
    async fn 스스로_모으는_피시의_상황판단_답() {
        for p in [
            "/api/judge",
            "/api/ai/report",
            "/api/ai/watch",
            "/api/wiki/page",
        ] {
            assert!(wiki_only(p), "{p}");
        }
        for p in ["/api/river", "/api/judgement", "/api/reports"] {
            assert!(!wiki_only(p), "{p}");
        }
        let res = no_judge();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        let b = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
        let v: Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(v["off"], true);
        assert!(
            v["detail"]
                .as_str()
                .unwrap()
                .starts_with("나스가 멈춰 이 PC 가")
        );
    }

    #[test]
    fn route_patterns() {
        assert!(fits("/api/qpf/{}/{}.png", "/api/qpf/202612061200/f01.png"));
        assert!(!fits(
            "/api/qpf/{}/{}.png",
            "/api/qpf/202612061200/f01.json"
        ));
        assert!(fits("/r/{}/gauge", "/r/abc/gauge"));
        assert!(!fits("/r/{}/gauge", "/r/abc/gauge/x"));
        assert!(!fits("/api/grid/{}", "/api/grid/"));
        assert!(fits("/", "/"));
        let methods = |p: &str| -> Vec<&str> {
            ROUTES
                .iter()
                .filter(|(_, r)| fits(r, p))
                .map(|(m, _)| *m)
                .collect()
        };
        assert_eq!(methods("/api/reports/wait"), ["GET", "POST", "DELETE"]);
        assert!(methods("/api/nope").is_empty());
    }

    #[test]
    fn quote_like_python() {
        // urllib.parse.quote("/map.html?show=1&x=가", safe="")
        assert_eq!(
            quote_all("/map.html?show=1&x=가"),
            "%2Fmap.html%3Fshow%3D1%26x%3D%EA%B0%80"
        );
    }

    #[test]
    fn key_compare() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
    }
}
