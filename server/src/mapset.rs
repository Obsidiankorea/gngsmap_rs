//! `PUT /api/settings/map` — 파이썬 판 gridview.put_setting(지도 판에서 고른 층 · 패널 · 재생목록 …).
//! 쓰기 스위치(GN_WRITE=1)가 켜졌을 때만 `edit.rs` 를 거쳐 불린다. DB 설정 `map` 하나만 쓴다.
//!
//! 파이썬 판 차례 그대로 고치고, 처음 걸린 오류가 400(`LookupError` · `ValueError` 글)이다. 같은 답을 장담 못 하면
//! `None` — 아무것도 쓰지 않고 파이썬 판으로 넘긴다:
//! - 저장된 `map` 줄이 없거나 못 읽는 JSON — 파이썬 판 `get_setting` 이 기본값 **객체 그 자체**(`SETTING_DEFAULT`)를 돌려주고
//!   put_setting 이 그것을 고친다. 도중에 400 이 나면 파이썬 판 프로세스의 기본값만 바뀐 채 남는다 — Rust 가 답하면 그 곁효과가 없다.
//! - dict 가 아닌 저장 값 · 파이썬 표기가 필요한 저장 값(소수 등).
//! - `int()` 가 TypeError(500)를 내거나 글을 ValueError 글로 내야 하는 값, 유니코드 숫자 · 공백 든 글(파이썬 `int` · `isdigit` 이 받는다).
//! - `str()` 이 파이썬 repr 을 써야 하는 값(소수 · 묶음 이름).

use std::sync::LazyLock;

use chrono::{NaiveDateTime, TimeDelta, Timelike};
use rusqlite::Connection;

use crate::{
    gridcalc,
    pyjson::{Dict, PyVal, get, head, loads, py_int, set, str_or_empty, strip},
    setting::{self, Stored},
};

/// 처리기가 낼 오류(상태, 글) 또는 저장할 값.
pub type Checked = Result<Dict, (u16, String)>;

const GRIDVIEW_JSON: &str = include_str!("../data/gridview.json");

/// gridview.SETTING_DEFAULT(키 차례 그대로) · LAYERS 의 id
static VIEW: LazyLock<(Dict, Vec<String>)> = LazyLock::new(|| {
    let Some(PyVal::Dict(top)) = loads(GRIDVIEW_JSON) else {
        return (Vec::new(), Vec::new());
    };
    let def = match get(&top, "setting_default") {
        Some(PyVal::Dict(d)) => d.clone(),
        _ => Vec::new(),
    };
    let ids = match get(&top, "layers") {
        Some(PyVal::List(l)) => l
            .iter()
            .filter_map(|x| match x {
                PyVal::Dict(d) => get(d, "id").and_then(PyVal::as_str).map(str::to_owned),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    (def, ids)
});

/// put_setting 의 참거짓 키
const BOOLS: [&str; 12] = [
    "x4",
    "tl_on",
    "sel_zoom",
    "acc_fc",
    "acc_h1",
    "acc_full",
    "aws_live",
    "acc_qpf",
    "acc_hdr_pin",
    "acc_tone",
    "al_pre",
    "gn_off", // 옛 화면이 보내면 받기만 한다 — 아무 데서도 쓰지 않는다(sites::gn_out)
];

enum Choice {
    Ints(&'static [i64]),
    /// `_TEXT` — int() 없이 값 그대로 견준다
    Texts(&'static [&'static str]),
}

/// gridview._CHOICES — dict 차례 그대로(오류는 이 차례로 처음 것)
const CHOICES: [(&str, Choice); 18] = [
    ("flow_step", Choice::Ints(&[10, 20, 30, 60])),
    ("flow_hours", Choice::Ints(&[1, 3, 6, 12])),
    ("play_ms", Choice::Ints(&[400, 600, 1200, 2000, 3000])),
    ("tl_stat", Choice::Texts(&["max", "mean"])),
    ("qpf_ms", Choice::Ints(&[250, 400, 600, 1000, 1500])),
    ("panel", Choice::Texts(&["cards", "timeline"])),
    ("acc_hours", Choice::Ints(&[6, 12, 24, 48])),
    (
        "acc_from",
        Choice::Texts(&["hours", "today", "yesterday", "date"]),
    ),
    ("acc_basis", Choice::Texts(&["aws", "grid"])),
    ("pal", Choice::Texts(&["blue", "kma", "rich"])),
    ("acc_per", Choice::Ints(&[0, 1, 2, 3])),
    ("acc_scale", Choice::Ints(&[0, 30, 60, 150, 300, 800])),
    (
        "sea_w",
        Choice::Texts(&["off", "fc", "now", "avg", "alert"]),
    ),
    ("sea_rot", Choice::Ints(&[0, 10, 15, 20, 30, 60])),
    ("sea_per", Choice::Ints(&[1, 2])),
    ("sea_grid", Choice::Texts(&["full", "dim", "off"])),
    // 바다 위젯 모양 — 글자만(마우스를 올리면 판) · 판(12-26, 파이썬 판에는 없던 값)
    ("sea_look", Choice::Texts(&["text", "box"])),
    // 쌓인 눈 목록 모양 — 1위 크게 · 눈 언덕(12-26)
    ("snow_look", Choice::Texts(&["big", "hill"])),
];

const SHOW_T: [&str; 11] = [
    "acc_h",
    "acc_from",
    "acc_day",
    "acc_today",
    "acc_yday",
    "h1",
    "m15",
    "flow",
    "vsrt",
    "shrt_today",
    "shrt_tomorrow",
];
const SHOW_SC: [i64; 6] = [0, 30, 60, 150, 300, 800];
const SHOW_MAX: usize = 30;
const SHOW_ITEMS: usize = 40;
const ACC_DATE_DAYS: i64 = 7;
const ACC_SPAN_MAX: i64 = 24 * (ACC_DATE_DAYS + 1);
const OVERLAYS: [&str; 22] = [
    "alerts",
    "stations",
    "stnval",
    "river",
    "slide",
    "reservoir",
    "flood",
    "tide",
    "temp",
    "district",
    "relief",
    "low",
    "water",
    "waterall",
    "waterlbl",
    "bldg",
    "roads",
    "roadlbl",
    "roadcol",
    "snow",
    "snowonly",
    "wind",
];

/// 파이썬 tuple repr — `(10, 20)` · `('a', 'b')`
fn tuple_ints(xs: &[i64]) -> String {
    format!(
        "({})",
        xs.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")
    )
}

fn tuple_texts(xs: &[&str]) -> String {
    format!(
        "({})",
        xs.iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

impl Choice {
    fn repr(&self) -> String {
        match self {
            Choice::Ints(x) => tuple_ints(x),
            Choice::Texts(x) => tuple_texts(x),
        }
    }
}

/// 한 단계의 결과 — Ok(값), Err(Some(오류)) = 400, Err(None) = 넘긴다.
type Step<T> = Result<T, Option<(u16, String)>>;

fn bad<T>(msg: impl Into<String>) -> Step<T> {
    Err(Some((400, msg.into())))
}

/// 파이썬 `int(x)` — 분명한 것만. TypeError · ValueError 글 · 애매함은 넘긴다.
fn int(v: &PyVal) -> Step<i64> {
    match py_int(v) {
        Ok(Some(n)) => Ok(n),
        _ => Err(None),
    }
}

/// gridview.split — 모르는 층이면 LookupError 글.
fn split(layer: &str) -> Step<()> {
    if let Some(rest) = layer.strip_prefix("vsrt") {
        let n = rest.trim_start_matches(['+', ' ']);
        let n = if n.is_empty() { "1" } else { n };
        // 유니코드 숫자는 isdigit 은 참인데 int() 가 다르게 읽을 수 있다
        if !n.is_ascii() {
            return Err(None);
        }
        let ok = n.bytes().all(|b| b.is_ascii_digit()) && {
            let v = n.trim_start_matches('0');
            v.len() == 1 && (b'1'..=b'6').contains(&v.as_bytes()[0])
        };
        if !ok {
            return bad(format!("초단기는 +1~+6 이다: {layer}"));
        }
        return Ok(());
    }
    if VIEW.1.iter().any(|x| x == layer) {
        Ok(())
    } else {
        bad(format!("모르는 층: {layer}"))
    }
}

/// gridview.valid_date — 유니코드 숫자(파이썬 strptime 이 읽을 수 있다)는 넘긴다.
fn valid_date(v: Option<&PyVal>) -> Step<bool> {
    match v {
        Some(PyVal::Str(s)) => gridcalc::valid_date(s).map_err(|_| None),
        _ => Ok(false),
    }
}

/// `int(it[k])` 가 있으면 범위 검사 — 없거나 None 이면 None.
fn ranged(it: &Dict, k: &str, lo: i64, hi: i64) -> Step<Option<i64>> {
    match get(it, k) {
        None | Some(PyVal::Null) => Ok(None),
        Some(v) => {
            let n = int(v)?;
            if !(lo..=hi).contains(&n) {
                return bad(format!("{k} 는 {lo}~{hi}"));
            }
            Ok(Some(n))
        }
    }
}

/// gridview._clean_shows
fn clean_shows(lst: &PyVal) -> Step<PyVal> {
    let PyVal::List(lst) = lst else {
        return bad(format!("shows 는 목록({SHOW_MAX}개까지)"));
    };
    if lst.len() > SHOW_MAX {
        return bad(format!("shows 는 목록({SHOW_MAX}개까지)"));
    }
    let mut out: Dict = Vec::new();
    for sh in lst {
        let (name, items) = match sh {
            PyVal::Dict(d) => {
                let name = str_or_empty(get(d, "name")).ok_or(None)?;
                (head(strip(&name), 30).to_owned(), get(d, "items"))
            }
            _ => (String::new(), None),
        };
        let items = match items {
            Some(PyVal::List(l)) if !name.is_empty() && (1..=SHOW_ITEMS).contains(&l.len()) => l,
            _ => return bad(format!("재생목록은 이름과 화면 1~{SHOW_ITEMS}개")),
        };
        let mut clean = Vec::new();
        for it in items {
            let (it, t) = match it {
                PyVal::Dict(d) => match get(d, "t") {
                    Some(PyVal::Str(t)) if SHOW_T.contains(&t.as_str()) => (d, t.clone()),
                    _ => return bad(format!("화면 종류는 {} 중 하나", tuple_texts(&SHOW_T))),
                },
                _ => return bad(format!("화면 종류는 {} 중 하나", tuple_texts(&SHOW_T))),
            };
            let sec = match get(it, "sec") {
                None => 30,
                Some(v) => int(v)?,
            };
            if !(3..=900).contains(&sec) {
                return bad("화면 하나는 3~900초");
            }
            let mut x: Dict = vec![("t".into(), PyVal::Str(t)), ("sec".into(), PyVal::Int(sec))];
            if let Some(PyVal::Str(b)) = get(it, "b")
                && (b == "grid" || b == "aws")
            {
                set(&mut x, "b", PyVal::Str(b.clone()));
            }
            for (k, lo, hi) in [
                ("h", 1, ACC_SPAN_MAX),
                ("n", 0, 23),
                ("d", 0, ACC_DATE_DAYS),
            ] {
                if let Some(v) = ranged(it, k, lo, hi)? {
                    set(&mut x, k, PyVal::Int(v));
                }
            }
            if let Some(sc) = get(it, "sc").filter(|v| v.truthy()) {
                let sc = int(sc)?;
                if !SHOW_SC.contains(&sc) {
                    return bad(format!("범례는 {} 중 하나", tuple_ints(&SHOW_SC)));
                }
                set(&mut x, "sc", PyVal::Int(sc));
            }
            clean.push(PyVal::Dict(x));
        }
        set(
            &mut out,
            &name,
            PyVal::Dict(vec![
                ("name".into(), PyVal::Str(name.clone())),
                ("items".into(), PyVal::List(clean)),
            ]),
        );
    }
    Ok(PyVal::List(out.into_iter().map(|(_, v)| v).collect()))
}

/// aws_off — [{id, name, sigun, org}], 같은 id 는 처음 자리 · 마지막 값.
fn clean_off(lst: &PyVal) -> Step<PyVal> {
    let PyVal::List(lst) = lst else {
        return bad("aws_off 는 목록(300곳까지)");
    };
    if lst.len() > 300 {
        return bad("aws_off 는 목록(300곳까지)");
    }
    let mut out: Dict = Vec::new();
    for x in lst {
        let (x, id) = match x {
            PyVal::Dict(d) => match get(d, "id") {
                Some(PyVal::Str(id)) if (1..=80).contains(&id.chars().count()) => (d, id.clone()),
                _ => return bad("aws_off 줄은 {id, name, sigun, org}"),
            },
            _ => return bad("aws_off 줄은 {id, name, sigun, org}"),
        };
        let name = str_or_empty(get(x, "name")).ok_or(None)?;
        let sigun = str_or_empty(get(x, "sigun")).ok_or(None)?;
        let org = if get(x, "org").and_then(PyVal::as_str) == Some("gn") {
            "gn"
        } else {
            "kma"
        };
        set(
            &mut out,
            &id.clone(),
            PyVal::Dict(vec![
                ("id".into(), PyVal::Str(id)),
                ("name".into(), PyVal::Str(head(&name, 40).to_owned())),
                ("sigun".into(), PyVal::Str(head(&sigun, 10).to_owned())),
                ("org".into(), PyVal::Str(org.into())),
            ]),
        );
    }
    Ok(PyVal::List(out.into_iter().map(|(_, v)| v).collect()))
}

/// put_setting 의 고치기 — `cur` 를 본문대로 고친다(쓰기 전).
fn apply(cur: &mut Dict, body: &Dict, now: NaiveDateTime) -> Step<()> {
    if let Some(v) = get(body, "layer") {
        let layer = match v {
            PyVal::Str(s) => s.clone(),
            PyVal::Null | PyVal::Bool(_) | PyVal::Int(_) => v.py_str().ok_or(None)?,
            // str(소수 · 묶음) — 파이썬 repr
            _ => return Err(None),
        };
        split(&layer)?;
        set(cur, "layer", PyVal::Str(layer));
    }
    for k in BOOLS {
        if let Some(v) = get(body, k) {
            set(cur, k, PyVal::Bool(v.truthy()));
        }
    }
    if let Some(v) = get(body, "vsrt_n") {
        let n = int(v)?;
        if !(1..=6).contains(&n) {
            return bad("vsrt_n 은 1~6");
        }
        set(cur, "vsrt_n", PyVal::Int(n));
    }
    for (k, ok) in &CHOICES {
        let Some(v) = get(body, k) else { continue };
        let got = match ok {
            Choice::Ints(xs) => {
                let n = int(v)?;
                xs.contains(&n).then_some(PyVal::Int(n))
            }
            Choice::Texts(xs) => match v {
                PyVal::Str(s) if xs.contains(&s.as_str()) => Some(v.clone()),
                _ => None,
            },
        };
        match got {
            Some(x) => set(cur, k, x),
            None => return bad(format!("{k} 는 {} 중 하나", ok.repr())),
        }
    }
    if let Some(v) = get(body, "acc_date") {
        // str(body["acc_date"] or "") — 글 · 정수만 날짜일 수 있다(그 밖의 str() 에는 숫자 아닌 글자가 든다)
        let d = match v {
            PyVal::Str(s) => s.clone(),
            PyVal::Int(i) if *i != 0 => i.to_string(),
            _ => String::new(),
        };
        if !valid_date(Some(&PyVal::Str(d.clone())))? {
            return bad("acc_date 는 YYYYMMDD 또는 YYYYMMDDHH(그 시각부터)");
        }
        let today = now
            .date()
            .and_hms_opt(0, 0, 0)
            .unwrap_or(now.with_nanosecond(0).unwrap_or(now));
        let start = gridcalc::fixed(&d).ok_or(None)?;
        if !(today - TimeDelta::days(ACC_DATE_DAYS) <= start && start <= now) {
            return bad(format!(
                "acc_date 는 오늘부터 {ACC_DATE_DAYS}일 앞 0시 ~ 지금 사이"
            ));
        }
        set(cur, "acc_date", PyVal::Str(d));
    }
    if get(cur, "acc_from").and_then(PyVal::as_str) == Some("date")
        && !valid_date(get(cur, "acc_date"))?
    {
        return bad("날짜 지정 누적에는 acc_date 가 있어야 한다");
    }
    if let Some(v) = get(body, "aws_off") {
        let x = clean_off(v)?;
        set(cur, "aws_off", x);
    }
    if let Some(v) = get(body, "shows") {
        let x = clean_shows(v)?;
        set(cur, "shows", x);
    }
    if let Some(v) = get(body, "overlays") {
        let ok = match v {
            PyVal::List(l) => l
                .iter()
                .all(|x| x.as_str().is_some_and(|s| OVERLAYS.contains(&s))),
            _ => false,
        };
        if !ok {
            return bad(format!(
                "overlays 는 {} 의 부분 목록",
                tuple_texts(&OVERLAYS)
            ));
        }
        let mut seen: Vec<PyVal> = Vec::new();
        if let PyVal::List(l) = v {
            for x in l {
                if !seen.contains(x) {
                    seen.push(x.clone());
                }
            }
        }
        set(cur, "overlays", PyVal::List(seen));
    }
    Ok(())
}

/// put_setting 전부(쓰기는 부르는 쪽). None = 파이썬 판으로 넘긴다.
pub fn put(con: &Connection, body: &Dict, now: NaiveDateTime) -> rusqlite::Result<Option<Checked>> {
    // cur = get_setting("map", SETTING_DEFAULT) — 저장된 dict 일 때만(위 머리말)
    let stored = match setting::raw(con, "map")? {
        Some(Stored::Text(s)) => match loads(&s) {
            Some(PyVal::Dict(d)) => d,
            _ => return Ok(None),
        },
        // 저장된 줄이 아직 없다(처음 쓰는 DB) — 파이썬 판 없이는 기본값(VIEW.0)에서 시작해 그 줄을 만든다.
        // 못 넘기는 요청이 '이 요청은 Rust 판이 답하지 못했다'(실시간 · 층 고르기 단추가 안 눌림)로 끝나던 것
        Some(Stored::Missing) if crate::nopy::on() => Dict::new(),
        _ => return Ok(None),
    };
    if VIEW.0.is_empty() || VIEW.1.is_empty() {
        return Ok(None);
    }
    let mut cur = VIEW.0.clone();
    for (k, v) in stored {
        set(&mut cur, &k, v);
    }
    Ok(match apply(&mut cur, body, now) {
        Ok(()) => crate::pyjson::dumps(&PyVal::Dict(cur.clone())).map(|_| Ok(cur)),
        Err(Some(e)) => Some(Err(e)),
        Err(None) => None,
    })
}

#[cfg(test)]
mod tests;
