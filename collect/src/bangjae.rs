//! 스방(경남 스마트 통합 방재시스템, **내부망**) 수집 — 파이썬 판 `app/bangjae.py` · `app/collectors/bangjae_rain.py` 그대로.
//!
//! 언레이드 서버는 내부망에 닿지 않아 돌리지 않는다(12-04 결정). 보고서 PC 앱 [런처 열기]가 **행망 PC** 에서 띄운
//! 대시보드만 `GN_BANGJAE=1` 로 켠다(서버 `bangjae_loop`) — 화면은 이미 이 표를 읽는다(`/api/rain?src=bangjae` · `/api/bangjae`).
//!
//! - 주소 `GN_BANGJAE_URL`(없으면 http://112.100.10.186:8080), 계정 `GN_BANGJAE_ID` · `GN_BANGJAE_PW`(PC 앱이 제 키 파일 ·
//!   스방 프로그램 계정 파일에서 찾아 넘긴다). **계정이 없어도 부른다** — 내부망에서는 로그인 없이 오는 자리가 있다.
//! - 로그인: 빈 배열 `[]` 이 오면 로그인 신호 → POST /loginProcess {USER_ID, USER_PWD = SHA1(pw) hex} → 한 번 더.
//!   세션 쿠키 이름은 `PLATFORM3_JSESSIONID` 류(이름에 JSESSIONID 가 들어 있으면 인정).
//! - 시군 평균 + 다우지점: `dt090/list3` → `bangjae_rain`(기간 누적, 어제 00시~지금). 시각은 `as_of`.
//! - 지점별 시간강우: `dt096/list`(toTime=23) → `bangjae_hourly`(스방 시각 그대로). 00시 칸은 '일' 줄 00시로 메운다.
//!   지난 날은 그 날이 끝난 뒤에 받아 둔 것이 있으면 다시 받지 않는다.
//! - 시군 현재기온: `dt091/list1` → `bangjae_temp`(정시마다 시군 한 값, 48시간). 강수를 받은 뒤 이어서. 로그인 없이 오는 자리라 빈 답이어도
//!   로그인을 시도하지 않는다. 며칠씩 비어 올 때가 있다 — 그러면 `/api/temp` 는 기상청 값으로 답한다.
//! - 실패는 '자료 없음'으로 저장하지 않는다(collect_log 에 실패로만). 계정 · 값은 글에 내지 않는다.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{Duration as CDuration, NaiveDate, NaiveDateTime, Timelike};
use rusqlite::params;
use serde_json::Value;

use crate::store::Store;

pub const DEFAULT_BASE: &str = "http://112.100.10.186:8080";
const LAG_MINUTES: i64 = 5;
const DAYS: i64 = 2;
/// 지점 시간강우(dt096)를 며칠 거슬러 받나 — 화면 보관 깊이 168시간(7일)을 채우게 8일. 다 받은 지난 날은 다시 받지 않으니(아래) 새로 깐 행망 PC 의 첫 바퀴만 길다.
/// 스방은 날짜별로 2년 전까지 준다. 시군 평균(list3) 기간은 그대로 DAYS
const HOURLY_DAYS: i64 = 8;
const SHORT: [&str; 18] = [
    "창원", "진주", "통영", "사천", "김해", "밀양", "거제", "양산", "의령", "함안", "창녕", "고성",
    "남해", "하동", "산청", "함양", "거창", "합천",
];

pub struct Conf {
    pub base: String,
    pub cred: Option<(String, String)>,
}

impl Conf {
    /// `GN_BANGJAE=1` 일 때만
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        if get("GN_BANGJAE").as_deref() != Some("1") {
            return None;
        }
        let base = get("GN_BANGJAE_URL")
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE.into());
        let id = get("GN_BANGJAE_ID").unwrap_or_default();
        let pw = get("GN_BANGJAE_PW").unwrap_or_default();
        let cred = (!id.trim().is_empty() && !pw.is_empty()).then(|| (id.trim().to_string(), pw));
        Some(Self { base, cred })
    }
}

/// 이 프로그램이 스방을 모으나 = 내부망인가(`GN_BANGJAE=1` — PC 앱이 스방 서버에 닿을 때만 켠다). 경남 AWS 는 여기서 갈린다:
/// 내부망은 늘 쓰고 밖에서는 늘 안 쓴다(사용자 2026-12-22 — 고르는 설정은 없앴다).
pub fn enabled() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| Conf::from_env(|k| std::env::var(k).ok()).is_some());
    *ON
}

/// '거창군' · '거창' → '거창'
pub fn short_sigun(name: &str) -> String {
    let s = name.trim();
    if SHORT.contains(&s) {
        return s.into();
    }
    let mut cs: Vec<char> = s.chars().collect();
    if matches!(cs.last(), Some('시' | '군')) {
        cs.pop();
        let t: String = cs.into_iter().collect();
        if SHORT.contains(&t.as_str()) {
            return t;
        }
    }
    s.into()
}

/// 다우지점 '상동(3.0)' → ('상동', 3.0)
pub fn parse_daw(s: &str) -> (Option<String>, Option<f64>) {
    let s = s.trim();
    let (Some(open), true) = (s.rfind('('), s.ends_with(')')) else {
        return (None, None);
    };
    let name = s[..open].trim();
    if name.is_empty() {
        return (None, None);
    }
    let v = s[open + 1..s.len() - 1].trim().parse::<f64>().ok();
    (Some(name.into()), v)
}

/// (자료 기준시각, 조회 toTime) — 06:47 이면 07시로 묻고 06:42 로 적는다(자정 아래로는 안 민다)
pub fn as_of(now: NaiveDateTime) -> (NaiveDateTime, u32) {
    let to = (now.hour() + 1).min(23);
    let floor = now.date().and_hms_opt(0, 0, 0).unwrap_or(now);
    ((now - CDuration::minutes(LAG_MINUTES)).max(floor), to)
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}
fn txt(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().into(),
        Value::Null => String::new(),
        x => x.to_string(),
    }
}

/// dt090/list3 → [(시군, 평균, 다우 이름, 다우 값)]
pub fn parse_list3(rows: &[Value]) -> Vec<(String, f64, Option<String>, Option<f64>)> {
    rows.iter()
        .filter_map(|o| {
            let name = txt(&o["org_name"]);
            if name.is_empty() {
                return None;
            }
            let mm = num(&o["totalsum"])?;
            let (dn, dv) = parse_daw(&txt(&o["rtu_area"]));
            Some((name, mm.max(0.0), dn, dv.map(|v| v.max(0.0))))
        })
        .collect()
}

/// 지점 하루 시간강우 — (장치코드, 이름, 짧은 시군, 24칸)
pub type Station = (String, String, String, [Option<f64>; 24]);

/// dt096/list → 지점들. '시간' 줄을 쓰고, 00시가 비면 '일' 줄 00시로
pub fn parse_dt096(rows: &[Value]) -> Vec<Station> {
    let cell = |r: &Value, h: usize| -> Option<f64> {
        let raw = txt(&r[format!("times{h:02}")]);
        if raw.is_empty() || raw == "null" {
            return None;
        }
        raw.parse::<f64>().ok().map(|v| v.max(0.0))
    };
    let day: std::collections::HashMap<String, &Value> = rows
        .iter()
        .filter(|r| txt(&r["gubun"]) == "일")
        .map(|r| (txt(&r["lnk_id"]), r))
        .collect();
    rows.iter()
        .filter(|r| txt(&r["gubun"]) == "시간")
        .filter_map(|r| {
            let stn = txt(&r["lnk_id"]);
            if stn.is_empty() {
                return None;
            }
            let mut mm = [None; 24];
            for (h, m) in mm.iter_mut().enumerate() {
                *m = cell(r, h);
            }
            if mm[0].is_none()
                && let Some(d) = day.get(&stn)
            {
                mm[0] = cell(d, 0);
            }
            Some((
                stn,
                txt(&r["rtu_name"]),
                short_sigun(&txt(&r["org_name"])),
                mm,
            ))
        })
        .collect()
}

/// dt091/list1 → [(짧은 시군, ℃)] — 경남 열여덟 시군만, 고장 값(-99.9 따위)은 버린다
pub fn parse_temps(rows: &[Value]) -> Vec<(String, f64)> {
    rows.iter()
        .filter_map(|o| Some((short_sigun(&txt(&o["org_name"])), num(&o["nowtmpt_val"])?)))
        .filter(|(s, ta)| SHORT.contains(&s.as_str()) && -50.0 < *ta && *ta < 60.0)
        .collect()
}

/// SHA1 hex(소문자) — 사이트의 CryptoJS.SHA1(pw)
pub fn sha1_hex(s: &str) -> String {
    // 작은 SHA-1(상자를 더하지 않으려고) — FIPS 180-4
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut m = s.as_bytes().to_vec();
    let bits = (m.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&bits.to_be_bytes());
    for c in m.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut cc, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & cc) | (!b & d), 0x5A827999),
                20..=39 => (b ^ cc ^ d, 0x6ED9EBA1),
                40..=59 => ((b & cc) | (b & d) | (cc & d), 0x8F1BBCDC),
                _ => (b ^ cc ^ d, 0xCA62C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = cc;
            cc = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, cc, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// 세션 하나 — 쿠키는 손으로(서버 reqwest 에 cookies 기능이 없다)
pub struct Client {
    http: reqwest::Client,
    conf: Conf,
    cookie: Option<String>,
    /// 마지막으로 로그인에 성공한 때 — 쿠키가 있다고 로그인된 것이 아니다(첫 응답에 로그인 전 JSESSIONID 가 붙어 온다)
    login_at: Option<std::time::Instant>,
    /// 계정이 틀렸거나 잠겼다 — 다시 켤 때까지 로그인을 더 시도하지 않는다(실패가 쌓이면 스방이 계정을 잠근다)
    denied: Option<String>,
}

/// 로그인한 지 이만큼 지났는데 빈 답이 오면 세션이 끊긴 것으로 보고 다시 로그인한다
const RELOGIN: Duration = Duration::from_secs(300);

impl Client {
    pub fn new(conf: Conf) -> Result<Self> {
        let http = reqwest::Client::builder()
            .no_proxy() // 내부망 주소 — 운영체제 프록시(system-proxy, 윈도)를 거치지 않고 바로
            .connect_timeout(Duration::from_secs(5)) // 내부망 밖이면 빨리 포기
            .timeout(Duration::from_secs(60)) // list3 가 느리다
            .build()?;
        Ok(Self {
            http,
            conf,
            cookie: None,
            login_at: None,
            denied: None,
        })
    }

    fn keep_cookie(&mut self, r: &reqwest::Response) {
        let got: Vec<String> = r
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split(';').next())
            .map(|v| v.trim().to_string())
            .collect();
        if !got.is_empty() {
            self.cookie = Some(got.join("; "));
        }
    }
    /// 방금(RELOGIN 안) 로그인했나 — 그래도 빈 답이면 정말 빈 것
    fn logged_in(&self) -> bool {
        self.login_at.is_some_and(|t| t.elapsed() < RELOGIN)
    }

    async fn login(&mut self) -> Result<()> {
        if let Some(why) = &self.denied {
            bail!("{why}");
        }
        let Some((id, pw)) = self.conf.cred.clone() else {
            bail!("스방 계정이 없다(BANGJAE_ID · BANGJAE_PW)");
        };
        let body = serde_json::json!({"USER_ID": id, "USER_PWD": sha1_hex(&pw)});
        let mut rb = self
            .http
            .post(format!("{}/loginProcess", self.conf.base))
            .header("content-type", "application/json")
            .body(body.to_string());
        if let Some(c) = &self.cookie {
            rb = rb.header(reqwest::header::COOKIE, c);
        }
        let r = rb.send().await.context("스방 로그인")?;
        self.keep_cookie(&r);
        let d: Value = serde_json::from_slice(&r.bytes().await?)
            .map_err(|_| anyhow!("로그인 응답이 JSON 이 아니다 — 내부망 연결을 확인한다"))?;
        if d["USER_OK"].as_bool() == Some(true)
            || matches!(&d["USER_OK"], Value::String(s) if s == "true" || s == "Y")
        {
            self.login_at = Some(std::time::Instant::now());
            return Ok(());
        }
        let why = if txt(&d["IS_LOCK"]).eq_ignore_ascii_case("Y") {
            "스방 로그인 실패가 쌓여 계정이 잠겼다"
        } else {
            "스방 계정의 아이디 또는 비밀번호가 맞지 않는다"
        };
        self.denied = Some(why.into());
        bail!("{why}")
    }

    /// 한 번 묻기 — JSON 이 아니면(로그인 화면) Null
    async fn once(&mut self, path: &str, q: &[(&str, String)]) -> Result<Value> {
        let mut rb = self.http.get(format!("{}{path}", self.conf.base)).query(q);
        if let Some(c) = &self.cookie {
            rb = rb.header(reqwest::header::COOKIE, c);
        }
        let r = rb.send().await?;
        self.keep_cookie(&r);
        if !r.status().is_success() {
            bail!("HTTP {}", r.status().as_u16());
        }
        Ok(serde_json::from_slice(&r.bytes().await?).unwrap_or(Value::Null))
    }

    /// GET 한 번 — 빈 배열이거나 JSON 이 아니면(로그인 화면) 로그인하고 한 번 더. 한 번 다시 시도
    pub async fn get(&mut self, path: &str, q: &[(&str, String)]) -> Result<Vec<Value>> {
        let mut last = None;
        for attempt in 0..2 {
            match self.once(path, q).await {
                Ok(v) => {
                    let blank = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty);
                    let v = if blank(&v) && !self.logged_in() {
                        self.login().await?;
                        self.once(path, q).await?
                    } else {
                        v
                    };
                    if v.is_null() {
                        bail!("{path} 응답이 자료가 아니다(로그인 화면 · 점검)");
                    }
                    return Ok(v.as_array().cloned().unwrap_or_default());
                }
                Err(e) if e.to_string().contains("계정") => return Err(e),
                Err(e) => last = Some(e),
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
        }
        Err(anyhow!(
            "{path} 실패: {}",
            last.map(|e| e.to_string()).unwrap_or_default()
        ))
    }
}

/// 수집 진행 — 화면이 '스방 받는 중 3/9'를 적는다(`/api/bangjae/state`). 관측값 · 계정은 없다
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prog {
    /// 지금 받는 중인가
    pub run: bool,
    /// 이번 바퀴에서 끝난 걸음 / 모두(시군 평균 1 + 날마다 1)
    pub step: i64,
    pub total: i64,
    /// 켠 뒤 성공 · 실패한 바퀴 수 — 성공 수가 바뀌면 화면이 자료를 다시 읽는다
    pub oks: u64,
    pub fails: u64,
    /// 마지막 바퀴가 성공했나 · 끝난 시각 · 못 받은 까닭(주소 · 관측값 없이)
    pub ok: Option<bool>,
    pub at: String,
    pub err: String,
    /// 지금 걸음을 시작한 때 — 화면이 '느림'을 가른다
    pub since: Option<std::time::Instant>,
}

static PROG: Mutex<Prog> = Mutex::new(Prog {
    run: false,
    step: 0,
    total: 0,
    oks: 0,
    fails: 0,
    ok: None,
    at: String::new(),
    err: String::new(),
    since: None,
});

fn prog(f: impl FnOnce(&mut Prog)) {
    f(&mut PROG.lock().unwrap_or_else(|e| e.into_inner()));
}

impl Prog {
    fn begin(&mut self) {
        (self.run, self.total) = (true, 1 + HOURLY_DAYS);
        self.go(0);
    }
    fn go(&mut self, step: i64) {
        self.step = step;
        self.since = Some(std::time::Instant::now());
    }
    fn end(&mut self, ok: bool, at: &str, err: &str) {
        self.run = false;
        self.err = if ok { String::new() } else { plain(err) };
        self.ok = Some(ok);
        self.at = at.into();
        if ok {
            self.oks += 1;
        } else {
            self.fails += 1;
        }
    }
    fn json(&self, on: bool) -> Value {
        serde_json::json!({
            "on": on, "run": self.run, "step": self.step, "total": self.total,
            "oks": self.oks, "fails": self.fails, "ok": self.ok, "at": self.at, "err": self.err,
            "wait": self.since.filter(|_| self.run).map_or(0, |t| t.elapsed().as_secs()),
        })
    }
}

/// 화면에 낼 까닭 — 통신 오류 글에 든 주소를 빼고 짧게
fn plain(e: &str) -> String {
    let e = if e.contains("error sending request") || e.contains("timed out") {
        "스방 서버가 답하지 않는다(내부망 연결 · 스방 상태)"
    } else {
        e
    };
    e.split("http://")
        .next()
        .unwrap_or(e)
        .chars()
        .take(120)
        .collect()
}

/// 화면에 줄 진행 상태 — 수집 고리가 안 도는 곳(서버 · 행망 밖 PC)은 on=false
pub fn progress() -> Value {
    let p = PROG.lock().unwrap_or_else(|e| e.into_inner()).clone();
    p.json(running())
}

/// 한 바퀴 — 시군 평균(list3) + 지점 시간강우(dt096). 결과 글(collect_log detail)
pub async fn collect(c: &mut Client, state: &Path, now: NaiveDateTime) -> Result<String> {
    let at = now.format("%Y-%m-%d %H:%M").to_string();
    let (base, to_time) = as_of(now);
    let tm = base.format("%Y-%m-%d %H:%M").to_string();
    let fr = (now - CDuration::days(DAYS - 1))
        .format("%Y%m%d")
        .to_string();
    let to = now.format("%Y%m%d").to_string();
    let rows = c
        .get(
            "/dt090/list3",
            &[
                ("frDate", fr.clone()),
                ("toDate", to.clone()),
                ("toTime", format!("{to_time:02}")),
            ],
        )
        .await?;
    let rain = parse_list3(&rows);
    if rain.is_empty() {
        bail!("빈 응답(로그인 · 점검 확인)");
    }
    // 지난 날 · 오늘 시간강우. 지점이 하나도 없는 답은 '비 없음'이 아니라 못 받은 것(비가 없어도 지점 줄은 온다)
    let mut days = vec![];
    let mut bad: Vec<(String, String)> = vec![];
    for i in (0..HOURLY_DAYS).rev() {
        prog(|p| p.go(HOURLY_DAYS - i)); // 앞 날까지 끝남(이미 받아 둔 날은 건너뛴다)
        let d = (now - CDuration::days(i)).date();
        let name = d.format("%Y-%m-%d").to_string();
        if i > 0 {
            let after = (d + CDuration::days(1))
                .format("%Y-%m-%d 00:00")
                .to_string();
            let st = Store::open(state)?;
            let n: i64 = st.con.query_row(
                "SELECT COUNT(*) FROM bangjae_hourly WHERE tm BETWEEN ? AND ? AND fetched_at >= ?",
                params![format!("{name} 00:00"), format!("{name} 23:59"), after],
                |r| r.get(0),
            )?;
            if n > 0 {
                continue;
            }
        }
        match c
            .get(
                "/dt096/list",
                &[
                    ("orgCode", String::new()),
                    ("rtuMbdy", "total".into()),
                    ("toDate", d.format("%Y%m%d").to_string()),
                    ("toTime", "23".into()),
                ],
            )
            .await
        {
            Ok(r) => match parse_dt096(&r) {
                s if s.is_empty() => bad.push((name, "빈 답이 왔다".into())),
                s => days.push((name, s)),
            },
            Err(e) => bad.push((name, e.to_string())),
        }
    }
    for (d, e) in &bad {
        tracing_warn(&format!("{d} 시간강우 실패: {e}"));
    }
    let mut st = Store::open(state)?;
    let tx = st.con.transaction()?;
    for (s, mm, dn, dv) in &rain {
        tx.execute(
            "INSERT OR REPLACE INTO bangjae_rain(tm, sigun, mm, daw_name, daw_mm, fr, to_date, hour, fetched_at)
             VALUES(?,?,?,?,?,?,?,?,?)",
            params![tm, s, mm, dn, dv, fr, to, to_time, at],
        )?;
    }
    let mut cells = 0;
    for (day, stations) in &days {
        for (stn, name, sigun, mm) in stations {
            for (h, v) in mm.iter().enumerate() {
                let Some(v) = v else { continue }; // 아직 안 온 칸은 빈 칸으로 굳히지 않는다
                tx.execute(
                    "INSERT OR REPLACE INTO bangjae_hourly(tm, stn, name, sigun, mm, fetched_at) VALUES(?,?,?,?,?,?)",
                    params![format!("{day} {h:02}:00"), stn, name, sigun, v, at],
                )?;
                cells += 1;
            }
        }
    }
    tx.commit()?;
    // 받은 것은 위에서 저장했다 — 오늘 것이 없으면 지도 · 누적이 비니 성공으로 적지 않는다
    let today = now.format("%Y-%m-%d").to_string();
    if let Some((_, e)) = bad.iter().find(|(d, _)| *d == today) {
        bail!("지점별 시간강우를 못 받았다({}일치) — {e}", bad.len());
    }
    let top = rain
        .iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(s, mm, dn, dv)| {
            let tail = match (dn, dv) {
                (Some(n), Some(v)) => format!("({n} {v:.1})"),
                _ => String::new(),
            };
            format!("최다 {s} {mm:.1}mm{tail}")
        })
        .unwrap_or_default();
    Ok(format!(
        "{}개 시군 · {fr}~{to} {to_time:02}시 → {tm} 기준 · {top} · 시간표 {cells}칸",
        rain.len()
    ))
}

/// 화면(기온 층)이 거슬러 보는 깊이
const TEMP_HOURS: i64 = 48;
/// 이만큼 이어서 비어 오면 그만 묻는다 — 스방 기온은 며칠씩 통째로 빌 때가 있다
const TEMP_BLANKS: usize = 3;
/// 비어 온 지난 정시 — 한 시간 동안 다시 묻지 않는다
static TEMP_EMPTY: Mutex<BTreeMap<NaiveDateTime, std::time::Instant>> = Mutex::new(BTreeMap::new());

/// 시군 현재기온 — 가까운 정시부터 못 받은 것을 `max` 번까지 묻는다. 최근 두 정시는 늦게 채워질 수 있어 늘 다시. 넣은 정시 수
async fn temps(c: &mut Client, state: &Path, now: NaiveDateTime, max: usize) -> Result<usize> {
    let hour = now.date().and_hms_opt(now.hour(), 0, 0).context("정시")?;
    let key = |t: NaiveDateTime| t.format("%Y-%m-%d %H:%M").to_string();
    let have: BTreeSet<String> = Store::open(state)?
        .con
        .prepare("SELECT DISTINCT tm FROM bangjae_temp WHERE tm >= ?1")?
        .query_map([key(hour - CDuration::hours(TEMP_HOURS))], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let empty = |t: &NaiveDateTime| {
        let m = TEMP_EMPTY.lock().unwrap_or_else(|e| e.into_inner());
        m.get(t)
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3600))
    };
    let ask: Vec<NaiveDateTime> = (0..TEMP_HOURS)
        .map(|i| (i, hour - CDuration::hours(i)))
        .filter(|(i, t)| *i < 2 || !(have.contains(&key(*t)) || empty(t)))
        .map(|(_, t)| t)
        .take(max)
        .collect();
    let (mut n, mut blank) = (0, 0);
    for t in ask {
        let q = [
            ("toDate", t.format("%Y%m%d").to_string()),
            ("toTime", t.format("%H").to_string()),
        ];
        // get 이 아니라 once — 빈 답에 로그인을 시도하지 않는다(실패가 쌓이면 계정이 잠긴다)
        let v = c.once("/dt091/list1", &q).await?;
        let rows = parse_temps(v.as_array().map_or(&[][..], Vec::as_slice));
        if rows.is_empty() {
            TEMP_EMPTY
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(t, std::time::Instant::now());
            blank += 1;
            if blank >= TEMP_BLANKS {
                break;
            }
            continue;
        }
        blank = 0;
        let mut st = Store::open(state)?;
        let tx = st.con.transaction()?;
        for (s, ta) in &rows {
            tx.execute(
                "INSERT INTO bangjae_temp(tm, sigun, ta, fetched_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(tm, sigun) DO UPDATE SET ta=excluded.ta, fetched_at=excluded.fetched_at",
                params![key(t), s, ta, key(now)],
            )?;
        }
        tx.commit()?;
        n += 1;
    }
    Ok(n)
}

fn tracing_warn(s: &str) {
    eprintln!("[스방] {s}");
}

/// 지난 기간 조회(`/api/rain?src=bangjae&end=…`)가 이 PC 에 없는 날을 부탁한 것 — 수집 고리가 짬짬이(5초마다) 하루씩 받는다
static WANT: Mutex<BTreeSet<NaiveDate>> = Mutex::new(BTreeSet::new());
/// 지난 날 부탁을 한 번에 몇 날까지 쌓아 두나(스방에 몰아 부르지 않게)
const WANT_MAX: usize = 40;
/// 이번에 켠 뒤 지난 날 부탁으로 이미 받은(받는 중인) 날 — 다시 부탁하지 않는다(같은 날을 두 번 받거나,
/// 스방에도 빈 시각이 있는 날을 물을 때마다 다시 받지 않게)
static DONE: Mutex<BTreeSet<NaiveDate>> = Mutex::new(BTreeSet::new());
/// 스방 수집 고리가 도나(`GN_BANGJAE=1` 로 켜진 행망 PC 만) — 안 돌면 부탁해도 받을 곳이 없다
static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

/// 이 날들의 지점 시간강우를 받아 달라 — 고리가 돌 때만 쌓는다. 쌓았으면 true(화면은 '받는 중'으로 다시 묻는다)
pub fn want_days(days: impl IntoIterator<Item = NaiveDate>) -> bool {
    if !running() {
        return false;
    }
    let done = DONE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut w = WANT.lock().unwrap_or_else(|e| e.into_inner());
    for d in days {
        if w.len() >= WANT_MAX {
            break;
        }
        if !done.contains(&d) {
            w.insert(d);
        }
    }
    !w.is_empty()
}

/// 하루치 지점 시간강우(dt096) → bangjae_hourly. 넣은 칸 수
async fn fetch_day(c: &mut Client, state: &Path, d: NaiveDate) -> Result<usize> {
    let r = c
        .get(
            "/dt096/list",
            &[
                ("orgCode", String::new()),
                ("rtuMbdy", "total".into()),
                ("toDate", d.format("%Y%m%d").to_string()),
                ("toTime", "23".into()),
            ],
        )
        .await?;
    let stations = parse_dt096(&r);
    let at = chrono::Local::now()
        .naive_local()
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let day = d.format("%Y-%m-%d").to_string();
    let mut st = Store::open(state)?;
    let tx = st.con.transaction()?;
    let mut cells = 0;
    for (stn, name, sigun, mm) in &stations {
        for (h, v) in mm.iter().enumerate() {
            let Some(v) = v else { continue };
            tx.execute(
                "INSERT OR REPLACE INTO bangjae_hourly(tm, stn, name, sigun, mm, fetched_at) VALUES(?,?,?,?,?,?)",
                params![format!("{day} {h:02}:00"), stn, name, sigun, v, at],
            )?;
            cells += 1;
        }
    }
    tx.commit()?;
    Ok(cells)
}

/// 바퀴 — 켤 때 한 번, 그 뒤 10분마다(파이썬 판 bangjae 600초). 결과는 collect_log 'bangjae'
pub async fn run_loop(conf: Conf, state: std::path::PathBuf) {
    let mut c = match Client::new(conf) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[스방] 시작 못 함: {e}");
            return;
        }
    };
    prog(Prog::begin); // 고리가 '돈다'고 알리기 전에 — 화면이 빈틈에 '멈춤'으로 읽지 않게
    RUNNING.store(true, Ordering::Relaxed);
    loop {
        prog(Prog::begin);
        let now = chrono::Local::now().naive_local();
        let at = now.format("%Y-%m-%d %H:%M").to_string();
        let (ok, detail) = match collect(&mut c, &state, now).await {
            Ok(d) => (true, d),
            Err(e) => (false, format!("조회 실패: {e}")),
        };
        if let Ok(st) = Store::open(&state) {
            let _ = st.log_collect("bangjae", ok, &at, &detail);
        }
        // 기온은 가장 가까운 정시만 먼저(화면이 '받음'을 보고 다시 읽을 때 있게), 지난 것은 끝났다고 알린 뒤에
        let mut warm = temps(&mut c, &state, now, 2).await;
        let end = chrono::Local::now().format("%H:%M").to_string();
        prog(|p| p.end(ok, &end, &detail));
        if warm.is_ok() {
            warm = temps(&mut c, &state, now, TEMP_HOURS as usize).await;
        }
        if let Err(e) = warm {
            tracing_warn(&format!("시군 기온 실패: {}", plain(&e.to_string())));
        }
        // 다음 바퀴까지 10분(못 받았으면 2분) — 그 사이 5초마다 지난 날 부탁(want_days)을 하루씩 받는다
        for _ in 0..if ok { 120 } else { 24 } {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let next = WANT.lock().unwrap_or_else(|e| e.into_inner()).pop_first();
            let Some(d) = next else { continue };
            DONE.lock().unwrap_or_else(|e| e.into_inner()).insert(d);
            match fetch_day(&mut c, &state, d).await {
                Ok(n) => eprintln!("[스방] 지난 날 {d} 시간강우 {n}칸"),
                Err(e) => tracing_warn(&format!("지난 날 {d} 시간강우 실패: {e}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sha1_matches_known() {
        assert_eq!(sha1_hex("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn names_and_daw() {
        assert_eq!(short_sigun("거창군"), "거창");
        assert_eq!(short_sigun("창원시"), "창원");
        assert_eq!(short_sigun("고성"), "고성");
        assert_eq!(short_sigun("부산시"), "부산시");
        assert_eq!(parse_daw("상동(3.0)"), (Some("상동".into()), Some(3.0)));
        assert_eq!(
            parse_daw(" 학림 ( 12.5 ) "),
            (Some("학림".into()), Some(12.5))
        );
        assert_eq!(parse_daw(""), (None, None));
    }

    /// 진행 — 첫 바퀴 받는 중 → 끝(성공 수가 오른다) → 실패는 따로 센다
    #[test]
    fn 진행_상태() {
        let mut p = Prog::default();
        p.begin();
        p.step = 3;
        let j = p.json(true);
        assert_eq!(
            (&j["run"], &j["step"], &j["total"], &j["oks"], &j["ok"]),
            (&json!(true), &json!(3), &json!(9), &json!(0), &Value::Null)
        );
        p.end(true, "09:10", "");
        assert_eq!((p.run, p.oks, p.fails, p.ok), (false, 1, 0, Some(true)));
        p.begin();
        assert_eq!((p.run, p.step, p.oks), (true, 0, 1));
        p.end(
            false,
            "09:20",
            "error sending request for url (http://1.2.3.4/x)",
        );
        assert!(!p.err.contains("http") && p.err.contains("답하지 않는다"));
        assert_eq!((p.oks, p.fails, p.ok), (1, 1, Some(false)));
        assert_eq!(p.json(false)["on"], json!(false));
    }

    #[test]
    fn as_of_rules() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(as_of(t("2026-12-09 06:47")), (t("2026-12-09 06:42"), 7));
        assert_eq!(as_of(t("2026-12-09 00:02")), (t("2026-12-09 00:00"), 1));
        assert_eq!(as_of(t("2026-12-09 23:30")).1, 23);
    }

    #[test]
    fn list3_and_dt096() {
        let r = parse_list3(&[
            json!({"org_name": "창원시", "totalsum": "12.5", "rtu_area": "상동(30.0)"}),
            json!({"org_name": "진주시", "totalsum": -0.1, "rtu_area": ""}),
            json!({"org_name": "", "totalsum": 1}),
        ]);
        assert_eq!(r.len(), 2);
        assert_eq!(
            r[0],
            ("창원시".into(), 12.5, Some("상동".into()), Some(30.0))
        );
        assert_eq!(r[1].1, 0.0);
        let s = parse_dt096(&[
            json!({"gubun": "시간", "lnk_id": "BJ7", "rtu_name": "학림", "org_name": "고성군", "times00": "", "times01": "2.5", "times02": null}),
            json!({"gubun": "일", "lnk_id": "BJ7", "times00": "1.0"}),
        ]);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].2, "고성");
        assert_eq!(s[0].3[0], Some(1.0)); // 00시 = 일 줄
        assert_eq!(s[0].3[1], Some(2.5));
        assert_eq!(s[0].3[2], None);
    }

    #[test]
    fn 시군_기온_줄() {
        let r = parse_temps(&[
            json!({"org_name": "창원시", "nowtmpt_val": "3.2"}),
            json!({"org_name": "거창군", "nowtmpt_val": -5.7}),
            json!({"org_name": "진주시", "nowtmpt_val": ""}),
            json!({"org_name": "통영시", "nowtmpt_val": "-99.9"}),
            json!({"org_name": "경상남도", "nowtmpt_val": "1.0"}),
        ]);
        assert_eq!(r, [("창원".to_string(), 3.2), ("거창".to_string(), -5.7)]);
    }

    /// 기온 — 최근부터 채우고, 받은 정시는 다시 묻지 않고(최근 둘만), 이어서 비면 멈추고, 로그인은 하지 않는다
    #[tokio::test]
    async fn 시군_기온을_모은다() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let asked = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let log = asked.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                let mut b = vec![0u8; 4096];
                let k = s.read(&mut b).await.unwrap();
                let q = String::from_utf8_lossy(&b[..k])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string();
                // 그제(12-30)는 통째로 비어 온다
                let body = if q.contains("toDate=20261230") {
                    json!([])
                } else {
                    json!([{"org_name": "창원시", "nowtmpt_val": "3.2"}, {"org_name": "거창군", "nowtmpt_val": "-5.7"}])
                }
                .to_string();
                log.lock().unwrap().push(q);
                let r = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(r.as_bytes()).await;
            }
        });
        let d = std::env::temp_dir().join(format!("gn-bjt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut c = Client::new(Conf {
            base,
            cred: Some(("u".into(), "p".into())),
        })
        .unwrap();
        let now = NaiveDateTime::parse_from_str("2027-01-01 02:10", "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(temps(&mut c, &d, now, 2).await.unwrap(), 2);
        assert!(
            asked.lock().unwrap()[0].contains("toDate=20270101&toTime=02"),
            "{asked:?}"
        );
        // 1일 02 · 01(다시) · 00시, 31일 24칸 → 그제에서 세 번 비고 멈춘다
        assert_eq!(temps(&mut c, &d, now, 48).await.unwrap(), 27);
        assert_eq!(asked.lock().unwrap().len(), 2 + 27 + 3);
        // 다음 바퀴 — 최근 둘과, 아직 안 물어본 그제 칸 셋만
        assert_eq!(temps(&mut c, &d, now, 48).await.unwrap(), 2);
        assert_eq!(asked.lock().unwrap().len(), 32 + 2 + 3);
        assert!(
            !asked
                .lock()
                .unwrap()
                .iter()
                .any(|q| q.contains("loginProcess"))
        );
        let st = Store::open(&d).unwrap();
        let n: i64 = st
            .con
            .query_row("SELECT COUNT(*) FROM bangjae_temp", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 27 * 2);
        drop(st);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 가짜 스방 — list3 는 로그인 없이 주고(로그인 전 쿠키도 붙인다), dt096 은 로그인해야 준다. 2026-12-22 행망에서 지도만 비던 꼴
    async fn fake(login_ok: bool) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let logins = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = logins.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                let mut b = vec![0u8; 8192];
                let k = s.read(&mut b).await.unwrap();
                let q = String::from_utf8_lossy(&b[..k]).to_string();
                let authed = q.contains("JSESSIONID=in");
                let (cookie, body) = if q.starts_with("POST /loginProcess") {
                    n.fetch_add(1, Ordering::Relaxed);
                    (
                        if login_ok { "in" } else { "anon" },
                        json!({"USER_OK": login_ok}),
                    )
                } else if q.contains("/dt090/list3") {
                    (
                        "anon",
                        json!([{"org_name": "창원시", "totalsum": "1.5", "rtu_area": ""}]),
                    )
                } else if authed {
                    (
                        "in",
                        json!([{"gubun": "시간", "lnk_id": "BJ1", "rtu_name": "학림", "org_name": "고성군", "times01": "0.5"}]),
                    )
                } else {
                    ("anon", json!([]))
                };
                let set = if authed {
                    String::new()
                } else {
                    format!("set-cookie: P_JSESSIONID={cookie}; path=/\r\n")
                };
                let body = body.to_string();
                let r = format!(
                    "HTTP/1.1 200 OK\r\n{set}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(r.as_bytes()).await;
            }
        });
        (base, logins)
    }

    #[tokio::test]
    async fn 쿠키만_있고_로그인_전이면_로그인한다() {
        let now = NaiveDateTime::parse_from_str("2026-12-22 10:38", "%Y-%m-%d %H:%M").unwrap();
        for ok in [true, false] {
            let d = std::env::temp_dir().join(format!("gn-bj-{}-{ok}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let (base, logins) = fake(ok).await;
            let mut c = Client::new(Conf {
                base,
                cred: Some(("u".into(), "p".into())),
            })
            .unwrap();
            let r = collect(&mut c, &d, now).await;
            let st = Store::open(&d).unwrap();
            let n: i64 = st
                .con
                .query_row("SELECT COUNT(*) FROM bangjae_hourly", [], |r| r.get(0))
                .unwrap();
            // 한 바퀴에 로그인은 한 번만 — 틀린 계정으로 거듭 시도하면 잠긴다
            assert_eq!(logins.load(Ordering::Relaxed), 1);
            if ok {
                assert!(r.is_ok(), "{r:?}");
                assert_eq!(n, 8); // 8일치 한 칸씩
            } else {
                assert!(r.unwrap_err().to_string().contains("계정"));
                assert_eq!(n, 0);
            }
            drop(st);
            std::fs::remove_dir_all(&d).unwrap();
        }
    }
}
