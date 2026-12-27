//! 화면에서 넣은 키가 이긴다 — 운영 처방(deploy/unraid/final-cutover.sh `run_final`)이 켜는 `GN_KEYS_WIN=1` 일 때만. **꺼짐이 기본.**
//! PC 앱의 자체 수집은 이것을 켜지 않는다 — `keys.rs` 의 규칙(배포 설정이 이긴다 · 다시 켤 때 반영) 그대로다.
//!
//! - 켤 때(`preload`, 스레드가 하나일 때) `GN_KEYS_FILE` 의 값을 Rust 환경변수에 **덮어쓴다**. 배포 설정(final.env)의 값은 기억해 둔다 — [지우기]가 그리로 돌아간다.
//! - 저장하면 파일을 바꿔치기로 쓰고(반만 쓰인 파일이 남지 않게) 서버가 스스로 끝난다 — 도커(`--restart always`)가 새 값으로 다시 띄운다.
//!   끝내기는 `docker stop` 과 같은 길(cutover.rs)이고, 만들고 있는 보고서가 있으면 끝난 뒤에 한다.
//! - 기상청 키는 저장하기 전에 물어 보고 받아 주는 주소(기관용 · 일반)를 같은 파일의 `ORG_API_BASE` 줄에 같이 적는다(probe.rs).
//!   그 주소는 **화면에서 넣은 기상청 키가 쓰일 때만** 처방의 주소를 이긴다.
//!
//! 저장한 값 때문에 서버가 못 뜨는 일은 없어야 한다 — 네 겹:
//! 1. 저장할 때 이름마다 꼴을 본다([`check`]) — 켤 때의 검사(river · law · vworld · guard · outbound …)보다 좁다.
//! 2. 켤 때 같은 검사를 다시 하고(손으로 고친 파일), 짝이 있어야 하는 것(텔레그램 둘 · 산사태 둘)은 하나만 있으면 쓰지 않는다([`plan`]).
//! 3. 그래도 켜기 검사가 화면 값의 이름을 대며 거절하면 그 이름을 `….skip` 에 적고 끝난다 — 다음에 켤 때 배포 설정 값으로 뜬다([`ended`]).
//! 4. 까닭 없이 죽기를(오류를 내지도 못하고) 세 번 이어서 하면 화면 값을 모두 빼고 켠다(`….boot` 에 센다). 그래도 죽으면 키 탓이 아니다 — 도로 쓴다.
//!
//! 값은 응답 · 로그 · 오류 글에 내지 않는다(끝 네 글자만). 값을 든 구조체에는 `Debug` 를 붙이지 않는다.

use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::Local;
use serde_json::{Value, json};

use super::{EDITABLE, Entry, SaveErr, docs, entry, file, item, parse, probe, read_file, tail};
use crate::outbound::Outbound;

pub const KMA: &str = "ORG_API_KEY";
/// 기상청 키와 같이 적는 주소(화면에는 없다 — 저장이 정한다)
const BASE: &str = "ORG_API_BASE";
/// 이 이름들은 값이 아예 없으면 서버가 뜨지 않는다(nopy.rs · 각 스위치 — final-cutover.sh `NEED` 의 키 몫)
const NEED: [&str; 6] = [
    KMA,
    "HRFCO_KEY",
    "ITS_KEY",
    "DATA_GO_KR_KEY",
    "VWORLD_KEY",
    "JAENAN_TOKEN",
];
/// 셋 가운데 하나는 있어야 산사태 · 저수지 수집이 뜬다(safety.rs)
const SAFETY: [&str; 3] = ["SD_SLIDE_FCST_KEY", "SD_SLIDE_PRED_KEY", "SD_RESERVOIR_KEY"];
/// 둘 다 있거나 둘 다 없어야 뜬다(watch.rs `Tg` · watch/sansatai.rs)
const PAIRS: [[&str; 2]; 2] = [
    ["TELEGRAM_BOT_TOKEN", "TELEGRAM_CHAT_ID"],
    ["SANSATAI_ID", "SANSATAI_PW"],
];
/// 이만큼 살아 있으면 뜬 것으로 본다 — 그 전에 까닭 없이 죽은 것만 센다
const UP: Duration = Duration::from_secs(20);
const CRASHES: u32 = 3;
/// 보고서를 기다리는 한도 — 여기서 만드는 것(갈아타기의 `wait_reports` 와 같다) · 보고서 서버가 만들고 있다는 것
const WAIT_HERE: Duration = Duration::from_secs(20 * 60);
const WAIT_THERE: Duration = Duration::from_secs(3 * 60);

/// 켰나 — 처방이 스위치와 파일 자리를 같이 준다
pub fn on() -> bool {
    std::env::var("GN_KEYS_WIN").as_deref() == Ok("1") && file().is_some()
}

/// 이 이름의 Rust 환경변수들. 침수흔적도는 서버가 읽는 이름(flood.rs)으로 —
/// `keys.rs` 표의 것은 수집기(gn-collect CLI)가 읽는 이름이고, PC 에서는 그대로 둔다(산사태 스위치 없이 켜지면 뜨지 않는다).
fn vars(e: &Entry) -> &'static [&'static str] {
    if e.0 == "SD_FLOODMAP_KEY" {
        return &["GN_SAFETY_FLOOD_KEY"];
    }
    e.4
}

// ── 꼴 검사 ─────────────────────────────────────────────────────────

/// 저장해도 되는 꼴인가 — Err 는 화면 글(값은 적지 않는다). 켤 때의 검사보다 좁아야 한다(시험 `받은_값으로는_반드시_뜬다`).
pub fn check(name: &str, v: &str) -> Result<(), String> {
    let n = v.chars().count();
    if v.chars().any(char::is_control) {
        return Err("값에 줄바꿈이나 보이지 않는 글자가 들어 있다".into());
    }
    if v.chars().any(char::is_whitespace) {
        return Err("값 가운데 빈칸이 들어 있다".into());
    }
    if v.contains(['"', '\'', '`']) {
        return Err("값에 따옴표가 들어 있다 — 따옴표를 빼고 넣는다".into());
    }
    if !v.is_ascii() {
        return Err("값에 한글이나 특수한 글자가 들어 있다 — 키만 붙여 넣는다".into());
    }
    // (적어도, 많아도, 영숫자 말고 받는 글자 — None 은 보이는 글자 모두)
    let (min, max, extra): (usize, usize, Option<&str>) = match name {
        KMA => (16, 64, Some("-_")),
        "LAW_OC" => (2, 64, Some("-._~")),
        "HRFCO_KEY" | "ITS_KEY" => (16, 128, Some("-._~")),
        "DATA_GO_KR_KEY" => (16, 256, Some("-._~+/=%")),
        "VWORLD_KEY" => (16, 64, Some("-")),
        "SANSATAI_ID" => (2, 64, Some("-._@")),
        "SANSATAI_PW" => (4, 64, None),
        "TELEGRAM_BOT_TOKEN" => (20, 100, Some(":-_")),
        "TELEGRAM_CHAT_ID" => (2, 64, Some("-_@")),
        "JAENAN_TOKEN" => (8, 256, None),
        _ => (8, 256, Some("-._~+/=%")), // 재난안전데이터 넷
    };
    if n < min || n > max {
        return Err(format!(
            "값의 길이가 맞지 않는다({n}글자) — {min}~{max}글자여야 한다"
        ));
    }
    if let Some(x) = extra
        && !v
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || x.contains(c))
    {
        return Err(format!(
            "이 키에 쓰이지 않는 글자가 들어 있다(영문 · 숫자 · {} 만)",
            x.chars().map(String::from).collect::<Vec<_>>().join(" ")
        ));
    }
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    match name {
        "TELEGRAM_BOT_TOKEN"
            if !v
                .split_once(':')
                .is_some_and(|(a, b)| digits(a) && !b.is_empty() && !b.contains(':')) =>
        {
            Err("봇 토큰은 숫자:글자 꼴이다".into())
        }
        "TELEGRAM_CHAT_ID"
            if !digits(v.strip_prefix('-').unwrap_or(v))
                && !v.strip_prefix('@').is_some_and(|t| {
                    !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                }) =>
        {
            Err("채팅 번호는 숫자(또는 @이름)다".into())
        }
        _ => Ok(()),
    }
}

// ── 켤 때 할 일 ──────────────────────────────────────────────────────

/// 켤 때 쓰지 않을 화면 값 — 켜기가 거절한 이름들, 또는 모두(`*`)
#[derive(Default, Clone, PartialEq, Debug)]
struct Skip {
    all: bool,
    names: Vec<String>,
}

impl Skip {
    fn parse(t: &str) -> Self {
        let names: Vec<String> = t.lines().map(|l| l.trim().to_owned()).collect();
        Self {
            all: names.iter().any(|n| n == "*"),
            names: names.into_iter().filter(|n| entry(n).is_some()).collect(),
        }
    }

    fn has(&self, name: &str) -> bool {
        self.all || self.names.iter().any(|n| n == name)
    }

    fn text(&self) -> String {
        let mut t: String = self.names.iter().map(|n| format!("{n}\n")).collect();
        if self.all {
            t.push_str("*\n");
        }
        t
    }
}

/// 화면 값으로 바꿀 환경변수와, 저장은 됐는데 쓰지 않는 까닭
#[derive(Default)]
struct Plan {
    /// (환경변수, 값) — `EDITABLE` 차례라 두 계획을 그대로 견줄 수 있다
    set: Vec<(&'static str, String)>,
    /// 화면 값이 쓰이는 이름
    used: Vec<&'static str>,
    notes: Vec<(&'static str, String)>,
}

impl Plan {
    fn note(&self, name: &str) -> &str {
        self.notes
            .iter()
            .find(|(n, _)| *n == name)
            .map_or("", |(_, t)| t.as_str())
    }

    fn drop(&mut self, name: &'static str, why: String) {
        self.used.retain(|n| *n != name);
        self.notes.push((name, why));
    }
}

/// 배포 설정(`env` — 화면 값을 덮어쓰기 전의 환경)에 이 이름이 있나
fn deployed(env: &impl Fn(&str) -> Option<String>, name: &str) -> bool {
    let has = |v: &str| env(v).is_some_and(|x| !x.is_empty());
    entry(name).is_some_and(|e| vars(e).iter().any(|v| has(v) || has(&format!("{v}_FILE"))))
}

fn value_of<'a>(vals: &'a [(String, String)], name: &str) -> Option<&'a str> {
    vals.iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

fn plan(text: &str, skip: &Skip, env: &impl Fn(&str) -> Option<String>) -> Plan {
    let vals = parse(text);
    let is1 = |k: &str| env(k).as_deref() == Some("1");
    let mut p = Plan::default();
    for e in &EDITABLE {
        let Some(v) = value_of(&vals, e.0) else {
            continue;
        };
        if skip.has(e.0) {
            p.notes.push((
                e.0,
                "이 값으로는 서버가 켜지지 않아 쓰지 않는다 — 값을 다시 넣는다".into(),
            ));
        } else if let Err(m) = check(e.0, v) {
            p.notes.push((e.0, format!("쓰지 않는다 — {m}")));
        } else if e.0 == "SD_FLOODMAP_KEY" && !is1("GN_SAFETY") {
            p.notes
                .push((e.0, "쓰지 않는다 — 산사태 수집이 꺼져 있다".into()));
        } else {
            p.used.push(e.0);
        }
    }
    for [a, b] in PAIRS {
        for (x, other) in [(a, b), (b, a)] {
            if p.used.contains(&x) && !p.used.contains(&other) && !deployed(env, other) {
                let label = entry(other).map_or("", |e| e.1);
                p.drop(x, format!("저장만 했다 — '{label}'도 넣어야 쓰인다"));
            }
        }
    }
    // 처방은 final.env 에 텔레그램이 있을 때만 그 스위치를 준다 — 화면에서 처음 넣었으면 처방이 했을 대로(final-cutover.sh `tg`)
    let mut tg = Vec::new();
    if PAIRS[0].iter().any(|n| p.used.contains(n)) && env("GN_TG_API").is_none_or(|v| v.is_empty())
    {
        if is1("GN_COLLECT_LIVE") {
            tg.push(("GN_TG_API", crate::outbound::TG_LIVE.to_owned()));
            tg.push(("GN_TG_LIVE", "1".to_owned()));
            if is1("GN_RIVER_CUTOVER") {
                tg.push(("GN_RIVER_ALERT", "1".to_owned()));
            }
        } else {
            for n in PAIRS[0] {
                if p.used.contains(&n) {
                    p.drop(n, "쓰지 않는다 — 텔레그램 주소(GN_TG_API)가 없다".into());
                }
            }
        }
    }
    for e in EDITABLE.iter().filter(|e| p.used.contains(&e.0)) {
        let v = value_of(&vals, e.0).unwrap_or_default();
        p.set.extend(vars(e).iter().map(|k| (*k, v.to_owned())));
    }
    if p.used.contains(&KMA)
        && let Some(b) = value_of(&vals, BASE)
        && probe::hosts(env).is_some_and(|h| h.iter().any(|x| x == b))
    {
        p.set.push(("GN_COLLECT_KMA_BASE", b.to_owned()));
        p.set.push(("GN_KMA_PASS_URL", b.to_owned()));
    }
    p.set.extend(tg);
    p
}

/// 이 계획으로 켜면 꼭 있어야 할 키가 하나라도 비나 — 그 화면 이름
fn lacking(p: &Plan, env: &impl Fn(&str) -> Option<String>) -> Option<&'static str> {
    let have = |n: &str| p.used.contains(&n) || deployed(env, n);
    let label = |n: &str| entry(n).map_or("", |e| e.1);
    if let Some(n) = NEED.iter().find(|n| !have(n)) {
        return Some(label(n));
    }
    (env("GN_SAFETY").as_deref() == Some("1") && !SAFETY.iter().any(|n| have(n)))
        .then(|| label(SAFETY[0]))
}

// ── 켜기 ────────────────────────────────────────────────────────────

/// 켤 때의 것 — 도는 동안 바뀌지 않는다
struct Now {
    /// 덮어쓰기 전의 환경(배포 설정)
    env: HashMap<String, String>,
    set: Vec<(&'static str, String)>,
    used: Vec<&'static str>,
    /// 화면 값 파일을 못 읽은 까닭
    trouble: Option<String>,
    /// 이번에 켠 것의 표지 — 화면이 '다시 켜졌나'를 이것으로 안다
    boot: String,
}

static NOW: OnceLock<Now> = OnceLock::new();
/// 저장은 한 번에 하나(읽고 고쳐 쓴다)
static SAVE: Mutex<()> = Mutex::new(());
/// 다시 켜기를 예약했나 · 보고서를 기다리나 · 다 떴나
static SOON: AtomicBool = AtomicBool::new(false);
static WAITING: AtomicBool = AtomicBool::new(false);
static UPPED: AtomicBool = AtomicBool::new(false);

fn side(p: &Path, what: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(what);
    s.into()
}

fn text_of(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// 바꿔치기로 쓴다(새 파일 → 디스크까지 → 이름 바꾸기) — 쓰다가 전원이 나가도 앞의 것이나 새것 가운데 하나다. 주인만 읽는다.
fn write_new(p: &Path, text: &str) -> std::io::Result<()> {
    let tmp = side(p, ".new");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, p)?;
    #[cfg(unix)]
    if let Some(d) = p.parent() {
        let _ = std::fs::File::open(d).and_then(|d| d.sync_all());
    }
    Ok(())
}

fn write_skip(p: &Path, s: &Skip) -> std::io::Result<()> {
    let f = side(p, ".skip");
    if s.text().is_empty() {
        return match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    write_new(&f, &s.text())
}

/// 이어서 죽은 수를 보고 이번에 화면 값을 쓸지 정한다 — (쓰지 않을 것, 적어 둘 수). `n` 은 앞서 뜨지 못하고 죽은 수.
fn after_crashes(skip: Skip, n: u32) -> (Skip, u32) {
    if n < CRASHES {
        return (skip, n + 1);
    }
    if skip.all {
        // 화면 값 없이도 죽는다 — 키 탓이 아니다
        return (Skip { all: false, ..skip }, 1);
    }
    (Skip { all: true, ..skip }, 1)
}

/// 켤 때 — **런타임(스레드)을 만들기 전에**(`keys::preload` 가 부른다). 화면 값을 환경변수에 덮어쓴다.
pub fn preload() {
    let Some(p) = file() else { return };
    let env: HashMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let get = |k: &str| env.get(k).cloned();
    let (text, trouble) = match read_file(&p) {
        Ok(t) => (t.unwrap_or_default(), None),
        Err(e) => (
            String::new(),
            Some(format!(
                "화면에서 넣은 키 파일을 읽지 못했다({}) — 배포 설정(final.env) 값으로 돌고 있다",
                e.kind()
            )),
        ),
    };
    let mut skip = Skip::parse(&text_of(&side(&p, ".skip")));
    if !parse(&text).is_empty() {
        let n = text_of(&side(&p, ".boot")).trim().parse().unwrap_or(0);
        let (s, n) = after_crashes(skip.clone(), n);
        if s != skip {
            let _ = write_skip(&p, &s);
            skip = s;
        }
        let _ = write_new(&side(&p, ".boot"), &format!("{n}\n"));
    }
    let plan = plan(&text, &skip, &get);
    for (k, v) in &plan.set {
        // SAFETY: main 이 tokio 런타임을 만들기 전, 스레드가 하나일 때만 부른다 — 환경을 동시에 읽는 곳이 없다.
        unsafe {
            std::env::set_var(k, v);
            std::env::remove_var(format!("{k}_FILE")); // 값과 파일을 같이 주면 뜨지 않는다(guard.rs)
        }
    }
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let _ = NOW.set(Now {
        env,
        set: plan.set,
        used: plan.used,
        trouble,
        boot: format!("{at}-{}", std::process::id()),
    });
}

/// tracing 을 켠 뒤 — 이름과 까닭만(값은 적지 않는다)
pub fn announce() {
    let Some(n) = NOW.get() else { return };
    tracing::info!(used = %n.used.join(","), "화면에서 넣은 키가 이긴다(GN_KEYS_WIN=1) — 화면 값을 쓰는 이름");
    if let Some(t) = &n.trouble {
        tracing::warn!("{t}");
    }
    for (name, why) in saved().notes {
        tracing::warn!(name, %why, "화면에서 넣은 값을 쓰지 않는다");
    }
}

/// 문을 열었다(main) — `UP` 동안 살아 있으면 잘 뜬 것으로 친다
pub fn up() {
    if on() {
        tokio::spawn(async {
            tokio::time::sleep(UP).await;
            settle();
        });
    }
}

/// 잘 떴거나 제 발로 끝난다 — 죽은 수를 지운다
fn settle() {
    UPPED.store(true, Ordering::SeqCst);
    forget_crashes();
}

fn forget_crashes() {
    if let Some(p) = file().filter(|_| on()) {
        let _ = std::fs::remove_file(side(&p, ".boot"));
    }
}

/// 끝났다(main) — 제 발로 끝난 것은 죽은 수에 넣지 않는다. 켜다가 화면 값의 이름을 대는 거절로 끝났으면 다음에는 그 값을 빼고 켠다.
/// 그 밖의 거절(잠금 · 수집 기록 · 포트)은 키 탓이 아니다.
pub fn ended(end: &anyhow::Result<()>) {
    let (Some(p), Some(n)) = (file().filter(|_| on()), NOW.get()) else {
        return;
    };
    forget_crashes();
    let Err(e) = end else { return };
    if UPPED.load(Ordering::SeqCst) {
        return;
    }
    let bad = blamed(&format!("{e:#}"), n);
    if bad.is_empty() {
        return;
    }
    let mut s = Skip::parse(&text_of(&side(&p, ".skip")));
    s.names.extend(bad.iter().map(|b| (*b).to_owned()));
    s.names.dedup();
    match write_skip(&p, &s) {
        Ok(()) => eprintln!(
            "화면에서 넣은 값으로 켜지지 않는다({}) — 다음에는 배포 설정 값으로 켠다",
            bad.join(" · ")
        ),
        Err(e) => eprintln!("화면 값을 뺄 표지를 쓰지 못했다: {}", e.kind()),
    }
}

/// 오류 글이 이름을 댄 환경변수 가운데 화면 값이 넣은 것
fn blamed(text: &str, n: &Now) -> Vec<&'static str> {
    let word = |w: &str| {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|t| t == w)
    };
    n.used
        .iter()
        .copied()
        .filter(|u| {
            let own = entry(u).is_some_and(|e| vars(e).iter().any(|v| word(v)));
            let base = *u == KMA
                && ["GN_COLLECT_KMA_BASE", "GN_KMA_PASS_URL"]
                    .iter()
                    .any(|v| word(v) && n.set.iter().any(|(k, _)| k == v));
            own || base
        })
        .collect()
}

// ── 상태 ────────────────────────────────────────────────────────────

/// 지금 파일대로 다시 켜면 어떻게 되나
fn saved() -> Plan {
    let (Some(p), Some(n)) = (file(), NOW.get()) else {
        return Plan::default();
    };
    let text = read_file(&p).ok().flatten().unwrap_or_default();
    let skip = Skip::parse(&text_of(&side(&p, ".skip")));
    plan(&text, &skip, &|k| n.env.get(k).cloned())
}

/// 지금 쓰는 기상청 주소
fn base_now() -> Option<String> {
    std::env::var("GN_COLLECT_KMA_BASE")
        .ok()
        .map(|b| b.trim_end_matches('/').to_owned())
}

/// 지금 쓰는 기상청 주소를 부르는 낱말(기관용 · 일반)
fn kind_now() -> &'static str {
    match (probe::hosts(&|k| std::env::var(k).ok()), base_now()) {
        (Some(h), Some(b)) => probe::kind(&h, &b),
        _ => "",
    }
}

/// GET /api/keys 본문 — `keys.rs` 의 것에: `screen`(화면에서 넣은 값을 쓰는 중) · `note`(저장했지만 쓰지 않는 까닭) · 기상청은 `host`(기관용 · 일반)
pub fn body() -> Value {
    let (used, trouble, boot) = NOW.get().map_or((&[][..], None, ""), |n| {
        (&n.used[..], n.trouble.as_deref(), n.boot.as_str())
    });
    let plan = saved();
    let (d, today) = (docs(), Local::now().date_naive());
    let keys: Vec<Value> = EDITABLE
        .iter()
        .map(|e| {
            let v = vars(e)
                .iter()
                .find_map(|v| std::env::var(v).ok().filter(|x| !x.is_empty()))
                .unwrap_or_default();
            let screen = used.contains(&e.0);
            let mut j = item(e, &v, !screen && !v.is_empty(), d.as_deref(), today);
            j["screen"] = json!(screen);
            j["note"] = json!(plan.note(e.0));
            if e.0 == KMA && !v.is_empty() {
                j["host"] = json!(kind_now());
            }
            j
        })
        .collect();
    json!({"keys": keys, "demo": false, "file": true, "win": true, "boot": boot,
           "trouble": trouble, "restarting": SOON.load(Ordering::SeqCst),
           "waiting": WAITING.load(Ordering::SeqCst)})
}

// ── 저장 ────────────────────────────────────────────────────────────

/// 새 기상청 키를 어느 주소로 부를지 묻는다(probe.rs) — Err 는 저장하지 않는 까닭
pub async fn pick(key: &str) -> Result<probe::Pick, String> {
    probe::pick(&|k| std::env::var(k).ok(), base_now().as_deref(), key).await
}

#[derive(Debug, PartialEq)]
pub struct Saved {
    /// 다시 켜야 쓰인다(아니면 바뀐 것이 없다)
    pub restart: bool,
    pub note: String,
}

/// 저장(값이 비면 지우기). 디스크까지 쓴 뒤에 돌아온다 — 다시 켜기는 부르는 쪽이 답한 뒤에([`restart`]).
pub fn save(name: &str, value: &str, base: Option<&str>) -> Result<Saved, SaveErr> {
    let (Some(p), Some(n)) = (file(), NOW.get()) else {
        return Err(SaveErr::NoFile);
    };
    let _g = SAVE.lock().unwrap_or_else(PoisonError::into_inner);
    let got = save_at(&p, name, value, base, &|k| n.env.get(k).cloned())?;
    tracing::warn!(
        name,
        cleared = value.trim().is_empty(),
        "화면에서 넣은 키 파일을 고쳤다"
    );
    Ok(Saved {
        restart: got.set != n.set,
        note: got.note(name).to_owned(),
    })
}

fn save_at(
    p: &Path,
    name: &str,
    value: &str,
    base: Option<&str>,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<Plan, SaveErr> {
    if entry(name).is_none() {
        return Err(SaveErr::Bad(format!("바꿀 수 없는 키: {name}")));
    }
    let value = value.trim();
    let del = value.is_empty();
    if !del {
        check(name, value).map_err(SaveErr::Bad)?;
    }
    let old = read_file(p)
        .map_err(|e| SaveErr::Io(e.kind()))?
        .unwrap_or_default();
    if del && value_of(&parse(&old), name).is_none() {
        return Err(SaveErr::Bad(if deployed(env, name) {
            "화면에서 넣은 값이 없어 지울 것이 없다 — 지금 쓰는 것은 서버의 배포 설정(final.env) 값이다".into()
        } else {
            "넣은 값이 없어 지울 것이 없다".into()
        }));
    }
    let key = |ln: &str| {
        (!ln.trim_start().starts_with('#'))
            .then(|| ln.split_once('=').map(|(k, _)| k.trim().to_owned()))
            .flatten()
    };
    let mut lines: Vec<String> = old
        .lines()
        .filter(|ln| {
            key(ln).is_none_or(|k| k != name && !(name == KMA && k == BASE))
                && !ln.trim().is_empty()
        })
        .map(str::to_owned)
        .collect();
    if !del {
        lines.push(format!("{name}={value}"));
        if let Some(b) = base.filter(|_| name == KMA) {
            lines.push(format!("{BASE}={b}"));
        }
    }
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    // 사람이 다시 넣었다 — 이 이름은 다시 써 본다(모두 뺀 상태였으면 그것도 푼다)
    let mut skip = Skip::parse(&text_of(&side(p, ".skip")));
    skip.all = false;
    skip.names.retain(|s| s != name);
    let new = plan(&text, &skip, env);
    if del && let Some(label) = lacking(&new, env) {
        return Err(SaveErr::Bad(format!(
            "지우면 '{label}'가 아예 없어진다(서버의 배포 설정에 돌아갈 값이 없다) — 바꾸려면 새 값을 저장한다"
        )));
    }
    let io = |e: std::io::Error| SaveErr::Io(e.kind());
    write_new(p, &text).map_err(io)?;
    write_skip(p, &skip).map_err(io)?;
    let _ = std::fs::remove_file(side(p, ".boot"));
    Ok(new)
}

/// 저장한 값의 끝 네 글자(화면이 '적용됐다'에 견준다)
pub fn tail_of(name: &str, value: &str) -> String {
    tail(name, value.trim())
}

/// 답을 보낸 뒤 서버를 끝낸다 — 도커가 다시 띄운다. 이미 예약했으면 그것 하나로(파일은 그때 읽는다).
/// 만들고 있는 보고서가 있으면 기다린다 — 여기서 만드는 것은 20분까지, 보고서 서버가 만들고 있다는 것(이 서버의 자료를 읽는다)은 3분까지.
pub fn restart(out: Option<Arc<Outbound>>) {
    if SOON.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let t0 = Instant::now();
        loop {
            let here = crate::reports::busy() && t0.elapsed() < WAIT_HERE;
            let there = !here
                && t0.elapsed() < WAIT_THERE
                && match &out {
                    Some(o) => crate::reports::making(o).await,
                    None => false,
                };
            if !here && !there {
                break;
            }
            if !WAITING.swap(true, Ordering::SeqCst) {
                tracing::warn!("키를 바꿨다 — 만들고 있는 보고서가 끝나면 서버를 다시 켠다");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        settle();
        tracing::warn!("키를 바꿨다 — 새 값으로 다시 켜려고 끝낸다");
        crate::cutover::finish();
    });
}

#[cfg(test)]
mod tests;
