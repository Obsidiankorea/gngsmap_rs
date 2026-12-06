//! 바깥 호출 스위치 — 보고서 서버(jaenan) · 텔레그램을 Rust 가 직접 부르는 것(4단계 보고서 창).
//!
//! **기본은 꺼짐.** `GN_REPORTS=1`(정확히 이 글)일 때만 켜지고, 꺼져 있으면 이 파일의 어떤 코드도 바깥을 부르지
//! 않는다 — 보고서 창 경로는 오늘처럼 전부 파이썬 판으로 간다(`reports::tests`).
//!
//! 켤 때 필요한 것(기본값 없음 — 키 파일은 읽지 않는다):
//! - `GN_REPORT_URL` — 보고서 서버 주소(경로 · 쿼리 없이). **loopback 만**, 갈아타기 때는 `GN_REPORT_LIVE=1` 이면 아무 http(s) 주인
//!   (파이썬 판 기본 `JAENAN_URL` 이 Tailscale 주소라 글자를 박지 않는다).
//! - `GN_REPORT_TOKEN` — 보고서 서버 토큰(Bearer).
//! - `GN_PUBLIC_URL` — 태풍 브리핑 공개 링크 앞(파이썬 판 share.base, 그 판 기본 https://gisang.day 를 Rust 는 두지 않는다).
//! - 텔레그램(골라서): `GN_TG_API` · `GN_TG_TOKEN` · `GN_TG_CHAT` 셋이 다 있거나 다 없어야 한다. `GN_TG_API` 도 loopback 만,
//!   진짜는 `GN_TG_LIVE=1` 과 글자 그대로의 `https://api.telegram.org`(watch.rs 와 같은 규칙).
//!
//! 토큰은 로그 · 응답 · 오류 글에 내지 않는다(`mask`). `Debug` 를 일부러 붙이지 않았다.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use reqwest::Url;
use serde_json::Value;

/// 이 컴퓨터 주소인가 — 127.0.0.0/8 · ::1 · 이름 `localhost` 만(이름 풀이는 하지 않는다). collect/guard.rs 와 같은 규칙.
pub fn loopback_url(u: &Url) -> bool {
    let Some(h) = u.host_str() else {
        return false;
    };
    let bare = h.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return ip.is_loopback();
    }
    h.eq_ignore_ascii_case("localhost")
}

/// 진짜 텔레그램 — 파이썬 판 reports.send_tg 에 박힌 주소(watch.rs `TG_LIVE` 와 같은 글)
pub const TG_LIVE: &str = "https://api.telegram.org";

/// loopback 밖을 허락하는 길(갈아타기 — 파이썬 판을 끈 뒤 Rust 가 진짜 서버를 부른다)
#[derive(Clone, Copy)]
enum Live {
    /// `{0}=1` 이면 아무 http(s) 주인(보고서 서버 — 집 망 · Tailscale 주소라 글자를 박을 수 없다)
    AnyHost(&'static str),
    /// `{0}=1` 이고 글자 그대로 `{1}` 일 때만(텔레그램)
    Exact(&'static str, &'static str),
}

/// `http://127.0.0.1:포트` 꼴의 주소 — 끝 `/` 는 뗀다. loopback 밖은 `live` 가 허락할 때만.
fn base(
    get: &impl Fn(&str) -> Option<String>,
    key: &str,
    live: Live,
) -> anyhow::Result<Option<String>> {
    let Some(raw) = get(key).filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let raw = raw.trim_end_matches('/').to_owned();
    let u = Url::parse(&raw).map_err(|e| anyhow::anyhow!("{key} 를 못 읽었다: {e}"))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        bail!("{key} 는 http(s) 여야 한다");
    }
    let on = |v: &str| get(v).as_deref() == Some("1");
    let allowed = loopback_url(&u)
        || match live {
            Live::AnyHost(v) => on(v),
            Live::Exact(v, exact) => on(v) && raw == exact,
        };
    if !allowed {
        match live {
            Live::AnyHost(v) => bail!(
                "{key} 가 이 컴퓨터(loopback)가 아니다 — 진짜 서버는 {v}=1 과 같이(갈아타기 전용)"
            ),
            Live::Exact(v, exact) => bail!(
                "{key} 가 이 컴퓨터(loopback)가 아니다 — 진짜 주소는 {v}=1 과 글자 그대로의 {exact} 일 때만"
            ),
        }
    }
    if u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.path() != "/"
    {
        bail!("{key} 는 http://127.0.0.1:포트 꼴(경로 · 쿼리 없이)");
    }
    Ok(Some(raw))
}

/// 머리글에 실을 수 있는 비밀 값.
fn secret(get: &impl Fn(&str) -> Option<String>, key: &str) -> anyhow::Result<Option<String>> {
    let Some(v) = get(key).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if v.chars().any(|c| c.is_control() || c == ' ') {
        bail!("{key} 에 공백 · 제어 글자가 있다");
    }
    Ok(Some(v))
}

pub struct Tg {
    pub api: String,
    pub token: String,
    pub chat: String,
}

/// 켜졌을 때의 설정과 HTTP 연결.
pub struct Outbound {
    pub report: String,
    pub token: String,
    pub public_url: String,
    pub tg: Option<Tg>,
    /// 파이썬 판 httpx.Client(timeout=1500) — 보고서 만들기 · 파일 받기
    pub long: reqwest::Client,
    /// 파이썬 판 _jaenan(timeout=30) — 문구 · 로고
    pub short: reqwest::Client,
    /// progress(timeout=4)
    pub quick: reqwest::Client,
    /// 텔레그램(timeout=60)
    pub tg_client: reqwest::Client,
    /// 파이썬 판 reports._PH — 문구 후보 5분
    pub phrases: Mutex<Option<(Instant, Value)>>,
    /// 17시 대기 스위치(`GN_REPORTS_TICK=1`) — Rust 가 대기 걸기 · 풀기와 1분 스케줄러를 맡는다(쓰기 스위치도 있어야 뜬다)
    pub tick: bool,
}

/// httpx 의 Timeout(n) 처럼 연결 · 읽기마다 n 초(전체가 아니다). 리다이렉트는 따라가지 않고(httpx 기본),
/// 환경의 프록시도 쓰지 않는다(loopback 만 부른다).
fn client(secs: u64) -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(secs))
        .read_timeout(Duration::from_secs(secs))
        .build()?)
}

impl Outbound {
    /// `GN_REPORTS=1` 이 아니면 Ok(None). 켰는데 필요한 것이 없거나 loopback 이 아니거나 시연판이면 **뜨지 않는다**.
    pub fn from_env() -> anyhow::Result<Option<Arc<Self>>> {
        let demo = ["GN_DEMO", "GN_SNAP"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
        Self::new(|k| std::env::var(k).ok(), demo)
    }

    pub fn new(
        get: impl Fn(&str) -> Option<String>,
        demo: bool,
    ) -> anyhow::Result<Option<Arc<Self>>> {
        let tick = get("GN_REPORTS_TICK").as_deref() == Some("1");
        if get("GN_REPORTS").as_deref() != Some("1") {
            if tick {
                bail!("GN_REPORTS_TICK=1 은 GN_REPORTS=1 과 같이 켠다");
            }
            return Ok(None);
        }
        if demo {
            bail!("GN_REPORTS=1 은 시연판(GN_DEMO · GN_SNAP)에서 쓰지 않는다");
        }
        let report = base(&get, "GN_REPORT_URL", Live::AnyHost("GN_REPORT_LIVE"))?
            .context("GN_REPORTS=1 인데 GN_REPORT_URL 이 없다 — 기본값은 없다")?;
        let token = secret(&get, "GN_REPORT_TOKEN")?
            .context("GN_REPORTS=1 인데 GN_REPORT_TOKEN 이 없다 — 키 파일은 읽지 않는다")?;
        let public_url = get("GN_PUBLIC_URL")
            .filter(|s| !s.trim().is_empty())
            .context(
                "GN_REPORTS=1 인데 GN_PUBLIC_URL(태풍 브리핑 링크 앞) 이 없다 — 기본값은 없다",
            )?;
        let pu = Url::parse(&public_url).context("GN_PUBLIC_URL 을 못 읽었다")?;
        if pu.scheme() != "http" && pu.scheme() != "https" {
            bail!("GN_PUBLIC_URL 은 http(s) 여야 한다");
        }
        let tg = match (
            base(&get, "GN_TG_API", Live::Exact("GN_TG_LIVE", TG_LIVE))?,
            secret(&get, "GN_TG_TOKEN")?,
            secret(&get, "GN_TG_CHAT")?,
        ) {
            (None, None, None) => None,
            (Some(api), Some(token), Some(chat)) => Some(Tg { api, token, chat }),
            _ => bail!("텔레그램은 GN_TG_API · GN_TG_TOKEN · GN_TG_CHAT 셋이 다 있어야 한다"),
        };
        Ok(Some(Arc::new(Self {
            report,
            token,
            public_url: public_url.trim_end_matches('/').to_owned(),
            tg,
            long: client(1500)?,
            short: client(30)?,
            quick: client(4)?,
            tg_client: client(60)?,
            phrases: Mutex::new(None),
            tick,
        })))
    }

    /// 파이썬 판 reports._mask — 오류 글에서 토큰을 지운다.
    pub fn mask(&self, text: &str) -> String {
        let mut t = text.to_owned();
        let tg = self.tg.as_ref().map(|t| t.token.as_str());
        for v in [Some(self.token.as_str()), tg].into_iter().flatten() {
            if !v.is_empty() {
                t = t.replace(v, "***");
            }
        }
        t
    }

    pub fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }
}

/// 파이썬 판이 오류 글에 넣는 `f"{type(e).__name__}: {e}"`(httpx) — 흔한 셋만 같은 글로, 나머지는 가까운 이름으로.
pub fn httpx_text(e: &reqwest::Error) -> String {
    use std::error::Error as _;
    let mut src = e.source();
    let mut refused = false;
    while let Some(s) = src {
        if let Some(io) = s.downcast_ref::<std::io::Error>()
            && io.kind() == std::io::ErrorKind::ConnectionRefused
        {
            refused = true;
        }
        src = s.source();
    }
    if e.is_timeout() {
        if e.is_connect() {
            "ConnectTimeout: timed out".into()
        } else {
            "ReadTimeout: timed out".into()
        }
    } else if refused {
        "ConnectError: [Errno 111] Connection refused".into()
    } else if e.is_connect() {
        "ConnectError: 연결하지 못했다".into()
    } else {
        "RemoteProtocolError: Server disconnected without sending a response.".into()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| m.get(k).cloned()
    }

    const OK: [(&str, &str); 4] = [
        ("GN_REPORTS", "1"),
        ("GN_REPORT_URL", "http://127.0.0.1:8881"),
        ("GN_REPORT_TOKEN", "tok"),
        ("GN_PUBLIC_URL", "http://share.invalid"),
    ];

    #[test]
    fn off_unless_exactly_one() {
        for s in ["", "0", "true", "yes", " 1", "1 "] {
            let mut p = OK.to_vec();
            p[0] = ("GN_REPORTS", s);
            assert!(Outbound::new(env(&p), false).unwrap().is_none(), "{s:?}");
        }
        assert!(Outbound::new(env(&OK[1..]), false).unwrap().is_none());
        // 꺼져 있으면 나머지가 이상해도 상관없다(읽지도 않는다)
        assert!(
            Outbound::new(env(&[("GN_REPORT_URL", "https://gisang.day")]), false)
                .unwrap()
                .is_none()
        );
        let on = Outbound::new(env(&OK), false).unwrap().unwrap();
        assert!(on.tg.is_none());
        assert_eq!(on.report, "http://127.0.0.1:8881");
    }

    #[test]
    fn refuses_what_could_be_live() {
        let with = |k: &'static str, v: &'static str| {
            let mut p: Vec<(&str, &str)> = OK.iter().filter(|(x, _)| *x != k).copied().collect();
            if !v.is_empty() {
                p.push((k, v));
            }
            p
        };
        for (k, v, why) in [
            ("GN_REPORT_URL", "", "주소 없음"),
            (
                "GN_REPORT_URL",
                "http://100.106.116.92:8765",
                "진짜 보고서 서버",
            ),
            ("GN_REPORT_URL", "https://gisang.day", "바깥 이름"),
            (
                "GN_REPORT_URL",
                "http://127.0.0.1.nip.io:8765",
                "loopback 처럼 보이는 이름",
            ),
            ("GN_REPORT_URL", "http://127.0.0.1:8765/api", "경로"),
            ("GN_REPORT_URL", "http://user@127.0.0.1:8765", "사용자"),
            ("GN_REPORT_URL", "ftp://127.0.0.1", "http 아님"),
            ("GN_REPORT_TOKEN", "", "토큰 없음"),
            ("GN_REPORT_TOKEN", "a\nb", "줄바꿈 토큰"),
            ("GN_PUBLIC_URL", "", "공개 주소 없음"),
        ] {
            assert!(Outbound::new(env(&with(k, v)), false).is_err(), "{why}");
        }
        assert!(Outbound::new(env(&OK), true).is_err(), "시연판");
        let mut tg = OK.to_vec();
        tg.push(("GN_TG_TOKEN", "t"));
        assert!(Outbound::new(env(&tg), false).is_err(), "텔레그램 일부만");
        tg.push(("GN_TG_CHAT", "c"));
        tg.push(("GN_TG_API", "https://api.telegram.org"));
        assert!(Outbound::new(env(&tg), false).is_err(), "진짜 텔레그램");
        tg.pop();
        tg.push(("GN_TG_API", "http://[::1]:8882/"));
        let on = Outbound::new(env(&tg), false).unwrap().unwrap();
        assert_eq!(on.tg.as_ref().unwrap().api, "http://[::1]:8882");
    }

    #[test]
    fn live_only_with_switch() {
        // 보고서 서버 — GN_REPORT_LIVE=1 이면 집 망 · Tailscale 주소도(경로 · 사용자는 여전히 거절)
        let mut p = OK.to_vec();
        p[1] = ("GN_REPORT_URL", "http://100.106.116.92:8765");
        assert!(Outbound::new(env(&p), false).is_err());
        p.push(("GN_REPORT_LIVE", "1"));
        let on = Outbound::new(env(&p), false).unwrap().unwrap();
        assert_eq!(on.report, "http://100.106.116.92:8765");
        p[1] = ("GN_REPORT_URL", "http://100.106.116.92:8765/api");
        assert!(Outbound::new(env(&p), false).is_err(), "경로");
        p[1] = ("GN_REPORT_URL", "http://u@100.106.116.92:8765");
        assert!(Outbound::new(env(&p), false).is_err(), "사용자");
        // 텔레그램 — GN_TG_LIVE=1 과 글자 그대로만
        let mut tg = OK.to_vec();
        tg.extend([
            ("GN_TG_TOKEN", "t"),
            ("GN_TG_CHAT", "c"),
            ("GN_TG_LIVE", "1"),
        ]);
        for bad in [
            "http://api.telegram.org",
            "https://api.telegram.org.evil",
            "https://example.org",
        ] {
            let mut t = tg.clone();
            t.push(("GN_TG_API", bad));
            assert!(Outbound::new(env(&t), false).is_err(), "{bad}");
        }
        tg.push(("GN_TG_API", "https://api.telegram.org/"));
        let on = Outbound::new(env(&tg), false).unwrap().unwrap();
        assert_eq!(on.tg.as_ref().unwrap().api, TG_LIVE);
        // GN_REPORT_LIVE 는 텔레그램을 풀지 않는다
        let mut t = OK.to_vec();
        t.extend([
            ("GN_TG_TOKEN", "t"),
            ("GN_TG_CHAT", "c"),
            ("GN_REPORT_LIVE", "1"),
            ("GN_TG_API", "https://api.telegram.org"),
        ]);
        assert!(Outbound::new(env(&t), false).is_err());
    }

    #[test]
    fn masks_both_tokens() {
        let mut p = OK.to_vec();
        p.extend([
            ("GN_TG_API", "http://127.0.0.1:1"),
            ("GN_TG_TOKEN", "TGSECRET"),
            ("GN_TG_CHAT", "9"),
        ]);
        let on = Outbound::new(env(&p), false).unwrap().unwrap();
        assert_eq!(on.mask("a tok b TGSECRET c"), "a *** b *** c");
    }
}
