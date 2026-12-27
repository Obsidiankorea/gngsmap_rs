//! 도 · 시군 비상단계 — 파이썬 판 `ai.sigun_stages(queries.alerts()["data"], ai.overrides())`(GET /api/ai/sigunstage).
//!
//! 특보 스냅숏 · 사람이 바꾼 값(설정 `sigun_stage_over`)은 DB, 도 단계 문턱은 위키 판정값(`rules`).
//! 파이썬 판이 예외(500)를 낼 모양이거나 같은 값을 장담 못 하는 모양(특보 이름 · 시군이 글이 아님, 짝 없는 서로게이트,
//! 글 아닌 바꾼 시각 등)이면 None — 넘긴다.

use chrono::{Duration, NaiveDateTime};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use super::rules::Rules;
use crate::{
    alertage::{self, Age},
    cpyjson::{self, Val},
    meeting::SIGUN_FULL,
    regions::ORDER,
};

const DO_ORDER: [&str; 5] = [
    "상시대비",
    "초기대응",
    "비상 1단계",
    "비상 2단계",
    "비상 3단계",
];
const OVER_TTL_H: i64 = 24;

/// 특보구역이 나뉜 군 — domain.regions.SUBZONES(차례 그대로)
const SUBZONES: [(&str, &[&str]); 5] = [
    ("합천", &["합천서북부", "합천중부", "합천남부"]),
    ("산청", &["산청북부", "산청서남부", "산청동남부"]),
    ("함양", &["함양중부", "함양서북부"]),
    ("거창", &["거창북부", "거창남부"]),
    ("하동", &["하동북부", "하동남부"]),
];

/// 시군 매뉴얼의 단계 표 — ai.SIGUN_STAGE(거제 · 통영)와 _STD(거제 준용)
struct Manual {
    src: &'static str,
    draft: bool,
    std: bool,
    base: &'static str,
    order: &'static [&'static str],
    rules: &'static [(
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
    )],
    work: &'static [(&'static str, &'static str)],
}

const GEOJE_ORDER: [&str; 5] = [
    "평시",
    "준비(관심)",
    "비상 1단계",
    "비상 2단계",
    "비상 3단계",
];
const GEOJE_RULES: [(&str, &[&str], &[&str]); 4] = [
    ("비상 3단계", &["태풍경보"], &[]),
    ("비상 2단계", &["호우경보", "태풍주의보"], &[]),
    ("비상 1단계", &["호우주의보"], &["태풍"]),
    ("준비(관심)", &["강풍주의보"], &["호우"]),
];
const STD_DO: &str = "이 시군 매뉴얼의 해당 단계 업무에 따른다(위키에 아직 없음)";

const GEOJE: Manual = Manual {
    src: "거제시 단계별 업무 p.28",
    draft: false,
    std: false,
    base: "평시",
    order: &GEOJE_ORDER,
    rules: &GEOJE_RULES,
    work: &[
        (
            "평시",
            "주간 재난대응과 풍수해재난팀 상시 대기, 야간 상황관리팀 1명",
        ),
        (
            "준비(관심)",
            "상황관리팀 1명 + 풍수해재난팀 2명(관내 비상대기)",
        ),
        (
            "비상 1단계",
            "재대본 운영 — 풍수해재난팀 3명 · 상황관리팀 1명 · 실무반 18명, 면·동 근무 1~2명",
        ),
        (
            "비상 2단계",
            "풍수해재난팀 6명 · 상황관리팀 2명 · 실무반 23명, 전 직원 1/4 근무",
        ),
        ("비상 3단계", "비상 2단계와 같은 편성, 전 직원 1/2 근무"),
    ],
};

const TONGYEONG: Manual = Manual {
    src: "통영시 단계별 업무 p.30",
    draft: true,
    std: false,
    base: "평시",
    order: &["평시", "비상 1단계", "비상 2·3단계"],
    rules: &[
        (
            "비상 2·3단계",
            &["호우경보", "대설경보", "태풍주의보", "태풍경보"],
            &[],
        ),
        ("비상 1단계", &["호우주의보", "대설주의보"], &["태풍"]),
    ],
    work: &[
        (
            "평시",
            "기상 모니터링, (필요시) 상황판단회의(매뉴얼 '평시 및 초기대응')",
        ),
        (
            "비상 1단계",
            "상황판단회의, 지대본 비상근무, 현장 안전관리, (필요시) 위험지역 통제·대피",
        ),
        (
            "비상 2·3단계",
            "지대본 비상근무 격상, 현장 안전관리 지속, 위험지역 통제·대피, 피해 수습·이재민 지원, 응급복구",
        ),
    ],
};

const STD: Manual = Manual {
    src: "거제시 매뉴얼 준용(이 시군 매뉴얼은 위키에 아직 없다)",
    draft: true,
    std: true,
    base: "평시",
    order: &GEOJE_ORDER,
    rules: &GEOJE_RULES,
    work: &[
        ("평시", STD_DO),
        ("준비(관심)", STD_DO),
        ("비상 1단계", STD_DO),
        ("비상 2단계", STD_DO),
        ("비상 3단계", STD_DO),
    ],
};

fn manual(sigun: &str) -> &'static Manual {
    match sigun {
        "거제" => &GEOJE,
        "통영" => &TONGYEONG,
        _ => &STD,
    }
}

/// 특보 묶음 하나 — 파이썬 판이 쓰는 칸만, 글 · 글 목록일 때만 받는다.
struct Group {
    name: String,
    sea: bool,
    /// None = 칸 없음(파이썬 판 `g.get("siguns", [])` 는 빈 목록, `g["siguns"]` 는 KeyError)
    siguns: Option<Vec<String>>,
    regions: Vec<String>,
}

struct Pending {
    name: String,
    sigun: Option<String>,
}

fn strs(v: &Val) -> Option<Vec<String>> {
    match v {
        Val::List(xs) => xs
            .iter()
            .map(|x| match x {
                Val::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

type Alerts = (Vec<Group>, Vec<Pending>, Age);

/// `queries.alerts().get("data") or {}` 의 groups · pending 과 그 나이 — 모양이 애매하면 None.
fn alert_data(con: &Connection) -> anyhow::Result<Option<Alerts>> {
    let Some((data, age)) = alertage::read(con)? else {
        return Ok(None);
    };
    let list = |k: &str| -> Option<Vec<Val>> {
        match data.get(k) {
            None => Some(Vec::new()),
            Some(Val::List(l)) => Some(l.clone()),
            Some(_) => None,
        }
    };
    let (Some(groups), Some(pending)) = (list("groups"), list("pending")) else {
        return Ok(None);
    };
    let mut gs = Vec::new();
    for g in &groups {
        let Val::Obj(_) = g else { return Ok(None) };
        let Some(Val::Str(name)) = g.get("name") else {
            return Ok(None);
        };
        let siguns = match g.get("siguns") {
            None => None,
            Some(v) => Some(match strs(v) {
                Some(x) => x,
                None => return Ok(None),
            }),
        };
        let regions = match g.get("regions") {
            None => Vec::new(),
            Some(v) if !v.truthy() => Vec::new(),
            Some(v) => match strs(v) {
                Some(x) => x,
                None => return Ok(None),
            },
        };
        // sea 는 참 · 거짓만 본다
        let sea = g.get("sea").is_some_and(Val::truthy);
        gs.push(Group {
            name: name.clone(),
            sea,
            siguns,
            regions,
        });
    }
    let mut ps = Vec::new();
    for p in &pending {
        let Val::Obj(_) = p else { return Ok(None) };
        let Some(Val::Str(name)) = p.get("name") else {
            return Ok(None);
        };
        let sigun = match p.get("sigun") {
            None | Some(Val::Null) => None,
            Some(Val::Str(s)) => Some(s.clone()),
            Some(_) => return Ok(None),
        };
        ps.push(Pending {
            name: name.clone(),
            sigun,
        });
    }
    Ok(Some((gs, ps, age)))
}

/// 사람이 바꾼 단계 — ai.overrides(): {시군|도: (stage, at)}. stage 는 매뉴얼 차례와 견줄 글(아니면 None).
type Over = Vec<(String, (Option<String>, String))>;

fn overrides(con: &Connection, now: NaiveDateTime) -> anyhow::Result<Option<Over>> {
    let Some(kept) = kept_overrides(con, now)? else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for (k, v) in kept {
        let at = match v.get("at") {
            Some(Val::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let stage = match v.get("stage") {
            Some(Val::Str(s)) => Some(s.clone()),
            _ => None, // 글이 아니면 어느 차례 이름과도 같지 않다
        };
        out.push((k, (stage, at)));
    }
    Ok(Some(out))
}

/// ai.overrides() 가 남기는 줄 — 값(묶음)은 저장된 그대로. 파이썬 판이 오류를 낼 모양이면 None.
fn kept_overrides(
    con: &Connection,
    now: NaiveDateTime,
) -> anyhow::Result<Option<Vec<(String, Val)>>> {
    let raw = match crate::setting::raw(con, "sigun_stage_over")? {
        None => return Ok(None),
        Some(crate::setting::Stored::Missing) => Val::Obj(Vec::new()),
        Some(crate::setting::Stored::Text(s)) => match cpyjson::loads(&s) {
            Ok(v) if !v.has_lone() => v,
            Ok(_) | Err(cpyjson::Error::Unsupported(_)) => return Ok(None),
            Err(cpyjson::Error::Decode(_)) => Val::Obj(Vec::new()),
        },
    };
    let items = match raw {
        Val::Obj(items) => items,
        x if !x.truthy() => Vec::new(),
        _ => return Ok(None), // raw.items() 가 없다
    };
    let cut = (now - Duration::hours(OVER_TTL_H))
        .format("%Y%m%d%H%M")
        .to_string();
    let mut out = Vec::new();
    for (k, v) in items {
        if !(SIGUN_FULL.iter().any(|(s, _)| *s == k) || k == "도") {
            continue;
        }
        let Val::Obj(_) = v else { continue };
        let at = match v.get("at") {
            Some(Val::Str(s)) => s.clone(),
            Some(x) if x.truthy() => return Ok(None), // 글 아닌 값 >= 글 → TypeError
            _ => String::new(),
        };
        if at.as_str() < cut.as_str() {
            continue;
        }
        // 같은 열쇠는 loads 가 이미 하나로(처음 자리 · 마지막 값)
        out.push((k, v));
    }
    Ok(Some(out))
}

/// PUT /api/ai/sigunstage 가 쓸 것 — ai.set_override(sigun, stage).
pub enum Put {
    /// ValueError → 400 글
    Bad(String),
    /// 설정 `sigun_stage_over` 의 새 글(파이썬 `json.dumps(cur, ensure_ascii=False)`)
    Write(String),
}

/// None = 파이썬 판이 500 을 내거나 같은 글을 장담 못 한다(넘긴다).
pub fn put_text(
    con: &Connection,
    sigun: &str,
    stage: Option<&str>,
    now: NaiveDateTime,
) -> anyhow::Result<Option<Put>> {
    // m = {"order": DO_ORDER} if sigun == "도" else _manual(sigun)
    let order: &[&str] = if sigun == "도" {
        &DO_ORDER
    } else if SIGUN_FULL.iter().any(|(s, _)| *s == sigun) {
        manual(sigun).order
    } else {
        return Ok(Some(Put::Bad(format!("{sigun}: 경남 시군이 아니다"))));
    };
    if let Some(st) = stage
        && !order.contains(&st)
    {
        return Ok(Some(Put::Bad(format!(
            "{st}: {sigun} 매뉴얼에 없는 단계 — {}",
            order.join(", ")
        ))));
    }
    let Some(mut cur) = kept_overrides(con, now)? else {
        return Ok(None);
    };
    match stage {
        None => cur.retain(|(k, _)| k != sigun),
        Some(st) => {
            let v = cpyjson::obj([
                ("stage", cpyjson::s(st)),
                ("at", cpyjson::s(&now.format("%Y%m%d%H%M").to_string())),
            ]);
            match cur.iter_mut().find(|(k, _)| k == sigun) {
                Some(slot) => slot.1 = v,
                None => cur.push((sigun.to_owned(), v)),
            }
        }
    }
    Ok(Some(Put::Write(Val::Obj(cur).dumps())))
}

fn canon_reg(reg: &str) -> String {
    for (sig, _) in SUBZONES {
        let pre = format!("{sig}군");
        if reg.starts_with(&pre)
            && reg.ends_with('부')
            && reg.chars().count() > sig.chars().count() + 2
        {
            return format!("{sig}{}", &reg[pre.len()..]);
        }
    }
    reg.to_owned()
}

fn sigun_of(reg: &str) -> Option<String> {
    let reg = canon_reg(reg);
    for (sig, subs) in SUBZONES {
        if subs.contains(&reg.as_str()) {
            return Some(sig.to_owned());
        }
    }
    if ORDER.contains(&reg.as_str()) {
        return Some(reg);
    }
    // reg[:-1]
    let mut cs = reg.chars();
    cs.next_back();
    let cut = cs.as_str();
    ORDER.contains(&cut).then(|| cut.to_owned())
}

fn subzones(s: &str) -> Option<&'static [&'static str]> {
    SUBZONES.iter().find(|(k, _)| *k == s).map(|(_, v)| *v)
}

/// ai._snow_siguns — None 이면 파이썬 판 KeyError(`g["siguns"]` 없음)
fn snow_siguns(groups: &[Group], names: &[&str]) -> Option<Vec<String>> {
    let hit = |g: &&Group| !g.sea && names.contains(&g.name.as_str());
    let regs: Vec<String> = groups
        .iter()
        .filter(hit)
        .flat_map(|g| g.regions.iter().map(|r| canon_reg(r)))
        .collect();
    let mut whole: Vec<String> = Vec::new();
    for g in groups.iter().filter(hit) {
        for s in g.siguns.as_ref()? {
            if subzones(s).is_none() && !whole.contains(s) {
                whole.push(s.clone());
            }
        }
    }
    let mut part: Vec<(String, Vec<String>)> = Vec::new();
    for r in &regs {
        let Some(s) = sigun_of(r) else { continue };
        let Some(subs) = subzones(&s) else { continue };
        let add: Vec<String> = if r.strip_suffix('군').unwrap_or(r) == s {
            subs.iter().map(|x| (*x).to_owned()).collect()
        } else if subs.contains(&r.as_str()) {
            vec![r.clone()]
        } else {
            Vec::new()
        };
        let slot = match part.iter().position(|(k, _)| *k == s) {
            Some(i) => &mut part[i].1,
            None => {
                part.push((s.clone(), Vec::new()));
                &mut part.last_mut().expect("방금 넣었다").1
            }
        };
        for a in add {
            if !slot.contains(&a) {
                slot.push(a);
            }
        }
    }
    for (s, got) in part {
        let n = subzones(&s).map_or(0, <[_]>::len);
        if got.len() * 2 >= n && !whole.contains(&s) {
            whole.push(s);
        }
    }
    Some(whole)
}

fn rank(stage: &str) -> usize {
    DO_ORDER.iter().position(|s| *s == stage).unwrap_or(0)
}

/// ai._stage(호우) · ai._stage_snow(대설) 중 높은 쪽 — (단계, 까닭). None 이면 파이썬 판 KeyError.
fn do_auto(groups: &[Group], r: &Rules) -> Option<Option<(&'static str, String)>> {
    let land: Vec<&Group> = groups.iter().filter(|g| !g.sea).collect();
    let count = |name: &str| -> Option<usize> {
        land.iter()
            .filter(|g| g.name == name)
            .map(|g| g.siguns.as_ref().map(Vec::len))
            .sum()
    };
    let (n_w, n_a) = (count("호우경보")?, count("호우주의보")?);
    let (a, w) = (
        r.get("비상1단계_호우주의보_시군"),
        r.get("비상2단계_호우경보_시군"),
    );
    let (n_w, n_a) = (n_w as i64, n_a as i64);
    let rain = if n_w >= w {
        Some(("비상 2단계", format!("호우경보 {n_w}개 시군({w}개 이상)")))
    } else if n_a >= a || n_w >= 1 {
        Some((
            "비상 1단계",
            format!("호우주의보 {n_a}개 · 경보 {n_w}개 시군"),
        ))
    } else if n_a >= 1 {
        Some((
            "초기대응",
            format!("호우주의보 {n_a}개 시군({}개 이하)", a - 1),
        ))
    } else {
        None
    };
    let w = snow_siguns(groups, &["대설경보"])?.len() as i64;
    let a = snow_siguns(groups, &["대설경보", "대설주의보"])?.len() as i64;
    let w2 = r.get("비상2단계_대설경보_시군");
    let snow = if w >= w2 {
        Some(("비상 2단계", format!("대설경보 {w}개 시군({w2}개 이상)")))
    } else if a >= r.get("비상1단계_대설주의보_시군") || w >= r.get("비상1단계_대설경보_시군")
    {
        Some((
            "비상 1단계",
            format!("대설주의보 이상 {a}개 · 경보 {w}개 시군"),
        ))
    } else if a > 0 {
        Some(("초기대응", format!("대설주의보 이상 {a}개 시군")))
    } else {
        None
    };
    // max(..., key=DO_ORDER.index) — 같으면 앞(호우)
    Some(match (rain, snow) {
        (Some(x), Some(y)) => Some(if rank(y.0) > rank(x.0) { y } else { x }),
        (x, y) => x.or(y),
    })
}

/// ai.sigun_stage(sg, alerts, pending, over) — 경남 시군(매뉴얼이 있거나 거제 준용)만
///
/// 특보를 오래 확인하지 못했으면(`age.late`) 단계는 앞 특보로 센 그대로 두고 까닭만 '없음' 대신 '특보 확인 못 함(…)' 으로 적는다.
fn one(
    sg: &str,
    al: &[&str],
    pd: &[&str],
    over: Option<&(Option<String>, String)>,
    age: &Age,
) -> Value {
    let m = manual(sg);
    let none = if age.late {
        format!("특보 {}", age.text("없음"))
    } else {
        "해당 특보 없음".to_owned()
    };
    let (mut auto, mut why) = (m.base, none);
    for (stage, wa, wp) in m.rules {
        let mut a: Vec<&str> = wa.iter().copied().filter(|x| al.contains(x)).collect();
        a.sort_unstable();
        let mut p: Vec<&str> = wp.iter().copied().filter(|x| pd.contains(x)).collect();
        p.sort_unstable();
        let hit: Vec<String> = a
            .iter()
            .map(|x| (*x).to_owned())
            .chain(p.iter().map(|x| format!("{x} 예비특보")))
            .collect();
        if !hit.is_empty() {
            auto = stage;
            why = hit.join(" · ");
            break;
        }
    }
    let set = over.and_then(|(st, at)| {
        st.as_deref()
            .filter(|s| m.order.contains(s))
            .map(|s| (s.to_owned(), at.clone()))
    });
    let now_stage = set.as_ref().map_or(auto.to_owned(), |(s, _)| s.clone());
    let work = m
        .work
        .iter()
        .find(|(k, _)| *k == now_stage)
        .map_or("", |(_, v)| *v);
    json!({"stage": now_stage, "auto": auto, "why": why, "set": set.is_some(),
           "set_at": set.as_ref().map(|(_, at)| at), "do": work, "order": m.order,
           "src": m.src, "draft": m.draft, "std": m.std})
}

/// 사람이 바꾼 단계(ai.overrides()) — 보고(aireport)가 시군마다 단계를 셀 때 한 번 읽어 둔다
pub(crate) struct Overrides(Over);

/// None = 파이썬 판이 오류를 낼 모양(넘긴다)
pub(crate) fn overrides_now(
    con: &Connection,
    now: NaiveDateTime,
) -> anyhow::Result<Option<Overrides>> {
    Ok(overrides(con, now)?.map(Overrides))
}

/// ai.sigun_stage(sg, alerts, pending, ai.overrides().get(sg)) — `sg` 는 경남 시군(SIGUN_FULL)이어야 한다
pub(crate) fn sigun_stage(
    sg: &str,
    al: &[&str],
    pd: &[&str],
    over: &Overrides,
    age: &Age,
) -> Value {
    one(
        sg,
        al,
        pd,
        over.0.iter().find(|(n, _)| n == sg).map(|(_, v)| v),
        age,
    )
}

/// GET /api/ai/sigunstage 의 답. None = 넘긴다.
/// `alert_at` · `alert_late` — 특보를 마지막으로 확인한 때와, 그것이 묵었나(묵었으면 단계는 앞 특보로 센 것).
pub fn sigun_stages(
    con: &Connection,
    r: &Rules,
    now: NaiveDateTime,
) -> anyhow::Result<Option<Value>> {
    let Some((groups, pend, age)) = alert_data(con)? else {
        return Ok(None);
    };
    let Some(over) = overrides(con, now)? else {
        return Ok(None);
    };
    let over_of = |k: &str| over.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    let mut sg_out = Map::new();
    for (sg, _) in SIGUN_FULL {
        // sg in g.get("siguns", []) — 칸이 없으면 빈 목록
        let al: Vec<&str> = groups
            .iter()
            .filter(|g| !g.sea && g.siguns.as_ref().is_some_and(|s| s.iter().any(|x| x == sg)))
            .map(|g| g.name.as_str())
            .collect();
        let pd: Vec<&str> = pend
            .iter()
            .filter(|p| p.sigun.as_deref() == Some(sg))
            .map(|p| p.name.as_str())
            .collect();
        sg_out.insert((*sg).to_owned(), one(sg, &al, &pd, over_of(sg), &age));
    }
    let Some(auto) = do_auto(&groups, r) else {
        return Ok(None);
    };
    let do_set = over_of("도").and_then(|(st, at)| {
        st.as_deref()
            .filter(|s| DO_ORDER.contains(s))
            .map(|s| (s.to_owned(), at.clone()))
    });
    let do_v = if auto.is_none() && do_set.is_none() {
        Value::Null
    } else {
        let auto_stage = auto.as_ref().map_or(DO_ORDER[0], |(s, _)| *s);
        json!({
            "stage": do_set.as_ref().map_or(auto_stage.to_owned(), |(s, _)| s.clone()),
            "why": auto.as_ref().map_or("호우 · 대설특보 없음".to_owned(), |(_, w)| w.clone()),
            "auto": auto_stage, "set": do_set.is_some(),
            "set_at": do_set.as_ref().map(|(_, at)| at), "order": DO_ORDER,
        })
    };
    let mut out = Map::new();
    out.insert("do".into(), do_v);
    out.insert("do_order".into(), json!(DO_ORDER));
    out.insert("sigun".into(), Value::Object(sg_out));
    age.put(&mut out);
    Ok(Some(Value::Object(out)))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rusqlite::Connection;

    use super::{Put, put_text, sigun_stages};
    use crate::wiki::rules::{DEFAULT, Rules};

    fn con(over: Option<&str>) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        if let Some(v) = over {
            c.execute("INSERT INTO setting VALUES ('sigun_stage_over', ?1)", [v])
                .unwrap();
        }
        c
    }

    fn text(c: &Connection, sigun: &str, stage: Option<&str>) -> String {
        let now = NaiveDate::from_ymd_opt(2026, 12, 6)
            .unwrap()
            .and_hms_opt(10, 5, 0)
            .unwrap();
        match put_text(c, sigun, stage, now).unwrap() {
            Some(Put::Write(t)) => t,
            Some(Put::Bad(m)) => format!("400 {m}"),
            None => "넘김".into(),
        }
    }

    /// 특보가 끊긴 동안 — 단계 · 까닭(걸린 특보)은 앞 그대로라 5분 알림이 단계 내림을 쏟지 않고, 걸린 것이 없는 시군만 '확인 못 함'
    #[test]
    fn late_alerts_keep_stage_but_never_say_none() {
        let p = r#"{"groups": [{"name": "호우경보", "siguns": ["창원"]}], "pending": []}"#;
        let r = Rules {
            v: DEFAULT.to_vec(),
            err: Vec::new(),
            src: "",
        };
        let now = crate::clock::now();
        let at = |m: i64| {
            (now - chrono::Duration::minutes(m))
                .format("%Y-%m-%d %H:%M")
                .to_string()
        };
        let read = |ok_at: &str| {
            let c = crate::alertage::tests::db(Some(ok_at), Some(p));
            sigun_stages(&c, &r, now).unwrap().unwrap()
        };
        let (fresh, late) = (read(&at(1)), read(&at(600)));
        // 제때 받은 날 — 앞과 같은 글
        assert_eq!(fresh["alert_late"], false);
        assert_eq!(fresh["sigun"]["창원"]["why"], "호우경보");
        assert_eq!(fresh["sigun"]["진주"]["why"], "해당 특보 없음");
        // 10시간 끊김
        assert_eq!(late["alert_late"], true);
        for sg in ["창원", "진주"] {
            assert_eq!(late["sigun"][sg]["stage"], fresh["sigun"][sg]["stage"]);
        }
        assert_eq!(late["do"], fresh["do"]);
        assert_eq!(late["sigun"]["창원"]["why"], "호우경보");
        let why = late["sigun"]["진주"]["why"].as_str().unwrap();
        assert!(why.starts_with("특보 확인 못 함(마지막 "), "{why}");
        assert!(why.ends_with(" — 없음)"), "{why}");
    }

    #[test]
    fn set_override_like_python() {
        // 기대 글은 파이썬 ai.set_override 를 같은 저장 값 · 시각으로 돌린 것(json.dumps(ensure_ascii=False))
        let old = r#"{"도": {"stage": "초기대응", "at": "202612060900", "x": [1]}, "창원": {"stage": "비상 1단계", "at": "202612040000"}, "부산": {"at": "209901010000"}, "거제": 3}"#;
        let c = con(Some(old));
        assert_eq!(
            text(&c, "거제", Some("비상 2단계")),
            r#"{"도": {"stage": "초기대응", "at": "202612060900", "x": [1]}, "거제": {"stage": "비상 2단계", "at": "202612061005"}}"#
        );
        assert_eq!(
            text(&c, "도", Some("비상 1단계")),
            r#"{"도": {"stage": "비상 1단계", "at": "202612061005"}}"#
        );
        assert_eq!(text(&c, "도", None), "{}");
        assert_eq!(
            text(&c, "부산", Some("평시")),
            "400 부산: 경남 시군이 아니다"
        );
        assert_eq!(text(&c, "", None), "400 : 경남 시군이 아니다");
        assert_eq!(
            text(&c, "통영", Some("비상 2단계")),
            "400 비상 2단계: 통영 매뉴얼에 없는 단계 — 평시, 비상 1단계, 비상 2·3단계"
        );
        assert_eq!(
            text(&con(None), "진주", Some("준비(관심)")),
            r#"{"진주": {"stage": "준비(관심)", "at": "202612061005"}}"#
        );
        assert_eq!(
            text(&con(Some("[1]")), "거제", None),
            "넘김",
            "items() 없음 — 500"
        );
        assert_eq!(text(&con(Some("[]")), "거제", None), "{}");
        assert_eq!(
            text(&con(Some("not json")), "거제", None),
            "{}",
            "get_setting 기본값"
        );
    }
}
