//! 시연(스냅숏) · 지형 조각 — 파이썬 판 app/snaps.py · config(GN_DEMO · GN_SNAP · GN_SNAPS · GN_SNAP_STATE) ·
//! main.api_snaps_make · api_snaps_delete · snap_open · terrain_tile. **파이썬 판 없이(GN_NO_PYTHON=1)만** 쓴다.
//!
//! - 실황 서버(GN_NO_PYTHON): `POST /api/snaps`(굳히기 — 뒤에서) · `DELETE /api/snaps/{이름}` · `/terrain/t/…png`.
//!   굳히기는 파이썬 판 snaps.make 와 같은 차례(DB 사본 → 그 시각 뒤 · 사람 기록 지우기 → 격자 · 그림 복사 → 누적 구간 → meta.json).
//!   ⚠️ 특보를 그 시각으로 기상청에서 다시 읽기(alerts='kma')는 하지 않는다 — 모아 둔 특보(alerts_src 'db')로 굳힌다(바깥 호출 없음).
//! - 시연 서버(`GN_DEMO=1` 또는 `GN_SNAP=<이름>`, 기본 꺼짐): 뜰 때 굳힌 state 를 쓰는 사본(`GN_SNAP_STATE`, 기본 임시 폴더
//!   `gn-snap-<이름>`)으로 복사해 그것으로 돌고, 시계를 meta.now 에 멈춘다. 경남 AWS 덧붙이기(사본 DB) · 선행 강우 채우기 ·
//!   가짜 파견 기록 · 침수흔적 파일 · 가상 장면(하천 · 조위 · 도로 · 산사태 — scene.json)을 파이썬 판 lifespan 처럼 얹는다.
//!   `/snap/{이름}` 은 다른 시연이면 그 이름으로 **이 프로세스를 다시 띄운다**(exec — 파이썬 판 _reexec 와 같다).
//!   시연 서버는 수집 스위치를 켜면 뜨지 않는다(굳힌 시각 뒤 자료가 끼면 안 된다).

use std::{
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

use axum::{
    extract::Request,
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::Engine;
use chrono::{Duration, Local, NaiveDateTime, Timelike};
use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::{Map, Value, json};

use crate::{AppState, clock, gridnum, ported};

/// 시연 서버가 띄운 것
struct Demo {
    /// 띄운 시연 이름(굳힌 것이 하나도 없으면 None — 빈 화면)
    name: Option<String>,
    meta: Option<Value>,
    /// 가상 장면(snaps/<이름>/scene.json) — 하천 · 조위 · 도로 · 산사태
    scene: Option<Value>,
    pinned: Option<NaiveDateTime>,
    snaps: PathBuf,
}

static DEMO: OnceLock<Option<Demo>> = OnceLock::new();
/// 지금 굳히는 중인 것 {name, started, done, error, meta} — 파이썬 판 snaps.JOB
static JOB: Mutex<Option<Value>> = Mutex::new(None);
/// 굳히기는 한 번에 하나(파이썬 판 _LOCK)
static LOCK: Mutex<()> = Mutex::new(());

/// 수집 · 바깥 호출 스위치 — 시연 서버에서는 켜지 않는다
const COLLECT: [&str; 13] = [
    "GN_COLLECT_ALL",
    "GN_TIDE",
    "GN_RIVER",
    "GN_ITS",
    "GN_SAFETY",
    "GN_GEOCODE",
    "GN_LAW",
    "GN_RHWP",
    "GN_SANSATAI",
    "GN_AIWATCH",
    "GN_KMA_PASS",
    "GN_REPORTS",
    "GN_REPORTS_TICK",
];

/// 경남 AWS(스방) 덧붙이기 — 저장소 data/demo/bangjae 사본(내부망에서 받아 둔 것, tools/snap_bangjae.py)
const BANGJAE: [(&str, &[u8]); 1] = [(
    "live-20261019-0024",
    include_bytes!("../data/demo/bangjae/live-20261019-0024.json"),
)];

/// 시연 서버인가(`GN_DEMO` · `GN_SNAP`)
pub fn demo() -> bool {
    DEMO.get().is_some_and(Option::is_some)
}

fn the() -> Option<&'static Demo> {
    DEMO.get()?.as_ref()
}

/// 시연의 멈춘 시각(meta.now) — clock 이 GN_NOW 보다 먼저 본다
pub fn pinned() -> Option<NaiveDateTime> {
    the()?.pinned
}

fn env_on(k: &str) -> bool {
    std::env::var(k).is_ok_and(|v| !v.is_empty())
}

/// 파이썬 판 config.SNAPS — GN_SNAPS, 없으면 (실황) state/snaps
pub fn snaps_dir(state: &Path) -> PathBuf {
    if let Some(d) = the() {
        return d.snaps.clone();
    }
    match std::env::var_os("GN_SNAPS") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => state.join("snaps"),
    }
}

/// /api/snaps 의 this · demo · job
pub fn this() -> Value {
    the()
        .and_then(|d| d.name.clone())
        .map_or(Value::Null, Value::String)
}

pub fn job() -> Value {
    JOB.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or(Value::Null)
}

/// 파이썬 판 snaps.NAME_RE + '.tmp' 앞머리 막기
fn check_name(name: &str) -> Result<&str, String> {
    let b = name.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
        && !name.starts_with(".tmp");
    if ok {
        Ok(name)
    } else {
        Err(format!("시연 이름이 낯설다: {}", py_repr(name)))
    }
}

fn py_repr(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

// ── 시연 서버 띄우기 ─────────────────────────────────────────────────

/// 가장 새 시연 — (pin, now, 이름) 이 가장 큰 것(파이썬 판 config._newest_snap)
fn newest(snaps: &Path) -> Option<String> {
    let mut best: Option<(bool, String, String)> = None;
    for e in std::fs::read_dir(snaps).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(".tmp") {
            continue;
        }
        let Ok(raw) = std::fs::read(e.path().join("meta.json")) else {
            continue;
        };
        let Ok(j) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        let t = j
            .get("now")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let pin = j.get("pin").is_some_and(crate::pyval::truthy);
        let k = (pin, t, name);
        if best.as_ref().is_none_or(|b| k > *b) {
            best = Some(k);
        }
    }
    best.map(|b| b.2)
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let (from, to) = (e.path(), dst.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// main 이 맨 먼저 — 시연 서버면 쓰는 사본을 만들고 그 폴더(GN_STATE 대신)를 돌려준다. 시연이 아니면 None.
pub fn boot() -> anyhow::Result<Option<PathBuf>> {
    if !(env_on("GN_DEMO") || env_on("GN_SNAP")) {
        let _ = DEMO.set(None);
        return Ok(None);
    }
    anyhow::ensure!(
        crate::nopy::on(),
        "시연 서버(GN_DEMO · GN_SNAP)는 GN_NO_PYTHON=1 과 같이 켠다 — 넘길 파이썬 판이 없다"
    );
    let on: Vec<&str> = COLLECT
        .iter()
        .copied()
        .filter(|k| std::env::var(k).as_deref() == Ok("1"))
        .collect();
    anyhow::ensure!(
        on.is_empty(),
        "시연 서버는 수집 · 바깥 호출을 하지 않는다 — 끌 것: {}",
        on.join(" · ")
    );
    let live = std::env::var_os("GN_STATE")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            anyhow::anyhow!("시연 서버도 GN_STATE(굳힌 것이 쌓인 실황 state)가 있어야 한다")
        })?;
    let snaps = match std::env::var_os("GN_SNAPS") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => live.join("snaps"),
    };
    let name = match std::env::var("GN_SNAP") {
        Ok(n) if !n.is_empty() => Some(n),
        _ => newest(&snaps),
    };
    if let Some(n) = &name {
        check_name(n).map_err(|e| anyhow::anyhow!(e))?;
    }
    let work = match std::env::var_os("GN_SNAP_STATE") {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => std::env::temp_dir().join(format!("gn-snap-{}", name.as_deref().unwrap_or("none"))),
    };
    // 실황 state · 굳힌 것을 지우지 않게
    anyhow::ensure!(
        !live.starts_with(&work) && !snaps.starts_with(&work) && work.parent().is_some(),
        "GN_SNAP_STATE 가 실황 state · 시연 폴더를 품는다: {}",
        work.display()
    );
    let _ = std::fs::remove_dir_all(&work);
    let (meta, scene) = match &name {
        Some(n) => {
            let src = snaps.join(n);
            let meta: Value = serde_json::from_slice(&std::fs::read(src.join("meta.json"))?)?;
            copy_tree(&src.join("state"), &work)?;
            let scene = std::fs::read(src.join("scene.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok());
            (Some(meta), scene)
        }
        None => {
            std::fs::create_dir_all(&work)?;
            (None, None)
        }
    };
    let pinned = match &meta {
        Some(m) => Some(
            NaiveDateTime::parse_from_str(
                m.get("now").and_then(Value::as_str).unwrap_or(""),
                "%Y%m%d%H%M",
            )
            .map_err(|_| anyhow::anyhow!("시연 meta.json 의 now 를 못 읽었다"))?,
        ),
        None => None,
    };
    let _ = DEMO.set(Some(Demo {
        name: name.clone(),
        meta,
        scene,
        pinned,
        snaps: snaps.clone(),
    }));
    tracing::warn!(snap = ?name, state = %work.display(), "시연 서버(GN_DEMO) — 굳힌 그 시각 자료의 사본으로 돈다(수집 안 함)");
    if let Some(n) = &name {
        prepare(&work, &snaps.join(n), n);
    }
    Ok(Some(work))
}

/// 파이썬 판 lifespan 의 시연 준비 — 실패해도 화면은 뜬다(로그만)
fn prepare(work: &Path, src: &Path, name: &str) {
    let db = work.join("gnweather.db");
    match add_bangjae(&db, name) {
        Ok(n) if n > 0 => tracing::info!("시연 {name} 에 경남 AWS {n}칸을 얹었다"),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "시연 경남 AWS 덧붙이기 실패"),
    }
    let fl = src.join("flood.json");
    if fl.exists() {
        let to = work.join("cache").join("safety_flood.json");
        if let Err(e) =
            std::fs::create_dir_all(work.join("cache")).and_then(|()| std::fs::copy(&fl, &to))
        {
            tracing::warn!(error = %e, "시연 침수흔적 파일 복사 실패");
        }
    }
    match add_dispatch(work, clock::now()) {
        Ok(n) => tracing::info!("시연 파견 기록 {n}곳"),
        Err(e) => tracing::warn!(error = %e, "시연 파견 기록 실패"),
    }
    match add_ante(&work.join("cache").join("grid"), 120) {
        Ok(n) => tracing::info!("시연 선행 강우 — 정시 격자 {n}칸을 가짜로 채웠다"),
        Err(e) => tracing::warn!(error = %e, "시연 선행 강우 실패"),
    }
}

/// 파이썬 판 snaps.add_bangjae — 스방 시간 강수를 사본 DB 에(없는 칸만)
fn add_bangjae(db: &Path, name: &str) -> anyhow::Result<usize> {
    let Some((_, raw)) = BANGJAE.iter().find(|(n, _)| *n == name) else {
        return Ok(0);
    };
    let j: Value = serde_json::from_slice(raw)?;
    let made = j.get("made").and_then(Value::as_str).unwrap_or("demo");
    let mut con = Connection::open(db)?;
    let tx = con.transaction()?;
    let mut n = 0;
    for r in j["rows"].as_array().into_iter().flatten() {
        let c = |i: usize| r.get(i).cloned().unwrap_or(Value::Null);
        let v = |x: Value| -> rusqlite::types::Value {
            match x {
                Value::String(s) => s.into(),
                Value::Number(n) => n.as_f64().map_or(rusqlite::types::Value::Null, Into::into),
                _ => rusqlite::types::Value::Null,
            }
        };
        n += tx.execute(
            "INSERT OR IGNORE INTO bangjae_hourly(tm, stn, name, sigun, mm, fetched_at) VALUES(?,?,?,?,?,?)",
            rusqlite::params![v(c(0)), v(c(1)), v(c(2)), v(c(3)), v(c(4)), made],
        )?;
    }
    let now = j.get("now").and_then(Value::as_str).unwrap_or("");
    let st = match j.get("stations") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(x)) => x.to_string(),
        _ => String::new(),
    };
    tx.execute(
        "INSERT OR REPLACE INTO collect_log(kind, ok_at, tried_at, ok, detail) VALUES('bangjae', ?, ?, 1, ?)",
        rusqlite::params![now, now, format!("경남 AWS {st}곳 — 내부망에서 덧붙임({name}.json)")],
    )?;
    tx.commit()?;
    Ok(n)
}

const ANTE_SCALE: f64 = 0.4;

/// 파이썬 판 snaps.add_ante — 정시 격자(obs60)가 hours 시간치 안 되면 앞 빈 시간을 72 · 48 · 96시간 뒤 같은 시각 격자의 40%로(사본에만)
fn add_ante(root: &Path, hours: i64) -> anyhow::Result<usize> {
    let Some(ks) = crate::grid::keys(root, "obs60")? else {
        return Ok(0);
    };
    let Some(last) = ks.iter().rev().find(|k| k.ends_with("00")) else {
        return Ok(0);
    };
    let last = NaiveDateTime::parse_from_str(last, "%Y%m%d%H%M")?;
    let key = |t: NaiveDateTime| t.format("%Y%m%d%H%M").to_string();
    let has = |k: &str| root.join("obs60").join(format!("{k}.u16.gz")).exists();
    let mut n = 0;
    for h in (0..hours).rev() {
        let t = last - Duration::hours(h);
        let k = key(t);
        if has(&k) {
            continue;
        }
        for back in [72, 48, 96] {
            let s = t + Duration::hours(back);
            if s > last {
                continue;
            }
            if let Some(a) = gridnum::load(root, "obs60", &key(s))? {
                let scaled: Vec<f64> = a.iter().map(|x| x * ANTE_SCALE).collect();
                save(root, "obs60", &k, &scaled)?;
                n += 1;
                break;
            }
        }
    }
    Ok(n)
}

/// 파이썬 판 gridstore.save — 임시 파일에 쓰고 바꿔 끼운다
fn save(root: &Path, layer: &str, key: &str, a: &[f64]) -> std::io::Result<()> {
    let dir = root.join(layer);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{key}.u16.tmp"));
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
    gz.write_all(&gridnum::encode(a))?;
    std::fs::write(&tmp, gz.finish()?)?;
    std::fs::rename(&tmp, dir.join(format!("{key}.u16.gz")))
}

/// 시연에 남기지 않는 사람 기록(파이썬 판 PRIVATE)
const PRIVATE: [&str; 5] = [
    "duty_link",
    "duty_person",
    "duty_log",
    "app_user",
    "app_session",
];

/// (요청 몇 분 전, [(몇 분 전, 회신 단계 | view | note:글)]) — 파이썬 판 snaps.SCRIPT
const SCRIPT: [(i64, &[(i64, &str)]); 8] = [
    (
        42,
        &[
            (38, "view"),
            (35, "ack"),
            (30, "doing"),
            (12, "done"),
            (11, "note:통제선 설치 · 주민 3세대 대피 안내 완료"),
        ],
    ),
    (
        40,
        &[
            (36, "view"),
            (33, "ack"),
            (25, "doing"),
            (24, "note:하천변 산책로 출입 통제 중"),
        ],
    ),
    (
        35,
        &[
            (30, "view"),
            (28, "ack"),
            (20, "help"),
            (19, "note:배수펌프 1대 추가 필요"),
        ],
    ),
    (25, &[]),
    (18, &[(15, "view")]),
    (30, &[(27, "view"), (25, "ack"), (20, "doing"), (6, "done")]),
    (8, &[(5, "view"), (4, "ack")]),
    (4, &[]),
];
const NOTE: &str = "현장 조치 여부를 알려 주세요";

fn alerts_kept(con: &Connection) -> anyhow::Result<Option<Value>> {
    let r: Option<String> = con
        .query_row(
            "SELECT payload FROM snapshot WHERE kind='alerts' ORDER BY base_time DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    Ok(match r {
        Some(t) => Some(serde_json::from_str(&t)?),
        None => None,
    })
}

/// 파이썬 판 reply._districts 중 (지역ID, 시군, 지구 이름, 주소) — 연락처 파일 다음 위키 우려지역 표(뒤가 이긴다, 자리는 처음 것)
fn districts(state: &Path) -> Vec<(String, String, String, String)> {
    let people = crate::contacts::csv_rows(&state.join("contacts.csv")).unwrap_or_default();
    let wiki = crate::wiki::SWITCH
        .get()
        .and_then(|w| crate::reply::dict_csv(&w.root().join("data").join("인명피해 우려지역.csv")))
        .unwrap_or_default();
    let mut out: Vec<(String, String, String, String)> = Vec::new();
    for r in people.iter().map(|(_, r)| r).chain(wiki.iter()) {
        let get = |k: &str| crate::contacts::field(r, k).unwrap_or("").to_owned();
        let rid = get("지역ID");
        if rid.is_empty() {
            continue;
        }
        let name = Some(get("지구명"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| rid.clone());
        let addr = [get("시군"), get("읍면동"), get("리")]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let row = (rid.clone(), get("시군"), name, addr);
        match out.iter_mut().find(|x| x.0 == rid) {
            Some(slot) => *slot = row,
            None => out.push(row),
        }
    }
    out
}

/// 파이썬 판 snaps.add_dispatch — 사본 DB 에 가짜 파견 기록(이름 · 번호 없음) → 넣은 지구 수
fn add_dispatch(work: &Path, now: NaiveDateTime) -> anyhow::Result<usize> {
    let mut con = Connection::open(work.join("gnweather.db"))?;
    let al = alerts_kept(&con)?.unwrap_or_else(|| json!({"groups": []}));
    let mut sg: Vec<String> = Vec::new();
    for g in al["groups"].as_array().into_iter().flatten() {
        for s in g["siguns"].as_array().into_iter().flatten() {
            if let Some(s) = s.as_str()
                && !sg.iter().any(|x| x == s)
            {
                sg.push(s.to_owned());
            }
        }
    }
    if sg.is_empty() {
        sg = ["창원", "김해", "진주", "고성"].map(str::to_owned).to_vec();
    }
    let ds = districts(work);
    let mut picks = Vec::new();
    for s in sg.iter().take(4) {
        let full = crate::events::SIGUN_FULL
            .iter()
            .find(|(a, _)| a == s)
            .map_or(s.as_str(), |(_, b)| b)
            .to_owned();
        for d in ds.iter().filter(|d| d.1 == full).take(2) {
            picks.push((full.clone(), d.clone()));
        }
    }
    let f = |m: i64| {
        (now - Duration::minutes(m))
            .format("%Y-%m-%d %H:%M")
            .to_string()
    };
    let tx = con.transaction()?;
    for t in PRIVATE {
        tx.execute(&format!("DELETE FROM {t}"), [])?;
    }
    tx.execute("DELETE FROM setting WHERE key='contacts_pin'", [])?;
    tx.execute("UPDATE decision SET who=NULL", [])?;
    let mut n = 0;
    for (i, ((full, (rid, _, name, addr)), (ask_m, evs))) in picks.iter().zip(SCRIPT).enumerate() {
        let mut raw = [0u8; 9];
        getrandom::getrandom(&mut raw).map_err(|e| anyhow::anyhow!("난수: {e}"))?;
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
        tx.execute(
            "INSERT INTO duty_link(rid, token, sigun, name, addr) VALUES(?,?,?,?,?)",
            rusqlite::params![rid, token, full, name, addr],
        )?;
        let by = if i % 2 == 1 {
            "도 · 상황실(시연)".to_owned()
        } else {
            format!("{full} · 담당(시연)")
        };
        tx.execute(
            "INSERT INTO duty_log(rid, at, kind, who, more, memo) VALUES(?,?,?,?,?,?)",
            rusqlite::params![rid, f(ask_m), "ask", by, Option::<String>::None, NOTE],
        )?;
        for (m, k) in evs {
            if let Some(text) = k.strip_prefix("note:") {
                tx.execute(
                    "INSERT INTO duty_log(rid, at, kind, who, memo) VALUES(?,?,?,?,?)",
                    rusqlite::params![rid, f(*m), "note", "현장 담당(시연)", text],
                )?;
                continue;
            }
            let view = *k == "view";
            tx.execute(
                "INSERT INTO duty_log(rid, at, kind, who, action, memo) VALUES(?,?,?,?,?,?)",
                rusqlite::params![
                    rid,
                    f(*m),
                    if view { "view" } else { "reply" },
                    if view { "" } else { "현장 담당(시연)" },
                    (!view).then_some(*k),
                    ""
                ],
            )?;
        }
        n += 1;
    }
    tx.commit()?;
    Ok(n)
}

// ── 굳히기 ────────────────────────────────────────────────────────────

/// 끝 n 개(정렬) 중 t 이하 — 파이썬 판 _keys_upto
fn keys_upto(mut ks: Vec<String>, t: &str, n: usize) -> Vec<String> {
    ks.retain(|k| k.as_str() <= t);
    ks.sort();
    let skip = ks.len().saturating_sub(n);
    ks.split_off(skip)
}

fn text_of(v: ValueRef<'_>) -> String {
    match v {
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Null => String::new(),
    }
}

/// 파이썬 판 snaps.prune_db — 그 시각 뒤 · 사람 기록을 지운다 → {표: 남긴 발표분}, rows
fn prune_db(db: &Path, now: NaiveDateTime) -> anyhow::Result<Map<String, Value>> {
    let t = now.format("%Y-%m-%d %H:%M").to_string();
    let (t12, t10) = (
        now.format("%Y%m%d%H%M").to_string(),
        now.format("%Y%m%d%H").to_string(),
    );
    let ago = |h: i64| {
        (now - Duration::hours(h))
            .format("%Y-%m-%d %H:%M")
            .to_string()
    };
    let c = Connection::open(db)?;
    let mut out = Map::new();
    c.execute(
        "DELETE FROM obs_hourly WHERE tm > ? OR tm < ?",
        rusqlite::params![t, ago(120)],
    )?;
    for tbl in PRIVATE {
        c.execute(&format!("DELETE FROM {tbl}"), [])?;
    }
    c.execute(
        "DELETE FROM setting WHERE key='contacts_pin' OR (key LIKE 'view:%' AND key<>'view:default')",
        [],
    )?;
    let has_who = {
        let mut st = c.prepare("PRAGMA table_info(decision)")?;
        let names: Vec<String> = st
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        names.iter().any(|n| n == "who")
    };
    if has_who {
        c.execute("UPDATE decision SET who=NULL", [])?;
    }
    c.execute(
        "DELETE FROM obs_minute WHERE tm > ? OR tm < ?",
        rusqlite::params![t, ago(50)],
    )?;
    for (tbl, col, upto, n) in [
        ("fcst_rn1", "tmfc", &t12, 2),
        ("fcst_short", "tmfc", &t10, 2),
        ("fcst_short_run", "tmfc", &t10, 2),
        ("qpf_frame", "tmfc", &t12, 1),
    ] {
        let all: Vec<String> = {
            let mut st = c.prepare(&format!("SELECT DISTINCT {col} FROM {tbl}"))?;
            let mut rows = st.query([])?;
            let mut v = Vec::new();
            while let Some(r) = rows.next()? {
                v.push(text_of(r.get_ref(0)?));
            }
            v
        };
        let keep = keys_upto(all, upto, n);
        let q = if keep.is_empty() {
            "''".to_owned()
        } else {
            vec!["?"; keep.len()].join(",")
        };
        c.execute(
            &format!("DELETE FROM {tbl} WHERE {col} NOT IN ({q})"),
            rusqlite::params_from_iter(keep.iter()),
        )?;
        out.insert(tbl.into(), json!(keep));
    }
    c.execute("DELETE FROM qpf_publish WHERE tmfc > ?", [&t12])?;
    c.execute(
        "DELETE FROM qpf_publish WHERE rowid NOT IN (SELECT rowid FROM qpf_publish ORDER BY tmfc DESC LIMIT 200)",
        [],
    )?;
    c.execute(
        "DELETE FROM snapshot WHERE base_time > ? OR fetched_at > ?",
        rusqlite::params![t, t],
    )?;
    c.execute(
        "DELETE FROM snapshot WHERE rowid NOT IN (SELECT rowid FROM snapshot ORDER BY fetched_at DESC LIMIT 6)",
        [],
    )?;
    for tbl in ["bangjae_rain", "bangjae_hourly"] {
        c.execute(&format!("DELETE FROM {tbl} WHERE tm > ?"), [&t])?;
    }
    c.execute_batch("VACUUM")?;
    let tables: Vec<String> = {
        let mut st = c.prepare("SELECT name FROM sqlite_master WHERE type='table'")?;
        st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    let mut rows = Map::new();
    for tbl in tables {
        let n: i64 = c.query_row(&format!("SELECT COUNT(*) FROM \"{tbl}\""), [], |r| r.get(0))?;
        rows.insert(tbl, json!(n));
    }
    out.insert("rows".into(), Value::Object(rows));
    Ok(out)
}

/// 파이썬 판 snaps.copy_cache — 격자 실측 72시간 · 예측 마지막 두 발표분 · 남긴 그림
fn copy_cache(
    src: &Path,
    dst: &Path,
    now: NaiveDateTime,
    kept: &Map<String, Value>,
) -> anyhow::Result<Map<String, Value>> {
    let (t12, t10) = (
        now.format("%Y%m%d%H%M").to_string(),
        now.format("%Y%m%d%H").to_string(),
    );
    let h72 = (now - Duration::hours(72)).format("%Y%m%d%H%M").to_string();
    let mut n: Map<String, Value> = Map::new();
    let mut bump = |k: &str, by: u64| {
        let v = n.get(k).and_then(Value::as_u64).unwrap_or(0) + by;
        n.insert(k.into(), json!(v));
    };
    let files = |d: &Path| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|f| f.ends_with(".u16.gz"))
            .collect();
        v.sort();
        v
    };
    for kind in ["obs15", "obs60", "obsday", "odam"] {
        let d = src.join("grid").join(kind);
        for f in files(&d) {
            let k: String = f.chars().take(12).collect();
            if h72 <= k && k <= t12 {
                let to = dst.join("grid").join(kind);
                std::fs::create_dir_all(&to)?;
                std::fs::copy(d.join(&f), to.join(&f))?;
                bump(kind, 1);
            }
        }
    }
    for (kind, last) in [("vsrt", &t12), ("shrt", &t10)] {
        let d = src.join("grid").join(kind);
        let fs = files(&d);
        let mut runs: Vec<String> = fs
            .iter()
            .map(|f| f.split('_').next().unwrap_or("").to_owned())
            .collect();
        runs.sort();
        runs.dedup();
        let runs = keys_upto(runs, last, 2);
        for f in &fs {
            if runs.iter().any(|r| f.split('_').next() == Some(r.as_str())) {
                let to = dst.join("grid").join(kind);
                std::fs::create_dir_all(&to)?;
                std::fs::copy(d.join(f), to.join(f))?;
                bump(kind, 1);
            }
        }
    }
    for tmfc in kept["qpf_frame"].as_array().into_iter().flatten() {
        let Some(tmfc) = tmfc.as_str() else { continue };
        let s = src.join("qpf").join(tmfc);
        if s.is_dir() {
            copy_tree(&s, &dst.join("qpf").join(tmfc))?;
            bump("qpf", std::fs::read_dir(&s)?.count() as u64);
        }
    }
    Ok(n)
}

/// 파이썬 판 snaps.set_acc — 시연을 열면 이 누적 구간으로(지도 설정 map). acc 가 없으면 굳힐 때 설정 그대로.
fn set_acc(db: &Path, acc: Option<&Map<String, Value>>) -> anyhow::Result<Value> {
    let c = Connection::open(db)?;
    let cur: Option<String> = c
        .query_row("SELECT value FROM setting WHERE key='map'", [], |r| {
            r.get(0)
        })
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    let mut cur: Map<String, Value> = match cur {
        Some(t) => serde_json::from_str(&t)?,
        None => Map::new(),
    };
    let int = |v: Option<&Value>| -> Option<i64> {
        match v {
            Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Some(Value::String(s)) => s.trim().parse().ok(),
            Some(Value::Bool(b)) => Some(i64::from(*b)),
            _ => None,
        }
    };
    let truthy = |v: Option<&Value>| v.is_some_and(crate::pyval::truthy);
    if let Some(acc) = acc {
        cur.insert(
            "acc_from".into(),
            acc.get("from").cloned().unwrap_or(json!("hours")),
        );
        let h = if truthy(acc.get("hours")) {
            int(acc.get("hours"))
        } else if truthy(cur.get("acc_hours")) {
            int(cur.get("acc_hours"))
        } else {
            Some(12)
        };
        cur.insert("acc_hours".into(), json!(h.unwrap_or(12)));
        if let Some(d) = acc.get("date").filter(|d| crate::pyval::truthy(d)) {
            let s = match d {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            cur.insert("acc_date".into(), json!(s));
        }
        c.execute(
            "INSERT OR REPLACE INTO setting(key, value) VALUES('map', ?)",
            [serde_json::to_string(&cur)?],
        )?;
    }
    Ok(json!({
        "from": cur.get("acc_from").cloned().unwrap_or(json!("hours")),
        "hours": int(cur.get("acc_hours")).unwrap_or(12),
    }))
}

fn size_of(p: &Path) -> u64 {
    let mut tot = 0;
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => tot += size_of(&e.path()),
            Ok(t) if t.is_file() => tot += e.metadata().map_or(0, |m| m.len()),
            _ => {}
        }
    }
    tot
}

struct MakeArgs {
    now: NaiveDateTime,
    name: String,
    title: String,
    note: String,
    acc: Option<Map<String, Value>>,
    overwrite: bool,
}

/// 파이썬 판 snaps.make(alerts='db') — 굳힌다 → meta
fn make(state: &Path, a: &MakeArgs) -> anyhow::Result<Value> {
    let base = snaps_dir(state);
    std::fs::create_dir_all(&base)?;
    let (out, tmp) = (base.join(&a.name), base.join(format!(".tmp-{}", a.name)));
    anyhow::ensure!(
        a.overwrite || !out.exists(),
        "같은 시각 시연이 이미 있다({})",
        a.name
    );
    let _g = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("state").join("cache"))?;
    let run = || -> anyhow::Result<Value> {
        let db = tmp.join("state").join("gnweather.db");
        {
            let s = Connection::open_with_flags(
                state.join("gnweather.db"),
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            s.execute("VACUUM INTO ?", [db.to_string_lossy()])?;
        }
        let kept = prune_db(&db, a.now)?;
        let files = copy_cache(
            &state.join("cache"),
            &tmp.join("state").join("cache"),
            a.now,
            &kept,
        )?;
        let acc = set_acc(&db, a.acc.as_ref())?;
        let al = alerts_kept(&Connection::open(&db)?)?.unwrap_or_else(|| json!({"groups": []}));
        let mut warn = Vec::new();
        for (k, w) in [
            ("vsrt", "초단기 격자 없음"),
            ("shrt", "단기 격자 없음"),
            ("qpf", "예측 분포 그림 없음"),
            ("obs60", "실측 격자 없음"),
        ] {
            if files.get(k).and_then(Value::as_u64).unwrap_or(0) == 0 {
                warn.push(w);
            }
        }
        let al_txt: Vec<String> = al["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| {
                let sg: Vec<&str> = g["siguns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let what = if sg.is_empty() {
                    match &g["count"] {
                        Value::String(s) => s.clone(),
                        v => v.to_string(),
                    }
                } else {
                    sg.join("·")
                };
                format!("{}({what})", g["name"].as_str().unwrap_or(""))
            })
            .collect();
        let title = match a.title.trim() {
            "" => {
                let t = format!(
                    "{}.{}. {}",
                    a.now.format("%-m"),
                    a.now.format("%-d"),
                    a.now.format("%H:%M")
                );
                if al_txt.is_empty() {
                    t
                } else {
                    format!("{t} · {}", al_txt.join(", "))
                }
            }
            t => t.to_owned(),
        };
        let mut kept_short = kept.clone();
        let rows = kept_short.remove("rows").unwrap_or(Value::Null);
        let mut meta = json!({
            "name": a.name, "title": title, "now": a.now.format("%Y%m%d%H%M").to_string(),
            "note": a.note.trim(), "acc": acc, "alerts": al_txt, "alerts_src": "db", "warn": warn,
            "made_at": Local::now().format("%Y-%m-%d %H:%M").to_string(),
            "kept": kept_short, "rows": rows, "files": files,
        });
        meta["mb"] = json!(((size_of(&tmp) as f64 / 1_048_576.0) * 10.0).round_ties_even() / 10.0);
        let mut buf = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
        serde::Serialize::serialize(&meta, &mut ser)?;
        std::fs::write(tmp.join("meta.json"), buf)?;
        if out.exists() {
            std::fs::remove_dir_all(&out)?;
        }
        std::fs::rename(&tmp, &out)?;
        Ok(meta)
    };
    match run() {
        Ok(m) => {
            tracing::info!(name = %a.name, mb = %m["mb"], "시연 굳힘");
            Ok(m)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

// ── 경로 ──────────────────────────────────────────────────────────────

fn detail(code: StatusCode, msg: &str) -> Response {
    let mut res = ported::json(&json!({"detail": msg}));
    *res.status_mut() = code;
    res
}

async fn body_json(req: Request) -> Result<Option<Value>, Response> {
    let Ok(b) = axum::body::to_bytes(req.into_body(), 1 << 20).await else {
        return Err(detail(StatusCode::BAD_REQUEST, "본문을 읽지 못했다"));
    };
    if b.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    match serde_json::from_slice::<Value>(&b) {
        Ok(Value::Null) => Ok(None),
        Ok(v @ Value::Object(_)) => Ok(Some(v)),
        _ => Err(detail(StatusCode::UNPROCESSABLE_ENTITY, "본문은 JSON 묶음")),
    }
}

/// POST /api/snaps — 지금을 굳힌다(뒤에서). 화면은 GET /api/snaps 의 job 이 끝날 때까지 본다.
async fn snaps_make(app: &AppState, req: Request) -> Response {
    if demo() {
        return detail(
            StatusCode::FORBIDDEN,
            "시연 화면에서는 저장하지 않는다 — 실황(:8000)에서 저장한다",
        );
    }
    let Some(db) = app.db.clone() else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let b = match body_json(req).await {
        Ok(b) => b.and_then(|v| v.as_object().cloned()).unwrap_or_default(),
        Err(r) => return r,
    };
    let s = |k: &str| match b.get(k) {
        Some(v) if crate::pyval::truthy(v) => match v {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        },
        _ => String::new(),
    };
    let acc = match b.get("acc") {
        None | Some(Value::Null) => None,
        Some(Value::Object(o)) => {
            let from_ok = o
                .get("from")
                .is_none_or(|f| matches!(f.as_str(), Some("hours" | "today" | "yesterday")));
            let h = match o.get("hours") {
                Some(v) if crate::pyval::truthy(v) => v.as_i64(),
                _ => Some(12),
            };
            if !from_ok || !h.is_some_and(|h| [3, 6, 12, 24, 48].contains(&h)) {
                return detail(
                    StatusCode::BAD_REQUEST,
                    "acc 는 {from: hours|today|yesterday, hours: 3·6·12·24·48}",
                );
            }
            Some(o.clone())
        }
        Some(_) => {
            return detail(
                StatusCode::BAD_REQUEST,
                "acc 는 {from: hours|today|yesterday, hours: 3·6·12·24·48}",
            );
        }
    };
    let now = clock::now()
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or_else(clock::now);
    let name = now.format("snap-%Y%m%d-%H%M").to_string();
    let overwrite = b.get("overwrite").is_some_and(crate::pyval::truthy);
    let job = {
        let mut j = JOB.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cur) = j.as_ref()
            && cur["done"] != json!(true)
        {
            return detail(
                StatusCode::CONFLICT,
                &format!("이미 굳히는 중이다({})", cur["name"].as_str().unwrap_or("")),
            );
        }
        if snaps_dir(&db.state).join(&name).exists() && !overwrite {
            return detail(
                StatusCode::CONFLICT,
                &format!("같은 시각 시연이 이미 있다({name})"),
            );
        }
        let job = json!({"name": name, "started": Local::now().format("%H:%M:%S").to_string(),
            "done": false, "error": null, "meta": null});
        *j = Some(job.clone());
        job
    };
    let args = MakeArgs {
        now,
        name,
        title: s("title"),
        note: s("note"),
        acc,
        overwrite,
    };
    let state = db.state.clone();
    std::thread::Builder::new()
        .name("snap-make".into())
        .spawn(move || {
            let got = make(&state, &args);
            let mut j = JOB.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(job) = j.as_mut() {
                match got {
                    Ok(m) => job["meta"] = m,
                    Err(e) => {
                        tracing::warn!(error = %e, "시연 굳히기 실패");
                        job["error"] = json!(format!("{e}").chars().take(200).collect::<String>());
                    }
                }
                job["done"] = json!(true);
            }
        })
        .map_or_else(
            |e| {
                detail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("굳히기를 시작하지 못했다: {e}"),
                )
            },
            |_| ported::json(&job),
        )
}

/// DELETE /api/snaps/{이름} — 서버 폴더째(되돌릴 수 없다)
async fn snaps_delete(app: &AppState, name: &str) -> Response {
    if demo() {
        return detail(
            StatusCode::FORBIDDEN,
            "시연 화면에서는 지우지 않는다 — 실황(:8000)에서 지운다",
        );
    }
    let Some(db) = app.db.clone() else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "state 가 없다");
    };
    let name = percent(name);
    if let Err(e) = check_name(&name) {
        return detail(StatusCode::BAD_REQUEST, &e);
    }
    let p = snaps_dir(&db.state).join(&name);
    if !p.join("meta.json").exists() {
        return detail(StatusCode::NOT_FOUND, &format!("그런 시연이 없다({name})"));
    }
    let got = tokio::task::spawn_blocking(move || {
        let _g = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        std::fs::remove_dir_all(&p)
    })
    .await;
    match got {
        Ok(Ok(())) => {
            tracing::info!(%name, "시연 지움");
            ported::json(&json!({"ok": true, "name": name}))
        }
        _ => detail(StatusCode::INTERNAL_SERVER_ERROR, "지우지 못했다"),
    }
}

fn percent(s: &str) -> String {
    let b: Vec<u8> = percent_decode(s.as_bytes());
    String::from_utf8_lossy(&b).into_owned()
}

fn percent_decode(s: &[u8]) -> Vec<u8> {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%'
            && i + 3 <= s.len()
            && let (Some(a), Some(b)) = (hex(s[i + 1]), hex(s[i + 2]))
        {
            out.push(a * 16 + b);
            i += 3;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

fn query_get(q: Option<&str>, key: &str) -> Option<String> {
    form_urlencoded::parse(q.unwrap_or("").as_bytes())
        .filter(|(k, _)| k == key)
        .last()
        .map(|(_, v)| v.into_owned())
}

/// 파이썬 판 html.escape
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

const SWITCH: &str = r#"<!doctype html><meta charset="utf-8"><title>시연 여는 중</title>
<style>body{margin:0;height:100vh;display:grid;place-items:center;background:#0f141b;color:#cfd8e3;font:15px system-ui,sans-serif}
b{color:#fff}small{display:block;margin-top:8px;color:#7d8a99}</style>
<div><b>시연 «{title}»</b> 을 여는 중…<small>시연 서버를 그 시각 자료로 다시 띄운다(몇 초)</small></div>
<script>
const want = {name}, to = {to};
async function poll() {
  try { const j = await (await fetch("/api/snaps", {cache: "no-store"})).json();
         if (j.this === want) return location.replace(to); } catch (e) {}
  setTimeout(poll, 700);
}
setTimeout(poll, 1200);
</script>"#;

/// 이 프로세스를 그 시연으로 다시 띄운다(같은 자리 — 도커 PID 1 그대로). 파이썬 판 _reexec.
fn reexec(name: String) {
    use std::os::unix::process::CommandExt;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(600));
        tracing::warn!(%name, "시연 서버를 다시 띄운다");
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/proc/self/exe"));
        let args: Vec<String> = std::env::args().skip(1).collect();
        // GN_SNAP_STATE 는 그대로(파이썬 판처럼 — 뜰 때 지우고 새 시연을 복사한다)
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args).env("GN_SNAP", &name);
        let err = cmd.exec();
        tracing::error!(error = %err, "다시 띄우지 못했다");
        std::process::exit(1);
    });
}

/// GET /snap/{이름}?to=/ — 시연 서버에서 그 시연으로 연다(다르면 갈아 탄다)
fn snap_open(name: &str, query: Option<&str>) -> Response {
    let mut to = query_get(query, "to").unwrap_or_else(|| "/".into());
    if !to.starts_with('/') || to.starts_with("//") {
        to = "/".into();
    }
    let Some(d) = the() else {
        return detail(StatusCode::NOT_FOUND, "시연 서버(:8001)에서 연다");
    };
    let name = percent(name);
    if let Err(e) = check_name(&name) {
        return detail(StatusCode::BAD_REQUEST, &e);
    }
    if d.name.as_deref() == Some(name.as_str()) {
        return (StatusCode::FOUND, [(header::LOCATION, to)]).into_response();
    }
    let meta = d.snaps.join(&name).join("meta.json");
    let Ok(raw) = std::fs::read(&meta) else {
        return detail(StatusCode::NOT_FOUND, &format!("그런 시연이 없다({name})"));
    };
    let title = serde_json::from_slice::<Value>(&raw)
        .ok()
        .and_then(|j| {
            j.get("title")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| name.clone());
    reexec(name.clone());
    let page = SWITCH
        .replace("{title}", &html_escape(&title))
        .replace("{name}", &crate::script::dumps(&name, true))
        .replace("{to}", &crate::script::dumps(&to, true));
    let mut res = ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// 빈 조각 — 투명 1px(파이썬 판 _BLANK_PNG)
const BLANK_PNG: &[u8; 68] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x04\x00\x00\x00\xb5\x1c\x0c\x02\x00\x00\x00\x0b\x49\x44\x41\x54\x78\x9c\x63\x60\x60\x00\x00\x00\x03\x00\x01\xb8\xad\x3a\x63\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

/// FastAPI `int` 경로 조각 — 앞뒤 공백 · 부호 · 앞 0 을 받아 정수로
fn path_int(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, d) = match t.as_bytes().first()? {
        b'-' => (true, &t[1..]),
        b'+' => (false, &t[1..]),
        _ => (false, t),
    };
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: i64 = d.parse().ok()?;
    Some(if neg { -v } else { v })
}

/// GET /terrain/t/{layer}/{z}/{x}/{y}.png — 지형 · 건물 확대 조각(GN_TERRAIN 폴더, 없으면 투명), 하루 캐시
fn terrain_tile(path: &str) -> Option<Response> {
    let rest = path.strip_prefix("/terrain/t/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [layer, z, x, yf] = parts.as_slice() else {
        return None;
    };
    let y = yf.strip_suffix(".png").filter(|y| !y.is_empty())?;
    let (Some(z), Some(x), Some(y)) = (
        path_int(&percent(z)),
        path_int(&percent(x)),
        path_int(&percent(y)),
    ) else {
        return Some(detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "z · x · y 는 정수",
        ));
    };
    let layer = percent(layer);
    if !matches!(layer.as_str(), "relief" | "low" | "bldg") {
        return Some(detail(StatusCode::NOT_FOUND, "Not Found"));
    }
    let cache = (header::CACHE_CONTROL, "public, max-age=86400");
    let file = std::env::var_os("GN_TERRAIN")
        .filter(|p| !p.is_empty())
        .map(|p| {
            PathBuf::from(p)
                .join(&layer)
                .join(z.to_string())
                .join(x.to_string())
                .join(format!("{y}.png"))
        })
        .filter(|p| p.is_file())
        .and_then(|p| std::fs::read(p).ok());
    let body = file.unwrap_or_else(|| BLANK_PNG.to_vec());
    Some(([(header::CONTENT_TYPE, "image/png"), cache], body).into_response())
}

// ── 시연의 가상 장면(하천 · 조위 · 도로 · 산사태) ───────────────────────

fn scene_part(k: &str, defaults: Value) -> Map<String, Value> {
    let mut out = defaults.as_object().cloned().unwrap_or_default();
    if let Some(Value::Object(o)) = the().and_then(|d| d.scene.as_ref()).and_then(|s| s.get(k)) {
        out.extend(o.clone());
    }
    out
}

fn has_rows(m: &Map<String, Value>) -> bool {
    m.get("rows").is_some_and(crate::pyval::truthy)
}

async fn scene(app: &AppState, path: &str) -> Option<Response> {
    let db = app.db.clone()?;
    let path = path.to_owned();
    let got = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
        let con = db.open()?;
        Ok(match path.as_str() {
            "/api/tide" => {
                let t = scene_part("tide", json!({"at": null, "err": null, "rows": [], "spring": null}));
                let mut o = Map::new();
                o.insert("on".into(), json!(has_rows(&t)));
                o.insert("demo".into(), json!(true));
                o.extend(t);
                Value::Object(o)
            }
            "/api/river" => {
                let r = scene_part("river", json!({"at": null, "err": null, "rows": [], "fld": [], "nfld": 0}));
                let high = r["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| x.get("stage").and_then(Value::as_f64).unwrap_or(-1.0) >= 1.0)
                    .count();
                let road = scene_part("road", json!({"at": null, "err": null, "rows": []}));
                let rows: Vec<Value> = road["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| {
                        let mut x = x.clone();
                        let ids = x.get("ids").and_then(Value::as_array).cloned().unwrap_or_default();
                        x["lines"] = crate::its::lines_json(&ids);
                        x
                    })
                    .collect();
                let calls = crate::live::calls_raw(&con, "its_calls", "ym", &clock::now().format("%Y%m").to_string())?;
                let mut rd = Map::new();
                rd.insert("on".into(), json!(has_rows(&road)));
                rd.insert("active".into(), json!(crate::live::hoou(&con)?));
                rd.insert("calls".into(), crate::runtime::to_json_val(&calls).unwrap_or(json!(0)));
                rd.extend(road);
                rd.insert("rows".into(), json!(rows));
                json!({
                    "on": has_rows(&r), "demo": true, "at": r["at"], "err": r["err"], "rows": r["rows"],
                    "fld": r["fld"], "nfld": r["nfld"], "high": high, "road": rd,
                })
            }
            _ => {
                let s = scene_part("safety", json!({"at": {}, "err": {}, "fcst": [], "pred": [], "res": []}));
                let at = s["at"].as_object().cloned().unwrap_or_default();
                let mut keys = Map::new();
                let mut calls = Map::new();
                for n in ["fcst", "pred", "res", "flood"] {
                    keys.insert(n.into(), json!(at.get(n).is_some_and(crate::pyval::truthy)));
                    let c = crate::live::calls_raw(&con, &format!("sd_calls_{n}"), "ymd", &clock::now().format("%Y%m%d").to_string())?;
                    calls.insert(n.into(), crate::runtime::to_json_val(&c).unwrap_or(json!(0)));
                }
                let on = keys.values().any(|v| v == &json!(true));
                json!({
                    "on": on, "demo": true, "keys": keys, "at": s["at"], "err": s["err"],
                    "slide": {"mode": crate::live::slide_mode(&con)?, "why": crate::live::slide_why(&con)?},
                    "fcst": s["fcst"], "pred": s["pred"], "res": s["res"], "calls": calls,
                    "flood": db.cache.join("safety_flood.json").exists(),
                })
            }
        })
    })
    .await;
    match got {
        Ok(Ok(v)) => Some(ported::json(&v)),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "시연 장면을 못 만들었다");
            None
        }
        Err(_) => None,
    }
}

/// clock.js 의 GN_SNAP — 시연이면 {name, title, now, note, alerts, fake, acc}(파이썬 json.dumps 글 모양), 아니면 None
pub fn clock_snap() -> Option<String> {
    let m = the()?.meta.as_ref()?;
    let get = |k: &str| m.get(k).cloned().unwrap_or(Value::Null);
    let acc = match m.get("acc") {
        Some(a) if crate::pyval::truthy(a) => a.clone(),
        _ => match m.get("hours") {
            Some(h) if crate::pyval::truthy(h) => json!({"from": "hours", "hours": h}),
            _ => Value::Null,
        },
    };
    let mut out = String::from("{");
    for (i, (k, v)) in [
        ("name", get("name")),
        ("title", get("title")),
        ("now", get("now")),
        ("note", get("note")),
        ("alerts", get("alerts")),
        ("fake", get("fake")),
        ("acc", acc),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&crate::script::dumps(k, false));
        out.push_str(": ");
        py_dumps(&v, &mut out);
    }
    out.push('}');
    Some(out)
}

/// 파이썬 json.dumps(ensure_ascii=False) 글 모양 — 묶음은 받은 차례(serde 차례)
fn py_dumps(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => out.push_str(&crate::script::dumps(s, false)),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_dumps(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&crate::script::dumps(k, false));
                out.push_str(": ");
                py_dumps(x, out);
            }
            out.push('}');
        }
    }
}

/// 넘기던 자리(`nopy::defined`)가 묻는다 — 이 갈래의 경로면 답, 아니면 None(요청은 돌려준다)
/// (요청을 돌려주는 Err 는 크다 — 한 번 지나가는 자리라 그대로 둔다)
#[allow(clippy::result_large_err)]
pub async fn answer(app: &AppState, peer: SocketAddr, req: Request) -> Result<Response, Request> {
    let (m, path) = (req.method().clone(), req.uri().path().to_owned());
    let _ = peer;
    if m == Method::GET && path.starts_with("/terrain/t/") {
        return terrain_tile(&path).ok_or(req);
    }
    if m == Method::POST && path == "/api/snaps" {
        return Ok(snaps_make(app, req).await);
    }
    if m == Method::DELETE
        && let Some(name) = path.strip_prefix("/api/snaps/")
        && !name.is_empty()
        && !name.contains('/')
    {
        return Ok(snaps_delete(app, name).await);
    }
    if m == Method::GET
        && let Some(name) = path.strip_prefix("/snap/")
        && !name.is_empty()
        && !name.contains('/')
        && demo()
    {
        let q = req.uri().query().map(str::to_owned);
        return Ok(snap_open(name, q.as_deref()));
    }
    if demo()
        && m == Method::GET
        && matches!(path.as_str(), "/api/tide" | "/api/river" | "/api/safety")
    {
        return scene(app, &path).await.ok_or(req);
    }
    Err(req)
}

#[cfg(test)]
mod tests {
    use super::{BLANK_PNG, check_name, keys_upto, path_int, percent, py_dumps, terrain_tile};
    use serde_json::json;

    #[test]
    fn names_and_keys() {
        assert!(check_name("snap-20261206-1430").is_ok());
        assert!(check_name("fake-20261019-x2").is_ok());
        assert!(check_name(".tmp-a").is_err());
        assert!(check_name("-a").is_err());
        assert!(check_name("a/b").is_err());
        assert!(check_name(&"a".repeat(65)).is_err());
        let ks = ["3", "1", "5", "2"].map(str::to_owned).to_vec();
        assert_eq!(keys_upto(ks.clone(), "3", 2), ["2", "3"]);
        assert_eq!(keys_upto(ks, "0", 2), Vec::<String>::new());
        assert_eq!(percent("a%2Db"), "a-b");
    }

    #[test]
    fn tiles() {
        assert_eq!(path_int("012"), Some(12));
        assert_eq!(path_int("-3"), Some(-3));
        assert_eq!(path_int("x"), None);
        assert!(terrain_tile("/terrain/t/relief/1/2/3.png").is_some());
        assert_eq!(
            terrain_tile("/terrain/t/nope/1/2/3.png").unwrap().status(),
            404
        );
        assert_eq!(
            terrain_tile("/terrain/t/relief/a/2/3.png")
                .unwrap()
                .status(),
            422
        );
        assert!(terrain_tile("/terrain/t/relief/1/2.png").is_none());
        // 파이썬 판 _BLANK_PNG 와 같은 바이트
        let hex: String = BLANK_PNG.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c020000000b49444154789c636060000000030001b8ad3a630000000049454e44ae426082"
        );
    }

    #[test]
    fn dumps_like_python() {
        let mut s = String::new();
        py_dumps(&json!({"a": [1, "가"], "b": null}), &mut s);
        assert_eq!(s, r#"{"a": [1, "가"], "b": null}"#);
    }
}
