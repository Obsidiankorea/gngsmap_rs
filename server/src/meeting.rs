//! 상황판단회의(작성 창) 보고서의 본문 — 파이썬 판 reports.items · river_rows 와 app/meeting.py extras 의 일부.
//!
//! 파이썬 판은 이 본문을 **그 프로세스의 기억**으로 만든다: 하천 수위 `river._LIVE`, 조위 `tide._LIVE`, 판정 캐시 `judge._BC`,
//! 그리고 위키 폴더(우려지역 · 과거 사례 CSV). Rust 가 같은 값을 얻는 길(PORTING.md '상황판단회의'):
//! - 하천 수위 · 조위 → **파이썬 판에 그대로 묻는다**(`GET /api/river` · `/api/tide` — 그 처리기는 `river.status()` · `tide.status()` 를
//!   그대로 JSON 으로 낸다, 같은 손님 쿠키로). JSON 은 파이썬 값을 잃지 않는다(정수 · 실수 · 글 · None 구분, 실수는 repr).
//! - 특보 시군 · 적설 → DB 스냅숏(파이썬 판 queries.alerts · snow.latest 와 같은 줄).
//! - 판정 캐시 · 위키가 드는 묶음(특보 시군이 있을 때의 '특보지역현황' · '과거사례')은 **얻을 길이 없다** → 파이썬 판으로 넘긴다.
//!
//! 여기 함수는 파이썬 판이 예외를 낼 모양이거나 같은 값을 장담 못 하면 `None` — 부르는 쪽이 아무것도 하기 전에 넘긴다.

use rusqlite::{Connection, OptionalExtension};

use crate::{
    cpyjson::{self, Val},
    pyjson::{head, strip},
};

pub mod district;
pub mod past;

/// 파이썬 판 meeting.KINDS
pub const KINDS: [&str; 7] = ["호우", "태풍", "강풍", "풍랑", "대설", "한파", "폭염"];
/// ai.SIGUN_FULL — 경남 차례
pub const SIGUN_FULL: [(&str, &str); 18] = [
    ("창원", "창원시"),
    ("진주", "진주시"),
    ("통영", "통영시"),
    ("사천", "사천시"),
    ("김해", "김해시"),
    ("밀양", "밀양시"),
    ("거제", "거제시"),
    ("양산", "양산시"),
    ("의령", "의령군"),
    ("함안", "함안군"),
    ("창녕", "창녕군"),
    ("고성", "고성군"),
    ("남해", "남해군"),
    ("하동", "하동군"),
    ("산청", "산청군"),
    ("함양", "함양군"),
    ("거창", "거창군"),
    ("합천", "합천군"),
];
/// extras 의 묶음 — 차례가 본문 차례다
pub const PARTS: [&str; 4] = ["특보지역현황", "과거사례", "조위현황", "적설현황"];

/// 묶음 하나의 (줄, 우리 자료 시각). `Option<Option<Lines>>` — 바깥 None = 넘긴다, 안 None = 해당 없음.
pub type Lines = (Val, Vec<Val>);
/// 스냅숏 한 줄 — (base_time, fetched_at, data)
type Snap = (Option<String>, Option<String>, Val);

fn s(x: &str) -> Val {
    Val::Str(x.to_owned())
}

fn line(text: String) -> Val {
    Val::Obj(vec![
        ("text".into(), Val::Str(text)),
        ("subs".into(), Val::List(Vec::new())),
    ])
}

fn basis(name: &str, at: String) -> Val {
    Val::Obj(vec![("name".into(), s(name)), ("at".into(), Val::Str(at))])
}

/// 파이썬 `s[a:b]`(글자 단위)
fn slice(t: &str, a: usize, b: usize) -> &str {
    crate::py::slice(t, a, b)
}

/// 파이썬 `int(t[a:b])` — ASCII 숫자만(파이썬 int 는 공백 · 부호 · 유니코드 숫자도 받는다 — 그런 글은 None 으로 넘긴다).
fn int2(t: &str, a: usize, b: usize) -> Option<u32> {
    let p = slice(t, a, b);
    (!p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        .then(|| p.parse().ok())
        .flatten()
}

/// 파이썬 숫자(참거짓 포함)를 f64 로 — 2^53 넘는 정수 · NaN · inf 는 None(비교 · 서식을 장담 못 함).
fn num(v: &Val) -> Option<f64> {
    match v {
        Val::Bool(b) => Some(f64::from(u8::from(*b))),
        Val::Int(i) => i
            .parse::<i64>()
            .ok()
            .filter(|n| n.unsigned_abs() <= 1 << 53)
            .map(|n| n as f64),
        Val::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

/// 파이썬 `format(x, 'g')` · `'%g' % x`(정밀도 6).
pub fn fmt_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0");
    }
    let a = x.abs();
    let e = format!("{a:.5e}");
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let trim = |t: &str| -> String {
        if t.contains('.') {
            t.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            t.to_owned()
        }
    };
    if (-4..6).contains(&exp) {
        let dec = usize::try_from(5 - exp).unwrap_or(0);
        format!("{sign}{}", trim(&format!("{a:.dec$}")))
    } else {
        format!(
            "{sign}{}e{}{:02}",
            trim(mant),
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        )
    }
}

/// `f"{v:g}"` — 숫자가 아니면 None(파이썬 판 ValueError · TypeError).
fn g(v: &Val) -> Option<String> {
    num(v).map(fmt_g)
}

/// `'%d' % v` — 실수는 0 쪽으로 자른다.
fn int_d(v: &Val) -> Option<String> {
    let x = num(v)?;
    (x.abs() < 1e15).then(|| format!("{}", x.trunc() as i64))
}

/// 거짓이면 빈 목록, 글 목록이면 그 글들 — 그 밖(글 하나 · 묶음 · 숫자)은 None.
fn strs_or_empty(v: Option<&Val>) -> Option<Vec<String>> {
    match v {
        None => Some(Vec::new()),
        Some(v) if !v.truthy() => Some(Vec::new()),
        Some(Val::List(l)) => l
            .iter()
            .map(|x| match x {
                Val::Str(t) => Some(t.clone()),
                _ => None,
            })
            .collect(),
        Some(_) => None,
    }
}

/// `v.get(k) or ""` 가 글인가 — 거짓이면 "", 참인 글이 아니면 None(`in` 이 목록 원소 찾기가 된다).
fn str_or_blank(v: Option<&Val>) -> Option<String> {
    match v {
        Some(Val::Str(t)) => Some(t.clone()),
        Some(x) if x.truthy() => None,
        _ => Some(String::new()),
    }
}

// ── 작성 창 문구(reports.items) ─────────────────────────────────────

const GROUPS_ITEMS: [&str; 2] = ["중점유의사항", "조치계획"];
const ITEM_MAX: usize = 30;
const TEXT_MAX: usize = 300;
const SUB_MAX: usize = 6;

/// 파이썬 판 reports.items — `raw` 는 본문 items(dict 일 때만, 아니면 None). 파이썬 판이 TypeError 를 낼 모양이면 None.
pub fn items(raw: Option<&Val>) -> Option<Val> {
    let mut out = Vec::new();
    for gname in GROUPS_ITEMS {
        let src = raw.and_then(|r| r.get(gname)).filter(|v| v.truthy());
        let xs: Vec<Val> = match src {
            None => Vec::new(),
            Some(Val::List(l)) => l.clone(),
            // 글자 · 이름을 돈다 — dict 가 아니니 모두 버려진다
            Some(Val::Str(_) | Val::Obj(_)) => Vec::new(),
            Some(_) => return None,
        };
        let mut got = Vec::new();
        for x in xs {
            let Val::Obj(_) = &x else { continue };
            let text = x.get("text").filter(|v| v.truthy());
            let Some(text) = text else { continue };
            let t = text.py_str();
            if strip(&t).is_empty() {
                continue;
            }
            let subs: Vec<Val> = match x.get("subs") {
                Some(Val::List(l)) => l
                    .iter()
                    .filter_map(|y| {
                        let y = y.py_str();
                        let y = strip(&y);
                        (!y.is_empty()).then(|| Val::Str(head(y, TEXT_MAX).to_owned()))
                    })
                    .take(SUB_MAX)
                    .collect(),
                _ => Vec::new(),
            };
            got.push(Val::Obj(vec![
                (
                    "text".into(),
                    Val::Str(head(strip(&t), TEXT_MAX).to_owned()),
                ),
                ("subs".into(), Val::List(subs)),
            ]));
        }
        got.truncate(ITEM_MAX);
        out.push((gname.to_owned(), Val::List(got)));
    }
    Some(Val::Obj(out))
}

/// extras 의 `on` — `{k: (on or {}).get(k) is not False}`. extra 는 본문 extra(dict 일 때만).
pub fn on_flags(extra: Option<&Val>) -> [bool; 4] {
    PARTS.map(|k| !matches!(extra.and_then(|e| e.get(k)), Some(Val::Bool(false))))
}

// ── 하천 수위(reports.river_rows) ───────────────────────────────────

/// `RIVER_ST.get(stage, "-")` — 묶음 · 목록(해시 못 함 → TypeError)은 None.
fn river_st(stage: Option<&Val>) -> Option<&'static str> {
    const ST: [&str; 5] = ["정상", "관심", "주의", "경계", "심각"];
    let i = match stage {
        None | Some(Val::Null | Val::Str(_)) => return Some("-"),
        Some(Val::List(_) | Val::Obj(_)) => return None,
        Some(Val::Bool(b)) => i64::from(*b),
        Some(Val::Int(i)) => match i.parse::<i64>() {
            Ok(n) => n,
            Err(_) => return Some("-"),
        },
        Some(Val::Float(f)) => {
            if f.fract() == 0.0 && (0.0..=4.0).contains(f) {
                *f as i64
            } else {
                return Some("-");
            }
        }
    };
    Some(
        usize::try_from(i)
            .ok()
            .and_then(|i| ST.get(i))
            .copied()
            .unwrap_or("-"),
    )
}

/// 파이썬 판 `river_rows(names)` 와 fetch 의 하천 수위 basis — `status` 는 파이썬 판 `GET /api/river` 의 JSON.
pub fn river_rows(status: &Val, names: &[String]) -> Option<(Val, Option<Val>)> {
    let Val::Obj(_) = status else { return None };
    let rows: Vec<&Val> = match status.get("rows").filter(|v| v.truthy()) {
        None => Vec::new(),
        Some(Val::List(l)) => {
            let mut keep = Vec::new();
            for r in l {
                let Val::Obj(_) = r else { return None };
                if r.get("kind") == Some(&s("wl")) {
                    // `f"({n})" in (x.get("name") or "")` — 글이 아닌 참값이면 목록 원소 찾기가 된다
                    str_or_blank(r.get("name"))?;
                    keep.push(r);
                }
            }
            keep
        }
        Some(_) => return None,
    };
    let mut out = Vec::new();
    let mut ts: Vec<String> = Vec::new();
    for n in names {
        let want = format!("({n})");
        let r = rows
            .iter()
            .copied()
            .find(|x| str_or_blank(x.get("name")).is_some_and(|nm| nm.contains(&want)));
        let r_true = r.is_some_and(Val::truthy);
        let stale = r.and_then(|x| x.get("stale")).is_some_and(Val::truthy);
        let v = if r_true && !stale {
            r.and_then(|x| x.get("v")).cloned().unwrap_or(Val::Null)
        } else {
            Val::Null
        };
        let st = if matches!(v, Val::Null) {
            "-"
        } else {
            river_st(r.and_then(|x| x.get("stage")))?
        };
        let t = if r_true {
            r.and_then(|x| x.get("t")).cloned().unwrap_or(Val::Null)
        } else {
            Val::Null
        };
        let thr = r
            .and_then(|x| x.get("thr"))
            .filter(|v| v.truthy())
            .cloned()
            .unwrap_or(Val::List(Vec::new()));
        if !matches!(v, Val::Null) && t.truthy() {
            match &t {
                Val::Str(x) => ts.push(x.clone()),
                _ => return None, // max() 가 글 아닌 값과 견준다
            }
        }
        out.push(Val::Obj(vec![
            ("name".into(), s(n)),
            ("v".into(), v),
            ("st".into(), s(st)),
            ("t".into(), t),
            ("late".into(), Val::Bool(r_true && stale)),
            ("thr".into(), thr),
        ]));
    }
    let b = ts.into_iter().max().map(|t| {
        basis(
            "하천 수위(홍수통제소)",
            format!(
                "{}-{}-{} {}:{} 관측",
                slice(&t, 0, 4),
                slice(&t, 4, 6),
                slice(&t, 6, 8),
                slice(&t, 8, 10),
                slice(&t, 10, 12)
            ),
        )
    });
    Some((Val::List(out), b))
}

// ── 특보 시군(meeting.alert_siguns) ─────────────────────────────────

pub struct Alerts {
    /// 특보 시군 — 경남 차례
    pub sgs: Vec<String>,
    /// 걸린 특보 이름(겹치지 않게)
    pub names: Vec<String>,
    /// 특보 자료 시각(fetched_at or base_time)
    pub at: Option<String>,
}

/// 가장 새 스냅숏(파이썬 판 db.latest_snapshot) — (base_time, fetched_at, data). 글이 아닌 칸 · 못 읽는 JSON 은 None.
fn snapshot(con: &Connection, kind: &str) -> anyhow::Result<Option<Option<Snap>>> {
    use rusqlite::types::ValueRef;
    let row = con
        .query_row(
            "SELECT base_time, fetched_at, payload FROM snapshot WHERE kind=?1 ORDER BY base_time DESC LIMIT 1",
            [kind],
            |r| {
                let text = |i: usize| -> rusqlite::Result<Result<Option<String>, ()>> {
                    Ok(match r.get_ref(i)? {
                        ValueRef::Null => Ok(None),
                        ValueRef::Text(t) => std::str::from_utf8(t)
                            .map(|t| Some(t.to_owned()))
                            .map_err(|_| ()),
                        _ => Err(()),
                    })
                };
                Ok((text(0)?, text(1)?, text(2)?))
            },
        )
        .optional()?;
    let Some((b, f, p)) = row else {
        return Ok(Some(None));
    };
    let (Ok(b), Ok(f), Ok(Some(p))) = (b, f, p) else {
        return Ok(None);
    };
    match cpyjson::loads(&p) {
        Ok(v) => Ok(Some(Some((b, f, v)))),
        Err(_) => Ok(None),
    }
}

/// 파이썬 판 meeting.alert_siguns. None = 파이썬 판이 예외를 낼 모양(넘긴다).
pub fn alert_siguns(con: &Connection) -> anyhow::Result<Option<Alerts>> {
    let Some(snap) = snapshot(con, "alerts")? else {
        return Ok(None);
    };
    let (base, fetched, data) = match snap {
        Some(x) => x,
        None => (None, None, Val::Null),
    };
    let d = match &data {
        Val::Obj(_) => data.clone(),
        x if !x.truthy() => Val::Obj(Vec::new()),
        _ => return Ok(None), // d.get 이 없다
    };
    let mut names: Vec<String> = Vec::new();
    let mut sgs: Vec<String> = Vec::new();
    let has_kind = |n: &str| KINDS.iter().any(|k| n.contains(k));
    let list = |k: &str| -> Option<Vec<Val>> {
        match d.get(k).filter(|v| v.truthy()) {
            None => Some(Vec::new()),
            Some(Val::List(l)) => Some(l.clone()),
            Some(_) => None,
        }
    };
    let (Some(groups), Some(pending)) = (list("groups"), list("pending")) else {
        return Ok(None);
    };
    for gr in &groups {
        let Val::Obj(_) = gr else { return Ok(None) };
        let Some(name) = str_or_blank(gr.get("name")) else {
            return Ok(None);
        };
        if has_kind(&name) {
            names.push(name);
            let Some(more) = strs_or_empty(gr.get("siguns")) else {
                return Ok(None);
            };
            sgs.extend(more);
        }
    }
    for p in &pending {
        let Val::Obj(_) = p else { return Ok(None) };
        let Some(name) = str_or_blank(p.get("name")) else {
            return Ok(None);
        };
        if has_kind(&name) {
            names.push(format!("{name} 예비"));
            match p.get("sigun") {
                Some(Val::Str(t)) if !t.is_empty() => sgs.push(t.clone()),
                Some(x) if x.truthy() => return Ok(None),
                _ => {}
            }
        }
    }
    let mut uniq: Vec<String> = Vec::new();
    for n in names {
        if !uniq.contains(&n) {
            uniq.push(n);
        }
    }
    let at = fetched
        .filter(|t| !t.is_empty())
        .or(base.filter(|t| !t.is_empty()));
    Ok(Some(Alerts {
        sgs: SIGUN_FULL
            .iter()
            .filter(|(k, _)| sgs.iter().any(|x| x == k))
            .map(|(k, _)| (*k).to_owned())
            .collect(),
        names: uniq,
        at,
    }))
}

/// extras 의 첫 basis — 특보 자료 시각이 있을 때만.
pub fn alert_basis(a: &Alerts) -> Option<Val> {
    let at = a.at.as_ref()?;
    let tail = if a.names.is_empty() {
        " — 해당 특보 없음".to_owned()
    } else {
        format!(" — {}", a.names.join(", "))
    };
    Some(basis(
        "특보 시군(지도 특보 자료)",
        format!("{}{tail}", head(at, 16)),
    ))
}

/// 특보 시군이 없을 때의 '특보지역현황'(meeting._no_alert) — 특보 시군이 있으면 위키 · 판정 캐시가 들어 None.
pub fn no_alert(a: &Alerts) -> Option<Val> {
    if !a.sgs.is_empty() {
        return None;
    }
    Some(Val::List(vec![line(if a.names.is_empty() {
        "발효 중인 특보 없음".to_owned()
    } else {
        format!(
            "육상 시군에 발효 중인 특보 없음(바다: {})",
            a.names.join(", ")
        )
    })]))
}

/// extras 가 past_lines 에 주는 종류 — `[k for k in (q.get("kinds") or "호우").split(",") if k in KINDS]` + 특보 이름에 든 KINDS
pub fn past_kinds(opt: Option<&str>, names: &[String]) -> Vec<String> {
    let opt = opt.filter(|s| !s.is_empty()).unwrap_or("호우");
    let mut out: Vec<String> = opt
        .split(',')
        .filter(|k| KINDS.contains(k))
        .map(str::to_owned)
        .collect();
    for n in names {
        out.extend(
            KINDS
                .iter()
                .filter(|k| n.contains(*k))
                .map(|k| (*k).to_owned()),
        );
    }
    out
}

/// 특보 시군이 없을 때의 '과거사례'(meeting.NO_PAST) — 있으면 위키 CSV 가 들어 None(위키 스위치면 `past::past_lines`).
pub fn no_past(a: &Alerts) -> Option<Val> {
    a.sgs.is_empty().then(|| {
        Val::List(vec![line(
            "특보가 난 시군이 없어 견줄 과거 사례 없음".to_owned(),
        )])
    })
}

// ── 조위(meeting.tide_lines) ────────────────────────────────────────

/// 파이썬 판 meeting.tide_lines — `st` 는 파이썬 판 `GET /api/tide`(= tide.status()) JSON.
/// Some(None) = 해당 없음(본문에 넣지 않는다), None = 넘긴다.
pub fn tide_lines(st: &Val, sgs: &[String], names: &[String]) -> Option<Option<Lines>> {
    let Val::Obj(_) = st else { return None };
    let all: Vec<Val> = match st.get("rows").filter(|v| v.truthy()) {
        None => Vec::new(),
        Some(Val::List(l)) => l.clone(),
        Some(_) => return None,
    };
    let mut rows = Vec::new();
    for r in &all {
        let Val::Obj(_) = r else { return None };
        if r.get("next").is_some_and(Val::truthy) {
            rows.push(r);
        }
    }
    let mut coast = Vec::new();
    for r in &rows {
        let sg = strs_or_empty(r.get("sigun"))?;
        if sg.iter().any(|x| sgs.contains(x)) {
            coast.push(*r);
        }
    }
    let named = names
        .iter()
        .any(|n| ["태풍", "풍랑", "호우"].iter().any(|k| n.contains(k)));
    // 받기가 멈춰 다음 만조가 모두 지났다 — 칸을 없애면 '해당 없음' 으로 읽힌다
    if rows.is_empty() && all.iter().any(|r| r.get("stale").is_some_and(Val::truthy)) {
        let mut near = named;
        for r in &all {
            near |= strs_or_empty(r.get("sigun"))?
                .iter()
                .any(|x| sgs.contains(x));
        }
        return Some(near.then(|| {
            let t = line("조위를 받지 못함 — 직접 확인".to_owned());
            (Val::List(vec![t]), Vec::new())
        }));
    }
    if rows.is_empty() || !(!coast.is_empty() || named) {
        return Some(None);
    }
    let usable: Vec<&Val> = if coast.is_empty() {
        rows.iter()
            .copied()
            .filter(|r| r.get("cuts").is_some_and(Val::truthy))
            .collect()
    } else {
        coast
    };
    let mut parts = Vec::new();
    for r in &usable {
        let nx = r.get("next")?;
        let Val::Obj(_) = nx else { return None };
        let lv = match nx.get("stage") {
            Some(stage)
                if !matches!(stage, Val::Null) && r.get("scale").is_some_and(Val::truthy) =>
            {
                let Val::Int(i) = stage else { return None };
                let i: usize = i.parse().ok()?;
                let Some(Val::List(nm)) = r.get("names") else {
                    return None;
                };
                format!("({} {})", r.get("scale")?.py_str(), nm.get(i)?.py_str())
            }
            _ => String::new(),
        };
        let Some(Val::Str(t)) = nx.get("t") else {
            return None;
        };
        let day = int2(t, 6, 8)?;
        parts.push(format!(
            "{} {}일 {}:{} {}cm{lv}",
            r.get("name")?.py_str(),
            day,
            slice(t, 8, 10),
            slice(t, 10, 12),
            g(nx.get("h")?)?
        ));
    }
    let mut out = vec![line(format!("다음 만조 — {}", parts.join(" · ")))];
    let mut wet: Vec<String> = Vec::new();
    for r in &usable {
        for w in strs_or_empty(r.get("wet"))? {
            if !wet.contains(&w) {
                wet.push(w);
            }
        }
    }
    wet.sort();
    if !wet.is_empty() {
        out.push(line(format!(
            "7일 안 만조가 지반고를 넘는 시설: {}",
            wet.join(", ")
        )));
    }
    // tide._spring_text — 같은 순간의 _LIVE["spring"]
    if let Some(sp) = st.get("spring").filter(|v| v.truthy()) {
        let Val::Obj(_) = sp else { return None };
        if sp.get("now")?.truthy() {
            let (Some(Val::Str(a)), Some(Val::Str(b))) = (sp.get("from"), sp.get("to")) else {
                return None;
            };
            out.push(line(format!(
                "대조기(계산, 공식 날짜와 다를 수 있다): {} ~ {}",
                crate::py::from(a, 5),
                crate::py::from(b, 5)
            )));
        }
    }
    let mut t = String::new();
    for r in &usable {
        match r.get("t") {
            Some(Val::Str(x)) => {
                if *x > t {
                    t = x.clone();
                }
            }
            Some(x) if x.truthy() => return None,
            _ => {}
        }
    }
    let long = crate::py::len(&t) >= 12;
    let tt = if long {
        format!(
            "{}.{}. {}:{}",
            int2(&t, 4, 6)?,
            int2(&t, 6, 8)?,
            slice(&t, 8, 10),
            slice(&t, 10, 12)
        )
    } else {
        "-".to_owned()
    };
    out.push(line(format!(
        "※ 국립해양조사원 조위 {tt} 관측 · 예측(단계는 고조정보 4단계, 폭풍해일 특보 기준과 다름)"
    )));
    let b = if long {
        vec![basis("조위(국립해양조사원)", format!("{tt} 관측"))]
    } else {
        Vec::new()
    };
    Some(Some((Val::List(out), b)))
}

// ── 적설(snow.meeting_lines) ────────────────────────────────────────

/// 파이썬 판 snow.meeting_lines — DB 의 가장 새 적설 스냅숏으로. Some(None) = 해당 없음, None = 넘긴다.
pub fn snow_lines(con: &Connection, sgs: &[String]) -> anyhow::Result<Option<Option<Lines>>> {
    let Some(snap) = snapshot(con, "snow")? else {
        return Ok(None);
    };
    let Some((_, _, data)) = snap else {
        return Ok(Some(None)); // {"active": False, …}
    };
    Ok(snow_of(&data, sgs))
}

fn snow_of(d: &Val, sgs: &[String]) -> Option<Option<Lines>> {
    let Val::Obj(_) = d else { return None }; // {**data} 가 안 된다
    if !d.get("active").is_some_and(Val::truthy) {
        return Some(None);
    }
    // d.get("alert", []) · d.get("falling", []) — 없으면 [], 있으면 글 목록이어야
    let opt_list = |k: &str| -> Option<Vec<String>> {
        match d.get(k) {
            None => Some(Vec::new()),
            Some(Val::List(_)) => strs_or_empty(d.get(k)),
            Some(_) => None,
        }
    };
    let alert = opt_list("alert")?;
    let falling = opt_list("falling")?;
    let Some(Val::Obj(siguns)) = d.get("siguns") else {
        return None;
    };
    // -(sd or 0) 로 줄 세우기(안정)
    let mut keyed = Vec::new();
    for (k, v) in siguns {
        let Val::Obj(_) = v else { return None };
        let sd = v.get("sd")?;
        let x = if sd.truthy() { num(sd)? } else { 0.0 };
        keyed.push((k.clone(), -x));
    }
    // -0.0 과 0 은 파이썬에서 같다 — total_cmp 를 쓰지 않는다(NaN 은 num 이 걸렀다)
    keyed.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut order: Vec<String> = Vec::new();
    for k in sgs
        .iter()
        .chain(&alert)
        .chain(&falling)
        .cloned()
        .chain(keyed.into_iter().map(|(k, _)| k))
    {
        if !order.contains(&k) {
            order.push(k);
        }
    }
    let mut out = Vec::new();
    for k in &order {
        let v = siguns.iter().find(|(x, _)| x == k).map(|(_, v)| v);
        let f = falling.contains(k);
        if !v.is_some_and(Val::truthy) && !f {
            continue;
        }
        let mut bits = Vec::new();
        if let Some(v) = v.filter(|v| v.truthy()) {
            if let Some(sd) = v.get("sd").filter(|x| x.truthy()) {
                bits.push(format!("적설 {}cm({})", g(sd)?, v.get("stn")?.py_str()));
            }
            if let Some(d24) = v.get("d24").filter(|x| x.truthy()) {
                bits.push(format!("24시간 신적설 {}cm", g(d24)?));
            }
        }
        let body = if bits.is_empty() {
            "쌓인 눈 없음".to_owned()
        } else {
            bits.join(" · ")
        };
        out.push(line(format!(
            "{k}: {body}{}",
            if f { " · 지금 눈" } else { "" }
        )));
    }
    let Some(Val::List(stations)) = d.get("stations") else {
        return None;
    };
    let mut mt = Vec::new();
    for r in stations {
        let Val::Obj(_) = r else { return None };
        if !r.get("mt")?.truthy() {
            continue;
        }
        let sd = r.get("sd")?;
        let x = if sd.truthy() { num(sd)? } else { 0.0 };
        if x > 0.0 {
            mt.push(format!(
                "{}({}m) {}cm",
                r.get("name")?.py_str(),
                int_d(r.get("ht")?)?,
                g(sd)?
            ));
        }
    }
    if !mt.is_empty() {
        out.push(line(format!("산지: {}", mt.join(" · "))));
    }
    let tm = match d.get("tm") {
        Some(Val::Str(t)) => t.clone(),
        Some(x) if x.truthy() => return None,
        _ => String::new(),
    };
    let long = crate::py::len(&tm) >= 12;
    let tt = if long {
        format!(
            "{}.{}. {}:{}",
            int2(&tm, 4, 6)?,
            int2(&tm, 6, 8)?,
            slice(&tm, 8, 10),
            slice(&tm, 10, 12)
        )
    } else {
        "-".to_owned()
    };
    out.push(line(format!(
        "※ 기상청 적설관측 {tt} · 대설특보 기준은 24시간 신적설(주의보 5cm · 경보 20cm, 산지 30cm)"
    )));
    let b = if long {
        vec![basis("적설(기상청 적설관측)", format!("{tt} 관측"))]
    } else {
        Vec::new()
    };
    Some(Some((Val::List(out), b)))
}

/// httpx `json=` 본문 — `json.dumps(ensure_ascii=False, separators=(",", ":"), allow_nan=False)`. NaN · inf 는 None(파이썬 판 ValueError).
pub fn compact(v: &Val) -> Option<String> {
    fn go(v: &Val, out: &mut String) -> Option<()> {
        match v {
            Val::Float(f) if !f.is_finite() => return None,
            Val::List(l) => {
                out.push('[');
                for (i, x) in l.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    go(x, out)?;
                }
                out.push(']');
            }
            Val::Obj(o) => {
                out.push('{');
                for (i, (k, x)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Val::Str(k.clone()).dumps());
                    out.push(':');
                    go(x, out)?;
                }
                out.push('}');
            }
            other => out.push_str(&other.dumps()),
        }
        Some(())
    }
    let mut out = String::new();
    go(v, &mut out)?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &str) -> Val {
        cpyjson::loads(t).unwrap()
    }

    #[test]
    fn g_like_python() {
        // [format(x, 'g') for x in …] — 파이썬 3.13
        for (x, want) in [
            (182.0, "182"),
            (182.5, "182.5"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (123456.0, "123456"),
            (1234567.0, "1.23457e+06"),
            (999999.5, "1e+06"),
            (9.999995, "10"),
            (2.35, "2.35"),
            (-0.0, "-0"),
            (-3.25, "-3.25"),
            (1e16, "1e+16"),
            (0.1 + 0.2, "0.3"),
            (12.345678, "12.3457"),
        ] {
            assert_eq!(fmt_g(x), want, "{x}");
        }
        assert_eq!(int_d(&v("3.7")).unwrap(), "3");
        assert_eq!(int_d(&v("-3.7")).unwrap(), "-3");
        assert_eq!(int_d(&v("true")).unwrap(), "1");
        assert_eq!(g(&v("\"5\"")), None);
    }

    #[test]
    fn items_like_python() {
        // reports.items({...})
        let got = items(Some(&v(
            r#"{"중점유의사항": [{"text": " a ", "subs": [" x ", "", 1.5, null, {"k": 1}]}, {"text": ""}, "s", {"text": 0}, {"text": 7, "subs": "ab"}],
                "조치계획": "글자"}"#,
        )))
        .unwrap();
        assert_eq!(
            got.dumps(),
            r#"{"중점유의사항": [{"text": "a", "subs": ["x", "1.5", "None", "{'k': 1}"]}, {"text": "7", "subs": []}], "조치계획": []}"#
        );
        assert_eq!(items(Some(&v(r#"{"조치계획": 5}"#))), None);
        assert_eq!(
            items(None).unwrap().dumps(),
            r#"{"중점유의사항": [], "조치계획": []}"#
        );
    }

    #[test]
    fn river_like_python() {
        let st = v(
            r#"{"rows": [{"kind": "dam", "name": "x(성하리)"}, {"kind": "wl", "name": "낙동강(성하리)", "v": 2.5, "stage": 1, "t": "202607011230", "thr": [1, 2.5, null]},
                {"kind": "wl", "name": "남강(적포교)", "v": 1, "stale": true, "t": "202607011100", "stage": 2},
                {"kind": "wl", "name": "황강(황강교)", "v": 0, "stage": 9, "t": "202607011240"}]}"#,
        );
        let names = ["성하리", "적포교", "황강교", "없음"].map(str::to_owned);
        let (rows, b) = river_rows(&st, &names).unwrap();
        assert_eq!(
            rows.dumps(),
            r#"[{"name": "성하리", "v": 2.5, "st": "관심", "t": "202607011230", "late": false, "thr": [1, 2.5, null]}, {"name": "적포교", "v": null, "st": "-", "t": "202607011100", "late": true, "thr": []}, {"name": "황강교", "v": 0, "st": "-", "t": "202607011240", "late": false, "thr": []}, {"name": "없음", "v": null, "st": "-", "t": null, "late": false, "thr": []}]"#
        );
        assert_eq!(
            b.unwrap().dumps(),
            r#"{"name": "하천 수위(홍수통제소)", "at": "2026-07-01 12:40 관측"}"#
        );
        assert!(
            river_rows(
                &v(r#"{"rows": [{"kind": "wl", "name": ["(성하리)"]}]}"#),
                &names
            )
            .is_none()
        );
        assert!(river_rows(&v(r#"{"rows": "ab"}"#), &names).is_none());
    }

    /// 받기가 오래 멈춰 다음 만조를 모르면 칸을 없애지 않고 못 받았다고 적는다
    #[test]
    fn tide_missing_is_said() {
        let st = |stale: bool| {
            v(&format!(
                r#"{{"rows": [{{"name": "마산", "sigun": ["창원"], "t": "202612261420", "next": null, "stale": {stale}}}]}}"#
            ))
        };
        let sg = |s: &str| vec![s.to_owned()];
        let (t, b) = tide_lines(&st(true), &sg("창원"), &[]).unwrap().unwrap();
        assert_eq!(
            t.dumps(),
            r#"[{"text": "조위를 받지 못함 — 직접 확인", "subs": []}]"#
        );
        assert!(b.is_empty());
        assert!(tide_lines(&st(true), &sg("거창"), &[]).unwrap().is_none());
        assert!(tide_lines(&st(false), &sg("창원"), &[]).unwrap().is_none());
    }

    #[test]
    fn snow_like_python() {
        // snow.meeting_lines(['창원']) — latest() 를 이 값으로 바꿔 잰 것
        let d0 = v(
            r#"{"active": true, "alert": ["거창"], "falling": ["함양"], "tm": "202601051300",
                "siguns": {"진주": {"sd": 1.5, "stn": "진주", "d24": 0}, "거창": {"sd": 4, "stn": "거창", "d24": 3.1}, "산청": {"sd": null}},
                "stations": [{"mt": true, "sd": 12.5, "name": "지리산", "ht": 1500.7}, {"mt": false, "sd": 9, "name": "x", "ht": 1}]}"#,
        );
        let (out, b) = snow_of(&d0, &["창원".to_owned()]).unwrap().unwrap();
        assert_eq!(
            out.dumps(),
            r#"[{"text": "거창: 적설 4cm(거창) · 24시간 신적설 3.1cm", "subs": []}, {"text": "함양: 쌓인 눈 없음 · 지금 눈", "subs": []}, {"text": "진주: 적설 1.5cm(진주)", "subs": []}, {"text": "산청: 쌓인 눈 없음", "subs": []}, {"text": "산지: 지리산(1500m) 12.5cm", "subs": []}, {"text": "※ 기상청 적설관측 1.5. 13:00 · 대설특보 기준은 24시간 신적설(주의보 5cm · 경보 20cm, 산지 30cm)", "subs": []}]"#
        );
        assert_eq!(b.len(), 1);
        assert!(snow_of(&v(r#"{"active": false}"#), &[]).unwrap().is_none());
    }

    #[test]
    fn compact_like_httpx() {
        assert_eq!(
            compact(&v(r#"{"a": [1, 2.5, 1e-05, null, "가\""], "b": {}}"#)).unwrap(),
            r#"{"a":[1,2.5,1e-05,null,"가\""],"b":{}}"#
        );
        assert!(compact(&v("[NaN]")).is_none());
    }
}
