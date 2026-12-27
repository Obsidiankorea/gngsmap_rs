//! 운영 수집 고리 — 파이썬 판 스케줄러(app/main.py lifespan · run_one · _nightly)를 gn-server 안에서. **최종 갈아타기 전용, 꺼짐이 기본.**
//!
//! 스위치 `GN_COLLECT_ALL=1`(정확히 이 글). 꺼져 있으면 이 파일의 어떤 코드도 돌지 않는다 — 기상청 요청 0 · 쓰기 0,
//! `POST /api/refresh/{kind}` 는 오늘처럼 파이썬 판으로 넘기고 `/api/rain` 은 빈 시각이 있으면 넘긴다.
//!
//! 켰을 때 하는 일(파이썬 판 그대로):
//! - 수집기(gn-collect 라이브러리 — 차분 시험을 지난 그 코드) rain · forecast · minute · alerts · qpf · short · grid · odam · snow · prefetch 를
//!   `intervals()`(기본 `config.INTERVALS` 위에 설정 `intervals`, 절약 모드 `api_saver`) 주기로 **운영 state(GN_STATE)** 에 쓴다.
//!   APScheduler `interval` · `max_instances=1` · `coalesce=True` · `misfire_grace_time=1`: 첫 칸은 켠 때 + 주기, 칸은 고정 격자, 도는 동안 지난 칸 ·
//!   1초 넘게 늦은 칸은 건너뜀. 수집기마다 잠금(`_locks`) — 수동 조회 · 켤 때 한 번은 기다렸다 돈다.
//! - 켜자마자 한 번씩(`create_task(run_one)`) + `alerts.backfill_raw()`(alerts 를 끄지 않았을 때). 받는 곳이 server · mix 면 하지 않는다.
//! - 주기 설정이 바뀌면 모든 칸을 '지금 + 주기'로 다시 건다(`reschedule_all`) — Rust 의 `PUT /api/settings/intervals` · `saver` 는 곧바로(`resched`),
//!   DB 를 밖에서 바꾸면 30초 안에(파이썬 판 sync_settings).
//! - 밤 04:20 `_nightly`(백업 + 정리, gn-collect `maint::nightly`) — 받는 곳 local · mix 에서. 1초 넘게 늦으면 그날은 건너뜀.
//! - 실패는 `collect_log` 에 이 컴퓨터 시계로(run_one). 수동 조회 `POST /api/refresh/{kind}`(write.rs) · `/api/rain` 빈 시각 채우기(rain.rs).
//!
//! 켜는 조건(하나라도 없으면 **뜨지 않는다**): `GN_WRITE=1`(쓸 수 있는 GN_STATE) · `GN_COLLECT_STATE` 없음(시험 state 변수) ·
//! state 에 시험 표지 없음 · 기상청 주소 · 키(gn-collect `guard::kma_config` — loopback 만, 진짜 기상청은 `GN_COLLECT_LIVE=1` 과 글자 그대로의
//! 글자 그대로의 주소 둘 가운데 하나 — 기관 계정 `https://apihub-pub.kma.go.kr` · 일반 계정 `https://apihub.kma.go.kr`, 키는 `GN_COLLECT_KMA_KEY` 또는 한 덩이 파일 `GN_COLLECT_KMA_KEY_FILE`) ·
//! **파이썬 판 스케줄러가 돌지 않음**(`state/runtime.json` 이 90초 안이고 `collecting` 이 거짓이 아니면 거절, 최근 3분 안에 남의 수집 기록이 있으면 거절) ·
//! 다른 gn-server 가 같은 state 를 잡고 있지 않음(`state/.gn-collect-all.lock` 잠금). 도는 동안 파이썬 판이 다시 나타나면 그동안 수집을 쉰다.
//! 상태 파일 `state/gn-collect-all.json`(30초마다 · 실행마다 — 키는 쓰지 않는다).
//!
//! 보고서 서버용(파이썬 판에 없던 것, docs/REPORT-DATA.md): `GN_COLLECT_NURI_BASE` 가 있으면 날씨누리 그림 수집기 `nuri`
//! (gn-collect `nuri` — 10분, 설정 `intervals` 밖)도 같은 고리 · 같은 쉬기 규칙으로 돈다. 없으면 돌지 않는다.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    fs::File,
    path::Path,
    rc::Rc,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, bail};
use chrono::{Local, NaiveDateTime};
use gn_collect::{
    Ctx, dispatch, guard, kma::Kma, maint, maintdaily, nuri, record_failure, store::Store,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    time::Instant,
};

use crate::{AppState, db::Db, setting};

/// 켜졌을 때만 — 수동 조회 · `/api/rain` 이 쓴다
pub static SWITCH: OnceLock<Arc<Runner>> = OnceLock::new();

/// 파이썬 판 `COLLECTORS` 가운데 이 고리가 도는 것(dict 차례). bangjae 는 옮기지 않았고(사용자 결정 12-04), tide 는 `GN_TIDE`(tide.rs)가 따로 돈다.
pub const KINDS: [&str; 10] = [
    "rain", "forecast", "minute", "alerts", "qpf", "short", "grid", "odam", "snow", "prefetch",
];
/// 상태 파일 · 잠금 파일(state 폴더 안)
pub const STATUS: &str = "gn-collect-all.json";
pub const LOCK: &str = ".gn-collect-all.lock";
/// 파이썬 판 runtime.json 을 믿는 나이(초) — runtime.rs 와 같다(파이썬 판은 30초마다 다시 쓴다)
const PY_FRESH: f64 = 90.0;
/// 켤 때 이 안에 남의 수집 기록(collect_log.tried_at)이 있으면 거절(분)
const QUIET_MIN: i64 = 3;
/// APScheduler misfire_grace_time(초) — 이보다 넘게 늦은 칸은 건너뛴다
const GRACE: Duration = Duration::from_secs(1);
/// 설정 다시 읽기 · 상태 파일(파이썬 판 SHARED_EVERY)
const EVERY: Duration = Duration::from_secs(30);

/// 수동 조회 이름 → 고리 이름. bangjae 는 '옮기지 않음' 답을 낸다. 모르는 것 · tide 는 None(write.rs 가 넘긴다).
pub fn kind(name: &str) -> Option<&'static str> {
    if name == "bangjae" {
        return Some("bangjae");
    }
    KINDS.iter().find(|k| **k == name).copied()
}

fn idx(kind: &str) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

// ── 켜기 ────────────────────────────────────────────────────────────

/// 환경에서 읽은 것
#[derive(Debug)]
pub struct Conf {
    pub kma: guard::Config,
    /// 고리에서 뺄 것(수집기 이름 · `maint`) — 파이썬 판 SKIP_COLLECT 처럼(수동 조회 · rain 채우기는 끈 것도 돈다)
    pub skip: Vec<&'static str>,
    /// 날씨누리 그림(`GN_COLLECT_NURI_BASE`) — 없으면 그 수집기는 돌지 않는다
    pub nuri: Option<nuri::Conf>,
}

/// `GN_COLLECT_ALL=1` 이 아니면 Ok(None). 켰는데 조건이 모자라면 Err(뜨지 않는다). 키 파일은 `GN_COLLECT_KMA_KEY_FILE` 하나만 읽는다.
pub fn conf(
    get: &impl Fn(&str) -> Option<String>,
    read: impl Fn(&Path) -> std::io::Result<String>,
    state: Option<&Path>,
    writes: bool,
) -> anyhow::Result<Option<Conf>> {
    match get("GN_COLLECT_ALL").as_deref() {
        None | Some("") => return Ok(None),
        Some("1") => {}
        Some(_) => bail!("GN_COLLECT_ALL 은 1 이거나 없어야 한다"),
    }
    let Some(state) = state else {
        bail!("GN_COLLECT_ALL=1 인데 GN_STATE 가 없다");
    };
    if !writes {
        bail!("GN_COLLECT_ALL=1 은 GN_WRITE=1(쓸 수 있는 GN_STATE)과 같이 켠다 — 운영 DB 에 쓴다");
    }
    if get("GN_COLLECT_STATE").is_some_and(|s| !s.is_empty()) {
        bail!(
            "GN_COLLECT_ALL=1 은 GN_STATE(운영 state)에 쓴다 — 시험 state 변수 GN_COLLECT_STATE 는 빼라(헷갈린 배치로 본다)"
        );
    }
    if state.join(guard::MARK).exists() {
        bail!(
            "GN_STATE 에 시험 state 표지({}) 가 있다 — 운영 state 가 아니다",
            guard::MARK
        );
    }
    let kma = guard::kma_config(get, read, state.to_path_buf())
        .map_err(|why| anyhow::anyhow!("GN_COLLECT_ALL=1 거절: {why}"))?;
    let mut skip: Vec<&'static str> = Vec::new();
    for n in get("GN_COLLECT_SKIP")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        let Some(k) = KINDS
            .iter()
            .chain(["maint", nuri::KIND].iter())
            .find(|k| **k == n)
            .copied()
        else {
            bail!(
                "GN_COLLECT_SKIP 에 모르는 이름: {n} — {} · maint · nuri",
                KINDS.join(",")
            );
        };
        if !skip.contains(&k) {
            skip.push(k);
        }
    }
    let nuri = nuri::config(get).map_err(|why| anyhow::anyhow!("GN_COLLECT_ALL=1 거절: {why}"))?;
    Ok(Some(Conf { kma, skip, nuri }))
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// 파이썬 판 스케줄러가 이 state 에서 도는 것 같은가 — 그 까닭. `state/runtime.json`(파이썬 판 runtime_write, 30초마다)이
/// 90초 안에 쓰였고 `collecting` 이 거짓이 아니면(NO_COLLECT=1 · 받는 곳 server 로 멈춘 판만 거짓) 돈다고 본다.
/// 파일이 갓 바뀌었는데 읽지 못하면(쓰는 중 · 모양이 다름) 돈다고 본다(안전 쪽).
pub fn python_scheduler(state: &Path, now: f64) -> Option<String> {
    let p = state.join("runtime.json");
    let text = std::fs::read_to_string(&p).ok()?;
    let fresh_mtime = std::fs::metadata(&p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .is_some_and(|d| now - d.as_secs_f64() <= PY_FRESH);
    let v: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) if fresh_mtime => {
            return Some(
                "state/runtime.json 이 갓 바뀌었는데 읽지 못했다 — 파이썬 판이 도는 것으로 본다"
                    .into(),
            );
        }
        Err(_) => return None,
    };
    let at = v.get("at").and_then(Value::as_f64);
    let fresh = match at {
        Some(at) => now - at <= PY_FRESH,
        None => fresh_mtime,
    };
    if !fresh {
        return None;
    }
    match v.get("collecting") {
        Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(format!(
            "파이썬 판 스케줄러가 돈다(state/runtime.json collecting=true, pid {}) — 파이썬 판을 끄거나 NO_COLLECT=1 로 다시 띄운 뒤 켠다",
            v.get("pid").map_or("?".into(), Value::to_string)
        )),
        _ => {
            Some("state/runtime.json 에 collecting 칸이 없다 — 파이썬 판이 도는 것으로 본다".into())
        }
    }
}

/// 켤 때 — 최근 `QUIET_MIN` 분 안에 collect_log 의 **이 고리 몫**(`KINDS` · `nuri`) 줄이 바뀌었는데 이 고리의 상태 파일이
/// 그보다 오래됐으면 남(옛 파이썬 판 — runtime.json 을 쓰지 않는 판, 또는 다른 수집기)이 쓰는 중으로 본다.
///
/// 이 고리 밖에서 쓰이는 줄(sansatai — 같은 서버의 watch 스케줄러, bangjae — 파이썬 판에만)은 보지 않는다. 그 줄은 이 고리의
/// 상태 파일을 갱신하지 않아서, 옛 서버가 그 줄을 쓴 직후 배포로 꺼지면 새 서버가 남의 기록으로 보고 뜨지 않았다(12-16 03:58,
/// 옛 서버의 10분마다 산사태 수집). 파이썬 판 · 다른 수집기는 rain · minute 같은 이 고리 몫을 늘 쓰므로 그대로 막힌다.
pub fn foreign_recent(
    con: &Connection,
    now: NaiveDateTime,
    own_last: Option<NaiveDateTime>,
) -> rusqlite::Result<Option<String>> {
    let own: Vec<&str> = KINDS.iter().copied().chain([nuri::KIND]).collect();
    let marks = vec!["?"; own.len()].join(",");
    let last: Option<String> = con
        .query_row(
            &format!("SELECT MAX(tried_at) FROM collect_log WHERE kind IN ({marks})"),
            rusqlite::params_from_iter(&own),
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(last) = last else { return Ok(None) };
    let floor = (now - chrono::Duration::minutes(QUIET_MIN))
        .format("%Y-%m-%d %H:%M")
        .to_string();
    if last < floor {
        return Ok(None);
    }
    if let Some(own) = own_last
        && own.format("%Y-%m-%d %H:%M").to_string() >= last
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "collect_log 에 {QUIET_MIN}분 안의 수집 기록({last})이 있는데 이 고리가 쓴 것이 아니다 — 파이썬 판(runtime.json 을 쓰지 않는 옛 판일 수도) · 다른 수집기를 끄고 {QUIET_MIN}분 뒤에 켠다"
    )))
}

/// 앞 실행의 상태 파일 시각(지역 시각)
fn own_last(state: &Path) -> Option<NaiveDateTime> {
    let t = std::fs::read_to_string(state.join(STATUS)).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    NaiveDateTime::parse_from_str(v.get("at_local")?.as_str()?, "%Y-%m-%d %H:%M:%S").ok()
}

/// 같은 state 에 둘이 돌지 않게 — 프로세스가 살아 있는 동안 쥔다(flock; 같은 컴퓨터의 다른 컨테이너도 막는다)
fn take_lock(state: &Path) -> anyhow::Result<File> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join(LOCK))
        .context("state/.gn-collect-all.lock 을 못 만든다")?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => {
            bail!("다른 gn-server 의 수집 고리가 이 state 를 쥐고 있다(state/{LOCK}) — 하나만 켠다")
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e).context("수집 고리 잠금을 못 잡는다"),
    }
}

/// 켤 때 막을 것 — 파이썬 판 · 남의 수집 기록
pub fn preflight(db: &Db, now: NaiveDateTime) -> anyhow::Result<()> {
    if let Some(why) = python_scheduler(&db.state, now_secs()) {
        bail!("GN_COLLECT_ALL=1 거절: {why}");
    }
    let con = db.open().context("GN_STATE DB 를 못 읽는다")?;
    if let Some(why) = foreign_recent(&con, now, own_last(&db.state))? {
        bail!("GN_COLLECT_ALL=1 거절: {why}");
    }
    let iv = crate::conf::intervals(&con)?;
    if iv.as_ref().and_then(|m| ivs_of(m)).is_none() {
        bail!(
            "GN_COLLECT_ALL=1 거절: 설정 intervals · api_saver 를 읽지 못한다(파이썬 판도 켤 때 멈출 꼴)"
        );
    }
    Ok(())
}

/// main — 스위치를 읽어 켠다(다른 서버 안 일 스위치를 읽은 뒤에 부른다 — 무엇이 Rust 에 없는지 알리려고)
pub fn start(app: &AppState, writes: bool) -> anyhow::Result<()> {
    let get = |k: &str| std::env::var(k).ok();
    let state = app.db.as_ref().map(|d| d.state.clone());
    let Some(c) = conf(
        &get,
        |p| std::fs::read_to_string(p),
        state.as_deref(),
        writes,
    )?
    else {
        tracing::info!(
            "운영 수집 고리 꺼짐(GN_COLLECT_ALL) — 수집은 파이썬 판, 수동 조회 · rain 채우기는 넘긴다"
        );
        return Ok(());
    };
    let db = app.db.clone().context("GN_STATE")?;
    preflight(&db, Local::now().naive_local())?;
    let lock = take_lock(&db.state)?;
    let jobs = server_jobs(app);
    let missing: Vec<&str> = jobs.iter().filter(|(_, on)| !on).map(|(n, _)| *n).collect();
    tracing::warn!(
        kma = %c.kma.kma_base,
        live = c.kma.live,
        verify_tls = c.kma.verify_tls,
        skip = ?c.skip,
        "운영 수집 고리 켜짐(GN_COLLECT_ALL=1) — 기상청 수집기 · 밤 정리를 Rust 가 운영 state 에 쓴다. 파이썬 판 스케줄러는 꺼져 있어야 한다"
    );
    if !missing.is_empty() {
        tracing::warn!(
            ?missing,
            "파이썬 판 주기 일 가운데 Rust 에서 꺼진 것 — 파이썬 판을 끄면 이 일은 아무도 하지 않는다(각 스위치 · PORTING.md '운영 수집 고리')"
        );
    }
    let r = Runner::spawn(db, c, lock, jobs)?;
    let _ = SWITCH.set(r);
    Ok(())
}

/// 파이썬 판 스케줄러의 수집기 밖 일 — Rust 판에서 켜졌나(judgewarm 은 옮길 것 없음 — 판정은 요청마다 셈)
fn server_jobs(app: &AppState) -> Vec<(&'static str, bool)> {
    vec![
        ("tide", app.tide.is_some()),
        ("river", crate::river::SWITCH.get().is_some()),
        ("its", crate::its::SWITCH.get().is_some()),
        ("safety", crate::safety::SWITCH.get().is_some()),
        ("sansatai", crate::watch::sansatai::SWITCH.get().is_some()),
        ("lawwatch", crate::watch::LAW.get().is_some()),
        ("rhwpwatch", crate::watch::RHWP.get().is_some()),
        ("aiwatch", crate::aiwatch::SWITCH.get().is_some()),
        ("reportwait", app.out.as_ref().is_some_and(|o| o.tick)),
    ]
}

// ── 바깥에서 부르는 것 ───────────────────────────────────────────────

enum Cmd {
    Run(&'static str, oneshot::Sender<Result<(), String>>),
    Fill(&'static str),
    Resched,
}

pub struct Runner {
    tx: mpsc::UnboundedSender<Cmd>,
    busy: Arc<[AtomicBool; KINDS.len()]>,
    _lock: File,
}

impl Runner {
    /// 그 수집기가 지금 도는가 — 파이썬 판 `_locks[kind].locked()`
    pub fn busy(&self, kind: &str) -> bool {
        self.busy[idx(kind)].load(Ordering::SeqCst)
    }

    /// 수동 조회 — 파이썬 판 run_one(잠금을 기다렸다 돈다). Err 는 수집기 오류 글(파이썬 판 `error`).
    pub async fn refresh(&self, kind: &'static str) -> Result<(), String> {
        if kind == "bangjae" {
            return Err(
                "스방(bangjae) 수집은 Rust 판에 없다 — 옮기지 않기로 했다(2026-12-04)".into(),
            );
        }
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Cmd::Run(kind, tx)).is_err() {
            return Err("수집 고리가 멈췄다".into());
        }
        rx.await
            .unwrap_or_else(|_| Err("수집 고리가 멈췄다".into()))
    }

    /// `/api/rain` 빈 시각 채우기 — 기다리지 않는다
    pub fn fill(&self, kind: &'static str) {
        let _ = self.tx.send(Cmd::Fill(kind));
    }
}

/// Rust 가 주기 · 절약 모드를 썼다(edit.rs) — 파이썬 판 reschedule_all. 고리가 꺼져 있으면 아무것도 안 한다.
pub fn resched() {
    if let Some(r) = SWITCH.get() {
        let _ = r.tx.send(Cmd::Resched);
    }
}

/// 파이썬 판 rain.want_depth — 보관 깊이를 늘렸으면 Some(true). 저장 값이 정수가 아니면 None(파이썬 판 int() 와 같은 답을 장담 못 함 — 넘긴다).
pub fn want_depth(db: &Db, con: &Connection, hours: i64) -> anyhow::Result<Option<bool>> {
    let cur = match setting::get(con, "rain_depth")? {
        None => 26,
        Some(v) => match v.as_i64() {
            Some(n) => n,
            None => return Ok(None),
        },
    };
    let want = (hours.max(1) + 2).min(200);
    if want <= cur {
        return Ok(Some(false));
    }
    db.open_rw()?.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES('rain_depth', ?1)",
        [want.to_string()],
    )?;
    tracing::info!("보관 깊이 {cur} → {want}시간");
    Ok(Some(true))
}

/// `/api/refresh/{kind}?force=` — FastAPI bool 로 읽히는가(qpf 의 force 는 파이썬 판에서도 쓰이지 않는다 — 값은 버린다)
pub fn force_ok(query: Option<&str>) -> bool {
    let Some(p) = crate::query::params(query, &["force"]) else {
        return false;
    };
    p.get("force").is_none_or(|v| {
        matches!(
            v.to_ascii_lowercase().as_str(),
            "0" | "off" | "f" | "false" | "n" | "no" | "1" | "on" | "t" | "true" | "y" | "yes"
        )
    })
}

// ── 고리(한 스레드 · current_thread — 수집기 future 는 Send 가 아니다) ─────

type Ivs = HashMap<&'static str, Duration>;

/// conf::intervals 의 값 → 고리 수집기 주기. 숫자가 아니면 None.
fn ivs_of(m: &serde_json::Map<String, Value>) -> Option<Ivs> {
    let mut out = HashMap::new();
    for k in KINDS {
        let secs = m.get(k)?.as_f64()?;
        if !secs.is_finite() {
            return None;
        }
        out.insert(k, Duration::from_secs_f64(secs.max(1.0)));
    }
    Some(out)
}

#[derive(Default)]
struct Stat {
    every: u64,
    runs: u64,
    fails: u64,
    last_at: String,
    last_ok: Option<bool>,
    last_detail: String,
}

struct Core {
    db: Db,
    st: Store,
    kma: Kma,
    nuri: Option<nuri::Nuri>,
    conf: Conf,
    locks: [Mutex<()>; KINDS.len()],
    busy: Arc<[AtomicBool; KINDS.len()]>,
    stats: RefCell<BTreeMap<&'static str, Stat>>,
    maint: RefCell<Value>,
    jobs: Vec<(&'static str, bool)>,
    /// 지금 쉬는 까닭(파이썬 판이 돎 · 받는 곳 server) — 바뀔 때만 로그
    paused: RefCell<Option<String>>,
}

/// busy 를 끄는 것을 잊지 않게
struct Busy<'a>(&'a AtomicBool);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn wall() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

impl Core {
    /// 파이썬 판 run_one
    async fn run_one(&self, kind: &'static str) -> Result<(), String> {
        let i = idx(kind);
        let _g = self.locks[i].lock().await;
        self.busy[i].store(true, Ordering::SeqCst);
        let _b = Busy(&self.busy[i]);
        let cx = Ctx {
            kma: &self.kma,
            st: &self.st,
            now: Local::now().naive_local(),
        };
        // collect_log 를 쓰기 전에 상태 파일 시각부터 — 쓴 뒤 상태 파일을 고치기 전에 꺼져도(배포 docker rm -f)
        // 새 서버가 그 기록(tried_at = cx.now 의 분)을 이 고리 것으로 알아본다
        self.write_status();
        let res = dispatch(kind, &cx).await;
        self.note(kind, res)
    }

    /// 날씨누리 그림 한 번(켜졌을 때만) — run_one 과 같은 기록
    async fn run_nuri(&self) -> Result<(), String> {
        let Some(n) = &self.nuri else {
            return Ok(());
        };
        let now = Local::now().naive_local();
        self.write_status(); // run_one 과 같은 까닭 — 기록보다 먼저
        let res = nuri::collect(n, &self.st, now).await;
        self.note(nuri::KIND, res)
    }

    /// 실패를 collect_log 에(이 컴퓨터 시계) · 상태 파일 수를 올린다
    fn note(&self, kind: &'static str, res: Result<(), gn_collect::Fail>) -> Result<(), String> {
        let out = match &res {
            Ok(()) => Ok(()),
            Err(e) => {
                tracing::warn!(kind, error = %e, "수집 실패");
                // 실패 기록은 그때의 분으로 쓰인다 — 그보다 먼저 상태 파일 시각을
                self.write_status();
                record_failure(&self.st, kind, e);
                Err(e.to_string())
            }
        };
        {
            let mut stats = self.stats.borrow_mut();
            let s = stats.entry(kind).or_default();
            s.runs += 1;
            s.last_at = wall();
            s.last_ok = Some(out.is_ok());
            s.last_detail = out.as_ref().err().cloned().unwrap_or_default();
            if out.is_err() {
                s.fails += 1;
            }
        }
        self.write_status();
        out
    }

    /// 지금 고리가 돌아도 되나 — 파이썬 판 스케줄러가 돌면 쉰다, 받는 곳이 server · mix 면(파이썬 판 sched.pause · _mix) 쉰다.
    /// 기상청에 더 묻지 않기로 했으면(PC 자체 수집 중 나스가 돌아옴 — via.rs `watch` 가 이미 로그에 적었다) 아주 쉰다
    fn may_run(&self, maint: bool) -> bool {
        if let Some(why) = self.kma.closed() {
            *self.paused.borrow_mut() = Some(why.to_owned());
            return false;
        }
        let why = python_scheduler(&self.db.state, now_secs()).or_else(|| {
            match self
                .db
                .open()
                .and_then(|c| Ok((setting::origin_local(&c)?, mix(&c)?)))
            {
                Ok((true, _)) => None,
                Ok((false, true)) if maint => None,
                Ok((false, _)) => Some("받는 곳이 server · mix — 이 서버는 수집하지 않는다".into()),
                Err(e) => Some(format!("설정을 못 읽었다: {e}")),
            }
        });
        let mut p = self.paused.borrow_mut();
        if *p != why {
            match &why {
                Some(w) => tracing::warn!(why = %w, "운영 수집 고리 쉼"),
                None => tracing::warn!("운영 수집 고리 다시 돎"),
            }
            *p = why.clone();
        }
        why.is_none()
    }

    fn status_json(&self) -> Value {
        let kinds: serde_json::Map<String, Value> = self
            .stats
            .borrow()
            .iter()
            .map(|(k, s)| {
                (
                    k.to_string(),
                    json!({"every_s": s.every, "runs": s.runs, "fails": s.fails, "last_at": s.last_at,
                           "last_ok": s.last_ok, "last_detail": s.last_detail}),
                )
            })
            .collect();
        json!({
            "v": 1,
            "pid": std::process::id(),
            "at": now_secs(),
            "at_local": wall(),
            "version": std::env::var("APP_VERSION").unwrap_or_default(),
            "kma_base": self.conf.kma.kma_base,
            "live": self.conf.kma.live,
            "verify_tls": self.conf.kma.verify_tls,
            "skip": self.conf.skip,
            "paused": *self.paused.borrow(),
            "kinds": kinds,
            "maint": *self.maint.borrow(),
            "server_jobs": self.jobs.iter().map(|(n, on)| (n.to_string(), json!(on))).collect::<serde_json::Map<_, _>>(),
        })
    }

    fn write_status(&self) {
        let p = self.db.state.join(STATUS);
        let tmp = self.db.state.join(format!(".{STATUS}.tmp"));
        let body = serde_json::to_vec_pretty(&self.status_json()).unwrap_or_default();
        if let Err(e) = std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, &p)) {
            tracing::warn!(error = %e, "수집 고리 상태 파일을 못 썼다");
        }
    }

    fn intervals(&self) -> Option<Ivs> {
        let con = self.db.open().ok()?;
        let m = crate::conf::intervals(&con).ok()??;
        ivs_of(&m)
    }

    fn apply_every(&self, iv: &Ivs) {
        let mut stats = self.stats.borrow_mut();
        for (k, d) in iv {
            stats.entry(k).or_default().every = d.as_secs();
        }
    }
}

/// 받는 곳이 mix 인가 — 파이썬 판 origin.mode() == "mix"(밤 정리는 mix 에서도 돈다)
fn mix(con: &Connection) -> rusqlite::Result<bool> {
    Ok(matches!(
        setting::get(con, "origin")?,
        Some(Value::Object(o)) if o.get("mode").and_then(Value::as_str) == Some("mix")
    ))
}

/// 다음 칸 — 지난 칸에서 주기씩, 이미 지난 칸은 건너뛴다(coalesce · max_instances=1)
pub fn next_tick(prev: Instant, every: Duration, now: Instant) -> Instant {
    let mut n = prev + every;
    while n <= now {
        n += every;
    }
    n
}

async fn kind_loop(core: Rc<Core>, kind: &'static str, mut rx: watch::Receiver<Ivs>) {
    let every_of = |rx: &watch::Receiver<Ivs>| {
        rx.borrow()
            .get(kind)
            .copied()
            .unwrap_or(Duration::from_secs(600))
    };
    let mut every = every_of(&rx);
    let mut next = Instant::now() + every;
    loop {
        tokio::select! {
            biased;
            r = rx.changed() => {
                if r.is_err() {
                    return;
                }
                // reschedule("interval", seconds=sec) — 칸을 지금부터 다시
                every = every_of(&rx);
                next = Instant::now() + every;
                continue;
            }
            () = tokio::time::sleep_until(next) => {}
        }
        if Instant::now().saturating_duration_since(next) > GRACE {
            tracing::warn!(kind, "칸을 1초 넘게 늦게 깨어 건너뛴다(misfire_grace_time)");
        } else if core.may_run(false) {
            let _ = core.run_one(kind).await;
        }
        next = next_tick(next, every, Instant::now());
    }
}

/// 날씨누리 그림 — 켤 때 한 번(받는 곳 local 일 때) · 그다음 10분마다. 설정 주기 밖이라 다시 걸기가 없다.
async fn nuri_loop(core: Rc<Core>) {
    let every = Duration::from_secs(nuri::EVERY_SECS);
    core.stats.borrow_mut().entry(nuri::KIND).or_default().every = nuri::EVERY_SECS;
    let mut next = Instant::now();
    loop {
        tokio::time::sleep_until(next).await;
        if core.may_run(false) {
            let _ = core.run_nuri().await;
        }
        next = next_tick(next, every, Instant::now());
    }
}

async fn maint_loop(core: Rc<Core>) {
    let mut after = Local::now().naive_local();
    loop {
        let fire = maintdaily::next_fire(after);
        loop {
            let now = Local::now().naive_local();
            if now >= fire {
                break;
            }
            let left = (fire - now).to_std().unwrap_or(Duration::ZERO);
            tokio::time::sleep(left.min(Duration::from_secs(60))).await;
        }
        after = fire + chrono::Duration::seconds(1);
        let late = Local::now().naive_local() - fire;
        if late > maintdaily::GRACE {
            tracing::warn!(%fire, "밤 정리 차례를 1초 넘게 늦게 깨어 건너뛴다");
            continue;
        }
        if core.conf.skip.contains(&"maint") || !core.may_run(true) {
            continue;
        }
        let state = core.db.state.clone();
        let res = tokio::task::spawn_blocking(move || -> Result<String, String> {
            let st = Store::open(&state).map_err(|e| e.to_string())?;
            match maint::nightly(&st, &state, Local::now().naive_local()) {
                Ok(rep) if rep.auto => Ok(format!(
                    "지움 {:?} · 고아 qpf 폴더 {}",
                    rep.removed, rep.orphan_dirs
                )),
                Ok(_) => Ok("자동 정리 꺼짐(retention.auto)".into()),
                Err(e) => Err(e.to_string()),
            }
        })
        .await
        .unwrap_or_else(|e| Err(format!("밤 정리가 멈췄다: {e}")));
        match &res {
            Ok(m) => tracing::info!("밤 정리: {m}"),
            Err(e) => tracing::warn!(error = %e, "밤 정리 실패"),
        }
        *core.maint.borrow_mut() = json!({"last_at": wall(), "ok": res.is_ok(),
            "detail": res.unwrap_or_else(|e| e)});
        core.write_status();
    }
}

impl Runner {
    fn spawn(
        db: Db,
        conf: Conf,
        lock: File,
        jobs: Vec<(&'static str, bool)>,
    ) -> anyhow::Result<Arc<Self>> {
        let st = Store::open(&db.state).context("운영 DB 를 수집기로 못 연다")?;
        let kma = Kma::new(&conf.kma).context("기상청 HTTP 클라이언트")?;
        let nuri = match &conf.nuri {
            Some(c) => Some(nuri::Nuri::new(c).context("날씨누리 HTTP 클라이언트")?),
            None => None,
        };
        let busy: Arc<[AtomicBool; KINDS.len()]> =
            Arc::new(std::array::from_fn(|_| AtomicBool::new(false)));
        let (tx, rx) = mpsc::unbounded_channel();
        let core = Core {
            db,
            st,
            kma,
            nuri,
            conf,
            locks: std::array::from_fn(|_| Mutex::new(())),
            busy: busy.clone(),
            stats: RefCell::default(),
            maint: RefCell::new(Value::Null),
            jobs,
            paused: RefCell::new(None),
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        std::thread::Builder::new()
            .name("gn-collect-all".into())
            .spawn(move || {
                let local = tokio::task::LocalSet::new();
                local.block_on(&rt, drive(Rc::new(core), rx));
            })?;
        Ok(Arc::new(Self {
            tx,
            busy,
            _lock: lock,
        }))
    }
}

/// 고리 본체 — 켤 때 한 번 · 수집기 칸 · 밤 정리 · 설정 다시 읽기 · 명령
async fn drive(core: Rc<Core>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    let Some(iv) = core.intervals() else {
        tracing::error!("주기 설정을 못 읽어 운영 수집 고리를 멈춘다");
        return;
    };
    core.apply_every(&iv);
    let (iv_tx, iv_rx) = watch::channel(iv.clone());
    // 켜자마자 한 번씩 + 특보 원자료 72시간(파이썬 판: 받는 곳 local 일 때만)
    if core.may_run(false) {
        for k in KINDS {
            if !core.conf.skip.contains(&k) {
                let c = core.clone();
                tokio::task::spawn_local(async move {
                    let _ = c.run_one(k).await;
                });
            }
        }
        if !core.conf.skip.contains(&"alerts") {
            let c = core.clone();
            tokio::task::spawn_local(async move {
                let cx = Ctx {
                    kma: &c.kma,
                    st: &c.st,
                    now: Local::now().naive_local(),
                };
                // 파이썬 판은 create_task 로 띄워 예외를 아무 데도 적지 않는다
                match dispatch("alerts_backfill", &cx).await {
                    Ok(()) => tracing::info!("특보 원자료 72시간 채움 끝"),
                    Err(e) => tracing::warn!(error = %e, "특보 원자료 채움 실패"),
                }
            });
        }
    }
    for k in KINDS {
        if !core.conf.skip.contains(&k) {
            tokio::task::spawn_local(kind_loop(core.clone(), k, iv_rx.clone()));
        }
    }
    tokio::task::spawn_local(maint_loop(core.clone()));
    if core.nuri.is_some() && !core.conf.skip.contains(&nuri::KIND) {
        tokio::task::spawn_local(nuri_loop(core.clone()));
    }
    core.write_status();
    let mut applied = iv;
    let mut tick = tokio::time::interval_at(Instant::now() + EVERY, EVERY);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                // 파이썬 판 sync_settings — 밖에서 바뀌었으면 다시 건다
                if let Some(cur) = core.intervals()
                    && cur != applied
                {
                    tracing::info!("수집 주기가 바뀌었다 — 다시 건다");
                    core.apply_every(&cur);
                    iv_tx.send_replace(cur.clone());
                    applied = cur;
                }
                core.may_run(false);
                core.write_status();
            }
            cmd = rx.recv() => match cmd {
                None => return,
                Some(Cmd::Run(kind, reply)) => {
                    if let Some(why) = python_scheduler(&core.db.state, now_secs()) {
                        let _ = reply.send(Err(format!("Rust 수집 고리는 쉰다 — {why}")));
                        continue;
                    }
                    let c = core.clone();
                    tokio::task::spawn_local(async move {
                        let _ = reply.send(c.run_one(kind).await);
                    });
                }
                Some(Cmd::Fill(kind)) => {
                    if !core.busy[idx(kind)].load(Ordering::SeqCst) && core.may_run(false) {
                        let c = core.clone();
                        tokio::task::spawn_local(async move {
                            let _ = c.run_one(kind).await;
                        });
                    }
                }
                Some(Cmd::Resched) => {
                    // 쓰기가 끝나기를 잠깐 기다린 뒤 읽는다. 파이썬 판 reschedule_all 은 같아도 모든 칸을 다시 건다
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    if let Some(cur) = core.intervals() {
                        core.apply_every(&cur);
                        iv_tx.send_replace(cur.clone());
                        applied = cur;
                        core.write_status();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
