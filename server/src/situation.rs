//! GET /api/ai/situation — 파이썬 판 ai.situation + brief(시군 하나의 읍면동 수치 · 우려지역 · 3대 유형 단계 대조 · 전망).
//!
//! 파이썬 판은 이 답을 **자기 API 를 다시 불러**(`ai._get` — emdwin · ante · forecast · alerts · shrt_emd · grid/sigun) 만들고,
//! 그 값을 30초 기억한다. 그 기억이 켜져 있으면 Rust 가 지금 센 값과 파이썬 판의 30초 전 값이 다를 수 있어 같은 답을 장담 못 한다 →
//! 파이썬 판이 `GN_AI_NOCACHE=1` 로 떠서 `state/runtime.json` 에 `ai_nocache: true` 를 적었을 때만 답한다(monitoring rs-judge-support).
//! 자기 호출 여섯은 Rust 가 이미 옮긴 같은 셈(`gridcalc::Asked` · `forecast` · `ai::short_emd` · 특보 스냅숏)을 부른다.
//!
//! 파이썬 판 메모리 값 — 하천(`river._LIVE`) · 조위(`tide._LIVE`) · 산림청 산사태(`safety._LIVE`) — 은 상황판단회의처럼 **파이썬 판에 묻는다**
//! (`GET /api/river` · `/api/tide` · `/api/safety`, 같은 손님 쿠키로 — 그 처리기는 메모리를 그대로 JSON 으로 낸다).
//! Rust 가 그 값을 따로 모으는 스위치(GN_RIVER · GN_TIDE · GN_SAFETY)가 켜져 있으면 두 판의 값이 같다고 말할 수 없어 넘긴다.
//!
//! 위키 스위치(`GN_AI_WIKI=1`) 뒤 — 위키 우려지역 조회(`wiki::lookup`, 판 못 박음) · 판정값 CSV(`wiki::rules`)가 드는 증명을 그대로 쓴다.
//! 넘기는 것: 위 증명 하나라도 못 함 · `base` 쿼리(시험용 다른 서버) · 애매한 `k` · 파이썬 판이 예외를 낼 꼴 · 따라 하기 애매한 값.

mod cond;
mod judge;
mod ladder;
mod landslide;
mod num;
mod report;
mod text;
mod watch;

pub(crate) use judge::meeting_all as judge_meeting_all;
pub use judge::{gauge as judge_gauge, handle as judge};
pub use report::handle as report_handle;
pub(crate) use report::{ask_context, ask_preset, clear_miss};
pub(crate) use text::{py_str, truthy};

use std::{net::SocketAddr, sync::Arc};

use axum::{
    Extension,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method},
    response::Response,
};
use chrono::{Duration, NaiveDateTime};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{
    AppState,
    alertage::{self, Age},
    clock, cpyjson,
    forecast::{self, Have},
    gridcalc::{self, Asked},
    meeting::SIGUN_FULL,
    ported, proxy, query,
    reports::loads_bytes,
    runtime::{self, to_json_val},
    wiki::{
        Wiki,
        lookup::{self, Found, Kind},
        rules::Rules,
        sure_rules,
    },
};
use num::{Num, first_max, opt_json, repr_opt, sum_floats};
pub(crate) use watch::{Hit, Scanned};

/// 파이썬 판 ai.WINDOWS
pub const WINDOWS: [usize; 5] = [1, 3, 12, 24, 48];
const RAIN_SRC: &str = "기상청 고해상도 격자(500m) · 매시 60분 합 + 지금 칸(일강수 증분)";

/// 파이썬 판 ai.FAMILY — 우려지역 유형 → 기준 가족
const FAMILY: [(&str, &[&str]); 5] = [
    (
        "산사태",
        &[
            "산사태",
            "산사태취약지구",
            "급경사지(붕괴위험)",
            "급경사지(위험사면)",
            "태양광(경사지)",
            "태양광(산지)",
            "산지부 복개시설",
            "시특법시설(붕괴우려)",
            "자연재해위험개선지구(붕괴)",
            "소규모시설(농로)",
        ],
    ),
    (
        "하천",
        &[
            "하천변산책로",
            "둔치주차장",
            "세천",
            "소교량",
            "위험저수지, 댐",
        ],
    ),
    (
        "지하공간",
        &["지하차도", "지하시설,지하주차장,지하상가", "반지하주택가"],
    ),
    (
        "침수·해안",
        &[
            "침수우려도로",
            "침수위험",
            "해안가 저지대",
            "해안가 산책로",
            "해일위험",
        ],
    ),
    (
        "야외·기타",
        &["야영장", "낚시터", "수상레져", "기타", "1종", "2종", "3종"],
    ),
];

/// FAMILY_OF.get(유형, "야외·기타")
fn family_of(kind: Option<&str>) -> &'static str {
    kind.and_then(|k| {
        FAMILY
            .iter()
            .find(|(_, ts)| ts.contains(&k))
            .map(|(f, _)| *f)
    })
    .unwrap_or("야외·기타")
}

/// 파이썬 Counter — 처음 나온 차례
fn count<'a>(xs: impl IntoIterator<Item = &'a str>) -> Vec<(&'a str, i64)> {
    let mut out: Vec<(&str, i64)> = Vec::new();
    for x in xs {
        match out.iter_mut().find(|(k, _)| *k == x) {
            Some((_, n)) => *n += 1,
            None => out.push((x, 1)),
        }
    }
    out
}

fn counter_json(c: &[(&str, i64)]) -> Value {
    Value::Object(c.iter().map(|(k, n)| ((*k).to_owned(), json!(n))).collect())
}

// ── 처리기 ──────────────────────────────────────────────────────────

/// (sigun, k) — 파이썬 판 `sigun: str` · `k: float = 1.0` · `base`(있으면 넘김). k 는 짧은 십진 글만(파이썬 float() 의 갈래를 짐작하지 않는다).
fn params(q: Option<&str>) -> Option<(String, f64)> {
    let p = query::params(q, &["sigun", "base", "k"])?;
    if p.contains_key("base") {
        return None;
    }
    let sigun = p.get("sigun")?.clone();
    if sigun.chars().any(char::is_control) {
        return None;
    }
    let k = match p.get("k") {
        None => 1.0,
        Some(s) => {
            let (a, b) = s.split_once('.').unwrap_or((s, "0"));
            let ok =
                |x: &str| !x.is_empty() && x.len() <= 6 && x.bytes().all(|c| c.is_ascii_digit());
            if !ok(a) || !ok(b) {
                return None;
            }
            s.parse::<f64>().ok()?
        }
    };
    // max(0.5, min(2.0, k))
    let k = if 2.0 < k { 2.0 } else { k };
    Some((sigun, if k > 0.5 { k } else { 0.5 }))
}

pub async fn handle(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // 요청을 빌려 기다리지 않게(Body 는 Sync 가 아니다) — 방법 · 머리글 · 쿼리를 떼어 준다
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let query = req.uri().query().map(str::to_owned);
    match answer(&app, &w, peer, method, headers, query.as_deref()).await {
        Some(v) => ported::stamp(ported::json(&v)),
        None => proxy::send(&app.up, peer, req).await,
    }
}

/// GET /api/ai/watch — 파이썬 판 aiwatch.snapshot(쿼리는 보지 않는다 — 있으면 넘긴다)
pub async fn watch_handle(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let got = match req.uri().query() {
        Some(_) => None,
        None => match prepare(&app, peer, method, &headers).await {
            Some((db, mem)) => compute(db, w, mem, "근접 목록", watch::snapshot).await,
            None => None,
        },
    };
    match got {
        Some(v) => ported::stamp(ported::json(&v)),
        None => proxy::send(&app.up, peer, req).await,
    }
}

/// 파이썬 판에 GET 으로 묻기 — 200 · JSON dict 일 때만
async fn ask(app: &AppState, peer: SocketAddr, headers: &HeaderMap, path: &str) -> Option<Value> {
    let (status, body) = proxy::probe(&app.up, peer, headers, path).await?;
    if status != 200 {
        tracing::info!(path, status, "파이썬 판이 답하지 않아 상황판단을 넘긴다");
        return None;
    }
    match loads_bytes(&body) {
        Ok(v @ cpyjson::Val::Obj(_)) => to_json_val(&v),
        _ => None,
    }
}

/// 상황판단 묶음을 Rust 가 셀 수 있는가 — 문(GET · 유효한 접속 · 받는 곳 local) · 파이썬 판이 시간 기억을 껐음(runtime.json) ·
/// 하천 · 조위 · 산사태를 Rust 가 따로 모으지 않음 · 파이썬 판 메모리 값을 물어 얻음
pub(crate) async fn prepare(
    app: &AppState,
    peer: SocketAddr,
    method: Method,
    headers: &HeaderMap,
) -> Option<(crate::db::Db, Mem)> {
    if !ported::allowed(app, method, headers.clone()).await {
        return None;
    }
    prepare_with(app, peer, headers).await
}

/// `prepare` 에서 손님 문을 뺀 것 — 파이썬 판에 묻는 머리는 `headers`(현장 링크는 기계 열쇠)
pub(crate) async fn prepare_with(
    app: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
) -> Option<(crate::db::Db, Mem)> {
    let db = app.db.clone()?;
    // 파이썬 판 없이(GN_NO_PYTHON) — 기억 증명이 필요 없다, 하천 · 산사태 · 조위는 Rust 메모리(켜기가 강제한 스위치)
    if crate::nopy::on() {
        let (river, safety, tide) = crate::nopy::mem().await?;
        return Some((
            db,
            Mem {
                river,
                safety,
                tide,
            },
        ));
    }
    if !runtime::ai_nocache(&db.state) {
        tracing::debug!("파이썬 판이 상황판단 기억을 켠 채라(runtime.json ai_nocache 아님) 넘긴다");
        return None;
    }
    if app.tide.is_some()
        || crate::river::SWITCH.get().is_some()
        || crate::safety::SWITCH.get().is_some()
    {
        return None;
    }
    let mem = Mem {
        river: ask(app, peer, headers, "/api/river").await?,
        safety: ask(app, peer, headers, "/api/safety").await?,
        tide: ask(app, peer, headers, "/api/tide").await?,
    };
    Some((db, mem))
}

/// 위키 증명(판정값 CSV · lookup 판)을 하고 한 읽기 묶음 안에서 `f` — None 이면 넘긴다
pub(crate) async fn compute<F>(
    db: crate::db::Db,
    w: Arc<Wiki>,
    mem: Mem,
    what: &'static str,
    f: F,
) -> Option<Value>
where
    F: FnOnce(&Ctx) -> anyhow::Result<Option<Value>> + Send + 'static,
{
    let job = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Value>> {
        let con = db.open()?;
        let Some(rules) = sure_rules(&w, &con)? else {
            return Ok(None);
        };
        if !w.lookup_ready() {
            return Ok(None);
        }
        let Some(raw) = lookup::Code::read_csv(w.root()) else {
            return Ok(None);
        };
        // 한 읽기 묶음 안에서 — DB 값들이 한 순간의 것이 되게
        let tx = con.unchecked_transaction()?;
        let out = f(&Ctx {
            con: &tx,
            root: w.root(),
            cache: &db.cache,
            rules: &rules,
            raw: &raw,
            mem: &mem,
            asked: Default::default(),
        })?;
        drop(tx);
        Ok(out)
    });
    match job.await {
        Ok(Ok(Some(v))) if !v.to_string().contains(num::NONFINITE) => Some(v),
        Ok(Ok(_)) => None,
        Ok(Err(e)) => {
            tracing::warn!(what, error = %e, "못 셈 — 파이썬 판으로 넘긴다");
            None
        }
        Err(e) => {
            tracing::warn!(what, error = %e, "처리 실패 — 파이썬 판으로 넘긴다");
            None
        }
    }
}

async fn answer(
    app: &AppState,
    w: &Arc<Wiki>,
    peer: SocketAddr,
    method: Method,
    headers: HeaderMap,
    query: Option<&str>,
) -> Option<Value> {
    let (sigun, k) = params(query)?;
    let (db, mem) = prepare(app, peer, method, &headers).await?;
    compute(db, w.clone(), mem, "상황판단", move |cx| {
        Ok(build(cx, &sigun, k)?.map(|(v, _)| v))
    })
    .await
}

/// 5분 알림(`crate::aiwatch`)의 훑기 — 손님 없이 부른다(막는 쪽에서 `spawn_blocking`).
/// 파이썬 판 기억과 견줄 일이 없으므로(그 판 aiwatch 는 꺼져 있다) 판정값 CSV 의 '막 바뀜' · lookup 비우기 시각 증명은 하지 않고
/// 판정값은 지금 읽은 값, lookup 은 옮긴 판(sha256)일 때만. `ai_wiki` 설정이 있으면(다른 폴더) 장담 못 함. None = 이번 차례는 건너뛴다.
pub(crate) fn job_scan(
    db: &crate::db::Db,
    w: &Wiki,
    river: Value,
    safety: Value,
    tide: Value,
) -> anyhow::Result<Option<Scanned>> {
    let con = db.open()?;
    if !Wiki::same_folder(&con)? {
        return Ok(None);
    }
    let Some(rules) = Rules::read(
        w.root(),
        std::time::SystemTime::now(),
        std::time::Duration::ZERO,
    ) else {
        return Ok(None);
    };
    if !lookup::Code::ported_now(w.root()) {
        return Ok(None);
    }
    let Some(raw) = lookup::Code::read_csv(w.root()) else {
        return Ok(None);
    };
    let mem = Mem {
        river,
        safety,
        tide,
    };
    let tx = con.unchecked_transaction()?;
    let out = watch::job(&Ctx {
        con: &tx,
        root: w.root(),
        cache: &db.cache,
        rules: &rules,
        raw: &raw,
        mem: &mem,
        asked: Default::default(),
    })?;
    drop(tx);
    // 끝없는 수(파이썬 판은 그 값을 그대로 셈하거나 DB 에 쓴다 — 같은 꼴을 장담 못 함)
    Ok(out.filter(|sc| {
        !sc.hits.iter().any(|h| {
            h.x.iter().any(|t| t.contains(num::NONFINITE))
                || h.pct
                    .as_ref()
                    .is_some_and(|p| p.to_string().contains(num::NONFINITE))
        })
    }))
}

/// 파이썬 판 메모리 값(물어 얻은 JSON)
pub(crate) struct Mem {
    river: Value,
    safety: Value,
    tide: Value,
}

pub(crate) struct Ctx<'a> {
    con: &'a Connection,
    /// 위키 뿌리 — 산사태 위기경보 비율 기준을 위키 글에서 읽는다(`landslide`)
    root: &'a std::path::Path,
    cache: &'a std::path::Path,
    rules: &'a Rules,
    /// 위키 우려지역 CSV 바이트
    raw: &'a [u8],
    mem: &'a Mem,
    /// 한 읽기 묶음 안에서 시군과 상관없는 자기 호출 값(emdwin · ante · 단기예보 시군) — 판정은 시군 열여덟 × 두 번 부른다
    asked: std::cell::RefCell<std::collections::HashMap<&'static str, Option<Value>>>,
}

impl Ctx<'_> {
    /// `what` 의 값을 이 읽기 묶음에서 한 번만 센다(같은 파일 · 같은 DB 순간이라 다시 세도 같다)
    fn once(
        &self,
        what: &'static str,
        f: impl FnOnce() -> anyhow::Result<Option<Value>>,
    ) -> anyhow::Result<Option<Value>> {
        if let Some(v) = self.asked.borrow().get(what) {
            return Ok(v.clone());
        }
        let v = f()?;
        self.asked.borrow_mut().insert(what, v.clone());
        Ok(v)
    }
}

/// 위키 우려지역(파이썬 판 `_lookup()(wiki(), SIGUN_FULL.get(sigun, sigun), kind="all")`) — 파이썬 판이 예외를 낼 꼴이면 None
fn found(cx: &Ctx, sigun: &str) -> Option<Found> {
    let full = SIGUN_FULL
        .iter()
        .find(|(s, _)| *s == sigun)
        .map_or(sigun, |(_, f)| *f);
    lookup::lookup_sites(cx.raw, full, None, Kind::All).ok()
}

// ── 입력 ────────────────────────────────────────────────────────────

/// 특보 스냅숏의 data(파이썬 판 `_get("/api/alerts").get("data") or {}`)와 그 나이 — 모양이 애매하면 None
fn alert_data(con: &Connection) -> anyhow::Result<Option<(Map<String, Value>, Age)>> {
    let Some((v, age)) = alertage::read(con)? else {
        return Ok(None);
    };
    Ok(match to_json_val(&v) {
        Some(Value::Object(o)) => Some((o, age)),
        _ => None,
    })
}

/// 특보 묶음 하나 — 파이썬 판이 이 묶음에서 보는 칸
struct Group<'a> {
    name: &'a str,
    sea: bool,
    siguns: Vec<&'a str>,
    raw: &'a Value,
}

fn groups(data: &Map<String, Value>) -> Option<Vec<Group<'_>>> {
    let list = match data.get("groups") {
        None => return Some(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return None,
    };
    let mut out = Vec::new();
    for g in list {
        let o = g.as_object()?;
        let siguns = match o.get("siguns") {
            None => Vec::new(),
            Some(Value::Array(xs)) => xs.iter().map(Value::as_str).collect::<Option<Vec<_>>>()?,
            Some(_) => return None,
        };
        out.push(Group {
            name: o.get("name")?.as_str()?,
            sea: o.get("sea").is_some_and(text::truthy),
            siguns,
            raw: g,
        });
    }
    Some(out)
}

/// 하천 수위가 이만큼(분) 묵었으면 지금 값이 아니다 — `river` 의 '오래됨' 과 같은 문턱. 그 표시는 받는 순간에 정해져
/// 수집이 멈추면 붙지 않으므로 볼 때마다 잰 시각으로 다시 센다
const RIVER_OLD_MIN: i64 = 90;
/// 이만큼(시간) 넘게 끊긴 관측소는 오래전에 멈춘 곳이라 '받지 못함' 에 적지 않는다(늘 떠 있지 않게)
const RIVER_GONE_H: i64 = 24;

/// 잰 시각이 묵었으면 (그 시각, '14:10' — 다른 날이면 '12.26. 17:10')
fn river_late(s: &Value, now: NaiveDateTime) -> Option<(NaiveDateTime, String)> {
    let t = NaiveDateTime::parse_from_str(s.get("t")?.as_str()?, "%Y%m%d%H%M").ok()?;
    (now - t > Duration::minutes(RIVER_OLD_MIN)).then(|| (t, hm_of(t, now)))
}

/// '14:10' — 다른 날이면 '12.26. 17:10'
fn hm_of(t: NaiveDateTime, now: NaiveDateTime) -> String {
    let same = t.date() == now.date();
    t.format(if same { "%H:%M" } else { "%-m.%-d. %H:%M" })
        .to_string()
}

/// 홍수통제소 자료 자체(`/api/river` 의 at)를 오래 못 받았으면 그 마지막 때. 받은 적이 없으면(at 없음) 줄도 없어 따지지 않는다
fn river_old(st: &Value, now: NaiveDateTime) -> Option<String> {
    let at = st.get("at")?.as_str()?;
    let t = NaiveDateTime::parse_from_str(at, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    (now - t > Duration::minutes(RIVER_OLD_MIN)).then(|| hm_of(t, now))
}

/// 파이썬 판 river_of — (situation 의 river 값, ladders 가 보는 것). 자료가 없으면 (null, None).
/// 대표는 지금 값이 있는 곳에서 고른다. 하루 안에 끊긴 곳이 더 높은 단계였으면 그 값을 잰 시각과 함께 남기고(`late`),
/// 그 밖에 끊긴 곳은 `gone` 에 이름만 — 한 곳이 늦다고 시군 전체를 모름으로 하지 않는다.
fn river_of(st: &Value, sigun: &str, now: NaiveDateTime) -> Option<(Value, Option<ladder::River>)> {
    let all = st.get("rows")?.as_array()?;
    let mut rows = Vec::new();
    for s in all {
        if s.get("kind")? != "wl" || s.get("sigun").and_then(Value::as_str) != Some(sigun) {
            continue;
        }
        let stage = match s.get("stage") {
            None => -1,
            Some(v) => match Num::of(v)? {
                Num::I(i) => i,
                Num::F(_) => return None,
            },
        };
        if stage < 0 || s.get("name")?.as_str()?.contains("저수지") {
            continue;
        }
        // (s["thr"][0] or 0) < 30
        let thr0 = Num::opt(Some(s.get("thr")?.as_array()?.first()?))?;
        if !Num::I(30).gt(thr0.filter(|t| t.truthy()).unwrap_or(Num::I(0))) {
            continue;
        }
        let gap = Num::opt(s.get("gap"))?;
        rows.push((s, stage, gap));
    }
    // max(rows, key=(stage, -(gap if gap is not None else 99))) — 같으면 앞의 것
    let key = |r: &(&Value, i64, Option<Num>)| (r.1, -(r.2.map_or(99.0, Num::f)));
    let best = |late: bool| {
        rows.iter()
            .filter(|r| river_late(r.0, now).is_some() == late)
            .reduce(|b, r| {
                let (kb, kr) = (key(b), key(r));
                if kr.0 > kb.0 || (kr.0 == kb.0 && kr.1 > kb.1) {
                    r
                } else {
                    b
                }
            })
    };
    let recent = |s: &Value| {
        river_late(s, now).is_some_and(|(t, _)| now - t <= Duration::hours(RIVER_GONE_H))
    };
    let (b, fresh) = match (best(false), best(true)) {
        (None, None) => return Some((Value::Null, None)),
        (Some(b), Some(l)) if l.1 >= 1 && l.1 > b.1 && recent(l.0) => (l, true),
        (Some(b), _) => (b, true),
        (None, Some(l)) => (l, false),
    };
    let (s, stage, _) = *b;
    let late = river_late(s, now).map(|(_, t)| t);
    // 지금 값이 있는 곳이 있을 때만 — 모두 끊겼으면 대표 한 줄로 충분하다
    let gone: Vec<Value> = rows
        .iter()
        .filter(|r| fresh && !std::ptr::eq(r.0, s) && recent(r.0))
        .filter_map(|r| {
            Some(json!({"name": r.0.get("name")?, "late": river_late(r.0, now)?.1, "stage": r.1}))
        })
        .collect();
    let mut dams = Vec::new();
    for d in all {
        if d.get("kind")? == "wl" {
            continue;
        }
        let mine = d.get("sigun").and_then(Value::as_str) == Some(sigun)
            || (d.get("up").is_some_and(text::truthy) && d.get("rise").is_some_and(text::truthy));
        if !mine || d.get("out").is_none_or(Value::is_null) {
            continue;
        }
        let mut m = Map::new();
        for k in ["name", "out", "inf", "rise", "up"] {
            m.insert(k.into(), d.get(k).cloned().unwrap_or(Value::Null));
        }
        if let Some((_, t)) = river_late(d, now) {
            m.insert("late".into(), json!(t));
        }
        dams.push(Value::Object(m));
    }
    let thr: Vec<Option<Num>> = s
        .get("thr")?
        .as_array()?
        .iter()
        .map(|x| Num::opt(Some(x)))
        .collect::<Option<_>>()?;
    let wl = Num::opt(Some(s.get("v")?))?;
    let name = s.get("name")?.as_str()?.to_owned();
    let mut v = json!({"stage": stage, "name": name, "wl": s.get("v")?, "thr": s.get("thr")?, "gap": s.get("gap"),
                   "d1h": s.get("d1h"), "t": s.get("t"), "n": rows.len(), "dams": dams});
    if let Some(t) = &late {
        v["late"] = json!(t);
    }
    if !gone.is_empty() {
        v["gone"] = json!(gone);
    }
    Some((
        v,
        Some(ladder::River {
            stage,
            name,
            wl,
            thr,
            late: late.is_some(),
            old: river_old(st, now).is_some(),
        }),
    ))
}

/// 강수 자료가 이만큼(분) 묵었으면 지금 비가 아니다(정시 격자 한 시간 + 늦은 도착)
const RAIN_OLD_MIN: i64 = 90;

/// 강수 자료가 멈췄으면 '강수 자료를 12.26. 17:10 뒤로 받지 못함' — `tm` 은 emdwin 답의 격자 시각
fn rain_old(tm: &Value, now: NaiveDateTime) -> Option<String> {
    let t = tm.as_str().and_then(gridcalc::fixed)?;
    (now - t > Duration::minutes(RAIN_OLD_MIN))
        .then(|| format!("강수 자료를 {} 뒤로 받지 못함", t.format("%-m.%-d. %H:%M")))
}

/// 강수 자료가 멈췄거나 정시가 빠졌으면 그 글 — 정상이면 비어 있다. `w` 는 emdwin 답(`tm` · `miss`).
/// 판정은 막지 않는다(낮을 수 있다고만 알린다).
fn rain_warn(w: &Value, now: NaiveDateTime) -> Vec<String> {
    let mut out: Vec<String> = rain_old(&w["tm"], now).into_iter().collect();
    // 24시간 안에 빠졌으면 48시간도 빠진 것이라 하나만 적는다
    if let Some((h, n)) = [24, 48].into_iter().find_map(|h| {
        let n = w["miss"][format!("{h}h")].as_i64()?;
        (n > 0).then_some((h, n))
    }) {
        out.push(format!(
            "정시 강수 {h}시간 중 {n}시간 빠짐 — 실제보다 낮을 수 있음"
        ));
    }
    out
}

/// 판정에 쓴 자료 가운데 오래됐거나 빠진 것 모두 — 화면 · 보고 머리에 한 줄로(정상이면 비어 있다)
fn data_warn(w: &Value, age: &Age, have: &Have, river: &Value, now: NaiveDateTime) -> Vec<String> {
    let mut out: Vec<String> = age.miss().into_iter().collect();
    out.extend(rain_warn(w, now));
    out.extend(have.vsrt_miss());
    out.extend(have.short_miss());
    out.extend(river_old(river, now).map(|t| format!("하천 수위를 {t} 뒤로 받지 못함")));
    out
}

/// 파이썬 판 flood_of — river.flood()(높은 단계 · 이른 발표 먼저, 낙동강 위쪽 빼고) 가운데 그 시군 것
fn flood_of(st: &Value, sigun: &str) -> Option<Vec<Value>> {
    let full = SIGUN_FULL
        .iter()
        .find(|(s, _)| *s == sigun)
        .map_or(sigun, |(_, f)| *f);
    let mut fl: Vec<(Num, String, &Value)> = Vec::new();
    for s in st.get("rows")?.as_array()? {
        let fc = s.get("fc");
        if !fc.is_some_and(text::truthy) || s.get("up").is_some_and(text::truthy) {
            continue;
        }
        let fc = fc?;
        // 열쇠 (-lv, at) — at 이 글이 아니면 견주다 TypeError 일 수 있어 넘긴다
        fl.push((
            Num::of(fc.get("lv")?)?,
            fc.get("at")?.as_str()?.to_owned(),
            s,
        ));
    }
    fl.sort_by(|a, b| {
        b.0.f()
            .partial_cmp(&a.0.f())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    let mut out = Vec::new();
    for (_, _, s) in fl {
        let area = match s["fc"].get("area") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(a)) => a.clone(),
            Some(x) if !text::truthy(x) => String::new(),
            Some(_) => return None,
        };
        if s.get("sigun").and_then(Value::as_str) == Some(sigun) || area.contains(full) {
            out.push(s.clone());
        }
    }
    Some(out)
}

/// 파이썬 판 judge.slide_of + _pred_lv — 산림청 예측정보 시군 단계(묵지 않았을 때만 — `landslide::old`)
fn pred_lv(st: &Value, sigun: &str, now: NaiveDateTime) -> Option<Option<Num>> {
    let at = st.get("at")?.as_object()?;
    // slide_of — 정렬은 모든 줄의 lv 를 본다
    let mut xs: Vec<&Value> = st.get("pred")?.as_array()?.iter().collect();
    let mut keyed = Vec::new();
    for x in xs.drain(..) {
        keyed.push((Num::of(x.get("lv")?)?, x));
    }
    keyed.sort_by(|a, b| {
        b.0.f()
            .partial_cmp(&a.0.f())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut p = None;
    for (_, x) in keyed {
        if x.get("sigun")? == sigun && text::truthy(x.get("on")?) {
            p = Some(x);
            break;
        }
    }
    // fcst 도 같은 셈(값은 쓰지 않지만 파이썬 판은 예외를 낼 수 있다)
    let mut fk = Vec::new();
    for x in st.get("fcst")?.as_array()? {
        fk.push((Num::of(x.get("lv")?)?, x));
    }
    fk.sort_by(|a, b| {
        b.0.f()
            .partial_cmp(&a.0.f())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (_, x) in fk {
        if x.get("sigun")? == sigun && text::truthy(x.get("on")?) {
            for k in ["kind", "lv", "at"] {
                x.get(k)?;
            }
            break;
        }
    }
    let lv = match p {
        Some(x) => {
            for k in ["kind", "at"] {
                x.get(k)?;
            }
            Some(x.get("lv")?)
        }
        None => None,
    };
    let got = match at.get("pred") {
        None | Some(Value::Null) => return Some(None),
        Some(Value::String(s)) if s.is_empty() => return Some(None),
        Some(Value::String(s)) => s,
        Some(_) => return None,
    };
    // datetime.fromisoformat — 시간대 없는 'YYYY-MM-DDTHH:MM:SS[.ffffff]' 만
    let t = NaiveDateTime::parse_from_str(got, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    if got.len() != 19 && got.len() != 26 {
        return None;
    }
    if landslide::old(t, now) {
        return Some(None);
    }
    // (sl.get("pred") or {}).get("lv") or 0
    Some(Some(match lv {
        None | Some(Value::Null) => Num::I(0),
        Some(v) => {
            let n = Num::of(v)?;
            if n.truthy() { n } else { Num::I(0) }
        }
    }))
}

// ── 셈 ──────────────────────────────────────────────────────────────

/// 파이썬 dict — 같은 열쇠는 뒤 값, 차례는 처음
fn put<T>(m: &mut Vec<(String, T)>, k: String, v: T) {
    match m.iter_mut().find(|(x, _)| *x == k) {
        Some(slot) => slot.1 = v,
        None => m.push((k, v)),
    }
}

/// 읍면동 한 줄(셈한 것)
struct Emd {
    name: String,
    rain: [Option<Num>; 5],
    m15: Option<Num>,
    fc6h: Option<Num>,
    fc_peak: Option<Num>,
    ante: Option<Num>,
    relay: bool,
    risk: Vec<(&'static str, i64)>,
    ladders: Vec<(&'static str, Vec<Value>)>,
    /// (rule, conds, max_pct)
    sites: Vec<(String, Vec<Value>, Option<i64>)>,
    max_pct: Option<i64>,
    hot: i64,
    json: Map<String, Value>,
}

fn floats(v: Option<&Value>) -> Option<Vec<f64>> {
    match v {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(a)) => a.iter().map(|x| Num::of(x).map(Num::f)).collect(),
        Some(x) if !text::truthy(x) => Some(Vec::new()),
        Some(_) => None,
    }
}

fn strings(v: Option<&Value>) -> Option<Vec<String>> {
    match v {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_owned)).collect(),
        Some(_) => None,
    }
}

/// 파이썬 판 ai.situation + brief — (답, 줄 세운 읍면동들 — 근접 목록이 유형 차례 그대로 쓴다)
fn build(cx: &Ctx, sigun: &str, k: f64) -> anyhow::Result<Option<(Value, Vec<Emd>)>> {
    let o = Opts {
        k,
        basis: "grid",
        add: (0.0, 0.0),
        win: None,
    };
    Ok(build_sit(cx, sigun, &o)?.map(|s| (s.value, s.emds)))
}

/// 파이썬 판 ai.brief(ai.situation(sigun), top=8) — 자유 질문(LLM) 맥락
fn brief8(cx: &Ctx, sigun: &str) -> anyhow::Result<Option<String>> {
    let o = Opts {
        k: 1.0,
        basis: "grid",
        add: (0.0, 0.0),
        win: None,
    };
    Ok(build_sit(cx, sigun, &o)?.and_then(|s| s.brief8))
}

/// ai.situation 의 인자 — 판정(judge)은 AWS 면 기준 · '만약에'(add_h · add_24)도 부른다
struct Opts<'a> {
    k: f64,
    basis: &'a str,
    /// (add_h, add_24)
    add: (f64, f64),
    /// 파이썬 판에 물어 얻은 emdwin(basis=aws) — None 이면 Rust 가 센 격자 기준
    win: Option<&'a Value>,
}

/// situation 한 번 — 판정이 다시 대조할 때 쓰는 것까지
struct Sit {
    value: Value,
    /// ai.brief(top=8) — 자유 질문 맥락
    brief8: Option<String>,
    emds: Vec<Emd>,
    night: bool,
    mine: Vec<String>,
    rv: Option<ladder::River>,
    fld_lv: Vec<Num>,
    plv: Option<Num>,
    /// 특보를 언제 확인했나
    age: Age,
    /// 예보를 얼마나 쥐고 있나
    have: Have,
}

fn build_sit(cx: &Ctx, sigun: &str, o: &Opts) -> anyhow::Result<Option<Sit>> {
    let k = o.k;
    let Some(found) = found(cx, sigun).filter(|f| !f.has_none()) else {
        return Ok(None);
    };
    let found = &found;
    let w = match o.win {
        Some(w) => w.clone(),
        None => match cx.once("emdwin", || Asked::emdwin(cx.cache, cx.con))? {
            Some(w) => w,
            None => return Ok(None),
        },
    };
    let rows = w["rows"].as_array().cloned().unwrap_or_default();
    // acc[h] · m15 — {emd: 값}(같은 이름은 뒤 값, 차례는 처음)
    let mut acc: Vec<(String, [Option<Num>; 5])> = Vec::new();
    let mut m15: Vec<(String, Option<Num>)> = Vec::new();
    for r in &rows {
        if r["sig"] != sigun {
            continue;
        }
        let Some(name) = r["emd"].as_str() else {
            return Ok(None);
        };
        let mut v = [None; 5];
        for (i, h) in WINDOWS.iter().enumerate() {
            let Some(x) = Num::opt(r.get(format!("{h}h").as_str())) else {
                return Ok(None);
            };
            v[i] = x;
        }
        put(&mut acc, name.to_owned(), v);
        let Some(x) = Num::opt(r.get("15m")) else {
            return Ok(None);
        };
        put(&mut m15, name.to_owned(), x);
    }
    let Some(tm) = w["tm"].as_str().map(str::to_owned) else {
        return Ok(None);
    };
    if tm.len() != 12 || !tm.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let Some(now) = gridcalc::fixed(&tm) else {
        return Ok(None);
    };
    let night = text::night(now);

    let an = match cx.once("ante", || Asked::ante(cx.cache, cx.con))? {
        Some(v) => v,
        None => json!({"ok": false, "have": 0, "want": 120, "missing": 120}),
    };
    let mut ante: Vec<(String, Option<Num>)> = Vec::new();
    if an.get("ok").is_some_and(text::truthy) {
        for r in an["rows"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if r["sig"] == sigun {
                let (Some(n), Some(v)) = (r["emd"].as_str(), Num::opt(r.get("mm"))) else {
                    return Ok(None);
                };
                put(&mut ante, n.to_owned(), v);
            }
        }
    }

    let fc = forecast::forecast(cx.con, 6, clock::now(), Some(sigun))?;
    let have = Have::read(cx.con, &fc, clock::now())?;
    let mut fce: Vec<(String, &Value)> = Vec::new();
    for e in fc
        .get("emd_sigun")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if e.get("sigun").and_then(Value::as_str) == Some(sigun) {
            let Some(n) = e["emd"].as_str() else {
                return Ok(None);
            };
            put(&mut fce, n.to_owned(), e);
        }
    }
    let Some(labels) = strings(fc.get("labels")) else {
        return Ok(None);
    };

    let Some((al, age)) = alert_data(cx.con)? else {
        return Ok(None);
    };
    let Some(gs) = groups(&al) else {
        return Ok(None);
    };
    let mine: Vec<String> = gs
        .iter()
        .filter(|g| g.siguns.contains(&sigun))
        .map(|g| g.name.to_owned())
        .collect();
    let pend: Vec<Value> = match al.get("pending") {
        None => Vec::new(),
        Some(Value::Array(a)) => {
            let mut out = Vec::new();
            for p in a {
                let Some(o) = p.as_object() else {
                    return Ok(None);
                };
                if o.get("sigun").and_then(Value::as_str) == Some(sigun) {
                    out.push(p.clone());
                }
            }
            out
        }
        Some(_) => return Ok(None),
    };

    let Some((rv_json, rv)) = river_of(&cx.mem.river, sigun, clock::now()) else {
        return Ok(None);
    };
    let Some(fld) = flood_of(&cx.mem.river, sigun) else {
        return Ok(None);
    };
    let Some(fld_lv) = fld
        .iter()
        .map(|s| Num::of(&s["fc"]["lv"]))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let Some(plv) = pred_lv(&cx.mem.safety, sigun, clock::now()) else {
        return Ok(None);
    };

    // 단기예보(초단기 6시간 뒤 — 내일 24시까지)
    let start = (now
        .date()
        .and_hms_opt(chrono::Timelike::hour(&now), 0, 0)
        .unwrap_or(now)
        + Duration::hours(labels.len() as i64))
    .format("%Y%m%d%H")
    .to_string();
    let sh = match crate::ai::short_emd(cx.con, sigun, &start, clock::now())? {
        Some(v) => v,
        None => return Ok(None),
    };
    let Some(sh_labels) = strings(sh.get("labels")) else {
        return Ok(None);
    };
    let sh_emd = sh.get("emd").and_then(Value::as_object);

    let rules = cx.rules;
    let r = |k: &str| rules.get(k);
    let mut by_emd: Vec<(&str, Vec<&lookup::Site>)> = Vec::new();
    for s in &found.sites {
        let e = Found::field(s, "읍면동").unwrap_or_default();
        match by_emd.iter_mut().find(|(k, _)| *k == e) {
            Some((_, v)) => v.push(s),
            None => by_emd.push((e, vec![s])),
        }
    }
    let empty = Vec::new();
    let mut emds = Vec::new();
    for (name, rain) in &acc {
        let f = fce.iter().find(|(n, _)| n == name).map(|(_, e)| *e);
        let Some(d0) = floats(f.and_then(|f| f.get("d"))) else {
            return Ok(None);
        };
        let mut d: Vec<f64> = d0.iter().map(|v| py_round1(v * k)).collect();
        let sd0 = match sh_emd.and_then(|m| m.get(name)) {
            None => Vec::new(),
            Some(v) => match floats(Some(v)) {
                Some(x) => x,
                None => return Ok(None),
            },
        };
        let mut sd: Vec<f64> = sd0.iter().map(|v| py_round1(v * k)).collect();
        let (add_h, add_24) = o.add;
        if (add_h != 0.0 || add_24 != 0.0) && !d.is_empty() {
            // 만약에 — 앞으로 24시간(있는 만큼) 매시간 더하기
            let al: Vec<f64> = d.iter().chain(&sd).copied().collect();
            let n = al.len().min(24);
            let al: Vec<f64> = al
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    py_round1(
                        v + if i < n {
                            add_h + add_24 / n as f64
                        } else {
                            0.0
                        },
                    )
                })
                .collect();
            sd = al[d.len()..].to_vec();
            d = al[..d.len()].to_vec();
        }
        let (mut run, mut best) = (0i64, 0i64);
        let need = r("하천_통제_시우량") as f64;
        for v in &d {
            run = if *v >= need { run + 1 } else { 0 };
            best = best.max(run);
        }
        let fget = |key: &str| f.and_then(|f| f.get(key));
        let fc6h = if d.is_empty() {
            match Num::opt(fget("sum")) {
                Some(x) => x,
                None => return Ok(None),
            }
        } else {
            Some(sum_floats(&d).round1())
        };
        let fc_peak = if d.is_empty() {
            match Num::opt(fget("peak")) {
                Some(x) => x,
                None => return Ok(None),
            }
        } else {
            first_max(&d).map(Num::F)
        };
        let fc_run30 = (!d.is_empty()).then_some(best);
        let an_v = ante.iter().find(|(n, _)| n == name).and_then(|(_, v)| *v);
        let m15v = m15.iter().find(|(n, _)| n == name).and_then(|(_, v)| *v);
        let mut row = Map::new();
        let rain_json: Map<String, Value> = WINDOWS
            .iter()
            .zip(rain)
            .map(|(h, v)| (format!("{h}h"), opt_json(*v)))
            .collect();
        row.insert("emd".into(), json!(name));
        row.insert("rain".into(), Value::Object(rain_json));
        row.insert("m15".into(), opt_json(m15v));
        row.insert("fc6h".into(), opt_json(fc6h));
        row.insert("fc_peak".into(), opt_json(fc_peak));
        row.insert("fc_hours".into(), json!(d));
        row.insert("fc_labels".into(), json!(labels));
        row.insert("fc_run30".into(), json!(fc_run30));
        row.insert("ante".into(), opt_json(an_v));
        let (mut eh, mut el) = (Vec::new(), Vec::new());
        if !d.is_empty() && !sd.is_empty() {
            eh = d.iter().chain(&sd).copied().collect::<Vec<f64>>();
            el = labels
                .iter()
                .chain(&sh_labels)
                .cloned()
                .collect::<Vec<String>>();
            row.insert("eta_hours".into(), json!(eh));
            row.insert("eta_labels".into(), json!(el));
            let pick = |want: &dyn Fn(&str) -> bool| -> Vec<f64> {
                sd.iter()
                    .zip(&sh_labels)
                    .filter(|(_, l)| want(l))
                    .map(|(v, _)| *v)
                    .collect()
            };
            let today = sum_floats(&pick(&|l| !l.contains(' '))).round1();
            let tomorrow = sum_floats(&pick(&|l| l.starts_with("내일"))).round1();
            row.insert(
                "later".into(),
                json!({"today": today.json(), "tomorrow": tomorrow.json()}),
            );
        }
        let z = |x: Option<Num>| x.filter(|v| v.truthy()).unwrap_or(Num::I(0));
        let (r1, r3, r24) = (z(rain[0]), z(rain[1]), z(rain[3]));
        let cbs = (r1.ge(Num::I(r("긴급재난문자_1시간")))
            && r3.ge(Num::I(r("긴급재난문자_3시간"))))
            || r1.ge(Num::I(r("긴급재난문자_1시간_단독")));
        let relay = r1.ge(Num::I(r("상황전파_1시간"))) || r24.ge(Num::I(r("상황전파_일")));
        row.insert("cbs".into(), json!(cbs));
        row.insert("relay".into(), json!(relay));
        let here = by_emd
            .iter()
            .find(|(e, _)| e == name)
            .map_or(&empty, |(_, v)| v);
        let fam = count(here.iter().map(|s| family_of(Found::field(s, "유형"))));
        row.insert("risk".into(), counter_json(&fam));
        let (hours, hl): (&[f64], &[String]) = if !eh.is_empty() {
            (&eh, &el)
        } else {
            (&d, &labels)
        };
        let inp = ladder::Input {
            rain: *rain,
            m15: m15v,
            fc_peak,
            fc_run30: fc_run30.map(Num::I),
            hours,
            labels: hl,
        };
        let Some(lad) = ladder::ladders(
            &inp,
            rules,
            night,
            &mine,
            age.late,
            rv.as_ref(),
            &fld_lv,
            plv,
        ) else {
            return Ok(None);
        };
        let lad: Vec<(&'static str, Vec<Value>)> = lad
            .into_iter()
            .filter(|(k, _)| fam.iter().any(|(f, n)| f == k && *n != 0))
            .collect();
        row.insert(
            "ladders".into(),
            Value::Object(
                lad.iter()
                    .map(|(k, v)| ((*k).to_owned(), json!(v)))
                    .collect(),
            ),
        );
        // 산사태 지구 대피기준 — Counter(대피기준).most_common()(같은 수는 처음 나온 차례)
        let mut rules_n = count(
            here.iter()
                .filter(|s| family_of(Found::field(s, "유형")) == "산사태")
                .map(|s| Found::field(s, "대피기준").unwrap_or_default()),
        );
        rules_n.sort_by_key(|x| std::cmp::Reverse(x.1));
        let mut sites = Vec::new();
        let mut sites_json = Vec::new();
        for (rule, n) in rules_n {
            let get = |win: usize| WINDOWS.iter().position(|h| *h == win).and_then(|i| rain[i]);
            let Some((prog, pct)) = cond::site_prog(rule, get) else {
                return Ok(None);
            };
            let check: Vec<&str> = ["토양함수", "예보", "선행"]
                .into_iter()
                .filter(|x| rule.contains(x))
                .collect();
            sites_json
                .push(json!({"rule": rule, "n": n, "conds": prog, "max_pct": pct, "check": check}));
            sites.push((rule.to_owned(), prog, pct));
        }
        let max_pct = sites.iter().map(|s| s.2.unwrap_or(0)).max();
        row.insert("sites".into(), json!(sites_json));
        row.insert("max_pct".into(), json!(max_pct));
        let order = |st: &str| match st {
            "met" => 3,
            "near" => 2,
            _ => 0,
        };
        let hot = lad
            .iter()
            .flat_map(|(_, v)| v)
            .map(|c| order(c["st"].as_str().unwrap_or("")))
            .max()
            .unwrap_or(0);
        row.insert("hot".into(), json!(hot));
        emds.push(Emd {
            name: name.clone(),
            rain: *rain,
            m15: m15v,
            fc6h,
            fc_peak,
            ante: an_v,
            relay,
            risk: fam,
            ladders: lad,
            sites,
            max_pct,
            hot,
            json: row,
        });
    }
    // sort(key=(-hot, -(max_pct or -1), -(3h or 0))) — 안정 정렬
    let key = |e: &Emd| {
        let mp = e.max_pct.filter(|x| *x != 0).unwrap_or(-1);
        (
            -e.hot,
            -mp,
            -(e.rain[1].filter(|v| v.truthy()).map_or(0.0, Num::f)),
        )
    };
    emds.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        ka.0.cmp(&kb.0)
            .then(ka.1.cmp(&kb.1))
            .then(ka.2.partial_cmp(&kb.2).unwrap_or(std::cmp::Ordering::Equal))
    });
    let zmax = |f: &dyn Fn(&Emd) -> Option<Num>| -> Num {
        emds.iter()
            .map(|e| f(e).filter(|v| v.truthy()).unwrap_or(Num::I(0)))
            .reduce(Num::max)
            .unwrap_or(Num::I(0))
    };
    let (r3max, fcmax, pkmax) = (
        zmax(&|e| e.rain[1]),
        zmax(&|e| e.fc6h),
        zmax(&|e| e.fc_peak),
    );

    // outlook 입력 — alert_times · 예비특보 · 단기예보(시군 대표)
    let Some((al_t, pd_t)) = watch::outlook_inputs(&gs, &pend, sigun) else {
        return Ok(None);
    };
    let mut short: [text::Short; 2] = [None, None];
    for (i, today) in [true, false].into_iter().enumerate() {
        let what = if today { "shrt_today" } else { "shrt_tomorrow" };
        let Some(j) = cx.once(what, || Asked::shrt_sigun(cx.cache, cx.con, today))? else {
            continue;
        };
        let tmfc = j.get("tmfc").cloned().unwrap_or(Value::Null);
        for row in j["rows"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if row.get("kind").and_then(Value::as_str) == Some("gn")
                && row.get("max").is_some_and(|m| !m.is_null())
                && row["sigun"] == sigun
            {
                let Some(m) = Num::of(&row["max"]) else {
                    return Ok(None);
                };
                short[i] = Some((m, tmfc.clone()));
            }
        }
    }
    let Some(ol) = text::outlook(
        &al_t,
        &pd_t,
        [&short[0], &short[1]],
        r3max,
        fcmax,
        pkmax,
        now,
        &age,
        &have,
    ) else {
        return Ok(None);
    };

    // 도 비상단계(ai.do_stage(groups) — 사람이 바꾼 값 포함) — /api/ai/sigunstage 의 do 와 같은 셈
    let local = chrono::Local::now().naive_local();
    let Some(stages) = crate::wiki::stage::sigun_stages(cx.con, rules, local)? else {
        return Ok(None);
    };
    let stage = stages["do"].clone();

    let Some(tide_row) = text::tide_of(&cx.mem.tide, sigun) else {
        return Ok(None);
    };
    let tide_txt = match &tide_row {
        None => None,
        Some(t) => match text::tide_text(
            t,
            (have.n > 0).then_some((have.n, fcmax)),
            cx.mem.tide.get("spring"),
        ) {
            Some(x) => x,
            None => return Ok(None),
        },
    };
    let risk_total = count(
        found
            .sites
            .iter()
            .map(|s| family_of(Found::field(s, "유형"))),
    );
    let src_basis = lookup::SOURCE_BASIS;
    let full = SIGUN_FULL
        .iter()
        .find(|(s, _)| *s == sigun)
        .map_or(sigun, |(_, f)| *f);
    let mut wiki = vec![
        format!("[[{full}]] (산사태 위험지역)"),
        "[[통제·대피 기준]]".into(),
        "[[시군 상황관리반 행동매뉴얼]]".into(),
        "[[대피명령 길라잡이]]".into(),
        "[[위기경보와 비상단계]]".into(),
        "[[재난문자 송출기준]]".into(),
        "[[재난문자 표준문안]]".into(),
    ];
    if tide_row.as_ref().is_some_and(text::truthy) {
        wiki.push("[[고조정보 4단계와 대조기 해안침수]]".into());
    }
    let cbs_rule = format!(
        "1시간 {}㎜ + 3시간 {}㎜ 동시, 또는 1시간 {}㎜",
        r("긴급재난문자_1시간"),
        r("긴급재난문자_3시간"),
        r("긴급재난문자_1시간_단독")
    );
    let relay_rule = format!(
        "시간당 {}㎜ · 일 {}㎜",
        r("상황전파_1시간"),
        r("상황전파_일")
    );
    let ante_out: Map<String, Value> = ["ok", "have", "want", "missing", "from", "to"]
        .into_iter()
        .map(|k| (k.to_owned(), an.get(k).cloned().unwrap_or(Value::Null)))
        .collect();
    let emd_json: Vec<Value> = emds.iter().map(|e| Value::Object(e.json.clone())).collect();
    let mut out = json!({
        "sigun": sigun, "tm": tm, "night": night, "pred_lv": opt_json(plv), "rain_src": RAIN_SRC, "basis": o.basis,
        "fc_tmfc": fc.get("tmfc").cloned().unwrap_or(Value::Null), "k": k, "shrt_tmfc": sh.get("tmfc").cloned().unwrap_or(Value::Null),
        "ante": ante_out, "alerts": mine, "pending": pend, "stage": stage, "river": rv_json, "flood": fld, "outlook": ol.json(),
        "tide": tide_txt, "risk_total": counter_json(&risk_total), "emd": emd_json,
        "rules": {"cbs": format!("{cbs_rule}(기상청 긴급재난문자)"),
                  "relay": format!("시간당 {}㎜ 이상 또는 일강우 {}㎜ 이상 → 시군 재난상황실 유선 전파, 우려지역 통제·사전대피 여부 판단",
                                   r("상황전파_1시간"), r("상황전파_일")),
                  "principle": "사전대피는 예보, 긴급대피는 실황 · 일몰 전 사전대피 · 그 유형 우려지역에만 적용"},
        "limits": [
            "지구 좌표가 없어 읍면동 안 가장 많이 온 격자(500m)로 견준다 — 지구 강우의 상한",
            format!("초단기 예보 시우량은 {}㎜ 에서 막혀 온다 — 50·55㎜/h 예보 조건은 '모름'", Num::F(ladder::RN1_CAP).g()),
            "토양함수 · 침수심 · 제방 만수위 · 교량 수위 · 댐 수위는 여기 없다. 산림청 산사태 예측정보는 시군 단위 주의보 · 경보만 받는다(예비경보 · 예측 시간은 못 가린다) — 따로 확인(하천 수위는 홍수통제소 원시값을 연결했다)",
            "기준 N% · 남은 ㎜ · 넘는 시각은 가장 먼 조건 기준이다 — 넘는 시각은 예보 시우량을 지금 누적에 더한 것이라 창에서 빠지는 옛 비는 빼지 않아 실제보다 이를 수 있다",
            "조위 단계는 해양조사원 고조정보다 — 폭풍해일 특보와 다른 체계이고, 호우와 만조의 겹침은 나란히 보일 뿐 판정하지 않는다(위키에 기준이 없다)",
            "전망(높음 · 주의 · 낮음)은 특보 · 단기예보 · 초단기를 묶은 참고다 — 새 발표일수록 무겁고, 지금 비가 같은 말을 하면 시간이 지나도 깎지 않는다. 위키 기준 대조 · 비상단계는 바꾸지 않는다",
            "목록에 없다고 위험이 없는 것이 아니다", "대피명령은 시장·군수·구청장 권한(재난안전법 제40조)",
            src_basis,
        ],
        "wiki": wiki,
    });
    let warn = data_warn(&w, &age, &have, &cx.mem.river, clock::now());
    let warn_rain = rain_warn(&w, clock::now());
    if let Some(o) = out.as_object_mut() {
        age.put(o);
        o.insert("fc_n".into(), json!(have.n));
        o.insert("warn".into(), json!(warn));
        o.insert("warn_rain".into(), json!(warn_rain));
    }
    let bf = Brief {
        top: 4,
        sigun,
        tm: &tm,
        night,
        rain_warn: &warn_rain,
        alerts: &mine,
        pending: &pend,
        age: &age,
        have: &have,
        outlook: &ol,
        tide: tide_txt.as_deref(),
        stage: &stage,
        risk_total: &risk_total,
        relay_rule: &relay_rule,
        emds: &emds,
        river: &rv_json,
        flood: &fld,
        cbs: &out["emd"],
    };
    let Some(b) = brief(&bf) else {
        return Ok(None);
    };
    // 자유 질문(LLM) 맥락은 ai.brief(top=8) — 답 JSON 에는 넣지 않는다
    let brief8 = brief(&Brief { top: 8, ..bf });
    out["brief"] = json!(b);
    Ok(Some(Sit {
        value: out,
        brief8,
        emds,
        night,
        mine,
        rv,
        fld_lv,
        plv,
        age,
        have,
    }))
}

fn py_round1(x: f64) -> f64 {
    crate::py::round1(x)
}

struct Brief<'a> {
    /// 읍면동 몇 줄까지(파이썬 판 top — 답은 4, 자유 질문 맥락은 8)
    top: usize,
    sigun: &'a str,
    tm: &'a str,
    night: bool,
    rain_warn: &'a [String],
    alerts: &'a [String],
    pending: &'a [Value],
    age: &'a Age,
    have: &'a Have,
    outlook: &'a text::Outlook,
    tide: Option<&'a str>,
    stage: &'a Value,
    risk_total: &'a [(&'a str, i64)],
    relay_rule: &'a str,
    emds: &'a [Emd],
    river: &'a Value,
    flood: &'a [Value],
    cbs: &'a Value,
}

/// 파이썬 판 ai.brief(top)
fn brief(s: &Brief) -> Option<String> {
    const STL: [(&str, &str); 4] = [
        ("met", "충족"),
        ("near", "근접(70%↑)"),
        ("unknown", "모름"),
        ("no", "아님"),
    ];
    let t = s.tm;
    let mut out = vec![format!(
        "■ {} — {}.{}. {}:{} 실황 기준{}",
        s.sigun,
        &t[4..6],
        &t[6..8],
        &t[8..10],
        &t[10..12],
        if s.night {
            " · 취약시간대(21~06시)"
        } else {
            ""
        }
    )];
    out.extend(s.rain_warn.iter().map(|x| format!("※ {x}")));
    let al = if s.alerts.is_empty() {
        "없음".to_owned()
    } else {
        s.alerts.join(", ")
    };
    let pd = if s.pending.is_empty() {
        String::new()
    } else {
        let names: Option<Vec<&str>> = s.pending.iter().map(|p| p.get("name")?.as_str()).collect();
        format!(" · 예비 {}", names?.join(", "))
    };
    out.push(format!("특보: {}", s.age.text(&format!("{al}{pd}"))));
    out.push(s.outlook.text());
    if let Some(t) = s.tide.filter(|t| !t.is_empty()) {
        out.push(t.to_owned());
    }
    if text::truthy(s.stage) {
        out.push(text::do_text(s.stage)?);
    }
    let mut rt: Vec<&(&str, i64)> = s.risk_total.iter().collect();
    rt.sort_by_key(|x| std::cmp::Reverse(x.1));
    out.push(format!(
        "우려지역(위키): {}",
        rt.iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect::<Vec<_>>()
            .join(" · ")
    ));
    let relay: Vec<&str> = s
        .emds
        .iter()
        .filter(|e| e.relay)
        .map(|e| e.name.as_str())
        .collect();
    out.push(format!(
        "상황전파 기준({}): {}",
        s.relay_rule,
        if relay.is_empty() {
            "없음".into()
        } else {
            relay.join(", ")
        }
    ));
    let cbs: Vec<&str> = s
        .cbs
        .as_array()?
        .iter()
        .filter(|e| e["cbs"].as_bool() == Some(true))
        .filter_map(|e| e["emd"].as_str())
        .collect();
    out.push(format!(
        "재난문자 기준(실황): {}",
        if cbs.is_empty() {
            "없음".into()
        } else {
            cbs.join(", ")
        }
    ));
    out.push(text::river_text(s.river, s.flood)?);
    for e in s.emds.iter().take(s.top) {
        let mut hit = Vec::new();
        for (fam, cs) in &e.ladders {
            for c in cs {
                let st = c["st"].as_str()?;
                if st != "met" && st != "near" {
                    continue;
                }
                let stl = STL.iter().find(|(k, _)| *k == st).map(|(_, v)| *v)?;
                let g = ladder::gap_text(c)?;
                let tail = if g.is_empty() {
                    String::new()
                } else {
                    format!(" ({g})")
                };
                hit.push(format!(
                    "{fam} {} '{}' {stl}{tail}",
                    c["stage"].as_str()?,
                    c["rule"].as_str()?
                ));
            }
        }
        let an = e
            .ante
            .map_or(String::new(), |a| format!(" · 선행 5일 {}", a.g()));
        let fc = match e.fc6h {
            Some(f) => format!(
                "앞으로 {}h {}(최대 {}/h)",
                s.have.hours(),
                f.repr(),
                repr_opt(e.fc_peak)
            ),
            None => "앞으로 6h 예측 자료 없음".to_owned(),
        };
        let risk = e
            .risk
            .iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(format!(
            "· {} — 1h {} · 3h {} · 24h {} · 15분 {}{an} · {fc} · 우려지역 {}",
            e.name,
            repr_opt(e.rain[0]),
            repr_opt(e.rain[1]),
            repr_opt(e.rain[3]),
            e.m15.map_or("자료 없음".to_owned(), Num::repr),
            if risk.is_empty() {
                "없음".to_owned()
            } else {
                risk
            }
        ));
        if !hit.is_empty() {
            out.push(format!("   넘음/근접: {}", hit.join("; ")));
        }
        if !e.sites.is_empty() {
            // max(sites, key=max_pct or 0) — 같으면 앞의 것
            let b = e.sites.iter().reduce(|a, b| {
                if b.2.unwrap_or(0) > a.2.unwrap_or(0) {
                    b
                } else {
                    a
                }
            })?;
            let conds: Option<Vec<String>> =
                b.1.iter()
                    .map(|p| {
                        Some(format!(
                            "{} {}/{}㎜ {}%",
                            p["label"].as_str()?,
                            repr_opt(Num::opt(p.get("now"))?),
                            Num::of(&p["mm"])?.g(),
                            repr_opt(p["pct"].as_i64().map(Num::I))
                        ))
                    })
                    .collect();
            out.push(format!(
                "   산사태 지구 대피기준(원문 '{}'): {}",
                b.0,
                conds?.join(" · ")
            ));
        }
    }
    Some(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_like_python_or_pass() {
        let p = |q: &str| params(Some(q));
        assert_eq!(p("sigun=%EC%B0%BD%EC%9B%90"), Some(("창원".into(), 1.0)));
        assert_eq!(p("sigun=a&k=1.5"), Some(("a".into(), 1.5)));
        assert_eq!(p("sigun=a&k=3"), Some(("a".into(), 2.0)));
        assert_eq!(p("sigun=a&k=0.1"), Some(("a".into(), 0.5)));
        assert_eq!(p("sigun=&x=1"), Some((String::new(), 1.0)));
        for bad in [
            "",
            "k=1",
            "sigun=a&base=http://x",
            "sigun=a&k=1e0",
            "sigun=a&k=abc",
            "sigun=a&k=.5",
            "sigun=a&k=1.",
            "sigun=a&k=-1",
            "sigun=a&sigun=b",
            "sigun=%FF",
            "sigun=a%0A",
            "sigun=a&k=%201",
        ] {
            assert_eq!(p(bad), None, "{bad}");
        }
    }

    #[test]
    fn nocache_flag_from_runtime_json() {
        let dir = std::env::temp_dir().join(format!("gn-sit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let write = |extra: &str| {
            std::fs::write(
                dir.join("runtime.json"),
                format!(
                    r#"{{"v": 1, "at": {now}, "reports_busy": 0, "collecting": true, "demo": false, "snap": null,
                        "state": "/s", "snaps_dir": "/s/snaps", "snaps_job": null{extra}}}"#
                ),
            )
            .unwrap();
        };
        write("");
        assert!(!runtime::ai_nocache(&dir), "옛 판(칸 없음)");
        write(r#", "ai_nocache": false"#);
        assert!(!runtime::ai_nocache(&dir));
        write(r#", "ai_nocache": 1"#);
        assert!(!runtime::ai_nocache(&dir), "참 bool 만");
        write(r#", "ai_nocache": true"#);
        assert!(runtime::ai_nocache(&dir));
        std::fs::remove_file(dir.join("runtime.json")).unwrap();
        assert!(!runtime::ai_nocache(&dir), "파일 없음");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    /// 수위 — 끊긴 관측소의 값을 '지금 정상' 으로 쓰지 않는다. 지금 값이 있는 곳에서 고르고, 끊긴 곳은 이름으로 남긴다
    #[test]
    fn river_uses_stations_that_still_answer() {
        let wl = |name: &str, stage: i64, gap: f64, t: &str| {
            json!({"kind": "wl", "sigun": "진주", "name": name, "stage": stage, "gap": gap, "t": t, "v": 2.1, "d1h": 0.0,
                   "thr": [3.0, 4.0, 5.0, 6.0]})
        };
        let st = |rows: Vec<Value>| json!({"at": "2026-12-26T17:00:00", "rows": rows});
        let now = t("2026-12-26 17:20");
        // 다 받은 때 — 단계 · 여유로 고르고 새 칸이 붙지 않는다(정상일 때 그대로)
        let ok = st(vec![
            wl("가교", 0, 2.0, "202612261700"),
            wl("나교", 0, 0.5, "202612261710"),
        ]);
        let (v, r) = river_of(&ok, "진주", now).unwrap();
        assert_eq!(v["name"], "나교");
        assert!(v.get("late").is_none() && v.get("gone").is_none());
        let r = r.unwrap();
        assert!(!r.late && !r.old);
        // 여유가 가장 적던 곳이 3시간 전에 끊김 — 지금 값이 있는 곳을 대표로, 끊긴 곳은 gone 에
        let part = st(vec![
            wl("가교", 0, 2.0, "202612261700"),
            wl("나교", 0, 0.5, "202612261410"),
        ]);
        let (v, _) = river_of(&part, "진주", now).unwrap();
        assert_eq!(v["name"], "가교");
        assert_eq!(
            v["gone"],
            json!([{"name": "나교", "late": "14:10", "stage": 0}])
        );
        // 끊긴 곳이 주의보였으면 놓지 않는다 — 언제 값인지 붙여 남긴다
        let high = st(vec![
            wl("가교", 0, 2.0, "202612261700"),
            wl("나교", 2, 0.5, "202612261410"),
        ]);
        let (v, r) = river_of(&high, "진주", now).unwrap();
        assert_eq!(
            (v["name"].as_str(), v["late"].as_str()),
            (Some("나교"), Some("14:10"))
        );
        assert!(r.unwrap().late);
        // 몇 달 전에 멈춘 관측소는 '받지 못함' 에 적지 않는다(늘 떠 있지 않게)
        let dead = st(vec![
            wl("가교", 0, 2.0, "202612261700"),
            wl("나교", 0, 0.5, "202609010000"),
        ]);
        let (v, _) = river_of(&dead, "진주", now).unwrap();
        assert!(v.get("gone").is_none());
        // 통째로 끊김 — 다른 날이면 날짜까지
        let (v, r) = river_of(&ok, "진주", t("2026-12-27 20:00")).unwrap();
        assert_eq!(v["late"], "12.26. 17:10");
        assert!(r.unwrap().old);
        assert_eq!(river_old(&ok, now), None);
        assert_eq!(
            river_old(&ok, t("2026-12-27 20:00")).as_deref(),
            Some("12.26. 17:00")
        );
    }

    /// 강수 · 예보 · 특보 · 수위 가운데 못 받은 것만 적는다 — 다 받은 날은 비어 있다
    #[test]
    fn warn_only_what_is_missing() {
        let now = t("2026-12-26 17:20");
        let w = |tm: &str, h24: i64, h48: i64| json!({"tm": tm, "miss": {"24h": h24, "48h": h48}});
        let fc = json!({"tmfc": "202612261700", "labels": ["18시", "19시", "20시", "21시", "22시", "23시"]});
        let have = Have::of(&fc, Some("2026122614".into()), now);
        let age = |s: &str| Age::new(Some(t(s)), now, 30);
        let rv = json!({"at": "2026-12-26T17:10:00", "rows": []});
        let all = |w: &Value, a: &str, h: &Have| data_warn(w, &age(a), h, &rv, now);
        assert!(all(&w("202612261710", 0, 0), "2026-12-26 17:18", &have).is_empty());
        assert_eq!(
            rain_warn(&w("202612261710", 5, 5), now),
            ["정시 강수 24시간 중 5시간 빠짐 — 실제보다 낮을 수 있음"]
        );
        assert_eq!(
            rain_warn(&w("202612261710", 0, 3), now),
            ["정시 강수 48시간 중 3시간 빠짐 — 실제보다 낮을 수 있음"]
        );
        assert_eq!(
            rain_warn(&w("202612261000", 0, 0), now),
            ["강수 자료를 12.26. 10:00 뒤로 받지 못함"]
        );
        let none = Have::of(&json!({"tmfc": null, "labels": []}), None, now);
        assert_eq!(
            all(&w("202612261710", 0, 0), "2026-12-26 10:00", &none),
            [
                "특보 조회 실패(마지막 확인 12.26. 10:00) — 날씨누리에서 확인",
                "초단기예보를 받지 못함",
                "단기예보를 받지 못함",
            ]
        );
    }

    #[test]
    fn family_and_counter_order() {
        assert_eq!(family_of(Some("세천")), "하천");
        assert_eq!(family_of(Some("모르는 유형")), "야외·기타");
        assert_eq!(family_of(None), "야외·기타");
        assert_eq!(count(["b", "a", "b"]), vec![("b", 2), ("a", 1)]);
    }
}
