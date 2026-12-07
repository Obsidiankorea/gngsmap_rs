//! 날씨누리(www.weather.go.kr) 그림 — 보고서 서버(재난상황보고서)가 직접 받던 것을 대시보드가 모아 둔다(docs/REPORT-DATA.md).
//!
//! - 특보 · 예비특보 지도: `/w/wnuri-fct2021/weather/warning.do` 조각에서 지금 그림 이름(`wrn/img/KTKO50_{발표}_108_109[b].png`)을
//!   읽고 `/w/repositary/image/{경로}` 를 받는다(보고서 서버 `nuri_images.py` 와 같은 길). 날씨누리는 **지금 것만** 주므로
//!   이름이 바뀔 때마다 한 장씩 쌓으면 지난 시각의 지도도 낼 수 있다(보고서 서버는 지금까지 과거 재현에 못 썼다).
//! - 날씨해설(단기 전망) 그림: `/w/special-report/list.do?stn=159&kind=cmt` 의 가장 새 '/ 단기 전망' 번호 →
//!   `/w/repositary/image/wrn_img/fax_wcmt_{발표}_{stn}_{번호}_1.png`(보고서 서버 `server/climate.py 해설그림`).
//! - 받은 그림은 DB `nuri_img` 에 이름째로(이미 있으면 다시 받지 않는다). 7일 · 300장 넘는 것은 지운다.
//!
//! 켜기(운영 수집 고리 `GN_COLLECT_ALL=1` 안에서만): `GN_COLLECT_NURI_BASE` — 없으면 이 수집기는 돌지 않는다.
//! 기본은 loopback 만, 진짜 날씨누리는 `GN_COLLECT_LIVE=1` 과 글자 그대로 [`NURI_HOST`] 일 때만(기상청 주소와 같은 규칙).
//! 키가 없다(공개 누리집). 기상청 API허브 호출 수에는 들지 않는다 — 10분마다 목록 2번 + 바뀐 그림만.

use std::time::Duration;

use chrono::{NaiveDateTime, TimeDelta};
use reqwest::{Url, redirect};
use rusqlite::{OptionalExtension, params};

use crate::{Fail, guard, py, store::Store, text};

/// 진짜 날씨누리 — `GN_COLLECT_LIVE=1` 일 때 이 글자 그대로만 받는다.
pub const NURI_HOST: &str = "https://www.weather.go.kr";
const NURI_HOSTNAME: &str = "www.weather.go.kr";
/// collect_log · 상태 파일 이름
pub const KIND: &str = "nuri";
/// 주기(초) — 설정 `intervals` 밖(화면 주기 설정에 없다). 특보 지도는 특보가 바뀔 때만, 해설은 하루 두 번 바뀐다
pub const EVERY_SECS: u64 = 600;
pub const WARNING_PAGE: &str = "/w/wnuri-fct2021/weather/warning.do";
pub const IMAGE_BASE: &str = "/w/repositary/image/";
/// 날씨해설 지점 — 부산지방기상청(경남 담당)
pub const CMT_STN: &str = "159";
/// 둘 것 — 날 수 · 장 수
pub const KEEP_DAYS: i64 = 7;
pub const KEEP_MAX: i64 = 300;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";

#[derive(Debug, Clone, PartialEq)]
pub struct Conf {
    pub base: String,
    pub live: bool,
    pub verify_tls: bool,
    pub timeout: f64,
}

/// 환경 → 설정. `GN_COLLECT_NURI_BASE` 가 없거나 비면 Ok(None)(이 수집기 꺼짐).
pub fn config(get: &impl Fn(&str) -> Option<String>) -> Result<Option<Conf>, String> {
    let Some(base) = get("GN_COLLECT_NURI_BASE").filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let live = match get("GN_COLLECT_LIVE").as_deref() {
        None | Some("") => false,
        Some("1") => true,
        Some(_) => return Err("GN_COLLECT_LIVE 는 1 이거나 없어야 한다".into()),
    };
    let base = base.trim_end_matches('/').to_string();
    let u = Url::parse(&base).map_err(|e| format!("GN_COLLECT_NURI_BASE 를 못 읽었다: {e}"))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return Err("GN_COLLECT_NURI_BASE 는 http(s) 여야 한다".into());
    }
    if u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || (u.path() != "/" && !u.path().is_empty())
    {
        return Err("GN_COLLECT_NURI_BASE 는 http://127.0.0.1:포트 꼴(경로 · 쿼리 없이)".into());
    }
    let real = if guard::loopback_url(&u) {
        false
    } else if live && base == NURI_HOST && nuri_url(&u) {
        true
    } else {
        return Err(format!(
            "GN_COLLECT_NURI_BASE 가 이 컴퓨터(loopback)가 아니다 — 진짜 날씨누리는 GN_COLLECT_LIVE=1 과 글자 그대로의 {NURI_HOST} 일 때만"
        ));
    };
    let timeout = match get("GN_COLLECT_HTTP_TIMEOUT") {
        None => 30.0,
        Some(t) => t
            .parse::<f64>()
            .ok()
            .filter(|t| t.is_finite() && *t > 0.0 && *t <= 120.0)
            .ok_or("GN_COLLECT_HTTP_TIMEOUT 은 0~120 초")?,
    };
    Ok(Some(Conf {
        base,
        live: real,
        verify_tls: guard::verify_tls(get("DISABLE_SSL_VERIFICATION").as_deref()),
        timeout,
    }))
}

/// 진짜 날씨누리 주소인가 — https · 이름 글자 그대로 · 기본 포트 · 사용자 정보 없음.
fn nuri_url(u: &Url) -> bool {
    u.scheme() == "https"
        && u.host_str() == Some(NURI_HOSTNAME)
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
}

/// 날씨누리 HTTP — 같은 곳(스킴 · 이름 · 포트)으로만 redirect, 프록시 안 씀.
pub struct Nuri {
    http: reqwest::Client,
    base: String,
}

/// 받은 것 — (content-type, 본문)
pub struct Got {
    pub ctype: String,
    pub body: Vec<u8>,
}

impl Nuri {
    pub fn new(c: &Conf) -> anyhow::Result<Self> {
        let origin = Url::parse(&c.base)?.origin();
        let t = Duration::from_secs_f64(c.timeout);
        let http = reqwest::Client::builder()
            .no_proxy()
            .user_agent(UA)
            .connect_timeout(t)
            .read_timeout(t)
            .danger_accept_invalid_certs(!c.verify_tls)
            .redirect(redirect::Policy::custom(move |a| {
                if a.previous().len() >= 10 {
                    a.error("redirect 가 너무 많다")
                } else if a.url().origin() == origin {
                    a.follow()
                } else {
                    a.stop()
                }
            }))
            .build()?;
        Ok(Self {
            http,
            base: c.base.clone(),
        })
    }

    /// 한 번 + 실패면 0.8초 뒤 한 번 더. 2xx 가 아니면 실패.
    pub async fn get(&self, path_q: &str) -> Result<Got, String> {
        let url = format!("{}{path_q}", self.base);
        let mut last = String::new();
        for n in 0..2 {
            if n > 0 {
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
            match self.once(&url).await {
                Ok(g) => return Ok(g),
                Err(e) => last = e,
            }
        }
        Err(format!("{} 실패: {last}", path_only(path_q)))
    }

    async fn once(&self, url: &str) -> Result<Got, String> {
        let r = self.http.get(url).send().await.map_err(|e| {
            if e.is_timeout() {
                "응답 없음(시간 초과)".to_string()
            } else {
                "연결 실패".to_string()
            }
        })?;
        let status = r.status();
        let ctype = r
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let body = r.bytes().await.map_err(|_| "본문 도중 끊김".to_string())?;
        if !status.is_success() {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        Ok(Got {
            ctype,
            body: body.to_vec(),
        })
    }
}

fn path_only(p: &str) -> &str {
    p.split('?').next().unwrap_or(p)
}

// ── 읽기 ────────────────────────────────────────────────────────────

/// 특보 지도 한 장 — 종류('warn' · 'pre') · 경로(repositary/image/ 아래) · 설명
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub kind: &'static str,
    pub path: String,
    pub alt: String,
}

/// 이름이 `KTKO50_{숫자}_{숫자}_{숫자}[b].png` 꼴이면 Some(예비특보인가)
fn ktko(name: &str) -> Option<bool> {
    let s = name.strip_prefix("KTKO50_")?.strip_suffix(".png")?;
    let (s, pre) = match s.strip_suffix('b') {
        Some(x) => (x, true),
        None => (s, false),
    };
    let parts: Vec<&str> = s.split('_').collect();
    (parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
    .then_some(pre)
}

/// 태그 안 `이름="값"`
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let mut from = 0;
    while let Some(i) = tag[from..].find(&key) {
        let at = from + i;
        // `data-src=` 같은 것 빼기 — 앞이 빈칸이어야 한다
        if at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace() {
            let rest = &tag[at + key.len()..];
            return rest.find('"').map(|j| &rest[..j]);
        }
        from = at + key.len();
    }
    None
}

/// warning.do 조각 → 지금 특보 · 예비특보 지도(종류마다 처음 것). nuri_images.list_images 와 같은 판단.
pub fn warning_images(html: &str) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<img") {
        let tag_all = &rest[i..];
        let end = tag_all.find('>').unwrap_or(tag_all.len());
        let tag = &tag_all[..end];
        rest = &tag_all[end..];
        let Some(src) = attr(tag, "src") else {
            continue;
        };
        let src = src.split(';').next().unwrap_or(src); // ;jsessionid=…
        if !src.contains("wrn/img/") || !src.ends_with(".png") {
            continue;
        }
        let path = src
            .rsplit_once("/w/repositary/image/")
            .map_or(src, |(_, p)| p)
            .trim_start_matches('/');
        let name = path.rsplit('/').next().unwrap_or(path);
        let Some(pre) = ktko(name) else {
            continue;
        };
        let kind = if pre { "pre" } else { "warn" };
        if out.iter().any(|f| f.kind == kind) || path.contains("..") {
            continue;
        }
        out.push(Found {
            kind,
            path: path.to_owned(),
            alt: attr(tag, "alt").unwrap_or("").to_owned(),
        });
    }
    out
}

/// 날씨해설 목록 → 가장 위(가장 새) '/ 단기 전망'의 (발표 YYYYMMDDHHMM, 번호). climate.py 정규식
/// `cmt:(\d{12}):(\d+)"[^>]*>[^<]*/ 단기 전망` 과 같은 판단.
pub fn latest_commentary(html: &str) -> Option<(String, String)> {
    let mut rest = html;
    while let Some(i) = rest.find("cmt:") {
        let s = &rest[i + 4..];
        rest = s;
        let tm: String = s.chars().take_while(char::is_ascii_digit).collect();
        if tm.len() != 12 {
            continue;
        }
        let Some(s) = s[12..].strip_prefix(':') else {
            continue;
        };
        let seq: String = s.chars().take_while(char::is_ascii_digit).collect();
        if seq.is_empty() {
            continue;
        }
        let Some(s) = s[seq.len()..].strip_prefix('"') else {
            continue;
        };
        let Some(gt) = s.find('>') else {
            continue;
        };
        if s[..gt].contains('<') {
            continue;
        }
        let txt = &s[gt + 1..];
        let txt = &txt[..txt.find('<').unwrap_or(txt.len())];
        if txt.contains("/ 단기 전망") {
            return Some((tm, seq));
        }
    }
    None
}

/// 특보 지도 이름의 발표 시각 — `KTKO50_{12자리}_…` 이면 그것
fn warn_issued(name: &str) -> String {
    name.strip_prefix("KTKO50_")
        .and_then(|s| s.split('_').next())
        .filter(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or("")
        .to_owned()
}

// ── 저장 ────────────────────────────────────────────────────────────

pub fn have(st: &Store, name: &str) -> rusqlite::Result<bool> {
    Ok(st
        .con
        .query_row("SELECT 1 FROM nuri_img WHERE name=?1", [name], |_| Ok(()))
        .optional()?
        .is_some())
}

/// 한 장 넣기(있으면 그대로)
#[allow(clippy::too_many_arguments)]
pub fn put(
    st: &Store,
    name: &str,
    kind: &str,
    path: &str,
    alt: &str,
    issued: &str,
    at: &str,
    ctype: &str,
    body: &[u8],
) -> rusqlite::Result<bool> {
    Ok(st.con.execute(
        "INSERT OR IGNORE INTO nuri_img(name, kind, path, alt, issued, at, ctype, body)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![name, kind, path, alt, issued, at, ctype, body],
    )? > 0)
}

/// 7일 넘은 것 · 300장 넘는 오래된 것 지우기 → 지운 장 수
pub fn prune(st: &Store, now: NaiveDateTime) -> rusqlite::Result<usize> {
    let cut = (now - TimeDelta::days(KEEP_DAYS))
        .format("%Y%m%d%H%M")
        .to_string();
    let a = st
        .con
        .execute("DELETE FROM nuri_img WHERE at < ?1", [cut])?;
    let b = st.con.execute(
        "DELETE FROM nuri_img WHERE name NOT IN
           (SELECT name FROM nuri_img ORDER BY at DESC, name DESC LIMIT ?1)",
        [KEEP_MAX],
    )?;
    Ok(a + b)
}

/// 그림으로 받을 만한가 — 2xx(get 이 이미 봄) · content-type image · 최소 크기(날씨누리는 없는 이름에 HTML 을 준다)
fn image_ok(g: &Got, min: usize) -> bool {
    g.ctype.to_ascii_lowercase().starts_with("image") && g.body.len() >= min
}

// ── 한 번 돌기 ──────────────────────────────────────────────────────

/// 한 번 — 목록 둘을 보고 새 그림만 받는다. 하나라도 실패하면 Err(그 까닭들), 나머지는 그대로 쓴다.
pub async fn collect(n: &Nuri, st: &Store, now: NaiveDateTime) -> Result<(), Fail> {
    let at = now.format("%Y%m%d%H%M").to_string();
    let mut errs: Vec<String> = Vec::new();
    let mut got: Vec<String> = Vec::new();
    let mut want: Vec<(&'static str, String, String, String, usize)> = Vec::new(); // (종류, 경로, 설명, 발표, 최소)

    match n.get(WARNING_PAGE).await {
        Ok(p) => {
            let found = warning_images(&text::utf8(&p.body));
            if found.is_empty() {
                errs.push("특보 지도: 조각에서 그림을 찾지 못했다(누리집 구조 변경?)".into());
            }
            for f in found {
                let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_owned();
                want.push((f.kind, f.path, f.alt, warn_issued(&name), 1000));
            }
        }
        Err(e) => errs.push(format!("특보 지도: {}", py::head(&e, 80))),
    }
    match n
        .get(&format!("/w/special-report/list.do?stn={CMT_STN}&kind=cmt"))
        .await
    {
        Ok(p) => match latest_commentary(&text::utf8(&p.body)) {
            Some((tm, seq)) => want.push((
                "cmt",
                format!("wrn_img/fax_wcmt_{tm}_{CMT_STN}_{seq}_1.png"),
                "날씨해설(단기 전망)".into(),
                tm,
                3000,
            )),
            None => errs.push("날씨해설: 단기 전망을 찾지 못했다".into()),
        },
        Err(e) => errs.push(format!("날씨해설: {}", py::head(&e, 80))),
    }

    for (kind, path, alt, issued, min) in want {
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        if have(st, &name)? {
            continue;
        }
        match n.get(&format!("{IMAGE_BASE}{path}")).await {
            Ok(g) if image_ok(&g, min) => {
                put(
                    st, &name, kind, &path, &alt, &issued, &at, &g.ctype, &g.body,
                )?;
                got.push(name);
            }
            Ok(g) => errs.push(format!(
                "{name}: 그림이 아니다(content-type {}, {} 바이트)",
                py::head(&g.ctype, 40),
                g.body.len()
            )),
            Err(e) => errs.push(format!("{name}: {}", py::head(&e, 80))),
        }
    }
    prune(st, now)?;
    if !errs.is_empty() {
        return Err(Fail::Io(errs.join("; ")));
    }
    let detail = if got.is_empty() {
        "날씨누리 그림 바뀐 것 없음".to_string()
    } else {
        format!("날씨누리 새 그림 {}", got.join(" · "))
    };
    st.log_collect(
        KIND,
        true,
        &now.format("%Y-%m-%d %H:%M").to_string(),
        &detail,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| m.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone())
    }

    #[test]
    fn off_without_base_and_live_only_for_the_real_host() {
        assert_eq!(config(&env(&[])).unwrap(), None);
        assert_eq!(
            config(&env(&[("GN_COLLECT_NURI_BASE", " ")])).unwrap(),
            None
        );
        let c = config(&env(&[("GN_COLLECT_NURI_BASE", "http://127.0.0.1:9/")]))
            .unwrap()
            .unwrap();
        assert_eq!(c.base, "http://127.0.0.1:9");
        assert!(!c.live);
        // 진짜 주소는 GN_COLLECT_LIVE=1 일 때 글자 그대로만
        assert!(config(&env(&[("GN_COLLECT_NURI_BASE", NURI_HOST)])).is_err());
        let c = config(&env(&[
            ("GN_COLLECT_NURI_BASE", NURI_HOST),
            ("GN_COLLECT_LIVE", "1"),
        ]))
        .unwrap()
        .unwrap();
        assert!(c.live);
        for bad in [
            "http://www.weather.go.kr",
            "https://www.weather.go.kr:443",
            "https://WWW.weather.go.kr",
            "https://weather.go.kr",
            "https://www.weather.go.kr/w",
            "https://www.weather.go.kr/?a=1",
            "https://evil.invalid",
        ] {
            assert!(
                config(&env(&[
                    ("GN_COLLECT_NURI_BASE", bad),
                    ("GN_COLLECT_LIVE", "1")
                ]))
                .is_err(),
                "{bad}"
            );
        }
        assert!(
            config(&env(&[
                ("GN_COLLECT_NURI_BASE", "http://127.0.0.1:9"),
                ("GN_COLLECT_LIVE", "true")
            ]))
            .is_err()
        );
    }

    #[test]
    fn reads_warning_fragment() {
        let html = r#"<div><img src="/w/repositary/image/wrn/img/KTKO50_202612071000_108_109b.png;jsessionid=AB" alt="예비특보 현황">
            <img class="x" alt="특보 발효현황" src="/w/repositary/image/wrn/img/KTKO50_202612071000_108_109.png">
            <img src="/w/repositary/image/wrn/img/KTKO50_202612070400_108_109.png" alt="옛것">
            <img data-src="wrn/img/KTKO50_1_2_3.png" src="/icon.png">
            <img src="/w/repositary/image/wrn/img/other.png" alt="딴것"></div>"#;
        let f = warning_images(html);
        assert_eq!(
            f,
            vec![
                Found {
                    kind: "pre",
                    path: "wrn/img/KTKO50_202612071000_108_109b.png".into(),
                    alt: "예비특보 현황".into()
                },
                Found {
                    kind: "warn",
                    path: "wrn/img/KTKO50_202612071000_108_109.png".into(),
                    alt: "특보 발효현황".into()
                },
            ]
        );
        assert_eq!(
            warn_issued("KTKO50_202612071000_108_109b.png"),
            "202612071000"
        );
        assert_eq!(warn_issued("KTKO50_2026_108_109.png"), "");
        assert!(warning_images("<p>없음</p>").is_empty());
    }

    #[test]
    fn reads_commentary_list() {
        let html = r#"<li><a href="x" data-id="cmt:202612071630:3">부산 / 초단기 전망</a></li>
            <li><a href="x" data-id="cmt:202612071630:2" class="a">부산 / 단기 전망</a></li>
            <li><a data-id="cmt:202612070430:1">부산 / 단기 전망</a></li>"#;
        assert_eq!(
            latest_commentary(html),
            Some(("202612071630".into(), "2".into()))
        );
        assert_eq!(latest_commentary("cmt:2026:1\">/ 단기 전망"), None);
        assert_eq!(latest_commentary(""), None);
    }

    #[test]
    fn stores_once_and_prunes_by_age_and_count() {
        let st = Store {
            con: rusqlite::Connection::open_in_memory().unwrap(),
            cache: std::env::temp_dir(),
        };
        crate::store::init(&st.con).unwrap();
        let png = [0x89u8, b'P', b'N', b'G'];
        assert!(
            put(
                &st,
                "a.png",
                "warn",
                "wrn/img/a.png",
                "",
                "",
                "202612010000",
                "image/png",
                &png
            )
            .unwrap()
        );
        assert!(
            !put(
                &st,
                "a.png",
                "warn",
                "wrn/img/a.png",
                "",
                "",
                "202612070000",
                "image/png",
                &png
            )
            .unwrap()
        );
        assert!(have(&st, "a.png").unwrap());
        for i in 0..(KEEP_MAX + 5) {
            put(
                &st,
                &format!("n{i:04}.png"),
                "pre",
                "p",
                "",
                "",
                &format!("2026120{}{:04}", 7, i % 2400),
                "image/png",
                &png,
            )
            .unwrap();
        }
        let now = NaiveDateTime::parse_from_str("202612091200", "%Y%m%d%H%M").unwrap();
        let gone = prune(&st, now).unwrap();
        assert!(!have(&st, "a.png").unwrap(), "7일 넘은 것");
        let left: i64 = st
            .con
            .query_row("SELECT COUNT(*) FROM nuri_img", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, KEEP_MAX);
        assert_eq!(gone as i64, 1 + 5);
    }
}
