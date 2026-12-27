//! `GET /api/kma/pass` — 보고서 서버가 부탁한 기상청(apihub-pub) 요청을 이 서버 키로 대신 묻기(파이썬 판 kma.passthrough).
//!
//! **기본은 꺼짐.** `GN_KMA_PASS=1`(정확히) 일 때만 경로 표에 붙는다 — 꺼져 있으면 이 파일의 어떤 코드도 돌지 않고
//! 요청은 오늘처럼 파이썬 판으로 간다(바깥 요청 0).
//!
//! 켤 때 필요한 것(기본값 없음 — 키 파일은 읽지 않는다):
//! - `GN_KMA_PASS_URL` — 기상청 주소. **loopback 만**(`http://127.0.0.1:포트`, 경로 · 쿼리 없이).
//!   진짜 기상청은 `GN_KMA_PASS_LIVE=1` 이고 글자 그대로 [`LIVE_URLS`] 가운데 하나일 때만.
//! - `GN_KMA_PASS_KEY` — 기상청 키(파이썬 판 ORG_API_KEY). 응답 · 로그 · 오류 글에 내지 않는다 — 날것 · URL 인코딩 꼴 모두 `***`.
//!   URL(키가 든다)도 로그에 찍지 않는다 — 로그에는 경로와 까닭(기상청이 보낸 글 · 시간 초과)만.
//!
//! 호출 수: 파이썬 판과 같은 규칙(같은 요청은 1분 기억 · 동시 3개 · 실패면 한 번 더)이지만 **기억은 프로세스마다**다.
//! 스위치를 켜면 Rust 로 오는 요청은 Rust 가 묻고(파이썬 판 키 · 기억을 거치지 않는다), `:8000` 으로 바로 가는 요청은 파이썬 판이 묻는다 —
//! 같은 요청이 1분 안에 두 판에 나뉘어 오면 기상청 호출이 두 번이 된다(PORTING.md 'kma/pass').
//! 넘기는 것(파이썬 판이 묻는다): RAW_PATHS(받은 원문을 DB `kma_raw` 에 쓴다 — 쓰기는 한 판만), 이름이 ASCII 아닌 인자 ·
//! 경로에 `[A-Za-z0-9/_.-]` 밖 글자(httpx 가 다시 인코딩할 수 있다), `path` 가 없거나 둘, 그리고 기상청 응답의 content-type 이
//! 머리에 그대로 못 싣는 꼴일 때(그때는 파이썬 판이 **한 번 더** 묻는다 — 드문 꼴).
//! 파이썬 판 없이(`GN_NO_PYTHON=1`)는 RAW_PATHS · 그런 경로도 Rust 가 묻는다(12-07 — 전에는 503). 원문을 `kma_raw` 에 쓰지는 않는다.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use gn_collect::kma::{
    Fault, Reach, Rests, connect_limit, denied, denied_text, reach, refused as refused_text,
    stalled, timed_out,
};
use reqwest::Url;

use super::{
    RAW_PATHS, admitted, detail,
    keep::{Class, Got, class},
    media, plain_ctype,
};
use crate::{
    AppState, ctext, live, ported, proxy,
    pyjson::{head, strip},
    tide::{quote_plus, status_text},
};

/// 진짜 주소는 이 글 그대로일 때만 — 기관 계정(파이썬 판 config.KMA_HOST) · 일반 계정. 수집기와 같은 둘.
pub const LIVE_URLS: [&str; 2] = gn_collect::guard::KMA_HOSTS;
/// 파이썬 판 kma.PASS_PREFIX
const PREFIX: [&str; 3] = ["/api/typ01/", "/api/typ02/", "/api/typ03/"];
/// 파이썬 판 kma.ERROR_MARKS — HTTP 200 인데 본문이 오류인 꼴
const ERROR_MARKS: [&str; 5] = [
    "활용신청이 필요한",
    "인증키",
    "SERVICE_KEY",
    "등록되지 않은",
    "ERROR CODE",
];
/// 같은 요청은 1분 안에는 다시 묻지 않는다(PASS_TTL)
const TTL: Duration = Duration::from_secs(60);
/// 파이썬 판 HTTP_TIMEOUT · HTTP_RETRY
const TIMEOUT: u64 = 30;
const TRIES: usize = 2;
/// httpx 기본 max_redirects
const MAX_REDIRECTS: usize = 20;

pub static SWITCH: OnceLock<Arc<Pass>> = OnceLock::new();

struct Hit {
    at: Instant,
    seq: u64,
    ctype: String,
    body: Vec<u8>,
}

#[derive(Default)]
struct Cache {
    seq: u64,
    map: HashMap<String, Hit>,
}

pub struct Pass {
    /// 끝 `/` 없는 주소(파이썬 판 f"{KMA_HOST}{path}")
    base: String,
    key: String,
    pub live: bool,
    cli: reqwest::Client,
    /// 같은 키 동시 요청은 3개까지(파이썬 판 _pass_sem)
    sem: tokio::sync::Semaphore,
    cache: Mutex<Cache>,
    /// 예보 · 특보 받아 두기(keep.rs) — 발표가 바뀔 때까지 · 3분, 스스로 다시 받는다
    pub keep: super::keep::Keep,
    /// 잇달아 거부당한 자료는 쉰다 — 수집기와 같은 규칙(gn-collect kma.rs)
    rests: Rests,
    /// 닿지도 못하는 동안은 매달리지 않는다 — 수집기와 나눠 쓴다
    reach: Arc<Reach>,
}

impl Pass {
    /// `GN_KMA_PASS=1` 이 아니면 Ok(None). 켰는데 이상하면 **뜨지 않는다**.
    pub fn new(
        get: impl Fn(&str) -> Option<String>,
        has_state: bool,
    ) -> anyhow::Result<Option<Arc<Self>>> {
        let want = get("GN_KMA_PASS_URL");
        let live_url = LIVE_URLS
            .into_iter()
            .find(|h| want.as_deref() == Some(*h))
            .unwrap_or(LIVE_URLS[0]);
        let Some(c) = live::conf(&get, "KMA_PASS", live_url, has_state)? else {
            return Ok(None);
        };
        let u = Url::parse(&c.url).context("GN_KMA_PASS_URL 을 못 읽었다")?;
        if u.path() != "/" || u.password().is_some() {
            bail!("GN_KMA_PASS_URL 은 http://127.0.0.1:포트 꼴(경로 없이)");
        }
        let key = live::key(&get, "GN_KMA_PASS_KEY")?
            .context("GN_KMA_PASS=1 인데 GN_KMA_PASS_KEY 가 없다 — 키 파일은 읽지 않는다")?;
        let base = c.url.trim_end_matches('/').to_owned();
        let origin = u.origin();
        // httpx(follow_redirects=True)처럼 따라가되, 같은 곳(스킴 · 이름 · 포트)으로만 — 다른 곳은 3xx 그대로(오류 글)
        let policy = reqwest::redirect::Policy::custom(move |a| {
            if a.previous().len() > MAX_REDIRECTS {
                a.error("Exceeded maximum allowed redirects.")
            } else if a.url().origin() == origin {
                a.follow()
            } else {
                a.stop()
            }
        });
        let cli = reqwest::Client::builder()
            .redirect(policy)
            .no_proxy()
            .pool_max_idle_per_host(0) // 파이썬 판은 부를 때마다 새 AsyncClient
            .connect_timeout(connect_limit(Duration::from_secs(TIMEOUT)))
            .read_timeout(Duration::from_secs(TIMEOUT))
            .danger_accept_invalid_certs(!c.verify)
            .build()
            .context("HTTP 연결을 만들지 못했다")?;
        Ok(Some(Arc::new(Self {
            reach: reach(&base),
            base,
            key,
            live: c.live,
            cli,
            sem: tokio::sync::Semaphore::new(3),
            cache: Mutex::new(Cache::default()),
            keep: super::keep::Keep::new(None),
            rests: Rests::default(),
        })))
    }

    /// 켜졌으면 `SWITCH` 에 — main 이 뜰 때 한 번.
    pub fn start(state: Option<&std::path::Path>) -> anyhow::Result<()> {
        let Some(mut p) = Self::new(|k| std::env::var(k).ok(), state.is_some())? else {
            tracing::info!("기상청 대신 받기 스위치 꺼짐 — /api/kma/pass 는 파이썬 판으로 넘긴다");
            return Ok(());
        };
        tracing::warn!(
            live = p.live,
            "기상청 대신 받기 스위치 켜짐(GN_KMA_PASS=1) — /api/kma/pass 를 Rust 가 이 키로 묻는다"
        );
        if let Some(m) = Arc::get_mut(&mut p) {
            m.keep = super::keep::Keep::new(state); // GN_STATE/kma_keep.sqlite — 다시 떠도 예보가 남는다
        }
        let w = p.clone();
        tokio::spawn(async move { w.warm().await });
        let _ = SWITCH.set(p);
        Ok(())
    }

    /// 발표가 지난 예보(7일 안에 물은 것) · 3분 지난 특보(36시간 안에 물은 것)를 스스로 다시 받아 둔다 — 1분마다
    async fn warm(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            if self.reach.closed().is_some() {
                return; // 더 묻지 않기로 했다(via.rs `watch`)
            }
            let due = self.keep.due();
            if due.is_empty() {
                continue;
            }
            let (mut ok, mut bad, mut last) = (0, 0, String::new());
            for (key, path, q) in due.into_iter().take(40) {
                let url = format!("{}{path}?{}", self.base, query_of(&q, &self.key));
                let res = match self.sem.acquire().await {
                    Ok(_permit) => self.fetch(&path, &url).await,
                    Err(_) => return,
                };
                match res {
                    Ok((ctype, body)) if plain_ctype(&ctype) => {
                        self.keep.put(key, &path, &q, ctype, body, false);
                        ok += 1;
                    }
                    res => {
                        let e = res.err().unwrap_or_else(|| {
                            format!("{path} 실패: 응답의 종류(content-type)를 읽지 못했다")
                        });
                        self.keep.later(&key, &e);
                        bad += 1;
                        last = why(&path, &e).to_owned();
                    }
                }
            }
            tracing::info!(ok, bad, why = %last, "기상청 예보 · 특보 미리 받아 둠");
        }
    }

    /// 키 — 날것과 URL 인코딩 꼴(quote · quote_plus) 모두. 파이썬 판은 날것만 가린다(인코딩 꼴이 다른 키면 그 판 오류 글에 남는다).
    fn mask(&self, text: &str) -> String {
        let mut vs = vec![
            self.key.clone(),
            quote_plus(&self.key),
            quote_plus(&self.key).replace("%2F", "/"),
        ];
        vs.sort_by_key(|v| std::cmp::Reverse(v.len()));
        vs.dedup();
        vs.into_iter()
            .fold(text.to_owned(), |t, v| t.replace(&v, "***"))
    }

    fn cached(&self, key: &str) -> Option<(String, Vec<u8>)> {
        let c = self.cache.lock().ok()?;
        c.map
            .get(key)
            .filter(|h| h.at.elapsed() < TTL)
            .map(|h| (h.ctype.clone(), h.body.clone()))
    }

    /// 파이썬 판: 200 개를 넘으면 오래된 100 개를 비우고 둔다.
    fn remember(&self, key: String, at: Instant, ctype: String, body: Vec<u8>) {
        let Ok(mut c) = self.cache.lock() else {
            return;
        };
        if c.map.len() > 200 {
            let mut old: Vec<(Instant, u64, String)> = c
                .map
                .iter()
                .map(|(k, h)| (h.at, h.seq, k.clone()))
                .collect();
            old.sort();
            for (_, _, k) in old.into_iter().take(100) {
                c.map.remove(&k);
            }
        }
        // 파이썬 dict 는 있던 열쇠를 고쳐 넣으면 자리를 그대로 둔다
        let seq = match c.map.get(&key) {
            Some(h) => h.seq,
            None => {
                c.seq += 1;
                c.seq
            }
        };
        c.map.insert(
            key,
            Hit {
                at,
                seq,
                ctype,
                body,
            },
        );
    }

    /// 한 번 묻기 — (content-type, 본문). Err 는 파이썬 판 예외의 str(키는 아직 안 가림).
    async fn once(&self, url: &str) -> Result<(String, Vec<u8>), Fault> {
        let mut res = self.cli.get(url).send().await.map_err(|e| {
            let text = if e.is_timeout() {
                timed_out(&e) // httpx 는 빈 글 — 까닭이 남게 파이썬 판과 다르게 적는다(gn-collect kma.rs)
            } else if e.is_redirect() {
                "Exceeded maximum allowed redirects.".into()
            } else if e.is_connect() {
                "All connection attempts failed".into()
            } else {
                "Server disconnected without sending a response.".into()
            };
            Fault {
                unreached: e.is_connect(),
                ..text.into()
            }
        })?;
        let status = res.status().as_u16();
        let at = res.url().to_string();
        let location = res
            .headers()
            .get(header::LOCATION)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
        // httpx Headers.get — 같은 이름이 여럿이면 ", " 로 잇는다
        let ctype = res
            .headers()
            .get_all(header::CONTENT_TYPE)
            .iter()
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
            .collect::<Vec<_>>()
            .join(", ");
        let expected = res.content_length();
        let mut body = Vec::new();
        loop {
            match res.chunk().await {
                Ok(Some(c)) => body.extend_from_slice(&c),
                Ok(None) => break,
                Err(e) if e.is_timeout() => return Err(stalled(body.len()).into()),
                Err(_) => {
                    return Err(match expected {
                        Some(n) => format!(
                            "peer closed connection without sending complete message body (received {} bytes, expected {n})",
                            body.len()
                        ),
                        None => "peer closed connection without sending complete message body (incomplete chunked read)".to_owned(),
                    }
                    .into());
                }
            }
        }
        if !(200..300).contains(&status) {
            let err = status_text(status, location.as_deref(), &at);
            return Err(Fault {
                text: refused_text(&body, |t| self.mask(t), err),
                denied: denied(status),
                unreached: false,
            });
        }
        if !ctype.starts_with("image") {
            let head400 = ctext::euc_kr(&body[..body.len().min(400)]);
            if ERROR_MARKS.iter().any(|m| head400.contains(m)) {
                return Err(Fault {
                    text: format!("응답 본문이 오류다: {}", head(strip(&head400), 120)),
                    denied: denied_text(&head400),
                    unreached: false,
                });
            }
        }
        if body.is_empty() {
            return Err("빈 응답".into());
        }
        Ok((ctype, body))
    }

    /// 파이썬 판 fetch_resp — 실패면 0.8초 뒤 한 번 더, 둘 다 실패면 `{path} 실패: …`(키 가림).
    /// 거부당하면 바로 그만두고, 이어지면 쉬는 동안 묻지 않는다([`Rests`]). 닿지도 못하는 동안도 바로 실패로 답한다([`Reach`]) —
    /// 한 건에 55초씩 매달려 보고서 하나가 14분 걸렸다(2026-12-27).
    async fn fetch(&self, path: &str, url: &str) -> Result<(String, Vec<u8>), String> {
        let mut last = String::new();
        for i in 0..TRIES {
            if let Some(why) = self.rests.resting(path) {
                last = why;
                break;
            }
            if let Err(why) = self.reach.ask(path) {
                if last.is_empty() {
                    last = why; // 방금 물어본 것이면 그 까닭을 그대로
                }
                break;
            }
            match self.once(url).await {
                Ok(x) => {
                    self.rests.ok(path);
                    self.reach.reached();
                    return Ok(x);
                }
                Err(e) => {
                    last = e.text;
                    if e.unreached {
                        self.reach.missed(&last);
                    } else {
                        self.reach.reached();
                    }
                    if e.denied {
                        self.rests.denied(path, &self.mask(&last));
                        break;
                    }
                }
            }
            if i + 1 < TRIES {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
        }
        Err(format!("{path} 실패: {}", self.mask(&last)))
    }
}

/// 로그에 적을 까닭 — 경로(따로 적는다)와 물은 주소는 뺀다
fn why<'a>(path: &str, e: &'a str) -> &'a str {
    let e = e
        .strip_prefix(path)
        .and_then(|e| e.strip_prefix(" 실패: "))
        .unwrap_or(e);
    head(e.split(" for url ").next().unwrap_or(e), 220)
}

/// 파이썬 판 kma.raw_key — 경로 + 인자(인증키 · disp=0 · help=0 빼고 이름순).
fn raw_key(path: &str, q: &[(String, String)]) -> String {
    let mut items: Vec<(&str, &str)> = q
        .iter()
        .filter(|(k, v)| {
            !k.eq_ignore_ascii_case("authkey") && !((k == "disp" || k == "help") && v == "0")
        })
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    items.sort();
    let joined = items
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    format!("{path}?{joined}")
}

/// `{**dict(params), "authKey": 키}` 를 httpx 가 쓰는 쿼리 글로(같은 이름은 처음 자리 · 마지막 값).
fn query_of(q: &[(String, String)], key: &str) -> String {
    let mut d: Vec<(&str, &str)> = Vec::new();
    for (k, v) in q {
        match d.iter_mut().find(|(dk, _)| *dk == k) {
            Some(slot) => slot.1 = v,
            None => d.push((k, v)),
        }
    }
    d.push(("authKey", key));
    d.iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// 요청에서 (경로, 기상청 인자) — 파이썬 판과 같게 읽을 수 있을 때만.
fn asked(req: &Request) -> Option<(String, Vec<(String, String)>)> {
    let raw = req.uri().query().unwrap_or("");
    if !raw.is_ascii() {
        return None;
    }
    let all: Vec<(String, String)> = form_urlencoded::parse(raw.as_bytes())
        .into_owned()
        .collect();
    if all
        .iter()
        .any(|(k, v)| k.contains('\u{fffd}') || v.contains('\u{fffd}') || !k.is_ascii())
    {
        return None;
    }
    let mut paths = all.iter().filter(|(k, _)| k == "path");
    let (Some((_, path)), None) = (paths.next(), paths.next()) else {
        return None; // 없음(422) · 둘(마지막 값)
    };
    let q = all
        .iter()
        .filter(|(k, _)| k != "path" && !k.eq_ignore_ascii_case("authkey"))
        .cloned()
        .collect();
    Some((path.clone(), q))
}

/// 파이썬 판이 400(ValueError)을 낼 경로.
fn refused(path: &str) -> bool {
    !PREFIX.iter().any(|p| path.starts_with(p)) || path.contains("..")
}

/// httpx 가 글자 그대로 보낼 경로.
fn plain_path(path: &str) -> bool {
    path.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b))
}

/// 요청 머리 — 새 보고서 앱 · 서버가 늘 붙인다. 있으면 기한 지난 특보를 주지 않고 실패(502)로 답한다
const STRICT: &str = "x-gn-strict";
/// 답 머리 — 기한 지난 답에만, 실제로 받은 때(한국 시각 `2026-12-26T18:40`)
const GOT_AT: &str = "x-gn-got-at";

/// `GET /api/kma/pass?path=…&…` — 스위치가 켜졌을 때만 경로 표에 붙는다.
pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(p) = SWITCH.get().cloned() else {
        return proxy::send(&app.up, peer, req).await;
    };
    let Some((path, q)) = (req.method() == Method::GET).then(|| asked(&req)).flatten() else {
        return proxy::send(&app.up, peer, req).await;
    };
    // 파이썬 판 없이(GN_NO_PYTHON=1)는 넘길 곳이 없다 — RAW_PATHS(보고서 서버가 /api/kma/raw 에서 못 찾은 원문) ·
    // httpx 가 다시 인코딩할 수 있는 경로도 Rust 가 묻는다. 받은 원문을 kma_raw 에 쓰지는 않는다(쓰기는 수집기 한 곳).
    let sure = refused(&path)
        || crate::nopy::on()
        || (plain_path(&path) && !RAW_PATHS.contains(&path.as_str()));
    if !sure || !admitted(&app, req.headers()).await {
        return proxy::send(&app.up, peer, req).await;
    }
    if refused(&path) {
        return ported::stamp(detail(StatusCode::BAD_REQUEST, "받아 주지 않는 경로"));
    }
    let key = raw_key(&path, &q);
    let class = class(&path);
    let kept = class != Class::Other;
    let strict = req.headers().get(STRICT).is_some_and(|v| v == "1");
    let hit = if kept {
        p.keep.get(&key, strict)
    } else {
        p.cached(&key)
            .map_or(Got::None, |(ctype, body)| Got::Fresh(ctype, body))
    };
    let mut old = None;
    let got = match hit {
        Got::Fresh(ctype, body) => Ok((ctype, body)),
        Got::Old(ctype, body, at) => {
            old = Some(at);
            Ok((ctype, body))
        }
        Got::Fail(e) => Err(e),
        Got::None => {
            let at = Instant::now();
            let url = format!("{}{path}?{}", p.base, query_of(&q, &p.key));
            let res = match p.sem.acquire().await {
                Ok(_permit) => p.fetch(&path, &url).await,
                Err(_) => return proxy::send(&app.up, peer, req).await,
            };
            match res {
                Ok((ctype, body)) if plain_ctype(&ctype) => {
                    if kept {
                        p.keep
                            .put(key, &path, &q, ctype.clone(), body.clone(), true);
                    } else {
                        p.remember(key, at, ctype.clone(), body.clone());
                    }
                    Ok((ctype, body))
                }
                Ok(_) => {
                    tracing::warn!(%path, "기상청 content-type 이 머리에 못 싣는 꼴 — 파이썬 판으로 넘긴다");
                    return proxy::send(&app.up, peer, req).await;
                }
                Err(e) => {
                    if strict {
                        p.keep.failed(&key, &e);
                    }
                    Err(e)
                }
            }
        }
    };
    let res = match got {
        Ok((ctype, body)) => {
            let mut r = ([(header::CONTENT_TYPE, media(&ctype))], body).into_response();
            if let Some(v) = old.and_then(|t| HeaderValue::from_str(&t).ok()) {
                r.headers_mut().insert(GOT_AT, v);
            }
            r
        }
        Err(e) => {
            tracing::warn!(%path, why = why(&path, &e), "기상청 대신 받기 실패(502)");
            (
                StatusCode::BAD_GATEWAY,
                [
                    (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                    (header::HeaderName::from_static("x-gn-kma-fail"), "1"),
                ],
                head(&e, 300).to_owned(),
            )
                .into_response()
        }
    };
    ported::stamp(res)
}

#[cfg(test)]
mod tests {
    use super::{Pass, asked, plain_path, query_of, raw_key, refused, why};

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: std::collections::HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn switch() {
        // 꺼짐(기본) — 아무것도 없다
        assert!(Pass::new(env(&[]), true).unwrap().is_none());
        assert!(
            Pass::new(env(&[("GN_KMA_PASS", "true")]), true)
                .unwrap()
                .is_none()
        );
        let on = |extra: &[(&str, &str)]| {
            let mut v = vec![("GN_KMA_PASS", "1")];
            v.extend_from_slice(extra);
            Pass::new(env(&v), true)
        };
        // 주소 · 키가 없거나 loopback 이 아니면 뜨지 않는다
        assert!(on(&[("GN_KMA_PASS_KEY", "k")]).is_err());
        assert!(on(&[("GN_KMA_PASS_URL", "http://127.0.0.1:9301")]).is_err());
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "https://apihub-pub.kma.go.kr"),
                ("GN_KMA_PASS_KEY", "k")
            ])
            .is_err()
        );
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "http://192.0.2.1:80"),
                ("GN_KMA_PASS_KEY", "k")
            ])
            .is_err()
        );
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "http://127.0.0.1:9301/api"),
                ("GN_KMA_PASS_KEY", "k")
            ])
            .is_err()
        );
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "http://127.0.0.1:9301?a=1"),
                ("GN_KMA_PASS_KEY", "k")
            ])
            .is_err()
        );
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "http://127.0.0.1:9301"),
                ("GN_KMA_PASS_KEY", "a b")
            ])
            .is_err()
        );
        // 진짜 주소는 LIVE=1 과 글자 그대로일 때만
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "https://apihub-pub.kma.go.kr/"),
                ("GN_KMA_PASS_LIVE", "1"),
                ("GN_KMA_PASS_KEY", "k")
            ])
            .is_err()
        );
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "https://www.kma.go.kr"),
                ("GN_KMA_PASS_LIVE", "1"),
                ("GN_KMA_PASS_KEY", "k")
            ])
            .is_err()
        );
        assert!(
            on(&[
                ("GN_KMA_PASS_URL", "https://apihub.kma.go.kr"),
                ("GN_KMA_PASS_KEY", "k")
            ])
            .is_err()
        );
        let general = on(&[
            ("GN_KMA_PASS_URL", "https://apihub.kma.go.kr"),
            ("GN_KMA_PASS_LIVE", "1"),
            ("GN_KMA_PASS_KEY", "k"),
        ])
        .unwrap()
        .unwrap();
        assert!(general.live);
        assert_eq!(general.base, "https://apihub.kma.go.kr");
        let live = on(&[
            ("GN_KMA_PASS_URL", "https://apihub-pub.kma.go.kr"),
            ("GN_KMA_PASS_LIVE", "1"),
            ("GN_KMA_PASS_KEY", "k"),
        ])
        .unwrap()
        .unwrap();
        assert!(live.live);
        let p = on(&[
            ("GN_KMA_PASS_URL", "http://127.0.0.1:9301/"),
            ("GN_KMA_PASS_KEY", "k"),
        ])
        .unwrap()
        .unwrap();
        assert!(!p.live);
        assert_eq!(p.base, "http://127.0.0.1:9301");
        // state 없음은 뜨지 않는다
        assert!(
            Pass::new(
                env(&[
                    ("GN_KMA_PASS", "1"),
                    ("GN_KMA_PASS_URL", "http://127.0.0.1:9301"),
                    ("GN_KMA_PASS_KEY", "k")
                ]),
                false
            )
            .is_err()
        );
    }

    #[test]
    fn mask_raw_and_encoded() {
        let p = Pass::new(
            env(&[
                ("GN_KMA_PASS", "1"),
                ("GN_KMA_PASS_URL", "http://127.0.0.1:9301"),
                ("GN_KMA_PASS_KEY", "k+/=Ab~"),
            ]),
            true,
        )
        .unwrap()
        .unwrap();
        let t = "url 'http://h/x?a=1&authKey=k%2B%2F%3DAb~' raw k+/=Ab~ end";
        let m = p.mask(t);
        assert!(
            !m.contains("k%2B%2F%3DAb~") && !m.contains("k+/=Ab~"),
            "{m}"
        );
        assert_eq!(m, "url 'http://h/x?a=1&authKey=***' raw *** end");
    }

    /// 거부가 이어지면 기상청에 묻지 않는다 — 스무 번 불러도 두 번만 나간다
    #[tokio::test]
    async fn 거부가_이어지면_쉰다() {
        use std::{
            io::{Read, Write},
            sync::{
                Arc,
                atomic::{AtomicU64, Ordering},
            },
        };
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let n = Arc::new(AtomicU64::new(0));
        let seen = n.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let _ = c.read(&mut [0u8; 4096]);
                seen.fetch_add(1, Ordering::SeqCst);
                let _ = c.write_all(
                    b"HTTP/1.1 403 Forbidden\r\ncontent-length: 5\r\nconnection: close\r\n\r\nlimit",
                );
            }
        });
        let p = Pass::new(
            env(&[
                ("GN_KMA_PASS", "1"),
                ("GN_KMA_PASS_URL", &base),
                ("GN_KMA_PASS_KEY", "k+/=Ab~"),
            ]),
            true,
        )
        .unwrap()
        .unwrap();
        let path = "/api/typ01/url/fct_afs_wc.php";
        let mut last = String::new();
        for i in 0..20 {
            let url = format!(
                "{base}{path}?{}",
                query_of(&[("reg".into(), i.to_string())], "k+/=Ab~")
            );
            last = p.fetch(path, &url).await.unwrap_err();
        }
        assert_eq!(n.load(Ordering::SeqCst), 2);
        assert!(
            why(path, &last).starts_with("거부가 이어져 ")
                && last.ends_with(
                    "까지 묻지 않는다 — 기상청 답: limit — Client error '403 Forbidden'"
                ),
            "{last}"
        );
        // 다른 자료는 그대로 묻는다
        let _ = p
            .fetch(
                "/api/typ01/url/awsh.php",
                &format!("{base}/api/typ01/url/awsh.php"),
            )
            .await;
        assert_eq!(n.load(Ordering::SeqCst), 3);
    }

    /// 나스가 돌아와 더 묻지 않기로 하면(via.rs) 대신 받기도 나가지 않는다 — 까닭을 그대로 답한다
    #[tokio::test]
    async fn 그만_묻기로_하면_나가지_않는다() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let p = Pass::new(
            env(&[
                ("GN_KMA_PASS", "1"),
                ("GN_KMA_PASS_URL", &base),
                ("GN_KMA_PASS_KEY", "k"),
            ]),
            true,
        )
        .unwrap()
        .unwrap();
        gn_collect::kma::reach(&base).close("나스가 돌아왔다");
        let path = "/api/typ01/url/awsh.php";
        let e = p.fetch(path, &format!("{base}{path}")).await.unwrap_err();
        assert_eq!(why(path, &e), "나스가 돌아왔다");
        assert!(l.accept().is_err(), "연결조차 하지 않는다");
    }

    /// 기상청이 거부하면 보낸 글이 보고서 앱에 가는 글 · 로그에 남는다 — 키는 어디에도 없다
    #[tokio::test]
    async fn 거부한_까닭을_전한다() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                // 물은 주소(키가 들었다)를 그대로 되돌려 준다
                let asked = String::from_utf8_lossy(&buf[..n]);
                let line = asked.lines().next().unwrap_or("");
                let body = format!("{{\"status\":403,\"message\":\"한도 초과 {line}\"}}");
                let _ = write!(
                    c,
                    "HTTP/1.1 403 Forbidden\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let p = Pass::new(
            env(&[
                ("GN_KMA_PASS", "1"),
                ("GN_KMA_PASS_URL", &base),
                ("GN_KMA_PASS_KEY", "k+/=Ab~"),
            ]),
            true,
        )
        .unwrap()
        .unwrap();
        let path = "/api/typ01/url/awsh.php";
        let url = format!(
            "{base}{path}?{}",
            query_of(&[("tm".into(), "1".into())], "k+/=Ab~")
        );
        let e = p.fetch(path, &url).await.unwrap_err();
        let said = "기상청 답: status:403,message:한도 초과 GET /api/typ01/url/awsh.php?tm=1 authKey=*** HTTP/1.1";
        assert!(
            e.starts_with(&format!(
                "{path} 실패: {said} — Client error '403 Forbidden' for url '"
            )),
            "{e}"
        );
        assert!(!e.contains("Ab~"), "{e}");
        // 로그 — 경로와 물은 주소는 뺀 까닭만
        assert_eq!(
            why(path, &e),
            format!("{said} — Client error '403 Forbidden'")
        );
        assert_eq!(why(path, "빈 응답"), "빈 응답");
    }

    #[test]
    fn query_like_httpx() {
        let q = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        // httpx.URL(params={"a b": "가/+&=~*", "tm": "1", "authKey": "k+/="}) 로 잰 글
        assert_eq!(
            query_of(&q(&[("a b", "가/+&=~*"), ("tm", "1")]), "k+/="),
            "a+b=%EA%B0%80%2F%2B%26%3D~%2A&tm=1&authKey=k%2B%2F%3D"
        );
        // dict(params) — 같은 이름은 처음 자리 · 마지막 값
        assert_eq!(
            query_of(&q(&[("tm", "1"), ("stn", "0"), ("tm", "2")]), "K"),
            "tm=2&stn=0&authKey=K"
        );
        assert_eq!(
            raw_key(
                "/api/typ01/x",
                &q(&[
                    ("tm", "2"),
                    ("disp", "0"),
                    ("help", "1"),
                    ("stn", "0"),
                    ("tm", "1")
                ])
            ),
            "/api/typ01/x?help=1&stn=0&tm=1&tm=2"
        );
        assert_eq!(raw_key("/api/typ01/x", &[]), "/api/typ01/x?");
    }

    #[test]
    fn ask_and_paths() {
        let req = |q: &str| {
            axum::http::Request::builder()
                .uri(format!("/api/kma/pass?{q}"))
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let (p, q) = asked(&req(
            "path=%2Fapi%2Ftyp01%2Fx&tm=1&AUTHKEY=z&authkey=y&a+b=c&&e",
        ))
        .unwrap();
        assert_eq!(p, "/api/typ01/x");
        assert_eq!(
            q,
            vec![
                ("tm".into(), "1".into()),
                ("a b".into(), "c".into()),
                ("e".into(), String::new())
            ]
        );
        assert!(asked(&req("tm=1")).is_none());
        assert!(asked(&req("path=a&path=b")).is_none());
        assert!(asked(&req("path=a&x=%FF")).is_none());
        assert!(asked(&req("path=a&%E2%84%AAey=1")).is_none());
        assert!(refused("/api/typ04/x") && refused("/api/typ01/../x") && refused("api/typ01/x"));
        assert!(!refused("/api/typ01/url/kma_sfctm2.php"));
        assert!(
            plain_path("/api/typ01/url/kma_sfctm2.php")
                && !plain_path("/api/typ01/a b")
                && !plain_path("/api/typ01/x?y=1")
        );
    }
}
