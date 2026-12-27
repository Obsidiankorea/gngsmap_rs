//! GET /api/ai/report — 파이썬 판 aireport.report + ai.apply_tasks(AI 상황판단 보고: 경남 전체 · 시군, 목적별 mode 여섯).
//!
//! 파이썬 판은 이 보고를 자기 API(상황판단과 같은 여섯 + `/api/field/actions`)와 위키 글로 만들고 120초 기억한다(`aireport._TTL`).
//! 그 기억 · 자기 호출 30초 기억이 켜져 있으면 Rust 가 지금 센 값과 같다고 말할 수 없다 → 두 때에만 답한다:
//!
//! - 파이썬 판이 `GN_AI_NOCACHE=1` 로 떠서 runtime.json 에 `ai_nocache: true` 를 적었다(상황판단과 같은 증명 — 그 판은 운영에 없다, 12-06).
//! - 또는 `GN_AI_REPORT_FRESH=1`(**기본 꺼짐**) — 'Rust 가 지금 센 값'을 답으로 쓴다. 파이썬 판이 기억을 켠 채면 그 판이 내는 2분 전 값과
//!   다를 수 있다(같은 입력이면 `GN_AI_NOCACHE=1` 파이썬 판과 같다 — 비교기 fresh 모드). 갈아타기(5단계) 때 켜는 스위치.
//!
//! 그 밖의 증명(모두): 위키 스위치(`GN_AI_WIKI=1`) · 판정값 CSV · lookup 판(상황판단과 같다), 위키 목록 전체가 Rust 가 넘긴 비우기 뒤로
//! 바뀌지 않음(`doc::Doc::load` — 파이썬 판 `_index` · `page` · `_cases` · `_pan_scenes` 기억), 블록 문단 셋이 위키에 있음(`_MISS` 가 빔),
//! LLM 방식(`llm.mode()` — 설정이 '자동'이면 파이썬 판 `/api/settings/ai-llm` 의 `now` 를 묻는다), 하천 · 조위 · 산사태는 파이썬 판에 묻는다.
//! 넘기는 것: `base` 쿼리 · 경남 18시군 밖의 sigun · 같은 이름 둘 · 파이썬 판이 예외(500)를 낼 꼴 · 따라 하기 애매한 값.

mod ask;
mod body;
mod doc;
mod modes;
mod ov;

use std::{
    cell::{OnceCell, RefCell},
    net::SocketAddr,
    rc::Rc,
    sync::{Arc, OnceLock},
};

use axum::{
    Extension,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method},
    response::Response,
};
use chrono::NaiveDateTime;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::{Ctx, Emd, Mem, ask, build, compute, count, family_of, found, num::Num, text};
use crate::{
    AppState,
    alertage::{self, Age},
    cpyjson::{self, Val},
    meeting::SIGUN_FULL,
    ported, proxy, query, runtime,
    wiki::{
        Wiki,
        lookup::{Found, Site},
        stage::{self, Overrides},
    },
};
pub(crate) use ask::{ask_context, ask_preset, clear_miss};
use doc::Doc;
use ov::Ov;

/// 파이썬 판 aireport.MODES
const MODES: [(&str, &str); 7] = [
    ("all", "종합"),
    ("meeting", "상황판단회의"),
    ("dept", "단계별 부서 임무"),
    ("evac", "대피 판단"),
    ("control", "통제(지하차도 · 하천)"),
    ("msg", "재난문자"),
    ("brief", "상황보고"),
];
const Q_ALL: [(&str, &str); 7] = [
    ("relay", "상황전파 해야 할 곳은?"),
    ("stage", "비상단계 · 다음 단계 조건은?"),
    ("evac", "대피 기준을 넘은 곳은?"),
    ("control", "통제할 시설은? (지하차도 · 하천변 · 둔치)"),
    ("forecast", "앞으로 6시간 비가 더 올 곳은?"),
    ("msg", "재난문자 기준 · 문안은?"),
    ("book", "연락처 · 책자 어디를 보면 되나?"),
];
const Q_SIG: [(&str, &str); 6] = [
    ("order", "어느 읍면동을 먼저 봐야 하나?"),
    ("sites", "산사태 지구 · 대피장소는?"),
    ("control", "통제할 시설은?"),
    ("evac", "사전대피 · 긴급대피 기준까지 얼마나 남았나?"),
    ("msg", "주민 재난문자 문안 초안"),
    ("book", "연락처 · 책자 어디를 보면 되나?"),
];
/// aireport.block 이 찾는 블록 문단(예상 질문 relay · stage) — 하나라도 위키에 없으면 `_MISS` 를 알 수 없다
const BLOCKS: [&str; 3] = [
    "시군 상황관리반 행동매뉴얼#^전파",
    "시군 상황관리반 행동매뉴얼#^기록",
    "위기경보와 비상단계#^특보제외",
];
const LLM_MODES: [&str; 6] = ["auto", "off", "claude-api", "claude-cli", "local", "openai"];

/// `GN_AI_REPORT_FRESH=1`(정확히 이 글) — 파이썬 판 시간 기억과 상관없이 Rust 가 지금 센 보고로 답한다(갈아타기용, 기본 꺼짐)
fn fresh() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("GN_AI_REPORT_FRESH").as_deref() == Ok("1");
        if on {
            tracing::warn!(
                "스위치 켜짐: GN_AI_REPORT_FRESH=1 — /api/ai/report 를 파이썬 판 기억(120초)과 상관없이 Rust 가 지금 센 값으로 답한다"
            );
        }
        on
    })
}

/// (sigun, mode) — 파이썬 판 `sigun: str | None` · `mode: str = "all"` · `base`(있으면 넘김). sigun 은 경남 18시군(짧은 이름)만.
fn params(q: Option<&str>) -> Option<(Option<&'static str>, String)> {
    let p = query::params(q, &["sigun", "base", "mode"])?;
    if p.contains_key("base") {
        return None;
    }
    let sigun = match p.get("sigun").map(String::as_str) {
        None | Some("") => None,
        Some(s) => Some(SIGUN_FULL.iter().find(|(k, _)| *k == s)?.0),
    };
    Some((
        sigun,
        p.get("mode").cloned().unwrap_or_else(|| "all".into()),
    ))
}

pub async fn handle(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let query = req.uri().query().map(str::to_owned);
    match answer(&app, &w, peer, method, headers, query.as_deref()).await {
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
    query: Option<&str>,
) -> Option<Value> {
    let (sigun, mode) = params(query)?;
    let (db, mem) = prepare(app, peer, method, &headers).await?;
    let llm = llm_mode(app, peer, &headers, &db).await?;
    let wk = w.clone();
    compute(db, w.clone(), mem, "AI 보고", move |cx| {
        Ok(report(cx, &wk, sigun, &mode, llm))
    })
    .await
}

/// 상황판단 `prepare` 와 같고, 파이썬 판 기억 증명 대신 fresh 스위치도 받는다
async fn prepare(
    app: &AppState,
    peer: SocketAddr,
    method: Method,
    headers: &HeaderMap,
) -> Option<(crate::db::Db, Mem)> {
    if !ported::allowed(app, method, headers.clone()).await {
        return None;
    }
    if crate::nopy::on() {
        return super::prepare_with(app, peer, headers).await;
    }
    let db = app.db.clone()?;
    if !fresh() && !runtime::ai_nocache(&db.state) {
        tracing::debug!("파이썬 판이 보고 기억을 켠 채라(runtime.json ai_nocache 아님) 넘긴다");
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

/// 파이썬 판 llm.mode() — 설정 `ai_llm` 이 '자동'이면 그 프로세스의 환경 · 키 파일(configured)에 달려 있어 파이썬 판에 묻는다.
/// Some(None) = 끔. None = 넘김.
async fn llm_mode(
    app: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    db: &crate::db::Db,
) -> Option<Option<String>> {
    // 파이썬 판 없이(GN_NO_PYTHON) — Rust 판은 LLM 을 부르지 않는다(끔)
    if crate::nopy::on() {
        return Some(None);
    }
    let d = db.clone();
    let set = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<String>> {
        let con = d.open()?;
        llm_setting(&con)
    })
    .await
    .ok()?
    .ok()??;
    match set.as_str() {
        "off" => Some(None),
        "auto" => {
            // 설정이 local 이 아니면 그 처리기는 바깥을 부르지 않는다(llm.ping)
            let v = ask(app, peer, headers, "/api/settings/ai-llm").await?;
            match v.get("now")? {
                Value::Null => Some(None),
                Value::String(s) if LLM_MODES.contains(&s.as_str()) => Some(Some(s.clone())),
                _ => None,
            }
        }
        m => Some(Some(m.to_owned())),
    }
}

/// llm.setting()["mode"] — 없거나 이상하면 "auto". None = 넘김.
fn llm_setting(con: &Connection) -> anyhow::Result<Option<String>> {
    let v = match crate::setting::raw(con, "ai_llm")? {
        None => return Ok(None),
        Some(crate::setting::Stored::Missing) => Val::Obj(Vec::new()),
        Some(crate::setting::Stored::Text(s)) => match cpyjson::loads(&s) {
            Ok(v) if !v.has_lone() => v,
            Ok(_) | Err(cpyjson::Error::Unsupported(_)) => return Ok(None),
            Err(cpyjson::Error::Decode(_)) => Val::Obj(Vec::new()),
        },
    };
    // s.get("mode") in MODES — 해시 못 하는 값(목록 · 묶음)이면 파이썬 판 TypeError
    let m = match v {
        Val::Obj(_) => match v.get("mode") {
            None | Some(Val::Null) => None,
            Some(Val::Str(s)) => Some(s.clone()),
            Some(Val::List(_) | Val::Obj(_)) => return Ok(None),
            Some(_) => None,
        },
        _ => None,
    };
    Ok(Some(
        m.filter(|m| LLM_MODES.contains(&m.as_str()))
            .unwrap_or_else(|| "auto".into()),
    ))
}

// ── 한 요청 동안의 값 ────────────────────────────────────────────────

/// 시군 상황판단 한 번(파이썬 판 aireport.situation → ai.situation) — 보고가 보는 것
pub(super) struct Sit {
    sigun: &'static str,
    /// ai.situation 의 답(JSON — 글 · 수 칸만 본다. 묶음의 열쇠 차례는 `emds` · `risk_total` 로)
    v: Value,
    emds: Vec<Emd>,
    risk_total: Vec<(&'static str, i64)>,
}

impl Sit {
    fn tm(&self) -> &str {
        self.v["tm"].as_str().unwrap_or_default()
    }
    fn night(&self) -> bool {
        self.v["night"] == Value::Bool(true)
    }
    fn alerts(&self) -> Vec<&str> {
        self.v["alerts"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }
    fn pending(&self) -> &[Value] {
        self.v["pending"].as_array().map_or(&[], Vec::as_slice)
    }
    fn flood(&self) -> &[Value] {
        self.v["flood"].as_array().map_or(&[], Vec::as_slice)
    }
    /// '앞으로 6시간' 의 6 — 초단기예보가 몇 시간 치만 남았으면 그 수
    fn hours(&self) -> u64 {
        self.v["fc_n"].as_u64().filter(|n| *n > 0).unwrap_or(6)
    }
    fn cbs(e: &Emd) -> bool {
        e.json.get("cbs") == Some(&Value::Bool(true))
    }
}

pub(super) struct R<'a> {
    cx: &'a Ctx<'a>,
    doc: Doc,
    over: Overrides,
    /// 파이썬 판 datetime.now() — 이 컴퓨터 시계(사람이 바꾼 단계 · 할 일 24시간)
    local: NaiveDateTime,
    snow: Val,
    /// 특보를 언제 확인했나
    age: Age,
    river: river::River,
    ov: OnceCell<Option<Rc<Ov>>>,
    sits: RefCell<Vec<(&'static str, Rc<Sit>)>>,
}

impl<'a> R<'a> {
    /// aireport.overview(base) — None 이면 넘긴다
    fn ov(&self) -> Option<Rc<Ov>> {
        self.ov
            .get_or_init(|| match ov::overview(self) {
                Ok(o) => o.map(Rc::new),
                Err(e) => {
                    tracing::warn!(error = %e, "경남 개관을 못 셈");
                    None
                }
            })
            .clone()
    }

    /// aireport.situation(sg, base) — 같은 요청 안에서는 한 번만 센다(GN_AI_NOCACHE 파이썬 판은 매번 세지만 같은 입력이다)
    fn sit(&self, sg: &str) -> Option<Rc<Sit>> {
        if let Some((_, s)) = self.sits.borrow().iter().find(|(k, _)| *k == sg) {
            return Some(s.clone());
        }
        let sg: &'static str = SIGUN_FULL.iter().find(|(k, _)| *k == sg)?.0;
        let (v, emds) = match build(self.cx, sg, 1.0) {
            Ok(Some(x)) => x,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!(sg, error = %e, "상황판단을 못 셈");
                return None;
            }
        };
        let f = found(self.cx, sg)?;
        let risk_total = count(f.sites.iter().map(|s| family_of(Found::field(s, "유형"))));
        let s = Rc::new(Sit {
            sigun: sg,
            v,
            emds,
            risk_total,
        });
        self.sits.borrow_mut().push((sg, s.clone()));
        Some(s)
    }

    /// 판정에 쓴 자료 가운데 늦거나 빠진 것(정상이면 비어 있다) — 시군과 상관없는 값이라 먼저 셈한 것에서 읽는다
    fn warn(&self) -> Vec<String> {
        if let Some((_, s)) = self.sits.borrow().first() {
            let xs = s.v["warn"].as_array().into_iter().flatten();
            return xs.filter_map(Value::as_str).map(str::to_owned).collect();
        }
        self.ov().map(|o| o.warn.clone()).unwrap_or_default()
    }

    /// '없음' 꼴 글 — 받지 못한 자료가 있으면 '받은 자료로는 …'
    fn none(&self, s: &str) -> String {
        if self.warn().is_empty() {
            s.to_owned()
        } else {
            format!("받은 자료로는 {s}")
        }
    }

    /// 도 비상단계가 없을 때의 글('상시대비' 꼴) — 특보를 확인하지 못했으면 그렇게
    fn no_stage(&self, s: &str) -> String {
        if self.age.late {
            format!("특보 {}", self.age.text(s))
        } else {
            s.to_owned()
        }
    }

    fn rule(&self, k: &str) -> i64 {
        self.cx.rules.get(k)
    }

    /// ai.cbs_rule()
    fn cbs_rule(&self) -> String {
        format!(
            "1시간 {}㎜ + 3시간 {}㎜ 동시, 또는 1시간 {}㎜",
            self.rule("긴급재난문자_1시간"),
            self.rule("긴급재난문자_3시간"),
            self.rule("긴급재난문자_1시간_단독")
        )
    }

    /// ai.relay_rule()
    fn relay_rule(&self) -> String {
        format!(
            "시간당 {}㎜ · 일 {}㎜",
            self.rule("상황전파_1시간"),
            self.rule("상황전파_일")
        )
    }

    /// ai.sigun_stage(sg, alerts, pending, ai.overrides().get(sg))
    fn sigun_stage(&self, sg: &str, al: &[&str], pd: &[&str]) -> Value {
        stage::sigun_stage(sg, al, pd, &self.over, &self.age)
    }

    /// 위키 우려지역 — aireport._sites_by(sigun): {읍면동: [지구…]}(처음 나온 차례)
    fn sites_by(&self, sg: &str) -> Option<Vec<(String, Vec<Site>)>> {
        let f = found(self.cx, sg).filter(|f| !f.has_none())?;
        let mut out: Vec<(String, Vec<Site>)> = Vec::new();
        for s in f.sites {
            let e = Found::field(&s, "읍면동")?.to_owned();
            match out.iter_mut().find(|(k, _)| *k == e) {
                Some((_, v)) => v.push(s),
                None => out.push((e, vec![s])),
            }
        }
        Some(out)
    }

    /// _rule_warn — `_MISS` 는 비었다(증명함)
    fn rule_warn(&self) -> Vec<String> {
        let err = &self.cx.rules.err;
        if err.is_empty() {
            // _MISS — 예상 질문이 못 찾은 블록 문단(파이썬 판 없이 Rust 가 답할 때만 찬다)
            return ask::miss_warn().into_iter().collect();
        }
        let head: Vec<&str> = err.iter().take(3).map(String::as_str).collect();
        let mut out = vec![format!(
            "⚠️ 위키 판정값을 못 읽었다 — {}. 2026-05 기준값으로 판정했다 ([[판정값]])",
            head.join(" · ")
        )];
        out.extend(ask::miss_warn());
        out
    }

    /// _refs(names)
    fn refs(&self, names: &[&str]) -> Option<Vec<String>> {
        let mut out = Vec::new();
        for n in dedup(names.iter().map(|s| (*s).to_owned())) {
            out.push(self.doc.ref_(&n)?);
        }
        out.push(CONTACTS.to_owned());
        out.extend(self.rule_warn());
        Some(out)
    }

    /// snow.latest().get("active")
    fn snow_active(&self) -> bool {
        self.snow.get("active").is_some_and(Val::truthy)
    }
}

pub(super) const CONTACTS: &str = "연락처 · 담당자는 위키에 두지 않는다(실명 · 전화번호) → 원문에서: 「2026 여름철 자연재난 상황대응계획」 3장(우려지역 지구별 담당자) · p.109~114(시군 재난상황실 · 상황관리반 연락망)";

/// dict.fromkeys(items) — 처음 나온 차례로 겹친 것 빼기
pub(super) fn dedup(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in items {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// aireport._few — 'A, B, C 외 4곳'
pub(super) fn few(items: impl IntoIterator<Item = String>, n: usize) -> String {
    let items = dedup(items);
    let mut s = items.iter().take(n).cloned().collect::<Vec<_>>().join(", ");
    if items.len() > n {
        s += &format!(" 외 {}곳", items.len() - n);
    }
    s
}

/// 파이썬 `f"{x:g}"`(JSON 값) — 수가 아니면 None(파이썬 판 TypeError)
pub(super) fn g(v: &Value) -> Option<String> {
    Num::of(v).map(Num::g)
}

/// aireport._when — tm 은 12자리 숫자(확인한 것)
pub(super) fn when(tm: &str) -> Option<String> {
    if tm.is_empty() {
        return Some(String::new());
    }
    if tm.len() != 12 || !tm.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| tm[a..b].parse::<u32>().ok();
    Some(format!(
        "{}.{}. {}:{}",
        n(4, 6)?,
        n(6, 8)?,
        &tm[8..10],
        &tm[10..12]
    ))
}

/// aireport._next — 다음 정시 'HH:00 정시'
pub(super) fn next_hour(tm: &str) -> Option<String> {
    if tm.is_empty() {
        return Some("다음 정시".into());
    }
    let t = NaiveDateTime::parse_from_str(tm, "%Y%m%d%H%M").ok()?;
    let t = t.date().and_hms_opt(chrono::Timelike::hour(&t), 0, 0)? + chrono::Duration::hours(1);
    Some(format!("{} 정시", t.format("%H:00")))
}

/// 시군 짧은 이름 → 긴 이름(SIGUN_FULL.get(sg, sg))
pub(super) fn full(sg: &str) -> &str {
    SIGUN_FULL
        .iter()
        .find(|(k, _)| *k == sg)
        .map_or(sg, |(_, f)| *f)
}

/// 보고 한 칸 {h, items}
pub(super) fn sec(h: &str, items: Vec<String>) -> Value {
    json!({"h": h, "items": items})
}

// ── 하천(파이썬 판 메모리를 물어 얻은 것) ───────────────────────────────

mod river {
    use serde_json::Value;

    use super::g;
    use crate::{
        clock,
        situation::{RIVER_GONE_H, num::Num, river_late, text},
    };

    const STAGES: [&str; 5] = ["정상", "관심", "주의보", "경보", "심각"];

    /// river.status()["rows"] · river.flood() · river.summary()
    pub(in crate::situation) struct River {
        pub rows: Vec<Value>,
        /// 높은 단계 · 이른 발표 먼저(낙동강 위쪽 빼고)
        pub flood: Vec<Value>,
        pub summary: Option<Summary>,
    }

    pub(in crate::situation) struct Summary {
        pub text: String,
        pub tone: Num,
        pub n: usize,
        pub top: String,
    }

    /// RV_NAME[i] — 범위 안의 int 만
    pub(in crate::situation) fn rv_name(v: &Value) -> Option<&'static str> {
        let i = usize::try_from(v.as_i64()?).ok()?;
        STAGES.get(i).copied()
    }

    impl River {
        pub(in crate::situation) fn of(st: &Value) -> Option<River> {
            let rows = st.get("rows")?.as_array()?.clone();
            // flood(): sorted((s for s in rows if s.get("fc") and not s.get("up")), key=(-lv, at))
            let mut fl: Vec<(f64, String, Value)> = Vec::new();
            for s in &rows {
                let fc = s.get("fc");
                if !fc.is_some_and(text::truthy) || s.get("up").is_some_and(text::truthy) {
                    continue;
                }
                let fc = fc?;
                fl.push((
                    Num::of(fc.get("lv")?)?.f(),
                    fc.get("at")?.as_str()?.to_owned(),
                    s.clone(),
                ));
            }
            fl.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.cmp(&b.1))
            });
            let flood: Vec<Value> = fl.into_iter().map(|x| x.2).collect();
            let summary = summary(&rows, &flood, clock::now())?;
            Some(River {
                rows,
                flood,
                summary,
            })
        }
    }

    /// river.summary() — Some(None) 은 자료 없음
    fn summary(
        rows: &[Value],
        flood: &[Value],
        now: chrono::NaiveDateTime,
    ) -> Option<Option<Summary>> {
        let mut wl = Vec::new();
        for s in rows {
            if s.get("kind")? != "wl" {
                continue;
            }
            let stage = match s.get("stage") {
                None => -1,
                Some(v) => v.as_i64()?,
            };
            if stage < 0
                || text::truthy(s.get("up")?)
                || s.get("name")?.as_str()?.contains("저수지")
            {
                continue;
            }
            let t0 = Num::opt(Some(s.get("thr")?.as_array()?.first()?))?;
            if !t0.filter(|t| t.truthy()).unwrap_or(Num::I(0)).f().lt(&30.0) {
                continue;
            }
            // 묵은 값 — 하루 안에 끊긴 곳만 말한다(오래전에 멈춘 곳은 늘 떠 있게 하지 않는다)
            let late = river_late(s, now);
            let gone = late
                .as_ref()
                .is_some_and(|(t, _)| now - *t > chrono::Duration::hours(RIVER_GONE_H));
            wl.push((s, stage, late.map(|x| x.1), gone));
        }
        if wl.is_empty() {
            return Some(None);
        }
        // hi = sorted(stage >= 1, key=(-stage, gap or 99))
        let gap_or = |s: &Value| -> Option<f64> {
            Some(
                Num::opt(s.get("gap"))?
                    .filter(|x| x.truthy())
                    .map_or(99.0, Num::f),
            )
        };
        let mut hi = Vec::new();
        for (s, st, late, gone) in &wl {
            if *st >= 1 && !gone {
                hi.push((*s, *st, gap_or(s)?, late.as_deref()));
            }
        }
        hi.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
        });
        let mut rise = Vec::new();
        for s in rows {
            if s.get("kind")? != "wl" && s.get("rise").is_some_and(text::truthy) {
                rise.push(s);
            }
        }
        let mut t = format!(
            "하천 · 댐(홍수통제소 원시값): 기준 수위 있는 {}곳 중 ",
            wl.len()
        );
        if hi.is_empty() {
            // min(gap 있는 것, key=gap) — 같으면 앞의 것
            let mut near: Option<(&Value, Num)> = None;
            for (s, _, _, _) in wl.iter().filter(|x| x.2.is_none()) {
                if let Some(gp) = Num::opt(s.get("gap"))?
                    && near.is_none_or(|(_, b)| gp.f() < b.f())
                {
                    near = Some((s, gp));
                }
            }
            t += if wl.iter().all(|x| x.2.is_some()) {
                "지금 수위를 받은 곳 없음 — 수위를 받지 못함, 확인 필요"
            } else {
                "관심 수위 이상 없음"
            };
            if let Some((s, gp)) = near {
                t += &format!(
                    "(가장 가까운 곳 {} {}m, 관심까지 {}m)",
                    text::py_str(s.get("name")?)?,
                    Num::of(s.get("v")?)?.f2(),
                    gp.repr()
                );
            }
        } else {
            let mut xs = Vec::new();
            for (s, st, _, late) in hi.iter().take(4) {
                let i = usize::try_from(*st).ok()?;
                let wl = Num::of(s.get("v")?)?;
                xs.push(format!(
                    "{} {}",
                    text::py_str(s.get("name")?)?,
                    match late {
                        None => format!("{}({}m)", STAGES.get(i)?, wl.f2()),
                        Some(at) => format!("{} — 그 뒤 받지 못함", text::late_stage(i, wl, at)),
                    }
                ));
            }
            t += &format!("관심 수위 이상 {}", xs.join(", "));
            if hi.len() > 4 {
                t += &format!(" 외 {}곳", hi.len() - 4);
            }
        }
        let lost = wl.iter().filter(|x| x.2.is_some() && !x.3).count();
        if lost > 0 && wl.iter().any(|x| x.2.is_none()) {
            t += &format!(" · {lost}곳은 지금 수위를 받지 못함");
        }
        let mut rs = Vec::new();
        for s in rise.iter().take(4) {
            rs.push(format!(
                "{} {}㎥/s{}",
                text::py_str(s.get("name")?)?,
                g(s.get("out")?)?,
                if text::truthy(s.get("up")?) {
                    "(위쪽)"
                } else {
                    ""
                }
            ));
        }
        t += &format!(
            " · 방류 늘어난 댐·보: {}",
            if rs.is_empty() {
                "없음".to_owned()
            } else {
                rs.join(", ")
            }
        );
        if !flood.is_empty() {
            let xs: Option<Vec<String>> = flood.iter().take(4).map(text::fld_text).collect();
            t += &format!(" · 홍수예보 발령: {}", xs?.join(", "));
            if flood.len() > 4 {
                t += &format!(" 외 {}곳", flood.len() - 4);
            }
        }
        // max([stage…] + [fc.lv…], default=0) — 같으면 앞의 것
        let mut tone: Option<Num> = None;
        for (_, st, _, _) in &hi {
            let x = Num::I(*st);
            tone = Some(tone.map_or(x, |t| t.max(x)));
        }
        for s in flood {
            let x = Num::of(&s["fc"]["lv"])?;
            tone = Some(tone.map_or(x, |t| t.max(x)));
        }
        let top = match hi.first() {
            Some((s, st, _, late)) => format!(
                "{} {}{}",
                text::py_str(s.get("name")?)?,
                late.map_or(String::new(), |t| format!("{t} ")),
                STAGES.get(usize::try_from(*st).ok()?)?
            ),
            None => String::new(),
        };
        Some(Some(Summary {
            text: t,
            tone: tone.unwrap_or(Num::I(0)),
            n: hi.len(),
            top,
        }))
    }
}

// ── 보고 하나 ────────────────────────────────────────────────────────

/// aireport.report + main 의 마무리(apply_tasks · llm · modes · mode). None = 넘긴다.
fn report(
    cx: &Ctx,
    w: &Wiki,
    sigun: Option<&'static str>,
    mode: &str,
    llm: Option<String>,
) -> Option<Value> {
    let r = make_r(cx, w)?;
    report_with(&r, sigun, mode, llm)
}

/// 한 요청 동안의 보고 값(R) — None 이면 넘긴다
fn make_r<'a>(cx: &'a Ctx<'a>, w: &Wiki) -> Option<R<'a>> {
    let doc = Doc::load(w)?;
    // _MISS — 비운 뒤로 블록 셋이 늘 찾아지면 빈 채다(못 찾는 블록이 있으면 누가 예상 질문을 눌렀는지에 달린다).
    // 파이썬 판 없이는 Rust 가 _MISS 를 들고 있다(ask.rs) — 견줄 파이썬 판 기억이 없다
    if !crate::nopy::on() {
        for b in BLOCKS {
            if !doc.block_found(b)? {
                return None;
            }
        }
    }
    let local = chrono::Local::now().naive_local();
    let over = stage::overrides_now(cx.con, local).ok()??;
    let snow = snow_latest(cx.con)?;
    let (_, age) = alertage::read(cx.con).ok()??;
    let river = river::River::of(&cx.mem.river)?;
    Some(R {
        cx,
        doc,
        over,
        local,
        snow,
        age,
        river,
        ov: OnceCell::new(),
        sits: RefCell::new(Vec::new()),
    })
}

/// aireport.report(base, sigun, mode) + main 의 마무리
fn report_with(
    r: &R,
    sigun: Option<&'static str>,
    mode: &str,
    llm: Option<String>,
) -> Option<Value> {
    let mut rep = match mode {
        "meeting" | "dept" | "evac" | "control" | "msg" | "brief" => {
            let mut m = match mode {
                "meeting" => modes::meeting(r, sigun)?,
                "dept" => modes::dept(r, sigun)?,
                "evac" => modes::evac(r, sigun)?,
                "control" => modes::control(r, sigun)?,
                "msg" => modes::msg(r, sigun)?,
                _ => modes::brief(r, sigun)?,
            };
            if !m.contains_key("questions") {
                m.insert("questions".into(), questions(sigun.is_some()));
            }
            m.insert("mode".into(), json!(mode));
            m
        }
        _ => match sigun {
            Some(sg) => body::report_sigun(r, sg)?,
            None => body::report_all(r)?,
        },
    };
    // 현장 조치(문자 회신) — '중요한 점' 바로 뒤에
    let f = field(r, sigun)?;
    if !f.is_empty() {
        let secs = rep.get_mut("sections")?.as_array_mut()?;
        let i = secs
            .iter()
            .position(|s| s["h"] == "중요한 점")
            .map_or(secs.len(), |n| n + 1);
        secs.insert(i, sec(FIELD_H, f));
    }
    // 받지 못한 자료 — 맨 앞에(정상이면 없다)
    let warn = r.warn();
    if !warn.is_empty() {
        let secs = rep.get_mut("sections")?.as_array_mut()?;
        secs.insert(0, sec(WARN_H, warn));
    }
    apply_tasks(r, &mut rep, sigun)?;
    rep.insert("llm".into(), json!(llm));
    rep.insert(
        "modes".into(),
        Value::Array(
            MODES
                .iter()
                .map(|(k, v)| json!({"id": k, "label": v}))
                .collect(),
        ),
    );
    rep.entry("mode").or_insert_with(|| json!("all"));
    Some(Value::Object(rep))
}

fn questions(sigun: bool) -> Value {
    let q: &[(&str, &str)] = if sigun { &Q_SIG } else { &Q_ALL };
    Value::Array(
        q.iter()
            .map(|(k, v)| json!({"id": k, "label": v}))
            .collect(),
    )
}

/// snow.latest() — 열쇠 차례를 지킨 채(시군 줄 차례가 글에 나온다). None = 넘김.
fn snow_latest(con: &Connection) -> Option<Val> {
    use rusqlite::OptionalExtension;
    let got: Option<String> = con
        .query_row(
            "SELECT payload FROM snapshot WHERE kind='snow' ORDER BY base_time DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()?;
    let Some(p) = got else {
        return Some(Val::Obj(vec![("active".into(), Val::Bool(false))]));
    };
    match cpyjson::loads(&p) {
        Ok(v @ Val::Obj(_)) if !v.has_lone() => Some(v),
        _ => None,
    }
}

const WARN_H: &str = "받지 못한 자료 — 직접 확인";
const FIELD_H: &str = "현장 조치 — 문자 회신(최근 24시간)";

/// aireport._field — 현장 조치(파이썬 판은 자기 `/api/field/actions?sigun=` 을 이 컴퓨터 관리자로 부른다)
fn field(r: &R, sigun: Option<&str>) -> Option<Vec<String>> {
    let rows = crate::reply::actions(r.cx.con, 24, &crate::reply::now_s())
        .ok()??
        .into_iter()
        .filter(|x| sigun.is_none_or(|sg| x["sigun"] == sg))
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for x in rows.iter().take(12) {
        let mut imp = Vec::new();
        for e in x["imp"].as_array()? {
            let mut s = format!("{} {}", text::py_str(&e["t"])?, text::py_str(&e["label"])?);
            if text::truthy(&e["tags"]) {
                let tags: Option<Vec<&str>> =
                    e["tags"].as_array()?.iter().map(Value::as_str).collect();
                s += &format!("({})", tags?.join(" · "));
            }
            if text::truthy(&e["photo"]) {
                s += " · 사진";
            }
            imp.push(s);
        }
        let imp = imp.join("; ");
        let mut s = format!(
            "{} {}: 현장 {}",
            text::py_str(&x["sigun"])?,
            text::py_str(&x["name"])?,
            text::py_str(&x["now"])?
        );
        for sd in x["side"].as_array()? {
            s += &format!(" · {}", text::py_str(sd)?);
        }
        if text::truthy(&x["warn"]) {
            s += &format!(" · ⚠ {} — 다시 연락 필요", text::py_str(&x["warn"])?);
        }
        if !imp.is_empty() {
            s += &format!(" — 중요: {imp}");
        }
        out.push(s);
    }
    if rows.len() > 12 {
        out.push(format!("그 밖에 {}곳", rows.len() - 12));
    }
    Some(out)
}

// ── 할 일 체크(ai.apply_tasks) ─────────────────────────────────────────

/// 한 일 → 이어서 볼 일(ai.FOLLOW)
const FOLLOW: [(&str, &str); 7] = [
    (
        "재난상황실에 유선 전파",
        "전파 회신 확인 — {w}: 시군의 통제 · 사전대피 판단 결과를 받아 기록 ([[시군 상황관리반 행동매뉴얼]])",
    ),
    (
        "긴급대피 실황 기준 해당",
        "대피 현황 확인 — {w}: 세대 · 인원, 미대피자 파악 ([[대피명령 길라잡이]])",
    ),
    (
        "사전대피 기준 해당",
        "권고 결과 확인 — {w}: 대피 세대 · 인원 파악 ([[대피명령 길라잡이]])",
    ),
    (
        "통제 기준 해당",
        "통제 유지 확인 — {w}: 통제 지점 · 담당 인력이 그대로인지 ([[통제·대피 기준]])",
    ),
    (
        "긴급재난문자 기준",
        "문자 결과 확인 — {w}: 송출 여부 · 문안 기록 ([[재난문자 송출기준]])",
    ),
    (
        "홍수특보 발령",
        "특보 변경 확인 — {w}: 변경 발령 · 해제 여부, 하천변 통제 유지 ([[하천 홍수예보와 홍수특보]])",
    ),
    (
        "댐 방류 증가",
        "방류 변경 확인 — {w}: 방류량 변경 · 하류 예찰 결과 기록 ([[행동요령 카드 목록]])",
    ),
];
const CHECK_SECS: [&str; 2] = ["할 일", "별도 확인 필요"];

/// `re.search(r"— ([^:]+):", text)` 의 group(1)
fn dash_head(text: &str) -> Option<&str> {
    let mut at = 0;
    while let Some(i) = text[at..].find("— ") {
        let rest = &text[at + i + "— ".len()..];
        if let Some(j) = rest.find(':')
            && j > 0
        {
            return Some(&rest[..j]);
        }
        at += i + "— ".len();
    }
    None
}

fn follow_ups(done: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for t in done {
        for (key, tpl) in FOLLOW {
            if t.contains(key)
                && let Some(w) = dash_head(t)
            {
                out.push(tpl.replace("{w}", w));
            }
        }
    }
    out
}

/// ai.tasks_done() — (열쇠, 글, 시각) 저장 차례. None = 파이썬 판이 오류를 낼 모양(넘김).
fn tasks_done(con: &Connection, now: NaiveDateTime) -> Option<Vec<(String, String, String)>> {
    let raw = match crate::setting::raw(con, "task_done").ok()? {
        None => return None,
        Some(crate::setting::Stored::Missing) => return Some(Vec::new()),
        Some(crate::setting::Stored::Text(s)) => match cpyjson::loads(&s) {
            Ok(v) if !v.has_lone() => v,
            Ok(_) | Err(cpyjson::Error::Unsupported(_)) => return None,
            // tasks_done 은 get_setting 이 못 읽으면 기본값({}) — try 안이라 무엇이든 빈 것
            Err(cpyjson::Error::Decode(_)) => return Some(Vec::new()),
        },
    };
    let items = match raw {
        Val::Obj(items) => items,
        x if !x.truthy() => Vec::new(),
        _ => return None, // raw.items() — try 밖(AttributeError → 500)
    };
    let cut = (now - chrono::Duration::hours(24))
        .format("%Y%m%d%H%M")
        .to_string();
    let mut out = Vec::new();
    for (k, v) in items {
        let Val::Obj(_) = v else { continue };
        let at = match v.get("at") {
            Some(Val::Str(s)) => s.clone(),
            Some(x) if x.truthy() => return None,
            _ => String::new(),
        };
        if at.as_str() < cut.as_str() {
            continue;
        }
        // v["text"] 는 글이어야 한다(`sigun in v["text"]` · 이어서 볼 일)
        let Some(Val::Str(t)) = v.get("text") else {
            return None;
        };
        out.push((k, t.clone(), at));
    }
    Some(out)
}

fn apply_tasks(r: &R, rep: &mut Map<String, Value>, sigun: Option<&str>) -> Option<()> {
    let done = tasks_done(r.cx.con, r.local)?;
    let key = crate::edit::task_key;
    let is_done = |t: &str| {
        let k = key(t);
        done.iter().any(|(d, _, _)| *d == k)
    };
    let secs = rep.get_mut("sections")?.as_array_mut()?;
    let items_of = |s: &Value| -> Option<Vec<String>> {
        s["items"]
            .as_array()?
            .iter()
            .map(|x| x.as_str().map(str::to_owned))
            .collect()
    };
    let mut mine = Vec::new();
    for s in secs.iter() {
        if CHECK_SECS.contains(&s["h"].as_str()?) {
            mine.extend(items_of(s)?.iter().map(|i| key(i)));
        }
    }
    let mut got: Vec<&(String, String, String)> = done
        .iter()
        .filter(|(k, t, _)| mine.contains(k) || sigun.is_none_or(|sg| t.contains(sg)))
        .collect();
    got.sort_by(|a, b| a.2.cmp(&b.2));
    let got_texts: Vec<&str> = got.iter().map(|(_, t, _)| t.as_str()).collect();
    let mut last_chk = None;
    for (n, s) in secs.iter_mut().enumerate() {
        let h = s["h"].as_str()?.to_owned();
        if !CHECK_SECS.contains(&h.as_str()) {
            continue;
        }
        last_chk = Some(n);
        let mut items: Vec<String> = items_of(s)?.into_iter().filter(|i| !is_done(i)).collect();
        if h == "할 일" {
            for i in dedup(follow_ups(&got_texts)) {
                if !is_done(&i) && !items.contains(&i) {
                    items.push(i);
                }
            }
            if items.is_empty() {
                items.push("남은 할 일 없음 — 정시마다 실황 · 예측 확인 유지".into());
            }
        }
        s["items"] = json!(items);
        s["texts"] = json!(items);
    }
    if !got.is_empty() {
        let i = match last_chk {
            Some(n) => n + 1,
            None => secs
                .iter()
                .position(|s| s["h"].as_str().is_some_and(|h| h.starts_with("참고")))
                .unwrap_or(secs.len()),
        };
        let mut items = Vec::new();
        for (_, t, at) in &got {
            let sl = |a: usize, b: usize| at.chars().skip(a).take(b - a).collect::<String>();
            items.push(format!("{}:{} {t}", sl(8, 10), sl(10, 12)));
        }
        secs.insert(
            i,
            json!({"h": "조치 완료", "items": items, "texts": got_texts, "on": true}),
        );
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_like_python_or_pass() {
        let p = |q: &str| params(Some(q));
        assert_eq!(p(""), Some((None, "all".into())));
        assert_eq!(p("sigun="), Some((None, "all".into())));
        assert_eq!(
            p("sigun=%EC%B0%BD%EC%9B%90&mode=evac"),
            Some((Some("창원"), "evac".into()))
        );
        assert_eq!(p("mode=xyz&x=1"), Some((None, "xyz".into())));
        for bad in [
            "base=http://x",
            "sigun=%EC%84%9C%EC%9A%B8",
            "sigun=a&sigun=b",
            "mode=a&mode=b",
            "sigun=%FF",
        ] {
            assert_eq!(p(bad), None, "{bad}");
        }
    }

    #[test]
    fn few_and_dash_head_like_python() {
        let v = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(few(v(&["a", "b", "a", "c"]), 2), "a, b 외 1곳");
        assert_eq!(few(v(&[]), 2), "");
        // re.search(r"— ([^:]+):", t)
        assert_eq!(dash_head("x — 창원: y"), Some("창원"));
        assert_eq!(dash_head("x —: y — 김해, 밀양: z"), Some("김해, 밀양"));
        assert_eq!(dash_head("x — 창원 y"), None);
        assert_eq!(
            follow_ups(&["해당 시군 재난상황실에 유선 전파 — 창원, 김해: 시간당"]),
            vec![
                "전파 회신 확인 — 창원, 김해: 시군의 통제 · 사전대피 판단 결과를 받아 기록 ([[시군 상황관리반 행동매뉴얼]])"
            ]
        );
    }

    /// AI 보고의 전망 줄 — 못 받은 예보를 '모두 큰 비 없음' 에 넣지 않는다. 다 받은 날은 앞과 같은 글
    #[test]
    fn outlook_line_names_missing_forecast() {
        let ok = json!({"level": "낮음", "parts": []});
        for miss in [true, false] {
            assert_eq!(
                body::outlook_text(&ok, miss).unwrap(),
                "전망 낮음 — 특보 · 단기예보 · 초단기 모두 큰 비 없음"
            );
        }
        let o = json!({"level": "모름", "parts": [], "miss": ["초단기예보를 받지 못함"], "had": ["특보", "단기예보"]});
        assert_eq!(
            body::outlook_text(&o, true).unwrap(),
            "전망 모름 — 특보 · 단기예보 큰 비 없음 · 초단기예보를 받지 못함 — 확인 필요"
        );
    }

    /// 묵은 적설은 잰 때를 적고 '지금 눈' 이라 하지 않는다 — 두 시간 안이면 글이 그대로
    #[test]
    fn old_snow_is_not_now() {
        let d = cpyjson::loads(
            r#"{"active": true, "tm": "202612261710", "falling": ["거창"], "siguns": {"거창": {"sd": 5, "d24": 3}}, "stations": []}"#,
        )
        .unwrap();
        let line = |now: &str| {
            let now = NaiveDateTime::parse_from_str(now, "%Y%m%d%H%M").unwrap();
            body::snow_line(&d, None, now).unwrap().unwrap()
        };
        assert_eq!(
            line("202612261910"),
            "적설: 거창 5cm(24시간 +3) · 지금 눈(실황): 거창"
        );
        assert_eq!(
            line("202612272005"),
            "적설(12.26. 17:10 관측, 그 뒤 받지 못함): 거창 5cm(24시간 +3)"
        );
    }

    #[test]
    fn when_and_next_like_python() {
        assert_eq!(when("202612051050").as_deref(), Some("12.5. 10:50"));
        assert_eq!(when("").as_deref(), Some(""));
        assert_eq!(next_hour("202612052350").as_deref(), Some("00:00 정시"));
        assert_eq!(next_hour("").as_deref(), Some("다음 정시"));
    }
}
