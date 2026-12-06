//! 기상청 API 호출 한 곳 — 파이썬 판 app/kma.py(fetch_resp · fetch_text · raw_key · parse_rows · num).
//!
//! 오류 글은 파이썬 판(httpx 0.29)이 `collect_log.detail` 에 남기는 글과 같게 만든다:
//! `"{path} 실패: {마지막 오류}"` — 상태 코드 오류는 httpx `raise_for_status` 글, 시간 초과는 빈 글,
//! 연결 거부는 `All connection attempts failed`, 응답 없이 끊김은 `Server disconnected without sending a response.`,
//! 본문 도중 끊김은 `peer closed connection without sending complete message body (…)`. 키는 `***` 로 가린다.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use chrono::{Local, NaiveDate};
use reqwest::{StatusCode, header::CONTENT_TYPE, redirect};

use crate::{guard::Config, py, store::Store, text};

/// HTTP 200 인데 본문이 오류인 경우의 표지
const ERROR_MARKS: [&str; 5] = [
    "활용신청이 필요한",
    "인증키",
    "SERVICE_KEY",
    "등록되지 않은",
    "ERROR CODE",
];

/// 받은 그대로 30시간 두는 경로(보고서 서버가 /api/kma/raw 로 가져간다)
const RAW_PATHS: [&str; 3] = [
    "/api/typ01/cgi-bin/url/nph-aws2_min",
    "/api/typ01/cgi-bin/url/nph-dfs_vsrt_grd",
    "/api/typ01/url/sfc_aws_day.php",
];

const HTTP_RETRY: usize = 1;

/// 조회 실패 — '자료 없음'과 절대 같이 다루지 않는다.
#[derive(Debug, Clone, PartialEq)]
pub struct KmaError(pub String);

impl std::fmt::Display for KmaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for KmaError {}

pub type Params<'a> = [(&'a str, String)];

pub struct Kma {
    http: reqwest::Client,
    base: String,
    key: String,
    /// 쿼리에 실린 꼴의 키(httpx 인코딩) — 오류 글에서 이것도 가린다
    key_enc: String,
    meter: Arc<Meter>,
    /// 이 클라이언트가 끝낸 fetch 수 — 성공 · 실패 · 멈춤으로 못 보냄. 나란히 시험 고리가 한 번 돈 결과를 본다.
    fetch_ok: AtomicU64,
    fetch_fail: AtomicU64,
    fetch_refused: AtomicU64,
}

/// 한 번 돈 동안 끝난 fetch 수(재시도는 하나로 센다)
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FetchStats {
    pub ok: u64,
    /// 보냈는데 실패(재시도까지)
    pub fail: u64,
    /// Meter 가 막아 (재시도 포함) 보내지 못하고 끝난 것 — 멈춤으로 끊긴 수집의 표지
    pub refused: u64,
}

/// 요청 세기 · 멈춤 — 나란히 시험(trial.rs)의 안전 장치. 한 번 돌고 끝나는 CLI 는 `Meter::off()`(세기만, 막지 않음).
///
/// - `admit` — 요청 하나를 보내기 **전에**. 멈췄거나 하루 한도에 닿았으면 보내지 않는다.
/// - `trip` — 인증 · 한도 꼴 응답을 봤다. `halt_on_trip` 이면 그 뒤로 아무것도 보내지 않는다(이유는 처음 것만 남긴다).
#[derive(Debug, Default)]
pub struct Meter {
    halt_on_trip: bool,
    /// 하루(이 컴퓨터 시계의 날짜) 요청 한도 — 재시도도 하나씩 센다
    cap: Option<u64>,
    day: Mutex<Option<(NaiveDate, u64)>>,
    total: AtomicU64,
    halted: AtomicBool,
    reason: Mutex<Option<String>>,
}

impl Meter {
    /// 세기만 한다 — 파이썬 판과 같은 동작(CLI · 차분 시험)
    pub fn off() -> Self {
        Self::default()
    }

    /// 나란히 시험 — 인증 · 한도 꼴 응답이면 멈추고, 하루 `cap` 번 넘게 보내지 않는다. `today` 는 오늘 이미 보낸 수(앞 실행).
    pub fn guarded(cap: u64, today: u64) -> Self {
        Self {
            halt_on_trip: true,
            cap: Some(cap),
            day: Mutex::new(Some((Local::now().date_naive(), today))),
            ..Self::default()
        }
    }

    /// 요청 하나 보내도 되나 — 되면 센다.
    pub fn admit(&self) -> Result<(), String> {
        self.admit_on(Local::now().date_naive())
    }

    fn admit_on(&self, date: NaiveDate) -> Result<(), String> {
        if self.halted.load(Ordering::SeqCst) {
            return Err(self.why());
        }
        let mut day = self.day.lock().unwrap_or_else(|p| p.into_inner());
        let n = match &mut *day {
            Some((d, n)) if *d == date => n,
            slot => &mut slot.insert((date, 0)).1,
        };
        if let Some(cap) = self.cap
            && *n >= cap
        {
            drop(day);
            self.halt(format!("하루 요청 한도({cap}회)에 닿았다"));
            return Err(self.why());
        }
        *n += 1;
        self.total.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// 인증 · 한도 꼴 응답을 봤다
    pub fn trip(&self, why: String) {
        if self.halt_on_trip {
            self.halt(why);
        } else {
            self.reason
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_or_insert(why);
        }
    }

    /// 더 보내지 않는다(이유는 처음 것만)
    pub fn halt(&self, why: String) {
        self.reason
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_or_insert(why);
        self.halted.store(true, Ordering::SeqCst);
    }

    pub fn halted(&self) -> bool {
        self.halted.load(Ordering::SeqCst)
    }

    /// 멈춘(또는 trip 한) 이유
    pub fn reason(&self) -> Option<String> {
        self.reason
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn why(&self) -> String {
        format!(
            "gn-collect 멈춤 — 보내지 않았다: {}",
            self.reason().unwrap_or_default()
        )
    }

    /// (날짜, 그날 보낸 수)
    pub fn today(&self) -> Option<(NaiveDate, u64)> {
        *self.day.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn total(&self) -> u64 {
        self.total.load(Ordering::SeqCst)
    }
}

/// 인증 · 한도 꼴인가 — 상태 코드 401 · 403 · 429, 또는 본문(앞 400바이트)에 파이썬 판 오류 표지 · 한도 낱말.
/// 한도 낱말(`초과` 등)은 자료 글에도 나올 수 있어 **짧은 본문(1KB 미만)**이거나 상태 코드가 실패일 때만 본다.
/// 잘못 걸리면 시험이 일찍 멈출 뿐이다(안전한 쪽).
pub fn stop_worthy(status: u16, head: &str, short: bool) -> Option<String> {
    const QUOTA: [&str; 7] = [
        "초과", "한도", "quota", "exceed", "limit", "too many", "throttl",
    ];
    if matches!(status, 401 | 403 | 429) {
        return Some(format!("HTTP {status} — 인증 · 권한 · 한도 꼴"));
    }
    if let Some(m) = ERROR_MARKS.iter().find(|m| head.contains(*m)) {
        return Some(format!("응답 본문에 오류 표지 '{m}'"));
    }
    let low = head.to_lowercase();
    if (short || !(200..300).contains(&status))
        && let Some(m) = QUOTA.iter().find(|m| low.contains(*m))
    {
        return Some(format!("응답 본문에 한도 꼴 낱말 '{m}' (HTTP {status})"));
    }
    None
}

/// 응답 하나 — (content-type, 본문)
pub struct Resp {
    pub ctype: String,
    pub body: Vec<u8>,
}

impl Kma {
    pub fn new(cfg: &Config) -> anyhow::Result<Self> {
        Self::with_meter(cfg, Arc::new(Meter::off()))
    }

    pub fn with_meter(cfg: &Config, meter: Arc<Meter>) -> anyhow::Result<Self> {
        let t = Duration::from_secs_f64(cfg.timeout);
        let allow = Config {
            state: cfg.state.clone(),
            kma_base: String::new(),
            kma_key: String::new(),
            timeout: cfg.timeout,
            live: cfg.live,
            verify_tls: cfg.verify_tls,
        };
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(t)
            .read_timeout(t)
            // 파이썬 판 verify=VERIFY_SSL(기본 끔 — config.DISABLE_SSL_VERIFICATION). guard.rs 머리말
            .danger_accept_invalid_certs(!cfg.verify_tls)
            // 따라가되 허용 주소끼리만(loopback, live 면 진짜 기상청 https) — 바깥으로 나가는 길을 남기지 않는다(httpx 는 20번까지)
            .redirect(redirect::Policy::custom(move |a| {
                if a.previous().len() >= 20 {
                    a.error("Exceeded maximum allowed redirects.")
                } else if allow.allowed_url(a.url()) {
                    a.follow()
                } else {
                    a.stop()
                }
            }))
            .build()?;
        Ok(Self {
            http,
            base: cfg.kma_base.clone(),
            key: cfg.kma_key.clone(),
            key_enc: encode(&[("k", cfg.kma_key.clone())])[2..].to_string(),
            meter,
            fetch_ok: AtomicU64::new(0),
            fetch_fail: AtomicU64::new(0),
            fetch_refused: AtomicU64::new(0),
        })
    }

    /// 지난번 부른 뒤 끝난 fetch 수를 꺼내고 0 으로
    pub fn take_stats(&self) -> FetchStats {
        FetchStats {
            ok: self.fetch_ok.swap(0, Ordering::SeqCst),
            fail: self.fetch_fail.swap(0, Ordering::SeqCst),
            refused: self.fetch_refused.swap(0, Ordering::SeqCst),
        }
    }

    /// 키(두 꼴 모두)를 `***` 로
    fn mask(&self, s: &str) -> String {
        let s = s.replace(&self.key, "***");
        if self.key_enc != self.key && !self.key_enc.is_empty() {
            s.replace(&self.key_enc, "***")
        } else {
            s
        }
    }

    /// kma.fetch_text — 실패는 KmaError, 빈 글을 돌려주지 않는다.
    pub async fn fetch_text(
        &self,
        st: &Store,
        path: &str,
        params: &Params<'_>,
        utf8: bool,
    ) -> Result<String, KmaError> {
        let r = self.fetch(st, path, params).await?;
        Ok(if utf8 {
            text::utf8(&r.body)
        } else {
            text::euc_kr(&r.body)
        })
    }

    /// kma.fetch_resp — 검사 · 재시도(1번, 사이 0.8초) · 원문 보관.
    pub async fn fetch(
        &self,
        st: &Store,
        path: &str,
        params: &Params<'_>,
    ) -> Result<Resp, KmaError> {
        let mut q: Vec<(&str, String)> = params.to_vec();
        q.push(("authKey", self.key.clone()));
        let url = format!("{}{}?{}", self.base, path, encode(&q));
        let mut last = String::new();
        let mut refused = false;
        for attempt in 0..=HTTP_RETRY {
            if let Err(why) = self.meter.admit() {
                last = why;
                refused = true;
                break;
            }
            match self.once(path, &url).await {
                Ok(r) => {
                    if RAW_PATHS.contains(&path) && has_rows(&r.body) {
                        // 보관 실패는 수집을 막지 않는다
                        let _ = st.put_kma_raw(&raw_key(path, params), &r.ctype, &r.body);
                    }
                    self.fetch_ok.fetch_add(1, Ordering::SeqCst);
                    return Ok(r);
                }
                Err(e) => last = e,
            }
            if attempt < HTTP_RETRY {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
        }
        if refused {
            self.fetch_refused.fetch_add(1, Ordering::SeqCst);
        } else {
            self.fetch_fail.fetch_add(1, Ordering::SeqCst);
        }
        Err(KmaError(format!("{path} 실패: {}", self.mask(&last))))
    }

    /// 한 번 — 오류는 파이썬 판 `str(예외)` 글
    async fn once(&self, path: &str, url: &str) -> Result<Resp, String> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| send_error(&e))?;
        let status = resp.status();
        let final_url = resp.url().to_string();
        let ctype = header_text(&resp);
        // httpx 는 본문을 다 읽은 뒤 raise_for_status 한다 — 본문 도중 끊김이 상태 코드 오류보다 먼저다
        let expected = resp.content_length();
        let mut resp = resp;
        let mut body = Vec::new();
        loop {
            match resp.chunk().await {
                Ok(Some(c)) => body.extend_from_slice(&c),
                Ok(None) => break,
                Err(e) if e.is_timeout() => return Err(String::new()),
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
        if !ctype.starts_with("image") || !status.is_success() {
            // 나란히 시험의 멈춤 신호 — 파이썬 판과 같은 결과는 그대로 두고, 본 것을 Meter 에 알린다
            let head = text::euc_kr(&body[..body.len().min(400)]);
            let short_non_data = body.len() < 1024;
            if let Some(why) = stop_worthy(status.as_u16(), &head, short_non_data) {
                self.meter.trip(format!("{path}: {}", self.mask(&why)));
            }
        }
        if !status.is_success() {
            return Err(status_error(status, &final_url));
        }
        if !ctype.starts_with("image") {
            let head = text::euc_kr(&body[..body.len().min(400)]);
            if ERROR_MARKS.iter().any(|m| head.contains(m)) {
                return Err(format!(
                    "응답 본문이 오류다: {}",
                    py::head(py::strip(&head), 120)
                ));
            }
        }
        if body.is_empty() {
            return Err("빈 응답".into());
        }
        Ok(Resp { ctype, body })
    }
}

/// httpx 가 쿼리를 쓰는 꼴 — 영숫자와 `-._~` 만 그대로, 빈칸은 `+`, 나머지는 %XX(UTF-8).
pub fn encode(q: &[(&str, String)]) -> String {
    fn one(s: &str, out: &mut String) {
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    out.push(b as char)
                }
                b' ' => out.push('+'),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
    }
    let mut out = String::new();
    for (i, (k, v)) in q.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        one(k, &mut out);
        out.push('=');
        one(v, &mut out);
    }
    out
}

/// 여러 Content-Type 머리는 ", " 로 잇는다(httpx Headers.get)
fn header_text(resp: &reqwest::Response) -> String {
    resp.headers()
        .get_all(CONTENT_TYPE)
        .iter()
        .map(|v| v.as_bytes().iter().map(|&b| b as char).collect::<String>())
        .collect::<Vec<_>>()
        .join(", ")
}

fn send_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return String::new(); // httpx ConnectTimeout · ReadTimeout 의 글은 비어 있다
    }
    if e.is_redirect() {
        return "Exceeded maximum allowed redirects.".into();
    }
    let chain = {
        let mut s = String::new();
        let mut cur: Option<&dyn std::error::Error> = Some(e);
        while let Some(c) = cur {
            s.push_str(&c.to_string());
            s.push('|');
            cur = c.source();
        }
        s
    };
    if e.is_connect() {
        return "All connection attempts failed".into();
    }
    if chain.contains("connection closed before message completed") {
        return "Server disconnected without sending a response.".into();
    }
    // 그 밖은 파이썬 판과 글이 다를 수 있다(COLLECTORS.md '모르는 것')
    chain.trim_end_matches('|').to_string()
}

/// httpx `Response.raise_for_status()` 의 글
fn status_error(status: StatusCode, url: &str) -> String {
    let code = status.as_u16();
    let kind = match code / 100 {
        1 => "Informational response",
        3 => "Redirect response",
        4 => "Client error",
        5 => "Server error",
        _ => "Invalid status code",
    };
    format!(
        "{kind} '{code} {}' for url '{url}'\nFor more information check: https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/{code}",
        reason(code)
    )
}

/// httpx.codes.get_reason_phrase(0.29) — http 크레이트의 글과 몇 개 다르다(413 · 414 · 416 · 418 · 422)
fn reason(code: u16) -> &'static str {
    match code {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Request Entity Too Large",
        414 => "Request-URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Requested Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "",
    }
}

/// kma.raw_key — 경로 + 인자(authKey · disp=0 · help=0 빼고 이름순)
pub fn raw_key(path: &str, params: &Params<'_>) -> String {
    let mut q: Vec<(String, String)> = params
        .iter()
        .filter(|(k, v)| {
            !k.eq_ignore_ascii_case("authkey") && !(matches!(*k, "disp" | "help") && v == "0")
        })
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    q.sort();
    let body: Vec<String> = q.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{path}?{}", body.join("&"))
}

/// kma._has_rows — 앞 40줄에 '#' 아닌, 숫자 든 줄이 있나
fn has_rows(body: &[u8]) -> bool {
    py::bsplitlines(body)
        .into_iter()
        .take(40)
        .any(|ln| !ln.is_empty() && ln[0] != b'#' && ln.iter().any(u8::is_ascii_digit))
}

/// kma.parse_rows — '#' 줄 · 빈 줄을 걷고 공백으로 나눈다.
pub fn parse_rows(text: &str) -> Vec<Vec<&str>> {
    py::splitlines(text)
        .into_iter()
        .map(py::strip)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(py::split_ws)
        .collect()
}

/// kma.num — 기상청 결측은 음수(-9 이하)
pub fn num(v: &str) -> Option<f64> {
    py::float(v).filter(|f| py::above(*f, -9.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_like_httpx() {
        // 파이썬 httpx.Request(params=…) 로 잰 글
        let ascii: String = (32u8..127).map(char::from).collect();
        assert_eq!(
            encode(&[("k", ascii), ("e", String::new()), ("n", "5".into())]),
            "k=+%21%22%23%24%25%26%27%28%29%2A%2B%2C-.%2F0123456789%3A%3B%3C%3D%3E%3F%40ABCDEFGHIJKLMNOPQRSTUVWXYZ%5B%5C%5D%5E_%60abcdefghijklmnopqrstuvwxyz%7B%7C%7D~&e=&n=5"
        );
        assert_eq!(encode(&[("x y", "a b/ä".into())]), "x+y=a+b%2F%C3%A4");
    }

    #[test]
    fn raw_key_like_python() {
        let p = [
            ("tm2", "202612031400".to_string()),
            ("stn", "0".into()),
            ("disp", "0".into()),
            ("help", "1".into()),
            ("AUTHKEY", "x".into()),
        ];
        assert_eq!(raw_key("/a", &p), "/a?help=1&stn=0&tm2=202612031400");
    }

    #[test]
    fn status_text_like_httpx() {
        assert_eq!(
            status_error(StatusCode::from_u16(399).expect("399"), "http://h/p?a=1"),
            "Redirect response '399 ' for url 'http://h/p?a=1'\nFor more information check: https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/399"
        );
    }

    #[test]
    fn meter_caps_and_halts() {
        let d = |n| NaiveDate::from_ymd_opt(2026, 12, n).expect("날짜");
        let m = Meter {
            cap: Some(3),
            halt_on_trip: true,
            day: Mutex::new(Some((d(4), 1))),
            ..Meter::default()
        };
        assert!(m.admit_on(d(4)).is_ok());
        assert!(m.admit_on(d(4)).is_ok());
        let e = m.admit_on(d(4)).expect_err("한도");
        assert!(e.contains("하루 요청 한도(3회)"), "{e}");
        assert!(m.halted());
        // 멈춘 뒤에는 날이 바뀌어도 보내지 않는다(다시 켜는 것은 사람이)
        assert!(m.admit_on(d(5)).is_err());
        assert_eq!(m.total(), 2);

        // 날이 바뀌면 다시 센다
        let m = Meter {
            cap: Some(1),
            halt_on_trip: true,
            day: Mutex::new(Some((d(4), 1))),
            ..Meter::default()
        };
        assert!(m.admit_on(d(5)).is_ok());
        assert_eq!(m.today(), Some((d(5), 1)));

        // trip — 나란히 시험은 멈추고, CLI(off)는 적기만 한다(파이썬 판처럼 계속 부른다)
        let g = Meter::guarded(100, 0);
        g.trip("HTTP 401".into());
        g.trip("두 번째".into());
        assert!(g.admit().is_err());
        assert_eq!(g.reason().as_deref(), Some("HTTP 401"));
        let off = Meter::off();
        off.trip("HTTP 401".into());
        assert!(off.admit().is_ok() && off.admit().is_ok());
        assert!(!off.halted());
    }

    #[test]
    fn what_stops_the_trial() {
        for (st, head, short, want) in [
            (401, "", false, true),
            (403, "", false, true),
            (429, "", false, true),
            (500, "", false, false),
            (404, "not found", false, false),
            (200, "인증키가 유효하지 않습니다", false, true),
            (200, "활용신청이 필요한 API", false, true),
            (200, "SERVICE_KEY_IS_NOT_REGISTERED", false, true),
            (200, "일일 호출 한도를 초과했습니다", true, true),
            (200, "Request LIMIT exceeded", true, true),
            (503, "quota exceeded", false, true),
            (
                200,
                "#START7777\n# 지점 1시간 강수 초과 표시\n 202612041000 155 1.0",
                false,
                false,
            ),
            (200, "#START7777\n 202612041000 155 1.0", true, false),
        ] {
            assert_eq!(
                stop_worthy(st, head, short).is_some(),
                want,
                "{st} {head:?}"
            );
        }
    }

    #[test]
    fn rows_and_numbers() {
        assert!(has_rows(b"# head\n\n 2026 1 2\n"));
        assert!(!has_rows(b"#1\n#2\nabc\n"));
        assert_eq!(
            parse_rows("# x\n a  b \n\n#c\nd"),
            vec![vec!["a", "b"], vec!["d"]]
        );
        assert_eq!(num("-9"), None);
        assert_eq!(num("-8.9"), Some(-8.9));
        assert_eq!(num("x"), None);
        assert!(
            num("nan").is_some_and(f64::is_nan),
            "파이썬도 nan 을 결측으로 거르지 않는다"
        );
    }
}
