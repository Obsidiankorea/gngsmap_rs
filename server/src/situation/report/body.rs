//! 파이썬 판 aireport._report(경남 전체) · _report_sigun 과 그 조각(속보 · 할 일 · 별도 확인 · 살펴볼 곳 · 전망 · 조위 · 적설).

use chrono::{NaiveDateTime, TimeDelta};
use serde_json::{Map, Value, json};

use super::{
    R, Sit, few, full, g, next_hour,
    ov::{Ov, Row, pending_names},
    river::rv_name,
    sec, when,
};
use crate::{
    cpyjson::Val,
    meeting::SIGUN_FULL,
    situation::{Emd, ladder, num::Num, text},
    wiki::lookup::{Found, Site},
};

pub(super) const MAIN_AL: [&str; 2] = ["호우", "대설"];
pub(super) const TIDE_REF: &str = "고조정보 4단계와 대조기 해안침수";
pub(super) const BASE_REFS: [&str; 5] = [
    "통제·대피 기준",
    "시군 상황관리반 행동매뉴얼",
    "대피명령 길라잡이",
    "위기경보와 비상단계",
    "재난문자 송출기준",
];
const FAM_SHORT: [(&str, &str); 5] = [
    ("산사태", "산사태"),
    ("하천", "하천"),
    ("지하공간", "지하공간"),
    ("침수·해안", "침수·해안"),
    ("야외·기타", "야외"),
];
/// aireport.STL
pub(super) fn stl(st: &str) -> Option<&'static str> {
    match st {
        "met" => Some("해당"),
        "near" => Some("가까움"),
        _ => None,
    }
}

pub(super) fn main_al(name: &str) -> bool {
    MAIN_AL.iter().any(|p| name.starts_with(p))
}

/// ladders 한 줄의 (단계, 상태, 규칙)
pub(super) fn lad(c: &Value) -> Option<(&str, &str, &str)> {
    Some((c["stage"].as_str()?, c["st"].as_str()?, c["rule"].as_str()?))
}

/// 시군 상황판단의 모든 (읍면동, 유형, 줄) — 파이썬 `for r in s["emd"] for fam, cs in r["ladders"].items() for c in cs`
pub(super) fn each(s: &Sit) -> impl Iterator<Item = (&Emd, &'static str, &Value)> {
    s.emds.iter().flat_map(|e| {
        e.ladders
            .iter()
            .flat_map(move |(f, cs)| cs.iter().map(move |c| (e, *f, c)))
    })
}

/// aireport._gt — ' [기준 78% · …]' 또는 빈 글
pub(super) fn gt(c: &Value) -> Option<String> {
    let t = ladder::gap_text(c)?;
    Some(if t.is_empty() { t } else { format!(" [{t}]") })
}

/// outlook dict 의 글 목록 칸(`miss` · `had`) — 정상이면 그 칸이 없다
fn strs<'v>(o: &'v Value, k: &str) -> Vec<&'v str> {
    o[k].as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// ai.outlook_text(o) — o 는 outlook dict(JSON). `miss` 가 거짓이면 받지 못한 자료는 적지 않는다(시군마다 되풀이하지 않게)
pub(super) fn outlook_text(o: &Value, miss: bool) -> Option<String> {
    let parts = o["parts"].as_array()?;
    let one = |x: &Value| -> Option<String> {
        let name = x["name"].as_str()?;
        let Some(at) = x["at"].as_str() else {
            return Some(name.to_owned());
        };
        let how = if x["backed"].as_bool()? {
            "실황 · 초단기가 뒷받침".to_owned()
        } else if name.starts_with("내일") {
            format!("{}시간 전, 가중 {}", g(&x["age_h"])?, g(&x["w"])?)
        } else {
            format!(
                "{}시간 전 · 실황 · 초단기가 아직 못 따라옴, 가중 {}",
                g(&x["age_h"])?,
                g(&x["w"])?
            )
        };
        Some(format!("{name} {at} 발표({how})"))
    };
    let xs: Option<Vec<String>> = parts.iter().take(3).map(one).collect();
    let lost = if miss { strs(o, "miss") } else { Vec::new() };
    Some(format!(
        "전망 {} — {}",
        o["level"].as_str()?,
        text::outlook_tail(&xs?, &lost, &strs(o, "had"))
    ))
}

/// aireport._outlook(rows, n) — 우려가 큰 시군부터
pub(super) fn outlook_lines(rows: &[&Row], n: usize) -> Option<Vec<String>> {
    let mut wet: Vec<&&Row> = rows.iter().filter(|r| r.has_parts()).collect();
    wet.sort_by(|a, b| {
        b.score()
            .partial_cmp(&a.score())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut out = Vec::new();
    for r in wet.into_iter().take(n) {
        out.push(format!("{}: {}", r.sigun, outlook_text(&r.outlook, false)?));
    }
    if out.is_empty() {
        // 받지 못한 자료는 시군마다 같다 — 첫 줄 것으로
        let o = rows.first().map_or(&Value::Null, |r| &r.outlook);
        out.push(text::outlook_tail(&[], &strs(o, "miss"), &strs(o, "had")));
    }
    Some(out)
}

/// tide.summary() — 평소에는 빈 목록
pub(super) fn tide_summary(r: &R) -> Option<Vec<String>> {
    let st = &r.cx.mem.tide;
    let mut out = Vec::new();
    if let Some(s) = text::spring_text(st.get("spring"))? {
        out.push(s);
    }
    let z = |v: Option<&Value>| -> Option<Num> {
        Some(Num::opt(v)?.filter(|x| x.truthy()).unwrap_or(Num::I(0)))
    };
    for x in st.get("rows")?.as_array()? {
        let nx = x.get("next")?;
        let nst = if text::truthy(nx) {
            z(nx.get("stage"))?
        } else {
            Num::I(0)
        };
        if z(Some(x.get("stage")?))?.ge(Num::I(1))
            || nst.ge(Num::I(1))
            || text::truthy(x.get("wet")?)
        {
            out.push(text::tide_line(x, None, None)??);
        }
    }
    Some(out)
}

fn vnum(v: &Val) -> Option<Num> {
    match v {
        Val::Int(s) => s.parse().ok().map(Num::I),
        Val::Float(f) => Some(Num::F(*f)),
        _ => None,
    }
}

/// `(x or 0)` 의 수 — None · 0 이면 int 0
fn vnum_or0(v: Option<&Val>) -> Option<Num> {
    match v {
        None | Some(Val::Null) => Some(Num::I(0)),
        Some(x) => Some(vnum(x)?).map(|n| if n.truthy() { n } else { Num::I(0) }),
    }
}

/// snow.text(sigun) — Some(None) 은 눈 없음
pub(super) fn snow_text(r: &R, sigun: Option<&str>) -> Option<Option<String>> {
    if !r.snow_active() {
        return Some(None);
    }
    snow_line(&r.snow, sigun, crate::clock::now())
}

/// 적설 관측이 이만큼(시간) 넘게 묵었으면 '지금' 이라고 말하지 않는다
const SNOW_OLD_H: i64 = 2;

pub(super) fn snow_line(
    d: &Val,
    sigun: Option<&str>,
    now: NaiveDateTime,
) -> Option<Option<String>> {
    // 묵었으면 잰 때('202612261710')
    let old = match d.get("tm") {
        Some(Val::Str(tm)) => NaiveDateTime::parse_from_str(tm, "%Y%m%d%H%M")
            .is_ok_and(|t| now - t > TimeDelta::hours(SNOW_OLD_H))
            .then_some(tm),
        _ => None,
    };
    let Val::Obj(sg_all) = d.get("siguns")? else {
        return None;
    };
    let sg: Vec<&(String, Val)> = sg_all
        .iter()
        .filter(|(k, _)| sigun.is_none_or(|s| k == s))
        .collect();
    let mut keyed = Vec::new();
    for x in &sg {
        let Val::Obj(_) = &x.1 else { return None };
        keyed.push((vnum_or0(Some(x.1.get("sd")?))?.f(), *x)); // x[1]["sd"] — 없으면 KeyError
    }
    keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut parts = Vec::new();
    for (_, (k, v)) in keyed.iter().take(6) {
        let mut p = format!("{k} {}cm", vnum(v.get("sd")?)?.g());
        if let Some(d24) = v.get("d24").filter(|x| x.truthy()) {
            p += &format!("(24시간 +{})", vnum(d24)?.g());
        }
        parts.push(p);
    }
    let Val::List(stations) = d.get("stations")? else {
        return None;
    };
    let mut mt = Vec::new();
    for x in stations {
        if !x.get("mt")?.truthy() {
            continue;
        }
        if !vnum_or0(Some(x.get("sd")?))?.gt(Num::I(0)) {
            continue;
        }
        if let Some(s) = sigun {
            match x.get("sigun")? {
                Val::Str(t) if t == s => {}
                Val::Str(_) | Val::Null | Val::Int(_) | Val::Float(_) | Val::Bool(_) => continue,
                _ => return None,
            }
        }
        mt.push(x);
    }
    let mut over = Vec::new();
    for (k, v) in &sg {
        if vnum_or0(v.get("d24"))?.ge(Num::I(5)) {
            over.push(k.as_str());
        }
    }
    let fall: Vec<&str> = match d.get("falling") {
        None => Vec::new(),
        Some(Val::List(xs)) => {
            let mut out = Vec::new();
            for x in xs {
                let Val::Str(k) = x else { return None };
                if sigun.is_none_or(|s| k == s) {
                    out.push(k.as_str());
                }
            }
            out
        }
        Some(_) => return None,
    };
    let mut mts = Vec::new();
    for x in mt.iter().take(2) {
        let Val::Str(name) = x.get("name")? else {
            return None;
        };
        mts.push(format!("{name} {}cm", vnum(x.get("sd")?)?.g()));
    }
    let mut out = format!(
        "적설{}: {}",
        match old {
            Some(tm) => format!("({} 관측, 그 뒤 받지 못함)", when(tm)?),
            None => String::new(),
        },
        if parts.is_empty() {
            "평지 지점 적설 없음".to_owned()
        } else {
            parts.join(" · ")
        }
    );
    if !mt.is_empty() {
        out += &format!(" · 산지 {}", mts.join(" · "));
    }
    if !fall.is_empty() && old.is_none() {
        out += &format!(" · 지금 눈(실황): {}", fall.join(", "));
    }
    if !over.is_empty() {
        out += &format!(
            " — 24시간 신적설 5cm 넘은 시군(대설주의보 기준): {}",
            over.join(", ")
        );
    }
    Some(Some(out))
}

/// ai.rain_state(cs) — (톤, '사전대피 충족 · 통제 근접')
pub(super) fn rain_state<'v>(cs: impl IntoIterator<Item = &'v Value>) -> Option<(i64, String)> {
    let rank = |s: &str| match s {
        "긴급대피" => Some(3),
        "사전대피" => Some(2),
        "통제" => Some(1),
        _ => None,
    };
    let mut seen: Vec<(String, bool)> = Vec::new();
    for c in cs {
        let st = c["st"].as_str()?;
        if st != "met" && st != "near" {
            continue;
        }
        let k = (c["stage"].as_str()?.to_owned(), st == "met");
        if !seen.contains(&k) {
            seen.push(k);
        }
    }
    let met: Vec<String> = seen.iter().filter(|x| x.1).map(|x| x.0.clone()).collect();
    seen.retain(|(g, m)| *m || !met.contains(g));
    let mut items = Vec::new();
    for (g, m) in &seen {
        items.push((!*m, -rank(g)?, g.clone(), *m));
    }
    items.sort();
    let tone = if seen.iter().any(|(g, m)| *m && rank(g).unwrap_or(0) >= 2) {
        3
    } else if seen.iter().any(|(g, m)| *m && g == "통제") {
        2
    } else if !seen.is_empty() {
        1
    } else {
        0
    };
    let txt = items
        .iter()
        .map(|(_, _, g, m)| format!("{g} {}", if *m { "충족" } else { "근접" }))
        .collect::<Vec<_>>()
        .join(" · ");
    Some((tone, txt))
}

/// ai.stage_text(sigun, d)
fn stage_text(sigun: &str, d: &Value) -> Option<String> {
    let full = full(sigun);
    let std = d["std"].as_bool()?;
    let who = if std {
        format!("{full} 기준(거제시 매뉴얼 준용)")
    } else {
        format!("{full} 매뉴얼 기준")
    };
    let (stage, why) = (d["stage"].as_str()?, d["why"].as_str()?);
    let head = if d["set"].as_bool()? {
        format!(
            "{full} {stage} (수동 입력 · 특보 기준 {}: {why})",
            d["auto"].as_str()?
        )
    } else {
        format!("{who} {stage} ({why})")
    };
    let tail = if std {
        " · 이 시군 매뉴얼은 위키에 아직 없다"
    } else if d["draft"].as_bool()? {
        " · 매뉴얼 확정본 확인 전(참고본)"
    } else {
        ""
    };
    Some(format!("{head} — 도 단계와 별개{tail}"))
}

/// aireport._site_name
pub(super) fn site_name(x: &Site) -> String {
    let n = crate::pyjson::strip(Found::field(x, "지구명").unwrap_or_default());
    let ri = Found::field(x, "리").unwrap_or_default();
    if n.is_empty() || n.ends_with('구') {
        if ri.is_empty() {
            n.to_owned()
        } else {
            ri.to_owned()
        }
    } else {
        n.to_owned()
    }
}

pub(super) fn field<'s>(x: &'s Site, k: &str) -> &'s str {
    Found::field(x, k).unwrap_or_default()
}

/// aireport._emd_line(s, r, sites_by)
pub(super) fn emd_line(s: &Sit, e: &Emd, sb: &[(String, Vec<Site>)]) -> Option<String> {
    let bits: Vec<String> = [(0usize, "시간당"), (1, "3시간"), (3, "24시간")]
        .into_iter()
        .filter_map(|(i, lab)| e.rain[i].map(|v| format!("{lab} {}㎜", v.g())))
        .collect();
    let mut ln = format!("{} {} — {}", s.sigun, e.name, bits.join(" · "));
    if let Some(f) = e.fc6h.filter(|v| v.truthy()) {
        ln += &format!(" · 앞으로 {}시간 {}㎜", s.hours(), f.g());
    }
    if let Some(a) = e.ante
        && a.ge(Num::I(60))
    {
        ln += &format!(" · 직전 5일 {}㎜", a.g());
    }
    let mut hits = Vec::new();
    for (fam, cs) in &e.ladders {
        for c in cs {
            let (stage, st, rule) = lad(c)?;
            if let Some(w) = stl(st) {
                hits.push(format!("{fam} {stage} 기준({rule}) {w}{}", gt(c)?));
            }
        }
    }
    if !hits.is_empty() {
        ln += &format!(
            ". {}",
            hits.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        );
    }
    let empty = Vec::new();
    let here = sb
        .iter()
        .find(|(k, _)| *k == e.name)
        .map_or(&empty, |(_, v)| v);
    let names: Vec<String> = here
        .iter()
        .take(3)
        .map(|x| {
            let ppl = field(x, "인원");
            let to = field(x, "대피장소");
            format!(
                "{} {}({}{}{})",
                field(x, "유형"),
                site_name(x),
                field(x, "리"),
                if ["", "-"].contains(&ppl) {
                    String::new()
                } else {
                    format!(", {ppl}명")
                },
                if ["", "-"].contains(&to) {
                    String::new()
                } else {
                    format!(" → {to}")
                }
            )
        })
        .collect();
    if !names.is_empty() {
        ln += &format!(". 우려지역: {}", names.join(", "));
    }
    Some(ln)
}

/// aireport._ante_note(sits)
pub(super) fn ante_note(sits: &[std::rc::Rc<Sit>]) -> Option<String> {
    let a = sits.iter().map(|s| &s.v["ante"]).find(|a| text::truthy(a));
    Some(match a {
        Some(a) if a.get("ok").is_some_and(text::truthy) => {
            "직전 5일 강우는 대시보드가 격자로 계산했다(읍면동 최대 칸). 산림청 산사태 예측정보 · 토양함수 · 하천 수위는 따로 확인".into()
        }
        Some(a) => format!(
            "직전 5일 강우는 계산하지 못했다 — 정시 격자 {}시간치뿐(5일 = {}시간 필요). 산림청 산사태 예측정보 · 토양함수 · 하천 수위도 따로 확인",
            text::py_str(a.get("have").unwrap_or(&Value::Null))?,
            text::py_str(a.get("want").unwrap_or(&Value::Null))?
        ),
        None => "직전 5일 강우 · 산림청 산사태 예측정보 · 토양함수 · 하천 수위는 따로 확인".into(),
    })
}

/// RV_NAME[s['fc']['lv']] 이 붙은 '이름 단계'
fn fld_name(x: &Value) -> Option<String> {
    Some(format!(
        "{} {}",
        text::py_str(x.get("name")?)?,
        rv_name(&x["fc"]["lv"])?
    ))
}

/// ai.flood_of(sigun) — 그 시군 지점이거나 주의 지역에 그 시군이 적힌 홍수예보
pub(super) fn flood_of<'a>(r: &'a R, sigun: &str) -> Option<Vec<&'a Value>> {
    let f = full(sigun);
    let mut out = Vec::new();
    for s in &r.river.flood {
        let area = match s["fc"].get("area") {
            None | Some(Value::Null) => "",
            Some(Value::String(a)) => a.as_str(),
            Some(x) if !text::truthy(x) => "",
            Some(_) => return None,
        };
        if s.get("sigun").and_then(Value::as_str) == Some(sigun) || area.contains(f) {
            out.push(s);
        }
    }
    Some(out)
}

/// `ai.flood_of(sigun) if sigun else river.flood()`
pub(super) fn fld_scope<'a>(r: &'a R, sigun: Option<&str>) -> Option<Vec<&'a Value>> {
    match sigun {
        Some(sg) => flood_of(r, sg),
        None => Some(r.river.flood.iter().collect()),
    }
}

/// aireport._river_tasks(sigun)
fn river_tasks(r: &R, sigun: Option<&str>) -> Option<Vec<String>> {
    let fld = fld_scope(r, sigun)?;
    let mut dams = Vec::new();
    for d in &r.river.rows {
        if d.get("kind")? == "wl" || !d.get("rise").is_some_and(text::truthy) {
            continue;
        }
        let mine = sigun.is_none_or(|sg| {
            d.get("sigun").and_then(Value::as_str) == Some(sg)
                || d.get("up").is_some_and(text::truthy)
        });
        if mine {
            dams.push(text::py_str(d.get("name")?)?);
        }
    }
    let mut t = Vec::new();
    if !fld.is_empty() {
        let xs: Option<Vec<String>> = fld.iter().map(|s| fld_name(s)).collect();
        t.push(format!(
            "홍수특보 발령 — {}: 홍수통제소 재난문자 송출 여부 확인, 시군 하천변 통제 · 대피 기준 대조 ([[하천 홍수예보와 홍수특보]] · [[재난문자 표준문안]])",
            few(xs?, 6)
        ));
    }
    if !dams.is_empty() {
        t.push(format!(
            "댐 방류 증가 — {}: 관리기관에 방류 계획 · 사전예고 여부 확인, 하류 침수 예찰 ([[비상단계별 협업부서 임무]] · [[행동요령 카드 목록]])",
            few(dams, 4)
        ));
    }
    Some(t)
}

/// aireport._tasks
#[allow(clippy::too_many_arguments)]
pub(super) fn tasks(
    r: &R,
    stage: &Value,
    relay_where: &str,
    s_list: &[std::rc::Rc<Sit>],
    night: bool,
    cbs: &[String],
    sg_for_relay: &str,
    sigun: Option<&str>,
) -> Option<Vec<String>> {
    let mut t = Vec::new();
    if text::truthy(stage) && stage["stage"].as_str()? != "상시대비" {
        t.push(format!(
            "도 {} 근무 중으로 본다 — 이 단계 근무 · 임무 유지, 실제와 다르면 왼쪽 특보 아이콘에서 단계 수정 ([[위기경보와 비상단계]])",
            stage["stage"].as_str()?
        ));
    }
    if !relay_where.is_empty() {
        t.push(format!(
            "{sg_for_relay}재난상황실에 유선 전파 — {relay_where}: 시간당 {}㎜ 이상(또는 일 {}㎜ 이상), 우려지역 통제·사전대피 여부 판단 요청, 통화 기록 남기기 ([[시군 상황관리반 행동매뉴얼]])",
            r.rule("상황전파_1시간"),
            r.rule("상황전파_일")
        ));
    }
    let (mut emerg, mut pre, mut ctrl) = (Vec::new(), Vec::new(), Vec::new());
    for s in s_list {
        for (e, fam, c) in each(s) {
            let (stage, st, _) = lad(c)?;
            if st != "met" {
                continue;
            }
            let w = format!("{} {} {fam}", s.sigun, e.name);
            match stage {
                "긴급대피" => emerg.push(w),
                "사전대피" => pre.push(w),
                _ => ctrl.push(w),
            }
        }
    }
    if !emerg.is_empty() {
        t.push(format!("긴급대피 실황 기준 해당 — {}: 시장·군수 보고, 대피명령 검토 지원, 대피 현황(세대 · 인원) 파악 ([[대피명령 길라잡이]] · [[통제·대피 기준]])", few(emerg, 6)));
    }
    if !pre.is_empty() {
        t.push(format!("사전대피 기준 해당 — {}: 상황판단회의로 사전대피 권고 검토, 취약계층 먼저 · 일몰 전 원칙 ([[대피명령 길라잡이]])", few(pre, 6)));
    }
    if !ctrl.is_empty() {
        t.push(format!("통제 기준 해당 — {}: 통제 상황 확인 (지하차도 · 하천변 산책로 · 둔치주차장 · 산사태 지구) ([[통제·대피 기준]])", few(ctrl, 6)));
    }
    if !cbs.is_empty() {
        t.push(format!(
            "긴급재난문자 기준({}) 해당 가능 — {}: 기상청 송출 여부 확인, 시군 문자 문안 ([[재난문자 송출기준]] · [[재난문자 표준문안]])",
            r.cbs_rule(),
            few(cbs.to_vec(), 8)
        ));
    }
    t.extend(river_tasks(r, sigun)?);
    if night {
        t.push("야간(취약시간대) — 현장 확인은 2인 1조, 단독 출입 · 붕괴 위험지역 접근 금지 ([[시군 상황관리반 행동매뉴얼]])".into());
    }
    if t.is_empty() {
        t.push(if r.warn().is_empty() {
            "특이사항 없음 — 정시마다 실황 · 예측 확인 유지".into()
        } else {
            "받지 못한 자료부터 직접 확인 — 받은 자료로는 특이사항 없음".into()
        });
    }
    Some(t)
}

/// aireport._gaps — 별도 확인 필요
pub(super) fn gaps(s_list: &[std::rc::Rc<Sit>]) -> Option<Vec<String>> {
    let mut unk: Vec<(String, Vec<String>)> = Vec::new();
    for s in s_list {
        for (e, fam, c) in each(s) {
            let (stage, st, rule) = lad(c)?;
            if st != "unknown" {
                continue;
            }
            let k = format!("{fam} {stage} — {rule}");
            let v = format!("{} {}", s.sigun, e.name);
            match unk.iter_mut().find(|(x, _)| *x == k) {
                Some((_, xs)) => xs.push(v),
                None => unk.push((k, vec![v])),
            }
        }
    }
    let mut out: Vec<String> = unk
        .into_iter()
        .map(|(k, v)| format!("{k}: 자료가 없어 판단 못 함 — {}", few(v, 4)))
        .collect();
    let fams: Vec<&str> = s_list
        .iter()
        .flat_map(|s| s.risk_total.iter().map(|(f, _)| *f))
        .collect();
    if fams.contains(&"산사태") {
        out.push("산사태 — 산림청 예측정보는 시군 단위 주의보 · 경보만 받는다(예비경보 · 읍면동 토양함수는 없다): 산사태정보시스템 · 현장으로 확인".into());
    }
    if fams.contains(&"하천") {
        out.push("하천 — 제방 만수위 90% · 교량 수위 90% · 댐 방류 협의 자료가 없다: 현장 · 댐 관리기관에 확인".into());
        let mut pr = Vec::new();
        for s in s_list {
            for x in s.flood() {
                if Num::of(&x["fc"]["lv"])?.eq(Num::I(2)) {
                    pr.push(text::py_str(x.get("name")?)?);
                }
            }
        }
        if !pr.is_empty() {
            out.push(format!("하천 — 홍수주의보 발령 {}: 지금은 통제로 봤다. 위키 표 긴급대피 칸에도 적혀 있어 시군 기준 확인 ([[통제·대피 기준]] · [[시군별 통제·대피계획]])", few(pr, 4)));
        }
        let mut dm = Vec::new();
        for s in s_list {
            let rv = &s.v["river"];
            let dams = if text::truthy(rv) {
                rv.get("dams")
            } else {
                None
            };
            let Some(dams) = dams.filter(|d| text::truthy(d)) else {
                continue;
            };
            for d in dams.as_array()? {
                if text::truthy(d.get("rise")?) {
                    dm.push(text::py_str(d.get("name")?)?);
                }
            }
        }
        if !dm.is_empty() {
            out.push(format!("댐 방류 — {} 증가는 실황이다. 긴급대피 조건 '호우 중 댐 방류 예보' 는 판단 못 함 · 하류 수위 영향 모름: 관리기관 확인", few(dm, 4)));
        }
    }
    if fams.contains(&"지하공간") {
        out.push("지하공간 — 침수심 5㎝ · 현장 CCTV 자료가 없다: 담당자 현장 확인".into());
    }
    Some(out)
}

/// aireport._relay_txt
fn relay_txt(r: &R, x: &Row) -> String {
    if x.r1.ge(Num::I(r.rule("상황전파_1시간"))) {
        format!(
            "{}({} 시간당 {}㎜)",
            x.sigun,
            x.emd1.as_deref().unwrap_or("None"),
            x.r1.g()
        )
    } else {
        format!("{}(24시간 {}㎜)", x.sigun, x.r24.g())
    }
}

/// 시군 비상단계(평시가 아닌 것) — own
fn own(r: &R, o: &Ov) -> Option<Vec<(&'static str, Value)>> {
    let mut out = Vec::new();
    for (sg, _) in SIGUN_FULL {
        let al: Vec<&str> = o
            .rows
            .iter()
            .find(|x| x.sigun == sg)
            .map(|x| x.alerts.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let pd = pending_names(&o.pending, sg)?;
        out.push((sg, r.sigun_stage(sg, &al, &pd)));
    }
    Some(out)
}

/// aireport._flash_all
fn flash_all(r: &R, o: &Ov, sits: &[std::rc::Rc<Sit>], own: &[(&str, Value)]) -> Option<Value> {
    let mut parts = vec![format!("{} 실황", when(&o.tm)?)];
    // 특보를 확인하지 못했으면 다른 말이 있어도 속보에 적는다
    parts.extend(r.age.miss());
    let plain = parts.len();
    if text::truthy(&o.stage) {
        parts.push(format!(
            "도 비상단계 {}({})",
            o.stage["stage"].as_str()?,
            o.stage["why"].as_str()?
        ));
    }
    let mut up = Vec::new();
    for (sg, d) in own {
        if d["stage"] != "평시" {
            up.push(format!(
                "{} {}{}",
                full(sg),
                d["stage"].as_str()?,
                if d["set"].as_bool()? {
                    "(수동 입력)"
                } else {
                    ""
                }
            ));
        }
    }
    if !up.is_empty() {
        parts.push(format!("시군 비상단계 {}", up.join(", ")));
    }
    let (mut tone, mut hit) = (Num::I(0), Vec::new());
    for s in sits {
        let (t, txt) = rain_state(
            s.emds
                .iter()
                .flat_map(|e| e.ladders.iter().flat_map(|(_, v)| v)),
        )?;
        if t != 0 {
            hit.push(format!("{} {txt}", s.sigun));
        }
        tone = tone.max(Num::I(t));
    }
    if !hit.is_empty() {
        parts.push(format!("우려지역 기준: {}", few(hit, 4)));
    }
    if let Some(rs) = &r.river.summary
        && rs.n > 0
    {
        parts.push(format!(
            "하천 {}{}",
            rs.top,
            if rs.n > 1 {
                format!(" 외 {}곳", rs.n - 1)
            } else {
                String::new()
            }
        ));
        tone = tone.max(if rs.tone.ge(Num::I(3)) {
            Num::I(3)
        } else {
            rs.tone
        });
    }
    let fl = &r.river.flood;
    if !fl.is_empty() {
        let xs: Option<Vec<String>> = fl.iter().map(fld_name).collect();
        parts.push(format!("홍수예보 {}", few(xs?, 2)));
        tone = tone.max(Num::of(&fl[0]["fc"]["lv"])?);
    }
    if parts.len() == plain {
        if o.warn.is_empty() {
            parts.push("경남 전체 평시 — 호우특보 · 우려지역 기준 근접 없음".into());
        } else {
            parts.extend(o.have.vsrt_miss());
            parts.push(r.none("우려지역 기준 근접 없음"));
        }
    }
    Some(json!({"tone": tone.json(), "text": parts.join(" · ")}))
}

/// aireport._flash_sigun
fn flash_sigun(r: &R, s: &Sit, full_name: &str) -> Option<Value> {
    let (tone0, rain) = rain_state(
        s.emds
            .iter()
            .flat_map(|e| e.ladders.iter().flat_map(|(_, v)| v)),
    )?;
    let mut tone = Num::I(tone0);
    let pd: Option<Vec<&str>> = s
        .pending()
        .iter()
        .map(|p| p.get("name")?.as_str())
        .collect();
    let sd = r.sigun_stage(s.sigun, &s.alerts(), &pd?);
    let mut txt = format!("{} 실황 · {full_name}", when(s.tm())?);
    txt += &format!(
        " 비상단계 {}{}",
        sd["stage"].as_str()?,
        if sd["set"].as_bool()? {
            format!("(수동 입력 · 특보 기준 {})", sd["auto"].as_str()?)
        } else {
            String::new()
        }
    );
    if let Some(m) = r.age.miss() {
        txt += &format!(" · {m}");
    }
    txt += &format!(
        " · 우려지역 기준: {}",
        if rain.is_empty() {
            r.none("넘은 곳 없음")
        } else {
            rain
        }
    );
    let rv = &s.v["river"];
    if text::truthy(rv) {
        let st = rv["stage"].as_i64()?;
        if st >= 1 {
            // 묵은 값이면 잰 시각을 앞에('14:10 경보 수위')
            txt += &format!(
                " · 하천 {} {}{} 수위",
                text::py_str(&rv["name"])?,
                rv["late"]
                    .as_str()
                    .map_or(String::new(), |t| format!("{t} ")),
                rv_name(&rv["stage"])?
            );
            tone = tone.max(Num::I(if st >= 3 { 3 } else { st }));
        }
    }
    let fl = s.flood();
    if !fl.is_empty() {
        let xs: Option<Vec<String>> = fl.iter().take(2).map(fld_name).collect();
        txt += &format!(" · 홍수예보 {}", xs?.join(", "));
        tone = tone.max(Num::of(&fl[0]["fc"]["lv"])?);
    }
    // max((rank, met, emd, fam, c) …, key=x[:2]) — 같으면 앞의 것
    let rank = |st: &str| match st {
        "긴급대피" => Some(3),
        "사전대피" => Some(2),
        "통제" => Some(1),
        _ => None,
    };
    let mut best: Option<((i64, bool), &Emd, &str, &Value)> = None;
    for (e, fam, c) in each(s) {
        let (stage, st, _) = lad(c)?;
        if !(st == "met" || st == "near") || !c.get("gap").is_some_and(text::truthy) {
            continue;
        }
        let k = (rank(stage)?, st == "met");
        if best.as_ref().is_none_or(|b| k > b.0) {
            best = Some((k, e, fam, c));
        }
    }
    if let Some((_, e, fam, c)) = best {
        txt += &format!(
            ". 가장 센 기준: {} {fam} {} — {}",
            e.name,
            c["stage"].as_str()?,
            ladder::gap_text(c)?
        );
    }
    Some(json!({"tone": tone.json(), "text": txt}))
}

fn questions_all() -> Value {
    super::questions(false)
}

/// aireport._report(base, None, "all") — 경남 전체
pub(super) fn report_all(r: &R) -> Option<Map<String, Value>> {
    let o = r.ov()?;
    let rows: Vec<&Row> = o.rows.iter().collect();
    let mut hoou = Vec::new();
    let mut others = Vec::new();
    for gp in &o.groups {
        let name = gp["name"].as_str()?;
        if main_al(name) {
            let sg: Option<Vec<&str>> = gp
                .get("siguns")?
                .as_array()?
                .iter()
                .map(Value::as_str)
                .collect();
            hoou.push(format!(
                "{name} {}개 시군({})",
                sg.as_ref()?.len(),
                sg?.join("·")
            ));
        } else {
            others.push(name);
        }
    }
    let mut sit = vec![format!(
        "{} 실황{}{}",
        when(&o.tm)?,
        if o.night {
            " · 취약시간대(21~06시)"
        } else {
            ""
        },
        if o.computed {
            " · 특보는 산출값(가상)"
        } else {
            ""
        }
    )];
    let names = format!(
        "{}{}",
        if hoou.is_empty() {
            "호우 · 대설특보 없음".to_owned()
        } else {
            hoou.join(" · ")
        },
        if others.is_empty() {
            String::new()
        } else {
            format!(" · 그 밖에 {}", others.join(", "))
        }
    );
    sit.push(format!("특보: {}", r.age.text(&names)));
    if text::truthy(&o.stage) {
        sit.push(text::do_text(&o.stage)?);
    }
    let own = own(r, &o)?;
    let mut up = Vec::new();
    for (sg, d) in &own {
        if d["stage"] == "평시" {
            continue;
        }
        up.push(format!(
            "{} {}{}",
            full(sg),
            d["stage"].as_str()?,
            if d["set"].as_bool()? {
                format!("(수동 입력 · 특보 기준 {})", d["auto"].as_str()?)
            } else {
                format!("({})", d["why"].as_str()?)
            }
        ));
    }
    sit.push(format!(
        "시군 비상단계(거제 · 통영은 자기 매뉴얼, 나머지는 거제 기준 준용 — 평시가 아닌 시군만): {} — 도 단계와 별개",
        r.no_stage(&if up.is_empty() {
            "모든 시군 평시".to_owned()
        } else {
            up.join(" · ")
        })
    ));
    // max(wet, key=fc_sum) — 같으면 앞의 것
    let mut top_fc: Option<&Row> = None;
    for x in &rows {
        let Some(f) = x.fc_sum.filter(|v| v.truthy()) else {
            continue;
        };
        if top_fc.is_none_or(|t| f.gt(t.fc_sum.unwrap_or(Num::I(0)))) {
            top_fc = Some(x);
        }
    }
    if let Some(rs) = &r.river.summary {
        sit.push(rs.text.clone());
    }
    if let Some(sn) = snow_text(r, None)? {
        sit.push(sn);
    }
    sit.push(format!(
        "앞으로 {}시간: {}",
        o.have.hours(),
        match top_fc {
            Some(t) => format!(
                "가장 많은 곳 {} {} {}㎜(최대 시간당 {}㎜)",
                t.sigun,
                text::py_str(&t.fc_emd)?,
                t.fc_sum?.g(),
                t.fc_peak?.g()
            ),
            None => o.no_rain_fc(),
        }
    ));
    let relay: Vec<&Row> = rows.iter().copied().filter(|x| x.relay).collect();
    let cbs: Vec<String> = rows
        .iter()
        .filter(|x| x.cbs)
        .map(|x| x.sigun.to_owned())
        .collect();
    let focus: Vec<&str> = rows
        .iter()
        .filter(|x| x.relay || !x.alerts.is_empty())
        .map(|x| x.sigun)
        .take(3)
        .collect();
    let sits: Vec<std::rc::Rc<Sit>> = focus.iter().map(|sg| r.sit(sg)).collect::<Option<_>>()?;
    let mut imp = Vec::new();
    if !relay.is_empty() {
        imp.push(format!(
            "{} 넘은 시군 {}곳: {}",
            r.relay_rule(),
            relay.len(),
            few(relay.iter().map(|x| relay_txt(r, x)), 8)
        ));
    }
    if !cbs.is_empty() {
        imp.push(format!("긴급재난문자 기준 해당 가능: {}", cbs.join(", ")));
    }
    for s in &sits {
        let mut hits = Vec::new();
        for (e, fam, c) in each(s) {
            let (stage, st, _) = lad(c)?;
            if st == "met" && stage != "통제" {
                hits.push(format!("{} {fam} {stage}", e.name));
            }
        }
        if !hits.is_empty() {
            imp.push(format!("{}: 대피 기준 해당 — {}", s.sigun, few(hits, 5)));
        }
    }
    if !r.river.flood.is_empty() {
        let xs: Option<Vec<String>> = r.river.flood.iter().map(text::fld_text).collect();
        imp.push(format!("홍수예보 발령: {}", few(xs?, 6)));
    }
    if imp.is_empty() {
        imp.push(r.none("기준을 넘은 곳 없음"));
    }
    let t = tasks(
        r,
        &o.stage,
        &few(relay.iter().map(|x| x.sigun.to_owned()), 8),
        &sits,
        o.night,
        &cbs,
        "해당 시군 ",
        None,
    )?;
    let mut look = Vec::new();
    for s in &sits {
        let sb = r.sites_by(s.sigun)?;
        for e in s.emds.iter().filter(|e| !e.risk.is_empty()).take(2) {
            look.push(emd_line(s, e, &sb)?);
        }
    }
    let mut nxt = vec![format!("{} 실황 · 초단기 새 발표", next_hour(&o.tm)?)];
    let st = o.stage_name();
    if st != Some("비상 2단계") {
        nxt.push(if st == Some("비상 1단계") {
            format!(
                "호우경보 {}개 시군 이상 → 도 비상 2단계",
                r.rule("비상2단계_호우경보_시군")
            )
        } else {
            format!(
                "호우주의보 {}개 시군 이상 → 도 비상 1단계",
                r.rule("비상1단계_호우주의보_시군")
            )
        });
    }
    nxt.push(ante_note(&sits)?);
    let tide = tide_summary(r)?;
    let mut ol = outlook_lines(&rows, 6)?;
    ol.extend(tide.iter().cloned());
    let mut secs = vec![
        sec("상황", sit),
        sec("전망 — 특보 · 단기예보 · 초단기", ol),
        sec("중요한 점", imp),
        sec("할 일", t),
    ];
    let gp = gaps(&sits)?;
    if !gp.is_empty() {
        secs.push(sec("별도 확인 필요", gp));
    }
    if look.is_empty() {
        look.push(r.none("특별히 살펴볼 읍면동 없음"));
    }
    secs.push(sec("살펴볼 곳", look));
    secs.push(sec("다음 확인", nxt));
    let mut names: Vec<&str> = BASE_REFS.to_vec();
    names.push("상황판단회의");
    if !tide.is_empty() {
        names.push(TIDE_REF);
    }
    secs.push(sec("참고 — 위키 · 책자", r.refs(&names)?));
    let mut m = Map::new();
    m.insert("scope".into(), json!("경남"));
    m.insert("title".into(), json!("경남 전체"));
    m.insert("tm".into(), json!(o.tm));
    m.insert("flash".into(), flash_all(r, &o, &sits, &own)?);
    m.insert("sections".into(), Value::Array(secs));
    m.insert("questions".into(), questions_all());
    Some(m)
}

/// aireport._report_sigun(base, sigun)
pub(super) fn report_sigun(r: &R, sigun: &str) -> Option<Map<String, Value>> {
    let s = r.sit(sigun)?;
    let sb = r.sites_by(sigun)?;
    let mut sit = vec![format!(
        "{} 실황{}",
        when(s.tm())?,
        if s.night() {
            " · 취약시간대(21~06시)"
        } else {
            ""
        }
    )];
    let al = s.alerts();
    let pd: Vec<&str> = s
        .pending()
        .iter()
        .map(|p| p.get("name")?.as_str())
        .collect::<Option<_>>()?;
    let names = format!(
        "{}{}",
        if al.is_empty() {
            "없음".to_owned()
        } else {
            al.join(", ")
        },
        if pd.is_empty() {
            String::new()
        } else {
            format!(" · 예비 {}", pd.join(", "))
        }
    );
    sit.push(format!("특보: {}", r.age.text(&names)));
    if text::truthy(&s.v["stage"]) {
        sit.push(text::do_text(&s.v["stage"])?);
    }
    let sd = r.sigun_stage(sigun, &al, &pd);
    sit.push(format!("시군 비상단계: {}", stage_text(sigun, &sd)?));
    sit.push(outlook_text(&s.v["outlook"], true)?);
    if let Some(t) = s.v["tide"].as_str().filter(|t| !t.is_empty()) {
        sit.push(t.to_owned());
    }
    let mut rt: Vec<&(&str, i64)> = s.risk_total.iter().collect();
    rt.sort_by_key(|x| std::cmp::Reverse(x.1));
    let rt: Option<Vec<String>> = rt
        .iter()
        .map(|(k, v)| {
            FAM_SHORT
                .iter()
                .find(|(f, _)| f == k)
                .map(|(_, sh)| format!("{sh} {v}"))
        })
        .collect();
    sit.push(format!("우려지역(위키): {}", rt?.join(" · ")));
    sit.push(text::river_text(&s.v["river"], s.flood())?);
    if let Some(sn) = snow_text(r, Some(sigun))? {
        sit.push(sn);
    }
    let relay: Vec<&Emd> = s.emds.iter().filter(|e| e.relay).collect();
    let mut imp = Vec::new();
    if !relay.is_empty() {
        let mut rl: Vec<(f64, &Emd)> = relay
            .iter()
            .map(|e| (e.rain[0].filter(|v| v.truthy()).map_or(0.0, Num::f), *e))
            .collect();
        rl.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let xs: Option<Vec<String>> = rl
            .iter()
            .take(8)
            .map(|(_, e)| Some(format!("{}({}㎜/h)", e.name, e.rain[0]?.g())))
            .collect();
        imp.push(format!(
            "{} 넘은 읍면동 {}곳: {}",
            r.relay_rule(),
            relay.len(),
            xs?.join(", ")
        ));
    }
    for (e, fam, c) in each(&s) {
        let (stage, st, rule) = lad(c)?;
        if st == "met" {
            imp.push(format!("{} {fam} {stage} 기준 해당 — {rule}", e.name));
        }
    }
    let cbs: Vec<String> = s
        .emds
        .iter()
        .filter(|e| Sit::cbs(e))
        .map(|e| e.name.clone())
        .collect();
    if !cbs.is_empty() {
        imp.push(format!(
            "긴급재난문자 기준 해당 가능: {}",
            few(cbs.clone(), 8)
        ));
    }
    let rv = &s.v["river"];
    if text::truthy(rv) && rv["stage"].as_i64()? >= 2 {
        imp.push(format!(
            "하천 수위: {} {}{} 수위 이상({}m){} — 하천변 통제 · 대피 판단 확인(홍수통제소 홍수정보)",
            text::py_str(&rv["name"])?,
            rv["late"]
                .as_str()
                .map_or(String::new(), |t| format!("{t} ")),
            rv_name(&rv["stage"])?,
            Num::of(&rv["wl"])?.f2(),
            if rv["late"].is_string() {
                ", 그 뒤 수위를 받지 못함"
            } else {
                ""
            }
        ));
    }
    if !s.flood().is_empty() {
        let xs: Option<Vec<String>> = s.flood().iter().map(text::fld_text).collect();
        imp.push(format!("홍수예보 발령: {}", few(xs?, 6)));
    }
    if imp.is_empty() {
        imp.push(r.none("기준을 넘은 곳 없음"));
    }
    let full_name = full(sigun);
    let sl = vec![s.clone()];
    let t = tasks(
        r,
        &s.v["stage"],
        &few(relay.iter().map(|e| e.name.clone()), 6),
        &sl,
        s.night(),
        &cbs,
        &format!("{full_name} "),
        Some(sigun),
    )?;
    let mut look = Vec::new();
    for e in s.emds.iter().filter(|e| !e.risk.is_empty()).take(4) {
        look.push(emd_line(&s, e, &sb)?);
    }
    let mut nxt = vec![format!("{} 실황 · 초단기 새 발표", next_hour(s.tm())?)];
    let mut near = Vec::new();
    for (e, fam, c) in each(&s) {
        let (stage, st, rule) = lad(c)?;
        if st == "near" {
            near.push(format!("{} {fam} {stage}({rule}){}", e.name, gt(c)?));
        }
    }
    if !near.is_empty() {
        nxt.push(format!(
            "가까워진 기준: {}",
            near.iter().take(4).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    if s.night() {
        nxt.push("취약시간대 — 시간당 30㎜ 이상 예보가 나오면 산사태 사전대피 조건".into());
    }
    nxt.push(ante_note(&sl)?);
    let mut secs = vec![sec("상황", sit), sec("중요한 점", imp), sec("할 일", t)];
    let gp = gaps(&sl)?;
    if !gp.is_empty() {
        secs.push(sec("별도 확인 필요", gp));
    }
    if look.is_empty() {
        look.push("우려지역이 있는 읍면동에 비 없음".into());
    }
    secs.push(sec("살펴볼 곳", look));
    secs.push(sec("다음 확인", nxt));
    let mut names: Vec<&str> = vec![full_name];
    names.extend(BASE_REFS);
    names.push("시군별 통제·대피계획");
    if s.v["tide"].as_str().is_some_and(|t| !t.is_empty()) {
        names.push(TIDE_REF);
    }
    secs.push(sec("참고 — 위키 · 책자", r.refs(&names)?));
    let mut m = Map::new();
    m.insert("scope".into(), json!(sigun));
    m.insert("title".into(), json!(full_name));
    m.insert("tm".into(), s.v["tm"].clone());
    m.insert("flash".into(), flash_sigun(r, &s, full_name)?);
    m.insert("sections".into(), Value::Array(secs));
    m.insert("questions".into(), super::questions(true));
    Some(m)
}
