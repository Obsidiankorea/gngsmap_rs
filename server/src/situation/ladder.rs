//! 읍면동 하나의 3대 유형 단계 대조 — 파이썬 판 ai._st · _all · _part · _eta · _gap · gap_text · _fld · _riv · ladders 그대로.

use serde_json::{Map, Value, json};

use super::num::{Num, opt_json};
use crate::wiki::rules::Rules;

/// 파이썬 판 ai.RN1_CAP
pub const RN1_CAP: f64 = 30.0;

pub fn st(v: Option<Num>, need: Num) -> &'static str {
    match v {
        None => "unknown",
        Some(v) if v.ge(need) => "met",
        Some(v) if v.f() >= 0.7 * need.f() => "near",
        Some(_) => "no",
    }
}

fn all(parts: &[&'static str]) -> &'static str {
    if parts.contains(&"unknown") {
        return if parts.contains(&"no") {
            "no"
        } else {
            "unknown"
        };
    }
    if parts.iter().all(|p| *p == "met") {
        return "met";
    }
    if parts.iter().all(|p| matches!(*p, "met" | "near")) {
        "near"
    } else {
        "no"
    }
}

/// 조건 한 토막(파이썬 `_part` 의 dict)
#[derive(Clone, Debug)]
pub struct Part {
    label: String,
    now: Option<Num>,
    need: Num,
    unit: &'static str,
    pct: Option<i64>,
    left: Option<Num>,
    eta: Option<Eta>,
}

/// `_eta` 의 값 — at · i 가 None 이면 '예보 시간 안엔 넘지 않음'
#[derive(Clone, Debug, PartialEq)]
pub struct Eta {
    at: Option<String>,
    i: Option<usize>,
}

impl Eta {
    fn json(&self) -> Value {
        json!({"at": self.at, "i": self.i})
    }
}

/// 파이썬 `_part` — 끝없는 비율이면 None(파이썬 판 OverflowError)
fn part(
    label: impl Into<String>,
    v: Option<Num>,
    need: Num,
    unit: &'static str,
    eta: Option<Eta>,
) -> Option<Part> {
    let (pct, left) = match v {
        None => (None, None),
        Some(v) => (
            Some(Num::F(v.f() / need.f() * 100.0).round0()?),
            Some(need.sub(v).max(Num::I(0)).round1()),
        ),
    };
    Some(Part {
        label: label.into(),
        now: v,
        need,
        unit,
        pct,
        left,
        eta,
    })
}

impl Part {
    fn json(&self) -> Value {
        json!({"label": self.label, "now": opt_json(self.now), "need": self.need.json(), "unit": self.unit,
               "pct": self.pct, "left": opt_json(self.left), "eta": self.eta.as_ref().map(Eta::json)})
    }
}

/// 파이썬 `_eta`
fn eta(v: Option<Num>, need: Num, hours: &[f64], labels: &[String]) -> Option<Eta> {
    let v = v?;
    if v.ge(need) || hours.is_empty() {
        return None;
    }
    let mut s = v;
    for (i, x) in hours.iter().enumerate() {
        s = s.add(Num::F(*x));
        if s.ge(need) {
            return Some(Eta {
                at: labels.get(i).cloned(),
                i: Some(i),
            });
        }
    }
    Some(Eta { at: None, i: None })
}

/// 파이썬 `_gap`
pub fn gap(parts: &[Part]) -> Option<Value> {
    let known: Vec<&Part> = parts.iter().filter(|p| p.pct.is_some()).collect();
    // min(known, key=pct) — 같으면 앞의 것
    let w = *known
        .iter()
        .reduce(|a, b| if b.pct < a.pct { b } else { a })?;
    let unmet: Vec<&&Part> = known
        .iter()
        .filter(|p| p.left.is_some_and(|l| l.gt(Num::I(0))))
        .collect();
    let partial = known.len() < parts.len();
    let mut e = Value::Null;
    if !unmet.is_empty() && !partial && unmet.iter().all(|p| p.eta.is_some()) {
        let got: Vec<&Eta> = unmet.iter().filter_map(|p| p.eta.as_ref()).collect();
        e = if got.iter().any(|x| x.at.is_none()) {
            json!({"at": null})
        } else {
            // max(got, key=i) — 같으면 앞의 것(여기 i 는 모두 정수)
            got.iter()
                .copied()
                .reduce(|a, b| if b.i > a.i { b } else { a })
                .map_or(Value::Null, Eta::json)
        };
    }
    Some(
        json!({"pct": w.pct, "left": opt_json(w.left), "unit": w.unit, "by": w.label, "partial": partial,
                "eta": e, "parts": parts.iter().map(Part::json).collect::<Vec<_>>()}),
    )
}

/// 파이썬 판 gap_text — c 는 ladders 한 줄
pub fn gap_text(c: &Value) -> Option<String> {
    let g = match c.get("gap") {
        None | Some(Value::Null) => return Some(String::new()),
        Some(g) => g,
    };
    let mut s = format!("기준 {}%", g["pct"].as_i64()?);
    let left = Num::of(&g["left"])?;
    if left.truthy() {
        s += &format!(
            " · 남은 {}{}({})",
            left.g(),
            g["unit"].as_str()?,
            g["by"].as_str()?
        );
    }
    match &g["eta"] {
        Value::Null => {}
        Value::Object(e) if e.is_empty() => {}
        Value::Object(e) => match e.get("at") {
            Some(Value::String(at)) if !at.is_empty() => {
                s += &format!(" · 예보대로면 {at}시경 넘음")
            }
            Some(Value::String(_) | Value::Null) => s += " · 예보 시간 안엔 넘지 않음",
            _ => return None,
        },
        _ => return None,
    }
    if g["partial"].as_bool()? {
        s += " · 일부 조건은 모름";
    }
    Some(s)
}

/// situation 이 만든 하천 한 줄(ai.river_of) 가운데 ladders 가 보는 것
pub struct River {
    pub stage: i64,
    pub name: String,
    pub wl: Option<Num>,
    pub thr: Vec<Option<Num>>,
    /// 묵은 값(90분 넘음) — 이미 넘은 단계만 믿고 나머지는 모름
    pub late: bool,
    /// 홍수통제소 자료 자체를 오래 못 받음 — 홍수예보도 모름
    pub old: bool,
}

/// 파이썬 `_riv`
fn riv(rv: Option<&River>, need: usize) -> Option<(&'static str, Option<Value>)> {
    let Some(rv) = rv else {
        return Some(("unknown", None));
    };
    let n = need as i64;
    if rv.late && rv.stage < n {
        return Some(("unknown", None));
    }
    let s = if rv.stage >= n {
        "met"
    } else if rv.stage == n - 1 {
        "near"
    } else {
        "no"
    };
    let t = if rv.thr.len() >= need {
        rv.thr[need - 1]
    } else {
        None
    };
    let (Some(t), Some(wl)) = (t.filter(|t| t.truthy()), rv.wl) else {
        return Some((s, None));
    };
    let mut p = part(format!("{} 수위", rv.name), Some(wl), t, "m", None)?;
    let base = match rv.thr.first() {
        Some(Some(b)) if t.gt(*b) => *b,
        _ => Num::I(0),
    };
    let den = t.sub(base);
    if den.f() == 0.0 {
        return None; // 파이썬 판 ZeroDivisionError
    }
    p.pct = Some(Num::F(wl.sub(base).max(Num::I(0)).f() / den.f() * 100.0).round0()?);
    Some((s, gap(&[p])))
}

/// 홍수예보 발령 단계(`s["fc"]["lv"]`)들 — 파이썬 `_fld`
fn fld(rv: Option<&River>, lvs: &[Num], need: i64) -> &'static str {
    if lvs.iter().any(|l| l.ge(Num::I(need))) {
        "met"
    } else if rv.is_some_and(|r| !r.old) {
        "no"
    } else {
        "unknown"
    }
}

/// ladders 가 보는 읍면동 한 줄
pub struct Input<'a> {
    pub rain: [Option<Num>; 5],
    pub m15: Option<Num>,
    pub fc_peak: Option<Num>,
    pub fc_run30: Option<Num>,
    pub hours: &'a [f64],
    pub labels: &'a [String],
}

fn line(stage: &str, rule: String, st: &str, gap: Option<Option<Value>>) -> Value {
    let mut m = Map::new();
    m.insert("stage".into(), json!(stage));
    let basis = if rule.contains("예보") || rule.contains("예측정보") {
        "fc"
    } else {
        "obs"
    };
    m.insert("rule".into(), json!(rule));
    m.insert("st".into(), json!(st));
    if let Some(g) = gap {
        m.insert("gap".into(), g.unwrap_or(Value::Null));
    }
    m.insert("basis".into(), json!(basis));
    Value::Object(m)
}

/// 파이썬 판 ai.ladders — (유형, 줄들) 차례 그대로. None 이면 파이썬 판이 예외를 낼 꼴.
#[allow(clippy::too_many_arguments)]
pub fn ladders(
    r: &Input,
    rules: &Rules,
    night: bool,
    alerts: &[String],
    alert_late: bool,
    rv: Option<&River>,
    fld_lv: &[Num],
    plv: Option<Num>,
) -> Option<Vec<(&'static str, Vec<Value>)>> {
    let [o1, _, o12, o24, o48] = r.rain;
    let (fpk, f3, q15) = (r.fc_peak, r.fc_run30, r.m15);
    // max(x for x in (o24, o48) if x is not None) — 같으면 앞의 것
    let accum = match (o24, o48) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let fcap = fpk.is_some_and(|f| f.eq(Num::F(RN1_CAP)));
    let l = |k: &str| Num::I(rules.get(&format!("산사태_{k}")));
    let h = |k: &str| Num::I(rules.get(&format!("하천_{k}")));
    let u = |k: &str| Num::I(rules.get(&format!("지하공간_{k}")));
    let f50 = if fpk.is_none() || fcap {
        "unknown"
    } else {
        st(fpk, l("사전대피_예보시우량"))
    };
    let f55 = if fpk.is_none() || fcap {
        "unknown"
    } else {
        st(fpk, u("사전대피_예보시우량"))
    };
    let hoou = alerts.iter().any(|a| a.starts_with("호우"));
    // 특보를 오래 확인하지 못했으면 '아님' 이 아니라 '모름'(앞에서 걸린 것은 그대로 충족)
    let al = |met: bool| match (met, alert_late) {
        (true, _) => "met",
        (false, true) => "unknown",
        (false, false) => "no",
    };
    let fpk_ok = if fcap { None } else { fpk };
    let cum = |label: &str, v: Option<Num>, need: Num| {
        part(label, v, need, "㎜", eta(v, need, r.hours, r.labels))
    };
    let one = |label: &str, v: Option<Num>, need: Num, unit: &'static str| {
        part(label, v, need, unit, None)
    };
    let acc_rows = |stage: &str| -> Option<Vec<Value>> {
        let mut out = Vec::new();
        for (hh, x) in [(12, o12), (24, o24)] {
            let need = l(&format!("{stage}_{hh}시간"));
            out.push(line(
                stage,
                format!("{hh}시간 {}㎜↑(실황)", need.repr()),
                st(x, need),
                Some(gap(&[cum(&format!("{hh}시간"), x, need)?])),
            ));
        }
        Some(out)
    };
    let pred = |need: i64, near: Option<i64>| match plv {
        None => "unknown",
        Some(p) if p.ge(Num::I(need)) => "met",
        Some(p) if near.is_some_and(|n| p.ge(Num::I(n))) => "near",
        Some(_) => "no",
    };
    let mut slide = acc_rows("통제")?;
    slide.push(line(
        "통제",
        "산림청 산사태 예측정보 주의보↑(시군)".into(),
        pred(1, None),
        None,
    ));
    slide.extend(acc_rows("사전대피")?);
    let need = l("사전대피_예보시우량");
    slide.push(line(
        "사전대피",
        format!("시간당 {}㎜↑ 예보", need.repr()),
        f50,
        Some(gap(&[one("예보 시우량", fpk_ok, need, "㎜/h")?])),
    ));
    let need = l("사전대피_야간예보시우량");
    slide.push(line(
        "사전대피",
        format!("취약시간대(21~06시) 시간당 {}㎜↑ 예보", need.repr()),
        if night { st(fpk, need) } else { "no" },
        Some(if night {
            gap(&[one("예보 시우량", fpk, need, "㎜/h")?])
        } else {
            None
        }),
    ));
    slide.push(line(
        "사전대피",
        "산림청 산사태 예측정보 예비경보↑(시군 · 주의보면 근접)".into(),
        pred(2, Some(1)),
        None,
    ));
    slide.extend(acc_rows("긴급대피")?);
    slide.push(line(
        "긴급대피",
        "산림청 산사태 예측정보 경보(시군)".into(),
        pred(2, None),
        None,
    ));

    let (hr, hd) = (h("통제_시우량"), h("통제_지속시간"));
    let (ha, hf) = (h("사전대피_누적"), h("사전대피_예보시우량"));
    let (ea, eh) = (h("긴급대피_누적"), h("긴급대피_시우량"));
    let (r2, r3) = (riv(rv, 2)?, riv(rv, 3)?);
    let river = vec![
        line(
            "통제",
            format!("{}㎜/h↑ {}시간 이상 지속 예보", hr.repr(), hd.repr()),
            st(f3, hd),
            Some(gap(&[one(
                &format!("{}㎜/h↑ 이어진 시간", hr.repr()),
                f3,
                hd,
                "시간",
            )?])),
        ),
        line(
            "사전대피",
            format!("누적 {}㎜↑ + {}㎜/h↑ 예보", ha.repr(), hf.repr()),
            all(&[st(accum, ha), st(fpk, hf)]),
            Some(gap(&[
                cum("일/누적", accum, ha)?,
                one("예보 시우량", fpk, hf, "㎜/h")?,
            ])),
        ),
        line(
            "긴급대피",
            format!("누적 {}㎜↑ + {}㎜/h↑ 실제", ea.repr(), eh.repr()),
            all(&[st(accum, ea), st(o1, eh)]),
            Some(gap(&[
                cum("일/누적", accum, ea)?,
                one("1시간", o1, eh, "㎜/h")?,
            ])),
        ),
        line(
            "긴급대피",
            "호우경보 · 태풍경보 발령".into(),
            al(alerts.iter().any(|a| a == "호우경보" || a == "태풍경보")),
            None,
        ),
        line(
            "통제",
            "홍수주의보 수준 하천수위(주의보 수위↑, 홍수통제소)".into(),
            r2.0,
            Some(r2.1),
        ),
        line(
            "긴급대피",
            "홍수경보 수준 하천수위(경보 수위↑, 홍수통제소)".into(),
            r3.0,
            Some(r3.1),
        ),
        line(
            "통제",
            "홍수주의보 발령(홍수통제소)".into(),
            fld(rv, fld_lv, 2),
            None,
        ),
        line(
            "긴급대피",
            "홍수경보 발령(홍수통제소)".into(),
            fld(rv, fld_lv, 3),
            None,
        ),
    ];

    let (u15, uf) = (u("사전대피_15분"), u("사전대피_예보시우량"));
    let (e15, eh) = (u("긴급대피_15분"), u("긴급대피_시우량"));
    let under = vec![
        line("통제", "(지하차도) 호우특보 발령".into(), al(hoou), None),
        line(
            "사전대피",
            format!("15분 {}㎜↑ + 시간당 {}㎜↑ 예보", u15.repr(), uf.repr()),
            all(&[st(q15, u15), f55]),
            Some(gap(&[
                one("15분", q15, u15, "㎜")?,
                one("예보 시우량", fpk_ok, uf, "㎜/h")?,
            ])),
        ),
        line(
            "긴급대피",
            format!("15분 {}㎜↑ + 시간당 {}㎜↑ 실제", e15.repr(), eh.repr()),
            all(&[st(q15, e15), st(o1, eh)]),
            Some(gap(&[
                one("15분", q15, e15, "㎜")?,
                one("1시간", o1, eh, "㎜/h")?,
            ])),
        ),
    ];
    Some(vec![
        ("산사태", slide),
        ("하천", river),
        ("지하공간", under),
    ])
}
