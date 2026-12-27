//! 4단계 쓰기 경로 — 로그인 · 계정 · 화면 저장 · 게시판 · 판단 기록 · 설정 몇 개를 Rust 가 직접 쓴다.
//!
//! **기본은 꺼짐.** `GN_WRITE=1` **과** 쓸 수 있는 `GN_STATE` 가 같이 있을 때만 `main` 이 이 문(`gate`)을 단다.
//! 없으면 이 파일의 어떤 코드도 돌지 않고 DB 를 쓰기로 열지 않는다 — 쓰기는 전부 파이썬 판으로 넘어간다(`tests`).
//!
//! 문이 하는 일은 파이썬 판 미들웨어 차례 그대로: need_login(auth.decide) → rate_and_headers(반복 호출 제한 ·
//! 보안 머리글) → 처리기. 파이썬 판과 같은 답을 장담할 수 없는 요청(이상한 본문 · 머리 둘 · 기계 열쇠 ·
//! 받는 곳 server/mix · 파이썬 표기가 필요한 값 …)은 **아무것도 하기 전에** 통째로 파이썬 판에 넘긴다.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
};

use anyhow::{Context, bail};
use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::{
    AppState,
    account::{self, Acct, Change, Fail, Memory, ROLES, SIGUNS},
    auth::{ADMIN_ONLY, ADMIN_READ, COOKIE, LOOP_NAMES, OPEN, hostname, starts_any},
    db::Db,
    edit, proxy,
    pyjson::{Dict, PyVal, body_dict, get, head, str_or_empty},
    pyval::plain_int,
    reports, setting,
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

/// 파이썬 판 main.RATE — (방법, 경로 앞, 횟수, 초)
const RATE: [(&str, &str, usize, u32); 7] = [
    ("POST", "/api/posts", 30, 3600),
    ("POST", "/api/auth/login", 20, 600),
    ("POST", "/api/auth/signup", 5, 3600),
    ("POST", "/api/auth/setup", 10, 600),
    ("POST", "/api/reply/ask", 120, 600),
    ("POST", "/api/reports/run", 20, 600),
    ("POST", "/api/ai/ask", 30, 600),
];

/// 파이썬 판 auth.WRITE_OK — 관리자가 아닌 사람의 쓰기는 여기 있는 것만('/' 로 끝나면 앞만 맞으면 된다).
const WRITE_OK_SIGUN: [&str; 9] = [
    "POST /api/auth/logout",
    "POST /api/auth/password",
    "POST /api/wiki/note",
    "PUT /api/prefs",
    "POST /api/reply/ask",
    "POST /api/refresh/",
    "POST /api/ai/ask",
    "POST /api/ai/decisions",
    "POST /api/posts",
];
const WRITE_OK_DO: [&str; 13] = [
    "POST /api/auth/logout",
    "POST /api/auth/password",
    "POST /api/wiki/note",
    "PUT /api/prefs",
    "POST /api/reply/ask",
    "POST /api/ai/ask",
    "POST /api/ai/decisions",
    "PUT /api/ai/sigunstage",
    "POST /api/reports/run",
    "POST /api/reports/wait",
    "DELETE /api/reports/wait",
    "POST /api/refresh/",
    "POST /api/posts",
];

// ── 스위치 ──────────────────────────────────────────────────────────

/// 쓰기 스위치가 켜졌을 때의 상태 — 파이썬 판 프로세스 기억(_HITS · _FAIL · _SETUP)과 쓰기 DB.
pub struct Writes {
    db: Db,
    hits: Mutex<HashMap<(&'static str, String), Vec<f64>>>,
    mem: Memory,
}

impl Writes {
    /// `GN_WRITE=1` 이 아니면 Ok(None) — 쓰기는 전부 파이썬 판. 켰는데 쓸 수 있는 state 가 없으면
    /// **뜨지 않는다**(잘못 켠 것을 조용히 넘기지 않게).
    pub fn from_env(db: Option<&Db>) -> anyhow::Result<Option<Arc<Self>>> {
        Self::new(std::env::var("GN_WRITE").ok().as_deref(), db)
    }

    pub(crate) fn new(switch: Option<&str>, db: Option<&Db>) -> anyhow::Result<Option<Arc<Self>>> {
        if switch != Some("1") {
            return Ok(None);
        }
        let Some(db) = db else {
            bail!("GN_WRITE=1 인데 GN_STATE 가 없다");
        };
        // 쓸 수 있는가 — 쓰기 잠금을 잡았다 바로 놓는다(아무것도 바꾸지 않는다)
        let con = db
            .open_rw()
            .context("GN_WRITE=1 인데 state DB 를 쓰기로 열 수 없다")?;
        // 파일이 읽기 전용이면 sqlite 는 조용히 읽기로 연다
        if con.is_readonly(rusqlite::MAIN_DB)? {
            bail!("GN_WRITE=1 인데 state DB 가 읽기 전용이다(:ro 로 붙였나)");
        }
        con.execute_batch("BEGIN IMMEDIATE; ROLLBACK;")
            .context("GN_WRITE=1 인데 state DB 에 쓸 수 없다(읽기 전용으로 붙였나)")?;
        Ok(Some(Arc::new(Self {
            db: db.clone(),
            hits: Mutex::default(),
            mem: Memory::default(),
        })))
    }
}

#[derive(Clone)]
pub struct Gate {
    pub app: AppState,
    pub w: Arc<Writes>,
}

// ── 경로 ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Login,
    Logout,
    Me,
    Password,
    Signup,
    Setup,
    Users,
    UserAdd,
    UserReject(i64),
    UserPut(i64),
    Prefs,
    PrefsDefault,
    PostAdd,
    PostPut(i64),
    DecisionAdd,
    DecisionDel(i64),
    Retention,
    Qpf,
    /// 보고서 창(reports.rs) — 바깥 호출(GN_REPORTS=1 도 있어야)
    ReportRun,
    LogoSelect,
    LogoUpload,
    /// 17시 대기 걸기 · 풀기 — 대기 스위치(GN_REPORTS_TICK=1)도 있어야
    WaitSet,
    WaitCancel,
    /// 보고서 창 — DB 설정만
    LayoutPut,
    LayoutReset,
    MetaPut,
    /// 조위 수동 조회 — 조위 스위치(GN_TIDE=1)도 있어야(바깥 호출, DB 는 쓰지 않는다)
    TideRefresh,
    /// 수집기 수동 조회(runner.rs) — 운영 수집 고리(GN_COLLECT_ALL=1)도 있어야
    CollectRefresh(&'static str),
    /// 지도 판 설정(gridview.put_setting) — DB 설정 하나
    MapPut,
    /// AI 할 일 적용(ai.set_tasks) — DB 설정 하나(task_done)
    AiTask,
    /// 수집 주기 · 절약 모드 — DB 설정 하나씩. 파이썬 판 스케줄러는 그 판이 설정을 다시 읽어 맞춘다(30초 안)
    Intervals,
    Saver,
    /// 도 · 시군 단계 바꾸기 — DB 설정 sigun_stage_over. 위키 스위치(GN_AI_WIKI=1)도 있어야
    SigunStage,
    /// 지구 좌표 다시 받기(geocode.rs, 메모리만) — 지구 좌표 스위치(GN_GEOCODE=1)도 있어야
    GeocodeRun,
    /// 위키 고치기 요청(wikiedit.note) — state/wiki_requests 파일. 위키 스위치(GN_AI_WIKI=1)도 있어야
    WikiNote,
    /// 연락처 잠금 번호(contacts.rs) — DB 설정 하나
    ContactsPin,
    /// 태풍 브리핑 샘플 링크(share.rs) — state/share 파일 하나, 링크 앞(GN_PUBLIC_URL)이 있어야(GN_REPORTS=1)
    BriefSample,
    /// 산사태 받기 설정(safety.rs) — DB 설정 sd_slide + 산사태 수집. 산사태 스위치(GN_SAFETY=1)도 있어야
    SlidePut,
    /// 현장 링크 페이지의 쓰기(reply/post.rs, auth.OPEN) — duty_* 표만
    Reply(crate::reply::post::Post),
    /// 회신 링크 · 문자 글 만들기(reply/ask.rs) — duty_* 표. 위키 스위치(지구 표)도 있어야
    ReplyAsk,
    /// 법령 · rhwp 감시 시험 버튼(watch.rs) — 그 스위치(GN_LAW · GN_RHWP)도 있어야
    Watch(crate::watch::Job),
    /// AI 기준 근접 알림 켜고 끄기 · 시험 발송(aiwatch.rs) — AI 알림 스위치(GN_AIWATCH=1)도 있어야
    AiAlertPut,
    AiAlertTest,
}

impl Route {
    /// 옮긴 쓰기 경로인가. 인코딩된 경로(%XX) · 모양이 애매한 번호는 None(파이썬 판).
    pub fn of(method: &Method, path: &str) -> Option<Self> {
        if path.contains('%') {
            return None;
        }
        let id = |p: &str| p.strip_prefix('/').and_then(plain_int);
        let m = method.as_str();
        Some(match (m, path) {
            ("POST", "/api/auth/login") => Self::Login,
            ("POST", "/api/auth/logout") => Self::Logout,
            ("GET", "/api/auth/me") => Self::Me,
            ("POST", "/api/auth/password") => Self::Password,
            ("POST", "/api/auth/signup") => Self::Signup,
            ("POST", "/api/auth/setup") => Self::Setup,
            ("GET", "/api/auth/users") => Self::Users,
            ("POST", "/api/auth/users") => Self::UserAdd,
            ("PUT", "/api/prefs") => Self::Prefs,
            ("PUT", "/api/prefs/default") => Self::PrefsDefault,
            ("POST", "/api/posts") => Self::PostAdd,
            ("POST", "/api/ai/decisions") => Self::DecisionAdd,
            ("PUT", "/api/settings/retention") => Self::Retention,
            ("PUT", "/api/settings/qpf") => Self::Qpf,
            ("PUT", "/api/settings/map") => Self::MapPut,
            ("PUT", "/api/settings/slide") => Self::SlidePut,
            ("PUT", "/api/ai/task") => Self::AiTask,
            ("PUT", "/api/settings/intervals") => Self::Intervals,
            ("PUT", "/api/settings/saver") => Self::Saver,
            ("PUT", "/api/ai/sigunstage") => Self::SigunStage,
            ("POST", "/api/geocode") => Self::GeocodeRun,
            ("POST", "/api/wiki/note") => Self::WikiNote,
            ("PUT", "/api/settings/contacts-pin") => Self::ContactsPin,
            ("POST", "/api/reports/brief-sample") => Self::BriefSample,
            ("POST", p) if p.starts_with("/r/") => Self::Reply(crate::reply::post::route(p)?),
            ("POST", "/api/reply/ask") => Self::ReplyAsk,
            ("POST", "/api/refresh/tide") => Self::TideRefresh,
            // 운영 수집 고리(GN_COLLECT_ALL=1)가 꺼져 있으면 옮긴 경로가 아니다(파이썬 판이 돈다)
            ("POST", p)
                if p.starts_with("/api/refresh/") && crate::runner::SWITCH.get().is_some() =>
            {
                Self::CollectRefresh(crate::runner::kind(&p[13..])?)
            }
            ("POST", "/api/law/run") => Self::Watch(crate::watch::Job::LawRun),
            ("POST", "/api/rhwp/run") => Self::Watch(crate::watch::Job::RhwpRun),
            ("PUT", "/api/settings/ai-alert") => Self::AiAlertPut,
            ("POST", "/api/ai/alert-test") => Self::AiAlertTest,
            ("POST", "/api/reports/run") => Self::ReportRun,
            ("PUT", "/api/reports/logos/selected") => Self::LogoSelect,
            ("POST", "/api/reports/logos") => Self::LogoUpload,
            ("POST", "/api/reports/wait") => Self::WaitSet,
            ("DELETE", "/api/reports/wait") => Self::WaitCancel,
            ("PUT", "/api/reports/layout") => Self::LayoutPut,
            ("DELETE", "/api/reports/layout") => Self::LayoutReset,
            ("PUT", p) if p.starts_with("/api/reports/meta/") => Self::MetaPut,
            ("DELETE", p) if p.starts_with("/api/auth/users/") => Self::UserReject(id(&p[15..])?),
            ("PUT", p) if p.starts_with("/api/auth/users/") => Self::UserPut(id(&p[15..])?),
            ("PUT", p) if p.starts_with("/api/posts/") => Self::PostPut(id(&p[10..])?),
            ("DELETE", p) if p.starts_with("/api/ai/decisions/") => {
                Self::DecisionDel(id(&p[17..])?)
            }
            _ => return None,
        })
    }

    /// 보고서 서버 · 텔레그램을 부르는 경로 — 바깥 호출 스위치가 꺼져 있으면 문이 손대지 않는다.
    pub fn outbound(self) -> bool {
        matches!(
            self,
            Self::ReportRun
                | Self::LogoSelect
                | Self::LogoUpload
                | Self::WaitSet
                | Self::WaitCancel
        )
    }

    /// 17시 대기 파일(reports_wait.json · state/reports)을 쓰는 경로 — 대기 스위치가 꺼져 있으면 손대지 않는다.
    pub fn wait(self) -> bool {
        matches!(self, Self::WaitSet | Self::WaitCancel)
    }

    fn report(self) -> bool {
        self.outbound() || matches!(self, Self::LayoutPut | Self::LayoutReset | Self::MetaPut)
    }

    fn has_body(self) -> bool {
        !matches!(
            self,
            Self::Logout
                | Self::Me
                | Self::Users
                | Self::UserReject(_)
                | Self::DecisionDel(_)
                | Self::TideRefresh
                | Self::CollectRefresh(_)
                | Self::BriefSample
                | Self::Watch(_)
                | Self::GeocodeRun
                | Self::AiAlertTest
        )
    }
}

// ── 머리글 ──────────────────────────────────────────────────────────

/// 파이썬 판(starlette)이 읽는 머리글 — 같은 값으로 읽을 수 있을 때만.
pub struct Hdrs {
    /// `request.cookies.get("gn_sess")`
    pub cookie: Option<String>,
    /// `request.headers.get("host") or ""`
    host: String,
    origin: Option<String>,
    cf_ip: Option<String>,
    https: bool,
    gzip: bool,
    content_type: Option<String>,
}

/// 머리 하나 — 둘 이상이거나 글로 못 읽으면 Err(파이썬 판은 첫 머리 · latin-1 로 읽는다).
fn single<'a>(h: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut all = h.get_all(name).iter();
    match (all.next(), all.next()) {
        (None, _) => Ok(None),
        (Some(v), None) => v.to_str().map(Some).map_err(|_| ()),
        _ => Err(()),
    }
}

/// starlette cookie_parser 의 `gn_sess` — 따옴표 · 역사선(파이썬 판이 _unquote 로 푼다)이 있으면 Err.
fn cookie_value(raw: &str) -> Result<Option<String>, ()> {
    let mut got = None;
    for chunk in raw.split(';') {
        let (k, v) = chunk.split_once('=').unwrap_or(("", chunk));
        let (k, v) = (crate::pyjson::strip(k), crate::pyjson::strip(v));
        if k == COOKIE {
            if v.contains(['"', '\\']) {
                return Err(());
            }
            got = Some(v.to_owned());
        }
    }
    Ok(got)
}

impl Hdrs {
    fn read(h: &HeaderMap, peer: SocketAddr) -> Option<Self> {
        // 기계 열쇠 — 맞는지는 파이썬 판이 안다(Rust 는 열쇠 파일을 읽지 않는다)
        if h.contains_key("x-gn-key") {
            return None;
        }
        // 127.0.0.1 손님의 X-Forwarded-* 는 파이썬 판(uvicorn)이 믿고 손님 주소 · https 를 바꾼다
        if peer.ip().is_loopback()
            && (h.contains_key("x-forwarded-for") || h.contains_key("x-forwarded-proto"))
        {
            return None;
        }
        let host = single(h, "host").ok()?.unwrap_or("");
        // 이 컴퓨터가 아닌 손님의 loopback Host 는 proxy 가 400 으로 막는다 — 같은 답이 되게 넘긴다
        if !peer.ip().is_loopback()
            && (LOOP_NAMES.contains(&hostname(host).as_str()) || proxy::loopback_host(host))
        {
            return None;
        }
        let cookie = match single(h, "cookie").ok()? {
            Some(c) => cookie_value(c).ok()?,
            None => None,
        };
        let xfp = single(h, "x-forwarded-proto").ok()?.unwrap_or("");
        Some(Self {
            cookie,
            host: host.to_owned(),
            origin: single(h, "origin").ok()?.map(str::to_owned),
            cf_ip: single(h, "cf-connecting-ip").ok()?.map(str::to_owned),
            https: is_private(peer.ip()) && xfp.to_lowercase() == "https",
            gzip: h
                .get_all(header::ACCEPT_ENCODING)
                .iter()
                .next()
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("gzip")),
            content_type: single(h, "content-type").ok()?.map(str::to_owned),
        })
    }
}

/// 파이썬 `ipaddress.ip_address(x).is_private`(3.13 표).
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => private_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => private_v4(v4),
            None => private_v6(v6),
        },
    }
}

fn in_v4(ip: Ipv4Addr, net: [u8; 4], bits: u32) -> bool {
    let mask = if bits == 0 {
        0
    } else {
        u32::MAX << (32 - bits)
    };
    u32::from(ip) & mask == u32::from(Ipv4Addr::from(net)) & mask
}

fn private_v4(ip: Ipv4Addr) -> bool {
    const NETS: [([u8; 4], u32); 14] = [
        ([0, 0, 0, 0], 8),
        ([10, 0, 0, 0], 8),
        ([127, 0, 0, 0], 8),
        ([169, 254, 0, 0], 16),
        ([172, 16, 0, 0], 12),
        ([192, 0, 0, 0], 24),
        ([192, 0, 0, 170], 31),
        ([192, 0, 2, 0], 24),
        ([192, 168, 0, 0], 16),
        ([198, 18, 0, 0], 15),
        ([198, 51, 100, 0], 24),
        ([203, 0, 113, 0], 24),
        ([240, 0, 0, 0], 4),
        ([255, 255, 255, 255], 32),
    ];
    const EXCEPT: [([u8; 4], u32); 2] = [([192, 0, 0, 9], 32), ([192, 0, 0, 10], 32)];
    NETS.iter().any(|(n, b)| in_v4(ip, *n, *b)) && !EXCEPT.iter().any(|(n, b)| in_v4(ip, *n, *b))
}

fn in_v6(ip: Ipv6Addr, net: [u16; 8], bits: u32) -> bool {
    let mask = if bits == 0 {
        0
    } else {
        u128::MAX << (128 - bits)
    };
    u128::from(ip) & mask == u128::from(Ipv6Addr::from(net)) & mask
}

fn private_v6(ip: Ipv6Addr) -> bool {
    const NETS: [([u16; 8], u32); 11] = [
        ([0, 0, 0, 0, 0, 0, 0, 1], 128),
        ([0, 0, 0, 0, 0, 0, 0, 0], 128),
        ([0, 0, 0, 0, 0, 0xffff, 0, 0], 96),
        ([0x64, 0xff9b, 1, 0, 0, 0, 0, 0], 48),
        ([0x100, 0, 0, 0, 0, 0, 0, 0], 64),
        ([0x2001, 0, 0, 0, 0, 0, 0, 0], 23),
        ([0x2001, 0xdb8, 0, 0, 0, 0, 0, 0], 32),
        ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16),
        ([0x3fff, 0, 0, 0, 0, 0, 0, 0], 20),
        ([0xfc00, 0, 0, 0, 0, 0, 0, 0], 7),
        ([0xfe80, 0, 0, 0, 0, 0, 0, 0], 10),
    ];
    const EXCEPT: [([u16; 8], u32); 6] = [
        ([0x2001, 1, 0, 0, 0, 0, 0, 1], 128),
        ([0x2001, 1, 0, 0, 0, 0, 0, 2], 128),
        ([0x2001, 3, 0, 0, 0, 0, 0, 0], 32),
        ([0x2001, 4, 0x112, 0, 0, 0, 0, 0], 48),
        ([0x2001, 0x20, 0, 0, 0, 0, 0, 0], 28),
        ([0x2001, 0x30, 0, 0, 0, 0, 0, 0], 28),
    ];
    NETS.iter().any(|(n, b)| in_v6(ip, *n, *b)) && !EXCEPT.iter().any(|(n, b)| in_v6(ip, *n, *b))
}

// ── 본문 ────────────────────────────────────────────────────────────

/// 처리기가 쓰는 값 — 파이썬 판 처리기의 `str(body.get(k) or "")` 등을 미리 한 것.
pub enum Args {
    None,
    Login {
        login: String,
        pw: String,
    },
    Password {
        old: String,
        new: String,
    },
    Signup {
        login: String,
        pw: String,
        name: String,
        role: String,
        sigun: PyVal,
    },
    Setup {
        login: String,
        pw: String,
        name: String,
    },
    UserAdd {
        login: String,
        pw: String,
        role: String,
        name: String,
        sigun: PyVal,
    },
    UserPut {
        role: Option<PyVal>,
        sigun: Option<PyVal>,
        name: Option<String>,
        active: Option<bool>,
        pw: Option<String>,
    },
    Edit(edit::Args),
    Report(reports::Req),
    /// `str(body.get("old") or "")` · `str(body.get("new") or "")`
    ContactsPin {
        old: String,
        new: String,
    },
    /// `body.get("mode")` 가 글이면 그 글(아니면 400)
    Slide(Option<String>),
    /// 현장 링크 페이지 — reply._json 으로 읽은 본문
    Reply(crate::reply::post::Args),
    /// 못 읽었으면 그 까닭(파이썬 판이 있으면 반복 제한 전에 넘기고, 없으면 그 까닭으로 답한다)
    ReplyAsk(crate::reply::ask::Req),
    /// `bool(body.get("on"))`
    AiAlert(bool),
}

fn s(d: &Dict, k: &str) -> Option<String> {
    str_or_empty(get(d, k))
}

impl Args {
    /// 파이썬 판과 같은 값으로 읽을 수 없으면 None(→ 파이썬 판).
    fn parse(
        route: Route,
        h: &Hdrs,
        body: &[u8],
        parts: &axum::http::request::Parts,
    ) -> Option<Self> {
        if let Route::Reply(p) = route {
            return crate::reply::post::parse(p, parts.uri.path(), body).map(Self::Reply);
        }
        if route.report() {
            return reports::Req::parse(
                route,
                parts.uri.path(),
                parts.uri.query(),
                &parts.headers,
                h.content_type.as_deref(),
                body,
            )
            .map(Self::Report);
        }
        if !route.has_body() {
            return Some(Self::None);
        }
        let d = body_dict(h.content_type.as_deref(), body)?;
        Some(match route {
            Route::Login => Self::Login {
                login: s(&d, "login")?,
                pw: s(&d, "password")?,
            },
            Route::Password => Self::Password {
                old: s(&d, "old")?,
                new: s(&d, "new")?,
            },
            Route::Signup => Self::Signup {
                login: s(&d, "login")?,
                pw: s(&d, "password")?,
                name: head(&s(&d, "name")?, 40).to_owned(),
                role: s(&d, "role")?,
                sigun: get(&d, "sigun").cloned().unwrap_or(PyVal::Null),
            },
            Route::Setup => Self::Setup {
                login: s(&d, "login")?,
                pw: s(&d, "password")?,
                name: s(&d, "name")?,
            },
            Route::UserAdd => Self::UserAdd {
                login: s(&d, "login")?,
                pw: s(&d, "password")?,
                role: s(&d, "role")?,
                name: s(&d, "name")?,
                sigun: get(&d, "sigun").cloned().unwrap_or(PyVal::Null),
            },
            Route::UserPut(_) => {
                let given = |k| get(&d, k).filter(|v| **v != PyVal::Null);
                let role = given("role").cloned();
                // 참인 묶음 역할은 파이썬 판 `nr not in ROLES` 가 TypeError(500)
                if role.as_ref().is_some_and(|r| r.truthy() && !r.hashable()) {
                    return None;
                }
                let name = match given("name") {
                    None => None,
                    Some(PyVal::Str(n)) => Some(n.clone()),
                    Some(_) => return None, // 글 아닌 이름 — `.strip()` AttributeError(500)
                };
                let pw = match get(&d, "password") {
                    Some(v) if v.truthy() => Some(v.py_str()?),
                    _ => None,
                };
                Self::UserPut {
                    role,
                    sigun: given("sigun").cloned(),
                    name,
                    active: given("active").map(PyVal::truthy),
                    pw,
                }
            }
            Route::ReplyAsk => Self::ReplyAsk(crate::reply::ask::parse(
                &d,
                &parts.headers,
                crate::reply::ask::Env::now(),
            )),
            // new 의 strip · isdigit 은 유니코드 — ASCII 밖이면 파이썬 판
            Route::ContactsPin => Self::ContactsPin {
                old: s(&d, "old")?,
                new: s(&d, "new").filter(|n| n.is_ascii())?,
            },
            Route::AiAlertPut => Self::AiAlert(get(&d, "on").is_some_and(PyVal::truthy)),
            Route::SlidePut => Self::Slide(match get(&d, "mode") {
                Some(PyVal::Str(m)) => Some(m.clone()),
                _ => None,
            }),
            _ => Self::Edit(edit::Args::parse(route, &d)?),
        })
    }
}

// ── 판단(auth.decide) ──────────────────────────────────────────────

/// 파이썬 판 `request.state.user`.
pub enum Who {
    /// None — 계정 없는 서버 · OPEN 경로
    Nobody,
    /// auth.LOCAL — 이 컴퓨터
    Local,
    User(Acct),
}

impl Who {
    pub fn acct(&self) -> Option<&Acct> {
        match self {
            Self::User(a) => Some(a),
            _ => None,
        }
    }

    /// `u.get("role")`(Nobody 는 None)
    pub fn role(&self) -> Option<&str> {
        match self {
            Self::Nobody => None,
            Self::Local => Some("admin"),
            Self::User(a) => Some(&a.role),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Self::Nobody => Value::Null,
            Self::Local => {
                json!({"login": "local", "name": "이 컴퓨터", "role": "admin", "sigun": null, "local": true})
            }
            Self::User(a) => Value::Object(a.row.clone()),
        }
    }

    /// main._who_str — 기록에 남길 누른 사람.
    pub fn who_str(&self) -> String {
        match self {
            Self::Nobody | Self::Local => "상황실".into(),
            Self::User(a) => {
                let name = if a.name.is_empty() { &a.login } else { &a.name };
                let role = ROLES
                    .iter()
                    .find(|(k, _)| *k == a.role)
                    .map_or(a.role.as_str(), |(_, n)| n);
                head(&format!("{name}({role})"), 60).to_owned()
            }
        }
    }
}

enum Verdict {
    Pass(Who),
    /// 401 · 403 — 403 이면 사용자가 있을 수 있다(임시 비밀번호)
    Deny(u16, Option<Acct>),
}

fn write_ok(role: &str, method: &str, path: &str) -> bool {
    if role == "admin" || matches!(method, "GET" | "HEAD" | "OPTIONS") {
        return true;
    }
    let mp = format!("{method} {path}");
    let list: &[&str] = match role {
        "sigun" => &WRITE_OK_SIGUN,
        "do" => &WRITE_OK_DO,
        _ => &[],
    };
    list.iter()
        .any(|w| mp == *w || (w.ends_with('/') && mp.starts_with(w)))
}

/// 파이썬 판 auth.decide — 기계 열쇠는 이미 넘겼다(key 없음). `Err` 는 파이썬 판이 500 을 낼 줄(→ 넘긴다).
fn decide(
    con: &Connection,
    path: &str,
    method: &str,
    peer: &str,
    cookie: Option<&str>,
    hhost: Option<&str>,
    origin: Option<&str>,
) -> anyhow::Result<Verdict> {
    if !matches!(method, "GET" | "HEAD" | "OPTIONS")
        && let (Some(o), Some(hh)) = (origin, hhost)
        && !o.is_empty()
        && o != "null"
    {
        let o = o.to_lowercase();
        let o = o
            .split_once("://")
            .map_or(o.as_str(), |(_, r)| r)
            .trim_end_matches('/');
        if o != hh.to_lowercase() {
            return Ok(Verdict::Deny(403, None));
        }
    }
    if OPEN
        .iter()
        .any(|p| path == *p || (p.ends_with('/') && path.starts_with(p)))
    {
        return Ok(Verdict::Pass(Who::Nobody));
    }
    if matches!(peer, "127.0.0.1" | "::1")
        && hhost.is_none_or(|h| LOOP_NAMES.contains(&hostname(h).as_str()))
    {
        return Ok(Verdict::Pass(Who::Local));
    }
    if !account::any_user(con)? {
        return Ok(Verdict::Pass(Who::Nobody));
    }
    let u = match account::who(con, cookie.unwrap_or(""))? {
        Ok(Some(u)) => u,
        Ok(None) => return Ok(Verdict::Deny(401, None)),
        Err(()) => bail!("파이썬 판이 500 을 낼 접속 줄"),
    };
    if u.must_change
        && path.starts_with("/api/")
        && !matches!(path, "/api/auth/password" | "/api/auth/logout")
    {
        return Ok(Verdict::Deny(403, Some(u)));
    }
    if starts_any(path, &ADMIN_ONLY)
        && u.role != "admin"
        && (method != "GET" || starts_any(path, &ADMIN_READ))
    {
        return Ok(Verdict::Deny(403, Some(u)));
    }
    if !write_ok(&u.role, method, path) {
        return Ok(Verdict::Deny(403, Some(u)));
    }
    Ok(Verdict::Pass(Who::User(u)))
}

/// 파이썬 판 없이(`nopy.rs`, GN_NO_PYTHON=1) 모든 요청에 거는 need_login 의 결과.
pub(crate) enum Login {
    Pass(Who),
    /// 기계 열쇠(auth.MACHINE — GET 만, NO_MACHINE 밖)
    Machine,
    /// 401 · 403
    Deny(u16),
}

/// 파이썬 판 need_login(auth.decide 전부 — 기계 열쇠 차례 포함). 머리는 starlette 처럼 첫 것을 읽는다(넘길 곳이 없으므로 애매해도 판단한다).
/// `key_ok` = 손님의 `X-GN-Key` 가 Rust 의 `GN_API_KEY` 와 맞다(부르는 쪽이 일정 시간으로 견준다).
pub(crate) fn need_login(
    con: &Connection,
    h: &HeaderMap,
    peer: SocketAddr,
    method: &str,
    path: &str,
    key_ok: bool,
) -> anyhow::Result<Login> {
    let first = |n: &str| h.get(n).and_then(|v| v.to_str().ok());
    let cookie = first("cookie").and_then(|c| cookie_value(c).ok().flatten());
    let ip = peer.ip().to_canonical().to_string();
    let v = decide(
        con,
        path,
        method,
        &ip,
        cookie.as_deref(),
        Some(first("host").unwrap_or("")),
        first("origin"),
    )?;
    // 기계 열쇠는 OPEN · LOCAL · 계정 없음 다음, 쿠키 앞(파이썬 판 차례) — 쿠키 단계까지 온 판단만 열쇠로 바꾼다
    let keyed = matches!(
        v,
        Verdict::Pass(Who::User(_)) | Verdict::Deny(401, _) | Verdict::Deny(403, Some(_))
    );
    if keyed && key_ok {
        const NO_MACHINE: [&str; 4] = ["/api/contacts", "/api/reply", "/api/field", "/api/auth"];
        return Ok(if method != "GET" || starts_any(path, &NO_MACHINE) {
            Login::Deny(403)
        } else {
            Login::Machine
        });
    }
    Ok(match v {
        Verdict::Pass(w) => Login::Pass(w),
        Verdict::Deny(c, _) => Login::Deny(c),
    })
}

// ── 응답 ────────────────────────────────────────────────────────────

/// 문 안의 한 걸음 — 다 된 응답, 또는 판단을 지나 바깥을 부를 차례(보고서 창).
pub enum Step {
    Done(Out),
    Call(reports::Req),
    /// 조위 수동 조회 — 판단을 지나 수집할 차례
    Tide,
    /// 수집기 수동 조회 — 판단을 지나 수집할 차례(runner.rs)
    Collect(&'static str),
    /// 태풍 브리핑 샘플 — 판단을 지나 쓸 차례(링크 앞은 바깥 호출 설정에)
    BriefSample,
    /// 산사태 받기 설정 — 판단을 지나 쓰고 수집할 차례
    Slide(Option<String>),
    /// 감시 시험 버튼 — 판단을 지나 부를 차례(watch.rs)
    Watch(crate::watch::Job),
    /// AI 알림 시험 발송 — 판단을 지나 보낼 차례(aiwatch.rs)
    AiAlertTest,
}

/// 처리기 응답. `Bare` 는 파이썬 판 rate_and_headers 를 거치지 않는 것(need_login 401 · 403, 500).
pub enum Out {
    Bare(Response),
    Sec(Response),
}

pub fn ok(v: &Value) -> Out {
    Out::Sec(([(header::CONTENT_TYPE, "application/json")], v.to_string()).into_response())
}

pub fn detail(code: u16, msg: &str) -> Out {
    let mut res = (
        [(header::CONTENT_TYPE, "application/json")],
        json!({"detail": msg}).to_string(),
    )
        .into_response();
    *res.status_mut() = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    Out::Sec(res)
}

/// starlette ServerErrorMiddleware 의 500.
pub fn internal() -> Out {
    Out::Bare(
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "Internal Server Error",
        )
            .into_response(),
    )
}

fn bare(code: u16, msg: &str) -> Out {
    match detail(code, msg) {
        Out::Sec(r) | Out::Bare(r) => Out::Bare(r),
    }
}

/// 처리기의 파이썬 예외 → 상태 코드.
pub fn fail(f: Fail, value: u16, permission: u16, lookup: u16) -> Out {
    match f {
        Fail::Value(m) => detail(value, &m),
        Fail::Permission(m) => detail(permission, &m),
        Fail::Lookup(m) => detail(lookup, &m),
        Fail::Internal => internal(),
    }
}

/// 브라우저가 쿠키를 갖고 있는 기간 — 브라우저가 받아 주는 가장 긴 400일.
/// 로그인이 언제 끝나는지는 서버 표(app_session.expires, account::DAYS)가 정하고 쓰는 동안 날마다 미뤄진다(account::who).
/// 쿠키도 14일이면 로그인할 때 한 번만 심어서, 날마다 쓰는 화면도 14일째에 끊겼다.
const COOKIE_DAYS: i64 = 400;

/// starlette set_cookie(gn_sess, tok, httponly, samesite=lax, secure=https, path=/) + Max-Age 는 COOKIE_DAYS
fn session_cookie(res: &mut Response, tok: &str, https: bool) {
    let v = format!(
        "{COOKIE}={tok}; HttpOnly; Max-Age={}; Path=/; SameSite=lax{}",
        COOKIE_DAYS * 86400,
        if https { "; Secure" } else { "" }
    );
    if let Ok(v) = HeaderValue::from_str(&v) {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
}

fn with_cookie(out: Out, f: impl FnOnce(&mut Response)) -> Out {
    match out {
        Out::Sec(mut r) => {
            f(&mut r);
            Out::Sec(r)
        }
        o @ Out::Bare(_) => o,
    }
}

// ── 문 ──────────────────────────────────────────────────────────────

/// 쓰기 스위치가 켜졌을 때만 붙는 미들웨어. 옮긴 쓰기 경로가 아니면 그대로 다음(읽기 경로 · 넘기기)으로.
pub async fn gate(
    State(g): State<Gate>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let Some(route) = Route::of(req.method(), req.uri().path()) else {
        return next.run(req).await;
    };
    // 바깥 호출 스위치(GN_REPORTS=1)가 꺼져 있으면 보고서 서버를 부르는 쓰기는 손대지 않는다
    if route.outbound() && g.app.out.is_none() {
        return next.run(req).await;
    }
    // 대기 스위치(GN_REPORTS_TICK=1)가 꺼져 있으면 17시 대기 걸기 · 풀기도(파이썬 판 스케줄러가 같은 파일을 쓴다)
    if route.wait() && !g.app.out.as_ref().is_some_and(|o| o.tick) {
        return next.run(req).await;
    }
    // 조위 스위치(GN_TIDE=1)가 꺼져 있으면 수동 조회는 파이썬 판이(그 판의 메모리를 채운다). 쿼리(force)는 FastAPI 가 읽는다 — 넘긴다
    if route == Route::TideRefresh && (g.app.tide.is_none() || req.uri().query().is_some()) {
        return next.run(req).await;
    }
    // 운영 수집 고리(GN_COLLECT_ALL=1)가 꺼져 있으면 수동 조회는 파이썬 판이. force 가 FastAPI bool 로 안 읽히면(422) 넘긴다
    if matches!(route, Route::CollectRefresh(_))
        && (crate::runner::SWITCH.get().is_none() || !crate::runner::force_ok(req.uri().query()))
    {
        return next.run(req).await;
    }
    // 산사태 스위치(GN_SAFETY=1)가 꺼져 있으면 산사태 받기 설정은 파이썬 판이(그 판의 메모리로 다시 받는다)
    if route == Route::SlidePut && crate::safety::SWITCH.get().is_none() {
        return next.run(req).await;
    }
    // 감시 스위치(GN_LAW · GN_RHWP)가 꺼져 있으면 시험 버튼은 파이썬 판이
    if let Route::Watch(j) = route
        && !j.on()
    {
        return next.run(req).await;
    }
    // AI 알림 스위치(GN_AIWATCH=1)가 꺼져 있으면 AI 알림 설정 · 시험 발송은 파이썬 판이(그 판의 텔레그램 키)
    if matches!(route, Route::AiAlertPut | Route::AiAlertTest)
        && crate::aiwatch::SWITCH.get().is_none()
    {
        return next.run(req).await;
    }
    // 위키 스위치(GN_AI_WIKI=1)가 꺼져 있으면 위키 고치기 요청 · 단계 바꾸기는 파이썬 판이(위키 목록 · 판정값을 읽는다)
    if matches!(route, Route::WikiNote | Route::SigunStage) && crate::wiki::SWITCH.get().is_none() {
        return next.run(req).await;
    }
    // 지구 좌표 스위치(GN_GEOCODE=1)가 꺼져 있으면 다시 받기는 파이썬 판이(그 판의 메모리)
    if route == Route::GeocodeRun && crate::geocode::SWITCH.get().is_none() {
        return next.run(req).await;
    }
    // 태풍 브리핑 샘플은 링크 앞(GN_PUBLIC_URL)이 바깥 호출 설정에 있다 — 꺼져 있으면 파이썬 판(그 판의 PUBLIC_URL)
    if route == Route::BriefSample && g.app.out.is_none() {
        return next.run(req).await;
    }
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return (StatusCode::BAD_REQUEST, "본문을 읽지 못했다").into_response();
    };
    let native = Hdrs::read(&parts.headers, peer)
        .and_then(|h| Some((Args::parse(route, &h, &bytes, &parts)?, h)));
    if let Some((args, h)) = native {
        let w = g.w.clone();
        let method = parts.method.as_str().to_owned();
        let path = parts.uri.path().to_owned();
        let gzip = h.gzip;
        let job =
            tokio::task::spawn_blocking(move || w.serve(route, args, &h, peer, &method, &path));
        match job.await {
            Ok(Ok(Some(Step::Done(out)))) => return finish(out, gzip),
            Ok(Ok(Some(Step::Call(req)))) => {
                let out = match (&g.app.out, &g.app.db) {
                    (Some(out), Some(db)) => {
                        let cx = reports::Ctx {
                            out,
                            db,
                            up: &g.app.up,
                            peer,
                            headers: &parts.headers,
                            tide: g.app.tide.as_ref(),
                        };
                        reports::call(req, &cx).await
                    }
                    _ => Some(internal()),
                };
                // None = 바깥을 부르기 전에 같은 답을 장담 못 하게 됐다(상황판단회의) → 파이썬 판
                if let Some(out) = out {
                    return finish(out, gzip);
                }
            }
            Ok(Ok(Some(Step::Tide))) => {
                let out = match &g.app.tide {
                    Some(t) => {
                        let res = t.collect().await;
                        let body = crate::cpyjson::obj([
                            ("ok", crate::cpyjson::Val::Bool(true)),
                            ("kind", crate::cpyjson::s("tide")),
                            ("result", res),
                        ]);
                        Out::Sec(
                            ([(header::CONTENT_TYPE, "application/json")], body.dumps())
                                .into_response(),
                        )
                    }
                    None => internal(),
                };
                return finish(out, gzip);
            }
            Ok(Ok(Some(Step::Collect(kind)))) => {
                let out = match crate::runner::SWITCH.get() {
                    Some(r) => {
                        use crate::cpyjson::{Val, obj, s};
                        // 파이썬 판 run_one 의 답 — result 는 수집기 반환값(Rust 수집기는 없음 → null)
                        let body = match r.refresh(kind).await {
                            Ok(()) => obj([
                                ("ok", Val::Bool(true)),
                                ("kind", s(kind)),
                                ("result", Val::Null),
                            ]),
                            Err(e) => obj([
                                ("ok", Val::Bool(false)),
                                ("kind", s(kind)),
                                ("error", s(&e)),
                            ]),
                        };
                        Out::Sec(
                            ([(header::CONTENT_TYPE, "application/json")], body.dumps())
                                .into_response(),
                        )
                    }
                    None => internal(),
                };
                return finish(out, gzip);
            }
            Ok(Ok(Some(Step::BriefSample))) => {
                let out = match (&g.app.out, &g.app.db) {
                    (Some(out), Some(db)) => {
                        let (state, public) = (db.state.clone(), out.public_url.clone());
                        tokio::task::spawn_blocking(move || {
                            crate::share::brief_sample(&state, &public)
                        })
                        .await
                        .unwrap_or_else(|_| internal())
                    }
                    _ => internal(),
                };
                return finish(out, gzip);
            }
            Ok(Ok(Some(Step::Watch(j)))) => return finish(crate::watch::call(j).await, gzip),
            Ok(Ok(Some(Step::AiAlertTest))) => return finish(crate::aiwatch::test().await, gzip),
            Ok(Ok(Some(Step::Slide(m)))) => {
                // None = 쓰기 전에 같은 답을 장담 못 하게 됐다 → 파이썬 판
                if let Some(s) = crate::safety::SWITCH.get()
                    && let Some(out) = s.put_slide(m).await
                {
                    return finish(out, gzip);
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!(?route, error = %e, "쓰기 전에 파이썬 판으로 넘긴다"),
            Err(e) => tracing::warn!(?route, error = %e, "쓰기 처리 실패 — 파이썬 판으로 넘긴다"),
        }
    }
    proxy::send(
        &g.app.up,
        peer,
        Request::from_parts(parts, Body::from(bytes)),
    )
    .await
}

fn finish(out: Out, gzip: bool) -> Response {
    let mut res = match out {
        Out::Bare(r) => r,
        Out::Sec(r) => {
            let mut r = if gzip { gz(r) } else { r };
            for (k, v) in SEC_HEAD {
                r.headers_mut()
                    .entry(k)
                    .or_insert(HeaderValue::from_static(v));
            }
            r
        }
    };
    res.headers_mut()
        .insert("x-gn-by", HeaderValue::from_static("rust"));
    res
}

/// 파이썬 판 GZipMiddleware(minimum_size=2000) — 처리기 응답만(need_login · 반복 제한 응답은 그 바깥이다).
fn gz(res: Response) -> Response {
    use std::io::Write;
    let (mut parts, body) = res.into_parts();
    // 처리기 응답은 이미 다 만든 글이다 — 몸통을 꺼낸다
    let bytes = match futures_util::FutureExt::now_or_never(axum::body::to_bytes(body, usize::MAX))
    {
        Some(Ok(b)) => b,
        _ => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if bytes.len() < 2000 {
        return Response::from_parts(parts, Body::from(bytes));
    }
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(9));
    let packed = enc.write_all(&bytes).and_then(|()| enc.finish());
    let Ok(packed) = packed else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    parts
        .headers
        .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    parts
        .headers
        .append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(packed))
}

impl Writes {
    /// 쓰기 연결 — 파이썬 판 db.connect 처럼 10초 기다리고 WAL 크기를 줄인다.
    fn con(&self) -> anyhow::Result<Connection> {
        let con = self.db.open_rw()?;
        con.execute_batch("PRAGMA journal_size_limit=67108864")?;
        Ok(con)
    }

    /// `Ok(None)` · `Err` 는 아무것도 쓰기 전 — 파이썬 판으로 넘긴다.
    /// 바깥을 부르는 것은 판단만 하고 `Step::Call` 로 돌려준다(부르기는 비동기로 문이).
    fn serve(
        &self,
        route: Route,
        args: Args,
        h: &Hdrs,
        peer: SocketAddr,
        method: &str,
        path: &str,
    ) -> anyhow::Result<Option<Step>> {
        let mut con = self.con()?;
        // '서버에서 받기'(origin server · mix)면 파이썬 판 from_server 가 다른 서버로 넘길 수 있다
        if !setting::origin_local(&con)? {
            return Ok(None);
        }
        // 저장된 설정과 합쳐야 하는 경로 — 파이썬 판 표기가 필요한 값이면 넘긴다
        let args = match args {
            Args::Edit(e) => match e.prepare(&con)? {
                Some(e) => Args::Edit(e),
                None => return Ok(None),
            },
            a => a,
        };
        // 저장된 잠금 값이 파이썬 판에서 TypeError(500)가 날 꼴이면 넘긴다
        if matches!(args, Args::ContactsPin { .. }) && !crate::contacts::put_clear(&con)? {
            return Ok(None);
        }
        // 회신 요청 — 넘길 것은 반복 제한을 세기 전에(넘긴 요청은 파이썬 판이 센다). 파이썬 판 없이는 까닭을 들고 간다
        let ask_env = crate::reply::ask::Env::now();
        let args = match args {
            Args::ReplyAsk(r) => {
                let r = crate::reply::ask::check(r, &con, &self.db.state, ask_env);
                if r.is_err() && !ask_env.nopy {
                    return Ok(None);
                }
                Args::ReplyAsk(r)
            }
            a => a,
        };
        let ip = peer.ip().to_string();
        // need_login
        let who = match decide(
            &con,
            path,
            method,
            &ip,
            h.cookie.as_deref(),
            Some(&h.host),
            h.origin.as_deref(),
        )? {
            Verdict::Pass(w) => w,
            Verdict::Deny(401, _) => return Ok(Some(Step::Done(bare(401, "로그인이 필요하다")))),
            Verdict::Deny(_, _) => {
                return Ok(Some(Step::Done(bare(403, "이 계정으로는 할 수 없다"))));
            }
        };
        // rate_and_headers
        if !matches!(who, Who::Local)
            && let Some(limited) = self.rate(method, path, &who, peer.ip(), h.cf_ip.as_deref())
        {
            return Ok(Some(Step::Done(limited)));
        }
        if let Args::Reply(a) = args {
            return Ok(crate::reply::post::run(a, &mut con, &self.db.state)?.map(Step::Done));
        }
        if let Args::ReplyAsk(r) = args {
            let out =
                r.and_then(|a| crate::reply::ask::run(a, &mut con, &self.db.state, &who, ask_env));
            return Ok(match out {
                Ok(o) => Some(Step::Done(o)),
                Err(w) if ask_env.nopy => Some(Step::Done(w.out())),
                Err(_) => None,
            });
        }
        if route == Route::TideRefresh {
            return Ok(Some(Step::Tide));
        }
        if let Route::CollectRefresh(kind) = route {
            return Ok(Some(Step::Collect(kind)));
        }
        if route == Route::BriefSample {
            return Ok(Some(Step::BriefSample));
        }
        if let Route::Watch(j) = route {
            return Ok(Some(Step::Watch(j)));
        }
        if route == Route::AiAlertTest {
            return Ok(Some(Step::AiAlertTest));
        }
        if let Args::AiAlert(on) = args {
            return Ok(crate::aiwatch::put(on, &con)?.map(Step::Done));
        }
        if route == Route::GeocodeRun {
            // 위키 폴더가 달라졌거나 좌표 메모리가 애매하면 — 판단을 지난 뒤라도 아무것도 안 했으니 넘긴다
            return Ok(crate::geocode::rerun(&con)?.map(|v| Step::Done(ok(&v))));
        }
        if let Args::Slide(m) = args {
            return Ok(Some(Step::Slide(m)));
        }
        if let Args::Report(req) = args {
            return Ok(Some(if req.outbound() {
                Step::Call(req)
            } else {
                Step::Done(reports::db_handle(req, &who, &con))
            }));
        }
        Ok(Some(Step::Done(
            self.handle(route, args, &who, h, &ip, &mut con),
        )))
    }

    /// 파이썬 판 rate_and_headers — 넘으면 429.
    fn rate(
        &self,
        method: &str,
        path: &str,
        who: &Who,
        peer: IpAddr,
        cf_ip: Option<&str>,
    ) -> Option<Out> {
        let (_, prefix, limit, window) = RATE
            .iter()
            .find(|r| r.0 == method && path.starts_with(r.1))?;
        let key = match who.acct() {
            Some(a) => format!("u:{}", a.login),
            None => {
                let ip = match cf_ip {
                    Some(c) if !c.is_empty() && is_private(peer) => c.to_owned(),
                    _ => peer.to_string(),
                };
                format!("ip:{ip}")
            }
        };
        let now = account::epoch();
        let mut hits = self.hits.lock().unwrap_or_else(PoisonError::into_inner);
        let kept: Vec<f64> = hits
            .get(&(*prefix, key.clone()))
            .map(|v| {
                v.iter()
                    .copied()
                    .filter(|t| now - t < f64::from(*window))
                    .collect()
            })
            .unwrap_or_default();
        if kept.len() >= *limit {
            let retry = (f64::from(*window) - (now - kept[0])) as i64 + 1;
            let msg = format!(
                "너무 자주 불렀다 — {}분 안에 {limit}번까지. 잠시 뒤 다시",
                window / 60
            );
            let Out::Sec(mut r) = detail(429, &msg) else {
                return None;
            };
            if let Ok(v) = HeaderValue::from_str(&retry.to_string()) {
                r.headers_mut().insert(header::RETRY_AFTER, v);
            }
            for (k, v) in SEC_HEAD {
                r.headers_mut().insert(k, HeaderValue::from_static(v));
            }
            return Some(Out::Bare(r));
        }
        let mut kept = kept;
        kept.push(now);
        hits.insert((*prefix, key), kept);
        if hits.len() > 5000 {
            hits.clear();
        }
        None
    }

    fn handle(
        &self,
        route: Route,
        args: Args,
        who: &Who,
        h: &Hdrs,
        ip: &str,
        con: &mut Connection,
    ) -> Out {
        match (route, args) {
            (Route::Login, Args::Login { login, pw }) => {
                match account::login(&self.mem, con, &login, &pw, ip) {
                    Ok((tok, u)) => with_cookie(ok(&json!({"user": u.row})), |r| {
                        session_cookie(r, &tok, h.https)
                    }),
                    Err(f) => fail(f, 401, 429, 404),
                }
            }
            (Route::Logout, _) => {
                if let Some(tok) = h.cookie.as_deref().filter(|t| !t.is_empty())
                    && account::logout(con, tok).is_err()
                {
                    return internal();
                }
                with_cookie(ok(&json!({"ok": true})), |r| {
                    let v = format!(
                        "{COOKIE}=\"\"; expires={}; Max-Age=0; Path=/; SameSite=lax",
                        chrono::Utc::now().format("%a, %d %b %Y %H:%M:%S GMT")
                    );
                    if let Ok(v) = HeaderValue::from_str(&v) {
                        r.headers_mut().append(header::SET_COOKIE, v);
                    }
                })
            }
            (Route::Me, _) => self.me(con, h, ip).unwrap_or_else(|_| internal()),
            (Route::Password, Args::Password { old, new }) => match who.acct() {
                None => detail(400, "로그인한 계정만 바꿀 수 있다"),
                Some(u) => match account::change_pw(con, u.id, &old, &new) {
                    Ok(u) => ok(&json!({"user": u.row})),
                    Err(f) => fail(f, 400, 500, 500),
                },
            },
            (
                Route::Signup,
                Args::Signup {
                    login,
                    pw,
                    name,
                    role,
                    sigun,
                },
            ) => {
                match account::any_user(con) {
                    Ok(true) => {}
                    Ok(false) => return detail(403, "지금은 신청을 받지 않는다"),
                    Err(_) => return internal(),
                }
                match account::signup(con, &login, &pw, &name, &role, &sigun) {
                    Ok(u) => ok(&json!({"ok": true, "login": u.login})),
                    Err(f) => fail(f, 400, 429, 500),
                }
            }
            (Route::Setup, Args::Setup { login, pw, name }) => {
                match account::first_admin(&self.mem, con, &login, &pw, &name) {
                    // 만든 뒤 바로 로그인 — 그 아이디가 잘못 넣은 횟수로 막혀 있으면 파이썬 판은 500(잡지 않은 예외)
                    Ok(u) => match account::login(&self.mem, con, &u.login, &pw, "") {
                        Ok((tok, u)) => with_cookie(ok(&json!({"user": u.row})), |r| {
                            session_cookie(r, &tok, h.https)
                        }),
                        Err(_) => internal(),
                    },
                    Err(f) => fail(f, 400, 403, 500),
                }
            }
            (Route::Users, _) => match account::users(con) {
                Ok(us) => ok(&json!({"users": us.into_iter().map(|u| u.row).collect::<Vec<_>>()})),
                Err(_) => internal(),
            },
            (
                Route::UserAdd,
                Args::UserAdd {
                    login,
                    pw,
                    role,
                    name,
                    sigun,
                },
            ) => {
                match account::any_user(con) {
                    Ok(true) => {}
                    Ok(false) if matches!(ip, "127.0.0.1" | "::1") => {}
                    Ok(false) => {
                        return detail(
                            403,
                            "첫 관리자는 로그인 화면(/login.html)의 '처음 설정'에서 만든다",
                        );
                    }
                    Err(_) => return internal(),
                }
                match account::add(con, &login, &pw, &role, &name, &sigun) {
                    Ok(u) => ok(&Value::Object(u.row)),
                    Err(f) => fail(f, 400, 500, 500),
                }
            }
            (Route::UserReject(uid), _) => match account::reject(con, uid) {
                Ok(()) => ok(&json!({"ok": true})),
                Err(f) => fail(f, 500, 500, 404),
            },
            (
                Route::UserPut(uid),
                Args::UserPut {
                    role,
                    sigun,
                    name,
                    active,
                    pw,
                },
            ) => {
                let temp = pw.is_some() && who.acct().map(|a| a.id) != Some(uid);
                let c = Change {
                    role,
                    sigun,
                    name,
                    active,
                    pw,
                    temp,
                };
                match account::update(con, uid, &c) {
                    Ok(u) => ok(&Value::Object(u.row)),
                    Err(f) => fail(f, 400, 500, 404),
                }
            }
            (Route::DecisionDel(id), _) => edit::Args::DecisionDel(id).run(who, con),
            (Route::ContactsPin, Args::ContactsPin { old, new }) => {
                crate::contacts::put_pin(con, &self.db.state, &old, &new)
            }
            (_, Args::Edit(e)) => e.run(who, con),
            (r, _) => {
                tracing::error!(?r, "경로와 본문 짝이 맞지 않는다(버그)");
                internal()
            }
        }
    }

    /// GET /api/auth/me — `decide("/api/x", "GET", 손님, 쿠키, None)`(Host · Origin 없이).
    fn me(&self, con: &Connection, h: &Hdrs, ip: &str) -> anyhow::Result<Out> {
        let user = match decide(con, "/api/x", "GET", ip, h.cookie.as_deref(), None, None)? {
            Verdict::Pass(w) => w.json(),
            Verdict::Deny(403, Some(u)) if u.must_change => Value::Object(u.row),
            Verdict::Deny(..) => Value::Null,
        };
        let open = !account::any_user(con)?;
        let roles: serde_json::Map<String, Value> = ROLES
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).into()))
            .collect();
        Ok(ok(
            &json!({"open": open, "user": user, "roles": roles, "siguns": SIGUNS, "signup": !open}),
        ))
    }
}

#[cfg(test)]
mod tests;
