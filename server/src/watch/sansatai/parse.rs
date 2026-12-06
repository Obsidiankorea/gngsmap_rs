//! 로그인 자료 풀기 — 파이썬 판 sansatai.parse_pred · parse_status · parse_mtn · parse_aws · _clean · KLES 권역
//! (parse_tanks · summarize_zones · diff_zones · intro_note · _num) 그대로.

use super::web::{jget, rows};
use crate::{
    cpyjson::{self, Val, obj},
    live::{py_eq, py_float},
    py,
};

/// 경보 코드 → (세기, 이름) — 파이썬 판 ALARM(`str(code)` 로 찾는다)
fn alarm(v: Option<&Val>) -> Option<(i64, &'static str)> {
    let s = v.map_or_else(|| "None".to_owned(), Val::py_str);
    match s.as_str() {
        "1" => Some((1, "주의보")),
        "3" => Some((2, "예비경보")),
        "2" => Some((3, "경보")),
        _ => None,
    }
}

/// 파이썬 판 safety.sigun_of — 글이 아닌 참 값은 AttributeError(`.split`)
fn sigun(addr: Option<&Val>) -> Result<Option<String>, String> {
    let a = match addr {
        None => String::new(),
        Some(x) if !x.truthy() => String::new(),
        Some(Val::Str(s)) => s.clone(),
        Some(x) => {
            return Err(format!(
                "'{}' object has no attribute 'split'",
                x.type_name()
            ));
        }
    };
    let p = py::split_ws(&a);
    if p.first() == Some(&"경상남도") && p.len() > 1 {
        let w = p[1];
        if let Some(last) = w.chars().last()
            && (last == '시' || last == '군')
        {
            let sg = &w[..w.len() - last.len_utf8()];
            return Ok((!sg.is_empty()).then(|| sg.to_owned()));
        }
    }
    Ok(None)
}

/// `str(x or "").split(",")` 에서 빈 것 뺀 것
fn csv(v: Option<&Val>) -> Val {
    let t = match v {
        Some(x) if x.truthy() => x.py_str(),
        _ => String::new(),
    };
    Val::List(
        t.split(',')
            .filter(|x| !x.is_empty())
            .map(cpyjson::s)
            .collect(),
    )
}

fn g(r: &Val, k: &str) -> Val {
    r.get(k).cloned().unwrap_or(Val::Null)
}

/// `x in (None, "-")`
fn none_or_dash(v: &Val) -> bool {
    matches!(v, Val::Null) || matches!(v, Val::Str(s) if s == "-")
}

/// 파이썬 판 parse_pred — 경남만.
pub fn parse_pred(list: Option<&Val>, kind: &str) -> Result<Vec<Val>, String> {
    let mut out = Vec::new();
    for r in rows(list)? {
        let sg = sigun(Some(&r.get("sigun").cloned().unwrap_or(cpyjson::s(""))))?;
        let a = alarm(r.get("alarmType"));
        let (Some(sg), Some(a)) = (sg, a) else {
            continue;
        };
        let anal = match r.get("analDate") {
            None => String::new(),
            Some(v) => v.py_str(),
        };
        let anal = py::strip(&anal.replace('시', "")).to_owned();
        // r.get("sigun", "").split()[-1] — 경남 주소였으니 글이다
        let gu = r
            .get("sigun")
            .map(Val::py_str)
            .and_then(|s| py::split_ws(&s).last().map(|x| (*x).to_owned()))
            .unwrap_or_default();
        out.push(obj([
            ("kind", cpyjson::s(kind)),
            ("anal", Val::Str(anal)),
            ("sigun", Val::Str(sg)),
            ("gu", Val::Str(gu)),
            ("lv", cpyjson::int(a.0)),
            ("name", cpyjson::s(a.1)),
            ("emd", csv(r.get("emdNm"))),
            ("emd_cd", csv(r.get("emdCd"))),
            (
                "sta",
                Val::Str(match r.get("staId") {
                    Some(x) if x.truthy() => x.py_str(),
                    _ => String::new(),
                }),
            ),
        ]));
    }
    Ok(out)
}

/// 파이썬 판 parse_status — 예측(산림청) ↔ 예보(시군 발령)
pub fn parse_status(list: Option<&Val>) -> Result<Vec<Val>, String> {
    let mut out = Vec::new();
    for r in rows(list)? {
        let sg = sigun(Some(&r.get("doSiGun").cloned().unwrap_or(cpyjson::s(""))))?;
        let a = alarm(r.get("alarmType"));
        let (Some(sg), Some(a)) = (sg, a) else {
            continue;
        };
        let iss = alarm(r.get("frcstIssuKindCd"));
        let first = g(r, "frstFrcstIssuDtm");
        let last = g(r, "lastFrcstRlsDtm");
        out.push(obj([
            ("sigun", Val::Str(sg)),
            ("anal", g(r, "analDate")),
            ("lv", cpyjson::int(a.0)),
            ("name", cpyjson::s(a.1)),
            ("issued", iss.map_or(Val::Null, |x| cpyjson::s(x.1))),
            (
                "issued_at",
                if none_or_dash(&first) {
                    Val::Null
                } else {
                    first
                },
            ),
            (
                "released_at",
                if none_or_dash(&last) { Val::Null } else { last },
            ),
            (
                "code",
                Val::Str(match r.get("siguCode") {
                    Some(x) if x.truthy() => x.py_str(),
                    _ => String::new(),
                }),
            ),
        ]));
    }
    Ok(out)
}

/// `float(x)` — KeyError · TypeError · ValueError 는 None(그 줄을 건너뛴다)
fn fl(v: Option<&Val>) -> Option<f64> {
    v.and_then(py_float)
}

/// `for r in rows or []:` 다음 `r["…"]` 로 읽는 자리 — dict 아닌 줄은 TypeError 로 건너뛴다(그 줄만).
/// dict · 글을 돌면 열쇠 · 글자(글)가 나와 모두 건너뛴다. 숫자는 돌 수 없어 TypeError(잡지 않는다).
fn lenient(v: Option<&Val>) -> Result<Vec<&Val>, String> {
    match v {
        None => Ok(Vec::new()),
        Some(x) if !x.truthy() => Ok(Vec::new()),
        Some(Val::List(l)) => Ok(l.iter().filter(|r| matches!(r, Val::Obj(_))).collect()),
        Some(Val::Obj(_) | Val::Str(_)) => Ok(Vec::new()),
        Some(x) => Err(format!("'{}' object is not iterable", x.type_name())),
    }
}

/// 파이썬 판 parse_mtn — 산악기상 관측소. 못 읽는 줄은 건너뛴다.
pub fn parse_mtn(list: Option<&Val>) -> Result<Vec<Val>, String> {
    let mut out = Vec::new();
    for r in lenient(list)? {
        let Some(name) = r.get("wtherObsrrNm").cloned() else {
            continue;
        };
        let sg = sigun(Some(
            &r.get("wtherObsrrAddr").cloned().unwrap_or(cpyjson::s("")),
        ))?;
        let (Some(lon), Some(lat)) = (
            fl(r.get("wtherObsrrLctnXcrd")),
            fl(r.get("wtherObsrrLctnYcrd")),
        ) else {
            continue;
        };
        let rain = g(r, "rainHour");
        let mm = if matches!(&rain, Val::Null)
            || matches!(&rain, Val::Str(s) if s == "-" || s.is_empty())
        {
            Val::Null
        } else {
            match py_float(&rain) {
                Some(f) => Val::Float(f),
                None => continue,
            }
        };
        let at = match r.get("rainAnlssDtm") {
            Some(x) if x.truthy() => x.py_str(),
            _ => String::new(),
        };
        out.push(obj([
            ("name", name),
            ("sigun", cpyjson::opt_s(sg.as_deref())),
            ("lon", Val::Float(lon)),
            ("lat", Val::Float(lat)),
            ("mm", mm),
            ("at", Val::Str(at.replace('시', ":00"))),
        ]));
    }
    Ok(out)
}

/// 파이썬 판 parse_aws — 산림청 AWS(10분)
pub fn parse_aws(list: Option<&Val>) -> Result<Vec<Val>, String> {
    let mut out = Vec::new();
    for r in lenient(list)? {
        let Some(name) = r.get("wtherObsrrNm").cloned() else {
            continue;
        };
        let stn = g(r, "cdStn");
        let sg = sigun(Some(
            &r.get("wtherObsrrAddr").cloned().unwrap_or(cpyjson::s("")),
        ))?;
        let (Some(lon), Some(lat)) = (
            fl(r.get("wtherObsrrLctnXcrd")),
            fl(r.get("wtherObsrrLctnYcrd")),
        ) else {
            continue;
        };
        out.push(obj([
            ("name", name),
            ("stn", stn),
            ("sigun", cpyjson::opt_s(sg.as_deref())),
            ("lon", Val::Float(lon)),
            ("lat", Val::Float(lat)),
            ("ta", g(r, "airTemp")),
            ("ws", g(r, "windSpeed")),
            ("wd", g(r, "windDir")),
            ("hm", g(r, "relHumidity")),
            ("rn", g(r, "amoOfPreciptF")),
        ]));
    }
    Ok(out)
}

const PERSONAL: [&str; 11] = [
    "userInfo",
    "frcstWriterNm",
    "frcstIssuWritrNm",
    "frcstWriterPstnNm",
    "rgterId",
    "upusrId",
    "frstRgterId",
    "lastUpusrId",
    "lastUpusrNm",
    "userPhone",
    "userPwd",
];

const DROP_EXACT: [&str; 31] = [
    "paging",
    "sord",
    "rows",
    "page",
    "distinct",
    "geom",
    "pageIndex",
    "recordCountPerPage",
    "lastRecordIndex",
    "displayRow",
    "displayPage",
    "beginPage",
    "endPage",
    "prev",
    "next",
    "startNum",
    "endNum",
    "totalPage",
    "rowNum",
    "totalCount",
    "sortColumn",
    "sortDir",
    "count",
    "groupCnt",
    "rainInfo",
    "rainFrom",
    "rainTo",
    "frcstlist",
    "infoArcd",
    "searchSiguCode",
    "emdcnt",
];

/// 파이썬 판 DROP 정규식(`re.match` · `$` 는 끝 줄바꿈 하나 앞에서도 맞는다)
fn dropped(k: &str) -> bool {
    let k = k.strip_suffix('\n').unwrap_or(k);
    if k.contains('\n') {
        return false;
    }
    if DROP_EXACT.contains(&k) || k.ends_with("Cnt") || k.starts_with("ntfcn") {
        return true;
    }
    let upper_after = |p: &str| {
        k.strip_prefix(p)
            .and_then(|r| r.chars().next())
            .is_some_and(|c| c.is_ascii_uppercase())
    };
    if upper_after("select") || upper_after("search") || upper_after("is") {
        return true;
    }
    let kw = k.strip_prefix('s').unwrap_or(k);
    let kw2 = |x: &str| {
        x.strip_prefix("keyword")
            .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
    };
    kw2(k) || kw2(kw)
}

/// 파이썬 판 _clean — 계정 · 실명 · 도형 · 화면용 빈 칸을 뺀다(재귀)
pub fn clean(v: &Val) -> Val {
    match v {
        Val::Obj(o) => Val::Obj(
            o.iter()
                .filter(|(k, x)| {
                    !PERSONAL.contains(&k.as_str())
                        && !dropped(k)
                        && !matches!(x, Val::Null)
                        && !matches!(x, Val::Str(s) if s.is_empty())
                })
                .map(|(k, x)| (k.clone(), clean(x)))
                .collect(),
        ),
        Val::List(l) => Val::List(l.iter().map(clean).collect()),
        x => x.clone(),
    }
}

// ── KLES 권역 ───────────────────────────────────────────────────────

/// 파이썬 판 _num — `int(f) if f == int(f) else round(f, 2)`. Err 는 잡지 않는 예외(inf · nan).
pub fn num(v: Option<&Val>) -> Result<Option<Val>, String> {
    let Some(f) = v.and_then(py_float) else {
        return Ok(None);
    };
    if f.is_nan() {
        return Err("cannot convert float NaN to integer".into());
    }
    if f.is_infinite() {
        return Err("cannot convert float infinity to integer".into());
    }
    Ok(Some(if f == f.trunc() {
        Val::Int(format!("{}", f.trunc() as i128))
    } else {
        Val::Float(crate::gridnum::round_n(f, 2))
    }))
}

fn as_f(v: &Val) -> f64 {
    match v {
        Val::Int(s) => s.parse().unwrap_or(f64::NAN),
        Val::Float(f) => *f,
        _ => f64::NAN,
    }
}

/// 숫자 집합(파이썬 set — 1 과 1.0 은 하나, 먼저 넣은 것) → sorted
fn sorted_set(xs: impl IntoIterator<Item = Val>) -> Vec<Val> {
    let mut out: Vec<Val> = Vec::new();
    for x in xs {
        if !out.iter().any(|y| py_eq(y, &x)) {
            out.push(x);
        }
    }
    out.sort_by(|a, b| as_f(a).total_cmp(&as_f(b)));
    out
}

/// `s[0] if len(s) == 1 else s or None`
fn one_or_list(s: Vec<Val>) -> Val {
    match s.len() {
        0 => Val::Null,
        1 => s.into_iter().next().unwrap_or(Val::Null),
        _ => Val::List(s),
    }
}

/// 한 권역 — (watch, warn, n)
#[derive(Clone)]
pub struct Zone {
    pub watch: Val,
    pub warn: Val,
    pub n: i64,
}

/// 파이썬 판 parse_tanks — {권역: {watch, warn, n}}(받은 차례)
pub fn parse_tanks(rows: &[Val]) -> Result<Vec<(String, Zone)>, String> {
    let mut acc: Vec<(String, Vec<Val>, Vec<Val>, i64)> = Vec::new();
    for r in rows {
        let z = match r.get("modelDstrcId") {
            Some(x) if x.truthy() => py::strip(&x.py_str()).to_owned(),
            _ => String::new(),
        };
        if z.is_empty() {
            continue;
        }
        let i = match acc.iter().position(|(k, ..)| *k == z) {
            Some(i) => i,
            None => {
                acc.push((z, Vec::new(), Vec::new(), 0));
                acc.len() - 1
            }
        };
        acc[i].3 += 1;
        if let Some(v) = num(r.get("watchPndg"))? {
            acc[i].1.push(v);
        }
        if let Some(v) = num(r.get("wrnngPndg"))? {
            acc[i].2.push(v);
        }
    }
    Ok(acc
        .into_iter()
        .map(|(z, w, x, n)| {
            (
                z,
                Zone {
                    watch: one_or_list(sorted_set(w)),
                    warn: one_or_list(sorted_set(x)),
                    n,
                },
            )
        })
        .collect())
}

/// 임시 권역(2025 경남 대형산불)
pub const TEMP_ZONES: [&str; 3] = ["2-5", "4-3", "4-4"];

/// 파이썬 판 summarize_zones — 시군별 parse_tanks → {zones, sigun, temp}
pub fn summarize(by: &[(String, Vec<(String, Zone)>)]) -> Val {
    // 권역 → (watch, warn, n, 시군들)
    let mut zones: Vec<(String, Val, Val, i64, Vec<String>)> = Vec::new();
    for (sg, zs) in by {
        for (z, d) in zs {
            let i = match zones.iter().position(|x| x.0 == *z) {
                Some(i) => i,
                None => {
                    zones.push((z.clone(), d.watch.clone(), d.warn.clone(), 0, Vec::new()));
                    zones.len() - 1
                }
            };
            let t = &mut zones[i];
            t.3 += d.n;
            t.4.push(sg.clone());
            for (cur, new) in [(&mut t.1, &d.watch), (&mut t.2, &d.warn)] {
                if !py_eq(cur, new) {
                    let a = match &*cur {
                        Val::List(l) => l.clone(),
                        x => vec![x.clone()],
                    };
                    let b = match new {
                        Val::List(l) => l.clone(),
                        x => vec![x.clone()],
                    };
                    *cur = Val::List(sorted_set(
                        a.into_iter().chain(b).filter(|x| !matches!(x, Val::Null)),
                    ));
                }
            }
        }
    }
    zones.sort_by(|a, b| a.0.cmp(&b.0));
    let zone_val = |t: &(String, Val, Val, i64, Vec<String>)| {
        obj([
            ("watch", t.1.clone()),
            ("warn", t.2.clone()),
            ("n", cpyjson::int(t.3)),
            (
                "sigun",
                Val::List(t.4.iter().map(|s| cpyjson::s(s)).collect()),
            ),
        ])
    };
    let sigun = Val::Obj(
        by.iter()
            .map(|(sg, zs)| {
                let mut zs: Vec<&(String, Zone)> = zs.iter().collect();
                zs.sort_by(|a, b| a.0.cmp(&b.0));
                (
                    sg.clone(),
                    Val::Obj(
                        zs.iter()
                            .map(|(z, d)| (z.clone(), cpyjson::int(d.n)))
                            .collect(),
                    ),
                )
            })
            .collect(),
    );
    let temp = Val::Obj(
        TEMP_ZONES
            .iter()
            .filter_map(|z| {
                zones.iter().find(|t| t.0 == *z).map(|t| {
                    (
                        (*z).to_owned(),
                        Val::List(t.4.iter().map(|s| cpyjson::s(s)).collect()),
                    )
                })
            })
            .collect(),
    );
    obj([
        (
            "zones",
            Val::Obj(zones.iter().map(|t| (t.0.clone(), zone_val(t))).collect()),
        ),
        ("sigun", sigun),
        ("temp", temp),
    ])
}

/// 파이썬 판 intro_note — 태그를 지우고 '한시적' 이 든 문장(`.` `。` `※` 사이)
pub fn intro_note(html: &str) -> Option<String> {
    // re.sub(r"<[^>]+>", " ", html)
    let mut t = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        t.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('>') {
            Some(j) if j > 0 => {
                t.push(' ');
                rest = &after[j + 1..];
            }
            _ => {
                t.push('<');
                rest = after;
            }
        }
    }
    t.push_str(rest);
    // re.sub(r"\s+", " ", …)
    let mut flat = String::new();
    let mut gap = false;
    for c in t.chars() {
        if py::is_space(c) {
            if !gap {
                flat.push(' ');
            }
            gap = true;
        } else {
            flat.push(c);
            gap = false;
        }
    }
    flat.split(['.', '。', '※'])
        .find(|seg| seg.contains("한시적"))
        .map(|seg| py::strip(seg).to_owned())
}

/// 파이썬 f-string 의 `{x}`
fn f(v: Option<&Val>) -> String {
    v.map_or_else(|| "None".to_owned(), Val::py_str)
}

/// `', '.join(x or [])` — 글 목록만(아니면 Err — 파이썬 판 TypeError)
fn join(v: Option<&Val>) -> Result<String, String> {
    match v {
        None => Ok(String::new()),
        Some(x) if !x.truthy() => Ok(String::new()),
        Some(Val::List(l)) => l
            .iter()
            .map(|x| match x {
                Val::Str(s) => Ok(s.clone()),
                o => Err(format!(
                    "sequence item 0: expected str instance, {} found",
                    o.type_name()
                )),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|v| v.join(", ")),
        Some(Val::Str(s)) => Ok(s.chars().map(String::from).collect::<Vec<_>>().join(", ")),
        Some(Val::Obj(o)) => Ok(o
            .iter()
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>()
            .join(", ")),
        Some(x) => Err(format!("can only join an iterable, not {}", x.type_name())),
    }
}

/// 파이썬 판 diff_zones — 지난 확인과 달라진 것(처음이면 빈 목록)
pub fn diff_zones(old: Option<&Val>, new: &Val) -> Result<Vec<String>, String> {
    let Some(old) = old.filter(|o| o.truthy()) else {
        return Ok(Vec::new());
    };
    let og = |k: &str| jget(old, k);
    let empty = Val::Obj(Vec::new());
    let oz = og("zones")?.filter(|v| v.truthy()).unwrap_or(&empty);
    let nz = new.get("zones").filter(|v| v.truthy()).unwrap_or(&empty);
    let keys = |z: &Val| -> Vec<String> {
        match z {
            Val::Obj(o) => o.iter().map(|(k, _)| k.clone()).collect(),
            _ => Vec::new(),
        }
    };
    let mut all: Vec<String> = keys(oz);
    for k in keys(nz) {
        if !all.contains(&k) {
            all.push(k);
        }
    }
    all.sort();
    let mut out = Vec::new();
    for z in all {
        let (a, b) = (
            oz.get(&z).filter(|v| v.truthy()),
            nz.get(&z).filter(|v| v.truthy()),
        );
        let tmp = if TEMP_ZONES.contains(&z.as_str()) {
            " (산불 임시 권역)"
        } else {
            ""
        };
        match (a, b) {
            (Some(a), None) => out.push(format!(
                "권역 {z}{tmp} 이 없어졌다 — 전에는 {}",
                join(jget(a, "sigun")?)?
            )),
            (None, Some(b)) => out.push(format!(
                "권역 {z}{tmp} 이 새로 생겼다 — {}, 주의보 {} · 경보 {}",
                join(b.get("sigun"))?,
                f(b.get("watch")),
                f(b.get("warn"))
            )),
            (Some(a), Some(b)) => {
                let (aw, ax) = (
                    jget(a, "watch")?.cloned().unwrap_or(Val::Null),
                    jget(a, "warn")?.cloned().unwrap_or(Val::Null),
                );
                let (bw, bx) = (g(b, "watch"), g(b, "warn"));
                if !(py_eq(&aw, &bw) && py_eq(&ax, &bx)) {
                    out.push(format!(
                        "권역 {z}{tmp} 기준이 바뀌었다 — 주의보 {}→{} · 경보 {}→{}",
                        aw.py_str(),
                        bw.py_str(),
                        ax.py_str(),
                        bx.py_str()
                    ));
                }
                let sl = |v: Option<&Val>| -> Vec<String> {
                    let mut l: Vec<String> = match v {
                        Some(Val::List(l)) => l.iter().map(Val::py_str).collect(),
                        _ => Vec::new(),
                    };
                    l.sort();
                    l
                };
                if sl(a.get("sigun")) != sl(b.get("sigun")) {
                    out.push(format!(
                        "권역 {z}{tmp} 이 걸린 시군이 바뀌었다 — {} → {}",
                        join(a.get("sigun"))?,
                        join(b.get("sigun"))?
                    ));
                }
            }
            (None, None) => {}
        }
    }
    let intro = |v: Option<&Val>| v.filter(|x| x.truthy()).cloned();
    let (oi, ni) = (intro(og("intro")?), intro(new.get("intro")));
    let same = match (&oi, &ni) {
        (None, None) => true,
        (Some(a), Some(b)) => py_eq(a, b),
        _ => false,
    };
    if !same {
        out.push(format!(
            "시스템소개의 '한시적' 문구가 바뀌었다 — {}",
            ni.map_or("(없어짐)".to_owned(), |v| v.py_str())
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_like_python_regex() {
        for k in [
            "keyword1",
            "skeyword22",
            "selectA",
            "searchX1",
            "isY",
            "rows",
            "rows\n",
            "fooCnt",
            "ntfcnX",
            "emdcnt",
            "Cnt",
        ] {
            assert!(dropped(k), "{k}");
        }
        for k in [
            "keyword",
            "keywordx",
            "select",
            "selectx",
            "is",
            "rowsx",
            "rows\n\n",
            "sta",
            "frcstlistx",
            "isa",
        ] {
            assert!(!dropped(k), "{k}");
        }
    }

    #[test]
    fn intro_like_python() {
        let h = "<p>안내.</p><div>2-5 권역은\n 산불 피해지 <b>한시적</b> 운영 ※ 끝</div>。다음 한시적 문장.";
        assert_eq!(
            intro_note(h).as_deref(),
            Some("2-5 권역은 산불 피해지 한시적 운영")
        );
        assert_eq!(intro_note("<>한시적<a"), Some("<>한시적<a".to_owned()));
        assert_eq!(intro_note("없음"), None);
    }

    #[test]
    fn tanks_and_zones_like_python() {
        let rows = match cpyjson::loads(
            r#"[{"modelDstrcId": "2-5", "watchPndg": "28", "wrnngPndg": 35.0},
                {"modelDstrcId": " 2-5 ", "watchPndg": 28.004, "wrnngPndg": "x"},
                {"modelDstrcId": "1-1", "watchPndg": null},
                {"modelDstrcId": "", "watchPndg": 1}]"#,
        )
        .unwrap()
        {
            Val::List(l) => l,
            _ => unreachable!(),
        };
        let t = parse_tanks(&rows).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].1.watch.dumps(), "28");
        assert_eq!(t[0].1.warn.dumps(), "35");
        assert_eq!(t[1].1.watch, Val::Null);
        let s = summarize(&[
            ("진주시".into(), t.clone()),
            (
                "하동군".into(),
                vec![(
                    "2-5".into(),
                    Zone {
                        watch: cpyjson::int(30),
                        warn: cpyjson::int(35),
                        n: 2,
                    },
                )],
            ),
        ]);
        assert_eq!(
            s.dumps(),
            r#"{"zones": {"1-1": {"watch": null, "warn": null, "n": 1, "sigun": ["진주시"]}, "2-5": {"watch": [28, 30], "warn": 35, "n": 4, "sigun": ["진주시", "하동군"]}}, "sigun": {"진주시": {"1-1": 1, "2-5": 2}, "하동군": {"2-5": 2}}, "temp": {"2-5": ["진주시", "하동군"]}}"#
        );
        // 파이썬 판 diff_zones 로 잰 값
        let mut old = match s {
            Val::Obj(o) => o,
            _ => unreachable!(),
        };
        old.retain(|(k, _)| k == "zones");
        old.push(("intro".into(), cpyjson::s("a")));
        let new = cpyjson::loads(r#"{"zones": {"2-5": {"watch": 29, "warn": [35, 40], "sigun": ["하동군"]}, "4-4": {"watch": 41, "warn": 52, "sigun": ["산청군"]}}, "intro": null}"#).unwrap();
        assert_eq!(
            diff_zones(Some(&Val::Obj(old)), &new).unwrap(),
            vec![
                "권역 1-1 이 없어졌다 — 전에는 진주시",
                "권역 2-5 (산불 임시 권역) 기준이 바뀌었다 — 주의보 [28, 30]→29 · 경보 35→[35, 40]",
                "권역 2-5 (산불 임시 권역) 이 걸린 시군이 바뀌었다 — 진주시, 하동군 → 하동군",
                "권역 4-4 (산불 임시 권역) 이 새로 생겼다 — 산청군, 주의보 41 · 경보 52",
                "시스템소개의 '한시적' 문구가 바뀌었다 — (없어짐)",
            ]
        );
    }
}
