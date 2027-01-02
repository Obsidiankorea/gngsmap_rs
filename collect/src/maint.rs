//! 밤 정리 — 파이썬 판 `main._nightly`(04:20) = `maint.backup` → `maint.cfg()["auto"]` → `maint.cleanup`.
//!
//! **지운다(되돌릴 수 없다).** 그래서 `gn-collect maint` 는 시험 state 에서만, 스위치 `GN_COLLECT_MAINT=1` 이 있을 때만 돈다
//! (`gate` — 표지 `.gn-collect-trial` 와 DB 가 **이미** 있는 시험 폴더여야 한다. 빈 폴더를 만들어 쓰지 않는다).
//! 나란히 시험 고리(`gn-collect run`)는 이것을 부르지 않는다.
//!
//! 차례 · 오류는 파이썬 판 그대로다 — 파이썬 판이 예외를 내는 자리에서 Rust 도 그 앞까지 한 것만 남기고 멈춘다.
//! 백업 실패는 파이썬 판처럼 적고 정리로 넘어간다. 파이썬 판이 어떻게 할지 장담 못 하는 꼴(글이 아닌 파일 이름 ·
//! 고아 qpf 폴더가 symlink 이거나 안에 폴더가 있음 · 터무니없는 보관 일수 · 목록 꼴 retention)은 **그 단계에서 아무것도
//! 지우기 전에** `Unsupported` 로 멈춘다. 지운 줄 수 · 회수 바이트(파이썬 판 반환값 — 로그와 수동 정리 API 에만 쓰인다)는 내지 않는다.

use std::{
    collections::HashSet,
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration as StdDuration,
};

use chrono::{Duration, NaiveDateTime};

/// 파일 이름 바이트 — 유닉스는 그대로, 윈도(PC 대시보드)는 UTF-8 로 바꿔서(이름은 늘 ASCII 라 같다)
fn os_bytes(s: &OsStr) -> std::borrow::Cow<'_, [u8]> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        std::borrow::Cow::Borrowed(s.as_bytes())
    }
    #[cfg(not(unix))]
    {
        std::borrow::Cow::Owned(s.to_string_lossy().into_owned().into_bytes())
    }
}
use rusqlite::{Connection, backup::Backup, types::Value};

use crate::{
    Fail, guard,
    pyjson::{self, Val},
    qpf,
    rain::py_int,
    store::Store,
};

/// maint.BACKUP_KEEP — 하루 한 벌 · 최근 둘
const BACKUP_KEEP: usize = 2;
/// maint.MINUTE_THIN_DAYS
const MINUTE_THIN_DAYS: i64 = 2;
/// maint._AGED — (표, 시각칸)
const AGED: [(&str, &str); 5] = [
    ("obs_hourly", "tm"),
    ("obs_minute", "tm"),
    ("bangjae_hourly", "tm"),
    ("bangjae_rain", "tm"),
    ("bangjae_temp", "tm"),
];
/// gridstore.GRID_OF 차례
const GRID_LAYERS: [&str; 7] = ["obs15", "obs60", "obsday", "odam", "vsrt", "shrt", "ta"];
const GRID_KEEP_DAYS: i64 = 3;
const GRID_KEEP_HOURLY_DAYS: i64 = 9;
const GRID_KEEP_RUNS: usize = 3;
/// 이보다 긴 보관 일수는 셈하지 않는다 — 자른 시각이 1000년 앞이면 파이썬 `strftime('%Y')` 글이 플랫폼마다 다르다
const SANE_DAYS: i64 = 100_000;

/// 켜기 문 — `GN_COLLECT_MAINT=1`(글자 그대로) + 시험 state(guard::trial_state) + 표지와 DB 가 이미 있음.
pub fn gate(get: &impl Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    if get("GN_COLLECT_MAINT").as_deref() != Some("1") {
        return Err("밤 정리는 지운다 — GN_COLLECT_MAINT=1 이 있어야 돈다".into());
    }
    let state = guard::trial_state(get)?;
    if !state.join(guard::MARK).is_file() {
        return Err(format!(
            "{} 에 표지({}) 가 없다 — 밤 정리는 시험 state 에서만",
            state.display(),
            guard::MARK
        ));
    }
    if !state.join("gnweather.db").is_file() {
        return Err(format!("{} 에 정리할 DB 가 없다", state.display()));
    }
    Ok(state)
}

/// 한 번 돈 결과(사람이 읽는 것 — 파이썬 판 로그 자리)
#[derive(Debug, Default)]
pub struct Report {
    /// 설정 retention.auto — 거짓이면 정리하지 않았다
    pub auto: bool,
    /// 지운 것(표 · 층 이름 → 수) — 파이썬 판 `removed` 와 같은 이름
    pub removed: Vec<(String, usize)>,
    pub orphan_dirs: usize,
}

/// main._nightly
pub fn nightly(st: &Store, state: &Path, now: NaiveDateTime) -> Result<Report, Fail> {
    // 백업 결과는 바로 적는다(파이썬 판 log.info · log.exception) — 실패해도 정리로 넘어간다
    match backup(st, state, now) {
        Ok(p) => println!("백업 {}", p.display()),
        Err(Fail::Unsupported(why)) => return Err(Fail::Unsupported(why)),
        Err(e) => println!("백업 실패: {e}"),
    }
    let mut rep = Report::default();
    let c = cfg(st)?;
    rep.auto = c.get("auto").is_some_and(Val::truthy);
    if !rep.auto {
        return Ok(rep);
    }
    cleanup(st, &c, now, &mut rep)?;
    Ok(rep)
}

/// 손으로 정리 — 파이썬 판 `maint.cleanup(days)`(설정창 '지금 정리', `POST /api/storage/cleanup?days=`).
/// 백업은 하지 않고 `auto` 도 보지 않는다(파이썬 판 그대로). `days` 가 있으면 보관 설정 `obs_days` 대신.
pub fn cleanup_now(st: &Store, days: Option<i64>, now: NaiveDateTime) -> Result<Report, Fail> {
    let mut c = cfg(st)?;
    if let (Some(d), Val::Obj(items)) = (days, &mut c)
        && let Some(slot) = items.iter_mut().find(|(k, _)| k == "obs_days")
    {
        slot.1 = pyjson::int(d);
    }
    let mut rep = Report {
        auto: true,
        ..Report::default()
    };
    cleanup(st, &c, now, &mut rep)?;
    Ok(rep)
}

fn io(e: std::io::Error) -> Fail {
    Fail::Io(e.to_string())
}

/// UTF-8 이 아닌 파일 이름 — 파이썬 판은 surrogateescape 로 다루고 정렬 · 비교한다. 따라 하지 않는다.
fn name_of(n: &OsStr) -> Result<&str, Fail> {
    n.to_str()
        .ok_or(Fail::Unsupported("UTF-8 이 아닌 파일 이름"))
}

/// maint.backup — sqlite backup 으로 `backup/gnweather-YYYYMMDD.db`, 오래된 것은 BACKUP_KEEP 벌만.
fn backup(st: &Store, state: &Path, now: NaiveDateTime) -> Result<PathBuf, Fail> {
    let d = state.join("backup");
    std::fs::create_dir_all(&d).map_err(io)?;
    let stamp = now.format("%Y%m%d");
    let dst = d.join(format!("gnweather-{stamp}.db"));
    let tmp = d.join(format!(".tmp-gnweather-{stamp}.db"));
    {
        let mut out = Connection::open(&tmp)?;
        // 파이썬 sqlite3 `backup(pages=-1)` — 한 걸음에 전부, 바쁘면 0.25초 쉬고 다시
        Backup::new(&st.con, &mut out)?.run_to_completion(
            i32::MAX,
            StdDuration::from_millis(250),
            None,
        )?;
    }
    std::fs::rename(&tmp, &dst).map_err(io)?;
    // sorted(d.glob("gnweather-*.db"))[:-keep]
    let mut olds = Vec::new();
    for e in std::fs::read_dir(&d).map_err(io)? {
        let e = e.map_err(io)?;
        let raw = e.file_name();
        let b = os_bytes(&raw);
        let b = &b[..];
        if b.len() >= "gnweather-.db".len() && b.starts_with(b"gnweather-") && b.ends_with(b".db") {
            olds.push(name_of(&raw)?.to_string());
        }
    }
    olds.sort();
    let n = olds.len().saturating_sub(BACKUP_KEEP);
    for name in &olds[..n] {
        std::fs::remove_file(d.join(name)).map_err(io)?; // 폴더면 파이썬 판처럼 여기서 멈춘다
    }
    Ok(dst)
}

/// maint.cfg — `dict(RETENTION_DEFAULT)` 에 `db.get_setting("retention", {}) or {}` 를 덮는다.
fn cfg(st: &Store) -> Result<Val, Fail> {
    let mut c = vec![
        ("obs_days".to_string(), pyjson::int(30)),
        ("log_days".to_string(), pyjson::int(30)),
        ("auto".to_string(), Val::Bool(true)),
    ];
    match setting(st, "retention")? {
        None => {}
        Some(v) if !v.truthy() => {}
        Some(Val::Obj(items)) => {
            for (k, v) in items {
                match c.iter_mut().find(|(b, _)| *b == k) {
                    Some(slot) => slot.1 = v,
                    None => c.push((k, v)),
                }
            }
        }
        // dict.update(글) — 글자 하나씩은 길이 1 이라 늘 ValueError
        Some(Val::Str(_)) => {
            return Err(Fail::Py(
                "dictionary update sequence element #0 has length 1; 2 is required".into(),
            ));
        }
        // 짝 목록이면 파이썬 판은 그대로 덮는다 — 따라 하지 않는다
        Some(Val::List(_)) => return Err(Fail::Unsupported("retention 설정이 목록")),
        Some(other) => {
            return Err(Fail::Py(format!(
                "'{}' object is not iterable",
                other.type_name()
            )));
        }
    }
    Ok(Val::Obj(c))
}

/// db.get_setting 의 원재료 — 줄 없음 · JSON 아님은 None(파이썬 판은 기본값)
fn setting(st: &Store, key: &str) -> Result<Option<Val>, Fail> {
    let raw: Option<String> = st
        .con
        .query_row("SELECT value FROM setting WHERE key=?", [key], |r| r.get(0))
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    let Some(t) = raw else { return Ok(None) };
    match pyjson::loads(&t) {
        Ok(v) => Ok(Some(v)),
        Err(pyjson::Error::Decode(_)) => Ok(None),
        Err(pyjson::Error::Unsupported(why)) => Err(Fail::Unsupported(why)),
    }
}

/// 파이썬 `int(v)` — 글에 ASCII 밖 글자(유니코드 숫자 · 공백)가 있으면 파이썬 판은 읽기도 한다: 따라 하지 않는다
fn int_of(v: &Val) -> Result<i64, Fail> {
    if let Val::Str(s) = v
        && !s.is_ascii()
    {
        return Err(Fail::Unsupported("보관 설정 글에 ASCII 밖 글자"));
    }
    py_int(v)
}

/// `now - timedelta(days=d)` 를 strftime — 터무니없는 일수는 셈하지 않는다
fn cut(now: NaiveDateTime, days: i64, fmt: &str) -> Result<String, Fail> {
    if days > SANE_DAYS {
        return Err(Fail::Unsupported("보관 일수가 10만 일을 넘는다"));
    }
    Ok((now - Duration::days(days)).format(fmt).to_string())
}

/// maint.usage() 가 예외를 내는가 — 정리 앞에서 부르므로, 내면 아무것도 지우지 않고 멈춘다(파이썬 판 그대로).
/// 표 시각칸의 MIN 이 참인 정수 · 실수면 `r["a"][:16]` 이 TypeError, 격자 캐시의 `*.u16.gz` 가 깨진 symlink 면 stat 이 FileNotFoundError.
fn usage_would_raise(st: &Store) -> Result<(), Fail> {
    for (t, col) in AGED {
        let Ok(a) = st
            .con
            .query_row(&format!("SELECT MIN({col}) FROM {t}"), [], |r| {
                r.get::<_, Value>(0)
            })
        else {
            continue; // 아직 없는 표 — 파이썬 판도 건너뛴다
        };
        match a {
            Value::Integer(i) if i != 0 => {
                return Err(Fail::Py("'int' object is not subscriptable".into()));
            }
            Value::Real(f) if f != 0.0 => {
                return Err(Fail::Py("'float' object is not subscriptable".into()));
            }
            _ => {}
        }
    }
    fn walk(dir: &Path) -> Result<(), Fail> {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for e in rd.flatten() {
            let p = e.path();
            if os_bytes(&e.file_name()).ends_with(b".u16.gz") && std::fs::metadata(&p).is_err() {
                return Err(Fail::Py(format!(
                    "[Errno 2] No such file or directory: {}",
                    crate::py::str_repr(&p.to_string_lossy())
                )));
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&p)?;
            }
        }
        Ok(())
    }
    walk(&st.cache.join("grid"))
}

/// maint.cleanup(now=now) — 차례 그대로
fn cleanup(st: &Store, c: &Val, now: NaiveDateTime, rep: &mut Report) -> Result<(), Fail> {
    let days = int_of(c.get("obs_days").unwrap_or(&Val::Null))?;
    usage_would_raise(st)?;
    if days > 0 {
        let d = days.max(1);
        let cut_tm = cut(now, d, "%Y-%m-%d %H:%M")?;
        let cut_fc = cut(now, d, "%Y%m%d%H%M")?;
        let tx = st.con.unchecked_transaction()?;
        for (t, col) in AGED {
            match tx.execute(&format!("DELETE FROM {t} WHERE {col} < ?"), [&cut_tm]) {
                Ok(0) => {}
                Ok(n) => rep.removed.push((t.to_string(), n)),
                Err(e) => eprintln!("{t} 정리 실패: {e}"), // 파이썬 판도 그 표만 건너뛴다
            }
        }
        let n = tx.execute("DELETE FROM fcst_rn1 WHERE tmfc < ?", [&cut_fc])?;
        if n > 0 {
            rep.removed.push(("fcst_rn1".into(), n));
        }
        tx.commit()?;
    }

    // thin_minutes
    let thin = cut(now, MINUTE_THIN_DAYS, "%Y-%m-%d %H:%M")?;
    let n = st.con.execute(
        "DELETE FROM obs_minute WHERE tm < ? AND substr(tm, 16, 1) != '0'",
        [&thin],
    )?;
    if n > 0 {
        rep.removed.push(("obs_minute_thin".into(), n));
    }

    let ld = int_of(c.get("log_days").unwrap_or(&pyjson::int(30)))?;
    if ld > 0 {
        let cut_snap = cut(now, ld.max(1), "%Y-%m-%d %H:%M")?;
        let n = st
            .con
            .execute("DELETE FROM snapshot WHERE fetched_at < ?", [&cut_snap])?;
        if n > 0 {
            rep.removed.push(("snapshot".into(), n));
        }
    }

    grid_prune(st, now, rep)?;

    // qpf._prune(int(qpf.cfg().get("keep", 3)))
    let keep = match setting(st, "qpf")? {
        None => 3,
        Some(Val::Obj(items)) => match items.iter().rev().find(|(k, _)| k == "keep") {
            Some((_, v)) => int_of(v)?,
            None => 3,
        },
        Some(other) => {
            return Err(Fail::Py(format!(
                "'{}' object has no attribute 'get'",
                other.type_name()
            )));
        }
    };
    qpf::prune(st, keep)?;
    rep.orphan_dirs = orphans(st)?;

    // VACUUM — 트랜잭션 밖에서
    st.con.execute_batch("VACUUM")?;
    Ok(())
}

/// gridstore.keys — 층 폴더의 `*.u16.gz` 이름(폴더 · 숨은 것도), 이름 차례
fn grid_keys(dir: &Path) -> Result<Vec<String>, Fail> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(Vec::new()); // 없음 · 파일 — 파이썬 판 glob 도 아무것도 안 준다
    };
    let mut ks = Vec::new();
    for e in rd {
        let e = e.map_err(io)?;
        let raw = e.file_name();
        if os_bytes(&raw).ends_with(b".u16.gz") {
            let n = name_of(&raw)?;
            ks.push(n[..n.len() - ".u16.gz".len()].to_string());
        }
    }
    ks.sort();
    Ok(ks)
}

/// gridstore.prune(now=now) — 모든 층. 지우다 실패하면(폴더 등) 파이썬 판처럼 그 자리에서 멈춘다.
fn grid_prune(st: &Store, now: NaiveDateTime, rep: &mut Report) -> Result<(), Fail> {
    let cut = cut(now, GRID_KEEP_DAYS, "%Y%m%d%H%M")?;
    let cut_h = self::cut(now, GRID_KEEP_HOURLY_DAYS, "%Y%m%d%H%M")?;
    for layer in GRID_LAYERS {
        let dir = st.cache.join("grid").join(layer);
        let ks = grid_keys(&dir)?;
        let gone: Vec<&String> = match layer {
            "vsrt" | "shrt" => {
                let run = |k: &str| k.split('_').next().unwrap_or("").to_string();
                let mut runs: Vec<String> = ks.iter().map(|k| run(k)).collect();
                runs.sort();
                runs.dedup();
                let keep: HashSet<&String> = runs[runs.len().saturating_sub(GRID_KEEP_RUNS)..]
                    .iter()
                    .collect();
                ks.iter().filter(|k| !keep.contains(&run(k))).collect()
            }
            "obs60" => ks
                .iter()
                .filter(|k| **k < cut_h || (**k < cut && !k.ends_with("00")))
                .collect(),
            _ => ks.iter().filter(|k| **k < cut).collect(),
        };
        for k in &gone {
            match std::fs::remove_file(dir.join(format!("{k}.u16.gz"))) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // unlink(missing_ok=True)
                Err(e) => return Err(io(e)),
            }
        }
        if !gone.is_empty() {
            rep.removed.push((format!("grid/{layer}"), gone.len()));
        }
    }
    Ok(())
}

/// cleanup 의 고아 qpf 폴더 — DB(qpf_frame)에 없는 발표분 폴더를 지운다 → 지운 폴더 수
fn orphans(st: &Store) -> Result<usize, Fail> {
    let alive: HashSet<String> = {
        let mut stmt = st.con.prepare("SELECT DISTINCT tmfc FROM qpf_frame")?;
        stmt.query_map([], |r| r.get::<_, Value>(0))?
            .filter_map(|v| match v {
                Ok(Value::Text(s)) => Some(Ok(s)),
                Ok(_) => None, // 글이 아닌 tmfc 는 폴더 이름과 같을 수 없다(파이썬 `str in {int, …}`)
                Err(e) => Some(Err(e)),
            })
            .collect::<Result<_, _>>()?
    };
    let d = st.cache.join("qpf");
    if !d.exists() {
        return Ok(0);
    }
    // 지우기 전에 다 본다 — 파이썬 판이 도중에 멈출 꼴은 폴더 차례(os.scandir)에 따라 남는 것이 달라 따라 하지 않는다
    let mut doomed = Vec::new();
    for e in std::fs::read_dir(&d).map_err(io)? {
        let e = e.map_err(io)?;
        let p = e.path();
        let name = name_of(&e.file_name())?.to_string();
        if !p.is_dir() || alive.contains(&name) {
            continue;
        }
        if e.file_type().map_err(io)?.is_symlink() {
            return Err(Fail::Unsupported("고아 qpf 폴더가 symlink"));
        }
        let mut files = Vec::new();
        for f in std::fs::read_dir(&p).map_err(io)? {
            let f = f.map_err(io)?;
            if f.file_type().map_err(io)?.is_dir() {
                return Err(Fail::Unsupported("고아 qpf 폴더 안에 폴더가 있다"));
            }
            files.push(f.path());
        }
        doomed.push((p, files));
    }
    let n = doomed.len();
    for (dir, files) in doomed {
        for f in files {
            std::fs::remove_file(f).map_err(io)?;
        }
        std::fs::remove_dir(dir).map_err(io)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").expect("시각")
    }

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let v: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| v.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone())
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gn-maint-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("폴더");
        d
    }

    #[test]
    fn gate_needs_switch_marker_and_db() {
        let d = tmp("gate");
        let s = d.to_str().expect("경로");
        // 스위치 없음 · 다른 글
        for v in [None, Some("true"), Some("yes"), Some(""), Some(" 1")] {
            let mut p = vec![("GN_COLLECT_STATE", s)];
            if let Some(v) = v {
                p.push(("GN_COLLECT_MAINT", v));
            }
            assert!(gate(&env(&p)).is_err(), "{v:?}");
        }
        let on = env(&[("GN_COLLECT_STATE", s), ("GN_COLLECT_MAINT", "1")]);
        // 빈 폴더 — 표지도 DB 도 없다(만들지 않는다)
        assert!(gate(&on).is_err());
        assert!(!d.join(guard::MARK).exists());
        std::fs::write(d.join(guard::MARK), "시험\n").expect("표지");
        assert!(gate(&on).is_err(), "DB 없음");
        std::fs::write(d.join("gnweather.db"), b"").expect("DB");
        assert_eq!(gate(&on).expect("열림"), d);
        // 운영 state 와 같으면 · /state 면 거절(guard 그대로)
        assert!(
            gate(&env(&[
                ("GN_COLLECT_STATE", s),
                ("GN_COLLECT_MAINT", "1"),
                ("GN_STATE", s)
            ]))
            .is_err()
        );
        assert!(
            gate(&env(&[
                ("GN_COLLECT_STATE", "/state"),
                ("GN_COLLECT_MAINT", "1")
            ]))
            .is_err()
        );
        // 표지 없는 DB 는 guard 가 거절
        std::fs::remove_file(d.join(guard::MARK)).expect("표지");
        assert!(gate(&on).is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn cleans_by_python_rules() {
        let d = tmp("clean");
        let st = Store::open(&d).expect("DB");
        st.con
            .execute_batch(
                "INSERT INTO obs_hourly(stn, tm, quality, fetched_at) VALUES
                   ('1','2026-11-03 04:19','ok','x'), ('1','2026-11-03 04:20','ok','x');
                 INSERT INTO obs_minute(stn, tm, quality, fetched_at) VALUES
                   ('1','2026-12-03 04:11','ok','x'), ('1','2026-12-03 04:10','ok','x'),
                   ('1','2026-12-03 04:21','ok','x');
                 INSERT INTO snapshot VALUES('alerts','a','2026-11-03 04:19','{}'), ('alerts','b','2026-11-03 04:20','{}');
                 INSERT INTO fcst_rn1 VALUES('202611030419','x','s','e',1,'x'), ('202611030420','x','s','e',1,'x');",
            )
            .expect("심기");
        let mut rep = Report::default();
        let c = cfg(&st).expect("설정");
        cleanup(&st, &c, at("202612030420"), &mut rep).expect("정리");
        let count = |sql: &str| -> i64 { st.con.query_row(sql, [], |r| r.get(0)).expect("셈") };
        assert_eq!(count("SELECT COUNT(*) FROM obs_hourly"), 1);
        // 1분 칸(04:11)만 솎인다 — 2일 앞(12-01 04:20)보다 앞이 아니면 남는다
        assert_eq!(count("SELECT COUNT(*) FROM obs_minute"), 3);
        assert_eq!(count("SELECT COUNT(*) FROM snapshot"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM fcst_rn1"), 1);
        drop(st);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn retention_shapes() {
        let d = tmp("cfg");
        let st = Store::open(&d).expect("DB");
        let put = |v: &str| {
            st.con
                .execute(
                    "INSERT OR REPLACE INTO setting(key, value) VALUES('retention', ?)",
                    [v],
                )
                .expect("쓰기");
        };
        put("{\"obs_days\": 7, \"auto\": false, \"x\": 1}");
        let c = cfg(&st).expect("dict");
        assert_eq!(c.get("obs_days"), Some(&pyjson::int(7)));
        assert!(!c.get("auto").expect("auto").truthy());
        for falsy in ["null", "0", "\"\"", "[]", "false", "{}", "JSON 아님"] {
            put(falsy);
            assert_eq!(
                cfg(&st).expect("기본").get("obs_days"),
                Some(&pyjson::int(30))
            );
        }
        put("\"ab\"");
        assert!(matches!(cfg(&st), Err(Fail::Py(_))));
        put("3");
        assert!(matches!(cfg(&st), Err(Fail::Py(m)) if m == "'int' object is not iterable"));
        put("[[\"obs_days\", 3]]");
        assert!(matches!(cfg(&st), Err(Fail::Unsupported(_))));
        drop(st);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn backup_keeps_two() {
        let d = tmp("backup");
        let st = Store::open(&d).expect("DB");
        let b = d.join("backup");
        std::fs::create_dir_all(&b).expect("폴더");
        for n in [
            "gnweather-20261101.db",
            "gnweather-20261102.db",
            "gnweather-.db",
            "other.db",
        ] {
            std::fs::write(b.join(n), b"x").expect("파일");
        }
        let p = backup(&st, &d, at("202612030420")).expect("백업");
        assert_eq!(p, b.join("gnweather-20261203.db"));
        let mut left: Vec<String> = std::fs::read_dir(&b)
            .expect("목록")
            .map(|e| e.expect("e").file_name().into_string().expect("글"))
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["gnweather-20261102.db", "gnweather-20261203.db", "other.db"]
        );
        let copy = Connection::open(&p).expect("사본");
        let n: i64 = copy
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .expect("표");
        assert!(n > 10);
        drop(st);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn days_bounds() {
        assert!(cut(at("202612030420"), SANE_DAYS + 1, "%Y").is_err());
        assert_eq!(
            cut(at("202612030420"), 1, "%Y-%m-%d %H:%M").expect("셈"),
            "2026-12-02 04:20"
        );
    }
}
