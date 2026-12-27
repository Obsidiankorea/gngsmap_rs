//! 기상청 API 호출 한 곳 — 파이썬 판 app/kma.py(fetch_resp · fetch_text · raw_key · parse_rows · num).
//!
//! 오류 글은 파이썬 판(httpx 0.29)이 `collect_log.detail` 에 남기는 글과 같게 만든다:
//! `"{path} 실패: {마지막 오류}"` — 상태 코드 오류는 httpx `raise_for_status` 글,
//! 연결 거부는 `All connection attempts failed`, 응답 없이 끊김은 `Server disconnected without sending a response.`,
//! 본문 도중 끊김은 `peer closed connection without sending complete message body (…)`. 키는 `***` 로 가린다.
//!
//! 파이썬 판과 **일부러 다른 둘**(사용자 2026-12-27 — 기상청이 막았는데 기록에 403 이라는 번호, 또는 빈칸만 남아 까닭을 몰랐다):
//! 상태 코드 오류는 기상청이 보낸 글을 앞에 적고([`refused`]), 시간 초과는 빈 글 대신 어디서 멈췄는지 적는다([`timed_out`]).
//! 하나 더: 권한 · 한도로 **거부당하면 바로 다시 묻지 않고**, 잇달아 거부당한 자료는 쉰다([`Rests`]).
//! 기상청에 **닿지도 못하는** 동안은 자료를 가리지 않고 1분에 한 번만 묻는다([`Reach`]).

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::{FixedOffset, Local, NaiveDate, Utc};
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

/// 한 번 묻기의 실패 — `denied` 는 기상청이 권한 · 한도로 거부한 것([`denied`]). 다시 물어도 같다.
/// `unreached` 는 연결조차 안 된 것(시간 초과 · 거절) — 답이 늦은 것은 아니다
#[derive(Debug, Clone, PartialEq)]
pub struct Fault {
    pub text: String,
    pub denied: bool,
    pub unreached: bool,
}

impl<T: Into<String>> From<T> for Fault {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            denied: false,
            unreached: false,
        }
    }
}

/// 권한 · 한도로 거부한 상태 코드인가
pub fn denied(status: u16) -> bool {
    matches!(status, 401 | 403 | 429)
}

/// HTTP 200 으로 온 거부 글인가 — 오류 표지 가운데 인증 · 활용신청 쪽(`ERROR CODE` 는 인자가 틀려도 온다)
pub fn denied_text(head: &str) -> bool {
    ERROR_MARKS[..4].iter().any(|m| head.contains(m))
}

/// 거부가 이어질 때 쉬는 사이(분) — 두 번째 거부부터
const REST_MIN: [u64; 5] = [1, 2, 4, 8, 15];

/// 잇달아 거부당한 자료는 쉬었다 묻는다 — 두 번째 거부부터 1 · 2 · 4 · 8 · 15분(그 뒤로 15분마다), 한 번이라도 받으면 처음부터.
/// 2026-12-27 자정에 기상청이 모두 403 으로 답한 한 시간 동안 2천 번 넘게 다시 물었고, 그 뒤 연결까지 막혔다.
/// 경로마다 따로 센다 — 활용신청을 안 한 자료 하나가 거부당해도 나머지는 받아야 한다.
/// 시간 초과 · 서버 오류(5xx)는 세지 않는다.
#[derive(Debug, Default)]
pub struct Rests(Mutex<HashMap<String, Rest>>);

#[derive(Debug)]
struct Rest {
    times: usize,
    until: Instant,
    why: String,
}

impl Rests {
    fn map(&self) -> MutexGuard<'_, HashMap<String, Rest>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 쉬는 중이면 그 까닭 — 묻지 않는다
    pub fn resting(&self, path: &str) -> Option<String> {
        self.resting_at(path, Instant::now())
    }

    fn resting_at(&self, path: &str, now: Instant) -> Option<String> {
        let m = self.map();
        let r = m.get(path).filter(|r| r.until > now)?;
        Some(format!(
            "거부가 이어져 {}까지 묻지 않는다 — {}",
            hhmm(r.until - now),
            r.why
        ))
    }

    /// 거부당했다 — `why` 는 키를 가린 글
    pub fn denied(&self, path: &str, why: &str) {
        self.denied_at(path, why, Instant::now());
    }

    fn denied_at(&self, path: &str, why: &str, now: Instant) {
        let mut m = self.map();
        let r = m.entry(path.to_owned()).or_insert_with(|| Rest {
            times: 0,
            until: now,
            why: String::new(),
        });
        if r.until > now {
            return; // 쉬기 전에 같이 나간 것 — 더 늘리지 않는다
        }
        r.times += 1;
        r.why = why.split(" for url ").next().unwrap_or(why).to_owned();
        if let Some(i) = r.times.checked_sub(2) {
            // 매분 도는 수집이 한 바퀴를 더 거르지 않게 10초 모자라게
            r.until = now + Duration::from_secs(REST_MIN[i.min(REST_MIN.len() - 1)] * 60 - 10);
        }
    }

    /// 받았다 — 처음부터
    pub fn ok(&self, path: &str) {
        self.map().remove(path);
    }
}

/// 이만큼 뒤의 시각 `HH:MM`(한국)
fn hhmm(after: Duration) -> String {
    (Utc::now() + after)
        .with_timezone(&FixedOffset::east_opt(9 * 3600).expect("+9"))
        .format("%H:%M")
        .to_string()
}

/// 지금 특보 — 닿지 않는 동안에도 1분에 한 번은 이것으로 살핀다([`Reach`])
const ALERT_NOW: &str = "/api/typ01/url/wrn_now_data.php";
/// 연결조차 안 된 것이 이만큼 이어지면 닿지 않는 것으로 본다
const DOWN_AFTER: usize = 3;
/// 닿지 않는 동안 묻지 않는 사이 — 매분 도는 수집이 한 바퀴를 더 거르지 않게 1분에서 10초 모자라게
const DOWN_REST: Duration = Duration::from_secs(50);

/// 기상청에 닿지 않는 동안은 매달리지 않는다 — 연결조차 안 된 것이 이어 세 번이면 1분 동안 묻지 않고 바로 실패로 답하고,
/// 1분마다 **하나만** 내보내 살핀다. 답이 무엇이든 오면(거부 · 5xx · 늦음도) 바로 푼다.
/// 특보는 제 자리가 따로 있어 다른 자료에 밀리지 않고 1분마다 한 번은 묻는다.
/// 2026-12-26 저녁 기상청이 연결을 받지 않는 동안 요청마다 27초씩 두 번 매달려, 특보가 1분마다 돌지 못하고 보고서 하나에 14분이 걸렸다.
#[derive(Debug, Default)]
pub struct Reach {
    down: Mutex<Down>,
    /// 더 묻지 않기로 했다 — 그 까닭([`Reach::close`])
    closed: OnceLock<String>,
}

#[derive(Debug, Default)]
struct Down {
    /// 이어서 닿지 못한 수
    times: usize,
    /// 이때까지 묻지 않는다 — 특보 · 그 밖
    alert: Option<Instant>,
    other: Option<Instant>,
    why: String,
}

impl Reach {
    fn down(&self) -> MutexGuard<'_, Down> {
        self.down.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 이 주소에는 더 묻지 않는다 — 되돌릴 수 없다(답이 와도 풀리지 않는다, 다시 묻는 것은 프로그램을 새로 띄울 때만)
    pub fn close(&self, why: &str) {
        let _ = self.closed.set(why.to_owned());
    }

    /// 더 묻지 않기로 했으면 그 까닭
    pub fn closed(&self) -> Option<&str> {
        self.closed.get().map(String::as_str)
    }

    /// 물어도 되나 — 안 되면 그 까닭. 살필 차례면 그 자리를 잡는다(같이 온 나머지는 바로 실패)
    pub fn ask(&self, path: &str) -> Result<(), String> {
        self.ask_at(path, Instant::now())
    }

    fn ask_at(&self, path: &str, now: Instant) -> Result<(), String> {
        if let Some(why) = self.closed() {
            return Err(why.to_owned());
        }
        let mut d = self.down();
        if d.times < DOWN_AFTER {
            return Ok(());
        }
        let slot = if path == ALERT_NOW {
            &mut d.alert
        } else {
            &mut d.other
        };
        match *slot {
            Some(t) if t > now => Err(format!(
                "기상청에 닿지 않아 {}까지 묻지 않는다 — {}",
                hhmm(t - now),
                d.why
            )),
            _ => {
                *slot = Some(now + DOWN_REST);
                Ok(())
            }
        }
    }

    /// 연결조차 안 됐다
    pub fn missed(&self, why: &str) {
        self.missed_at(why, Instant::now());
    }

    fn missed_at(&self, why: &str, now: Instant) {
        let mut d = self.down();
        d.times += 1;
        why.clone_into(&mut d.why);
        if d.times == DOWN_AFTER {
            d.alert = Some(now + DOWN_REST);
        }
        if d.times >= DOWN_AFTER {
            d.other = Some(now + DOWN_REST);
        }
    }

    /// 답이 왔다(거부 · 오류라도) — 닿는다
    pub fn reached(&self) {
        *self.down() = Down::default();
    }
}

/// 같은 기상청 주소를 묻는 곳(수집기 · `/api/kma/pass`)이 나눠 쓴다 — 한쪽이 안 것을 다른 쪽이 다시 매달려 알아내지 않게
pub fn reach(base: &str) -> Arc<Reach> {
    static ALL: Mutex<BTreeMap<String, Arc<Reach>>> = Mutex::new(BTreeMap::new());
    ALL.lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(base.trim_end_matches('/').to_owned())
        .or_default()
        .clone()
}

pub struct Kma {
    http: reqwest::Client,
    base: String,
    key: String,
    /// 쿼리에 실린 꼴의 키(httpx 인코딩) — 오류 글에서 이것도 가린다
    key_enc: String,
    meter: Arc<Meter>,
    rests: Rests,
    reach: Arc<Reach>,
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
    if denied(status) {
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
            .connect_timeout(connect_limit(t))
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
            rests: Rests::default(),
            reach: reach(&cfg.kma_base),
            fetch_ok: AtomicU64::new(0),
            fetch_fail: AtomicU64::new(0),
            fetch_refused: AtomicU64::new(0),
        })
    }

    /// 더 묻지 않기로 했으면 그 까닭([`Reach::close`])
    pub fn closed(&self) -> Option<&str> {
        self.reach.closed()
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

    /// kma.fetch_resp — 검사 · 재시도(1번, 사이 0.8초) · 원문 보관. 거부당하면 재시도하지 않고, 이어지면 쉰다([`Rests`]).
    /// 닿지도 못하는 동안은 1분에 한 번만 묻는다([`Reach`]).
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
            if let Some(why) = self.rests.resting(path) {
                last = why;
                break;
            }
            if let Err(why) = self.reach.ask(path) {
                if last.is_empty() {
                    last = why; // 방금 물어본 것이면 그 까닭을 그대로 남긴다
                }
                break;
            }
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
                    self.rests.ok(path);
                    self.reach.reached();
                    self.fetch_ok.fetch_add(1, Ordering::SeqCst);
                    return Ok(r);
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
    async fn once(&self, path: &str, url: &str) -> Result<Resp, Fault> {
        let resp = self.http.get(url).send().await.map_err(|e| Fault {
            unreached: e.is_connect(),
            ..send_error(&e).into()
        })?;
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
        if !ctype.starts_with("image") || !status.is_success() {
            // 나란히 시험의 멈춤 신호 — 파이썬 판과 같은 결과는 그대로 두고, 본 것을 Meter 에 알린다
            let head = text::euc_kr(&body[..body.len().min(400)]);
            let short_non_data = body.len() < 1024;
            if let Some(why) = stop_worthy(status.as_u16(), &head, short_non_data) {
                self.meter.trip(format!("{path}: {}", self.mask(&why)));
            }
        }
        if !status.is_success() {
            let err = status_error(status, &final_url);
            return Err(Fault {
                text: refused(&body, |t| self.mask(t), err),
                denied: denied(status.as_u16()),
                unreached: false,
            });
        }
        if !ctype.starts_with("image") {
            let head = text::euc_kr(&body[..body.len().min(400)]);
            if ERROR_MARKS.iter().any(|m| head.contains(m)) {
                return Err(Fault {
                    text: format!("응답 본문이 오류다: {}", py::head(py::strip(&head), 120)),
                    denied: denied_text(&head),
                    unreached: false,
                });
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
        return timed_out(e);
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

/// 연결에 쓰는 시간 제한 — 답을 기다리는 제한 `t` 보다 조금 짧게. reqwest 의 read_timeout 은 요청을 시작할 때부터 재서,
/// 둘이 같으면 그것이 먼저 걸려 연결도 못 한 것이 '답이 없다'로 보인다([`timed_out`])
pub fn connect_limit(t: Duration) -> Duration {
    t.mul_f64(0.9)
}

/// 시간 초과(httpx 는 빈 글) — 닿지도 못한 것과, 닿았는데 답이 없는 것을 나눈다. 연결 제한은 [`connect_limit`] 이어야 한다
pub fn timed_out(e: &reqwest::Error) -> String {
    if e.is_connect() {
        "연결 시간 초과 — 기상청 서버에 닿지 못했다".into()
    } else {
        "응답 시간 초과 — 연결은 됐는데 기상청이 답을 보내지 않았다".into()
    }
}

/// 본문을 받다가 시간 초과
pub fn stalled(got: usize) -> String {
    format!("응답 시간 초과 — 받다가 멈췄다({got}바이트까지)")
}

/// 거부 답에서 읽는 앞부분(바이트) · 기록에 남기는 길이(글자)
const ANSWER_BYTES: usize = 4096;
const ANSWER_MAX: usize = 160;

/// 상태 코드 오류 글 앞에 기상청이 보낸 글을 적는다 — `기상청 답: … — Client error '403 Forbidden' for url …`.
/// 기록(`collect_log.detail`)은 300자에서 잘려 까닭이 앞이어야 남는다. 본문이 비었으면 `err` 그대로.
pub fn refused(body: &[u8], mask: impl Fn(&str) -> String, err: String) -> String {
    let said = answer(body, mask);
    if said.is_empty() {
        err
    } else {
        format!("기상청 답: {said} — {err}")
    }
}

/// 거부 답 본문을 한 줄로. JSON(utf-8) · 글(euc-kr) · 방화벽 안내(HTML)가 섞여 온다.
///
/// 이 글은 DB · 로그 · 화면 · 보고서 앱까지 나간다 — 요청 주소를 되돌려 주는 답이 있으므로 키부터 가리고(자르기 **전에** —
/// 반쯤 잘린 키가 남지 않게), 태그는 걷고, HTML 에 쓰이는 글자는 남기지 않는다.
fn answer(body: &[u8], mask: impl Fn(&str) -> String) -> String {
    let b = &body[..body.len().min(ANSWER_BYTES)];
    let raw = match std::str::from_utf8(b) {
        Ok(t) => t.to_owned(),
        // 끝에서 글자 하나가 잘린 것뿐이면 utf-8 이 맞다
        Err(e) if e.error_len().is_none() => {
            String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned()
        }
        Err(_) => text::euc_kr(b),
    };
    let t = untag(&hide_key(&mask(&raw))).replace("&nbsp;", " ");
    let t: String = t
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '`' | '\u{fffd}'))
        .map(|c| match c {
            '{' | '}' | '[' | ']' | '<' | '>' | '&' | '\\' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let line = t.split_whitespace().collect::<Vec<_>>().join(" ");
    py::strip(py::head(&line, ANSWER_MAX)).to_owned()
}

/// `authKey=값`(대소문자 · `:` · `%3D` 도)의 값을 `***` 로 — 어떤 키든, 끝이 잘려 있어도
fn hide_key(t: &str) -> String {
    const NAME: &str = "authkey";
    let low = t.to_ascii_lowercase(); // 바이트 자리는 그대로다
    let (mut out, mut at) = (String::with_capacity(t.len()), 0);
    while let Some(i) = low[at..].find(NAME) {
        let from = at + i + NAME.len();
        out.push_str(&t[at..from]);
        at = from;
        let tail = &low[from..];
        let gap = tail.len() - tail.trim_start_matches(['"', '\'', ' ']).len();
        let Some(sep) = ["=", ":", "%3d"]
            .iter()
            .find(|s| tail[gap..].starts_with(**s))
        else {
            continue; // '인증키(authKey)가 …' 같은 설명
        };
        let rest = &tail[gap + sep.len()..];
        let quote = rest.len() - rest.trim_start_matches(['"', '\'', ' ']).len();
        let val = rest[quote..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.~%+/=*".contains(c)))
            .unwrap_or(rest.len() - quote);
        out.push_str("=***");
        at = from + gap + sep.len() + quote + val;
    }
    out.push_str(&t[at..]);
    out
}

/// 태그를 걷는다(script · style 은 속까지). 닫히지 않은 태그 뒤는 버린다(앞부분만 읽어 잘린 것)
fn untag(t: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(t.len()), t);
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        out.push(' ');
        let tag = &rest[i + 1..];
        if !tag.starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c)) {
            rest = tag; // '3 < 5' — 태그가 아니다
            continue;
        }
        let low = tag.to_ascii_lowercase();
        let close = match ["script", "style"].iter().find(|n| low.starts_with(**n)) {
            Some(n) => low.find(&format!("</{n}")),
            None => Some(0),
        };
        rest = close
            .and_then(|c| low[c..].find('>').map(|g| &tag[c + g + 1..]))
            .unwrap_or("");
    }
    out.push_str(rest);
    out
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

    /// 가짜 기상청 — 붙을 때마다 `reply` 를 그대로 보내고(비었으면 아무 말 없이) 연결은 닫지 않는다
    async fn fake(reply: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", l.local_addr().expect("주소"));
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((mut s, _)) = l.accept().await {
                let _ = s.read(&mut [0u8; 4096]).await;
                let _ = s.write_all(&reply).await;
                open.push(s);
            }
        });
        base
    }

    fn http(status: &str, body: &[u8]) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    }

    async fn fails_with(name: &str, reply: Vec<u8>) -> String {
        fails_at(name, fake(reply).await).await
    }

    /// 특보 경로를 한 번 불러 본 오류 글(키는 `FAKE+KEY/1`, 시간 제한 1초)
    async fn fails_at(name: &str, base: String) -> String {
        let dir = std::env::temp_dir().join(format!("gn-kma-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("폴더");
        let st = Store::open(&dir).expect("DB");
        let kma = Kma::new(&Config {
            state: dir.clone(),
            kma_base: base.clone(),
            kma_key: "FAKE+KEY/1".into(),
            timeout: 1.0,
            live: false,
            verify_tls: false,
        })
        .expect("클라이언트");
        let e = match kma
            .fetch(
                &st,
                "/api/typ01/url/wrn_now_data.php",
                &[("tm", String::new())],
            )
            .await
        {
            Ok(_) => panic!("실패해야 한다"),
            Err(e) => e.0,
        };
        st.log_collect("alerts", false, "2026-12-27 00:00", &e)
            .expect("기록");
        let kept: String = st
            .con
            .query_row("SELECT detail FROM collect_log", [], |r| r.get(0))
            .expect("읽기");
        drop(st);
        std::fs::remove_dir_all(&dir).ok();
        kept.replace(&base, "http://h")
    }

    #[tokio::test]
    async fn 거부한_까닭이_기록_앞에_남는다() {
        let said = "{\"result\":{\"status\":403,\"message\":\"하루 호출 한도를 넘었습니다.\"}}";
        let got = fails_with("json", http("403 Forbidden", said.as_bytes())).await;
        assert!(
            got.starts_with(
                "/api/typ01/url/wrn_now_data.php 실패: 기상청 답: result: status:403,message:하루 호출 한도를 넘었습니다. — \
                 Client error '403 Forbidden' for url 'http://h/api/typ01/url/wrn_now_data.php?tm=&authKey=***'"
            ),
            "{got}"
        );
        // 물은 주소를 되돌려 주는 답 — 키는 어느 꼴로도 남지 않는다
        let echo = "<html><head><title>차단</title><script>var u='FAKE+KEY/1';</script></head><body>\
                    /x?tm=&amp;authKey=FAKE%2BKEY%2F1 요청을 <b>차단</b>했습니다</body></html>";
        let got = fails_with("echo", http("403 Forbidden", echo.as_bytes())).await;
        assert!(
            got.contains("기상청 답: 차단 /x?tm= amp;authKey=*** 요청을 차단 했습니다 — "),
            "{got}"
        );
        assert!(!got.contains("FAKE"), "{got}");
        // 본문이 없으면 전과 같다
        let got = fails_with("empty", http("500 Internal Server Error", b"")).await;
        assert!(
            got.starts_with("/api/typ01/url/wrn_now_data.php 실패: Server error '500 Internal Server Error' for url"),
            "{got}"
        );
    }

    /// 쉬는 사이 — 두 번째 거부부터 1 · 2 · 4 · 8 · 15 · 15분, 받으면 처음부터, 자료마다 따로
    #[test]
    fn 거부가_이어지면_쉰다() {
        let (r, t0) = (Rests::default(), Instant::now());
        let (a, b) = ("/api/a.php", "/api/b.php");
        let why = "기상청 답: 한도 — Client error '403 Forbidden' for url 'http://h/x'";
        r.denied_at(a, why, t0);
        assert_eq!(r.resting_at(a, t0), None, "한 번은 쉬지 않는다");
        let mut t = t0;
        for m in [1, 2, 4, 8, 15, 15] {
            r.denied_at(a, why, t);
            r.denied_at(a, why, t); // 같이 나가 있던 요청 — 더 늘지 않는다
            let end = t + Duration::from_secs(m * 60 - 10);
            let said = r
                .resting_at(a, end - Duration::from_secs(1))
                .expect("쉬는 중");
            assert!(said.starts_with("거부가 이어져 "), "{said}");
            assert!(
                said.ends_with("까지 묻지 않는다 — 기상청 답: 한도 — Client error '403 Forbidden'"),
                "{said}"
            );
            assert_eq!(r.resting_at(a, end), None, "{m}분");
            assert_eq!(r.resting_at(b, t), None, "다른 자료는 그대로");
            t = end;
        }
        r.ok(a);
        r.denied_at(a, why, t);
        assert_eq!(r.resting_at(a, t), None, "받은 뒤에는 처음부터");
    }

    /// 연결이 이어 세 번 안 되면 1분에 하나만 내보낸다 — 특보는 제 자리가 따로, 답이 오면 바로 푼다
    #[test]
    fn 닿지_않는_동안은_매달리지_않는다() {
        let (r, t0) = (Reach::default(), Instant::now());
        let s = |n: u64| t0 + Duration::from_secs(n);
        let rain = "/api/typ01/url/awsh.php";
        let why = "연결 시간 초과 — 기상청 서버에 닿지 못했다";
        for _ in 0..2 {
            assert!(r.ask_at(rain, t0).is_ok());
            r.missed_at(why, t0);
        }
        assert!(r.ask_at(rain, t0).is_ok(), "두 번까지는 지금처럼 묻는다");
        r.missed_at(why, t0);
        for path in [rain, ALERT_NOW] {
            let said = r.ask_at(path, s(1)).expect_err("바로 실패");
            assert!(said.starts_with("기상청에 닿지 않아 "), "{said}");
            assert!(
                said.ends_with(&format!("까지 묻지 않는다 — {why}")),
                "{said}"
            );
        }
        // 1분마다 하나 — 특보와 그 밖이 따로
        assert!(r.ask_at(rain, s(50)).is_ok(), "하나는 살핀다");
        assert!(r.ask_at(rain, s(50)).is_err(), "같이 온 것은 바로 실패");
        assert!(r.ask_at(ALERT_NOW, s(50)).is_ok(), "특보는 밀리지 않는다");
        r.missed_at(why, s(77));
        assert!(r.ask_at(rain, s(126)).is_err());
        assert!(
            r.ask_at(ALERT_NOW, s(110)).is_ok(),
            "다른 자료가 못 닿아도 특보는 제때 묻는다"
        );
        // 답이 하나라도 오면 모두 푼다
        r.reached();
        for path in [rain, ALERT_NOW] {
            assert!(r.ask_at(path, s(111)).is_ok());
        }
        // 이어지지 않은 실패는 세지 않는다
        for _ in 0..5 {
            r.missed_at(why, t0);
            r.missed_at(why, t0);
            r.reached();
        }
        assert!(r.ask_at(rain, t0).is_ok());
        // 그만 묻기로 하면 특보도, 나가 있던 것의 답이 늦게 와도 풀리지 않는다 — 까닭은 처음 것
        assert_eq!(r.closed(), None);
        r.close("나스가 돌아왔다");
        r.close("또");
        r.reached();
        for path in [rain, ALERT_NOW] {
            assert_eq!(r.ask_at(path, s(9999)), Err("나스가 돌아왔다".into()));
        }
    }

    #[tokio::test]
    async fn 닿지_않으면_덜_묻고_늦은_답은_세지_않는다() {
        let dir = std::env::temp_dir().join(format!("gn-kma-{}-reach", std::process::id()));
        std::fs::create_dir_all(&dir).expect("폴더");
        let st = Store::open(&dir).expect("DB");
        let conf = |base: String| Config {
            state: dir.clone(),
            kma_base: base,
            kma_key: "FAKE".into(),
            timeout: 0.3,
            live: false,
            verify_tls: false,
        };
        // 아무도 듣지 않는 포트 — 바로 거절당한다
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", l.local_addr().expect("주소"));
        drop(l);
        let kma = Kma::new(&conf(base.clone())).expect("클라이언트");
        let mut said = Vec::new();
        for _ in 0..5 {
            match kma.fetch(&st, "/api/typ01/url/awsh.php", &[]).await {
                Ok(_) => panic!("실패해야 한다"),
                Err(e) => said.push(e.0),
            }
        }
        assert!(
            !said[1].contains("묻지 않는다"),
            "세 번째까지는 실제 까닭: {}",
            said[1]
        );
        assert!(
            said[4].starts_with("/api/typ01/url/awsh.php 실패: 기상청에 닿지 않아 "),
            "{}",
            said[4]
        );
        assert_eq!(kma.meter.total(), 3, "다섯 번 불러도 세 번만 나간다");
        // 같은 주소를 묻는 다른 클라이언트도 안다
        assert!(reach(&format!("{base}/")).ask("/api/x").is_err());
        // 연결은 되는데 답이 없는 것 — 세지 않는다
        let kma = Kma::new(&conf(fake(Vec::new()).await)).expect("클라이언트");
        for _ in 0..3 {
            assert!(
                kma.fetch(&st, "/api/typ01/url/awsh.php", &[])
                    .await
                    .is_err()
            );
        }
        assert_eq!(kma.meter.total(), 6, "지금처럼 두 번씩 묻는다");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 받은 요청 수를 세는 가짜 기상청 — 앞의 `bad` 번은 403, 그 뒤는 자료
    async fn counted(bad: usize) -> (String, Arc<AtomicU64>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", l.local_addr().expect("주소"));
        let n = Arc::new(AtomicU64::new(0));
        let seen = n.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let _ = s.read(&mut [0u8; 4096]).await;
                let i = seen.fetch_add(1, Ordering::SeqCst) as usize;
                let _ = s
                    .write_all(&if i < bad {
                        http("403 Forbidden", b"limit")
                    } else {
                        http("200 OK", b"data")
                    })
                    .await;
            }
        });
        (base, n)
    }

    #[tokio::test]
    async fn 거부당하면_덜_묻는다() {
        let (base, n) = counted(usize::MAX).await;
        let dir = std::env::temp_dir().join(format!("gn-kma-{}-rest", std::process::id()));
        std::fs::create_dir_all(&dir).expect("폴더");
        let st = Store::open(&dir).expect("DB");
        let conf = |base: String| Config {
            state: dir.clone(),
            kma_base: base,
            kma_key: "FAKE".into(),
            timeout: 1.0,
            live: false,
            verify_tls: false,
        };
        let path = "/api/typ01/url/wrn_now_data.php";
        let kma = Kma::new(&conf(base)).expect("클라이언트");
        let mut said = Vec::new();
        for _ in 0..20 {
            said.push(match kma.fetch(&st, path, &[]).await {
                Ok(_) => panic!("거부여야 한다"),
                Err(e) => e.0,
            });
        }
        assert_eq!(n.load(Ordering::SeqCst), 2, "스무 번 불러도 두 번만 나간다");
        assert!(
            said[1].contains("기상청 답: limit — Client error '403"),
            "{}",
            said[1]
        );
        assert!(
            said[19].contains("까지 묻지 않는다 — 기상청 답: limit"),
            "{}",
            said[19]
        );
        assert!(!said[19].contains("http"), "{}", said[19]);
        // 다른 자료는 그대로 묻는다
        let _ = kma.fetch(&st, "/api/typ01/url/kma_snow1.php", &[]).await;
        assert_eq!(n.load(Ordering::SeqCst), 3);
        // 한 번만 거부되고 다시 되면 쉬지 않는다
        let (base, n) = counted(1).await;
        let kma = Kma::new(&conf(base)).expect("클라이언트");
        assert!(kma.fetch(&st, path, &[]).await.is_err());
        for _ in 0..3 {
            assert!(kma.fetch(&st, path, &[]).await.is_ok());
        }
        assert_eq!(n.load(Ordering::SeqCst), 4);
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 거부_글을_가린다() {
        assert!(denied(403) && denied(401) && denied(429));
        assert!(!denied(500) && !denied(404) && !denied(200));
        assert!(denied_text("활용신청이 필요한 API 입니다"));
        assert!(!denied_text("ERROR CODE : 10"));
    }

    #[tokio::test]
    async fn 시간_초과도_까닭을_적는다() {
        assert_eq!(
            fails_with("quiet", Vec::new()).await,
            "/api/typ01/url/wrn_now_data.php 실패: 응답 시간 초과 — 연결은 됐는데 기상청이 답을 보내지 않았다"
        );
        // 머리는 왔는데 본문이 멈춘 것
        let mut half = http("200 OK", b"0123456789");
        half.truncate(half.len() - 4);
        assert_eq!(
            fails_with("half", half).await,
            "/api/typ01/url/wrn_now_data.php 실패: 응답 시간 초과 — 받다가 멈췄다(6바이트까지)"
        );
    }

    /// 방화벽이 막은 꼴 — 대기열이 찬 포트에는 새 연결이 맺어지지 않는다(리눅스는 SYN 을 버린다)
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn 닿지_못하면_그렇게_적는다() {
        let s = tokio::net::TcpSocket::new_v4().expect("소켓");
        s.bind("127.0.0.1:0".parse().expect("주소")).expect("bind");
        let l = s.listen(0).expect("listen");
        let at = l.local_addr().expect("주소");
        let _held = tokio::net::TcpStream::connect(at).await.expect("첫 연결");
        assert_eq!(
            fails_at("dead", format!("http://{at}")).await,
            "/api/typ01/url/wrn_now_data.php 실패: 연결 시간 초과 — 기상청 서버에 닿지 못했다"
        );
    }

    #[test]
    fn 거부_답을_한_줄로() {
        let a = |b: &[u8]| answer(b, |t| t.replace("SECRET", "***"));
        assert_eq!(a(b""), "");
        assert_eq!(a(b" \r\n\t "), "");
        // euc-kr 글
        let (euc, _, _) = encoding_rs::EUC_KR.encode("유효한 인증키가 아닙니다.\n");
        assert_eq!(a(&euc), "유효한 인증키가 아닙니다.");
        // 태그 · script · style 은 걷고, 태그가 아닌 `<` 는 글만 남는다
        assert_eq!(
            a(b"<!DOCTYPE html><style>p{color:red}</style><SCRIPT>if(a>b){}</SCRIPT><h1>403&nbsp;Forbidden</h1>3 < 5"),
            "403 Forbidden 3 5"
        );
        assert_eq!(a(b"<img src=x onerror=alert(1)"), "", "닫히지 않은 태그");
        // 키 — 가리개가 모르는 키 · 다른 꼴 · 잘린 끝
        assert_eq!(a(b"key SECRET"), "key ***");
        for (q, want) in [
            ("/x?AUTHKEY=abc-_9&b=2", "/x?AUTHKEY=*** b=2"),
            ("/x?authKey%3Dabc%26b", "/x?authKey=***"),
            ("{\"authKey\":\"abc\",\"b\":1}", "authKey=***,b:1"),
            ("authKey=", "authKey=***"),
            (
                "인증키(authKey)가 유효하지 않습니다",
                "인증키(authKey)가 유효하지 않습니다",
            ),
        ] {
            assert_eq!(a(q.as_bytes()), want, "{q}");
        }
        // 4KB 에서 글자가 잘려도 utf-8 로 읽고, 길이는 넘지 않는다
        let long = "가".repeat(3000);
        let got = a(long.as_bytes());
        assert_eq!(got, "가".repeat(ANSWER_MAX));
        // 화면에 HTML 로 들어가도 무해하다
        let bad = a(b"&lt;script&gt; \"'`<b onclick=x>y</b>");
        assert!(!bad.contains(['<', '>', '"', '\'', '`', '&']), "{bad}");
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
