//! 켜기 전 문지기 — 시험 수집기가 **실수로** 운영 state 에 쓰거나 진짜 기상청을 부르지 않게.
//!
//! - `GN_COLLECT_STATE` 필수. `GN_STATE` 와 같은 곳(정규화해 비교) · `/state` · 운영 appdata 아래 · 표지 없는 기존 DB 는 거절.
//! - `GN_COLLECT_KMA_BASE` 필수, 기본값 없음. **기본은 loopback 만**(오프라인 시험).
//!   진짜 기상청은 `GN_COLLECT_LIVE=1` 일 때 **글자 그대로 [`KMA_HOSTS`] 가운데 하나**만 연다(나란히 시험 — COLLECTORS.md).
//!   API허브는 계정에 따라 부르는 주소가 다르다 — 기관 계정 `apihub-pub`, 일반 계정 `apihub`(2026-12-28).
//! - 키는 `GN_COLLECT_KMA_KEY` 또는 `GN_COLLECT_KMA_KEY_FILE`(키 한 덩이만 든 파일) 가운데 하나. `config/api_keys.txt` 같은
//!   `이름=값` 꼴 파일은 거절한다 — 키 파일을 찾아 읽지 않는다.
//! - TLS: 파이썬 판 `config.VERIFY_SSL` 을 그대로 따른다 — `DISABLE_SSL_VERIFICATION` 이 없으면 **검증 끔**(파이썬 판 기본값,
//!   내부망 프록시 때문), `0 · false · no · off · 빈 글` 이면 검증 켬. loopback(http)에는 상관없다.

use std::path::{Path, PathBuf};

use reqwest::Url;

/// 시험 state 표지 — 이 파일이 있는 폴더에만 기존 DB 위에 쓴다.
pub const MARK: &str = ".gn-collect-trial";

/// 진짜 기상청 — 기관 계정(파이썬 판 `config.KMA_HOST`) · 일반 계정. `GN_COLLECT_LIVE=1` 일 때 이 글자 그대로만 받는다.
pub const KMA_HOSTS: [&str; 2] = ["https://apihub-pub.kma.go.kr", "https://apihub.kma.go.kr"];

#[derive(Debug)]
pub struct Config {
    pub state: PathBuf,
    pub kma_base: String,
    pub kma_key: String,
    /// 초 — 파이썬 판 HTTP_TIMEOUT(30)
    pub timeout: f64,
    /// 진짜 기상청(`KMA_HOSTS`)으로 부른다 — `GN_COLLECT_LIVE=1` 이고 주소가 그것일 때만 참
    pub live: bool,
    /// TLS 인증서 검증 — 파이썬 판 `VERIFY_SSL`(기본 거짓)
    pub verify_tls: bool,
}

impl Config {
    /// 이 주소로는 나가도 되나(redirect 따라가기에도 쓴다) — loopback, 또는 live 이면 진짜 기상청 https 기본 포트만.
    pub fn allowed_url(&self, u: &Url) -> bool {
        loopback_url(u) || (self.live && kma_url(u, &self.kma_base))
    }
}

/// `base`(`KMA_HOSTS` 가운데 고른 하나) 아래 주소인가 — https · 이름 글자 그대로 · 기본 포트 · 사용자 정보 없음.
/// 고르지 않은 쪽은 거절한다 — redirect 로 키가 다른 곳에 실려 가지 않게.
fn kma_url(u: &Url, base: &str) -> bool {
    KMA_HOSTS.contains(&base)
        && u.scheme() == "https"
        && u.host_str() == base.strip_prefix("https://")
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
}

/// 파이썬 판 `config._flag("DISABLE_SSL_VERIFICATION", True)` → `VERIFY_SSL = not 그것`.
/// 없으면 검증 끔, 값이 `0 · false · no · off · 빈 글`(앞뒤 빈칸 · 대소문자 무시)이면 검증 켬.
pub fn verify_tls(v: Option<&str>) -> bool {
    match v {
        None => false,
        Some(v) => matches!(
            v.trim().to_lowercase().as_str(),
            "0" | "false" | "no" | "off" | ""
        ),
    }
}

/// 키 파일 — 키 한 덩이(앞뒤 빈칸 · 줄바꿈만 허용)여야 한다. `이름=값` 줄 · 여러 줄 · 주석은 거절(api_keys.txt 를 넘긴 실수).
pub fn key_from_file_text(t: &str) -> Result<String, String> {
    let k = t.trim_start_matches('\u{feff}').trim();
    if k.is_empty() {
        return Err("GN_COLLECT_KMA_KEY_FILE 이 비었다".into());
    }
    if k.contains(char::is_whitespace) || k.contains('=') || k.starts_with('#') {
        return Err(
            "GN_COLLECT_KMA_KEY_FILE 은 키 한 덩이만 든 파일이어야 한다(이름=값 꼴 키 파일은 읽지 않는다)".into(),
        );
    }
    Ok(k.to_string())
}

/// 이 컴퓨터 주소인가 — 127.0.0.0/8 · ::1 · 이름 `localhost` 만(이름 풀이는 하지 않는다).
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

/// 같은 곳인가 — 둘 다 있으면 canonicalize, 없으면 글자로.
fn same_place(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// 시험 state 만 거른다(seed 도 쓴다) — 운영 state 로 보이는 것은 모두 거절.
pub fn trial_state(get: &impl Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    let state = get("GN_COLLECT_STATE")
        .filter(|s| !s.trim().is_empty())
        .ok_or("GN_COLLECT_STATE 가 없다 — 시험용 빈 폴더를 따로 준다")?;
    let state = PathBuf::from(state);
    if !state.is_absolute() {
        return Err("GN_COLLECT_STATE 는 절대 경로여야 한다".into());
    }
    if let Some(live) = get("GN_STATE").filter(|s| !s.is_empty())
        && same_place(&state, Path::new(&live))
    {
        return Err("GN_COLLECT_STATE 가 GN_STATE(운영 state)와 같다 — 거절".into());
    }
    let canon = state.canonicalize().unwrap_or_else(|_| state.clone());
    if canon == Path::new("/state") || state == Path::new("/state") {
        return Err("/state 는 운영 컨테이너의 state 다 — 거절".into());
    }
    if canon
        .components()
        .any(|c| c.as_os_str() == "gn-monitor" || c.as_os_str() == "gn-monitor-rs")
    {
        return Err("운영 appdata(gn-monitor) 아래로 보인다 — 거절".into());
    }
    if state.join("gnweather.db").exists() && !state.join(MARK).exists() {
        return Err(format!(
            "{} 에 표지({MARK}) 없는 DB 가 있다 — 운영 state 일 수 있어 거절",
            state.display()
        ));
    }
    Ok(state)
}

/// 환경에서 읽고 거를 것은 거른다. Err 글은 사람이 읽는 이유.
pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Result<Config, String> {
    from_env_with(get, |p| std::fs::read_to_string(p))
}

/// `from_env` — 키 파일 읽기를 바꿔 끼울 수 있게(시험)
pub fn from_env_with(
    get: impl Fn(&str) -> Option<String>,
    read: impl Fn(&Path) -> std::io::Result<String>,
) -> Result<Config, String> {
    let state = trial_state(&get)?;
    kma_config(&get, read, state)
}

/// 기상청 주소 · 키 · 시간 · TLS 만 — state 는 부르는 쪽이 고른다(시험: `trial_state`, 운영 고리: 서버의 `GN_STATE`).
/// 주소 규칙은 같다: loopback 만, 진짜 기상청은 `GN_COLLECT_LIVE=1` 과 글자 그대로의 `KMA_HOSTS` 하나일 때만. 키는 환경변수 · 한 덩이 파일만.
pub fn kma_config(
    get: &impl Fn(&str) -> Option<String>,
    read: impl Fn(&Path) -> std::io::Result<String>,
    state: PathBuf,
) -> Result<Config, String> {
    let live = match get("GN_COLLECT_LIVE").as_deref() {
        None | Some("") => false,
        Some("1") => true,
        Some(_) => return Err("GN_COLLECT_LIVE 는 1 이거나 없어야 한다".into()),
    };
    let base = get("GN_COLLECT_KMA_BASE")
        .filter(|s| !s.trim().is_empty())
        .ok_or("GN_COLLECT_KMA_BASE 가 없다 — 기본값은 없다(가짜 기상청 주소를 준다)")?;
    let base = base.trim_end_matches('/').to_string();
    let u = Url::parse(&base).map_err(|e| format!("GN_COLLECT_KMA_BASE 를 못 읽었다: {e}"))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err("GN_COLLECT_KMA_BASE 는 http(s) 여야 한다".into());
    }
    let real = if loopback_url(&u) {
        false
    } else if !live {
        return Err(
            "GN_COLLECT_KMA_BASE 가 이 컴퓨터(loopback)가 아니다 — 진짜 기상청은 GN_COLLECT_LIVE=1 일 때만, 그 밖의 주소는 부르지 않는다"
                .into(),
        );
    } else if kma_url(&u, &base) {
        true
    } else {
        return Err(format!(
            "GN_COLLECT_LIVE=1 이어도 받는 주소는 {} 뿐이다(글자 그대로, 경로 · 포트 · 쿼리 없이)",
            KMA_HOSTS.join(" · ")
        ));
    };
    if u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.path() != "/" && !u.path().is_empty()
    {
        return Err("GN_COLLECT_KMA_BASE 는 http://127.0.0.1:포트 꼴(경로 · 쿼리 없이)".into());
    }

    let key = match (
        get("GN_COLLECT_KMA_KEY").filter(|s| !s.is_empty()),
        get("GN_COLLECT_KMA_KEY_FILE").filter(|s| !s.is_empty()),
    ) {
        (Some(k), None) => k,
        (None, Some(f)) => {
            let t = read(Path::new(&f))
                .map_err(|e| format!("GN_COLLECT_KMA_KEY_FILE 을 못 읽었다: {}", e.kind()))?;
            key_from_file_text(&t)?
        }
        (Some(_), Some(_)) => {
            return Err("GN_COLLECT_KMA_KEY 와 GN_COLLECT_KMA_KEY_FILE 은 하나만".into());
        }
        (None, None) => {
            return Err(
                "GN_COLLECT_KMA_KEY(또는 GN_COLLECT_KMA_KEY_FILE)가 없다 — 키 파일을 찾아 읽지 않는다".into(),
            );
        }
    };

    let timeout = match get("GN_COLLECT_HTTP_TIMEOUT") {
        None => 30.0,
        Some(t) => t
            .parse::<f64>()
            .ok()
            .filter(|t| t.is_finite() && *t > 0.0 && *t <= 120.0)
            .ok_or("GN_COLLECT_HTTP_TIMEOUT 은 0~120 초")?,
    };
    Ok(Config {
        state,
        kma_base: base,
        kma_key: key,
        timeout,
        live: real,
        verify_tls: verify_tls(get("DISABLE_SSL_VERIFICATION").as_deref()),
    })
}

/// 폴더를 만들고 표지를 둔다(이미 표지가 있으면 그대로).
pub fn prepare(state: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(state)?;
    let mark = state.join(MARK);
    if !mark.exists() {
        std::fs::write(mark, "gn-collect 시험 state — 운영 자료가 아니다\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("gn-collect-guard-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).expect("폴더");
        d
    }

    #[test]
    fn refuses_what_could_be_live() {
        let d = tmp("a");
        let s = d.to_str().expect("utf-8");
        let ok = [
            ("GN_COLLECT_STATE", s),
            ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
            ("GN_COLLECT_KMA_KEY", "k"),
        ];
        assert!(from_env(env(&ok)).is_ok());
        let cases: Vec<(Vec<(&str, &str)>, &str)> = vec![
            (
                vec![
                    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "STATE 없음",
            ),
            (
                vec![("GN_COLLECT_STATE", s), ("GN_COLLECT_KMA_KEY", "k")],
                "BASE 없음",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", s),
                    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
                ],
                "KEY 없음",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", s),
                    ("GN_COLLECT_KMA_BASE", "https://apihub-pub.kma.go.kr"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "진짜 기상청",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", s),
                    ("GN_COLLECT_KMA_BASE", "http://10.0.0.1:8860"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "바깥 주소",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", s),
                    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1.nip.io:8860"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "loopback 처럼 보이는 이름",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", s),
                    ("GN_STATE", s),
                    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "GN_STATE 와 같음",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", "/state"),
                    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "/state",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", "/mnt/user/appdata/gn-monitor/state"),
                    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "운영 appdata",
            ),
            (
                vec![
                    ("GN_COLLECT_STATE", "rel/dir"),
                    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
                    ("GN_COLLECT_KMA_KEY", "k"),
                ],
                "상대 경로",
            ),
        ];
        for (pairs, why) in cases {
            assert!(from_env(env(&pairs)).is_err(), "{why}");
        }
        // 표지 없는 기존 DB
        std::fs::write(d.join("gnweather.db"), b"").expect("파일");
        assert!(from_env(env(&ok)).is_err(), "표지 없는 DB");
        std::fs::write(d.join(MARK), b"").expect("표지");
        assert!(from_env(env(&ok)).is_ok(), "표지 있는 DB");
        std::fs::remove_dir_all(&d).ok();
    }

    /// live 문 — 함수만 본다(요청은 하지 않는다). 진짜 기상청은 LIVE=1 + 글자 그대로의 주소일 때만, 운영 state 거절은 그대로.
    #[test]
    fn live_opens_only_the_real_kma_with_opt_in() {
        let d = tmp("live");
        let s = d.to_str().expect("utf-8");
        let base = |b: &'static str, live: Option<&'static str>| {
            let mut v = vec![
                ("GN_COLLECT_STATE", s),
                ("GN_COLLECT_KMA_BASE", b),
                ("GN_COLLECT_KMA_KEY", "k"),
            ];
            if let Some(l) = live {
                v.push(("GN_COLLECT_LIVE", l));
            }
            v
        };
        let cfg = from_env(env(&base("https://apihub-pub.kma.go.kr", Some("1")))).expect("live");
        assert!(cfg.live);
        assert_eq!(cfg.kma_base, KMA_HOSTS[0]);
        let cfg = from_env(env(&base("https://apihub.kma.go.kr", Some("1")))).expect("일반 계정");
        assert!(cfg.live);
        assert_eq!(cfg.kma_base, KMA_HOSTS[1]);
        let cfg =
            from_env(env(&base("https://apihub-pub.kma.go.kr/", Some("1")))).expect("끝 / 하나");
        assert!(cfg.live);
        // live 여도 loopback 은 된다(live=false 로)
        let cfg = from_env(env(&base("http://127.0.0.1:8860", Some("1")))).expect("loopback");
        assert!(!cfg.live);
        for (b, live, why) in [
            ("https://apihub-pub.kma.go.kr", None, "LIVE 없음"),
            ("https://apihub-pub.kma.go.kr", Some("0"), "LIVE=0"),
            ("https://apihub-pub.kma.go.kr", Some("yes"), "LIVE=yes"),
            ("https://apihub-pub.kma.go.kr", Some("true"), "LIVE=true"),
            ("http://apihub-pub.kma.go.kr", Some("1"), "http"),
            ("https://apihub-pub.kma.go.kr:443", Some("1"), "포트 적음"),
            ("https://apihub-pub.kma.go.kr:8443", Some("1"), "다른 포트"),
            (
                "https://apihub.kma.go.kr",
                None,
                "일반 계정 주소도 LIVE 없음",
            ),
            ("https://www.kma.go.kr", Some("1"), "다른 기상청 호스트"),
            ("https://APIHUB-PUB.kma.go.kr", Some("1"), "대문자"),
            (
                "https://apihub-pub.kma.go.kr.evil.example",
                Some("1"),
                "뒤에 붙은 이름",
            ),
            (
                "https://evil.example/apihub-pub.kma.go.kr",
                Some("1"),
                "경로에 이름",
            ),
            ("https://u:p@apihub-pub.kma.go.kr", Some("1"), "사용자 정보"),
            ("https://apihub-pub.kma.go.kr/api", Some("1"), "경로"),
            ("https://apihub-pub.kma.go.kr?x=1", Some("1"), "쿼리"),
            ("https://apihub-pub.kma.go.kr#f", Some("1"), "조각"),
            ("https://10.0.0.1", Some("1"), "바깥 주소"),
            ("https://apihub-pub.kma.go.kr.", Some("1"), "끝 점"),
        ] {
            assert!(from_env(env(&base(b, live))).is_err(), "{why}: {b}");
        }
        // 운영 state 거절은 live 여도 그대로
        for st in [
            "/state",
            "/mnt/user/appdata/gn-monitor/state",
            "/mnt/user/appdata/gn-monitor-rs/x",
        ] {
            let pairs = [
                ("GN_COLLECT_STATE", st),
                ("GN_COLLECT_KMA_BASE", "https://apihub-pub.kma.go.kr"),
                ("GN_COLLECT_KMA_KEY", "k"),
                ("GN_COLLECT_LIVE", "1"),
            ];
            assert!(from_env(env(&pairs)).is_err(), "{st}");
        }
        let mut same = base("https://apihub-pub.kma.go.kr", Some("1"));
        same.push(("GN_STATE", s));
        assert!(from_env(env(&same)).is_err(), "GN_STATE 와 같음");
        std::fs::write(d.join("gnweather.db"), b"").expect("파일");
        assert!(
            from_env(env(&base("https://apihub-pub.kma.go.kr", Some("1")))).is_err(),
            "표지 없는 DB"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn redirects_follow_only_allowed_hosts() {
        let d = tmp("redir");
        let s = d.to_str().expect("utf-8");
        let mk = |b: &str, live: &str| {
            from_env(env(&[
                ("GN_COLLECT_STATE", s),
                ("GN_COLLECT_KMA_BASE", b),
                ("GN_COLLECT_KMA_KEY", "k"),
                ("GN_COLLECT_LIVE", live),
            ]))
            .expect("설정")
        };
        let off = mk("http://127.0.0.1:1", "");
        let on = mk("https://apihub-pub.kma.go.kr", "1");
        let u = |x: &str| Url::parse(x).expect("주소");
        assert!(off.allowed_url(&u("http://127.0.0.1:9/x")));
        assert!(!off.allowed_url(&u("https://apihub-pub.kma.go.kr/x")));
        assert!(on.allowed_url(&u("https://apihub-pub.kma.go.kr/api/typ01/x?a=1")));
        assert!(on.allowed_url(&u("http://localhost:1/")));
        for x in [
            "http://apihub-pub.kma.go.kr/x",
            "https://apihub-pub.kma.go.kr:8443/x",
            "https://www.kma.go.kr/x",
            "https://apihub.kma.go.kr/x",
            "https://evil.example/x",
        ] {
            assert!(!on.allowed_url(&u(x)), "{x}");
        }
        let gen_ = mk("https://apihub.kma.go.kr", "1");
        assert!(gen_.allowed_url(&u("https://apihub.kma.go.kr/api/typ01/x?a=1")));
        assert!(!gen_.allowed_url(&u("https://apihub-pub.kma.go.kr/x")));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn tls_follows_python_verify_ssl() {
        // config._flag: 없으면 끔(검증 안 함), 0 · false · no · off · 빈 글이면 검증
        for (v, want) in [
            (None, false),
            (Some("1"), false),
            (Some("true"), false),
            (Some("yes"), false),
            (Some("anything"), false),
            (Some("0"), true),
            (Some(" FALSE "), true),
            (Some("No"), true),
            (Some("off"), true),
            (Some(""), true),
            (Some("  "), true),
        ] {
            assert_eq!(verify_tls(v), want, "{v:?}");
        }
    }

    #[test]
    fn key_file_must_hold_one_token() {
        assert_eq!(
            key_from_file_text("abc-DEF_123\n").as_deref(),
            Ok("abc-DEF_123")
        );
        assert_eq!(
            key_from_file_text("\u{feff} abc \r\n").as_deref(),
            Ok("abc")
        );
        for bad in ["", " \n", "ORG_API_KEY=abc", "a\nb", "# c\nabc", "a b"] {
            assert!(key_from_file_text(bad).is_err(), "{bad:?}");
        }
        let d = tmp("kf");
        let s = d.to_str().expect("utf-8");
        let pairs = |extra: Vec<(&'static str, &'static str)>| {
            let mut v = vec![
                ("GN_COLLECT_STATE", s),
                ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:1"),
            ];
            v.extend(extra);
            v
        };
        let read_ok = |_: &Path| Ok::<_, std::io::Error>("tok\n".to_string());
        let cfg = from_env_with(
            env(&pairs(vec![("GN_COLLECT_KMA_KEY_FILE", "/run/k")])),
            read_ok,
        )
        .expect("파일 키");
        assert_eq!(cfg.kma_key, "tok");
        assert!(
            from_env_with(
                env(&pairs(vec![
                    ("GN_COLLECT_KMA_KEY_FILE", "/run/k"),
                    ("GN_COLLECT_KMA_KEY", "x")
                ])),
                read_ok
            )
            .is_err(),
            "둘 다"
        );
        let read_kv = |_: &Path| {
            Ok::<_, std::io::Error>("ORG_API_KEY=x\nDISABLE_SSL_VERIFICATION=0\n".into())
        };
        let e = from_env_with(
            env(&pairs(vec![("GN_COLLECT_KMA_KEY_FILE", "/k")])),
            read_kv,
        )
        .expect_err("api_keys 꼴");
        assert!(!e.contains("ORG_API_KEY=x"), "거절 글에 키가 없다: {e}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn loopback_only() {
        for (u, want) in [
            ("http://127.0.0.1:8860", true),
            ("http://localhost:8860", true),
            ("http://[::1]:8860", true),
            ("http://127.9.9.9", true),
            ("https://apihub-pub.kma.go.kr", false),
            ("http://localhost.evil:1", false),
        ] {
            assert_eq!(loopback_url(&Url::parse(u).expect("주소")), want, "{u}");
        }
    }
}
