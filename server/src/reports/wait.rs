//! 17시 대기 — 파이썬 판 reports.wait_set · wait_cancel · wait_tick 과 main.py 의 `POST`/`DELETE /api/reports/wait` · 1분 스케줄러.
//!
//! **대기 스위치(`GN_REPORTS_TICK=1`)일 때만** 쓰인다(바깥 호출 `GN_REPORTS=1` · 쓰기 `GN_WRITE=1` 도 있어야 뜬다).
//! 파이썬 판 스케줄러(`reportwait`)와 `POST wait` 의 즉시 한 바퀴가 같은 `reports_wait.json` · `state/reports/` 를
//! 프로세스 잠금(`_WL` · `_TICK`)만 잡고 쓴다 — 두 프로그램이 같이 쓰면 잠금이 서로 안 보인다. 그래서 스위치를 켜면
//! 이 파일들의 **쓰는 쪽은 Rust 하나**여야 한다(갈아타기 조건, PORTING.md '17시 대기').
//!
//! 시각은 파이썬 판처럼 이 컴퓨터 시계(`datetime.now()` — GN_NOW 를 따르지 않는다).

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::json;

use super::{Ctx, Fail, get, opts_query, rep, set as put, to_json};
use crate::{
    cpyjson::{self, Val},
    outbound::Outbound,
    pyjson::head,
    pyzip,
    write::{Out, detail, internal, ok},
};

/// 파이썬 판 reports._WL — 상태 파일 읽고 쓰기
static WL: Mutex<()> = Mutex::new(());
/// 파이썬 판 reports._TICK — 한 번에 한 바퀴
static TICK: AtomicBool = AtomicBool::new(false);
/// 지금 한 바퀴를 돌고 있나 — 보고서를 받아 파일 · 텔레그램 · 상태를 쓰는 동안(서버를 끝내기 전에 본다)
pub(super) fn ticking() -> bool {
    TICK.load(Ordering::SeqCst)
}

/// 이때까지 17시 발표가 안 나오면 그만둔다
const CUTOFF: (u32, u32) = (18, 30);
const KEEP_S: i64 = 86400;

fn file(state: &Path) -> PathBuf {
    state.join("reports_wait.json")
}

fn dir(state: &Path) -> PathBuf {
    state.join("reports")
}

/// isoformat(timespec="seconds")
fn iso(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// 파이썬 판 `_wload` — 못 읽음(OSError · ValueError)은 `{}`. 파이썬 값으로 담을 수 없는 글(짝 없는 서로게이트 등)은 None.
fn load(state: &Path) -> Option<Val> {
    let Ok(b) = std::fs::read(file(state)) else {
        return Some(Val::Obj(Vec::new()));
    };
    let Ok(text) = std::str::from_utf8(&b) else {
        return Some(Val::Obj(Vec::new())); // UnicodeDecodeError
    };
    match cpyjson::loads(text) {
        Ok(v) => Some(v),
        Err(cpyjson::Error::Decode(_)) => Some(Val::Obj(Vec::new())),
        Err(cpyjson::Error::Unsupported(_)) => None,
    }
}

/// 파이썬 `json.dumps(v, ensure_ascii=False, indent=1)`
fn dumps_indent(v: &Val, level: usize, out: &mut String) {
    let pad = |n: usize| " ".repeat(n);
    match v {
        Val::List(l) if !l.is_empty() => {
            out.push_str("[\n");
            for (i, x) in l.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&pad(level + 1));
                dumps_indent(x, level + 1, out);
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push(']');
        }
        Val::Obj(o) if !o.is_empty() => {
            out.push_str("{\n");
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&pad(level + 1));
                out.push_str(&Val::Str(k.clone()).dumps());
                out.push_str(": ");
                dumps_indent(x, level + 1, out);
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push('}');
        }
        other => out.push_str(&other.dumps()),
    }
}

/// 파이썬 판 `_wsave`
fn save(state: &Path, d: &Val) -> std::io::Result<()> {
    std::fs::create_dir_all(state)?;
    let mut text = String::new();
    dumps_indent(d, 0, &mut text);
    std::fs::write(file(state), text)
}

const KEYS: [&str; 9] = [
    "state", "status", "since", "until", "at", "name", "tg", "tg_st", "why",
];

/// 파이썬 판 wait_state 의 값 — 묶음 아님 · 값이 묶음 아님(AttributeError)이면 None.
fn state_of(d: &Val) -> Option<Val> {
    let Val::Obj(o) = d else { return None };
    let mut out = Vec::new();
    for (k, v) in o {
        let Val::Obj(_) = v else { return None };
        out.push((
            k.clone(),
            Val::Obj(
                KEYS.iter()
                    .map(|x| ((*x).to_owned(), v.get(x).cloned().unwrap_or(Val::Null)))
                    .collect(),
            ),
        ));
    }
    Some(Val::Obj(out))
}

/// `{"wait": wait_state()}` — 파일을 다시 읽어서(파이썬 판처럼). 내지 못하면(500) internal.
fn reply(state: &Path) -> Out {
    let st = {
        let _g = WL.lock().unwrap_or_else(PoisonError::into_inner);
        load(state)
    };
    match st.as_ref().and_then(state_of).as_ref().and_then(to_json) {
        Some(w) => ok(&json!({ "wait": w })),
        None => internal(),
    }
}

// ── 걸기 · 풀기 ─────────────────────────────────────────────────────

/// POST /api/reports/wait — 파이썬 판 wait_set 다음 즉시 한 바퀴. None = 아무것도 쓰기 전에 파이썬 판으로 넘긴다.
pub(super) fn set(cx: &Ctx<'_>, rid: &str, opts: Val, tg: bool) -> Option<Out> {
    set_at(cx, rid, opts, tg, Local::now().naive_local())
}

fn set_at(cx: &Ctx<'_>, rid: &str, opts: Val, tg: bool, now: NaiveDateTime) -> Option<Out> {
    let state = &cx.db.state;
    let Some(r) = rep(rid).filter(|r| r.wait && r.ready) else {
        return Some(detail(400, "이 보고서는 17시 대기를 걸 수 없습니다"));
    };
    let Val::Obj(o) = &opts else { return None };
    match opts_query(r, o) {
        Ok(_) => {}
        Err(Some(m)) => return Some(detail(400, &m)),
        Err(None) => return None,
    }
    let cut = now
        .date()
        .and_time(NaiveTime::from_hms_opt(CUTOFF.0, CUTOFF.1, 0)?);
    let until = if now < cut {
        cut
    } else {
        now + chrono::Duration::minutes(10)
    };
    {
        let _g = WL.lock().unwrap_or_else(PoisonError::into_inner);
        let d = load(state)?;
        let Val::Obj(mut d) = d else {
            return Some(internal()); // d[rid] = … TypeError
        };
        put(
            &mut d,
            rid,
            Val::Obj(vec![
                ("state".into(), Val::Str("waiting".into())),
                ("opts".into(), opts),
                ("tg".into(), Val::Bool(tg)),
                ("since".into(), Val::Str(iso(now))),
                ("until".into(), Val::Str(iso(until))),
                ("status".into(), Val::Str(String::new())),
                ("why".into(), Val::Str(String::new())),
            ]),
        );
        if save(state, &Val::Obj(d)).is_err() {
            return Some(internal());
        }
    }
    let res = reply(state);
    if matches!(res, Out::Sec(_)) {
        // 이미 나와 있으면 바로 만든다(기다리지 않고 답한다 — 파이썬 판 run_in_executor)
        tokio::spawn(tick(cx.out.clone(), state.clone()));
    }
    Some(res)
}

/// DELETE /api/reports/wait?id= — 파이썬 판 wait_cancel. None = 아무것도 쓰기 전에 넘긴다.
pub(super) fn cancel(state: &Path, rid: &str) -> Option<Out> {
    match cancel_inner(state, rid) {
        Ok(()) => Some(reply(state)),
        Err(Stop::Unsure) => None,
        Err(Stop::Crash) => Some(internal()),
    }
}

/// 한 바퀴 · 풀기가 멈추는 까닭.
#[derive(Debug, PartialEq)]
enum Stop {
    /// 쓰기 전 — 같은 값을 장담 못 함
    Unsure,
    /// 파이썬 판이 예외를 내는 자리(앞서 쓴 것은 그대로)
    Crash,
}

fn cancel_inner(state: &Path, rid: &str) -> Result<(), Stop> {
    let x = {
        let _g = WL.lock().unwrap_or_else(PoisonError::into_inner);
        let Val::Obj(mut d) = load(state).ok_or(Stop::Unsure)? else {
            return Err(Stop::Crash); // d.pop — 묶음이 아니다
        };
        let x = d.iter().position(|(k, _)| k == rid).map(|i| d.remove(i).1);
        save(state, &Val::Obj(d)).map_err(|_| Stop::Crash)?;
        x
    };
    if let Some(x) = x.filter(Val::truthy) {
        let Val::Obj(_) = &x else {
            return Err(Stop::Crash); // x.get
        };
        match x.get("file").filter(|v| v.truthy()) {
            None => {}
            Some(Val::Str(f)) => match std::fs::remove_file(dir(state).join(f)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(Stop::Crash),
            },
            Some(_) => return Err(Stop::Crash), // WAIT_DIR / 숫자
        }
    }
    Ok(())
}

/// 파이썬 판 `_patch(rid, **kw)`.
fn patch(state: &Path, rid: &str, kw: Vec<(&str, Val)>) -> Result<(), Stop> {
    let _g = WL.lock().unwrap_or_else(PoisonError::into_inner);
    let Val::Obj(mut d) = load(state).ok_or(Stop::Crash)? else {
        return Err(Stop::Crash);
    };
    let Some(slot) = d.iter_mut().find(|(k, _)| k == rid) else {
        return Ok(());
    };
    let Val::Obj(x) = &mut slot.1 else {
        return Err(Stop::Crash); // d[rid].update
    };
    for (k, v) in kw {
        put(x, k, v);
    }
    save(state, &Val::Obj(d)).map_err(|_| Stop::Crash)
}

// ── 한 바퀴 ─────────────────────────────────────────────────────────

/// `datetime.fromisoformat` 의 좁은 판 — `YYYY-MM-DD` 와 그 뒤 (아무 글자 하나) `HH` · `HH:MM` · `HH:MM:SS`.
/// 파이썬 판이 쓰는 꼴(isoformat 초)은 다 읽는다. 그 밖(소수 초 · 시간대 · 기본 꼴)은 None — 장담 못 함.
fn fromiso(t: &str) -> Option<NaiveDateTime> {
    let cs: Vec<char> = t.chars().collect();
    let digits = |a: usize, b: usize| -> Option<u32> {
        let p: String = cs.get(a..b)?.iter().collect();
        p.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| p.parse().ok())
            .flatten()
    };
    if cs.len() < 10 || cs[4] != '-' || cs[7] != '-' {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(digits(0, 4)? as i32, digits(5, 7)?, digits(8, 10)?)?;
    let (h, m, s) = match cs.len() {
        10 => (0, 0, 0),
        13 => (digits(11, 13)?, 0, 0),
        16 if cs[13] == ':' => (digits(11, 13)?, digits(14, 16)?, 0),
        19 if cs[13] == ':' && cs[16] == ':' => (digits(11, 13)?, digits(14, 16)?, digits(17, 19)?),
        _ => return None,
    };
    Some(date.and_time(NaiveTime::from_hms_opt(h, m, s)?))
}

/// 대기 중인 것 하나.
struct Wait {
    rid: String,
    until: NaiveDateTime,
    until_text: String,
    status: Val,
    opts: Val,
    tg: bool,
}

/// 한 바퀴 계획 — 파이썬 판 차례대로 (지울 것, 대기 중인 것). 파이썬 판이 예외를 낼 모양이 하나라도 있으면 None:
/// 파이썬 판은 그 자리까지 하고 멈추지만, Rust 는 **아무것도 하지 않는다**(Rust 가 쓴 파일이면 일어나지 않는다).
fn plan(d: &Val, now: NaiveDateTime) -> Option<(Vec<String>, Vec<Wait>)> {
    let Val::Obj(o) = d else { return None };
    let mut purge = Vec::new();
    for (rid, x) in o {
        let Val::Obj(_) = x else { return None };
        if x.get("state") != Some(&Val::Str("waiting".into())) {
            let stamp = match x.get("at").filter(|v| v.truthy()) {
                Some(v) => v,
                None => x.get("since")?,
            };
            let Val::Str(stamp) = stamp else { return None };
            if (now - fromiso(stamp)?).num_microseconds()? > KEEP_S * 1_000_000 {
                purge.push(rid.clone());
            }
        }
    }
    let mut waits = Vec::new();
    for (rid, x) in o {
        if x.get("state") != Some(&Val::Str("waiting".into())) {
            continue;
        }
        let Some(Val::Str(until_text)) = x.get("until") else {
            return None;
        };
        let until = fromiso(until_text)?;
        let opts = x
            .get("opts")
            .filter(|v| v.truthy())
            .cloned()
            .unwrap_or(Val::Obj(Vec::new()));
        // 시간이 지난 것은 만들지 않는다(옵션을 보지 않는다)
        if let Some(r) = rep(rid).filter(|r| r.ready && now < until) {
            // 작성 창 보고서는 손님 쿠키로 파이썬 판에 물어야 한다 · 옵션 꼴을 장담 못 하면 하지 않는다
            if !r.compose.is_empty() {
                return None;
            }
            let Val::Obj(oo) = &opts else { return None };
            if let Err(None) = opts_query(r, oo) {
                return None;
            }
        }
        waits.push(Wait {
            rid: rid.clone(),
            until,
            until_text: until_text.clone(),
            status: x.get("status").cloned().unwrap_or(Val::Null),
            opts,
            tg: x.get("tg").is_some_and(Val::truthy),
        });
    }
    Some((purge, waits))
}

/// 파이썬 판 wait_tick — 물어본 수. 다른 바퀴가 돌고 있으면 0.
pub async fn tick(out: Arc<Outbound>, state: PathBuf) -> usize {
    tick_at(&out, &state, Local::now().naive_local()).await
}

async fn tick_at(out: &Outbound, state: &Path, now: NaiveDateTime) -> usize {
    if TICK.swap(true, Ordering::SeqCst) {
        return 0;
    }
    let n = match one_round(out, state, now).await {
        Ok(n) => n,
        Err(Stop::Unsure) => {
            tracing::warn!("17시 대기 — 상태 파일 모양을 장담 못 해 이번 바퀴는 건너뛴다");
            0
        }
        Err(Stop::Crash) => {
            tracing::warn!("17시 대기 확인 실패 — 다음 차례에 다시");
            0
        }
    };
    TICK.store(false, Ordering::SeqCst);
    n
}

async fn one_round(out: &Outbound, state: &Path, now: NaiveDateTime) -> Result<usize, Stop> {
    let d = {
        let _g = WL.lock().unwrap_or_else(PoisonError::into_inner);
        load(state).ok_or(Stop::Unsure)?
    };
    let (purge, waits) = plan(&d, now).ok_or(Stop::Unsure)?;
    for rid in purge {
        cancel_inner(state, &rid).map_err(|_| Stop::Crash)?;
    }
    let at = Val::Str(iso(now));
    let mut n = 0;
    for w in waits {
        if now >= w.until {
            let mut why = format!(
                "{} 까지 17시 발표가 나오지 않아 그만뒀다",
                crate::py::slice(&w.until_text, 11, 16)
            );
            if w.status.truthy() {
                why.push_str(&format!(" ({})", w.status.py_str()));
            }
            patch(
                state,
                &w.rid,
                vec![
                    ("state", Val::Str("fail".into())),
                    ("at", at.clone()),
                    ("why", Val::Str(why)),
                ],
            )?;
            continue;
        }
        n += 1;
        let got = match rep(&w.rid).filter(|r| r.ready) {
            None => Err(Fail::Runtime("없거나 아직 준비 중인 보고서입니다".into())),
            Some(r) => {
                let Val::Obj(o) = &w.opts else {
                    return Err(Stop::Crash);
                };
                match opts_query(r, o) {
                    Err(Some(m)) => Err(Fail::Runtime(m)),
                    Err(None) => return Err(Stop::Crash),
                    Ok(mut q) => {
                        q.push(("wait1700".into(), "1".into()));
                        super::fetch(out, r, &q, None).await.map(|f| (r, f))
                    }
                }
            }
        };
        let (r, f) = match got {
            Ok(x) => x,
            Err(Fail::Waiting(s)) => {
                patch(
                    state,
                    &w.rid,
                    vec![("status", Val::Str(s)), ("checked", at.clone())],
                )?;
                continue;
            }
            Err(Fail::Runtime(m)) => {
                patch(
                    state,
                    &w.rid,
                    vec![
                        ("status", Val::Str(head(&out.mask(&m), 200).to_owned())),
                        ("checked", at.clone()),
                    ],
                )?;
                continue;
            }
            Err(Fail::Crash) => return Err(Stop::Crash),
        };
        // run() = bundle(fetch(…)) — 여럿이면 zip(이름 시각은 그때의 시계)
        let (name, data) = if f.files.len() == 1 {
            f.files.into_iter().next().unwrap_or_default()
        } else {
            let t = Local::now().naive_local();
            let z = pyzip::stored(&f.files, t).ok_or(Stop::Crash)?;
            (format!("{}_{}.zip", r.name, t.format("%Y%m%d%H%M")), z)
        };
        let fname = format!("{}_{}.hwp", w.rid, now.format("%Y%m%d%H%M%S"));
        std::fs::create_dir_all(dir(state)).map_err(|_| Stop::Crash)?;
        std::fs::write(dir(state).join(&fname), &data).map_err(|_| Stop::Crash)?;
        let mut st = Val::Null;
        if w.tg {
            let cap = format!("📄 {} — 17시 발표가 나와 만들었다(경남 강수 지도)", r.name);
            st = Val::Str(match super::send_tg(out, &name, &data, &cap).await {
                Ok(()) => "ok".into(),
                Err(e) => format!("fail: {}", head(&out.mask(&e), 120)),
            });
        }
        patch(
            state,
            &w.rid,
            vec![
                ("state", Val::Str("ready".into())),
                ("file", Val::Str(fname)),
                ("name", Val::Str(name)),
                ("at", at.clone()),
                ("status", Val::Str(String::new())),
                ("tg_st", st),
            ],
        )?;
    }
    Ok(n)
}

/// 파이썬 판 wait_any — 대기 중인 것이 있나(못 읽으면 거짓 — 그 판은 예외로 이번 차례를 건너뛴다).
fn any_waiting(state: &Path) -> bool {
    let _g = WL.lock().unwrap_or_else(PoisonError::into_inner);
    match load(state) {
        Some(Val::Obj(o)) => {
            for (_, v) in &o {
                let Val::Obj(x) = v else { return false };
                if get(x, "state") == Some(&Val::Str("waiting".into())) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

/// 1분 스케줄러(파이썬 판 `_reports_tick` — 켠 지 1분 뒤부터 1분마다, 걸린 것이 있을 때만). `secs` 는 운영에서 60.
pub fn start(out: Arc<Outbound>, state: PathBuf, secs: u64) {
    tokio::spawn(async move {
        let start = tokio::time::Instant::now() + Duration::from_secs(secs);
        let mut every = tokio::time::interval_at(start, Duration::from_secs(secs));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            every.tick().await;
            if any_waiting(&state) {
                tick(out.clone(), state.clone()).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &str) -> Val {
        cpyjson::loads(t).unwrap()
    }

    #[test]
    fn indent_like_python() {
        // json.dumps(d, ensure_ascii=False, indent=1)
        let mut s = String::new();
        dumps_indent(
            &v(
                r#"{"a": {"state": "waiting", "opts": {}, "x": [1, 2.5, []], "t": "가\"나"}, "b": []}"#,
            ),
            0,
            &mut s,
        );
        assert_eq!(
            s,
            "{\n \"a\": {\n  \"state\": \"waiting\",\n  \"opts\": {},\n  \"x\": [\n   1,\n   2.5,\n   []\n  ],\n  \"t\": \"가\\\"나\"\n },\n \"b\": []\n}"
        );
    }

    #[test]
    fn fromiso_narrow() {
        let t = |s: &str| fromiso(s).map(|d| d.to_string());
        assert_eq!(
            t("2026-07-01T16:05:07").as_deref(),
            Some("2026-07-01 16:05:07")
        );
        assert_eq!(
            t("2026-07-01 16:05").as_deref(),
            Some("2026-07-01 16:05:00")
        );
        assert_eq!(t("2026-07-01가16").as_deref(), Some("2026-07-01 16:00:00"));
        assert_eq!(t("2026-07-01").as_deref(), Some("2026-07-01 00:00:00"));
        for bad in [
            "2026-07-01T16:05:07.5",
            "20260701",
            "2026-07-01T24:00",
            "2026-02-30",
            "x",
        ] {
            assert_eq!(t(bad), None, "{bad}");
        }
    }

    #[test]
    fn plan_skips_what_python_would_crash_on() {
        let now = fromiso("2026-07-03T12:00:00").unwrap();
        let (purge, waits) = plan(
            &v(r#"{"weather": {"state": "waiting", "until": "2026-07-03T18:30:00", "opts": {}, "tg": true},
                   "daily": {"state": "ready", "at": "2026-07-01T17:00:00", "since": "x"},
                   "gif": {"state": "fail", "at": "", "since": "2026-07-03T00:00:00"}}"#),
            now,
        )
        .unwrap();
        assert_eq!(purge, ["daily"]);
        assert_eq!(waits.len(), 1);
        assert!(waits[0].tg);
        for bad in [
            r#"[1]"#,
            r#"{"a": 1}"#,
            r#"{"a": {"state": "ready"}}"#,
            r#"{"a": {"state": "ready", "at": "2026-07-01T17:00:00.5"}}"#,
            r#"{"weather": {"state": "waiting"}}"#,
            r#"{"meeting": {"state": "waiting", "until": "2026-07-03T18:30:00"}}"#,
            r#"{"weather": {"state": "waiting", "until": "2026-07-03T18:30:00", "opts": [1]}}"#,
        ] {
            assert!(plan(&v(bad), now).is_none(), "{bad}");
        }
    }
}
