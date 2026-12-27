//! 상황판단의 글 — 파이썬 판 ai.outlook · outlook_text · river_text · do_text · tide.text · river.fld_text 그대로.
//! 값의 모양이 파이썬 판이 예외를 낼 꼴(없는 칸 · 글 아닌 이름 · 범위 밖 차례)이면 None — 부르는 쪽이 넘긴다.

use chrono::{Duration, NaiveDateTime, Timelike};
use serde_json::{Value, json};

use super::num::Num;
use crate::{alertage::Age, forecast::Have, gridcalc, gridnum::round_n, py};

// ── 전망(outlook) ───────────────────────────────────────────────────

/// 파이썬 `str(t or "")` 로 읽을 발표 시각 — 글 · 거짓 값만(그 밖은 None = 넘김)
pub fn at_text(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Bool(false)) => Some(String::new()),
        Some(x) if Num::of(x).is_some_and(|n| !n.truthy()) => Some(String::new()),
        Some(Value::Array(a)) if a.is_empty() => Some(String::new()),
        Some(Value::Object(o)) if o.is_empty() => Some(String::new()),
        _ => None,
    }
}

/// 파이썬 `_fc_dt` — Some(None) 은 '시각을 모른다'(ValueError), None 은 넘김
fn fc_dt(t: &str, now: NaiveDateTime) -> Option<Option<NaiveDateTime>> {
    if t.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return None;
    }
    if t.contains(':') {
        let ch: Vec<char> = t.chars().collect();
        let hh: String = ch.iter().take(2).collect();
        let mm: String = ch.iter().skip(3).take(2).collect();
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(&hh) || !digits(&mm) {
            return None;
        }
        let (h, m): (u32, u32) = (hh.parse().ok()?, mm.parse().ok()?);
        let Some(d) = now.date().and_hms_opt(h, m, 0) else {
            return Some(None);
        };
        return Some(Some(if d > now { d - Duration::days(1) } else { d }));
    }
    if t.is_empty() {
        return Some(None);
    }
    let mut s: String = t.chars().take(12).collect();
    while s.chars().count() < 12 {
        s.push('0');
    }
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Some(None);
    }
    Some(gridcalc::fixed(&s))
}

fn weight(age: Option<f64>, backed: bool) -> f64 {
    match age {
        Some(a) if !backed => {
            let x = if a < 0.0 { 0.0 } else { a };
            let r = round_n(0.5f64.powf(x / 3.0), 2);
            if r > 0.5 { r } else { 0.5 }
        }
        _ => 1.0,
    }
}

/// 전망 한 토막
pub struct Part {
    name: String,
    at: Option<String>,
    age: Option<f64>,
    sev: f64,
    backed: bool,
    w: f64,
    src: &'static str,
}

pub struct Outlook {
    level: &'static str,
    score: Num,
    parts: Vec<Part>,
    /// 받지 못한 자료의 글(특보 · 단기예보 · 초단기) — 정상이면 비어 있다
    miss: Vec<String>,
    /// '큰 비 없음' 을 말할 수 있는(제때 받은) 자료 이름
    had: Vec<&'static str>,
}

/// 단기예보 한 날 — (max, tmfc)
pub type Short = Option<(Num, Value)>;

/// 파이썬 판 ai.outlook. alerts = (이름, 발표 시각 글), pending = (이름, tmfc 글) — 호우 · 태풍 예비특보만 넣어 준다.
/// `have` 는 예보를 얼마나 쥐고 있나 — '앞으로 N시간' 의 N 과, 못 받은 예보를 '큰 비 없음' 으로 읽지 않는 데 쓴다.
#[allow(clippy::too_many_arguments)]
pub fn outlook(
    alerts: &[(String, String)],
    pending: &[(String, String)],
    short: [&Short; 2],
    r3: Num,
    fc_sum: Num,
    fc_peak: Num,
    now: NaiveDateTime,
    age: &Age,
    have: &Have,
) -> Option<Outlook> {
    let seen = r3.add(fc_sum).f();
    let mut parts = Vec::new();
    let mut add =
        |src: &'static str, name: String, at: &str, sev: f64, backed: bool| -> Option<()> {
            let d = fc_dt(at, now)?;
            let age = d.map(|d| py::round1((now - d).num_seconds() as f64 / 3600.0));
            parts.push(Part {
                src,
                name,
                at: d.map(|d| d.format("%H:%M").to_string()),
                age,
                sev,
                backed,
                w: weight(age, backed),
            });
            Some(())
        };
    for (name, at) in alerts {
        let sev = match name.as_str() {
            "호우경보" | "태풍경보" => 1.0,
            "호우주의보" | "태풍주의보" => 0.7,
            _ => continue,
        };
        let need = match name.as_str() {
            "호우주의보" => Some(60.0),
            "호우경보" => Some(90.0),
            _ => None,
        };
        add(
            "특보",
            name.clone(),
            at,
            sev,
            need.is_none_or(|n: f64| seen >= 0.7 * n),
        )?;
    }
    for (name, at) in pending {
        add(
            "예비특보",
            format!("{name} 예비특보"),
            at,
            0.5,
            seen >= 42.0,
        )?;
    }
    for (i, (s, lab)) in short.iter().zip(["오늘", "내일"]).enumerate() {
        let Some((v, tmfc)) = s else { continue };
        if !v.ge(Num::I(30)) {
            continue;
        }
        let sev = if v.ge(Num::I(100)) {
            0.8
        } else if v.ge(Num::I(60)) {
            0.6
        } else {
            0.4
        };
        let at = at_text(Some(tmfc))?;
        add(
            "단기예보",
            format!("{lab} 최대 {}㎜", v.g()),
            &at,
            sev,
            i == 0 && seen >= 0.5 * v.f(),
        )?;
    }
    if fc_sum.ge(Num::I(30)) || fc_peak.ge(Num::I(20)) {
        let big = fc_sum.ge(Num::I(60)) || fc_peak.ge(Num::I(30));
        parts.push(Part {
            src: "초단기",
            name: format!("앞으로 {}시간 {}㎜", have.hours(), fc_sum.g()),
            at: None,
            age: None,
            sev: if big { 0.8 } else { 0.5 },
            backed: true,
            w: 1.0,
        });
    }
    // sort(key=-w*sev) — 안정 정렬
    parts.sort_by(|a, b| {
        (-a.w * a.sev)
            .partial_cmp(&(-b.w * b.sev))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let score = parts
        .first()
        .map_or(Num::I(0), |p| Num::F(round_n(p.w * p.sev, 2)));
    // 받지 못한 자료 — 걸린 것이 하나도 없을 때 '낮음' 이 아니라 '모름' 이다
    let (mut miss, mut had) = (Vec::new(), Vec::new());
    for (name, m) in [
        ("특보", age.miss()),
        ("단기예보", have.short_miss()),
        ("초단기", have.vsrt_miss()),
    ] {
        match m {
            Some(m) => miss.push(m),
            None => had.push(name),
        }
    }
    let level = if parts.is_empty() && !miss.is_empty() {
        "모름"
    } else if score.f() >= 0.7 {
        "높음"
    } else if score.f() >= 0.3 {
        "주의"
    } else {
        "낮음"
    };
    Some(Outlook {
        level,
        score,
        parts,
        miss,
        had,
    })
}

impl Outlook {
    pub fn json(&self) -> Value {
        let parts: Vec<Value> = self
            .parts
            .iter()
            .map(|p| {
                json!({"src": p.src, "name": p.name, "at": p.at, "age_h": p.age, "sev": p.sev,
                       "backed": p.backed, "w": p.w})
            })
            .collect();
        let mut out = json!({"level": self.level, "score": self.score.json(), "parts": parts});
        if !self.miss.is_empty() {
            out["miss"] = json!(self.miss);
            out["had"] = json!(self.had);
        }
        out
    }

    /// 파이썬 판 ai.outlook_text
    pub fn text(&self) -> String {
        let one = |x: &Part| -> String {
            let Some(at) = &x.at else {
                return x.name.clone();
            };
            let age = Num::F(x.age.unwrap_or(0.0)).g();
            let w = Num::F(x.w).g();
            let how = if x.backed {
                "실황 · 초단기가 뒷받침".to_owned()
            } else if x.name.starts_with("내일") {
                format!("{age}시간 전, 가중 {w}")
            } else {
                format!("{age}시간 전 · 실황 · 초단기가 아직 못 따라옴, 가중 {w}")
            };
            format!("{} {at} 발표({how})", x.name)
        };
        let parts: Vec<String> = self.parts.iter().take(3).map(one).collect();
        format!(
            "전망 {} — {}",
            self.level,
            outlook_tail(&parts, &self.miss, &self.had)
        )
    }
}

/// 전망 글의 뒤 — 걸린 것들, 없으면 '모두 큰 비 없음'. 받지 못한 자료가 있으면 그 자료까지 '없음' 이라 하지 않는다
pub fn outlook_tail(parts: &[String], miss: &[impl AsRef<str>], had: &[impl AsRef<str>]) -> String {
    let join = |xs: Vec<&str>| xs.join(" · ");
    let head = if !parts.is_empty() {
        parts.join(" · ")
    } else if miss.is_empty() {
        return "특보 · 단기예보 · 초단기 모두 큰 비 없음".to_owned();
    } else if had.is_empty() {
        String::new()
    } else {
        format!(
            "{} 큰 비 없음",
            join(had.iter().map(AsRef::as_ref).collect())
        )
    };
    let tail = join(miss.iter().map(AsRef::as_ref).collect());
    match (head.is_empty(), tail.is_empty()) {
        (_, true) => head,
        (true, false) => format!("{tail} — 확인 필요"),
        (false, false) => format!("{head} · {tail} — 확인 필요"),
    }
}

// ── 하천 · 홍수예보 ─────────────────────────────────────────────────

const RV_NAME: [&str; 5] = ["정상", "관심", "주의보", "경보", "심각"];

/// 파이썬 판 river._hm — 숫자만 모아 '18일 23:50'
fn river_hm(v: Option<&Value>) -> Option<String> {
    let t = at_text(v)?;
    if t.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return None;
    }
    let d: String = t.chars().filter(char::is_ascii_digit).collect();
    Some(if d.len() >= 12 {
        format!("{}일 {}:{}", &d[6..8], &d[8..10], &d[10..12])
    } else {
        String::new()
    })
}

/// 파이썬 판 river.fld_text
pub fn fld_text(s: &Value) -> Option<String> {
    let f = s.get("fc")?;
    let at = river_hm(f.get("at"))?;
    let eta = river_hm(f.get("eta"))?;
    let when: Vec<String> = [(at, " 발표"), (eta, " 도달 예상")]
        .into_iter()
        .filter(|(x, _)| !x.is_empty())
        .map(|(x, w)| format!("{x}{w}"))
        .collect();
    let (name, kind) = (s.get("name")?.as_str()?, f.get("kind")?.as_str()?);
    Some(
        format!("{name} {kind}")
            + &if when.is_empty() {
                String::new()
            } else {
                format!("({})", when.join(" · "))
            },
    )
}

/// 묵은 수위의 단계 — 기준을 넘었던 값은 '14:10 경보(4.20m)', 아니면 '모름(14:10 값 2.10m)'
pub fn late_stage(stage: usize, wl: Num, at: &str) -> String {
    match RV_NAME.get(stage).filter(|_| stage >= 1) {
        Some(n) => format!("{at} {n}({}m)", wl.f2()),
        None => format!("모름({at} 값 {}m)", wl.f2()),
    }
}

/// 파이썬 판 ai.river_text — rv 는 situation 의 river 값(JSON), fld 는 홍수예보 지점들
pub fn river_text(rv: &Value, fld: &[Value]) -> Option<String> {
    let tail = if fld.is_empty() {
        String::new()
    } else {
        " · 홍수예보 발령: ".to_owned()
            + &fld
                .iter()
                .map(fld_text)
                .collect::<Option<Vec<_>>>()?
                .join(", ")
    };
    if rv.is_null() {
        return Some(format!(
            "하천 수위(홍수통제소): 이 시군은 기준 수위가 있는 관측소 자료가 없다 — 따로 확인{tail}"
        ));
    }
    let stage = usize::try_from(rv["stage"].as_i64()?)
        .ok()
        .filter(|s| *s < RV_NAME.len())?;
    let wl = Num::of(&rv["wl"])?;
    // 묵은 값 — '정상' 이라 하지 않는다. 이미 기준을 넘었던 값은 잰 시각을 붙여 남긴다
    let late = rv.get("late").and_then(Value::as_str);
    let mut s = format!(
        "하천 수위(홍수통제소 원시값): {} {}",
        rv["name"].as_str()?,
        match late {
            None => format!("{}m {}", wl.f2(), RV_NAME[stage]),
            Some(at) => format!("{} — 그 뒤 수위를 받지 못함", late_stage(stage, wl, at)),
        }
    );
    let gap = Num::opt(rv.get("gap"))?.filter(|_| late.is_none());
    if let Some(g) = gap
        && stage < 4
    {
        s += &format!(" · {} 수위까지 {}m", RV_NAME[stage + 1], g.repr());
    }
    if let Some(d) = Num::opt(rv.get("d1h"))?.filter(|_| late.is_none())
        && d.truthy()
    {
        s += &format!(
            " · 1시간 {}{}m",
            if d.gt(Num::I(0)) { "+" } else { "" },
            d.repr()
        );
    }
    s += &format!(
        " (기준 수위 있는 {}곳 중 기준에 가장 가까운 곳)",
        rv["n"].as_i64()?
    );
    // 대표 말고도 값이 끊긴 관측소 — 물에 잠겨 끊긴 곳일 수 있다
    if let Some(gone) = rv.get("gone").and_then(Value::as_array) {
        let xs: Option<Vec<String>> = gone
            .iter()
            .take(3)
            .map(|x| {
                Some(format!(
                    "{}({} 뒤)",
                    x["name"].as_str()?,
                    x["late"].as_str()?
                ))
            })
            .collect();
        let more = gone.len().saturating_sub(3);
        s += &format!(
            " · 수위를 받지 못함: {}{}",
            xs?.join(", "),
            if more > 0 {
                format!(" 외 {more}곳")
            } else {
                String::new()
            }
        );
    }
    let mut dm = Vec::new();
    for d in rv["dams"].as_array()? {
        let out = Num::opt(d.get("out"))?;
        let rise = truthy(d.get("rise")?);
        if out.unwrap_or(Num::I(0)).ge(Num::I(1)) || rise {
            dm.push(d);
        }
    }
    if !dm.is_empty() {
        let mut xs = Vec::new();
        for d in dm.iter().take(4) {
            // round(d['out'], 1):g — out 이 None 이면 파이썬 판 TypeError
            let out = Num::of(d.get("out")?)?.round1();
            let up = truthy(d.get("up")?);
            xs.push(format!(
                "{} {}㎥/s{}{}{}",
                py_str(d.get("name")?)?,
                out.g(),
                if truthy(d.get("rise")?) { "▲" } else { "" },
                if up { "(위쪽)" } else { "" },
                d.get("late")
                    .and_then(Value::as_str)
                    .map_or(String::new(), |t| format!("({t} 값)"))
            ));
        }
        s += &format!(" · 댐·보 방류: {}", xs.join(", "));
    }
    Some(s + &tail)
}

/// 파이썬 참거짓(JSON 값)
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// f"{x}" 의 글 — 글 · 수 · None 만(묶음은 짐작하지 않는다)
pub fn py_str(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Null => Some("None".into()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.into()),
        x => Num::of(x).map(Num::repr),
    }
}

// ── 조위 ────────────────────────────────────────────────────────────

/// 파이썬 판 tide._hm — t[4:6] · t[6:8] 은 int(), 나머지는 그대로 잘라 낸다. ASCII 글만.
fn tide_hm(t: &Value) -> Option<String> {
    let t = t.as_str()?;
    if !t.is_ascii() {
        return None;
    }
    let sl = |a: usize, b: usize| &t[a.min(t.len())..b.min(t.len())];
    let int = |s: &str| -> Option<u64> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    Some(format!(
        "{}.{}. {}:{}",
        int(sl(4, 6))?,
        int(sl(6, 8))?,
        sl(8, 10),
        sl(10, 12)
    ))
}

/// names[stage] — 범위 안의 정수 차례만
fn name_at(names: &Value, stage: &Value) -> Option<String> {
    let names = names.as_array()?;
    let i = usize::try_from(stage.as_i64()?).ok()?;
    names.get(i)?.as_str().map(str::to_owned)
}

/// 파이썬 판 tide._spring_text
pub fn spring_text(spring: Option<&Value>) -> Option<Option<String>> {
    let s = match spring {
        None => return None,
        Some(s) if !truthy(s) => return Some(None),
        Some(s) => s,
    };
    if !truthy(s.get("now")?) {
        return Some(None);
    }
    let cut = |v: &Value| v.as_str().map(|x| x.chars().skip(5).collect::<String>());
    Some(Some(format!(
        "대조기(계산, 공식 날짜와 다를 수 있다): {} ~ {}",
        cut(s.get("from")?)?,
        cut(s.get("to")?)?
    )))
}

/// 파이썬 판 tide.of_sigun — 첫 줄(`sigun in r["sigun"]`). Some(None) 은 없음.
pub fn tide_of(st: &Value, sigun: &str) -> Option<Option<Value>> {
    for r in st.get("rows")?.as_array()? {
        let hit = match r.get("sigun")? {
            Value::Array(xs) => xs.iter().any(|x| x.as_str() == Some(sigun)),
            Value::String(s) => s.contains(sigun),
            _ => return None,
        };
        if hit {
            return Some(Some(r.clone()));
        }
    }
    Some(None)
}

/// 파이썬 판 tide.text(r, fc6h) — `fc` 는 (앞으로 몇 시간, 그 비). 초단기예보를 못 받았으면 None(비 이야기를 하지 않는다)
pub fn tide_text(
    r: &Value,
    fc: Option<(usize, Num)>,
    spring: Option<&Value>,
) -> Option<Option<String>> {
    tide_line(r, fc, Some(spring))
}

/// 파이썬 판 tide.text(r, fc6h=None|값, spring=참|거짓) — spring 이 None 이면 spring=False
pub fn tide_line(
    r: &Value,
    fc: Option<(usize, Num)>,
    spring: Option<Option<&Value>>,
) -> Option<Option<String>> {
    if !truthy(r) {
        return Some(None);
    }
    let lab = |h: &Value| -> Option<String> {
        match h.get("stage") {
            None | Some(Value::Null) => Some(String::new()),
            Some(st) => Some(format!(
                "({} {})",
                py_str(r.get("scale")?)?,
                name_at(r.get("names")?, st)?
            )),
        }
    };
    // 받기가 멈춘 값은 '지금' 이 아니다 — 잰 때를 적고 끝에 그 뒤를 모른다고 붙인다
    let old = r.get("stale").is_some_and(truthy);
    let mut out = format!(
        "조위({}): {} {}cm",
        py_str(r.get("name")?)?,
        if old {
            format!("{} 에", tide_hm(r.get("t")?)?)
        } else {
            "지금".into()
        },
        Num::of(r.get("v")?)?.g()
    );
    if let Some(d) = Num::opt(Some(r.get("diff")?))? {
        out += &format!("(예측보다 {})", d.plus_g());
    }
    let stage = r.get("stage")?;
    if !stage.is_null() {
        out += &format!(
            " · {} {}",
            py_str(r.get("scale")?)?,
            name_at(r.get("names")?, stage)?
        );
    }
    if old {
        out += "(그 뒤 받지 못함)";
    }
    let next = r.get("next")?;
    if truthy(next) {
        out += &format!(
            " · 다음 만조 {} {}cm{}",
            tide_hm(next.get("t")?)?,
            Num::of(next.get("h")?)?.g(),
            lab(next)?
        );
    }
    if let Some((n, mm)) = fc {
        out += &format!(" · 앞으로 {n}시간 비 {}㎜", mm.g());
    }
    let top = r.get("top")?;
    if truthy(top) && truthy(top.get("stage")?) {
        out += &format!(
            " · 7일 안 최고 {} {}cm{}",
            tide_hm(top.get("t")?)?,
            Num::of(top.get("h")?)?.g(),
            lab(top)?
        );
    }
    let wet = r.get("wet")?;
    if truthy(wet) {
        let xs: Option<Vec<&str>> = wet.as_array()?.iter().map(Value::as_str).collect();
        out += &format!(" · 7일 안 만조가 지반고를 넘는 시설: {}", xs?.join(", "));
    }
    if let Some(spring) = spring
        && let Some(sp) = spring_text(spring)?
    {
        out += &format!(" · {sp}");
    }
    Some(Some(out))
}

// ── 도 비상단계 ─────────────────────────────────────────────────────

/// 파이썬 판 ai.do_text
pub fn do_text(d: &Value) -> Option<String> {
    let stage = d.get("stage")?.as_str()?;
    let why = d.get("why")?.as_str()?;
    Some(if d.get("set")?.as_bool()? {
        format!(
            "도 비상단계: {stage} (수동 입력 · 특보 기준 {}: {why})",
            d.get("auto")?.as_str()?
        )
    } else {
        format!("도 비상단계: {stage} ({why})")
    })
}

/// 시각 `HH` 가 취약시간대(21~06시)인가
pub fn night(t: NaiveDateTime) -> bool {
    t.hour() >= 21 || t.hour() < 6
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 묵은 조위는 '지금' 이라 하지 않는다 — 제때 받은 날은 글이 그대로
    #[test]
    fn old_tide_is_not_now() {
        let r = |stale: bool| {
            json!({"name": "마산", "t": "202612261420", "v": 120, "diff": 3, "stage": 1, "names": ["안전", "관심"], "scale": "고조정보",
                   "next": null, "top": null, "wet": [], "stale": stale})
        };
        let line = |stale| tide_line(&r(stale), None, None).unwrap().unwrap();
        assert_eq!(
            line(false),
            "조위(마산): 지금 120cm(예측보다 +3) · 고조정보 관심"
        );
        assert_eq!(
            line(true),
            "조위(마산): 12.26. 14:20 에 120cm(예측보다 +3) · 고조정보 관심(그 뒤 받지 못함)"
        );
    }

    /// 못 받은 자료까지 '모두 큰 비 없음' 이라고 하지 않는다 — 다 받은 날은 글이 그대로
    #[test]
    fn outlook_says_unknown_when_forecast_is_missing() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        let now = t("2026-12-26 17:20");
        let ago = |m: i64| Age::new(Some(now - Duration::minutes(m)), now, 30);
        let fc = json!({"tmfc": "202612261700", "labels": ["18시", "19시", "20시", "21시", "22시", "23시"]});
        let have = |fc: &Value, short: &str| Have::of(fc, Some(short.to_owned()), now);
        let out = |age: &Age, have: &Have, sum: f64| {
            let (s, z) = (Num::F(sum), Num::I(0));
            outlook(&[], &[], [&None, &None], z, s, z, now, age, have).unwrap()
        };
        let ok = out(&ago(2), &have(&fc, "2026122614"), 0.0);
        assert_eq!(
            ok.text(),
            "전망 낮음 — 특보 · 단기예보 · 초단기 모두 큰 비 없음"
        );
        assert!(ok.json().get("miss").is_none());
        // 초단기 · 단기 모두 못 받음
        let none = json!({"tmfc": "202612251700", "labels": []});
        let x = out(&ago(2), &have(&none, "2026122402"), 0.0);
        assert_eq!(
            x.text(),
            "전망 모름 — 특보 큰 비 없음 · 단기예보를 받지 못함(마지막 발표 24일 2시) · 초단기예보를 받지 못함(마지막 발표 25일 17시) — 확인 필요"
        );
        // 특보만 못 받음
        let x = out(&ago(600), &have(&fc, "2026122614"), 0.0);
        assert!(
            x.text()
                .starts_with("전망 모름 — 단기예보 · 초단기 큰 비 없음 · 특보 조회 실패(")
        );
        // 예보가 세 시간 치만 남았으면 '앞으로 3시간'
        let three = json!({"tmfc": "202612261400", "labels": ["18시", "19시", "20시"]});
        let x = out(&ago(2), &have(&three, "2026122614"), 40.0);
        assert!(x.text().contains("앞으로 3시간 40㎜"), "{}", x.text());
    }
}
