//! 하루 한 번 보는 일 — 법령 변경 감시(파이썬 판 app/lawwatch.py) · rhwp 새 판 알림(app/rhwpwatch.py)과
//! 그 둘 · 하천 알림 · 산사태 권역 알림이 같이 쓰는 텔레그램 보내기(app/aiwatch.send).
//!
//! **기본은 꺼짐.** 스위치마다 정확히 `1` 일 때만 켜진다. 꺼져 있으면 이 파일의 어떤 코드도 돌지 않는다 —
//! `GET /api/law` 는 경로 표에 없어 파이썬 판으로, `POST /api/law/run` · `/api/rhwp/run` 은 쓰기 문이 손대지 않는다.
//!
//! - `GN_LAW=1`(+ `GN_WRITE=1`) — `GET /api/law` · `POST /api/law/run` · 매일 09:10. DB `law_state` · `law_last` 와
//!   `state/law/proposals/*.md` 를 파이썬 판처럼 쓴다(갈아타기 전용 — 파이썬 판 키 파일에서 `LAW_OC` 를 빼야 그쪽이 멈춘다).
//!   `GN_LAW_URL`(loopback — 진짜는 `GN_LAW_LIVE=1` 과 글자 그대로의 [`law::LIVE_URL`]) · `GN_LAW_OC`(없으면 `on` 거짓 · 400) ·
//!   `GN_LAW_WATCH`(감시 목록 파일 — 파이썬 판 config/law_watch.json 과 같은 파일).
//! - `GN_RHWP=1`(+ `GN_WRITE=1`) — `POST /api/rhwp/run` · 매일 09:15. DB `rhwp_told` 를 쓴다.
//!   `GN_RHWP_URL`(GitHub 최신 릴리스 — loopback, 진짜는 `GN_RHWP_LIVE=1` 과 [`rhwp::LIVE_URL`]) · `GN_RHWP_REPORT_URL`(보고서 서버, loopback 만).
//! - 텔레그램(골라서): `GN_TG_API` · `GN_TG_TOKEN` · `GN_TG_CHAT` 셋이 다 있거나 다 없어야 한다. `GN_TG_API` 는 loopback,
//!   진짜는 `GN_TG_LIVE=1` 과 글자 그대로의 [`TG_LIVE`]. 없으면 파이썬 판 `aiwatch.ready()` 가 거짓인 것과 같다.
//!
//! 키 · 토큰은 환경변수로만(키 파일은 읽지 않는다). 로그 · 응답 · DB 글에서 날것 · URL 인코딩 꼴 둘 다 가린다.
//! 토큰을 든 구조체에는 `Debug` 를 붙이지 않는다.

pub(crate) mod law;
pub(crate) mod rhwp;
pub(crate) mod sansatai;

use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::Duration,
};

use anyhow::{Context, bail};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::header,
    response::{IntoResponse, Response},
};
use chrono::{NaiveDateTime, NaiveTime, TimeDelta};
use reqwest::Url;

use crate::{
    AppState,
    cpyjson::Val,
    db::Db,
    live,
    outbound::loopback_url,
    ported, proxy, py, setting,
    write::{self, Out},
};

/// 진짜 텔레그램 — 파이썬 판 aiwatch.send 에 박힌 주소. `GN_TG_LIVE=1` 일 때 이 글자 그대로만.
pub const TG_LIVE: &str = "https://api.telegram.org";
/// 파이썬 판이 보내는 User-Agent(httpx 기본) — 받는 쪽이 같은 요청을 보게
pub const HTTPX_UA: &str = "python-httpx/0.29.0";

/// 텔레그램 — 파이썬 판 aiwatch.send(sendMessage, 15초).
pub struct Tg {
    api: String,
    token: String,
    chat: String,
    /// 파이썬 판 aiwatch.send 의 verify=VERIFY_SSL(DISABLE_SSL_VERIFICATION — 기본 끔)
    verify: bool,
    pub live: bool,
}

pub static TG: OnceLock<Option<Arc<Tg>>> = OnceLock::new();
pub static LAW: OnceLock<Arc<law::Law>> = OnceLock::new();
pub static RHWP: OnceLock<Arc<rhwp::Rhwp>> = OnceLock::new();

/// 쓰기 문이 넘겨주는 일 — 판단(Origin · 로그인 · 반복 제한)을 지난 뒤 부른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    LawRun,
    RhwpRun,
}

impl Job {
    /// 스위치가 켜졌나 — 꺼져 있으면 쓰기 문이 손대지 않는다(파이썬 판으로).
    pub fn on(self) -> bool {
        match self {
            Job::LawRun => LAW.get().is_some(),
            Job::RhwpRun => RHWP.get().is_some(),
        }
    }
}

/// 텔레그램(없으면 None — 파이썬 판 `aiwatch.ready()` 거짓)
pub fn tg() -> Option<&'static Arc<Tg>> {
    TG.get().and_then(Option::as_ref)
}

/// 주소 — loopback 이거나, `{live_var}=1` 이고 글자 그대로 `live_url` 일 때만. (주소, 진짜인가)
pub(crate) fn addr(
    get: &impl Fn(&str) -> Option<String>,
    var: &str,
    live_var: Option<&str>,
    live_url: &str,
) -> anyhow::Result<Option<(String, bool)>> {
    let Some(raw) = get(var).filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let u = Url::parse(&raw).map_err(|e| anyhow::anyhow!("{var} 를 못 읽었다: {e}"))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        bail!("{var} 는 http(s) 여야 한다");
    }
    if u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        bail!("{var} 에 쿼리 · 조각 · 사용자를 넣지 않는다");
    }
    let live = live_var.is_some_and(|v| get(v).as_deref() == Some("1")) && raw == live_url;
    if !loopback_url(&u) && !live {
        match live_var {
            Some(v) => bail!(
                "{var} 가 이 컴퓨터(loopback)가 아니다 — 진짜 주소는 {v}=1 과 글자 그대로의 {live_url} 일 때만"
            ),
            None => bail!("{var} 가 이 컴퓨터(loopback)가 아니다 — 이 판은 loopback 만"),
        }
    }
    Ok(Some((raw, live)))
}

impl Tg {
    /// 셋 다 없으면 Ok(None), 하나라도 빠지거나 이상하면 Err(뜨지 않는다).
    pub fn from_get(get: &impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<Self>> {
        let api = addr(get, "GN_TG_API", Some("GN_TG_LIVE"), TG_LIVE)?;
        let token = live::key(get, "GN_TG_TOKEN")?;
        let chat = live::key(get, "GN_TG_CHAT")?;
        match (api, token, chat) {
            (None, None, None) => Ok(None),
            (Some((api, live)), Some(token), Some(chat)) => {
                let api = api.trim_end_matches('/').to_owned();
                if !live && Url::parse(&api).is_ok_and(|u| u.path() != "/") {
                    bail!("GN_TG_API 는 http://127.0.0.1:포트 꼴(경로 없이)");
                }
                Ok(Some(Self {
                    api,
                    token,
                    chat,
                    verify: verify(get),
                    live,
                }))
            }
            _ => bail!("텔레그램은 GN_TG_API · GN_TG_TOKEN · GN_TG_CHAT 셋이 다 있어야 한다"),
        }
    }

    /// 파이썬 판 aiwatch._mask — 토큰(날것 · URL 인코딩 꼴)을 `***`.
    pub fn mask(&self, t: &str) -> String {
        live::hide(t, &self.token)
    }

    /// 파이썬 판 aiwatch.send — `text[:3800]`, 200 이 아니면 `텔레그램 {code}`. Err 글은 이미 가렸다.
    pub async fn send(&self, text: &str) -> Result<(), String> {
        let cli = client(15, self.verify).map_err(|e| self.mask(&e))?;
        let body = format!(
            "{{\"chat_id\":{},\"text\":{}}}",
            Val::Str(self.chat.clone()).dumps(),
            Val::Str(py::head(text, 3800).to_owned()).dumps()
        );
        let res = cli
            .post(format!("{}/bot{}/sendMessage", self.api, self.token))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| self.mask(&httpx_err(&e, false)))?;
        let code = res.status().as_u16();
        // 본문은 읽어 버린다(httpx 도 다 읽는다)
        let _ = res.bytes().await;
        if code != 200 {
            return Err(format!("텔레그램 {code}"));
        }
        Ok(())
    }
}

// ── HTTP(파이썬 판 httpx) ────────────────────────────────────────────

/// httpx 의 Timeout(n) 처럼 연결 · 읽기마다 n 초. 리다이렉트 안 따라감, 환경 프록시 안 씀, User-Agent 는 httpx 기본.
pub(crate) fn client(secs: u64, verify: bool) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(secs))
        .read_timeout(Duration::from_secs(secs))
        .danger_accept_invalid_certs(!verify)
        .user_agent(HTTPX_UA)
        .build()
        .map_err(|_| "HTTP 연결을 만들지 못했다".to_owned())
}

/// 받은 응답 — httpx Response 에서 쓰는 것만
pub(crate) struct Resp {
    pub status: u16,
    pub location: Option<String>,
    pub ctype: String,
    pub body: Vec<u8>,
    pub cookies: Vec<String>,
}

impl Resp {
    /// `r.text` — 글자 셋은 utf-8 로 본다(못 읽는 바이트는 바꿔 넣기, httpx 기본과 같다)
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// httpx 오류의 `str(e)` — 동기(`sync`: h11 · 소켓 오류 글) · 비동기(anyio) 갈래.
pub(crate) fn httpx_err(e: &reqwest::Error, sync: bool) -> String {
    use std::error::Error as _;
    let mut refused = false;
    let mut src = e.source();
    while let Some(s) = src {
        if let Some(io) = s.downcast_ref::<std::io::Error>()
            && io.kind() == std::io::ErrorKind::ConnectionRefused
        {
            refused = true;
        }
        src = s.source();
    }
    if e.is_timeout() {
        // 동기 httpx 는 `timed out`, 비동기(anyio)는 빈 글
        return if sync {
            "timed out".into()
        } else {
            String::new()
        };
    }
    if e.is_connect() {
        return if !sync {
            "All connection attempts failed".into()
        } else if refused {
            "[Errno 111] Connection refused".into()
        } else {
            "연결하지 못했다".into()
        };
    }
    "Server disconnected without sending a response.".into()
}

/// 요청 하나를 보내고 본문까지 받는다. Err 는 httpx 예외의 str.
pub(crate) async fn fetch(req: reqwest::RequestBuilder, sync: bool) -> Result<Resp, String> {
    let mut res = req.send().await.map_err(|e| httpx_err(&e, sync))?;
    let status = res.status().as_u16();
    let hv = |k: header::HeaderName| {
        res.headers()
            .get(k)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
    };
    let location = hv(header::LOCATION);
    let ctype = hv(header::CONTENT_TYPE).unwrap_or_default();
    let cookies = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
        .collect();
    let expected = res.content_length();
    let mut body = Vec::new();
    loop {
        match res.chunk().await {
            Ok(Some(c)) => body.extend_from_slice(&c),
            Ok(None) => break,
            Err(e) if e.is_timeout() => {
                return Err(if sync {
                    "timed out".into()
                } else {
                    String::new()
                });
            }
            Err(_) => {
                return Err(match expected {
                    Some(n) => format!(
                        "peer closed connection without sending complete message body (received {} bytes, expected {n})",
                        body.len()
                    ),
                    None => "peer closed connection without sending complete message body (incomplete chunked read)".into(),
                });
            }
        }
    }
    Ok(Resp {
        status,
        location,
        ctype,
        body,
        cookies,
    })
}

/// `raise_for_status()` — 2xx 가 아니면 HTTPStatusError 의 str.
pub(crate) fn raise_for_status(r: &Resp, url: &str) -> Result<(), String> {
    if (200..300).contains(&r.status) {
        return Ok(());
    }
    Err(crate::tide::status_text(
        r.status,
        r.location.as_deref(),
        url,
    ))
}

// ── 날마다(APScheduler cron, 이 컴퓨터 시각) ─────────────────────────

/// 다음 `hh:mm`(지난 것은 내일)
fn next_at(now: NaiveDateTime, at: NaiveTime) -> NaiveDateTime {
    let today = now.date().and_time(at);
    if today > now {
        today
    } else {
        today + TimeDelta::days(1)
    }
}

/// 매일 `hh:mm` 에 한 번 — 받는 곳이 server · mix 면 건너뛴다(파이썬 판 sched.pause).
pub(crate) fn daily<F, Fut>(what: &'static str, db: Db, h: u32, m: u32, run: F)
where
    F: Fn() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let Some(at) = NaiveTime::from_hms_opt(h, m, 0) else {
        return;
    };
    tokio::spawn(async move {
        loop {
            let now = live::now();
            let wait = (next_at(now, at) - now)
                .to_std()
                .unwrap_or(Duration::from_secs(60));
            tokio::time::sleep(wait).await;
            let db2 = db.clone();
            let local = tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
                Ok(setting::origin_local(&db2.open()?)?)
            })
            .await;
            match local {
                Ok(Ok(true)) => run().await,
                Ok(Ok(false)) => tracing::info!(what, "받는 곳이 server · mix 라 하지 않는다"),
                _ => tracing::warn!(what, "설정을 못 읽어 이번 차례를 건너뛴다"),
            }
            // 같은 분에 두 번 돌지 않게
            tokio::time::sleep(Duration::from_secs(61)).await;
        }
    });
}

// ── 켜기 ────────────────────────────────────────────────────────────

/// 텔레그램 설정을 한 번만 읽는다(켠 스위치가 하나라도 있을 때만 부른다).
pub fn tg_init(get: &impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<&'static Arc<Tg>>> {
    if TG.get().is_none() {
        let t = Tg::from_get(get)?.map(Arc::new);
        if let Some(t) = &t {
            tracing::warn!(
                live = t.live,
                "텔레그램 설정 있음 — 켠 감시 · 알림이 보낸다"
            );
        }
        let _ = TG.set(t);
    }
    Ok(tg())
}

/// 스위치를 읽어 켠다(main). 켠 것은 `LAW` · `RHWP` 에, 날마다 일도 띄운다.
pub fn start(db: Option<&Db>, writes: bool) -> anyhow::Result<()> {
    let get = |k: &str| std::env::var(k).ok();
    let demo = live::demo();
    if get("GN_RIVER_ALERT").as_deref() == Some("1") && crate::river::SWITCH.get().is_none() {
        bail!("GN_RIVER_ALERT=1 은 GN_RIVER=1 과 같이 켠다");
    }
    let law = law::Law::new(&get, demo, db.cloned(), writes)?;
    let rhwp = rhwp::Rhwp::new(&get, demo, db.cloned(), writes)?;
    let sansatai_on = get("GN_SANSATAI").as_deref() == Some("1");
    if law.is_some() || rhwp.is_some() || sansatai_on {
        tg_init(&get)?;
    }
    let sansatai_live = sansatai::start(&get, demo, db, writes)?;
    let live = law.as_ref().is_some_and(|l| l.live)
        || rhwp.as_ref().is_some_and(|r| r.live)
        || sansatai_live
        || tg().is_some_and(|t| t.live);
    if live && get("GN_PARITY_KICK").as_deref() == Some("1") {
        bail!("GN_PARITY_KICK=1 은 시험용 — 진짜 주소(GN_*_LIVE)와 같이 켜지 않는다");
    }
    match law {
        Some(l) => {
            tracing::warn!(
                on = l.on(),
                "법령 감시 스위치 켜짐(GN_LAW=1) — /api/law 를 Rust 가 답하고 매일 09:10 법제처를 부른다, 파이썬 판 LAW_OC 는 빼야 한다"
            );
            let l = Arc::new(l);
            let _ = LAW.set(l.clone());
            l.start();
        }
        None => tracing::info!("법령 감시 스위치 꺼짐 — /api/law 는 파이썬 판으로 넘긴다"),
    }
    match rhwp {
        Some(r) => {
            tracing::warn!(
                "rhwp 감시 스위치 켜짐(GN_RHWP=1) — 매일 09:15 GitHub · 보고서 서버를 부른다, 파이썬 판 rhwpwatch 는 꺼야 한다"
            );
            let r = Arc::new(r);
            let _ = RHWP.set(r.clone());
            r.start();
        }
        None => tracing::info!("rhwp 감시 스위치 꺼짐"),
    }
    Ok(())
}

/// 켰을 때 공통 — 시연판 · state 없음 · 쓰기 스위치 없음이면 뜨지 않는다.
pub(crate) fn need(sw: &str, demo: bool, db: Option<Db>, writes: bool) -> anyhow::Result<Db> {
    if demo {
        bail!("{sw}=1 은 시연판(GN_DEMO · GN_SNAP)에서 쓰지 않는다");
    }
    let db = db.with_context(|| format!("{sw}=1 인데 GN_STATE 가 없다"))?;
    if !writes {
        bail!(
            "{sw}=1 은 GN_WRITE=1 과 같이 — 파이썬 판도 쓰는 DB 설정 · 파일을 쓴다(갈아타기 전용)"
        );
    }
    Ok(db)
}

/// `DISABLE_SSL_VERIFICATION` — 파이썬 판 VERIFY_SSL(기본 끔)
pub(crate) fn verify(get: &impl Fn(&str) -> Option<String>) -> bool {
    match get("DISABLE_SSL_VERIFICATION") {
        None => false,
        Some(v) => matches!(
            v.trim().to_lowercase().as_str(),
            "0" | "false" | "no" | "off" | ""
        ),
    }
}

// ── 경로 ────────────────────────────────────────────────────────────

/// JSON 응답(보안 머리 · x-gn-by 는 부르는 쪽이)
pub(crate) fn json_res(v: &Val) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], v.dumps()).into_response()
}

/// `GET /api/law` — 법령 감시 스위치가 켜졌을 때만 경로 표에 붙는다.
pub async fn law_status(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(l) = LAW.get().cloned() else {
        return proxy::send(&app.up, peer, req).await;
    };
    ported::read(app, peer, req, move |_, con| {
        Ok(l.status(con)?.map(|v| json_res(&v)))
    })
    .await
}

/// 쓰기 문이 판단을 마친 뒤 — `POST /api/law/run` · `/api/rhwp/run`.
pub async fn call(job: Job) -> Out {
    let v = match job {
        Job::LawRun => match LAW.get() {
            Some(l) if !l.on() => return write::detail(400, "LAW_OC 없음 — config/api_keys.txt"),
            Some(l) => l.run().await,
            None => return write::internal(),
        },
        Job::RhwpRun => match RHWP.get() {
            Some(r) => match r.run().await {
                Some(v) => v,
                // 파이썬 판도 잡지 않는 예외(500)
                None => return write::internal(),
            },
            None => return write::internal(),
        },
    };
    Out::Sec(json_res(&v))
}

/// 시험 문(`GN_PARITY_KICK=1`, live::kick) — 날마다 일을 한 번.
pub async fn kick(name: &str) -> bool {
    match name {
        "law" => match LAW.get() {
            Some(l) => {
                l.run().await;
                true
            }
            None => false,
        },
        "rhwp" => match RHWP.get() {
            Some(r) => {
                r.run().await;
                true
            }
            None => false,
        },
        "sansatai" => sansatai::kick().await,
        "aiwatch" => crate::aiwatch::kick().await,
        _ => false,
    }
}

/// `obj` 에 키를 넣거나(있으면 그 자리에서) 바꾼다 — 파이썬 dict `d[k] = v`
pub(crate) fn set_key(o: &mut Vec<(String, Val)>, k: &str, v: Val) {
    match o.iter_mut().find(|(x, _)| x == k) {
        Some(slot) => slot.1 = v,
        None => o.push((k.to_owned(), v)),
    }
}

/// `db.get_setting(key, default) or …` 에 쓰는 날 값 — 줄 없음 · 못 읽는 JSON 은 None.
pub(crate) fn setting_raw(con: &rusqlite::Connection, key: &str) -> anyhow::Result<Option<Val>> {
    live::setting_val(con, key)
}

#[cfg(test)]
mod tests;
