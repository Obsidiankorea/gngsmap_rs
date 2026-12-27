//! 조위 — 파이썬 판 app/tide.py(수집 · 계산 · `status()`)와 `GET /api/tide` · `POST /api/refresh/tide`.
//!
//! **기본은 꺼짐.** `GN_TIDE=1`(정확히 이 글)일 때만 켜진다. 꺼져 있으면 이 파일의 어떤 코드도 돌지 않는다 —
//! `/api/tide` 는 경로 표에 붙지 않아 파이썬 판으로 그대로 넘어가고, 바깥 요청 0 · 상태 쓰기 0(`tests`).
//!
//! 파이썬 판은 결과를 **프로세스 메모리**(`_LIVE` · `_PRED`)에만 둔다. 그래서 Rust 판도 자기 메모리에 자기가 모은다 —
//! 켜면 국립해양조사원(공공데이터포털) 호출이 두 판에서 따로 나간다(PORTING.md '조위').
//! 파일 · DB 에는 아무것도 쓰지 않는다(파이썬 판 run_one 의 collect_log 는 tide 가 예외를 내지 않아 생기지 않는다).
//!
//! 켤 때 필요한 것(기본값 없음 — 키 파일은 읽지 않는다):
//! - `GN_TIDE_URL` — 조위 API 주소. **loopback 만**(`http://127.0.0.1:포트/경로`). 진짜 주소는 `GN_TIDE_LIVE=1` 이고
//!   글자 그대로 [`LIVE_URL`] 일 때만(collect/guard.rs 의 `GN_COLLECT_LIVE` 와 같은 규칙).
//! - `GN_TIDE_KEY` — 공공데이터포털 키(파이썬 판 DATA_GO_KR_KEY). 로그 · 응답 · 오류 글에 내지 않는다(`mask`).
//! - `GN_STATE` — 받는 곳(origin) · 수집 주기(intervals · api_saver) 설정을 **읽기만** 한다.
//! - (시험용) `GN_TIDE_EVERY` — 초. 없으면 파이썬 판처럼 DB 의 주기, `0` 이면 스스로 돌지 않는다(수동 조회만 — 파이썬 판 `--no-collect`).

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context, bail};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{Local, NaiveDate, NaiveDateTime, TimeDelta, Timelike};
use reqwest::Url;
use std::net::SocketAddr;

use crate::{
    AppState,
    cpyjson::{Val, obj},
    db::Db,
    outbound::loopback_url,
    ported, proxy,
    py::{self, round1},
    pyjson::head,
    reports::loads_bytes,
    setting,
};

/// 진짜 조위 API — 파이썬 판 tide.URL. `GN_TIDE_LIVE=1` 일 때 이 글자 그대로만 받는다.
pub const LIVE_URL: &str =
    "https://apis.data.go.kr/1192136/surveyTideLevel/GetSurveyTideLevelApiService";
/// 해양조사원 화면과 같은 단계 이름
const HI: [&str; 5] = ["안전", "관심", "주의", "경계", "위험"];
/// 대조기는 통영 예측으로 센다
const SPRING_REF: &str = "DT_0014";
const STALE_MIN: i64 = 90;
/// 지난 만조를 '다음 만조' 로 두는 동안(분) — 평소에는 10분마다 다시 받아 그 전에 새 만조로 바뀐다
const GONE_MIN: i64 = 30;
const PLOT_BACK: i64 = 6;
const PLOT_FWD: i64 = 18;
/// 파이썬 판 config.INTERVALS["tide"]
const DEFAULT_EVERY: u64 = 600;

struct Station {
    code: &'static str,
    name: &'static str,
    sigun: &'static [&'static str],
    cuts: &'static [i64],
    facil: &'static [(&'static str, i64)],
    /// gridproj.hr_xy(lon, lat) — 파이썬 판으로 잰 값(lon · lat 는 고정이라 셈하지 않는다)
    xy: (f64, f64),
}

/// 파이썬 판 tide.STATIONS
const STATIONS: [Station; 6] = [
    Station {
        code: "DT_0062",
        name: "마산",
        sigun: &["창원"],
        cuts: &[162, 182, 228, 280],
        facil: &[
            ("진해 용원 의창수협", 182),
            ("진해 용원 안골부두", 252),
            ("마산합포구 한진수산 부근", 280),
            ("진해 용원 남양포구", 291),
            ("마산합포구 서항부두", 304),
        ],
        xy: (1340.364457783085, 939.4093567273896),
    },
    Station {
        code: "DT_0029",
        name: "거제도",
        sigun: &["거제"],
        cuts: &[221, 241, 265, 290],
        facil: &[
            ("지세포항 소형선 부두", 264),
            ("구조라 유람선 선착장", 291),
            ("예구 선착장", 291),
            ("와현 유람선 선착장", 312),
        ],
        xy: (1365.204254709116, 853.8884300455209),
    },
    Station {
        code: "DT_0014",
        name: "통영",
        sigun: &["통영", "고성", "사천"],
        cuts: &[280, 300, 322, 345],
        facil: &[
            ("동호동 수협 소형선 부두", 301),
            ("강구안 소형선 부두", 306),
            ("기선권현망수협 소형선 부두", 327),
            ("여객선터미널", 347),
        ],
        xy: (1317.5087535249347, 858.1135638415925),
    },
    Station {
        code: "DT_0016",
        name: "여수",
        sigun: &["하동", "남해"],
        cuts: &[362, 382, 411, 440],
        facil: &[
            ("해양공원 산책로", 383),
            ("오동도방파제", 429),
            ("연안 여객선터미널", 446),
            ("해양엑스포공원", 477),
        ],
        xy: (1197.672141352989, 837.4052523295712),
    },
    Station {
        code: "DT_0056",
        name: "부산항신항",
        sigun: &["창원"],
        cuts: &[],
        facil: &[],
        xy: (1378.4863089595824, 914.5404498038273),
    },
    Station {
        code: "DT_0061",
        name: "삼천포",
        sigun: &[],
        cuts: &[],
        facil: &[],
        xy: (1251.3927352733037, 877.266839061331),
    },
];

// ── 높이 값 ──────────────────────────────────────────────────────────

/// 높이(cm) — 응답의 정수 · 실수를 그대로 둔다(파이썬 판 JSON 에 `123` · `123.0` 이 다르게 나간다).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Num {
    I(i64),
    F(f64),
}

impl Num {
    /// null → Some(None), 숫자 → Some(Some), 그 밖(글 · 참거짓 · 묶음 · 2^53 넘는 정수) → None.
    fn of(v: &Val) -> Option<Option<Num>> {
        match v {
            Val::Null => Some(None),
            Val::Int(s) => s
                .parse::<i64>()
                .ok()
                .filter(|n| n.unsigned_abs() <= 1 << 53)
                .map(|n| Some(Num::I(n))),
            Val::Float(f) => Some(Some(Num::F(*f))),
            _ => None,
        }
    }

    fn f(self) -> f64 {
        match self {
            // 2^53 안이라 정확하다
            Num::I(n) => n as f64,
            Num::F(f) => f,
        }
    }

    fn val(self) -> Val {
        match self {
            Num::I(n) => Val::Int(n.to_string()),
            Num::F(f) => Val::Float(f),
        }
    }

    /// 파이썬 `round(v - p, 1)` — 정수끼리면 정수.
    fn diff(self, p: Num) -> Val {
        match (self, p) {
            (Num::I(a), Num::I(b)) => Val::Int((a - b).to_string()),
            _ => Val::Float(round1(self.f() - p.f())),
        }
    }
}

fn opt(n: Option<Num>) -> Val {
    n.map_or(Val::Null, Num::val)
}

/// 응답 한 줄 — (ymdhm, 실측, 예측)
type Pt = (String, Option<Num>, Option<Num>);

/// 숫자가 아닌 높이 — 파이썬 판은 그 값을 셈하는 자리에서 TypeError 를 내거나(글자 · 묶음) 그냥 둔다(참거짓 · 셈 안 하는 자리).
/// 실제 API 는 숫자만 준다 — Rust 판은 그 줄을 오류로 본다(PORTING.md '조위 — 알고 두는 차이').
fn nonnum(v: &Val) -> String {
    format!("숫자가 아닌 높이 {} — Rust 판은 셈하지 않는다", v.py_repr())
}

// ── 응답 읽기(tide.parse) ───────────────────────────────────────────

fn no_get(v: &Val) -> String {
    format!("'{}' object has no attribute 'get'", v.type_name())
}

/// `d.get(k) or {}` 다음 `.get` — 거짓이면 빈 dict, 참인 dict 아닌 값이면 AttributeError.
fn get_or_empty<'a>(d: Option<&'a Val>, k: &str) -> Result<Option<&'a Val>, String> {
    match d {
        None => Ok(None),
        Some(v @ Val::Obj(_)) => Ok(v.get(k).filter(|x| x.truthy())),
        Some(v) => Err(no_get(v)),
    }
}

/// 파이썬 판 tide.parse — 응답 → [(ymdhm, 실측, 예측)]. 오류 코드면 Err(파이썬 판이 올리는 예외의 str).
fn parse(j: &Val) -> Result<Vec<(String, Val, Val)>, String> {
    let Val::Obj(_) = j else {
        return Err(no_get(j));
    };
    let h = j.get("header").filter(|v| v.truthy());
    if let Some(h) = h
        && !matches!(h, Val::Obj(_))
    {
        return Err(no_get(h));
    }
    let field = |k: &str| h.and_then(|h| h.get(k)).cloned().unwrap_or(Val::Null);
    let code = field("resultCode");
    if !matches!(code.py_str().as_str(), "00" | "0") {
        return Err(format!(
            "조위 API {}: {}",
            code.py_str(),
            field("resultMsg").py_str()
        ));
    }
    let body = j.get("body").filter(|v| v.truthy());
    let items = get_or_empty(body, "items")?;
    let item = get_or_empty(items, "item")?;
    let list: Vec<Val> = match item {
        None => Vec::new(),
        Some(Val::List(l)) => l.clone(),
        // dict · 글을 돌면 글(열쇠 · 글자)이 나온다 — 그 글에 ["obsrvnDt"]
        Some(Val::Obj(_) | Val::Str(_)) => {
            return Err("string indices must be integers, not 'str'".into());
        }
        Some(v) => return Err(format!("'{}' object is not iterable", v.type_name())),
    };
    let mut out = Vec::new();
    for x in &list {
        let dt = match x {
            Val::Obj(_) => match x.get("obsrvnDt") {
                None => return Err("'obsrvnDt'".into()),
                Some(Val::Str(s)) => s.clone(),
                Some(v) => {
                    return Err(format!(
                        "'{}' object has no attribute 'replace'",
                        v.type_name()
                    ));
                }
            },
            Val::List(_) => return Err("list indices must be integers or slices, not str".into()),
            Val::Str(_) => return Err("string indices must be integers, not 'str'".into()),
            v => return Err(format!("'{}' object is not subscriptable", v.type_name())),
        };
        let t: String = dt.replace(['-', ':', ' '], "");
        out.push((
            head(&t, 12).to_owned(),
            x.get("bscTdlvHgt").cloned().unwrap_or(Val::Null),
            x.get("tdlvHgt").cloned().unwrap_or(Val::Null),
        ));
    }
    Ok(out)
}

/// 셈할 수 있게 — 숫자 아닌 높이는 Err.
fn nums(rows: Vec<(String, Val, Val)>) -> Result<Vec<Pt>, String> {
    rows.into_iter()
        .map(|(t, o, p)| {
            let o2 = Num::of(&o).ok_or_else(|| nonnum(&o))?;
            let p2 = Num::of(&p).ok_or_else(|| nonnum(&p))?;
            Ok((t, o2, p2))
        })
        .collect()
}

// ── 셈(tide.stage · highs · spring · build) ─────────────────────────

fn stage(st: &Station, v: Option<Num>) -> Option<i64> {
    let v = v?;
    if st.cuts.is_empty() {
        return None;
    }
    Some(st.cuts.iter().filter(|c| v.f() >= **c as f64).count() as i64)
}

/// 예측 곡선의 만조 — 앞뒤보다 높은 점.
fn highs(pts: &[(String, Option<Num>)]) -> Vec<(String, Num)> {
    let mut out = Vec::new();
    for i in 1..pts.len().saturating_sub(1) {
        if let (Some(a), Some(b), Some(c)) = (pts[i - 1].1, pts[i].1, pts[i + 1].1)
            && a.f() <= b.f()
            && b.f() > c.f()
        {
            out.push((pts[i].0.clone(), b));
        }
    }
    out
}

/// 대조기(계산) — 일 최고 만조가 앞뒤 닷새 안에서 가장 높은 날의 앞뒤 이틀.
fn spring(days: &[(NaiveDate, Num)], today: NaiveDate) -> Val {
    let v: Vec<f64> = days.iter().map(|d| d.1.f()).collect();
    let mut spans: Vec<(NaiveDate, NaiveDate)> = Vec::new();
    for i in 5..days.len().saturating_sub(5) {
        let top = v[i - 5..=i + 5]
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        if v[i] != top {
            continue;
        }
        let p = days[i].0;
        let (a, b) = (p - TimeDelta::days(2), p + TimeDelta::days(2));
        match spans.last_mut() {
            Some(last) if a <= last.1 => last.1 = b,
            _ => spans.push((a, b)),
        }
    }
    spans
        .into_iter()
        .find(|(_, b)| *b >= today)
        .map_or(Val::Null, |(a, b)| {
            obj([
                ("now", Val::Bool(a <= today)),
                ("from", Val::Str(a.format("%Y-%m-%d").to_string())),
                ("to", Val::Str(b.format("%Y-%m-%d").to_string())),
            ])
        })
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y%m%d%H%M").to_string()
}

fn strs(xs: &[&str]) -> Val {
    Val::List(xs.iter().map(|s| Val::Str((*s).to_owned())).collect())
}

fn ints(xs: &[i64]) -> Val {
    Val::List(xs.iter().map(|n| Val::Int(n.to_string())).collect())
}

/// 파이썬 판 tide.build — 지점 하나. 관측이 없으면 Ok(None), 파이썬 판이 예외를 낼 자리면 Err(그 글).
fn build(
    st: &Station,
    today: &[Pt],
    pred: &[(String, Option<Num>)],
    now: NaiveDateTime,
) -> Result<Option<Val>, String> {
    let Some((t, v, p)) = today.iter().rev().find(|r| r.1.is_some()).cloned() else {
        return Ok(None);
    };
    let v = v.unwrap_or(Num::I(0));
    let now_s = stamp(now);
    // sorted({**dict(pred), **{a: c for a, _, c in today_rows if c is not None}}.items())
    let mut all: std::collections::BTreeMap<String, Option<Num>> = Default::default();
    for (a, c) in pred {
        all.insert(a.clone(), *c);
    }
    for (a, _, c) in today {
        if c.is_some() {
            all.insert(a.clone(), *c);
        }
    }
    let all_p: Vec<(String, Option<Num>)> = all.into_iter().collect();
    let hi: Vec<(String, Num)> = highs(&all_p).into_iter().filter(|h| h.0 > now_s).collect();
    let week = stamp(now + TimeDelta::days(7));
    let next = hi.first().cloned();
    let mut top: Option<(String, Num)> = None;
    for h in hi.iter().filter(|h| h.0 <= week) {
        if top.as_ref().is_none_or(|m| h.1.f() > m.1.f()) {
            top = Some(h.clone());
        }
    }
    let mut o_by: std::collections::HashMap<&str, Num> = Default::default();
    for (a, b, _) in today {
        if let Some(b) = b {
            o_by.insert(a, *b);
        }
    }
    let a0 = stamp(now - TimeDelta::hours(PLOT_BACK));
    let a1 = stamp(now + TimeDelta::hours(PLOT_FWD));
    let mark = |h: &Option<(String, Num)>| match h {
        None => Val::Null,
        Some((t, n)) => obj([
            ("t", Val::Str(t.clone())),
            ("h", n.val()),
            (
                "stage",
                stage(st, Some(*n)).map_or(Val::Null, |s| Val::Int(s.to_string())),
            ),
        ]),
    };
    let facil = Val::List(
        st.facil
            .iter()
            .map(|(n, h)| {
                obj([
                    ("name", Val::Str((*n).into())),
                    ("h", Val::Int(h.to_string())),
                ])
            })
            .collect(),
    );
    let wet: Vec<&str> = st
        .facil
        .iter()
        .filter(|(_, h)| top.as_ref().is_some_and(|t| (*h as f64) <= t.1.f()))
        .map(|(n, _)| *n)
        .collect();
    let series: Vec<Val> = all_p
        .iter()
        .filter(|(a, _)| a0 <= *a && *a <= a1 && matches!(py::slice(a, 10, 12), "00" | "30"))
        .map(|(a, b)| {
            Val::List(vec![
                Val::Str(a.clone()),
                opt(o_by.get(a.as_str()).copied()),
                opt(*b),
            ])
        })
        .collect();
    let obs_at = strptime(&t)?;
    let stale = now - obs_at > TimeDelta::seconds(STALE_MIN * 60);
    let opt_int = |s: Option<i64>| s.map_or(Val::Null, |s| Val::Int(s.to_string()));
    Ok(Some(obj([
        ("code", Val::Str(st.code.into())),
        ("name", Val::Str(st.name.into())),
        ("sigun", strs(st.sigun)),
        ("x", Val::Float(st.xy.0)),
        ("y", Val::Float(st.xy.1)),
        ("t", Val::Str(t.clone())),
        ("v", v.val()),
        ("pred", opt(p)),
        ("diff", p.map_or(Val::Null, |p| v.diff(p))),
        ("stage", opt_int(stage(st, Some(v)))),
        ("cuts", ints(st.cuts)),
        ("names", strs(&HI)),
        ("col", ints(&[0, 1, 2, 3, 4])),
        (
            "scale",
            if st.cuts.is_empty() {
                Val::Null
            } else {
                Val::Str("고조정보".into())
            },
        ),
        ("next", mark(&next)),
        ("top", mark(&top)),
        ("facil", facil),
        ("wet", strs(&wet)),
        ("series", Val::List(series)),
        ("stale", Val::Bool(stale)),
    ])))
}

/// 내줄 때 '오래된 값' 과 지난 만조를 다시 정한다(river.rs `aged` 와 같은 까닭) — 받을 때 정한 것만 두면
/// 받기가 멈춘 뒤에도 '지금 120cm' · 이미 지난 '다음 만조' 로 나갔다
fn aged(r: &Val, now: NaiveDateTime) -> Val {
    let mut r = r.clone();
    let over = |v: Option<&Val>, min: i64| match v {
        Some(Val::Str(t)) => strptime(t).is_ok_and(|t| now - t > TimeDelta::minutes(min)),
        _ => false,
    };
    let late = over(r.get("t"), STALE_MIN);
    let gone = |k: &str| over(r.get(k).and_then(|h| h.get("t")), GONE_MIN);
    let (next, top) = (gone("next"), gone("top"));
    if let Val::Obj(o) = &mut r {
        for (k, v) in o.iter_mut() {
            match k.as_str() {
                "stale" if late => *v = Val::Bool(true),
                "next" if next => *v = Val::Null,
                "top" if top => *v = Val::Null,
                "wet" if top => *v = Val::List(Vec::new()),
                _ => {}
            }
        }
    }
    r
}

/// 글자 한 칸 — (아래, 위) 범위
type Cls = (char, char);
const DIG: Cls = ('0', '9');

/// `_strptime` 이 `%Y%m%d%H%M` 으로 만드는 정규식(re.ASCII) — 칸마다 갈래를 이 차례로 시도한다.
const GROUPS: [&[&[Cls]]; 5] = [
    // %Y  \d\d\d\d
    &[&[DIG, DIG, DIG, DIG]],
    // %m  1[0-2]|0[1-9]|[1-9]
    &[
        &[('1', '1'), ('0', '2')],
        &[('0', '0'), ('1', '9')],
        &[('1', '9')],
    ],
    // %d  3[01]|[12]\d|0[1-9]|[1-9]| [1-9]
    &[
        &[('3', '3'), ('0', '1')],
        &[('1', '2'), DIG],
        &[('0', '0'), ('1', '9')],
        &[('1', '9')],
        &[(' ', ' '), ('1', '9')],
    ],
    // %H  2[0-3]|[0-1]\d|\d
    &[&[('2', '2'), ('0', '3')], &[('0', '1'), DIG], &[DIG]],
    // %M  [0-5]\d|\d
    &[&[('0', '5'), DIG], &[DIG]],
];

/// re.match(앞에서부터, 끝 고정 없음) — 처음 찾은 것의 칸 끝 자리들.
fn re_match(c: &[char], pos: usize, g: usize, ends: &mut Vec<usize>) -> bool {
    if g == GROUPS.len() {
        return true;
    }
    for alt in GROUPS[g] {
        let end = pos + alt.len();
        if end <= c.len()
            && alt
                .iter()
                .zip(&c[pos..end])
                .all(|((lo, hi), ch)| (lo..=hi).contains(&ch))
        {
            ends.push(end);
            if re_match(c, end, g + 1, ends) {
                return true;
            }
            ends.pop();
        }
    }
    false
}

/// `datetime.strptime(t, "%Y%m%d%H%M")` — 파이썬 판처럼 느슨히(`20261204` → 2026-01-02 00:04) 읽고, 오류 글도 그대로.
pub(crate) fn strptime(t: &str) -> Result<NaiveDateTime, String> {
    let c: Vec<char> = t.chars().collect();
    let mut ends = Vec::new();
    if !re_match(&c, 0, 0, &mut ends) {
        return Err(format!(
            "time data {} does not match format '%Y%m%d%H%M'",
            py::str_repr(t)
        ));
    }
    let end = ends[ends.len() - 1];
    if end != c.len() {
        return Err(format!(
            "unconverted data remains: {}",
            c[end..].iter().collect::<String>()
        ));
    }
    let mut start = 0;
    let mut v = [0u32; 5];
    for (i, e) in ends.iter().enumerate() {
        let s: String = c[start..*e].iter().filter(|x| **x != ' ').collect();
        v[i] = s.parse().unwrap_or(0);
        start = *e;
    }
    if v[0] == 0 {
        return Err("year 0 is out of range".into());
    }
    NaiveDate::from_ymd_opt(v[0] as i32, v[1], v[2])
        .ok_or_else(|| "day is out of range for month".to_owned())?
        .and_hms_opt(v[3], v[4], 0)
        .ok_or_else(|| "day is out of range for month".to_owned())
}

// ── 스위치 · 상태 ───────────────────────────────────────────────────

/// 파이썬 판 `_LIVE`
struct Live {
    at: Option<String>,
    err: Option<String>,
    /// (코드, 지점 줄) — 내는 차례는 STATIONS 차례
    rows: Vec<(&'static str, Val)>,
    spring: Val,
}

/// 예측 곡선 — (ymdhm, 예측)
type Curve = Vec<(String, Option<Num>)>;
/// 예측 곡선 사본 — (받은 날, 지점마다 곡선)
type View = (NaiveDate, Vec<(&'static str, Curve)>);
/// 시험이 넣는 곡선 — (지점, (ymdhm, cm))
#[cfg(test)]
pub(crate) type SeedCurves = Vec<(&'static str, Vec<(String, Option<f64>)>)>;

/// 파이썬 판 `_PRED` — 하루 한 번
#[derive(Default)]
struct Pred {
    day: Option<NaiveDate>,
    pts: Vec<(&'static str, Curve)>,
    days: Vec<(NaiveDate, Num)>,
}

/// 켜졌을 때의 설정 · 연결 · 메모리. 키가 들어 있어 `Debug` 를 붙이지 않는다.
pub struct Tide {
    url: String,
    key: String,
    /// 주소에 실린 키(퍼센트 인코딩) — 오류 글에서 이것도 가린다
    key_q: String,
    /// TLS 인증서 검증(파이썬 판 VERIFY_SSL — 기본 끔)
    verify: bool,
    /// None = DB 주기(파이썬 판 intervals()), Some(0) = 스스로 돌지 않음, Some(n) = n 초
    every: Option<u64>,
    /// 한 번에 하나(파이썬 판 `_locks["tide"]`) — 예측 기억도 여기
    run: tokio::sync::Mutex<Pred>,
    live: Mutex<Live>,
    /// 앞날 예측 곡선의 사본(예측 기억 `run` 은 수집 동안 잠겨 있다) — 보고서 서버용 `/api/report-data/tide`
    view: Mutex<Option<View>>,
}

/// 보고서 서버용 예측 곡선 — 지점 이름 · 받은 날 · (YYYYMMDDHHMM, cm)
pub type CurveView = (&'static str, NaiveDate, Vec<(String, Option<f64>)>);

fn bad_secret(v: &str) -> bool {
    v.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl Tide {
    /// `GN_TIDE=1` 이 아니면 Ok(None). 켰는데 필요한 것이 없거나 진짜 주소인데 live 가 아니면 **뜨지 않는다**.
    pub fn from_env(db: Option<&Db>) -> anyhow::Result<Option<Arc<Self>>> {
        Self::new(|k| std::env::var(k).ok(), db.is_some())
    }

    pub fn new(
        get: impl Fn(&str) -> Option<String>,
        has_state: bool,
    ) -> anyhow::Result<Option<Arc<Self>>> {
        if get("GN_TIDE").as_deref() != Some("1") {
            return Ok(None);
        }
        if !has_state {
            bail!("GN_TIDE=1 인데 GN_STATE 가 없다 — 받는 곳 · 수집 주기 설정을 읽어야 한다");
        }
        let raw = get("GN_TIDE_URL")
            .filter(|s| !s.trim().is_empty())
            .context("GN_TIDE=1 인데 GN_TIDE_URL 이 없다 — 기본값은 없다")?;
        let u = Url::parse(&raw).map_err(|e| anyhow::anyhow!("GN_TIDE_URL 을 못 읽었다: {e}"))?;
        if u.scheme() != "http" && u.scheme() != "https" {
            bail!("GN_TIDE_URL 은 http(s) 여야 한다");
        }
        if u.query().is_some()
            || u.fragment().is_some()
            || !u.username().is_empty()
            || u.password().is_some()
        {
            bail!("GN_TIDE_URL 에 쿼리 · 조각 · 사용자를 넣지 않는다");
        }
        let live = get("GN_TIDE_LIVE").as_deref() == Some("1");
        if !loopback_url(&u) && !(live && raw == LIVE_URL) {
            bail!(
                "GN_TIDE_URL 이 이 컴퓨터(loopback)가 아니다 — 진짜 조위 API 는 GN_TIDE_LIVE=1 과 글자 그대로의 {LIVE_URL} 일 때만"
            );
        }
        let key = get("GN_TIDE_KEY")
            .filter(|s| !s.is_empty())
            .context("GN_TIDE=1 인데 GN_TIDE_KEY 가 없다 — 키 파일은 읽지 않는다")?;
        if bad_secret(&key) {
            bail!("GN_TIDE_KEY 에 공백 · 제어 글자가 있다");
        }
        let every = match get("GN_TIDE_EVERY").filter(|s| !s.is_empty()) {
            None => None,
            Some(s) => Some(
                s.parse::<u64>()
                    .context("GN_TIDE_EVERY 는 초(0 이상 정수)")?,
            ),
        };
        // 파이썬 판 httpx.AsyncClient(timeout=20, verify=VERIFY_SSL) — 연결 · 읽기마다 20초, 리다이렉트 안 따라감
        let verify = match get("DISABLE_SSL_VERIFICATION") {
            None => false,
            Some(v) => matches!(
                v.trim().to_lowercase().as_str(),
                "0" | "false" | "no" | "off" | ""
            ),
        };
        Ok(Some(Arc::new(Self {
            url: raw,
            key_q: quote_plus(&key),
            key,
            verify,
            every,
            run: tokio::sync::Mutex::new(Pred::default()),
            live: Mutex::new(Live {
                at: None,
                err: None,
                rows: Vec::new(),
                spring: Val::Null,
            }),
            view: Mutex::new(None),
        })))
    }

    /// 예측 곡선 사본을 바꾼다(수집)
    fn set_view(&self, day: NaiveDate, pts: Vec<(&'static str, Curve)>) {
        *self.view.lock().unwrap_or_else(PoisonError::into_inner) = Some((day, pts));
    }

    /// 시험 — 가짜 예측 곡선
    #[cfg(test)]
    pub(crate) fn seed_view(&self, day: NaiveDate, pts: SeedCurves) {
        let pts = pts
            .into_iter()
            .map(|(c, v)| (c, v.into_iter().map(|(t, n)| (t, n.map(Num::F))).collect()))
            .collect();
        self.set_view(day, pts);
    }

    /// 지점 코드의 앞날 예측(어제 ~ 8일 뒤, 10분) — 아직 못 받았거나 모르는 지점이면 None
    pub fn curve(&self, code: &str) -> Option<CurveView> {
        let st = STATIONS.iter().find(|s| s.code == code)?;
        let v = self.view.lock().unwrap_or_else(PoisonError::into_inner);
        let (day, pts) = v.as_ref()?;
        let (_, c) = pts.iter().find(|(c, _)| *c == code)?;
        Some((
            st.name,
            *day,
            c.iter().map(|(t, n)| (t.clone(), n.map(Num::f))).collect(),
        ))
    }

    /// 보고서 서버용 — 메모리 밖 날의 하루(10분) 실측 · 예측을 **요청 때 한 번** 받는다(저장하지 않는다).
    /// (YYYYMMDDHHMM, 실측, 예측). Err 글은 키를 가린 것.
    pub async fn fetch_day(
        &self,
        code: &str,
        d: NaiveDate,
    ) -> Result<Vec<(String, Option<f64>, Option<f64>)>, String> {
        let cli = self
            .client()
            .map_err(|_| "HTTP 연결을 만들지 못했다".to_owned())?;
        let got = self
            .get(&cli, code, d, 10)
            .await
            .map_err(|e| head(&self.mask(&e), 200).to_owned())?;
        Ok(got
            .into_iter()
            .map(|(t, o, p)| (t, o.map(Num::f), p.map(Num::f)))
            .collect())
    }

    /// 지점 코드들(내는 차례)
    pub fn codes() -> impl Iterator<Item = (&'static str, &'static str)> {
        STATIONS.iter().map(|s| (s.code, s.name))
    }

    /// 수집 한 번의 연결 — 파이썬 판은 `async with httpx.AsyncClient(...)` 를 수집마다 새로 연다(연결을 다음 수집에 다시 쓰지 않는다).
    fn client(&self) -> reqwest::Result<reqwest::Client> {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(20))
            .danger_accept_invalid_certs(!self.verify)
            .build()
    }

    /// 파이썬 판 tide._mask — 오류 글에서 키를 지운다(주소에 실린 인코딩된 키도).
    fn mask(&self, t: &str) -> String {
        let t = t.replace(&self.key, "***");
        if self.key_q != self.key {
            t.replace(&self.key_q, "***")
        } else {
            t
        }
    }

    /// 파이썬 판 tide.status() — `{"on", "demo", **_LIVE}`.
    pub fn status(&self) -> Val {
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let opt_s = |s: &Option<String>| s.clone().map_or(Val::Null, Val::Str);
        let now = Local::now().naive_local();
        obj([
            // bool(_key()) or bool(rows) — 켰으면 키가 늘 있다
            ("on", Val::Bool(true)),
            ("demo", Val::Bool(false)),
            ("at", opt_s(&live.at)),
            ("err", opt_s(&live.err)),
            (
                "rows",
                Val::List(live.rows.iter().map(|(_, r)| aged(r, now)).collect()),
            ),
            ("spring", live.spring.clone()),
        ])
    }

    /// `GET /api/tide` 의 답. 끝없는 수(NaN · inf)가 들어 있으면 파이썬 판처럼 500(JSONResponse allow_nan=False).
    fn response(&self) -> Response {
        let st = self.status();
        if !finite(&st) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                "Internal Server Error",
            )
                .into_response();
        }
        ([(header::CONTENT_TYPE, "application/json")], st.dumps()).into_response()
    }

    /// 파이썬 판 tide.collect — 반환은 `{"rows": n, "err": …}`(수동 조회 응답의 result).
    pub async fn collect(&self) -> Val {
        let mut pred = self.run.lock().await;
        let now = Local::now().naive_local();
        // 파이썬 datetime 은 마이크로초까지
        let now = now
            .with_nanosecond(now.nanosecond() / 1000 * 1000)
            .unwrap_or(now);
        let today = now.date();
        let mut errs: Vec<String> = Vec::new();
        let cli = match self.client() {
            Ok(c) => c,
            Err(_) => {
                // TLS 준비 실패 등 — 파이썬 판에는 없는 길. 메모리는 그대로 둔다
                tracing::error!("조위 — HTTP 연결을 만들지 못했다");
                return obj([
                    ("rows", Val::Int("0".into())),
                    ("err", Val::Str("HTTP 연결을 만들지 못했다".into())),
                ]);
            }
        };
        let mut rows: Vec<(&'static str, Val)> = {
            let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
            live.rows.clone()
        };
        if pred.day != Some(today) {
            match self.daily(&cli, today).await {
                Ok(p) => {
                    self.set_view(today, p.pts.clone());
                    *pred = p;
                }
                Err(e) => errs.push(format!("예측: {}", head(&self.mask(&e), 100))),
            }
        }
        for st in &STATIONS {
            let got = self.get(&cli, st.code, today, 10).await.and_then(|got| {
                let pts = pred
                    .pts
                    .iter()
                    .find(|(c, _)| *c == st.code)
                    .map_or(&[][..], |(_, p)| p.as_slice());
                build(st, &got, pts, now)
            });
            match got {
                Ok(Some(row)) => match rows.iter_mut().find(|(c, _)| *c == st.code) {
                    Some(slot) => slot.1 = row,
                    None => rows.push((st.code, row)),
                },
                Ok(None) => {}
                Err(e) => errs.push(format!("{}: {}", st.name, head(&self.mask(&e), 100))),
            }
        }
        let err = head(&errs.join("; "), 200).to_owned();
        let err = (!err.is_empty()).then_some(err);
        let ordered: Vec<(&'static str, Val)> = STATIONS
            .iter()
            .filter_map(|s| rows.iter().find(|(c, _)| *c == s.code).cloned())
            .collect();
        let n = ordered.len();
        let spring = if pred.days.is_empty() {
            Val::Null
        } else {
            spring(&pred.days, today)
        };
        {
            let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
            *live = Live {
                at: Some(now.format("%Y-%m-%d %H:%M").to_string()),
                err: err.clone(),
                rows: ordered,
                spring,
            };
        }
        if let Some(e) = &err {
            tracing::warn!(err = %e, "조위 수집 일부 실패");
        }
        obj([
            ("rows", Val::Int(n.to_string())),
            ("err", err.map_or(Val::Null, Val::Str)),
        ])
    }

    /// 파이썬 판 tide._daily — 앞날 예측(지점마다 어제 ~ 8일 뒤, 10분) + 대조기용 통영 앞뒤 한 달(1시간). 하나라도 실패하면 Err.
    async fn daily(&self, cli: &reqwest::Client, today: NaiveDate) -> Result<Pred, String> {
        let mut pts = Vec::new();
        for st in &STATIONS {
            let mut got = Vec::new();
            for n in -1..=8 {
                got.extend(
                    self.get(cli, st.code, today + TimeDelta::days(n), 10)
                        .await?,
                );
            }
            pts.push((st.code, got.into_iter().map(|(t, _, p)| (t, p)).collect()));
        }
        let mut days = Vec::new();
        for n in -7..=22 {
            let d = today + TimeDelta::days(n);
            let vals: Vec<Num> = self
                .get(cli, SPRING_REF, d, 60)
                .await?
                .into_iter()
                .filter_map(|r| r.2)
                .collect();
            // max(vals) — 같은 값이면 앞의 것
            let mut top: Option<Num> = None;
            for v in vals {
                if top.is_none_or(|m| v.f() > m.f()) {
                    top = Some(v);
                }
            }
            if let Some(m) = top {
                days.push((d, m));
            }
        }
        Ok(Pred {
            day: Some(today),
            pts,
            days,
        })
    }

    /// 파이썬 판 tide._get — 시간 초과면 한 번 더. Err 는 파이썬 판 예외의 str(키는 아직 가리지 않음).
    async fn get(
        &self,
        cli: &reqwest::Client,
        code: &str,
        d: NaiveDate,
        minute: u32,
    ) -> Result<Vec<Pt>, String> {
        let query = [
            ("serviceKey", self.key.clone()),
            ("type", "json".into()),
            ("obsCode", code.into()),
            ("reqDate", d.format("%Y%m%d").to_string()),
            ("min", minute.to_string()),
            ("numOfRows", (1440 / minute).to_string()),
            ("pageNo", "1".into()),
        ]
        .iter()
        .map(|(k, v)| format!("{k}={}", quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&");
        let url = format!("{}?{query}", self.url);
        let got = match send(cli, &url).await {
            Err(Sent::Timeout(_)) => send(cli, &url).await,
            r => r,
        };
        let (status, location, body) = got.map_err(Sent::text)?;
        if !(200..300).contains(&status) {
            return Err(status_text(status, location.as_deref(), &url));
        }
        let j = loads_bytes(&body)?;
        nums(parse(&j)?)
    }

    /// 1분 · 10분 스케줄러 — 파이썬 판처럼 켤 때 한 번, 그다음 주기마다. 받는 곳이 server · mix 면 건너뛴다(파이썬 판 sched.pause).
    pub fn start(self: &Arc<Self>, db: Db) {
        if self.every == Some(0) {
            tracing::warn!("조위 스케줄러 끔(GN_TIDE_EVERY=0) — 수동 조회만");
            return;
        }
        let t = self.clone();
        tokio::spawn(async move {
            loop {
                let started = tokio::time::Instant::now();
                let db2 = db.clone();
                let plan = tokio::task::spawn_blocking(move || plan(&db2)).await;
                let (local, every) = match plan {
                    Ok(Ok(x)) => x,
                    Ok(Err(e)) => {
                        tracing::warn!(error = %e, "조위 — 설정을 못 읽어 이번 수집을 건너뛴다");
                        (false, DEFAULT_EVERY)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "조위 — 설정 읽기 실패");
                        (false, DEFAULT_EVERY)
                    }
                };
                if local {
                    t.collect().await;
                } else {
                    tracing::info!("조위 — 받는 곳이 server · mix 라 수집하지 않는다");
                }
                let every = t.every.unwrap_or(every).max(1);
                tokio::time::sleep_until(started + Duration::from_secs(every)).await;
            }
        });
    }
}

/// 요청 하나 — (상태, Location, 본문). 오류 글은 httpx(anyio) 가 내는 str 과 같게.
pub(crate) async fn send(
    cli: &reqwest::Client,
    url: &str,
) -> Result<(u16, Option<String>, Vec<u8>), Sent> {
    let mut res = cli.get(url).send().await.map_err(|e| {
        if e.is_timeout() {
            Sent::Timeout(if e.is_connect() {
                "ConnectTimeout"
            } else {
                "ReadTimeout"
            })
        } else if e.is_connect() {
            Sent::Other("All connection attempts failed".into())
        } else {
            Sent::Other("Server disconnected without sending a response.".into())
        }
    })?;
    let status = res.status().as_u16();
    let location = res
        .headers()
        .get(header::LOCATION)
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    let expected = res.content_length();
    let mut body = Vec::new();
    loop {
        match res.chunk().await {
            Ok(Some(c)) => body.extend_from_slice(&c),
            Ok(None) => break,
            Err(e) if e.is_timeout() => return Err(Sent::Timeout("ReadTimeout")),
            Err(_) => {
                return Err(Sent::Other(match expected {
                        Some(n) => format!(
                            "peer closed connection without sending complete message body (received {} bytes, expected {n})",
                            body.len()
                        ),
                        None => "peer closed connection without sending complete message body (incomplete chunked read)".into(),
                    }));
            }
        }
    }
    Ok((status, location, body))
}

/// (받는 곳 local?, 주기 초) — 파이썬 판 intervals()["tide"]. 이상한 값이면 기본 600.
fn plan(db: &Db) -> anyhow::Result<(bool, u64)> {
    let con = db.open()?;
    let local = setting::origin_local(&con)?;
    let every = crate::conf::intervals(&con)?
        .and_then(|m| m.get("tide").and_then(serde_json::Value::as_u64))
        .filter(|n| *n > 0);
    if every.is_none() {
        tracing::warn!("조위 — 수집 주기 설정이 이상해 기본 600초로");
    }
    Ok((local, every.unwrap_or(DEFAULT_EVERY)))
}

pub(crate) enum Sent {
    /// 파이썬 판이 한 번 더 부르는 것(httpx.TimeoutException) — str 이 비어 이름이 나간다
    Timeout(&'static str),
    Other(String),
}

impl Sent {
    fn text(self) -> String {
        match self {
            Sent::Timeout(n) => n.into(),
            Sent::Other(s) => s,
        }
    }
}

/// 끝없는 수가 없나.
pub(crate) fn finite(v: &Val) -> bool {
    match v {
        Val::Float(f) => f.is_finite(),
        Val::List(l) => l.iter().all(finite),
        Val::Obj(o) => o.iter().all(|(_, x)| finite(x)),
        _ => true,
    }
}

/// 파이썬 `urllib.parse.quote_plus`(httpx 쿼리) — 영숫자 `_.-~` 만 그대로, 빈칸은 `+`.
pub(crate) fn quote_plus(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// httpx `codes(n).phrase` — 없는 번호는 빈 글.
fn phrase(n: u16) -> &'static str {
    match n {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Request Entity Too Large",
        414 => "Request-URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Requested Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "",
    }
}

/// httpx Response.raise_for_status 의 HTTPStatusError 글.
pub(crate) fn status_text(status: u16, location: Option<&str>, url: &str) -> String {
    let kind = match status / 100 {
        1 => "Informational response",
        3 => "Redirect response",
        4 => "Client error",
        5 => "Server error",
        _ => "Invalid status code",
    };
    let head = format!("{kind} '{status} {}' for url '{url}'\n", phrase(status));
    let redirect = match location {
        Some(l) if matches!(status, 301 | 302 | 303 | 307 | 308) => {
            format!("Redirect location: '{l}'\n")
        }
        _ => String::new(),
    };
    format!(
        "{head}{redirect}For more information check: https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/{status}"
    )
}

// ── 경로 ────────────────────────────────────────────────────────────

/// `GET /api/tide` — 스위치가 켜졌을 때만 경로 표에 붙는다. 로그인 · 받는 곳 판단은 다른 옮긴 읽기 경로와 같다(`ported::read`).
pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(t) = app.tide.clone() else {
        return proxy::send(&app.up, peer, req).await;
    };
    ported::read(app, peer, req, move |_, _| Ok(Some(t.response()))).await
}

/// 상황판단회의(meeting.tide_lines)가 읽는 값 — 스위치가 켜졌으면 이 메모리(이 서버의 `/api/tide` 와 같은 것).
/// 끝없는 수가 있으면 None(넘긴다).
pub fn status_for_meeting(t: &Tide) -> Option<Val> {
    let st = t.status();
    finite(&st).then_some(st)
}

#[cfg(test)]
mod tests;
