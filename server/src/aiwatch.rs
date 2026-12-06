//! AI 기준 근접 알림 — 파이썬 판 app/aiwatch.py 의 5분 일(`run`) · 시험 발송(`POST /api/ai/alert-test`) · 설정(`/api/settings/ai-alert`).
//!
//! **기본은 꺼짐 · 갈아타기 전용.** `GN_AIWATCH=1`(정확히 이 글) **과** `GN_WRITE=1` · `GN_AI_WIKI=1` 이 같이 있어야 뜬다.
//! 켜면 5분마다 DB 에 쓴다(`event` · `stage_log` · 설정 `ai_stage_state` · `ai_alert_state` · `ai_alert_last`) — 파이썬 판 스케줄러의
//! `aiwatch` 를 끈 뒤에만(`SKIP_COLLECT=aiwatch,judgewarm`, d14669a 뒤 판). 두 판이 같이 돌면 같은 표에 두 번 적고 알림이 두 번 간다.
//!
//! - 훑기는 근접 목록과 같은 셈(`situation::job_scan` — 파이썬 판 `_scan`). 하천 · 조위 · 산사태 메모리는 Rust 스위치(GN_RIVER · GN_TIDE ·
//!   GN_SAFETY)가 켜졌으면 Rust 메모리, 아니면 파이썬 판에 기계 열쇠(`GN_API_KEY` — 파이썬 판과 같은 값, 환경변수)로 묻는다(손님 쿠키가 없다).
//!   장담 못 하는 차례(위키 증명 · 파이썬 판에 못 물음 · 애매한 꼴)는 **아무것도 쓰지 않고 건너뛴다**(로그).
//! - 텔레그램은 `watch::Tg`(GN_TG_API · GN_TG_TOKEN · GN_TG_CHAT — loopback, 진짜는 GN_TG_LIVE=1 과 글자 그대로의 주소). 없으면 파이썬 판
//!   `ready()` 거짓과 같다. 토큰은 오류 글 · 로그 · DB 에서 가린다.
//! - 설정 읽기 · 쓰기 · 시험 발송은 이 스위치가 켜졌을 때만 Rust 가(그때 '텔레그램 준비'는 Rust 의 것 — 보내는 쪽이 Rust 다).

use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, bail};
use axum::{
    extract::{ConnectInfo, Request, State},
    response::Response,
};
use chrono::NaiveDateTime;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;

use crate::{
    AppState, clock,
    cpyjson::{self, Val},
    db::Db,
    live, proxy, py,
    reports::loads_bytes,
    runtime::to_json_val,
    setting,
    situation::{self, Hit, Scanned},
    watch::{self, set_key},
    wiki::Wiki,
    write::{self, Out},
};

/// 30분 붙듦 · 60분 지움 · 문자 한 통 줄 수 · 6시간 조용하면 사건 닫힘(app/events.py QUIET_H)
const HOLD_S: f64 = 1800.0;
const KEEP_S: f64 = 3600.0;
const MAX_LINES: usize = 10;
const QUIET_S: i64 = 6 * 3600;
const STAGE_RANK: [(&str, i64); 3] = [("긴급대피", 3), ("사전대피", 2), ("통제", 1)];
const STAGE_EMO: [(&str, &str); 3] = [("긴급대피", "🚨"), ("사전대피", "🚶"), ("통제", "🚧")];
const TAIL: &str = "지도에서 I 키(AI 상황판단)로 대상 지구 · 대피장소를 본다. 판단 · 대피명령은 권한자(시장 · 군수) — 기준과의 대조일 뿐이다.";
const TEST_TEXT: &str = "⚠️ 경남 AI 상황판단 — 시험 알림입니다(설정에서 눌렀을 때만 갑니다).";
const NO_KEY: &str =
    "텔레그램 키가 없다 — config/api_keys.txt 의 TELEGRAM_BOT_TOKEN · TELEGRAM_CHAT_ID";

pub static SWITCH: OnceLock<Arc<AiWatch>> = OnceLock::new();

/// 켠 5분 일. 기계 열쇠를 들고 있어 `Debug` 를 붙이지 않는다.
pub struct AiWatch {
    db: Db,
    wiki: Arc<Wiki>,
    up: proxy::Upstream,
    /// 조위 스위치(GN_TIDE=1)가 켜졌으면 그 메모리
    tide: Option<Arc<crate::tide::Tide>>,
    key: Option<String>,
    /// 한 번에 하나(파이썬 판 max_instances=1) — 주기와 시험 문이 겹치지 않게
    busy: tokio::sync::Mutex<()>,
}

// ── 켜기 ────────────────────────────────────────────────────────────

/// 스위치를 읽어 켠다(main — 위키 · 하천 · 감시 스위치를 읽은 뒤).
pub fn start(app: &AppState, writes: bool) -> anyhow::Result<()> {
    let get = |k: &str| std::env::var(k).ok();
    if get("GN_AIWATCH").as_deref() != Some("1") {
        tracing::info!("AI 알림 스위치 꺼짐 — 5분 알림 · AI 알림 설정은 파이썬 판이");
        return Ok(());
    }
    let db = watch::need("GN_AIWATCH", live::demo(), app.db.clone(), writes)?;
    let wiki = crate::wiki::SWITCH
        .get()
        .cloned()
        .context("GN_AIWATCH=1 은 GN_AI_WIKI=1(위키 붙이기)과 같이 켠다")?;
    let key = live::key(&get, "GN_API_KEY")?;
    let tg = watch::tg_init(&get)?;
    if tg.is_some_and(|t| t.live) && get("GN_PARITY_KICK").as_deref() == Some("1") {
        bail!("GN_PARITY_KICK=1 은 시험용 — 진짜 텔레그램(GN_TG_LIVE)과 같이 켜지 않는다");
    }
    let every = match get("GN_AIWATCH_EVERY")
        .as_deref()
        .unwrap_or("300")
        .parse::<u64>()
    {
        Ok(n) => n,
        Err(_) => bail!("GN_AIWATCH_EVERY 는 초(정수)"),
    };
    tracing::warn!(
        telegram = tg.is_some(),
        machine_key = key.is_some(),
        "AI 알림 스위치 켜짐(GN_AIWATCH=1) — 5분마다 사건 · 단계 이력을 Rust 가 쓴다, 파이썬 판 aiwatch 는 꺼져 있어야 한다(SKIP_COLLECT=aiwatch)"
    );
    let a = Arc::new(AiWatch {
        db,
        wiki,
        up: app.up.clone(),
        tide: app.tide.clone(),
        key,
        busy: tokio::sync::Mutex::new(()),
    });
    let _ = SWITCH.set(a.clone());
    if every == 0 {
        tracing::warn!("AI 알림 5분 주기 끔(GN_AIWATCH_EVERY=0) — 시험 문으로만");
        return Ok(());
    }
    // APScheduler interval — 뜬 뒤 첫 차례는 한 주기 뒤. 받는 곳이 server · mix 면 파이썬 판처럼 쉰다
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(every)).await;
            let db = a.db.clone();
            let local = tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
                Ok(setting::origin_local(&db.open()?)?)
            })
            .await;
            match local {
                Ok(Ok(true)) => {
                    a.run().await;
                }
                Ok(Ok(false)) => tracing::info!("받는 곳이 server · mix 라 AI 알림을 쉰다"),
                _ => tracing::warn!("설정을 못 읽어 이번 AI 알림을 건너뛴다"),
            }
        }
    });
    Ok(())
}

/// 시험 문(`GN_PARITY_KICK=1`, live::kick) — 한 번 돌고 끝날 때까지 기다린다.
pub async fn kick() -> bool {
    match SWITCH.get() {
        Some(a) => {
            a.run().await;
            true
        }
        None => false,
    }
}

fn now_ts() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// ── 한 차례(aiwatch.run) ─────────────────────────────────────────────

impl AiWatch {
    /// 파이썬 판 aiwatch.run — 결과 글(로그용)
    pub async fn run(&self) -> &'static str {
        let _one = self.busy.lock().await;
        let at = chrono::Local::now().format("%m.%d %H:%M").to_string();
        let Some(sc) = self.scan().await else {
            return "건너뜀(훑기를 장담 못 함)";
        };
        let sc = Arc::new(sc);
        // _log — 텔레그램과 상관없이
        let (db, s2) = (self.db.clone(), sc.clone());
        let logged = tokio::task::spawn_blocking(move || -> Result<(), String> {
            let mut con = db.open_rw().map_err(|e| e.to_string())?;
            log_round(&mut con, &s2, now_ts(), clock::now())
        })
        .await;
        match logged {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(err = %py::head(&e, 200), "단계 이력 실패"),
            Err(_) => tracing::warn!("단계 이력 실패"),
        }
        let db = self.db.clone();
        let on = tokio::task::spawn_blocking(move || cfg_on(&db.open()?)).await;
        match on {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => return "꺼 둠",
            Ok(Err(e)) => {
                tracing::warn!(err = %e, "AI 알림 설정을 못 읽었다");
                return "설정 오류";
            }
            Err(_) => return "설정 오류",
        }
        let Some(tg) = watch::tg() else {
            return "텔레그램 키 없음";
        };
        let seen = sc.hits.len();
        let res = self.alert(&sc, &at, tg).await;
        let last = match &res {
            Ok(sent) => last_val(&at, *sent, seen, ""),
            Err(e) => {
                let err = py::head(&tg.mask(e), 200).to_owned();
                tracing::warn!(err = %err, "AI 알림 실패");
                last_val(&at, 0, 0, &err)
            }
        };
        let db = self.db.clone();
        let put = tokio::task::spawn_blocking(move || {
            live::put_setting(&db.open_rw()?, "ai_alert_last", &last)
        })
        .await;
        if !matches!(put, Ok(Ok(()))) {
            tracing::warn!("AI 알림 — ai_alert_last 를 쓰지 못했다");
        }
        if res.is_ok() { "보냄" } else { "오류" }
    }

    /// 텔레그램 갈래 — `_diff(ai_alert_state)` · 보내기 · 상태 쓰기. Ok = 보낸 줄 수, Err = 파이썬 판 `str(e)`(가리기 전)
    async fn alert(&self, sc: &Scanned, at: &str, tg: &watch::Tg) -> Result<usize, String> {
        let db = self.db.clone();
        let state = tokio::task::spawn_blocking(move || -> Result<Vec<(String, Val)>, String> {
            let con = db.open().map_err(|e| e.to_string())?;
            state_of(&con, "ai_alert_state")
        })
        .await
        .map_err(|e| e.to_string())??;
        let (new, keep) = diff(&sc.hits, &state, now_ts())?;
        if !new.is_empty() {
            tg.send(&msg(&new, at)?).await?;
        }
        // 보낸 뒤에 기억 — 보내다 실패하면 다음에 다시 시도
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            live::put_setting(&db.open_rw()?, "ai_alert_state", &Val::Obj(keep))
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        Ok(new.len())
    }

    /// 하천 · 조위 · 산사태 메모리를 얻고 훑는다. None = 이번 차례는 건너뛴다(로그).
    async fn scan(&self) -> Option<Scanned> {
        let river = match crate::river::SWITCH.get() {
            Some(r) => crate::river::status_for_meeting(r).and_then(|v| to_json_val(&v)),
            None => self.ask("/api/river").await,
        };
        let safety = match crate::safety::SWITCH.get() {
            Some(s) => {
                let (s, db) = (s.clone(), self.db.clone());
                tokio::task::spawn_blocking(move || s.status(&db.open()?))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .filter(crate::tide::finite)
                    .and_then(|v| to_json_val(&v))
            }
            None => self.ask("/api/safety").await,
        };
        let tide = match &self.tide {
            Some(t) => crate::tide::status_for_meeting(t).and_then(|v| to_json_val(&v)),
            None => self.ask("/api/tide").await,
        };
        let (Some(river), Some(safety), Some(tide)) = (river, safety, tide) else {
            tracing::warn!("AI 알림 — 하천 · 조위 · 산사태 값을 얻지 못해 이번 차례를 건너뛴다");
            return None;
        };
        let (db, w) = (self.db.clone(), self.wiki.clone());
        let job =
            tokio::task::spawn_blocking(move || situation::job_scan(&db, &w, river, safety, tide))
                .await;
        match job {
            Ok(Ok(Some(sc))) => Some(sc),
            Ok(Ok(None)) => {
                tracing::warn!(
                    "AI 알림 — 훑기를 장담 못 해(위키 증명 · 애매한 꼴) 이번 차례를 건너뛴다"
                );
                None
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "AI 알림 — 훑지 못해 이번 차례를 건너뛴다");
                None
            }
            Err(_) => None,
        }
    }

    /// 파이썬 판에 기계 열쇠로 묻기 — 200 · JSON dict 일 때만
    async fn ask(&self, path: &str) -> Option<Value> {
        let (status, body) = proxy::machine_get(&self.up, path, self.key.as_deref()).await?;
        if status != 200 {
            tracing::warn!(
                path,
                status,
                "AI 알림 — 파이썬 판이 답하지 않았다(기계 열쇠 GN_API_KEY?)"
            );
            return None;
        }
        match loads_bytes(&body) {
            Ok(v @ Val::Obj(_)) => to_json_val(&v),
            _ => None,
        }
    }
}

fn last_val(at: &str, sent: usize, seen: usize, err: &str) -> Val {
    cpyjson::obj([
        ("at", cpyjson::s(at)),
        ("sent", cpyjson::int(sent as i64)),
        ("seen", cpyjson::int(seen as i64)),
        ("err", cpyjson::s(err)),
    ])
}

/// `cfg()["on"]` — `{"on": False, **(get_setting("ai_alert", {}) or {})}`. 참인 dict 아닌 값은 파이썬 판 TypeError(Err).
fn cfg_on(con: &Connection) -> anyhow::Result<bool> {
    Ok(match live::setting_val(con, "ai_alert")? {
        Some(Val::Obj(o)) => o
            .iter()
            .rev()
            .find(|(k, _)| k == "on")
            .is_some_and(|(_, v)| v.truthy()),
        Some(v) if v.truthy() => bail!("'{}' object is not a mapping", v.type_name()),
        _ => false,
    })
}

/// `db.get_setting(key, {}) or {}` 를 `_diff` 가 `.items()` 로 도는 값 — 참인 dict 아닌 값은 AttributeError
fn state_of(con: &Connection, key: &str) -> Result<Vec<(String, Val)>, String> {
    match live::setting_val(con, key).map_err(|e| e.to_string())? {
        Some(Val::Obj(o)) => Ok(o),
        Some(v) if v.truthy() => Err(format!(
            "'{}' object has no attribute 'items'",
            v.type_name()
        )),
        _ => Ok(Vec::new()),
    }
}

// ── _diff ───────────────────────────────────────────────────────────

/// 새로 알릴 것 하나 — (상태, (시군, 읍면동, 유형, 단계, 기준)) 와 그 열쇠의 % (`_GAP`)
#[derive(Debug, Clone, PartialEq)]
struct New {
    st: &'static str,
    x: [String; 5],
    pct: Option<Value>,
}

fn rank(st: &str) -> i64 {
    match st {
        "near" => 1,
        "met" => 2,
        _ => 0,
    }
}

/// `RANK.get(v, 0)` — 글이 아니면 0, 묶음은 TypeError
fn rank_of(v: &Val) -> Result<i64, String> {
    match v {
        Val::Str(s) => Ok(rank(s)),
        Val::List(_) | Val::Obj(_) => Err(format!("unhashable type: '{}'", v.type_name())),
        _ => Ok(0),
    }
}

/// `v[i]` — 목록 · 글은 자리, dict 는 KeyError, 나머지는 TypeError
fn index(v: &Val, i: usize) -> Result<Val, String> {
    match v {
        Val::List(l) => l
            .get(i)
            .cloned()
            .ok_or_else(|| "list index out of range".to_owned()),
        Val::Str(s) => s
            .chars()
            .nth(i)
            .map(|c| Val::Str(c.to_string()))
            .ok_or_else(|| "string index out of range".to_owned()),
        Val::Obj(_) => Err(i.to_string()),
        _ => Err(format!("'{}' object is not subscriptable", v.type_name())),
    }
}

/// `ts - v` 의 v(숫자만)
fn minus(ts: f64, v: &Val) -> Result<f64, String> {
    match v {
        Val::Int(s) => s
            .parse::<f64>()
            .map(|x| ts - x)
            .map_err(|_| "int too large".to_owned()),
        Val::Float(f) => Ok(ts - f),
        Val::Bool(b) => Ok(ts - f64::from(u8::from(*b))),
        _ => Err(format!(
            "unsupported operand type(s) for -: 'float' and '{}'",
            v.type_name()
        )),
    }
}

type Diff = (Vec<New>, Vec<(String, Val)>);

/// 파이썬 판 aiwatch._diff — 새로 생겼거나 상태가 올라간 것만. 상태는 보이는 것만 남기고 KEEP_S 지난 것은 지운다.
fn diff(now: &[Hit], state: &[(String, Val)], ts: f64) -> Result<Diff, String> {
    let seen = |k: &str| now.iter().any(|h| h.key == k);
    let mut keep: Vec<(String, Val)> = Vec::new();
    for (k, v) in state {
        if !seen(k) && minus(ts, &index(v, 1)?)? < KEEP_S {
            keep.push((k.clone(), v.clone()));
        }
    }
    let mut new = Vec::new();
    for h in now {
        let old = state.iter().find(|(k, _)| *k == h.key).map(|(_, v)| v);
        if let Some(o) = old.filter(|o| o.truthy())
            && rank_of(&index(o, 0)?)? > rank(h.st)
            && minus(ts, &index(o, 1)?)? < HOLD_S
        {
            // 30분 안에 내려갔다 — 높았던 상태와 그 시각을 그대로 둔다
            set_key(&mut keep, &h.key, o.clone());
            continue;
        }
        let up = match old.filter(|o| o.truthy()) {
            None => true,
            Some(o) => rank(h.st) > rank_of(&index(o, 0)?)?,
        };
        if up {
            new.push(New {
                st: h.st,
                x: h.x.clone(),
                pct: pct_of(now, &h.x),
            });
        }
        set_key(
            &mut keep,
            &h.key,
            Val::List(vec![cpyjson::s(h.st), Val::Float(ts)]),
        );
    }
    Ok((new, keep))
}

/// `_GAP.get(by.get(x), {}).get("pct")` — `by = {x: 열쇠}`(같은 x 는 뒤의 열쇠)
fn pct_of(now: &[Hit], x: &[String; 5]) -> Option<Value> {
    now.iter()
        .rev()
        .find(|h| h.x == *x)
        .and_then(|h| h.pct.clone())
}

// ── _log · events.record ────────────────────────────────────────────

/// 파이썬 판 aiwatch._log — 사건 묶음 · 단계 이력(`events.record`) 다음 `ai_stage_state`. Err 는 아무것도 안 썼거나 사건까지만 쓴 때(파이썬 판과 같은 자리).
fn log_round(
    con: &mut Connection,
    sc: &Scanned,
    ts: f64,
    clock_now: NaiveDateTime,
) -> Result<(), String> {
    let state = state_of(con, "ai_stage_state")?;
    let (new, keep) = diff(&sc.hits, &state, ts)?;
    let hits = sc.hits.iter().any(|h| !h.key.starts_with("stage|"));
    record(con, clock_now, &sc.names, hits, &new).map_err(|e| e.to_string())?;
    live::put_setting(con, "ai_stage_state", &Val::Obj(keep)).map_err(|e| e.to_string())
}

/// `datetime.fromisoformat` 중 시간대 없는 흔한 꼴 — 그 밖은 Err(파이썬 판이 읽을 수도 있다 — PORTING.md)
fn fromiso(t: &str) -> anyhow::Result<NaiveDateTime> {
    for f in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(x) = NaiveDateTime::parse_from_str(t, f) {
            return Ok(x);
        }
    }
    if t.len() == 10
        && let Ok(d) = chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d")
    {
        return Ok(d.and_hms_opt(0, 0, 0).unwrap_or_default());
    }
    bail!("사건 last 를 못 읽었다: {t:?}")
}

/// 열린 사건의 특보 이름 — `set(json.loads(ev["alerts"]))` 가 글만 낼 때(목록 · dict 열쇠 · 글자)
fn old_alerts(raw: &str) -> anyhow::Result<Vec<String>> {
    match cpyjson::loads(raw) {
        Ok(Val::List(l)) => l
            .into_iter()
            .map(|v| match v {
                Val::Str(s) => Ok(s),
                v => bail!("사건 alerts 에 글 아닌 것({})", v.type_name()),
            })
            .collect(),
        Ok(Val::Obj(o)) => Ok(o.into_iter().map(|(k, _)| k).collect()),
        Ok(Val::Str(s)) => Ok(s.chars().map(String::from).collect()),
        _ => bail!("사건 alerts 를 못 읽었다"),
    }
}

fn sql_val(v: &Option<Value>) -> anyhow::Result<rusqlite::types::Value> {
    use rusqlite::types::Value as V;
    Ok(match v {
        None | Some(Value::Null) => V::Null,
        Some(Value::Bool(b)) => V::Integer(i64::from(*b)),
        Some(Value::Number(n)) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => V::Integer(i),
            (None, Some(f)) => V::Real(f),
            _ => bail!("pct 수"),
        },
        Some(Value::String(s)) => V::Text(s.clone()),
        Some(_) => bail!("pct 가 묶음(파이썬 판 sqlite3 오류)"),
    })
}

/// 파이썬 판 events.record — 한 번 훑은 결과를 사건에 적는다 → 열린 사건 번호
fn record(
    con: &mut Connection,
    now: NaiveDateTime,
    names: &[String],
    hits: bool,
    new: &[New],
) -> anyhow::Result<Option<i64>> {
    let at = live::iso(now);
    let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ev: Option<(i64, String, String)> = tx
        .query_row(
            "SELECT id, alerts, last FROM event WHERE end IS NULL ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let eid = if !names.is_empty() || hits {
        match &ev {
            Some((id, alerts, _)) => {
                let mut all: Vec<String> = old_alerts(alerts)?;
                all.extend(names.iter().cloned());
                all.sort();
                all.dedup();
                let v = Val::List(all.into_iter().map(Val::Str).collect());
                tx.execute(
                    "UPDATE event SET last=?, alerts=? WHERE id=?",
                    rusqlite::params![at, v.dumps(), id],
                )?;
                Some(*id)
            }
            None => {
                let v = Val::List(names.iter().cloned().map(Val::Str).collect());
                tx.execute(
                    "INSERT INTO event(start, last, alerts) VALUES(?,?,?)",
                    rusqlite::params![at, at, v.dumps()],
                )?;
                Some(tx.last_insert_rowid())
            }
        }
    } else if let Some((id, _, last)) = &ev
        && (now - fromiso(last)?).num_seconds() >= QUIET_S
    {
        tx.execute("UPDATE event SET end=last WHERE id=?", [id])?;
        tx.commit()?;
        return Ok(None);
    } else {
        ev.as_ref().map(|(id, _, _)| *id)
    };
    if let Some(eid) = eid.filter(|e| *e != 0) {
        let mut ins = tx.prepare(
            "INSERT INTO stage_log(event, at, sigun, emd, fam, stage, st, rule, pct) VALUES(?,?,?,?,?,?,?,?,?)",
        )?;
        for n in new.iter().filter(|n| n.x[2] != "비상단계") {
            ins.execute(rusqlite::params![
                eid,
                at,
                n.x[0],
                n.x[1],
                n.x[2],
                n.x[3],
                n.st,
                n.x[4],
                sql_val(&n.pct)?
            ])?;
        }
    }
    tx.commit()?;
    Ok(eid)
}

// ── _msg ────────────────────────────────────────────────────────────

fn stage_rank(s: &str) -> Result<i64, String> {
    STAGE_RANK
        .iter()
        .find(|(k, _)| *k == s)
        .map(|(_, v)| *v)
        .ok_or_else(|| py::str_repr(s))
}

fn emo_of(s: &str) -> &'static str {
    STAGE_EMO
        .iter()
        .find(|(k, _)| *k == s)
        .map_or("", |(_, v)| *v)
}

/// 파이썬 판 aiwatch._msg — 읍면동마다 한 줄. Err 는 파이썬 판 KeyError 의 `str(e)`(단계가 STAGE_RANK 에 없음 — 대설 기준 등).
fn msg(new: &[New], tm: &str) -> Result<String, String> {
    let stage: Vec<&New> = new.iter().filter(|n| n.x[2] == "비상단계").collect();
    // {(시군, 읍면동): {(유형, 단계): 2 충족 | 1 근접}} — 처음 나온 차례
    #[allow(clippy::type_complexity)]
    let mut by: Vec<((&str, &str), Vec<((&str, &str), i64)>)> = Vec::new();
    for n in new.iter().filter(|n| n.x[2] != "비상단계") {
        let key = (n.x[0].as_str(), n.x[1].as_str());
        let pos = match by.iter().position(|(k, _)| *k == key) {
            Some(p) => p,
            None => {
                by.push((key, Vec::new()));
                by.len() - 1
            }
        };
        let d = &mut by[pos].1;
        let k = (n.x[2].as_str(), n.x[3].as_str());
        let v = if n.st == "met" { 2 } else { 1 };
        match d.iter_mut().find(|(x, _)| *x == k) {
            Some(slot) => slot.1 = slot.1.max(v),
            None => d.push((k, v)),
        }
    }
    // sorted(key=-max(STAGE_RANK[단계] * 10 + v)) — 열쇠는 차례대로 세고(첫 KeyError), 정렬은 안정
    let mut keyed = Vec::with_capacity(by.len());
    for (k, d) in by {
        let mut best: Option<i64> = None;
        for ((_, stg), v) in &d {
            let r = stage_rank(stg)? * 10 + v;
            best = Some(best.map_or(r, |b| b.max(r)));
        }
        keyed.push((-best.unwrap_or(0), k, d));
    }
    keyed.sort_by_key(|(r, _, _)| *r);
    let mut lines: Vec<String> = stage
        .iter()
        .map(|x| format!("도 비상단계 {} — {}", x.x[1], x.x[4]))
        .collect();
    let mut seen: Vec<&str> = Vec::new();
    for (_, (sg, emd), d) in keyed.iter().take(MAX_LINES) {
        let mut d = d.clone();
        d.sort_by_key(|((_, stg), v)| -(stage_rank(stg).unwrap_or(0) * 10 + v));
        let parts: Vec<String> = d
            .iter()
            .map(|((fam, stg), v)| {
                let e = if seen.contains(stg) {
                    emo_of(stg).to_owned()
                } else {
                    seen.push(stg);
                    format!("{} {stg}", emo_of(stg))
                };
                format!("{fam} {e} {}", if *v == 2 { "충족" } else { "근접" })
            })
            .collect();
        lines.push(format!(
            "{sg} {emd} — {}",
            parts
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    let more = keyed.len() as i64 - MAX_LINES as i64;
    let head = format!(
        "⚠️ 경남 AI 상황판단 — {tm} 기준에 가까워졌거나 넘은 곳 {}곳{}",
        keyed.len(),
        stage
            .first()
            .map_or(String::new(), |x| format!(" · {} 진입", x.x[1]))
    );
    let mut out = vec![head];
    out.extend(lines.iter().map(|x| format!("• {x}")));
    if more > 0 {
        out.push(format!("… 외 {more}곳"));
    }
    out.push(String::new());
    out.push(TAIL.to_owned());
    Ok(out.join("\n"))
}

// ── 경로 ────────────────────────────────────────────────────────────

/// 파이썬 판 aiwatch.status — None 이면 파이썬 판이 500 을 낼 꼴(설정이 dict 아님 · 끝없는 수 · 서로게이트)
fn status(con: &Connection) -> anyhow::Result<Option<Value>> {
    let mut out: Vec<(String, Val)> = vec![("on".into(), Val::Bool(false))];
    match live::setting_val(con, "ai_alert")? {
        Some(Val::Obj(o)) => {
            for (k, v) in o {
                set_key(&mut out, &k, v);
            }
        }
        Some(v) if v.truthy() => return Ok(None),
        _ => {}
    }
    let last = match live::setting_val(con, "ai_alert_last")? {
        Some(v) if v.truthy() => v,
        _ => Val::Obj(Vec::new()),
    };
    set_key(&mut out, "ready", Val::Bool(watch::tg().is_some()));
    set_key(&mut out, "last", last);
    set_key(&mut out, "every_s", cpyjson::int(300));
    Ok(to_json_val(&Val::Obj(out)))
}

/// `GET /api/settings/ai-alert` — 스위치가 켜졌을 때만 경로 표에 붙는다.
pub async fn status_route(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if req.uri().query().is_some() {
        return proxy::send(&app.up, peer, req).await;
    }
    crate::ported::read(app, peer, req, |_, con| {
        Ok(status(con)?.map(|v| crate::ported::json(&v)))
    })
    .await
}

/// `PUT /api/settings/ai-alert`(쓰기 문 안, 판단을 지난 뒤) — `{on}`. None = 쓰기 전에 넘긴다.
pub fn put(on: bool, con: &Connection) -> anyhow::Result<Option<Out>> {
    if on && watch::tg().is_none() {
        return Ok(Some(write::detail(400, NO_KEY)));
    }
    // 쓴 뒤의 답이 파이썬 판 500 꼴이면 쓰기 전에 넘긴다(ai_alert 는 이제 {"on"} 이니 last 만 본다)
    if status_after(con)?.is_none() {
        return Ok(None);
    }
    live::put_setting(con, "ai_alert", &cpyjson::obj([("on", Val::Bool(on))]))?;
    if !on {
        live::put_setting(con, "ai_alert_state", &Val::Obj(Vec::new()))?;
    }
    Ok(status(con)?.map(|v| write::ok(&v)))
}

/// 쓰기 뒤 답을 미리 — ai_alert 가 `{"on": …}` 일 때의 status
fn status_after(con: &Connection) -> anyhow::Result<Option<()>> {
    let last = match live::setting_val(con, "ai_alert_last")? {
        Some(v) if v.truthy() => v,
        _ => Val::Obj(Vec::new()),
    };
    Ok(to_json_val(&last).map(|_| ()))
}

/// `POST /api/ai/alert-test`(쓰기 문 안, 판단을 지난 뒤)
pub async fn test() -> Out {
    let Some(tg) = watch::tg() else {
        return write::detail(400, "텔레그램 키가 없다");
    };
    match tg.send(TEST_TEXT).await {
        Ok(()) => write::ok(&serde_json::json!({"ok": true})),
        Err(e) => write::detail(502, py::head(&tg.mask(&e), 200)),
    }
}

#[cfg(test)]
mod tests;
