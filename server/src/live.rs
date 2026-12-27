//! 하천(river) · ITS(its) · 재난안전데이터 산사태 · 저수지(safety) — 서버 안 수집의 공통 조각.
//!
//! 세 가지 모두 파이썬 판은 결과를 **프로세스 메모리**(`_LIVE`)에만 둔다. Rust 가 같은 경로를 답하려면 자기 메모리에 자기가
//! 모아야 하므로, 서비스마다 스위치(`GN_RIVER` · `GN_ITS` · `GN_SAFETY`, 정확히 `1`) 뒤에 둔다 — 꺼져 있으면(기본) 이 파일 ·
//! 세 파일의 어떤 코드도 돌지 않는다(경로는 파이썬 판으로, 바깥 요청 0 · 쓰기 0).
//!
//! 공통 규칙(조위 `tide.rs` 와 같은 결):
//! - 주소 `GN_{X}_URL` 은 **loopback 만**. 진짜 주소는 `GN_{X}_LIVE=1` 이고 글자 그대로의 주소일 때만.
//! - 키는 환경변수로만(키 파일은 읽지 않는다). 응답 · 로그 · 오류 글에서 날것 · URL 인코딩 꼴 둘 다 가린다(`hide` — 파이썬 판 keymask.hide).
//! - 파이썬 판도 쓰는 DB 열쇠 · 파일을 쓰는 일은 따로 `GN_{X}_CUTOVER=1`(+ `GN_WRITE=1`) 뒤에 — 갈아타기 때만(PORTING.md).
//! - 텔레그램(하천 `_notify`)은 따로 `GN_RIVER_ALERT=1` 뒤(river/alert.rs · watch.rs 의 텔레그램).

use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail};
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{Local, NaiveDateTime, Timelike};
use reqwest::Url;
use rusqlite::{Connection, OptionalExtension, types::ValueRef};

use crate::{
    cpyjson::{self, Val},
    db::Db,
    outbound::loopback_url,
    py, setting,
    tide::{Sent, quote_plus, send, status_text},
};

// ── 켜기 ────────────────────────────────────────────────────────────

/// 켜졌을 때 공통으로 읽는 것.
pub struct Conf {
    /// 주소(끝 `/` 그대로 — 파이썬 판 BASE · URL 글자와 같게 잇는다)
    pub url: String,
    /// TLS 인증서 검증(파이썬 판 VERIFY_SSL — 기본 끔)
    pub verify: bool,
    /// None = 파이썬 판 주기, Some(0) = 스스로 돌지 않음(시험), Some(n) = n 초
    pub every: Option<u64>,
    /// 파이썬 판도 쓰는 DB 열쇠 · 파일을 쓰는가(GN_{X}_CUTOVER=1)
    pub cutover: bool,
    /// 진짜 주소인가
    pub live: bool,
}

/// `GN_{name}=1`(정확히) 이면 Some(공통 설정). 켰는데 이상하면 **뜨지 않는다**(Err).
pub fn conf(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    live_url: &str,
    has_state: bool,
) -> anyhow::Result<Option<Conf>> {
    let sw = format!("GN_{name}");
    if get(&sw).as_deref() != Some("1") {
        return Ok(None);
    }
    if !has_state {
        bail!("{sw}=1 인데 GN_STATE 가 없다 — 받는 곳 · 특보 · 호출 수를 읽어야 한다");
    }
    let uk = format!("GN_{name}_URL");
    let raw = get(&uk)
        .filter(|s| !s.trim().is_empty())
        .with_context(|| format!("{sw}=1 인데 {uk} 가 없다 — 기본값은 없다"))?;
    let u = Url::parse(&raw).map_err(|e| anyhow::anyhow!("{uk} 를 못 읽었다: {e}"))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        bail!("{uk} 는 http(s) 여야 한다");
    }
    if u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        bail!("{uk} 에 쿼리 · 조각 · 사용자를 넣지 않는다");
    }
    let live = get(&format!("GN_{name}_LIVE")).as_deref() == Some("1");
    let is_live = live && raw == live_url;
    if !loopback_url(&u) && !is_live {
        bail!(
            "{uk} 가 이 컴퓨터(loopback)가 아니다 — 진짜 주소는 GN_{name}_LIVE=1 과 글자 그대로의 {live_url} 일 때만"
        );
    }
    let every = match get(&format!("GN_{name}_EVERY")).filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => Some(
            s.parse::<u64>()
                .with_context(|| format!("GN_{name}_EVERY 는 초(0 이상 정수)"))?,
        ),
    };
    let verify = match get("DISABLE_SSL_VERIFICATION") {
        None => false,
        Some(v) => matches!(
            v.trim().to_lowercase().as_str(),
            "0" | "false" | "no" | "off" | ""
        ),
    };
    Ok(Some(Conf {
        url: raw,
        verify,
        every,
        cutover: get(&format!("GN_{name}_CUTOVER")).as_deref() == Some("1"),
        live: is_live,
    }))
}

/// 키 하나 — 없으면 None, 공백 · 제어 글자가 들면 Err.
pub fn key(get: &impl Fn(&str) -> Option<String>, var: &str) -> anyhow::Result<Option<String>> {
    let Some(v) = get(var).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if v.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("{var} 에 공백 · 제어 글자가 있다");
    }
    Ok(Some(v))
}

// ── 키 가리기(파이썬 판 app/keymask.py) ─────────────────────────────

/// 파이썬 `urllib.parse.quote(s, safe)` — 영숫자 `_.-~` 와 safe 만 그대로.
fn quote(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || safe.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 대소문자 무시(ASCII) 바꾸기
fn replace_ci(t: &str, v: &str, to: &str) -> String {
    let (lt, lv) = (t.to_ascii_lowercase(), v.to_ascii_lowercase());
    // ASCII 소문자로 바꿔도 바이트 자리는 같다
    let mut out = String::new();
    let mut i = 0;
    while let Some(p) = lt[i..].find(&lv) {
        out.push_str(&t[i..i + p]);
        out.push_str(to);
        i += p + lv.len();
    }
    out.push_str(&t[i..]);
    out
}

/// `re.sub(r"((?:serviceKey|apiKey|authKey)=)[^&\s'\"]+", r"\1***", t, flags=re.I)`
fn hide_params(t: &str) -> String {
    const NAMES: [&str; 3] = ["servicekey=", "apikey=", "authkey="];
    let stop = |c: char| c == '&' || c == '\'' || c == '"' || py::is_space(c);
    let mut out = String::new();
    let mut i = 0;
    'scan: while i < t.len() {
        let rest = &t[i..];
        for n in NAMES {
            if rest.len() >= n.len()
                && rest.is_char_boundary(n.len())
                && rest[..n.len()].eq_ignore_ascii_case(n)
            {
                let tail = &rest[n.len()..];
                let take: usize = tail
                    .chars()
                    .take_while(|c| !stop(*c))
                    .map(char::len_utf8)
                    .sum();
                if take > 0 {
                    out.push_str(&rest[..n.len()]);
                    out.push_str("***");
                    i += n.len() + take;
                    continue 'scan;
                }
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// 파이썬 판 keymask.hide — 키(그대로 · 인코딩 셋)와 키 자리 질의값을 `***`. 자르기 **전에** 부른다.
/// ⚠️ 파이썬 re.I 는 유니코드 접기(Kelvin 기호 등)까지 하지만 여기는 ASCII 만 — 키 · 오류 글은 ASCII 다.
pub fn hide(text: &str, key: &str) -> String {
    let mut t = hide_params(text);
    if key.is_empty() {
        return t;
    }
    let mut vs = vec![
        key.to_owned(),
        quote(key, ""),
        quote(key, "/"),
        quote_plus(key),
    ];
    vs.sort();
    vs.dedup();
    // sorted(..., key=len, reverse=True) — 같은 길이의 차례는 파이썬 판 집합 차례(정해지지 않음)
    vs.sort_by_key(|v| std::cmp::Reverse(v.len()));
    for v in vs {
        t = if v.contains('%') {
            replace_ci(&t, &v, "***")
        } else {
            t.replace(&v, "***")
        };
    }
    t
}

/// `hide(e, key)[:n]`
pub fn err_text(e: &str, key: &str, n: usize) -> String {
    py::head(&hide(e, key), n).to_owned()
}

// ── HTTP(파이썬 판 httpx.AsyncClient(timeout=…, verify=VERIFY_SSL)) ───────

/// 수집 한 번의 연결 — 파이썬 판처럼 수집마다 새로(앞 연결을 다시 쓰지 않는다), 리다이렉트 안 따라감, 환경 프록시 안 씀.
pub fn client(timeout: u64, verify: bool) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(timeout))
        .read_timeout(Duration::from_secs(timeout))
        .danger_accept_invalid_certs(!verify)
        .build()
        .map_err(|_| "HTTP 연결을 만들지 못했다".to_owned())
}

/// GET → `raise_for_status()` → `r.json()`. Err 는 파이썬 판 예외의 `str(e)`(시간 초과는 빈 글 — httpx 그대로, 키는 아직 안 가림).
/// `Err(Fetch::Json)` 은 ValueError(JSON · UTF-8) — 하천 홍수예보처럼 그것만 잡는 자리가 있다.
pub async fn get_json(cli: &reqwest::Client, url: &str) -> Result<Val, Fetch> {
    let (status, location, body) = send(cli, url).await.map_err(|e| {
        Fetch::Http(match e {
            Sent::Timeout(_) => String::new(),
            Sent::Other(s) => s,
        })
    })?;
    if !(200..300).contains(&status) {
        return Err(Fetch::Http(status_text(status, location.as_deref(), url)));
    }
    crate::reports::loads_bytes(&body).map_err(Fetch::Json)
}

pub enum Fetch {
    /// httpx.HTTPError
    Http(String),
    /// ValueError(JSONDecodeError · UnicodeDecodeError)
    Json(String),
}

impl Fetch {
    pub fn text(self) -> String {
        match self {
            Fetch::Http(s) | Fetch::Json(s) => s,
        }
    }
}

/// httpx 쿼리 글(quote_plus) — 차례 그대로.
pub fn query(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

// ── 시각 ────────────────────────────────────────────────────────────

/// 파이썬 `datetime.now()` — 마이크로초까지.
pub fn now() -> NaiveDateTime {
    let n = Local::now().naive_local();
    n.with_nanosecond(n.nanosecond() / 1000 * 1000).unwrap_or(n)
}

/// `dt.isoformat(timespec="seconds")`
pub fn iso(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// `(a - b).total_seconds()` — 마이크로초 정수를 1e6 으로 나눈 것(CPython 과 같은 반올림).
pub fn secs(a: NaiveDateTime, b: NaiveDateTime) -> f64 {
    (a - b)
        .num_microseconds()
        .map_or(f64::NAN, |m| m as f64 / 1e6)
}

/// 파이썬 `x // y`(실수) — CPython float_floor_div 그대로.
pub fn floordiv(vx: f64, wx: f64) -> f64 {
    let m = vx % wx;
    let mut div = (vx - m) / wx;
    if m != 0.0 && (wx < 0.0) != (m < 0.0) {
        div -= 1.0;
    }
    if div != 0.0 {
        let mut f = div.floor();
        if div - f > 0.5 {
            f += 1.0;
        }
        f
    } else {
        0f64.copysign(vx / wx)
    }
}

/// `datetime.strptime(s, "%Y-%m-%d %H:%M")` 가 읽는가(파이썬 _strptime 정규식 — 칸마다 갈래를 차례로, 빈칸은 `\s+`).
/// 값만(오류 글은 쓰지 않는 자리). ⚠️ ASCII 숫자만 — 파이썬은 유니코드 숫자도 읽는다.
pub fn strptime_dash(s: &str) -> Option<NaiveDateTime> {
    #[derive(Clone, Copy)]
    enum Tok {
        Lit(char),
        Ws,
        G(usize),
    }
    type Cls = (char, char);
    const DIG: Cls = ('0', '9');
    const GROUPS: [&[&[Cls]]; 5] = [
        &[&[DIG, DIG, DIG, DIG]],
        &[
            &[('1', '1'), ('0', '2')],
            &[('0', '0'), ('1', '9')],
            &[('1', '9')],
        ],
        &[
            &[('3', '3'), ('0', '1')],
            &[('1', '2'), DIG],
            &[('0', '0'), ('1', '9')],
            &[('1', '9')],
            &[(' ', ' '), ('1', '9')],
        ],
        &[&[('2', '2'), ('0', '3')], &[('0', '1'), DIG], &[DIG]],
        &[&[('0', '5'), DIG], &[DIG]],
    ];
    const FMT: [Tok; 9] = [
        Tok::G(0),
        Tok::Lit('-'),
        Tok::G(1),
        Tok::Lit('-'),
        Tok::G(2),
        Tok::Ws,
        Tok::G(3),
        Tok::Lit(':'),
        Tok::G(4),
    ];
    fn go(c: &[char], pos: usize, k: usize, spans: &mut Vec<(usize, usize)>) -> Option<usize> {
        if k == FMT.len() {
            return Some(pos);
        }
        match FMT[k] {
            Tok::Lit(l) => (c.get(pos) == Some(&l))
                .then_some(())
                .and_then(|()| go(c, pos + 1, k + 1, spans)),
            Tok::Ws => {
                let mut n = 0;
                while c.get(pos + n).is_some_and(|x| py::is_space(*x)) {
                    n += 1;
                }
                // 탐욕 — 긴 것부터
                (1..=n).rev().find_map(|m| go(c, pos + m, k + 1, spans))
            }
            Tok::G(g) => {
                for alt in GROUPS[g] {
                    let end = pos + alt.len();
                    if end <= c.len()
                        && alt
                            .iter()
                            .zip(&c[pos..end])
                            .all(|((lo, hi), ch)| (lo..=hi).contains(&ch))
                    {
                        spans.push((pos, end));
                        if let Some(e) = go(c, end, k + 1, spans) {
                            return Some(e);
                        }
                        spans.pop();
                    }
                }
                None
            }
        }
    }
    let c: Vec<char> = s.chars().collect();
    let mut spans = Vec::new();
    // re.IGNORECASE · match(앞 고정) — 끝까지 먹지 못하면 'unconverted data remains'
    if go(&c, 0, 0, &mut spans)? != c.len() {
        return None;
    }
    let v: Vec<u32> = spans
        .iter()
        .map(|(a, b)| {
            c[*a..*b]
                .iter()
                .filter(|x| **x != ' ')
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect();
    if v[0] == 0 {
        return None;
    }
    chrono::NaiveDate::from_ymd_opt(v[0] as i32, v[1], v[2])?.and_hms_opt(v[3], v[4], 0)
}

// ── 파이썬 값 ───────────────────────────────────────────────────────

/// 파이썬 `a == b`(같은 객체면 참 — NaN 도 같은 비트면 같게 본다: dict 비교는 값이 같은 객체일 때 참).
pub fn py_eq(a: &Val, b: &Val) -> bool {
    fn num(v: &Val) -> Option<f64> {
        match v {
            Val::Bool(b) => Some(f64::from(u8::from(*b))),
            Val::Int(s) => s.parse::<f64>().ok(),
            Val::Float(f) => Some(*f),
            _ => None,
        }
    }
    match (a, b) {
        (Val::Null, Val::Null) => true,
        (Val::Str(x), Val::Str(y)) => x == y,
        (Val::Int(x), Val::Int(y)) => x == y,
        (Val::Float(x), Val::Float(y)) => x == y || x.to_bits() == y.to_bits(),
        (Val::List(x), Val::List(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q))
        }
        (Val::Obj(x), Val::Obj(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.iter().any(|(k2, v2)| k == k2 && py_eq(v, v2)))
        }
        _ => match (num(a), num(b)) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        },
    }
}

/// 해시할 수 있나(dict 열쇠 · 집합) — 묶음 · 목록이면 파이썬 TypeError 글.
pub fn hashable(v: &Val) -> Result<(), String> {
    match v {
        Val::List(_) | Val::Obj(_) => Err(format!("unhashable type: '{}'", v.type_name())),
        _ => Ok(()),
    }
}

/// `x.get(k)` — dict 아니면 AttributeError 글
pub fn dget<'a>(x: &'a Val, k: &str) -> Result<Option<&'a Val>, String> {
    match x {
        Val::Obj(_) => Ok(x.get(k)),
        v => Err(format!("'{}' object has no attribute 'get'", v.type_name())),
    }
}

/// `x.get(k) or ""` 이 글이어야 하는 자리 — 거짓이면 "", 글이면 그 글, 그 밖(파이썬이 다른 형으로 셈하다 TypeError 를 낼 수 있는 것)은 Err.
pub fn str_or_blank(v: Option<&Val>) -> Result<String, String> {
    match v {
        None => Ok(String::new()),
        Some(x) if !x.truthy() => Ok(String::new()),
        Some(Val::Str(s)) => Ok(s.clone()),
        Some(x) => Err(unsupported(&format!(
            "글이어야 할 자리에 {}",
            x.type_name()
        ))),
    }
}

/// 파이썬 판과 같은 글을 장담 못 하는 꼴 — 오류 글이 다르다(PORTING.md '하천 · ITS · 산사태 — 알고 두는 차이').
pub fn unsupported(why: &str) -> String {
    format!("Rust 판은 다루지 않는 응답 꼴 — {why}")
}

/// `float(x)` — Ok(None) = ValueError · TypeError(파이썬 판이 잡는 것). 큰 정수는 f64 로.
pub fn py_float(v: &Val) -> Option<f64> {
    match v {
        Val::Str(s) => py::float(s),
        Val::Int(s) => s.parse::<f64>().ok().filter(|f| f.is_finite()),
        Val::Float(f) => Some(*f),
        Val::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// `str(v)` → `float(…strip())` — 파이썬 판 river._f(못 읽으면 None).
pub fn f_of(v: Option<&Val>) -> Option<f64> {
    let s = v.map_or_else(|| "None".to_owned(), Val::py_str);
    py::float(py::strip(&s))
}

pub fn fl(x: Option<f64>) -> Val {
    x.map_or(Val::Null, Val::Float)
}

// ── DB(파이썬 판 db.get_setting · queries.alerts) ───────────────────

/// `get_setting(key, default)` 의 저장 값 — 없음 · JSON 아님은 None(파이썬 판 기본값). 글 아닌 칸 · 읽을 수 없는 꼴은 Err.
pub fn setting_val(con: &Connection, key: &str) -> anyhow::Result<Option<Val>> {
    let raw = con
        .query_row("SELECT value FROM setting WHERE key=?", [key], |r| {
            Ok(match r.get_ref(0)? {
                ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
                _ => None,
            })
        })
        .optional()?;
    let Some(t) = raw else { return Ok(None) };
    let Some(t) = t else {
        bail!("설정 {key} 가 글이 아니다");
    };
    match cpyjson::loads(&t) {
        Ok(v) => Ok(Some(v)),
        Err(cpyjson::Error::Decode(_)) => Ok(None),
        Err(cpyjson::Error::Unsupported(w)) => bail!("설정 {key}: {w}"),
    }
}

/// `get_setting(key, {}) or {}` 다음 `.get` 을 부르는 자리 — 참인 dict 아닌 값은 AttributeError(Err).
pub fn setting_dict(con: &Connection, key: &str) -> anyhow::Result<Val> {
    match setting_val(con, key)? {
        Some(v @ Val::Obj(_)) => Ok(v),
        Some(v) if v.truthy() => bail!("'{}' object has no attribute 'get'", v.type_name()),
        _ => Ok(Val::Obj(Vec::new())),
    }
}

/// `get_setting(k, {}) or {}` → `d.get(a, 0) if d.get(when) == stamp else 0` — 호출 수(값 그대로).
pub fn calls_raw(con: &Connection, key: &str, when: &str, stamp: &str) -> anyhow::Result<Val> {
    let d = setting_dict(con, key)?;
    Ok(
        if d.get(when)
            .is_some_and(|v| py_eq(v, &Val::Str(stamp.into())))
        {
            d.get("n").cloned().unwrap_or(Val::Int("0".into()))
        } else {
            Val::Int("0".into())
        },
    )
}

/// 호출 수를 셈할 수 있게 — 정수 · 참거짓만. 실수(파이썬 판은 실수로 더해 적는다) · 글 · None(TypeError) 은 Err.
pub fn calls_int(v: &Val) -> anyhow::Result<i64> {
    match v {
        Val::Int(s) => s.parse().context("호출 수가 i64 를 넘는다"),
        Val::Bool(b) => Ok(i64::from(*b)),
        v => bail!(
            "호출 수가 {} — 파이썬 판은 셈하다 멈추거나 실수로 적는다",
            v.type_name()
        ),
    }
}

/// `put_setting(key, {when: stamp, "n": n})` — json.dumps(ensure_ascii=False)
pub fn put_calls(
    con: &Connection,
    key: &str,
    when: &str,
    stamp: &str,
    n: i64,
) -> anyhow::Result<()> {
    let v = Val::Obj(vec![
        (when.to_owned(), Val::Str(stamp.into())),
        ("n".into(), Val::Int(n.to_string())),
    ]);
    put_setting(con, key, &v)
}

pub fn put_setting(con: &Connection, key: &str, v: &Val) -> anyhow::Result<()> {
    con.busy_timeout(Duration::from_secs(10))?;
    con.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES(?,?)",
        rusqlite::params![key, v.dumps()],
    )?;
    Ok(())
}

/// `queries.alerts()["data"]["groups"]` 를 돈 값들 — 스냅숏이 없으면 빈 목록. 파이썬 판이 예외를 낼 꼴이면 Err.
pub fn alert_groups(con: &Connection) -> anyhow::Result<Vec<Val>> {
    let payload: Option<Option<String>> = con
        .query_row(
            "SELECT payload FROM snapshot WHERE kind='alerts' ORDER BY base_time DESC LIMIT 1",
            [],
            |r| {
                Ok(match r.get_ref(0)? {
                    ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
                    _ => None,
                })
            },
        )
        .optional()?;
    let Some(p) = payload else {
        return Ok(Vec::new());
    };
    let Some(p) = p else {
        bail!("특보 스냅숏 payload 가 글이 아니다")
    };
    let data = match cpyjson::loads(&p) {
        Ok(v) => v,
        Err(_) => bail!("특보 스냅숏을 읽지 못했다"),
    };
    let Val::Obj(_) = data else {
        bail!("특보 스냅숏 data 가 dict 아님")
    };
    match data.get("groups") {
        Some(Val::List(l)) => Ok(l.clone()),
        Some(Val::Obj(o)) => Ok(o.iter().map(|(k, _)| Val::Str(k.clone())).collect()),
        Some(Val::Str(s)) => Ok(s.chars().map(|c| Val::Str(c.to_string())).collect()),
        _ => bail!("특보 스냅숏 groups 를 돌 수 없다"),
    }
}

/// `g["name"]` 가 글 — 아니면 파이썬 판 예외(Err)
fn gname(g: &Val) -> anyhow::Result<&str> {
    let Val::Obj(_) = g else {
        bail!("특보 묶음이 dict 아님")
    };
    match g.get("name") {
        Some(Val::Str(s)) => Ok(s),
        None => bail!("'name'"),
        Some(_) => bail!("특보 이름이 글 아님"),
    }
}

/// its.hoou — `any(g["name"].startswith("호우") for g in groups)`(앞에서 참이면 뒤는 안 본다).
pub fn hoou(con: &Connection) -> anyhow::Result<bool> {
    for g in alert_groups(con)? {
        if gname(&g)?.starts_with("호우") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// safety.slide_mode — auto(특보 때만) · on(늘)
pub fn slide_mode(con: &Connection) -> anyhow::Result<&'static str> {
    let d = setting_dict(con, "sd_slide")?;
    Ok(match d.get("mode") {
        Some(Val::Str(s)) if s == "on" => "on",
        _ => "auto",
    })
}

/// safety.slide_why — 산사태를 지금 받는 까닭, 받지 않으면 None.
pub fn slide_why(con: &Connection) -> anyhow::Result<Option<String>> {
    if slide_mode(con)? == "on" {
        return Ok(Some("늘 받기(수동)".into()));
    }
    slide_why_auto(con)
}

/// slide_why 의 특보 갈래 — 경남에 호우 · 태풍 특보(바다 빼고)가 있으면 '호우주의보 · … 중'.
pub fn slide_why_auto(con: &Connection) -> anyhow::Result<Option<String>> {
    let mut hit: Vec<String> = Vec::new();
    for g in alert_groups(con)? {
        let sea = dget(&g, "sea")
            .map_err(anyhow::Error::msg)?
            .is_some_and(Val::truthy);
        if sea {
            continue;
        }
        let n = gname(&g)?;
        if n.starts_with("호우") || n.starts_with("태풍") {
            hit.push(n.to_owned());
        }
    }
    hit.sort();
    hit.dedup();
    Ok((!hit.is_empty()).then(|| format!("{} 중", hit.join(" · "))))
}

/// 특보를 오래 확인하지 못했으면 그 글('특보를 12.26. 17:18 뒤로 받지 못함') — 마지막 스냅숏이 '없음' 이어도 지금은 모른다.
/// 이때 지하차도(its.rs `turn`)는 마지막 특보가 무엇이든 한 시간에 한 번 받는다. 산사태(safety.rs `slide_now`)는 마지막 특보가 호우 · 태풍이거나
/// '늘 받기' 면 앞처럼 제 주기로, 그 밖에는 멈추지 않고 한 시간에 한 번 받는다. 확인한 때를 못 읽으면 앞처럼 스냅숏을 믿는다
pub fn alert_late(con: &Connection, now: NaiveDateTime) -> Option<String> {
    let age = match crate::alertage::age(con, now) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!(error = %e, "특보를 마지막으로 확인한 때를 읽지 못했다");
            return None;
        }
    };
    age.late.then(|| match age.at() {
        Some(at) => format!("특보를 {at} 뒤로 받지 못함"),
        None => "특보를 받은 적 없음".to_owned(),
    })
}

/// 특보가 풀린 뒤에도 산사태를 받는 동안(시간) — 산사태는 비가 그친 뒤 하루 이틀 사이에도 난다. 이때는 한 시간에 한 번
pub const SLIDE_AFTER_H: i64 = 48;
pub const SLIDE_AFTER_EVERY: i64 = 60;

/// 호우 · 태풍 특보가 풀린 지 48시간 안이면 그 까닭 — 1분마다 남는 특보 스냅숏에서 찾는다. 지금 걸려 있으면 [`slide_why_auto`] 가 먼저다
pub fn slide_after(con: &Connection, now: NaiveDateTime) -> anyhow::Result<Option<String>> {
    let cut = (now - chrono::Duration::hours(SLIDE_AFTER_H))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let mut st = con.prepare(
        "SELECT payload, MAX(base_time) AS t FROM snapshot
           WHERE kind='alerts' AND base_time >= ? AND (payload LIKE '%호우%' OR payload LIKE '%태풍%')
           GROUP BY payload ORDER BY t DESC",
    )?;
    let rows = st
        .query_map([cut], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for p in rows {
        // 예비특보 · 바다 특보만 든 것은 건너뛴다. 못 읽는 것도(까닭 하나 때문에 받기를 멈추지 않는다)
        let Ok(data) = cpyjson::loads(&p) else {
            continue;
        };
        let Some(Val::List(groups)) = data.get("groups") else {
            continue;
        };
        let mut hit: Vec<&str> = groups
            .iter()
            .filter(|g| !g.get("sea").is_some_and(Val::truthy))
            .filter_map(|g| gname(g).ok())
            .filter(|n| n.starts_with("호우") || n.starts_with("태풍"))
            .collect();
        hit.sort_unstable();
        hit.dedup();
        if !hit.is_empty() {
            return Ok(Some(format!(
                "{} 해제 뒤 {SLIDE_AFTER_H}시간(한 시간마다)",
                hit.join(" · ")
            )));
        }
    }
    Ok(None)
}

/// `content` 목록의 dict 들 — 파이썬 판 river._rows.
pub fn content_rows(body: &Val) -> Vec<Val> {
    match body.get("content") {
        Some(Val::List(l)) => l
            .iter()
            .filter(|x| matches!(x, Val::Obj(_)))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// 상태 JSON 응답 — 끝없는 수(NaN · inf)가 있으면 파이썬 판처럼 500(JSONResponse allow_nan=False → ServerErrorMiddleware:
/// 글 응답, 보안 머리 없음).
pub fn respond(v: &Val) -> Response {
    if crate::tide::finite(v) {
        return crate::ported::stamp(
            (
                [(axum::http::header::CONTENT_TYPE, "application/json")],
                v.dumps(),
            )
                .into_response(),
        );
    }
    let mut res = (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )],
        "Internal Server Error",
    )
        .into_response();
    res.headers_mut()
        .insert("x-gn-by", axum::http::HeaderValue::from_static("rust"));
    res
}

// ── 주기 · 시험 문 ──────────────────────────────────────────────────

/// 파이썬 판 스케줄러처럼 — 처음 `first` 초 뒤, 그다음 `every` 초마다. 받는 곳이 server · mix 면 건너뛴다(sched.pause).
pub fn schedule<F, Fut>(what: &'static str, db: Db, first: u64, every: u64, run: F)
where
    F: Fn() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(first)).await;
        loop {
            let started = tokio::time::Instant::now();
            let db2 = db.clone();
            let local = tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
                Ok(setting::origin_local(&db2.open()?)?)
            })
            .await;
            match local {
                Ok(Ok(true)) => run().await,
                Ok(Ok(false)) => tracing::info!(what, "받는 곳이 server · mix 라 수집하지 않는다"),
                _ => tracing::warn!(what, "설정을 못 읽어 이번 수집을 건너뛴다"),
            }
            tokio::time::sleep_until(started + Duration::from_secs(every.max(1))).await;
        }
    });
}

/// 세 스위치를 읽어 켠다(main) — 켠 것은 각 `SWITCH` 에, 스케줄러도 띄운다.
pub fn start(db: Option<&Db>, writes: bool) -> anyhow::Result<()> {
    let get = |k: &str| std::env::var(k).ok();
    let river = crate::river::River::new(&get, db.cloned(), writes)?;
    let its = crate::its::Its::new(&get, db.cloned(), writes)?;
    let safety = crate::safety::Safety::new(&get, db.cloned(), writes)?;
    if its.is_some() && river.is_none() {
        bail!(
            "GN_ITS=1 은 GN_RIVER=1 과 같이 켠다 — ITS 상태(road)는 /api/river 에만 나간다(파이썬 판 키를 지웠으면 그 판 road 는 비어 있다)"
        );
    }
    match river {
        Some(r) => {
            tracing::warn!(
                cutover = r.cutover,
                "하천 스위치 켜짐(GN_RIVER=1) — /api/river 를 Rust 가 답하고 홍수통제소를 따로 부른다"
            );
            let r = Arc::new(r);
            let _ = crate::river::SWITCH.set(r.clone());
            r.start();
        }
        None => tracing::info!("하천 스위치 꺼짐 — /api/river 는 파이썬 판으로 넘긴다"),
    }
    match its {
        Some(r) => {
            tracing::warn!(
                "ITS 스위치 켜짐(GN_ITS=1, 갈아타기 전용) — 지하차도 침수 경보를 Rust 가 받고 its_calls 를 쓴다"
            );
            let r = Arc::new(r);
            let _ = crate::its::SWITCH.set(r.clone());
            r.start();
        }
        None => tracing::info!("ITS 스위치 꺼짐"),
    }
    match safety {
        Some(r) => {
            tracing::warn!(
                "산사태 · 저수지 스위치 켜짐(GN_SAFETY=1, 갈아타기 전용) — /api/safety 를 Rust 가 답하고 sd_calls_* 를 쓴다"
            );
            let r = Arc::new(r);
            let _ = crate::safety::SWITCH.set(r.clone());
            r.start();
        }
        None => tracing::info!("산사태 · 저수지 스위치 꺼짐 — /api/safety 는 파이썬 판으로 넘긴다"),
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
