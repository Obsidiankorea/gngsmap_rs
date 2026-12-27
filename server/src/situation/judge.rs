//! GET /api/judge · /r/{token}/gauge — 파이썬 판 app/judge.py(상황판단 모드의 지구 한 줄씩 — 위키 우려지역 지구 × 두 강수 기준(기상청 격자 ·
//! AWS 면)의 통제 · 사전대피 · 긴급대피 %) 와 reply.gauge(현장 링크 페이지의 '지금 비와 기준').
//!
//! 판정은 상황판단(`ai.situation`)을 시군마다 두 번(격자 · AWS) 부른 위에 선다 — 그래서 상황판단과 같은 문을 지난다(`prepare` · `compute`:
//! 파이썬 판이 시간 기억을 껐음(runtime.json `ai_nocache`) · 위키 증명 · 하천 · 조위 · 산사태 메모리를 파이썬 판에 물음).
//! 파이썬 판이 메모리에 든 값 가운데 판정이 더 쓰는 것도 **파이썬 판이 이미 내는 경로로 묻는다**(배포된 판에 고칠 것이 없다):
//! - 지구 자리 강수(`/api/ai/emdwin?basis=grid&pts=1` · `basis=aws&pts=1`) — 지구 좌표(`geocode.exact()`)가 파이썬 판 메모리,
//! - AWS 면 읍면동(`/api/ai/emdwin?basis=aws`) — IDW 는 옮기지 않았고, 파이썬 판 기억 `_WIN_CACHE` 의 열쇠에 관측소 값이 없다,
//! - 지구 좌표 목록(`/api/districts/geo` 의 `pos` · `approx`) — 판정 줄의 `pos` · 읍면동 짝짓기(emd_of) · 지역 여건.
//!
//! 지역 여건(`terrain.of`)은 `crate::terrain`. 현장 링크(gauge)는 손님이 로그인하지 않으므로 파이썬 판에 묻는 것을
//! Rust 의 기계 열쇠(`GN_API_KEY` 환경변수 — `X-GN-Key`)로 한다(없으면 넘긴다).
//! 넘기는 것: 위 문 하나라도 못 지남 · 쿼리가 애매함 · 파이썬 판이 예외를 낼 꼴 · 따라 하기 애매한 값.

use std::{collections::HashMap, net::SocketAddr, sync::Arc};

use axum::{
    Extension,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method},
    response::Response,
};
use chrono::{NaiveDateTime, TimeDelta};
use serde_json::{Map, Value, json};

use super::{
    Ctx, Opts, Sit, ask, build_sit, compute, cond, ladder, landslide,
    num::{Num, sum_floats},
    prepare,
    text::{py_str, truthy},
};
use crate::{
    AppState, clock, geocode,
    gridcalc::Asked,
    gridnum::{GEO, hr_xy},
    meeting::{SIGUN_FULL, fmt_g},
    ported, proxy, query, reply, runtime, terrain,
    wiki::{Wiki, rules::Rules},
};

const STAGES: [&str; 3] = ["통제", "사전대피", "긴급대피"];
const FAMS: [&str; 3] = ["산사태", "하천", "지하공간"];
const BUCKETS: [i64; 5] = [50, 70, 80, 90, 100];
/// 파이썬 판 ai.FAMILY 의 열쇠 차례(ladder_list 정렬)
const FAMILY_ORDER: [&str; 5] = ["산사태", "하천", "지하공간", "침수·해안", "야외·기타"];

type Obj = Map<String, Value>;

// ── 쿼리 ────────────────────────────────────────────────────────────

/// 짧은 십진 글(`12` · `1.5`)만 — 지수 · 공백 · 부호 · inf 처럼 파이썬 판(pydantic float)이 달리 읽을 수 있는 것은 None
fn dec(s: &str) -> Option<f64> {
    let (a, b) = s.split_once('.').unwrap_or((s, "0"));
    let ok = |x: &str| !x.is_empty() && x.len() <= 6 && x.bytes().all(|c| c.is_ascii_digit());
    (ok(a) && ok(b)).then(|| s.parse().ok()).flatten()
}

/// 파이썬 `max(lo, min(hi, x))`
fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    let m = if x < hi { x } else { hi };
    if m > lo { m } else { lo }
}

/// 정수 쿼리(series · fresh) — `0` 이나 앞 0 없는 네 자리까지
fn int_q(v: Option<&String>) -> Option<i64> {
    match v {
        None => Some(0),
        Some(s) if s == "0" => Some(0),
        Some(s)
            if !s.is_empty()
                && s.len() <= 4
                && !s.starts_with('0')
                && s.bytes().all(|b| b.is_ascii_digit()) =>
        {
            s.parse().ok()
        }
        Some(_) => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Params {
    sigun: String,
    k: f64,
    add_h: f64,
    add_24: f64,
    series: bool,
    sb: Option<&'static str>,
    min: f64,
    keep: Option<String>,
}

/// 파이썬 판 main.api_judge 의 인자 — 애매하면 None(넘김)
fn params(q: Option<&str>) -> Option<Params> {
    let p = query::params(
        q,
        &[
            "sigun", "k", "add_h", "add_24", "series", "sb", "min", "r", "fresh",
        ],
    )?;
    let sigun = p.get("sigun").cloned().unwrap_or_else(|| "all".into());
    let bad = |s: &str| s.chars().any(char::is_control);
    if bad(&sigun) || p.get("r").is_some_and(|r| bad(r)) {
        return None;
    }
    let f = |k: &str, d: f64| match p.get(k) {
        None => Some(d),
        Some(s) => dec(s),
    };
    int_q(p.get("fresh"))?;
    Some(Params {
        sigun,
        k: clamp(f("k", 1.0)?, 0.5, 3.0),
        add_h: clamp(f("add_h", 0.0)?, 0.0, 100.0),
        add_24: clamp(f("add_24", 0.0)?, 0.0, 500.0),
        series: int_q(p.get("series"))? != 0,
        sb: match p.get("sb").map(String::as_str) {
            Some("grid") => Some("grid"),
            Some("aws") => Some("aws"),
            _ => None,
        },
        min: clamp(f("min", 0.0)?, 0.0, 100.0),
        keep: p.get("r").filter(|r| !r.is_empty()).cloned(),
    })
}

// ── 파이썬 판에 묻는 것 ──────────────────────────────────────────────

/// 판정이 상황판단 밖에서 더 쓰는 파이썬 판 메모리 값
pub(super) struct More {
    /// emdwin(basis=aws) — 상황판단 AWS 기준의 읍면동 값
    win_aws: Value,
    /// 지구 자리 강수(격자 · AWS) — `_pts` (못 받으면 빈 것)
    pg: Obj,
    pa: Obj,
    /// 지역ID → (pos, approx)
    geo: HashMap<String, (Value, bool)>,
}

/// GET 하나 — (상태, JSON). 연결이 안 되면 None
async fn get(
    app: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    path: &str,
) -> Option<(u16, Option<Value>)> {
    let (status, body) = proxy::probe(&app.up, peer, headers, path).await?;
    let v = match crate::reports::loads_bytes(&body) {
        Ok(v) => runtime::to_json_val(&v),
        Err(_) => None,
    };
    Some((status, v))
}

/// `_pts(base, basis)` — 지구 자리 강수. 예외(404 · 500 …)는 빈 것, 200 인데 묶음이 아니면 None(넘김)
async fn pts(app: &AppState, peer: SocketAddr, headers: &HeaderMap, basis: &str) -> Option<Obj> {
    let (st, v) = get(
        app,
        peer,
        headers,
        &format!("/api/ai/emdwin?basis={basis}&pts=1"),
    )
    .await?;
    if st != 200 {
        return Some(Obj::new());
    }
    match v?.get("pts") {
        None | Some(Value::Null) => Some(Obj::new()),
        Some(Value::Object(o)) => Some(o.clone()),
        Some(x) if !truthy(x) => Some(Obj::new()),
        Some(_) => None,
    }
}

async fn more(app: &AppState, peer: SocketAddr, headers: &HeaderMap) -> Option<More> {
    if crate::nopy::on() {
        return more_rust(app.db.clone()?).await;
    }
    let win_aws = ask(app, peer, headers, "/api/ai/emdwin?basis=aws").await?;
    let pg = pts(app, peer, headers, "grid").await?;
    let pa = pts(app, peer, headers, "aws").await?;
    let g = ask(app, peer, headers, "/api/districts/geo").await?;
    let mut geo = HashMap::new();
    for r in g.get("rows")?.as_array()? {
        let id = r.get("id")?.as_str()?.to_owned();
        let pos = r.get("pos")?.clone();
        let approx = r.get("approx")?.as_bool()?;
        geo.insert(id, (pos, approx));
    }
    Some(More {
        win_aws,
        pg,
        pa,
        geo,
    })
}

/// 파이썬 판 없이(GN_NO_PYTHON) — 같은 값을 Rust 가 그 자리에서: AWS 면(IDW) · 지구 자리(`GN_GEOCODE` 메모리의 exact) · 지구 좌표 목록
async fn more_rust(db: crate::db::Db) -> Option<More> {
    let job = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<More>> {
        let con = db.open()?;
        let (Some(geo), Some(exact)) = (geocode::pos_map(&con)?, geocode::exact_points(&con)?)
        else {
            return Ok(None);
        };
        let Some(win_aws) = Asked::emdwin_with(&db.cache, &con, "aws", None)? else {
            return Ok(None);
        };
        // _pts — 예외(404)는 빈 것
        let pts = |basis| -> anyhow::Result<Obj> {
            Ok(Asked::emdwin_with(&db.cache, &con, basis, Some(&exact))?
                .and_then(|v| v.get("pts").and_then(Value::as_object).cloned())
                .unwrap_or_default())
        };
        Ok(Some(More {
            win_aws,
            pg: pts("grid")?,
            pa: pts("aws")?,
            geo,
        }))
    });
    match job.await {
        Ok(Ok(m)) => m,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "판정 — 지구 자리 · AWS 면을 못 셈");
            None
        }
        Err(_) => None,
    }
}

/// 파이썬 판 없이(GN_NO_PYTHON) — 상황판단회의 '특보지역현황'이 쓰는 판정(경남 전체 · 기본 인자).
/// 파이썬 판은 2분 미리 계산(judgewarm)이 채운 기억 `judge._BC` 를 읽었다 — Rust 는 기억이 없으니 그 자리에서 센다.
/// 꺼져 있거나 셀 수 없으면 None(부르는 쪽은 '판정 캐시 없음' 줄로 답한다).
pub(crate) async fn meeting_all(db: crate::db::Db) -> Option<Value> {
    if !crate::nopy::on() {
        return None;
    }
    let w = crate::wiki::SWITCH.get()?.clone();
    let (river, safety, tide) = crate::nopy::mem().await?;
    let mem = super::Mem {
        river,
        safety,
        tide,
    };
    let m = more_rust(db.clone()).await?;
    let p = params(None)?;
    compute(db, w, mem, "회의 판정", move |cx| build(cx, &m, &p)).await
}

// ── 처리기 ──────────────────────────────────────────────────────────

pub async fn handle(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let query = req.uri().query().map(str::to_owned);
    let got = match params(query.as_deref()) {
        Some(p) => answer(&app, &w, peer, method, headers, p).await,
        None => None,
    };
    match got {
        Some(v) => ported::stamp(ported::json(&v)),
        None => proxy::send(&app.up, peer, req).await,
    }
}

async fn answer(
    app: &AppState,
    w: &Arc<Wiki>,
    peer: SocketAddr,
    method: Method,
    headers: HeaderMap,
    p: Params,
) -> Option<Value> {
    let (db, mem) = prepare(app, peer, method, &headers).await?;
    let m = more(app, peer, &headers).await?;
    compute(db, w.clone(), mem, "판정", move |cx| build(cx, &m, &p)).await
}

// ── 셈 ──────────────────────────────────────────────────────────────

fn nul() -> &'static Value {
    &Value::Null
}

fn at<'a>(o: &'a Obj, k: &str) -> &'a Value {
    o.get(k).unwrap_or(nul())
}

/// JSON 칸 → 파이썬 수(없거나 null 이면 None) — 수가 아니면 Err(넘김)
fn n_opt(v: Option<&Value>) -> Result<Option<Num>, ()> {
    Num::opt(v).ok_or(())
}

/// 파이썬 `sum(xs)` — int 는 int 로 더하다 실수가 나오면 실수(3.12+ 보정 합)
fn py_sum(xs: &[Num]) -> Num {
    let mut acc = Num::I(0);
    let mut floats: Vec<f64> = Vec::new();
    let mut in_float = false;
    for x in xs {
        match (in_float, x) {
            (false, Num::I(i)) => acc = acc.add(Num::I(*i)),
            (false, Num::F(f)) => {
                in_float = true;
                floats.push(acc.f());
                floats.push(*f);
            }
            (true, x) => floats.push(x.f()),
        }
    }
    if in_float {
        Num::F(crate::py::sum(floats))
    } else {
        acc
    }
}

/// 파이썬 `max(xs)` — 같으면 앞의 것
fn first_max(xs: impl IntoIterator<Item = Num>) -> Option<Num> {
    xs.into_iter().reduce(|a, b| if b.gt(a) { b } else { a })
}

/// 상황판단 한 번(격자 · AWS) — 판정이 다시 대조할 때 쓰는 것
struct S<'a> {
    sit: &'a Sit,
    rules: &'a Rules,
}

/// 다시 대조할 한 줄 — ai.ladders(row, night, alerts, river, flood, pred_lv)
fn relad(row: &Obj, s: &S, night: bool) -> Result<Vec<(&'static str, Vec<Value>)>, ()> {
    let rain = at(row, "rain");
    let mut r = [None; 5];
    for (i, h) in super::WINDOWS.iter().enumerate() {
        r[i] = n_opt(rain.get(format!("{h}h").as_str()))?;
    }
    let pick = |a: &str, b: &str| -> &Value {
        match row.get(a) {
            Some(v) if truthy(v) => v,
            _ => row.get(b).filter(|v| truthy(v)).unwrap_or(nul()),
        }
    };
    let hours: Vec<f64> = match pick("eta_hours", "fc_hours") {
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::Null => Some(0.0),
                x => Num::of(x).map(Num::f),
            })
            .collect::<Option<_>>()
            .ok_or(())?,
        Value::Null => Vec::new(),
        _ => return Err(()),
    };
    let labels: Vec<String> = match pick("eta_labels", "fc_labels") {
        Value::Array(a) => a
            .iter()
            .map(|x| x.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or(())?,
        Value::Null => Vec::new(),
        _ => return Err(()),
    };
    let inp = ladder::Input {
        rain: r,
        m15: n_opt(row.get("m15"))?,
        fc_peak: n_opt(row.get("fc_peak"))?,
        fc_run30: n_opt(row.get("fc_run30"))?,
        hours: &hours,
        labels: &labels,
    };
    let sit = s.sit;
    ladder::ladders(
        &inp,
        s.rules,
        night,
        &sit.mine,
        sit.age.late,
        sit.rv.as_ref(),
        &sit.fld_lv,
        sit.plv,
    )
    .ok_or(())
}

/// rain.get(f"{w}h") — 수가 아니면 Err
fn rain_get(rain: &Value, w: usize) -> Option<Num> {
    rain.get(format!("{w}h").as_str()).and_then(Num::of)
}

fn rain_ok(rain: &Value) -> Result<(), ()> {
    match rain {
        Value::Object(o) => o
            .values()
            .all(|v| v.is_null() || Num::of(v).is_some())
            .then_some(())
            .ok_or(()),
        _ => Err(()),
    }
}

/// ai.site_prog(rule, lambda w: rain.get(f"{w}h"))
fn site_prog(rule: &str, rain: &Value) -> Result<(Vec<Value>, Option<i64>), ()> {
    rain_ok(rain)?;
    cond::site_prog(rule, |w| rain_get(rain, w)).ok_or(())
}

/// judge._site_row — 별표 4 밖 유형은 그 지구의 시군 기준 하나를 긴급대피 줄로
fn site_row(mut row: Obj, fam: &str, rule: &str) -> Result<Obj, ()> {
    if FAMS.contains(&fam) {
        return Ok(row);
    }
    let Some(p) = site_prog(rule, at(&row, "rain"))?.1 else {
        return Ok(row);
    };
    let st = if p >= 100 {
        "met"
    } else if p >= 70 {
        "near"
    } else {
        "no"
    };
    let line = json!({"stage": "긴급대피", "rule": format!("시군 지구 기준 — {rule}"), "basis": "obs", "st": st,
        "gap": {"pct": p, "parts": [{"label": "지구 기준", "now": null, "need": null, "unit": "%", "pct": p}]}});
    let mut lad = match row.get("ladders") {
        Some(Value::Object(o)) => o.clone(),
        _ => return Err(()),
    };
    lad.insert(fam.into(), json!([line]));
    row.insert("ladders".into(), Value::Object(lad));
    Ok(row)
}

/// judge.at_point — 읍면동 줄 e 를 지구 자리 강수 p 로 바꿔 그 유형 사다리 · 지구 대피기준을 다시 대조
fn at_point(
    e: &Obj,
    p: Option<&Value>,
    s: &S,
    night: bool,
    fam: &str,
    rule: &str,
) -> Result<Obj, ()> {
    let p = match p {
        Some(Value::Object(o)) if !o.is_empty() => o,
        Some(Value::Object(_)) | Some(Value::Null) | None => return site_row(e.clone(), fam, rule),
        Some(_) => return Err(()),
    };
    let Value::Object(er) = at(e, "rain") else {
        return Err(());
    };
    let rain: Obj = er
        .iter()
        .map(|(h, v)| (h.clone(), p.get(h).unwrap_or(v).clone()))
        .collect();
    let rain = Value::Object(rain);
    let mut row = e.clone();
    row.insert("rain".into(), rain.clone());
    row.insert("m15".into(), p.get("15m").unwrap_or(at(e, "m15")).clone());
    let lad = relad(&row, s, night)?;
    let mine = lad
        .into_iter()
        .find(|(f, _)| *f == fam)
        .map_or(Vec::new(), |(_, v)| v);
    row.insert("ladders".into(), json!({fam: mine}));
    let (prog, pct) = site_prog(rule, &rain)?;
    row.insert(
        "sites".into(),
        if prog.is_empty() {
            json!([])
        } else {
            json!([{"rule": rule, "conds": prog, "max_pct": pct}])
        },
    );
    site_row(row, fam, rule)
}

fn lad_of<'a>(e: &'a Obj, fam: &str) -> &'a [Value] {
    e.get("ladders")
        .and_then(|l| l.get(fam))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn gap_of(c: &Value) -> &Value {
    match c.get("gap") {
        Some(g) if truthy(g) => g,
        _ => nul(),
    }
}

/// `(g.get("pct") or 0)` 꼴 — 정수 pct
fn pct_or(g: &Value, d: i64) -> Result<i64, ()> {
    match g.get("pct") {
        None | Some(Value::Null) => Ok(d),
        Some(v) => match Num::of(v) {
            Some(Num::I(0)) => Ok(d),
            Some(Num::I(i)) => Ok(i),
            _ => Err(()),
        },
    }
}

/// judge._best — 그 단계 줄 가운데 (상태, pct) 가 가장 큰 것(같으면 앞의 것)
fn best<'a>(cs: &'a [Value], stage: &str) -> Result<Option<&'a Value>, ()> {
    let o = |st: &str| match st {
        "met" => Ok(3),
        "near" => Ok(2),
        "no" => Ok(1),
        "unknown" => Ok(0),
        _ => Err(()),
    };
    let mut b: Option<(&Value, (i64, i64))> = None;
    for c in cs {
        if c.get("stage").and_then(Value::as_str) != Some(stage) {
            continue;
        }
        let k = (
            o(c.get("st").and_then(Value::as_str).ok_or(())?)?,
            pct_or(gap_of(c), -1)?,
        );
        if b.is_none_or(|(_, bk)| k > bk) {
            b = Some((c, k));
        }
    }
    Ok(b.map(|(c, _)| c))
}

/// judge.pack — 그 유형의 단계별 % · 도달 시각 · 지구 대피기준 % · 강수
fn pack(e: &Obj, fam: &str, rule: &str) -> Result<Obj, ()> {
    let lad = lad_of(e, fam);
    let mut st = Obj::new();
    let mut tops: Vec<Num> = Vec::new();
    for s in STAGES {
        let Some(c) = best(lad, s)? else {
            continue;
        };
        let g = gap_of(c);
        let cst = c.get("st").and_then(Value::as_str).ok_or(())?;
        let met = cst == "met";
        let eta = match g.get("eta") {
            Some(x) if truthy(x) => x,
            _ => nul(),
        };
        let p0 = pct_or(g, 0)?;
        let pct = if met {
            if p0 > 100 { p0 } else { 100 }
        } else {
            p0
        };
        let eta_h = match eta.get("i") {
            None | Some(Value::Null) => Value::Null,
            Some(i) => json!(i.as_i64().ok_or(())? + 1),
        };
        let parts: Vec<Value> = match g.get("parts") {
            Some(Value::Array(ps)) => ps
                .iter()
                .map(|p| {
                    let mut m = Obj::new();
                    for k in ["label", "now", "need", "unit", "pct"] {
                        m.insert(k.into(), p.get(k).cloned().unwrap_or(Value::Null));
                    }
                    Value::Object(m)
                })
                .collect(),
            Some(x) if truthy(x) => return Err(()),
            _ => Vec::new(),
        };
        tops.push(Num::I(pct));
        st.insert(
            s.into(),
            json!({"pct": pct, "met": met, "unk": cst == "unknown", "eta": eta.get("at").cloned().unwrap_or(Value::Null),
                   "eta_h": eta_h, "rule": c.get("rule").ok_or(())?, "partial": g.get("partial").is_some_and(truthy), "parts": parts}),
        );
    }
    // sx = 그 기준 글(strip)이 같은 지구 대피기준 줄
    let mut sx: Option<&Value> = None;
    if let Some(Value::Array(sites)) = e.get("sites") {
        for x in sites {
            let r = match x.get("rule").ok_or(())? {
                Value::String(r) => crate::pyjson::strip(r),
                x if !truthy(x) => "",
                _ => return Err(()),
            };
            if r == rule {
                sx = Some(x);
                break;
            }
        }
    }
    let site = match sx {
        Some(x) => x.get("max_pct").ok_or(())?.clone(),
        None => Value::Null,
    };
    let site_n = n_opt(Some(&site))?;
    // by — 기준별 가장 찬 줄(충족한 단계가 높은 것 먼저, 같으면 % 큰 것)
    let mut by: [Option<(Value, (i64, i64))>; 2] = [None, None];
    for c in lad {
        let cst = c.get("st").and_then(Value::as_str).ok_or(())?;
        if cst == "unknown" {
            continue;
        }
        let met = cst == "met";
        let p = pct_or(gap_of(c), 0)?;
        let pct = if met {
            if p > 100 { p } else { 100 }
        } else {
            p
        };
        let stage = c.get("stage").and_then(Value::as_str).ok_or(())?;
        let k = (
            if met {
                STAGES.iter().position(|x| *x == stage).ok_or(())? as i64
            } else {
                -1
            },
            pct,
        );
        let v = json!({"pct": pct, "stage": stage, "met": met, "rule": c.get("rule").ok_or(())?});
        let i = match c.get("basis").map_or(Some("obs"), Value::as_str) {
            Some("fc") => 0,
            Some("obs") => 1,
            _ => return Err(()),
        };
        if by[i].as_ref().is_none_or(|(_, bk)| k > *bk) {
            by[i] = Some((v, k));
        }
    }
    if let Some(sn) = site_n {
        let take = match &by[1] {
            None => true,
            Some((v, _)) => v["met"] != json!(true) && sn.gt(Num::I(v["pct"].as_i64().ok_or(())?)),
        };
        if take {
            by[1] = Some((
                json!({"pct": site, "stage": "긴급대피", "met": sn.ge(Num::I(100)), "rule": format!("시군 지구 기준 — {rule}")}),
                (0, 0),
            ));
        }
    }
    let [fc, obs] = by.map(|b| b.map_or(Value::Null, |(v, _)| v));
    let rain = at(e, "rain");
    let mut rain3 = Obj::new();
    for k in ["1h", "3h", "24h"] {
        rain3.insert(k.into(), rain.get(k).cloned().unwrap_or(Value::Null));
    }
    let site_parts: Vec<Value> = match sx.and_then(|x| x.get("conds")) {
        Some(Value::Array(cs)) => cs
            .iter()
            .map(|c| json!({"label": c.get("label"), "now": c.get("now"), "need": c.get("mm"), "unit": "㎜", "pct": c.get("pct")}))
            .collect(),
        None | Some(Value::Null) => Vec::new(),
        Some(_) => return Err(()),
    };
    tops.push(site_n.filter(|x| x.truthy()).unwrap_or(Num::I(0)));
    let top = first_max(tops).unwrap_or(Num::I(0));
    let mut out = Obj::new();
    out.insert("fc".into(), fc);
    out.insert("obs".into(), obs);
    out.insert("rain".into(), Value::Object(rain3));
    out.insert("st".into(), Value::Object(st));
    out.insert("site".into(), site);
    out.insert("site_parts".into(), json!(site_parts));
    out.insert("top".into(), top.json());
    Ok(out)
}

/// judge.site_urgent — 시군 지구 대피기준이 지침 긴급대피보다 더 찼으면 그 지구의 긴급대피로
fn site_urgent(v: &mut Obj, rule: &str) -> Result<(), ()> {
    let Some(p) = n_opt(v.get("site"))? else {
        return Ok(());
    };
    let cur = match v.get("st").and_then(|s| s.get("긴급대피")) {
        Some(c) if truthy(c) => n_opt(c.get("pct"))?.unwrap_or(Num::I(-1)),
        _ => Num::I(-1),
    };
    if !p.gt(cur) {
        return Ok(());
    }
    let parts = match v.get("site_parts") {
        Some(x) if truthy(x) => x.clone(),
        _ => json!([]),
    };
    let line = json!({"pct": p.json(), "met": p.ge(Num::I(100)), "unk": false, "eta": null, "eta_h": null,
        "rule": format!("시군 지구 기준 — {rule}"), "partial": false, "parts": parts, "by_site": true});
    match v.get_mut("st") {
        Some(Value::Object(st)) => {
            st.insert("긴급대피".into(), line);
            Ok(())
        }
        _ => Err(()),
    }
}

/// 파이썬 `\s` 글자(str.isspace)
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `re.compile(r"산사태\s*(예보|주의보|경보)\s*발령").search(rule)` 의 묶음 1
fn slide_word(rule: &str) -> Option<&'static str> {
    let mut from = 0;
    while let Some(i) = rule[from..].find("산사태") {
        let start = from + i;
        let rest = rule[start + "산사태".len()..].trim_start_matches(py_space);
        for w in ["예보", "주의보", "경보"] {
            if let Some(r) = rest.strip_prefix(w)
                && r.trim_start_matches(py_space).starts_with("발령")
            {
                return Some(w);
            }
        }
        from = start + "산사태".len();
    }
    None
}

/// '산사태 경보 발령 시' 꼴 기준인데 산림청 자료를 오래 못 받았나 — '발령 없음' 이라고 말할 수 없는 때
fn slide_unk(rule: &str, sl: &Value) -> bool {
    slide_word(rule).is_some() && sl.get("late").is_some_and(truthy)
}

/// judge.slide_site — '산사태 경보 발령 시' 꼴 기준이면 발령 중 100 · 아니면 0
fn slide_site(rule: &str, sl: &Value) -> Result<Option<i64>, ()> {
    let Some(w) = slide_word(rule) else {
        return Ok(None);
    };
    let need = if w == "경보" { 2 } else { 1 };
    let mut lv: Option<Num> = None;
    for k in ["fcst", "pred"] {
        if let Some(x) = sl.get(k).filter(|x| truthy(x)) {
            let v = Num::of(x.get("lv").ok_or(())?).ok_or(())?;
            lv = Some(lv.map_or(v, |a| a.max(v)));
        }
    }
    Ok(Some(if lv.unwrap_or(Num::I(0)).ge(Num::I(need)) {
        100
    } else {
        0
    }))
}

/// `re.compile(r"토양\s*함수[^%]{0,30}?(\d+)\s*%").search(rule)` — ASCII 가 아닌 숫자 글자가 있으면 Err(파이썬 \d 는 유니코드)
fn soil_need(rule: &str) -> Result<Option<i64>, ()> {
    if rule.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return Err(());
    }
    let mut from = 0;
    while let Some(i) = rule[from..].find("토양") {
        let start = from + i;
        from = start + "토양".len();
        let rest = rule[from..].trim_start_matches(py_space);
        let Some(rest) = rest.strip_prefix("함수") else {
            continue;
        };
        let chars: Vec<(usize, char)> = rest.char_indices().collect();
        for k in 0..=30 {
            if k > 0 && chars.get(k - 1).is_none_or(|(_, c)| *c == '%') {
                break;
            }
            let Some(&(b, _)) = chars.get(k) else {
                break;
            };
            let tail = &rest[b..];
            let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() {
                continue;
            }
            if tail[digits.len()..]
                .trim_start_matches(py_space)
                .starts_with('%')
            {
                return digits.parse().map(Some).map_err(|_| ());
            }
        }
    }
    Ok(None)
}

/// judge.soil_site — '토양함수율 90%' 기준을 산림청 예측정보(시군)로
fn soil_site(rule: &str, plv: Option<Num>) -> Result<Value, ()> {
    let Some(need) = soil_need(rule)? else {
        return Ok(Value::Null);
    };
    let key = plv.and_then(|p| match p.f() {
        2.0 => Some(2),
        1.0 => Some(1),
        0.0 => Some(0),
        _ => None,
    });
    let (lo, hi) = match key {
        Some(2) => (Some(100), None),
        Some(1) => (Some(80), Some(100)),
        Some(0) => (None, Some(80)),
        _ => (None, None),
    };
    let st = if plv.is_none() {
        "unknown"
    } else if lo.is_some_and(|l| l >= need) {
        "met"
    } else if hi.is_some_and(|h| h <= need) && key == Some(0) {
        "no"
    } else {
        "check"
    };
    let now = match key {
        Some(2) => json!("100%↑(경보)"),
        Some(1) => json!("80~100%(주의보)"),
        Some(0) => json!("80% 미만(발령 없음)"),
        _ => Value::Null,
    };
    Ok(json!({"need": need, "st": st, "lv": plv.map_or(Value::Null, Num::json), "now": now}))
}

/// 발령은 사흘 · 예측은 하루까지만 발령 중으로 본다 — 받을 때 정한 `on`(`crate::safety` 의 FCST_KEEP_H · PRED_KEEP_H)을 볼 때 다시 센다
const SLIDE_ON_H: [(&str, i64); 2] = [("fcst", 72), ("pred", 24)];

/// judge.slide_of — 그 시군에 지금 걸린 산사태 예보 · 예측(산림청).
/// 둘 다 오래 못 받았으면(또는 받은 적이 없으면) `late` 에 마지막으로 받은 때(없으면 빈 글)를 붙인다 — '발령 없음' 이 아니라 '모름'.
/// 묵었어도 아직 그 안의 발령은 거두지 않는다(그 지구를 목록 아래로 내리지 않는다).
fn slide_of(safety: &Value, sg: &str, now: NaiveDateTime) -> Result<Value, ()> {
    let on = |(k, keep): (&str, i64)| -> Result<Value, ()> {
        let mut xs: Vec<(f64, &Value)> = Vec::new();
        for x in safety.get(k).and_then(Value::as_array).ok_or(())? {
            xs.push((Num::of(x.get("lv").ok_or(())?).ok_or(())?.f(), x));
        }
        xs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, x) in xs {
            if x.get("sigun").ok_or(())? == sg && truthy(x.get("on").ok_or(())?) {
                let gone = x
                    .get("at")
                    .and_then(Value::as_str)
                    .and_then(|t| NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M").ok())
                    .is_some_and(|t| now - t > TimeDelta::hours(keep));
                if gone {
                    continue;
                }
                let g = |k: &str| x.get(k).cloned().ok_or(());
                return Ok(json!({"kind": g("kind")?, "lv": g("lv")?, "at": g("at")?}));
            }
        }
        Ok(Value::Null)
    };
    let [f, p] = SLIDE_ON_H;
    let mut out = json!({"fcst": on(f)?, "pred": on(p)?});
    let got = SLIDE_ON_H.map(|(k, _)| landslide::got(safety, k, now));
    if got.iter().all(|g| g.is_none_or(|(_, late)| late)) {
        let last = got.iter().flatten().map(|(at, _)| *at).max();
        out["late"] = json!(last.unwrap_or("모름"));
    }
    Ok(out)
}

/// judge._ACC — 쌓이는 조건(가로축)의 이름
fn acc_label(label: &str) -> bool {
    ["누적", "일", "12시간", "24시간", "48시간", "선행"]
        .iter()
        .any(|w| label.contains(w))
}

/// judge.plane — 조건 평면 한 점(가로 · 세로 %)과 축 이름. 모르는 조건만 있으면 None
fn plane(lad: &[Value], stage: &str, rule: &Value) -> Result<Option<(Value, Value)>, ()> {
    let c = lad.iter().find(|x| {
        x.get("stage").and_then(Value::as_str) == Some(stage) && x.get("rule") == Some(rule)
    });
    let parts: Vec<&Value> = match c.map(gap_of).and_then(|g| g.get("parts")) {
        Some(Value::Array(ps)) => ps
            .iter()
            .filter(|q| q.get("pct").is_some_and(|p| !p.is_null()))
            .collect(),
        Some(x) if truthy(x) => return Err(()),
        _ => Vec::new(),
    };
    if parts.is_empty() {
        return Ok(None);
    }
    let lab = |q: &Value| -> Result<String, ()> {
        match q.get("label") {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(()),
        }
    };
    let (mut a, mut h) = (Vec::new(), Vec::new());
    for q in parts {
        let l = match q.get("label") {
            Some(Value::String(s)) => s.as_str(),
            Some(x) if !truthy(x) => "",
            None => "",
            Some(_) => return Err(()),
        };
        if acc_label(l) { a.push(q) } else { h.push(q) }
    }
    let mx = |xs: &[&Value]| -> Result<Option<Num>, ()> {
        let ns: Vec<Num> = xs
            .iter()
            .map(|q| Num::of(&q["pct"]).ok_or(()))
            .collect::<Result<_, _>>()?;
        Ok(first_max(ns))
    };
    let (x, y) = (mx(&a)?, mx(&h)?);
    let j = |v: Option<Num>| v.map_or(Value::Null, Num::json);
    let la = a
        .iter()
        .map(|q| lab(q))
        .collect::<Result<Vec<_>, _>>()?
        .join(" · ");
    let lh = h
        .iter()
        .map(|q| lab(q))
        .collect::<Result<Vec<_>, _>>()?
        .join(" · ");
    Ok(Some((json!([j(x.or(y)), j(y.or(x))]), json!([la, lh]))))
}

/// ai.site_area — 지구 원문 대피기준 → 평면의 영역
fn site_area(rule: &str, fam: &str) -> Result<Value, ()> {
    let ax: &[usize] = match fam {
        "산사태" => &[24],
        "지하공간" => &[],
        _ => &[24, 48],
    };
    let mut out: Vec<Value> = Vec::new();
    for g in cond::site_groups(rule).ok_or(())? {
        let ok = g
            .iter()
            .all(|c| matches!(c.win, 1 | 3) || ax.contains(&c.win));
        let fmax = |xs: Vec<f64>| xs.into_iter().reduce(|a, b| if b > a { b } else { a });
        let y = if ok {
            fmax(
                g.iter()
                    .filter(|c| matches!(c.win, 1 | 3))
                    .map(|c| c.mm / c.win as f64)
                    .collect(),
            )
        } else {
            None
        };
        let x = if ok {
            fmax(
                g.iter()
                    .filter(|c| ax.contains(&c.win))
                    .map(|c| c.mm)
                    .collect(),
            )
        } else {
            None
        };
        let t = |v: Option<f64>| v.is_some_and(|v| v != 0.0);
        let kind = if t(x) && t(y) {
            "rect"
        } else if t(x) {
            "vband"
        } else if t(y) {
            "band"
        } else {
            "text"
        };
        let lab = g
            .iter()
            .map(|c| {
                let name = c.label.split('(').next().unwrap_or("");
                let tail = if c.win == 3 {
                    format!("(시간당 {}㎜꼴)", fmt_g(c.mm / 3.0))
                } else {
                    String::new()
                };
                format!("{name} {}㎜{tail}", fmt_g(c.mm))
            })
            .collect::<Vec<_>>()
            .join(" 그리고 ");
        let a =
            json!({"stage": "지구 기준", "note": rule, "kind": kind, "x": x, "y": y, "lab": lab});
        if !out.contains(&a) {
            out.push(a);
        }
    }
    Ok(Value::Array(out))
}

/// `re.search(r"(\d{1,2})$", label)` 의 수 — 끝의 ASCII 숫자 한두 자리
fn tail_hour(label: &str) -> Result<Option<u32>, ()> {
    if label.chars().any(|c| !c.is_ascii() && c.is_numeric()) || label.ends_with('\n') {
        return Err(());
    }
    let d: Vec<char> = label
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect();
    if d.is_empty() {
        return Ok(None);
    }
    let s: String = d.iter().take(2).rev().collect();
    Ok(s.parse().ok())
}

fn nums(v: &Value) -> Result<Vec<Num>, ()> {
    match v {
        Value::Array(a) => a
            .iter()
            .map(|x| match x {
                Value::Null => Err(()),
                x => Num::of(x).ok_or(()),
            })
            .collect(),
        Value::Null => Ok(Vec::new()),
        _ => Err(()),
    }
}

fn strs(v: &Value) -> Result<Vec<Value>, ()> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::Null => Ok(Vec::new()),
        _ => Err(()),
    }
}

/// `x or y or []` 의 목록
fn either<'a>(e: &'a Obj, a: &str, b: &str) -> &'a Value {
    match e.get(a) {
        Some(v) if truthy(v) => v,
        _ => match e.get(b) {
            Some(v) if truthy(v) => v,
            _ => nul(),
        },
    }
}

/// 다시 대조에 드는 칸만 — 파이썬 판 `{**e, …}` 뒤 at_point 가 사다리 · 지구 기준을 새로 세우므로 나머지 칸은 쓰이지 않는다
fn slim(e: &Obj) -> Obj {
    let mut m = Obj::new();
    for k in [
        "rain",
        "m15",
        "fc_peak",
        "fc_run30",
        "fc_hours",
        "fc_labels",
        "eta_hours",
        "eta_labels",
    ] {
        if let Some(v) = e.get(k) {
            m.insert(k.into(), v.clone());
        }
    }
    m
}

/// judge.series_of — 앞으로 시간마다 그 지구의 가장 높은 단계 % · 평면 점 · 강수
fn series_of(e: &Obj, s: &S, fam: &str, rule: &str) -> Result<Value, ()> {
    let fh = nums(either(e, "eta_hours", "fc_hours"))?;
    let fl = strs(either(e, "eta_labels", "fc_labels"))?;
    if fh.is_empty() {
        return Ok(Value::Null);
    }
    let Value::Object(r0) = at(e, "rain") else {
        return Err(());
    };
    let cut30 = Num::I(s.rules.get("하천_통제_시우량"));
    let accs: &[&str] = if fam == "산사태" {
        &["24h"]
    } else {
        &["24h", "48h"]
    };
    let acc = |rn: &Obj| -> Result<Value, ()> {
        let mut xs = Vec::new();
        for h in accs {
            if let Some(v) = n_opt(rn.get(*h))? {
                xs.push(v);
            }
        }
        Ok(first_max(xs).map_or(Value::Null, Num::json))
    };
    let mut pl = vec![json!([acc(r0)?, at(r0, "1h"), at(e, "m15")])];
    let now = pack(e, fam, rule)?;
    let rule0: Vec<(String, Value)> = match &now["st"] {
        Value::Object(st) => STAGES
            .iter()
            .filter_map(|k| st.get(*k).map(|v| ((*k).to_owned(), v["rule"].clone())))
            .collect(),
        _ => return Err(()),
    };
    let mut xy: Vec<(String, Vec<Value>)> =
        rule0.iter().map(|(k, _)| (k.clone(), Vec::new())).collect();
    let mut ax = Obj::new();
    for (i, (st, r)) in rule0.iter().enumerate() {
        let pt = plane(lad_of(e, fam), st, r)?;
        xy[i]
            .1
            .push(pt.as_ref().map_or(Value::Null, |p| p.0.clone()));
        if let Some((_, lab)) = pt {
            ax.insert(st.clone(), lab);
        }
    }
    let mut out: Vec<Value> = Vec::new();
    let mut cum = 0.0f64;
    let r3 = n_opt(r0.get("3h"))?
        .filter(|x| x.truthy())
        .unwrap_or(Num::I(0));
    for i in 0..fh.len() - 1 {
        // v = v or 0
        let v = if fh[i].truthy() { fh[i] } else { Num::I(0) };
        cum += v.f();
        let mut rain = Obj::new();
        for (h, x) in r0 {
            let nv = match n_opt(Some(x))? {
                None => Value::Null,
                Some(x) => Num::F(x.f() + cum).round1().json(),
            };
            rain.insert(h.clone(), nv);
        }
        rain.insert("1h".into(), v.json());
        let lo = i.saturating_sub(2);
        let sl: Vec<f64> = fh[lo..=i].iter().map(|x| x.f()).collect();
        let s3 = sum_floats(&sl).f() + r3.f() * (2i64 - i as i64).max(0) as f64 / 3.0;
        rain.insert("3h".into(), Num::F(s3).round1().json());
        let nxt: Vec<Num> = fh[i + 1..(i + 7).min(fh.len())].to_vec();
        let (mut run, mut bst) = (0i64, 0i64);
        for x in &nxt {
            run = if x.ge(cut30) { run + 1 } else { 0 };
            bst = bst.max(run);
        }
        // str(fl[i]) if i < len(fl) else ""
        let label = match fl.get(i) {
            None => String::new(),
            Some(Value::String(l)) => l.clone(),
            Some(x) => py_str(x).ok_or(())?,
        };
        let night = match tail_hour(&label)? {
            Some(h) => !(6..21).contains(&h),
            None => s.sit.night,
        };
        let mut row = slim(e);
        let jn = |xs: &[Num]| Value::Array(xs.iter().map(|x| x.json()).collect());
        row.insert("fc_hours".into(), jn(&nxt));
        row.insert(
            "fc_labels".into(),
            json!(fl[(i + 1).min(fl.len())..(i + 7).min(fl.len())]),
        );
        row.insert("eta_hours".into(), jn(&fh[i + 1..]));
        row.insert("eta_labels".into(), json!(fl[(i + 1).min(fl.len())..]));
        row.insert(
            "fc_peak".into(),
            first_max(nxt.iter().copied()).map_or(Value::Null, Num::json),
        );
        row.insert("fc_run30".into(), json!(bst));
        pl.push(json!([acc(&rain)?, v.json(), null]));
        let mut pv = rain.clone();
        pv.insert("15m".into(), Value::Null);
        let p = at_point(&row, Some(&Value::Object(pv)), s, night, fam, rule)?;
        out.push(pack(&p, fam, rule)?["top"].clone());
        for (k, (st, r)) in rule0.iter().enumerate() {
            let pt = plane(lad_of(&p, fam), st, r)?;
            xy[k].1.push(pt.map_or(Value::Null, |p| p.0));
        }
    }
    let rule_o: Obj = rule0.into_iter().collect();
    let xy_o: Obj = xy.into_iter().map(|(k, v)| (k, Value::Array(v))).collect();
    Ok(
        json!({"t": fl[..out.len().min(fl.len())], "v": out, "xy": xy_o, "ax": ax, "rule": rule_o, "pl": pl,
              "site": site_area(rule, fam)?}),
    )
}

/// judge.reach_of — 지금 · 예보 끝까지 오를 수 있는 가장 높은 % 의 윗값(문턱 거르기)
fn reach_of(e: &Obj, s: &S, fam: &str, rule: &str) -> Result<Num, ()> {
    let fh: Vec<Num> = nums(either(e, "eta_hours", "fc_hours"))?
        .into_iter()
        .map(|v| if v.truthy() { v } else { Num::I(0) })
        .collect();
    let top0 = Num::of(&pack(e, fam, rule)?["top"]).ok_or(())?;
    if fh.is_empty() {
        return Ok(top0);
    }
    let Value::Object(r0) = at(e, "rain") else {
        return Err(());
    };
    let cut30 = Num::I(s.rules.get("하천_통제_시우량"));
    let (mut run, mut bst) = (0i64, 0i64);
    for x in &fh {
        run = if x.ge(cut30) { run + 1 } else { 0 };
        bst = bst.max(run);
    }
    let total = py_sum(&fh);
    let mut rain = Obj::new();
    for (h, x) in r0 {
        let nv = match n_opt(Some(x))? {
            None => Value::Null,
            Some(x) => x.add(total).round1().json(),
        };
        rain.insert(h.clone(), nv);
    }
    let z = |k: &str| -> Result<Num, ()> {
        Ok(n_opt(r0.get(k))?
            .filter(|x| x.truthy())
            .unwrap_or(Num::I(0)))
    };
    let h1 = first_max(std::iter::once(z("1h")?).chain(fh.iter().copied())).unwrap_or(Num::I(0));
    let threes = (0..fh.len()).map(|i| py_sum(&fh[i..(i + 3).min(fh.len())]));
    let h3 = first_max(std::iter::once(z("3h")?).chain(threes)).unwrap_or(Num::I(0));
    rain.insert("1h".into(), h1.json());
    rain.insert("3h".into(), h3.json());
    let fr = n_opt(e.get("fc_run30"))?
        .filter(|x| x.truthy())
        .unwrap_or(Num::I(0));
    let mut row = slim(e);
    row.insert(
        "fc_peak".into(),
        first_max(fh.iter().copied()).map_or(Value::Null, Num::json),
    );
    row.insert("fc_run30".into(), Num::I(bst).max(fr).json());
    let mut pv = rain;
    pv.insert("15m".into(), at(e, "m15").clone());
    let p = at_point(&row, Some(&Value::Object(pv)), s, true, fam, rule)?;
    let top1 = Num::of(&pack(&p, fam, rule)?["top"]).ok_or(())?;
    Ok(top0.max(top1))
}

/// judge.past_of — 평면의 지난 자취 pp(지금에서 거꾸로 48시간)
fn past_of(sr: Value, hrs: Option<&Value>) -> Result<Value, ()> {
    let Value::Object(mut m) = sr else {
        return Ok(sr);
    };
    let hrs = match hrs {
        Some(Value::Array(a)) if !a.is_empty() => a,
        Some(Value::Array(_)) | Some(Value::Null) | None => return Ok(Value::Object(m)),
        Some(_) => return Err(()),
    };
    let a0 = match m.get("pl").and_then(|p| p.get(0)).and_then(|p| p.get(0)) {
        Some(v) if !v.is_null() => Num::of(v).ok_or(())?,
        _ => return Ok(Value::Object(m)),
    };
    let hs = &hrs[hrs.len().saturating_sub(48)..];
    let mut out = Vec::new();
    let mut cum = 0.0f64;
    for k in (1..hs.len()).rev() {
        cum += match n_opt(Some(&hs[k]))? {
            Some(x) if x.truthy() => x.f(),
            _ => 0.0,
        };
        let left = Num::F(a0.f() - cum).max(Num::I(0)).round1();
        out.push(json!([left.json(), hs[k - 1], null]));
    }
    out.reverse();
    m.insert("pp".into(), Value::Array(out));
    Ok(Value::Object(m))
}

/// judge.emd_of — 위키 표의 읍면동 칸이 화면 읍면동과 다른 지구 → {지구ID: 읍면동}
fn emd_of(
    sg: &str,
    key: &str,
    ds: &[Value],
    names: &[String],
) -> Result<HashMap<String, String>, ()> {
    let hb = &GEO.hr;
    let k = key.replace(' ', "");
    let mut near: Vec<&String> = Vec::new();
    if !k.is_empty() {
        for n in names {
            if (n.starts_with(&k) || k.starts_with(n.as_str())) && !near.contains(&n) {
                near.push(n);
            }
        }
    }
    let mut out = HashMap::new();
    for d in ds {
        let id = d.get("id").and_then(Value::as_str).ok_or(())?;
        let mut e = None;
        if let Some(pos) = d.get("pos").filter(|p| truthy(p)) {
            let (lat, lon) = (
                Num::of(pos.get(0).ok_or(())?).ok_or(())?.f(),
                Num::of(pos.get(1).ok_or(())?).ok_or(())?.f(),
            );
            let (x, y) = hr_xy(lon, lat);
            if !x.is_finite() || !y.is_finite() {
                return Err(());
            }
            let c = x.round_ties_even() as i64 - hb.i0;
            let r = y.round_ties_even() as i64 - hb.j0;
            if (0..hb.h as i64).contains(&r) && (0..hb.w as i64).contains(&c) {
                let id = GEO.memd[r as usize * hb.w + c as usize];
                e = GEO.emd(u64::from(id));
            }
        }
        match e {
            Some(e) if e.sigun == sg && names.contains(&e.name) => {
                out.insert(id.to_owned(), e.name.clone());
            }
            _ if near.len() == 1 => {
                out.insert(id.to_owned(), near[0].clone());
            }
            _ => {}
        }
    }
    Ok(out)
}

/// 판정의 고정 값 — 한 요청 동안 같은 것
struct Job<'a> {
    cx: &'a Ctx<'a>,
    m: &'a More,
    p: &'a Params,
    rows: Vec<crate::contacts::Row>,
    floods: Result<Vec<terrain::Flood>, ()>,
    /// 도 단위 산사태 위기경보 참고 추정의 단계(`landslide::province` 의 level) — 지구 줄마다 곁들인다
    ls_alert: Value,
}

/// judge.rows_of — 시군 하나의 지구 줄들과 격자 기준 상황판단
fn rows_of(j: &Job, sg: &str) -> anyhow::Result<Option<(Vec<Obj>, Sit)>> {
    let cx = j.cx;
    let p = j.p;
    let o = |basis, win| Opts {
        k: p.k,
        basis,
        add: (p.add_h, p.add_24),
        win,
    };
    let Some(g) = build_sit(cx, sg, &o("grid", None))? else {
        return Ok(None);
    };
    let Some(a) = build_sit(cx, sg, &o("aws", Some(&j.m.win_aws)))? else {
        return Ok(None);
    };
    Ok(rows_with(j, sg, g, &a).ok())
}

fn emd_rows(s: &Sit) -> Vec<&Obj> {
    s.emds.iter().map(|e| &e.json).collect()
}

fn rows_with(j: &Job, sg: &str, g: Sit, a: &Sit) -> Result<(Vec<Obj>, Sit), ()> {
    let p = j.p;
    let (sg_, sa) = (
        S {
            sit: &g,
            rules: j.cx.rules,
        },
        S {
            sit: a,
            rules: j.cx.rules,
        },
    );
    // ga = {e["emd"]: e} — 같은 이름은 뒤의 것
    let mut ga: HashMap<&str, &Obj> = HashMap::new();
    for e in emd_rows(a) {
        ga.insert(at(e, "emd").as_str().ok_or(())?, e);
    }
    let (pg, pa) = (&j.m.pg, &j.m.pa);
    let names: Vec<String> = emd_rows(&g)
        .iter()
        .map(|e| at(e, "emd").as_str().map(str::to_owned).ok_or(()))
        .collect::<Result<_, _>>()?;
    let geo = &j.m.geo;
    let ds_all = geocode::districts_of(&j.rows, sg, |rid| {
        geo.get(rid).cloned().unwrap_or((Value::Null, false))
    });
    // 지구 목록에 없는 지구(파이썬 판 메모리와 위키 표가 그 사이 달라짐) — 장담 못 한다
    for (_, ds) in &ds_all {
        for d in ds {
            if !geo.contains_key(d["id"].as_str().unwrap_or_default()) {
                return Err(());
            }
        }
    }
    let mut dist: Vec<(String, Vec<Value>)> = Vec::new();
    let mut put = |k: &str, d: Vec<Value>| match dist.iter_mut().find(|(n, _)| n == k) {
        Some(slot) => slot.1.extend(d),
        None => dist.push((k.to_owned(), d)),
    };
    for (key, ds) in ds_all {
        if names.contains(&key) {
            put(&key, ds);
            continue;
        }
        let at_ = emd_of(sg, &key, &ds, &names)?;
        for d in ds {
            if let Some(n) = d["id"].as_str().and_then(|id| at_.get(id)) {
                let mut d = d.clone();
                d["emd_src"] = json!(key);
                put(n, vec![d]);
            }
        }
    }
    let sl = slide_of(&j.cx.mem.safety, sg, clock::now())?;
    let ls_forest = landslide::forest(&j.cx.mem.safety, sg, clock::now());
    let plv = g.plv;
    let wl = terrain::wl_rows(&j.cx.mem.river);
    let res = j.cx.mem.safety.get("res");
    let res_list: Option<&[Value]> = match res {
        None | Some(Value::Null) => Some(&[]),
        Some(Value::Array(a)) => Some(a.as_slice()),
        Some(x) if !truthy(x) => Some(&[]),
        Some(_) => None,
    };
    let live = terrain::Live {
        floods: &j.floods,
        wl: &wl,
        res: res_list,
    };
    let mut memo: HashMap<String, Value> = HashMap::new();
    let mut ser = |x: &Obj,
                   s: &S,
                   which: &str,
                   d: &Value,
                   at_none: bool,
                   pt: Option<&Value>|
     -> Result<Value, ()> {
        let fam = d["fam"].as_str().ok_or(())?;
        let rule = d["rule"].as_str().ok_or(())?;
        let key = serde_json::to_string(&json!([
            which,
            at(x, "emd"),
            fam,
            rule,
            at_none,
            at(x, "rain"),
            at(x, "m15")
        ]))
        .map_err(|_| ())?;
        let sr = match memo.get(&key) {
            Some(v) => v.clone(),
            None => {
                let v = series_of(x, s, fam, rule)?;
                memo.insert(key, v.clone());
                v
            }
        };
        past_of(sr, pt.and_then(|p| p.get("hrs")))
    };
    let mut out = Vec::new();
    for e in emd_rows(&g) {
        let en = at(e, "emd").as_str().ok_or(())?;
        let Some((_, ds)) = dist.iter().find(|(n, _)| n == en) else {
            continue;
        };
        for d in ds {
            let id = d["id"].as_str().ok_or(())?;
            let fam = d["fam"].as_str().ok_or(())?;
            let rule = d["rule"].as_str().ok_or(())?;
            let mut ea = ga.get(en).copied();
            let eg = at_point(e, pg.get(id), &sg_, g.night, fam, rule)?;
            let mut ea2 = match ea {
                Some(x) => Some(at_point(x, pa.get(id), &sa, a.night, fam, rule)?),
                None => None,
            };
            if lad_of(&eg, fam).is_empty() {
                continue;
            }
            if ea2
                .as_ref()
                .is_some_and(|x| !x.is_empty() && lad_of(x, fam).is_empty())
            {
                ea = None;
                ea2 = None;
            }
            let mut bg = pack(&eg, fam, rule)?;
            let mut ba = match (&ea, &ea2) {
                (Some(_), Some(x)) => Some(pack(x, fam, rule)?),
                _ => None,
            };
            let ss = if fam == "산사태" {
                slide_site(rule, &sl)?
            } else {
                None
            };
            for v in std::iter::once(&mut bg).chain(ba.as_mut()) {
                if let Some(ss) = ss {
                    let t = Num::of(&v["top"]).ok_or(())?;
                    v.insert("site".into(), json!(ss));
                    v.insert("site_slide".into(), json!(true));
                    v.insert("top".into(), t.max(Num::I(ss)).json());
                    if slide_unk(rule, &sl) {
                        // 묵은 '발령 없음' 은 0 이 아니라 모름(묵은 '발령 중' 은 값을 두고 표시만)
                        if ss == 0 {
                            v.insert("site".into(), Value::Null);
                        }
                        v.insert("site_unk".into(), json!(true));
                    }
                }
                site_urgent(v, rule)?;
            }
            let top = |v: &Obj| Num::of(&v["top"]).ok_or(());
            let mut reach = top(&bg)?;
            if let Some(b) = &ba {
                reach = reach.max(top(b)?);
            }
            let min = Num::F(p.min);
            if p.min != 0.0 && !reach.ge(min) {
                let r2 = reach_of(&eg, &sg_, fam, rule)?;
                let r3 = match (&ea, &ea2) {
                    (Some(_), Some(x)) => reach_of(x, &sa, fam, rule)?,
                    _ => Num::I(0),
                };
                reach = reach.max(r2).max(r3);
            }
            let keep = p.keep.as_deref() == Some(id);
            if p.series && (reach.ge(min) || keep) {
                if p.sb != Some("aws") {
                    let s = ser(&eg, &sg_, "grid", d, pg.get(id).is_none(), pg.get(id))?;
                    bg.insert("series".into(), s);
                }
                if p.sb != Some("grid")
                    && let (Some(_), Some(x), Some(b)) = (&ea, &ea2, ba.as_mut())
                {
                    let pt = match pa.get(id) {
                        Some(v) if truthy(v) => Some(v),
                        _ => pg.get(id),
                    };
                    let s = ser(x, &sa, "aws", d, pa.get(id).is_none(), pt)?;
                    b.insert("series".into(), s);
                }
            }
            let pos = match d.get("pos") {
                Some(p) if truthy(p) => Some((
                    Num::of(p.get(0).ok_or(())?).ok_or(())?.f(),
                    Num::of(p.get(1).ok_or(())?).ok_or(())?.f(),
                )),
                _ => None,
            };
            let ter = terrain::of(
                &terrain::District {
                    id,
                    sigun: sg,
                    emd: en,
                    fam,
                    pos,
                },
                &live,
            )
            .ok_or(())?;
            // 산사태 단계 — 시군의 산림청 단계 · (산사태 유형만) 통제 · 대피 단계 · 도 위기경보 참고 추정
            let lad = if fam == "산사태" {
                let one = |b: &Obj| landslide::ladder(&json!({"st": b.get("st")}));
                json!({"grid": one(&bg), "aws": ba.as_ref().map_or(Value::Null, one)})
            } else {
                Value::Null
            };
            let mut row = Obj::new();
            row.insert("sigun".into(), json!(sg));
            row.insert("emd".into(), json!(en));
            if let Value::Object(dm) = d {
                for (k, v) in dm {
                    row.insert(k.clone(), v.clone());
                }
            }
            row.insert(
                "b".into(),
                json!({"grid": bg, "aws": ba.map_or(Value::Null, Value::Object)}),
            );
            row.insert("reach".into(), reach.json());
            row.insert(
                "slide".into(),
                if fam == "산사태" {
                    sl.clone()
                } else {
                    Value::Null
                },
            );
            row.insert("soil".into(), soil_site(rule, plv)?);
            row.insert(
                "landslide".into(),
                json!({"forest": ls_forest, "ladder": lad, "alert": j.ls_alert}),
            );
            row.insert("terrain".into(), ter);
            row.insert(
                "where".into(),
                json!(if pg.contains_key(id) {
                    "지구"
                } else {
                    "읍면동"
                }),
            );
            row.insert("fc6h".into(), at(e, "fc6h").clone());
            row.insert("later".into(), at(e, "later").clone());
            out.push(row);
        }
    }
    Ok((out, g))
}

/// ai.ladder_list 의 규칙 글 · 출처 — 빈 줄 하나를 대조해 규칙 글만
fn ladder_list(rules: &Rules) -> Option<Vec<(&'static str, String, String, &'static str)>> {
    let zero = [Some(Num::I(0)); 5];
    let hours = [0.0; 6];
    let labels: Vec<String> = (0..6).map(|i| i.to_string()).collect();
    let inp = ladder::Input {
        rain: zero,
        m15: Some(Num::I(0)),
        fc_peak: Some(Num::I(0)),
        fc_run30: Some(Num::I(0)),
        hours: &hours,
        labels: &labels,
    };
    let src = |r: &str| {
        if r.contains("홍수통제소") {
            "하천 수위 · 홍수예보(홍수통제소)"
        } else if r.contains("산림청") {
            "산림청 산사태 예측정보(시군 단위 · 호우 · 태풍 특보 때 받는다)"
        } else if r.contains("발령") {
            "기상특보"
        } else if r.contains("예보") {
            "초단기 · 단기예보"
        } else {
            "실황(AWS · 격자)"
        }
    };
    let mut out = Vec::new();
    for (fam, cs) in ladder::ladders(&inp, rules, false, &[], false, None, &[], None)? {
        for c in cs {
            let stage = c["stage"].as_str()?.to_owned();
            let rule = c["rule"].as_str()?.to_owned();
            let s = src(&rule);
            out.push((fam, stage, rule, s));
        }
    }
    let order = |s: &str| match s {
        "통제" => 0,
        "사전대피" => 1,
        "긴급대피" => 2,
        _ => 9,
    };
    out.sort_by_key(|(f, st, _, _)| {
        (
            FAMILY_ORDER.iter().position(|x| x == f).unwrap_or(9),
            order(st),
        )
    });
    Some(out)
}

/// ai.regions — 단계 영역 평면(위키 판정값)
fn regions(rules: &Rules) -> Option<Value> {
    let list = ladder_list(rules)?;
    let nonrain = |fam: &str| -> Value {
        list.iter()
            .filter(|(f, _, _, s)| *f == fam && !s.starts_with("실황") && !s.starts_with("초단기"))
            .map(|(_, st, r, _)| json!({"stage": st, "text": r}))
            .collect()
    };
    let l = |k: &str| rules.get(&format!("산사태_{k}"));
    let h = |k: &str| rules.get(&format!("하천_{k}"));
    let u = |k: &str| rules.get(&format!("지하공간_{k}"));
    let other = json!({"x": "누적", "xu": "㎜", "areas": [], "texts": []});
    Some(json!({
        "산사태": {"x": "24시간", "xu": "㎜", "areas": [
            {"stage": "통제", "kind": "vband", "x": l("통제_24시간"), "note": format!("실황 · 또는 12시간 {}㎜", l("통제_12시간"))},
            {"stage": "사전대피", "kind": "vband", "x": l("사전대피_24시간"), "note": format!("실황 · 또는 12시간 {}㎜", l("사전대피_12시간"))},
            {"stage": "사전대피", "kind": "band", "y": l("사전대피_예보시우량"), "note": "예보"},
            {"stage": "사전대피", "kind": "band", "y": l("사전대피_야간예보시우량"), "night": true, "note": "취약시간(21~06시) 예보"},
            {"stage": "긴급대피", "kind": "vband", "x": l("긴급대피_24시간"), "note": format!("실황 · 또는 12시간 {}㎜", l("긴급대피_12시간"))}],
            "texts": nonrain("산사태")},
        "하천": {"x": "누적", "xu": "㎜", "areas": [
            {"stage": "통제", "kind": "band", "y": h("통제_시우량"), "note": format!("{}시간 이상 지속 예보", h("통제_지속시간"))},
            {"stage": "사전대피", "kind": "rect", "x": h("사전대피_누적"), "y": h("사전대피_예보시우량"), "note": "예보"},
            {"stage": "긴급대피", "kind": "rect", "x": h("긴급대피_누적"), "y": h("긴급대피_시우량"), "note": "실황"}], "texts": nonrain("하천")},
        "지하공간": {"x": "15분", "xu": "㎜", "areas": [
            {"stage": "사전대피", "kind": "rect", "x": u("사전대피_15분"), "y": u("사전대피_예보시우량"), "note": "예보"},
            {"stage": "긴급대피", "kind": "rect", "x": u("긴급대피_15분"), "y": u("긴급대피_시우량"), "note": "실황"}], "texts": nonrain("지하공간")},
        "침수·해안": other.clone(),
        "야외·기타": other,
    }))
}

/// 그 시군 하천에서 지금 값을 받지 못한 관측소들의 글('세천교 모름(14:10 값 2.10m), 남강교(13:50 뒤)') — 없으면 None
fn river_miss(rv: &Value) -> Option<String> {
    let mut xs = Vec::new();
    if let Some(at) = rv.get("late").and_then(Value::as_str) {
        let stage = usize::try_from(rv["stage"].as_i64()?).ok()?;
        let wl = Num::of(&rv["wl"])?;
        xs.push(format!(
            "{} {}",
            rv["name"].as_str()?,
            super::text::late_stage(stage, wl, at)
        ));
    }
    for x in rv
        .get("gone")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        xs.push(format!(
            "{}({} 뒤)",
            x["name"].as_str()?,
            x["late"].as_str()?
        ));
    }
    (!xs.is_empty()).then(|| xs.join(", "))
}

/// judge.build — 판정 전체. None 이면 넘김
pub(super) fn build(cx: &Ctx, m: &More, p: &Params) -> anyhow::Result<Option<Value>> {
    let Some(rows) = reply::dict_csv_bytes(cx.raw.to_vec()) else {
        return Ok(None);
    };
    // 도 단위 산사태 위기경보 참고 추정 — 비율 기준은 위키 글에서(없으면 단계를 정하지 않는다)
    let alert_rows = crate::wiki::guide::alert_rows_at(cx.root);
    let names: Vec<&str> = SIGUN_FULL.iter().map(|(s, _)| *s).collect();
    let ls_prov = landslide::province(&cx.mem.safety, alert_rows.as_deref(), &names, clock::now());
    let job = Job {
        cx,
        m,
        p,
        rows,
        floods: terrain::floods(cx.cache),
        ls_alert: ls_prov["level"].clone(),
    };
    let sgs: Vec<&str> = if p.sigun == "all" {
        SIGUN_FULL.iter().map(|(s, _)| *s).collect()
    } else {
        vec![p.sigun.as_str()]
    };
    let min = Num::F(p.min);
    let (mut rows, mut chart, mut head, mut n_all) = (Vec::new(), Vec::new(), Value::Null, 0usize);
    let mut tm = Value::Null;
    // 늦거나 빠진 자료 — 시군과 상관없는 값이라 마지막 시군 것을 쓴다(정상이면 warn 이 비어 있다)
    let mut fresh = Obj::new();
    for sg in sgs {
        let Some((rs, g)) = rows_of(&job, sg)? else {
            return Ok(None);
        };
        n_all += rs.len();
        let top = |r: &Obj, b: &str| -> Option<Option<Num>> {
            match &r["b"][b] {
                Value::Object(o) if !o.is_empty() => Num::of(&o["top"]).map(Some),
                _ => Some(None),
            }
        };
        let mut tops: Vec<(&str, Vec<(&str, Num)>)> = Vec::new();
        for b in ["grid", "aws"] {
            let mut t = Vec::new();
            for r in &rs {
                if let Some(v) = top(r, b).ok_or_else(|| anyhow::anyhow!("top"))? {
                    t.push((r["fam"].as_str().unwrap_or_default(), v));
                }
            }
            tops.push((b, t));
        }
        let mut cb = Obj::new();
        let mut cf = Obj::new();
        for (b, t) in &tops {
            let counts: Obj = BUCKETS
                .iter()
                .map(|x| {
                    (
                        x.to_string(),
                        json!(t.iter().filter(|(_, v)| v.ge(Num::I(*x))).count()),
                    )
                })
                .collect();
            cb.insert((*b).into(), Value::Object(counts));
            let mut fo = Obj::new();
            for f in FAMS {
                let mut vs: Vec<Num> = t.iter().filter(|(x, _)| *x == f).map(|(_, v)| *v).collect();
                let tp = first_max(vs.iter().copied());
                vs.sort_by(|a, b| {
                    b.f()
                        .partial_cmp(&a.f())
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                fo.insert(
                    f.into(),
                    json!({"n": vs.len(), "top": tp.map_or(Value::Null, Num::json), "v": vs.iter().map(|x| x.json()).collect::<Vec<_>>()}),
                );
            }
            cf.insert((*b).into(), Value::Object(fo));
        }
        chart.push(json!({"sigun": sg, "n": rs.len(), "b": cb, "fam": cf}));
        let gv = &g.value;
        if p.sigun != "all" {
            let mut rv: Option<(&Value, Num)> = None;
            for x in gv["flood"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let st = match x.get("stage") {
                    Some(v) if truthy(v) => Num::of(v).ok_or_else(|| anyhow::anyhow!("stage"))?,
                    _ => Num::I(0),
                };
                if rv.is_none_or(|(_, b)| st.gt(b)) {
                    rv = Some((x, st));
                }
            }
            let river = match rv {
                None => Value::Null,
                Some((x, _)) => {
                    let (Some(n), Some(v), Some(s)) = (x.get("name"), x.get("v"), x.get("stage"))
                    else {
                        return Ok(None);
                    };
                    let mut o = json!({"name": n, "v": v, "stage": s});
                    if let Some((_, t)) = super::river_late(x, clock::now()) {
                        o["late"] = json!(t);
                    }
                    o
                }
            };
            let es = emd_rows(&g);
            let zmax = |k: &str| -> Option<Num> {
                let mut xs = Vec::new();
                for r in &es {
                    xs.push(match r.get(k) {
                        Some(v) if truthy(v) => Num::of(v)?,
                        _ => Num::I(0),
                    });
                }
                Some(first_max(xs).unwrap_or(Num::I(0)))
            };
            let later = |k: &str| -> Option<Option<Num>> {
                let mut xs = Vec::new();
                for r in &es {
                    if let Some(l) = r.get("later").filter(|l| truthy(l)) {
                        xs.push(Num::of(l.get(k)?)?);
                    }
                }
                Some(first_max(xs))
            };
            let (Some(f6), Some(lt), Some(lm)) = (zmax("fc6h"), later("today"), later("tomorrow"))
            else {
                return Ok(None);
            };
            // 초단기예보를 하나도 못 받았으면 0㎜ 가 아니라 null, 그 뒤(단기예보)도 없으면 null
            let f6 = if g.have.n == 0 {
                Value::Null
            } else {
                f6.json()
            };
            let later = match (lt, lm) {
                (Some(t), Some(m)) => json!({"today": t.json(), "tomorrow": m.json()}),
                _ => Value::Null,
            };
            head = json!({"alerts": gv["alerts"], "stage": gv["stage"], "tm": gv["tm"], "river": river,
                          "river_miss": river_miss(&gv["river"]), "fc6h": f6, "later": later});
        }
        tm = gv["tm"].clone();
        for k in [
            "alert_at",
            "alert_late",
            "fc_n",
            "fc_tmfc",
            "warn",
            "warn_rain",
        ] {
            fresh.insert(k.into(), gv[k].clone());
        }
        rows.extend(rs.into_iter().filter(|r| {
            Num::of(&r["reach"]).is_some_and(|x| x.ge(min))
                || (p.keep.is_some() && r["id"].as_str() == p.keep.as_deref())
        }));
    }
    // rows.sort(key=-grid top) — 안정 정렬
    let gtop = |r: &Obj| Num::of(&r["b"]["grid"]["top"]).map_or(0.0, Num::f);
    rows.sort_by(|a, b| {
        gtop(b)
            .partial_cmp(&gtop(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let st = &cx.mem.safety;
    let keys = &st["keys"];
    let slide = json!({
        "keys": if truthy(&keys["fcst"]) { keys["fcst"].clone() } else { keys["pred"].clone() },
        "why": st["slide"]["why"], "at": st["at"].get("fcst").cloned().unwrap_or(Value::Null),
    });
    if keys.get("fcst").is_none()
        || keys.get("pred").is_none()
        || st["slide"].get("why").is_none()
        || !st["at"].is_object()
    {
        return Ok(None);
    }
    let regions = if p.series {
        match regions(cx.rules) {
            Some(r) => r,
            None => return Ok(None),
        }
    } else {
        Value::Null
    };
    let mut out = json!({
        "slide": slide, "landslide": ls_prov, "terrain_built": terrain::built(), "sigun": p.sigun, "k": p.k, "add_h": p.add_h, "add_24": p.add_24,
        "tm": tm, "rows": rows, "chart": chart, "head": head, "min": p.min, "n_all": n_all, "regions": regions,
        "computed_at": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
        // AWS 기준에서만 다른 것 — 관측소 자료의 빠짐과, 빠진 시간이 많아 면에서 뺀 곳 수
        "warn_aws": super::rain_warn(&m.win_aws, clock::now()), "aws_drop": m.win_aws["drop"],
    });
    if let Some(o) = out.as_object_mut() {
        o.extend(fresh);
    }
    Ok(Some(out))
}

mod gauge;
pub use gauge::gauge;

#[cfg(test)]
mod tests;
