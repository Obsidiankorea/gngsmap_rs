//! 상황판단의 글 — 파이썬 판 ai.outlook · outlook_text · river_text · do_text · tide.text · river.fld_text 그대로.
//! 값의 모양이 파이썬 판이 예외를 낼 꼴(없는 칸 · 글 아닌 이름 · 범위 밖 차례)이면 None — 부르는 쪽이 넘긴다.

use chrono::{Duration, NaiveDateTime, Timelike};
use serde_json::{Value, json};

use super::num::Num;
use crate::{gridcalc, gridnum::round_n, py};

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
}

/// 단기예보 한 날 — (max, tmfc)
pub type Short = Option<(Num, Value)>;

/// 파이썬 판 ai.outlook. alerts = (이름, 발표 시각 글), pending = (이름, tmfc 글) — 호우 · 태풍 예비특보만 넣어 준다.
pub fn outlook(
    alerts: &[(String, String)],
    pending: &[(String, String)],
    short: [&Short; 2],
    r3: Num,
    fc_sum: Num,
    fc_peak: Num,
    now: NaiveDateTime,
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
            name: format!("앞으로 6시간 {}㎜", fc_sum.g()),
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
    let level = if score.f() >= 0.7 {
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
        json!({"level": self.level, "score": self.score.json(), "parts": parts})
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
        let tail = if self.parts.is_empty() {
            " — 특보 · 단기예보 · 초단기 모두 큰 비 없음".to_owned()
        } else {
            format!(
                " — {}",
                self.parts
                    .iter()
                    .take(3)
                    .map(one)
                    .collect::<Vec<_>>()
                    .join(" · ")
            )
        };
        format!("전망 {}{tail}", self.level)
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
    let mut s = format!(
        "하천 수위(홍수통제소 원시값): {} {}m {}",
        rv["name"].as_str()?,
        wl.f2(),
        RV_NAME[stage]
    );
    let gap = Num::opt(rv.get("gap"))?;
    if let Some(g) = gap
        && stage < 4
    {
        s += &format!(" · {} 수위까지 {}m", RV_NAME[stage + 1], g.repr());
    }
    if let Some(d) = Num::opt(rv.get("d1h"))?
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
                "{} {}㎥/s{}{}",
                py_str(d.get("name")?)?,
                out.g(),
                if truthy(d.get("rise")?) { "▲" } else { "" },
                if up { "(위쪽)" } else { "" }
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

/// 파이썬 판 tide.text(r, fc6h)
pub fn tide_text(r: &Value, fc6h: Num, spring: Option<&Value>) -> Option<Option<String>> {
    tide_line(r, Some(fc6h), Some(spring))
}

/// 파이썬 판 tide.text(r, fc6h=None|값, spring=참|거짓) — spring 이 None 이면 spring=False
pub fn tide_line(
    r: &Value,
    fc6h: Option<Num>,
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
    let mut out = format!(
        "조위({}): 지금 {}cm",
        py_str(r.get("name")?)?,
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
    let next = r.get("next")?;
    if truthy(next) {
        out += &format!(
            " · 다음 만조 {} {}cm{}",
            tide_hm(next.get("t")?)?,
            Num::of(next.get("h")?)?.g(),
            lab(next)?
        );
    }
    if let Some(fc6h) = fc6h {
        out += &format!(" · 앞으로 6시간 비 {}㎜", fc6h.g());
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
