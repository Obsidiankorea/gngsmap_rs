//! 설정 › API 키 — 파이썬 판 app/apikeys.py(`GET`/`PUT /api/keys` · `GET /api/keydoc/{slug}`)의 Rust 판. 파이썬 판 없이(`GN_NO_PYTHON=1`)만 답한다.
//!
//! Rust 판의 키는 배포 설정(환경변수 `GN_*_KEY` 등)이다. 여기에 키 파일 하나를 **고를 수 있게** 더한다:
//! - `GN_KEYS_FILE` — 파이썬 판과 같은 `이름=값` 줄 파일(파이썬 판 이름 `HRFCO_KEY` …). 없으면 키 파일을 쓰지 않는다(읽기만 — 상태는 환경변수로).
//! - 켤 때(`preload`, 런타임 전 — 스레드가 하나일 때) 그 파일의 값을 Rust 이름(`GN_RIVER_KEY` …)의 환경변수로 넣는다.
//!   **배포 설정이 이긴다** — 그 환경변수(또는 `…_FILE`)가 이미 있으면 넣지 않는다(파이썬 판 `config._load_keys` 처럼).
//! - `PUT` 은 그 파일에 쓴다(제자리 쓰기 — 도커가 파일 하나만 붙였을 때 바꿔치기하면 끊긴다). 돌고 있는 서버의 키는 바뀌지 않는다 —
//!   **다시 켤 때 반영**(응답 `restart: true`). 파이썬 판은 그 자리에서 바꿨다(Rust 의 각 수집은 켤 때 키를 읽는다).
//!
//! 위는 PC 앱이 띄우는 자체 수집(`GN_KEYS_FILE` = 그 PC 의 키 파일)의 규칙이다. **운영 서버(나스)는 다르다** — 처방이 `GN_KEYS_WIN=1` 을 같이 줘서
//! 화면에서 넣은 값이 배포 설정(final.env)을 이기고, 저장하면 서버가 스스로 다시 켜져 바로 쓰인다([`win`], docs/CUTOVER.md 1-2).
//!
//! - 값은 응답 · 로그 · 오류 글에 내지 않는다(끝 네 글자 — 8글자 넘고 `_PW` 가 아닐 때만, 파이썬 판 그대로).
//! - 문서: `GN_DOCS`(저장소 docs 폴더) 의 `api/<slug>.md` 머리말(관리URL · 계정 · 만료 · 상태)과 `/api/keydoc/<slug>` 글.
//!
//! 뺀 것: `JAENAN_URL`(Rust 는 `GN_REPORT_URL` 배포 설정 — 주소 검사가 켤 때 돈다) · `GN_SERVER_KEY`(받는 곳 mix — Rust 판에 없다, PORTING.md).

pub mod probe;
pub mod win;

use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use chrono::{Local, NaiveDate};
use serde_json::{Value, json};

/// (파이썬 판 이름, 화면 말, 쓰임, docs/api 문서, Rust 환경변수들)
type Entry = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

pub const EDITABLE: [Entry; 15] = [
    (
        "ORG_API_KEY",
        "기상청 API허브",
        "특보 · 격자 · 관측 수집 전부",
        "kma-apihub",
        &["GN_COLLECT_KMA_KEY", "GN_KMA_PASS_KEY"],
    ),
    (
        "LAW_OC",
        "법제처 국가법령정보(OC)",
        "법령 · 행정규칙 · 자치법규 변경 감시 — 서버 공인 IP 등록 필요",
        "law-go-kr",
        &["GN_LAW_OC"],
    ),
    (
        "HRFCO_KEY",
        "홍수통제소(HRFCO)",
        "하천 수위 · 댐 · 보 · 홍수예보 — 지도 레이어 '하천·댐'",
        "hrfco",
        &["GN_RIVER_KEY"],
    ),
    (
        "ITS_KEY",
        "국가교통정보센터 재난상황정보",
        "호우특보 중 지하차도 침수 위험 경보 — NAS 서버에만",
        "its",
        &["GN_ITS_KEY"],
    ),
    (
        "DATA_GO_KR_KEY",
        "공공데이터포털",
        "조위(해양조사원)",
        "data-go-kr",
        &["GN_TIDE_KEY"],
    ),
    (
        "SD_SLIDE_FCST_KEY",
        "재난안전데이터 · 산사태 예보",
        "시군 산사태 주의보 · 경보 — 레이어 '산사태'(J), 호우 · 태풍 특보 때만",
        "safetydata",
        &["GN_SAFETY_FCST_KEY"],
    ),
    (
        "SD_SLIDE_PRED_KEY",
        "재난안전데이터 · 산사태 예측",
        "산림청 예측정보 — 레이어 '산사태'(J), 호우 · 태풍 특보 때만",
        "safetydata",
        &["GN_SAFETY_PRED_KEY"],
    ),
    (
        "SD_RESERVOIR_KEY",
        "재난안전데이터 · 위험저수지",
        "저수지 계측기 경보 — 레이어 '위험저수지'(K)",
        "safetydata",
        &["GN_SAFETY_RES_KEY"],
    ),
    (
        "SD_FLOODMAP_KEY",
        "재난안전데이터 · 침수흔적도",
        "과거 침수 구역 — 레이어 '침수흔적'(N), 7일마다",
        "safetydata",
        &["GN_COLLECT_SD_FLOODMAP_KEY"],
    ),
    (
        "SANSATAI_ID",
        "산사태정보시스템 기관아이디",
        "산림청 산사태 실황 · 예측(읍면동) · 발령 현황 · 산악기상 — 레이어 '산사태'(J)",
        "sansatai",
        &["GN_SANSATAI_ID"],
    ),
    (
        "SANSATAI_PW",
        "산사태정보시스템 비밀번호",
        "위 아이디의 비밀번호 — 화면에 끝 글자도 보이지 않는다",
        "sansatai",
        &["GN_SANSATAI_PW"],
    ),
    (
        "VWORLD_KEY",
        "브이월드 지오코더",
        "지구 주소 → 좌표(서버가 켜질 때, 메모리에만) — 지구별 강수 · 산점도",
        "vworld",
        &["GN_GEOCODE_KEY"],
    ),
    (
        "TELEGRAM_BOT_TOKEN",
        "텔레그램 봇 토큰",
        "AI 알림 · 법령 알림",
        "telegram",
        &["GN_TG_TOKEN"],
    ),
    (
        "TELEGRAM_CHAT_ID",
        "텔레그램 채팅 번호",
        "알림 받을 곳",
        "telegram",
        &["GN_TG_CHAT"],
    ),
    (
        "JAENAN_TOKEN",
        "재난상황보고서 서버 토큰",
        "보고서 창 — 한글 보고서 만들기 · 받기",
        "jaenan",
        &["GN_REPORT_TOKEN"],
    ),
];

fn entry(name: &str) -> Option<&'static Entry> {
    EDITABLE.iter().find(|e| e.0 == name)
}

/// 파이썬 판 SLUGS + "00-목록"
pub fn slug_ok(slug: &str) -> bool {
    slug == "00-목록" || EDITABLE.iter().any(|e| e.3 == slug)
}

/// 키 파일(`GN_KEYS_FILE`) — 없으면 None
pub fn file() -> Option<PathBuf> {
    std::env::var_os("GN_KEYS_FILE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// docs 폴더(`GN_DOCS`) — 없으면 None
pub fn docs() -> Option<PathBuf> {
    std::env::var_os("GN_DOCS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn utf8_sig(b: &[u8]) -> String {
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

/// 파이썬 판 `_load_keys` 의 파일 부분 — (이름, 값). 빈 줄 · `#` · `=` 없음 · '여기에…' 자리표시자는 뺀다.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        if v.starts_with("여기에") {
            continue;
        }
        let k = k.trim().to_owned();
        out.retain(|(n, _)| *n != k);
        out.push((k, v.to_owned()));
    }
    out
}

fn read_file(p: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read(p) {
        Ok(b) => Ok(Some(utf8_sig(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// 켤 때 배포 설정이 준 파이썬 판 이름들(파일에서 넣은 것은 빼고) — `preload` 가 채운다
static DEPLOY: OnceLock<HashSet<&'static str>> = OnceLock::new();
/// 켤 때 파일에서 넣은 이름들(값은 두지 않는다)
static LOADED: OnceLock<Vec<&'static str>> = OnceLock::new();

fn env_set(var: &str) -> bool {
    let has = |v: &str| std::env::var_os(v).is_some_and(|x| !x.is_empty());
    has(var) || has(&format!("{var}_FILE"))
}

/// 켤 때 — **런타임(스레드)을 만들기 전에** 부른다(`main`). 키 파일의 값을 비어 있는 Rust 환경변수로 넣는다.
pub fn preload() {
    if win::on() {
        return win::preload();
    }
    let deploy: HashSet<&'static str> = EDITABLE
        .iter()
        .filter(|e| e.4.iter().any(|v| env_set(v)))
        .map(|e| e.0)
        .collect();
    let mut loaded = Vec::new();
    if let Some(p) = file()
        && let Ok(Some(text)) = read_file(&p)
    {
        for (k, v) in parse(&text) {
            let Some(e) = entry(&k) else { continue };
            if v.is_empty() || v.chars().any(char::is_control) {
                continue;
            }
            let mut any = false;
            for var in e.4 {
                if !env_set(var) {
                    // SAFETY: main 이 tokio 런타임을 만들기 전, 스레드가 하나일 때만 부른다 — 환경을 동시에 읽는 곳이 없다.
                    unsafe { std::env::set_var(var, &v) };
                    any = true;
                }
            }
            if any {
                loaded.push(e.0);
            }
        }
    }
    let _ = DEPLOY.set(deploy);
    let _ = LOADED.set(loaded);
}

/// tracing 을 켠 뒤 — 파일에서 넣은 키 이름만 적는다(값은 적지 않는다)
pub fn announce() {
    if win::on() {
        return win::announce();
    }
    if let Some(p) = file() {
        let names = LOADED.get().map(|v| v.join(",")).unwrap_or_default();
        tracing::info!(file = %p.display(), loaded = %names, "키 파일(GN_KEYS_FILE) — 비어 있던 환경변수에 넣은 키 이름");
    }
}

/// 문서 맨 위 `---` 칸(줄마다 `이름: 값`) — 파이썬 판 apikeys.front
fn front(docs: Option<&Path>, slug: &str) -> Vec<(String, String)> {
    let Some(d) = docs else { return Vec::new() };
    let Ok(Some(t)) = read_file(&d.join("api").join(format!("{slug}.md"))) else {
        return Vec::new();
    };
    let Some(rest) = t
        .strip_prefix("---\n")
        .or_else(|| t.strip_prefix("---\r\n"))
    else {
        return Vec::new();
    };
    // 비탐욕 `(.*?)\r?\n---` — 처음 나오는 줄머리 `---`
    let Some(end) = rest.find("\n---") else {
        return Vec::new();
    };
    let block = rest[..end].strip_suffix('\r').unwrap_or(&rest[..end]);
    block
        .lines()
        .map(|ln| match ln.split_once(':') {
            Some((k, v)) => (k.trim().to_owned(), v.trim().to_owned()),
            None => (ln.trim().to_owned(), String::new()),
        })
        .collect()
}

fn get<'a>(f: &'a [(String, String)], k: &str) -> &'a str {
    f.iter()
        .rev()
        .find(|(n, _)| n == k)
        .map_or("", |(_, v)| v.as_str())
}

fn dday(text: &str, today: NaiveDate) -> Value {
    let d = NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(text, "%Y%m%d"));
    match d {
        Ok(d) if text.len() == 10 || text.len() == 8 => json!((d - today).num_days()),
        _ => Value::Null,
    }
}

/// 지금 값 — 배포 설정이 준 이름이면 그 환경변수, 아니면 키 파일의 값(다음에 켤 때 들어갈 것)
fn value(e: &Entry, file_vals: &[(String, String)], deploy: bool) -> String {
    if deploy {
        return e
            .4
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|x| !x.is_empty()))
            .unwrap_or_default();
    }
    get(file_vals, e.0).to_owned()
}

fn deploy_set(name: &str) -> bool {
    match DEPLOY.get() {
        Some(d) => d.contains(name),
        None => entry(name).is_some_and(|e| e.4.iter().any(|v| env_set(v))),
    }
}

/// 파이썬 판 apikeys.status — 값은 끝 네 글자만
pub fn status(keyfile: Option<&Path>, docs: Option<&Path>, today: NaiveDate) -> Vec<Value> {
    let file_vals = keyfile
        .and_then(|p| read_file(p).ok().flatten())
        .map(|t| parse(&t))
        .unwrap_or_default();
    EDITABLE
        .iter()
        .map(|e| {
            let env = deploy_set(e.0);
            item(e, &value(e, &file_vals, env), env, docs, today)
        })
        .collect()
}

/// 끝 네 글자 — 8글자 넘고 비밀번호가 아닐 때만
fn tail(name: &str, v: &str) -> String {
    let n = v.chars().count();
    if n > 8 && !name.ends_with("_PW") {
        v.chars().skip(n - 4).collect()
    } else {
        String::new()
    }
}

/// 목록의 한 줄(값은 끝 네 글자만)
fn item(e: &Entry, v: &str, env: bool, docs: Option<&Path>, today: NaiveDate) -> Value {
    let f = front(docs, e.3);
    json!({"name": e.0, "label": e.1, "use": e.2, "set": !v.is_empty(), "tail": tail(e.0, v),
           "env": env, "doc": e.3, "site": get(&f, "관리URL"), "acct": get(&f, "계정"),
           "expire": get(&f, "만료"), "dday": dday(get(&f, "만료"), today), "state": get(&f, "상태")})
}

/// PUT 의 실패
#[derive(Debug)]
pub enum SaveErr {
    /// 400 — 이름 · 값이 안 된다
    Bad(String),
    /// 503 — 키 파일을 고르지 않았다
    NoFile,
    /// 500 — 파일에 쓰지 못했다(까닭은 종류만)
    Io(std::io::ErrorKind),
}

/// 파이썬 판 apikeys.save — 한 키를 파일에 쓴다(값이 비면 지운다). 돌고 있는 서버에는 반영하지 않는다(다시 켤 때).
pub fn save(keyfile: Option<&Path>, name: &str, value: &str) -> Result<(), SaveErr> {
    if entry(name).is_none() {
        return Err(SaveErr::Bad(format!("바꿀 수 없는 키: {name}")));
    }
    let value = value.trim();
    if value.contains(['\r', '\n', '\0']) || value.starts_with('#') {
        return Err(SaveErr::Bad(
            "값에 줄바꿈이나 # 로 시작하는 글자는 쓸 수 없다".into(),
        ));
    }
    let Some(p) = keyfile else {
        return Err(SaveErr::NoFile);
    };
    let old = read_file(p).map_err(|e| SaveErr::Io(e.kind()))?;
    let mut keep: Vec<String> = old
        .as_deref()
        .unwrap_or("")
        .lines()
        .filter(|ln| {
            ln.split_once('=').map_or(ln.trim(), |(k, _)| k.trim()) != name
                || ln.trim_start().starts_with('#')
        })
        .map(str::to_owned)
        .collect();
    if !value.is_empty() {
        keep.push(format!("{name}={value}"));
    }
    let text = format!("{}\n", keep.join("\n").trim_end_matches('\n'));
    // 제자리 쓰기(파이썬 판 write_text) — 새 파일이면 주인만 읽게
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).truncate(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(p).map_err(|e| SaveErr::Io(e.kind()))?;
    f.write_all(text.as_bytes())
        .and_then(|()| f.sync_all())
        .map_err(|e| SaveErr::Io(e.kind()))?;
    tracing::warn!(
        name,
        cleared = value.is_empty(),
        "키 파일에 썼다 — 다시 켤 때 반영"
    );
    Ok(())
}

/// GET /api/keys 본문
pub fn body() -> Value {
    if win::on() {
        return win::body();
    }
    json!({"keys": status(file().as_deref(), docs().as_deref(), Local::now().date_naive()),
           "demo": false, "file": file().is_some()})
}

/// GET /api/keydoc/{slug} — 목록에 있는 이름만, 글 그대로. 없으면 None(404)
pub fn keydoc(slug: &str) -> Option<String> {
    if !slug_ok(slug) || slug.contains(['/', '\\']) {
        return None;
    }
    read_file(&docs()?.join("api").join(format!("{slug}.md")))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gn-keys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parse_like_python() {
        let t = "# 주석\n\nHRFCO_KEY = abc \nX\nLAW_OC=여기에 넣는다\nHRFCO_KEY=def\n";
        assert_eq!(parse(t), [("HRFCO_KEY".to_string(), "def".to_string())]);
    }

    #[test]
    fn save_in_place_keeps_other_lines() {
        let d = tmp("save");
        let f = d.join("keys.txt");
        std::fs::write(&f, "\u{feff}# 머리\nLAW_OC=old\nOTHER=1\n").unwrap();
        save(Some(&f), "LAW_OC", " newvalue123 ").unwrap();
        save(Some(&f), "HRFCO_KEY", "h").unwrap();
        let t = std::fs::read_to_string(&f).unwrap();
        assert_eq!(t, "# 머리\nOTHER=1\nLAW_OC=newvalue123\nHRFCO_KEY=h\n");
        save(Some(&f), "HRFCO_KEY", "").unwrap();
        assert!(!std::fs::read_to_string(&f).unwrap().contains("HRFCO"));
        assert!(matches!(save(Some(&f), "NOPE", "x"), Err(SaveErr::Bad(_))));
        assert!(matches!(
            save(Some(&f), "LAW_OC", "a\nb"),
            Err(SaveErr::Bad(_))
        ));
        assert!(matches!(
            save(Some(&f), "LAW_OC", "#x"),
            Err(SaveErr::Bad(_))
        ));
        assert!(matches!(save(None, "LAW_OC", "x"), Err(SaveErr::NoFile)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn status_masks_values_and_reads_front() {
        let d = tmp("status");
        let f = d.join("keys.txt");
        std::fs::write(&f, "LAW_OC=abcdefghijkl\nSANSATAI_PW=secretsecret\n").unwrap();
        std::fs::create_dir_all(d.join("docs/api")).unwrap();
        std::fs::write(
            d.join("docs/api/law-go-kr.md"),
            "---\n관리URL: https://open.law.go.kr\n만료: 2026-12-16\n---\n# 법령\n",
        )
        .unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let st = status(Some(&f), Some(&d.join("docs")), today);
        let law = st.iter().find(|v| v["name"] == "LAW_OC").unwrap();
        assert_eq!(law["set"], true);
        assert_eq!(law["tail"], "ijkl");
        assert_eq!(law["site"], "https://open.law.go.kr");
        assert_eq!(law["dday"], 10);
        let pw = st.iter().find(|v| v["name"] == "SANSATAI_PW").unwrap();
        assert_eq!(
            (pw["set"].clone(), pw["tail"].clone()),
            (json!(true), json!(""))
        );
        let body = serde_json::to_string(&st).unwrap();
        assert!(!body.contains("abcdefgh") && !body.contains("secret"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn slugs() {
        assert!(slug_ok("hrfco") && slug_ok("00-목록"));
        assert!(!slug_ok("../x") && !slug_ok("gisang"));
    }
}
