//! GET /api/grid/* 중 격자를 셈하는 것 — 파이썬 판 app/gridview.py 의 frame · sigun · emd · stations · acc(acctable) ·
//! flow(실황 격자) · meta 와 main.api_grid 의 계산 층(acc · shrt_*).
//!
//! 파이썬 판이 LookupError(404)를 낼 때(`Lookup`), 500 을 낼 때나 여기서 같은 값을 장담 못 할 때(`Pass`)는
//! 요청을 파이썬 판으로 넘긴다. 합성 격자(`test` — `synth.rs`) · 재현 사례(`case` — `case.rs`) · AWS 면(IDW: aws · aws60) ·
//! emdday · testrain 은 파이썬 판 없이(GN_NO_PYTHON)만 Rust 가 답한다(PORTING.md '파이썬 판 없이').
//! 파이썬 판의 기억(_SUM_CACHE · _ACC_CACHE · _STAT)은 한 번 저장되면 안 바뀌는 격자 파일을 셈한 것이라 다시 셈해도 같다 —
//! 단 acctable 의 '지금' 칸 1시간(h1)은 기억이 낡을 수 있어 그 파일이 일강수 칸보다 늦게 생겼으면 넘긴다.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    io::Write,
    net::SocketAddr,
    path::{Path as FsPath, PathBuf},
    sync::LazyLock,
};

use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    http::{HeaderName, HeaderValue, header},
    response::{IntoResponse, Response},
};
use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use rusqlite::{Connection, types::ValueRef};
use serde_json::{Map, Value, json};

use crate::{
    AppState, clock,
    grid::{self, Stored},
    gridnum::{self, GEO, Grid, round_n},
    ported, py, pyval, query, setting, sites,
};

mod bivar;
mod case;
#[rustfmt::skip]
mod case_files;
mod emdwin;
mod synth;
pub use bivar::bivar;
pub use emdwin::{ante, emdwin};

const GRIDVIEW_JSON: &str = include_str!("../data/gridview.json");
const STATIONS_JSON: &str = include_str!("../data/geo/stations.json");

/// 파이썬 판 gridview.LAYERS · SETTING_DEFAULT
static VIEW: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(GRIDVIEW_JSON).unwrap_or_default());
/// data/geo/stations.json
static STATIONS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(STATIONS_JSON).unwrap_or_default());

const ACC_SPAN_MAX: i64 = 24 * 8;
const PCP_CAP: f64 = 30.0;
const LIVE_MAX_MIN: i64 = 90;

// ── 넘기기 ────────────────────────────────────────────────────────────

/// 파이썬 판 LookupError — 404(meta 에서는 그 층의 error 칸)
#[derive(Debug)]
struct Lookup(String);

/// 파이썬 판이 500 을 내거나 여기서 같은 답을 장담 못 하는 것
#[derive(Debug)]
struct Pass;

impl fmt::Display for Lookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl fmt::Display for Pass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("파이썬 판이 답한다")
    }
}
impl std::error::Error for Lookup {}
impl std::error::Error for Pass {}

type Res<T> = anyhow::Result<T>;

/// 지점 → '지금' 칸 값(파이썬 판 _acc_tail · minute_tail 의 dict)
type Tail = HashMap<String, Option<f64>>;

/// 시군 · 관측소 쿼리 — (layer, tm, hours, since)
type LayerQuery = (String, Option<String>, Option<i64>, Option<String>);

fn lookup<T>(msg: impl Into<String>) -> Res<T> {
    Err(Lookup(msg.into()).into())
}

trait OrPass<T> {
    fn or_pass(self) -> Res<T>;
}

impl<T> OrPass<T> for Option<T> {
    fn or_pass(self) -> Res<T> {
        self.ok_or_else(|| Pass.into())
    }
}

/// 넘길 것(Lookup · Pass)은 `Ok(None)` — 파이썬 판이 같은 요청에 답한다.
fn answer(r: Res<Response>) -> anyhow::Result<Option<Response>> {
    match r {
        Ok(x) => Ok(Some(x)),
        // 파이썬 판 없이(GN_NO_PYTHON) — LookupError 는 그 판처럼 404 + 글
        Err(e) if crate::nopy::on() && e.is::<Lookup>() => {
            let mut res = ported::json(&json!({"detail": e.to_string()}));
            *res.status_mut() = axum::http::StatusCode::NOT_FOUND;
            Ok(Some(res))
        }
        Err(e) if e.is::<Pass>() || e.is::<Lookup>() => Ok(None),
        Err(e) => Err(e),
    }
}

// ── 시각 ──────────────────────────────────────────────────────────────

/// 'YYYYMMDD' · 'YYYYMMDDHH' · 'YYYYMMDDHHMI'(ASCII 숫자) — 파이썬 strptime 이 그 길이에서 읽는 것과 같다
/// (자리마다 두 글자가 먼저 맞으므로, 길이가 꼭 맞을 때 읽히는 값은 고정 폭으로 읽은 값뿐이다).
pub(crate) fn fixed(s: &str) -> Option<NaiveDateTime> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<u32>().ok());
    let (hh, mm) = match s.len() {
        8 => (0, 0),
        10 => (n(8, 10)?, 0),
        12 => (n(8, 10)?, n(10, 12)?),
        _ => return None,
    };
    let y = i32::try_from(n(0, 4)?).ok().filter(|y| *y >= 1)?;
    NaiveDate::from_ymd_opt(y, n(4, 6)?, n(6, 8)?)?.and_hms_opt(hh, mm, 0)
}

/// 파이썬 판 gridview._dt — 앞 12글자를 0 으로 채워 읽는다. 못 읽으면 Pass(파이썬 판 500).
fn dt(key: &str) -> Res<NaiveDateTime> {
    let mut s: String = key.chars().take(12).collect();
    while s.chars().count() < 12 {
        s.push('0');
    }
    fixed(&s).or_pass()
}

/// 12자리 키만(파이썬 strptime(k, '%Y%m%d%H%M'))
fn dt12(key: &str) -> Res<NaiveDateTime> {
    if key.len() != 12 {
        return Err(Pass.into());
    }
    fixed(key).or_pass()
}

fn key_of(t: NaiveDateTime) -> String {
    t.format("%Y%m%d%H%M").to_string()
}

/// 파이썬 판 gridview._minute_key — 12자리 키만
fn minute_key(tm: &str) -> Res<String> {
    if tm.len() != 12 || !tm.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Pass.into());
    }
    Ok(format!(
        "{}-{}-{} {}:{}",
        &tm[..4],
        &tm[4..6],
        &tm[6..8],
        &tm[8..10],
        &tm[10..12]
    ))
}

/// timedelta.total_seconds() / 60
fn minutes(d: Duration) -> f64 {
    d.num_microseconds().unwrap_or(i64::MAX) as f64 / 1e6 / 60.0
}

fn floor_hour(t: NaiveDateTime) -> NaiveDateTime {
    t.date().and_hms_opt(t.hour(), 0, 0).unwrap_or(t)
}

// ── 바탕 ──────────────────────────────────────────────────────────────

struct Cx<'a> {
    root: PathBuf,
    con: &'a Connection,
    now: NaiveDateTime,
}

impl<'a> Cx<'a> {
    fn new(cache: &FsPath, con: &'a Connection) -> Self {
        Self {
            root: cache.join("grid"),
            con,
            now: clock::now(),
        }
    }

    /// 파이썬 판 gridstore.keys — 글자로 못 읽는 이름이 있으면 Pass
    fn keys(&self, layer: &str) -> Res<Vec<String>> {
        grid::keys(&self.root, layer)?.or_pass()
    }

    fn has(&self, store: &str, key: &str) -> bool {
        self.root.join(store).join(format!("{key}.u16.gz")).exists()
    }

    fn load(&self, store: &str, key: &str) -> Res<Option<Vec<f64>>> {
        gridnum::load(&self.root, store, key)
    }

    /// 파이썬 판 gridview.setting — 기본값 위에 저장한 지도 설정. dict 가 아니면 Pass(파이썬 판 .get 오류).
    fn map(&self) -> Res<Map<String, Value>> {
        let mut out = VIEW["setting_default"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        match setting::get(self.con, "map")? {
            None => {}
            Some(Value::Object(o)) => out.extend(o),
            Some(_) => return Err(Pass.into()),
        }
        Ok(out)
    }

    fn off(&self) -> Res<sites::Off> {
        sites::Off::load(self.con)?.or_pass()
    }
}

// ── 층 · 한 장 ────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Obs(&'static str),
    Vsrt(usize),
    Acc,
    Aws,
    Aws60,
    /// 참이면 오늘
    Shrt(bool),
}

/// 파이썬 판 gridview.split — 모르는 층은 Lookup
fn split(layer: &str) -> Res<Kind> {
    Ok(match grid::stored(layer) {
        Some(Stored::Obs(k)) => Kind::Obs(k),
        Some(Stored::Vsrt(n)) => Kind::Vsrt(n),
        None => match layer {
            "acc" => Kind::Acc,
            "aws" => Kind::Aws,
            "aws60" => Kind::Aws60,
            "shrt_today" => Kind::Shrt(true),
            "shrt_tomorrow" => Kind::Shrt(false),
            _ => return lookup(format!("모르는 층: {layer}")),
        },
    })
}

enum Arr {
    File(&'static str, String),
    Data(Vec<f64>),
}

/// 파이썬 판 frame 의 dict — `fields` 는 arr · store · key 를 뺀 칸들
struct Frame {
    grid: Grid,
    fields: Map<String, Value>,
    arr: Arr,
}

impl Frame {
    /// 파이썬 판 array(fr) → 500m 로. 파일이 사라졌으면 Pass(파이썬 판은 None 을 셈하다 500).
    fn hr(self, cx: &Cx) -> Res<Vec<f64>> {
        let a = match self.arr {
            Arr::Data(a) => a,
            Arr::File(store, key) => cx.load(store, &key)?.or_pass()?,
        };
        Ok(gridnum::as_hr(self.grid, a))
    }
}

fn fields(pairs: Vec<(&str, Value)>) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn truthy_str(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !s.is_empty())
}

/// 파이썬 판 gridview.frame(test 거짓). AWS 면(aws · aws60)은 Pass.
fn frame(
    cx: &Cx,
    kind: Kind,
    tm: Option<&str>,
    hours: Option<i64>,
    since: Option<&str>,
) -> Res<Frame> {
    let tm = truthy_str(tm);
    match kind {
        // AWS 면(IDW) — 파이썬 판 없이(GN_NO_PYTHON)만(파이썬 판이 있으면 그 판 기억 · 이웃 고르기와 같다고 말할 수 없다)
        Kind::Aws if crate::nopy::on() => {
            let (h, s) = acc_window(cx, hours, since)?;
            emdwin::aws_layer(cx, h, s.as_deref())
        }
        Kind::Aws60 if crate::nopy::on() => emdwin::aws_hour_layer(cx, tm),
        Kind::Aws | Kind::Aws60 => Err(Pass.into()),
        Kind::Acc => {
            let (h, s) = acc_window(cx, hours, since)?;
            let sum = acc_sum(cx, h, s.as_deref())?;
            let last = sum.want.last().or_pass()?.clone();
            let mut f = fields(vec![
                ("grid", json!("hr")),
                ("tm", json!(sum.tail.clone().unwrap_or(last))),
                ("from", json!(sum.want[0])),
                ("n", json!(sum.want.len())),
                ("missing", json!(sum.want.len() - sum.have.len())),
            ]);
            if let Some(t) = &sum.tail {
                f.insert("live".into(), json!(t));
            }
            Ok(Frame {
                grid: Grid::Hr,
                fields: f,
                arr: Arr::Data(sum.total),
            })
        }
        Kind::Vsrt(n) => {
            let ks = cx.keys("vsrt")?;
            let Some((tmfc, efs)) = grid::vsrt_run(&ks, tm).or_pass()? else {
                return lookup("초단기 격자가 아직 없다");
            };
            let Some(tmef) = efs.get(n - 1) else {
                return lookup("초단기 격자가 아직 없다");
            };
            Ok(Frame {
                grid: Grid::Dfs,
                fields: fields(vec![
                    ("grid", json!("dfs")),
                    ("tm", json!(tmef)),
                    ("tmfc", json!(tmfc)),
                    ("n", json!(n)),
                ]),
                arr: Arr::File("vsrt", format!("{tmfc}_{tmef}")),
            })
        }
        Kind::Shrt(today) => {
            let Some((tmfc, tmefs)) = shrt_run(cx, tm)? else {
                return lookup("단기예보 격자가 아직 없다");
            };
            let day = (cx.now + Duration::days(if today { 0 } else { 1 }))
                .format("%Y%m%d")
                .to_string();
            let (arr, hours, capped) = shrt_sum(cx, &tmfc, &tmefs, &day)?;
            let (Some(arr), Some(h0), Some(h1)) = (arr, hours.first(), hours.last()) else {
                return lookup(format!("{tmfc} 발표분에 {day} 몫이 없다"));
            };
            Ok(Frame {
                grid: Grid::Dfs,
                fields: fields(vec![
                    ("grid", json!("dfs")),
                    ("tm", json!(day)),
                    ("tmfc", json!(tmfc)),
                    ("hours", json!([h0, h1])),
                    ("capped", json!(capped)),
                ]),
                arr: Arr::Data(arr),
            })
        }
        Kind::Obs(store) => {
            let ks = cx.keys(store)?;
            let key = match tm {
                // 파일 이름이 되므로 숫자만(폴더 밖으로 못 나가게) — 그 밖은 파이썬 판이
                Some(t) if !t.bytes().all(|b| b.is_ascii_digit()) => return Err(Pass.into()),
                Some(t) => t.to_owned(),
                None => match ks.last() {
                    Some(k) => k.clone(),
                    None => return lookup(format!("{store} 격자가 아직 없다")),
                },
            };
            if !cx.has(store, &key) {
                return lookup(format!("{store} {key} 없음"));
            }
            let grid = Grid::of_store(store).or_pass()?;
            Ok(Frame {
                grid,
                fields: fields(vec![("grid", json!(grid.name())), ("tm", json!(key))]),
                arr: Arr::File(store, key),
            })
        }
    }
}

// ── 단기(shrt) ────────────────────────────────────────────────────────

/// 발표분 → 대상시각들. 'tmfc_tmef' 꼴이 아닌 이름이 있으면 Pass(파이썬 판 500).
fn runs(ks: &[String]) -> Res<HashMap<String, Vec<String>>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for k in ks {
        let mut p = k.split('_');
        let (Some(a), Some(b), None) = (p.next(), p.next(), p.next()) else {
            return Err(Pass.into());
        };
        out.entry(a.to_owned()).or_default().push(b.to_owned());
    }
    Ok(out)
}

/// 파이썬 판 gridview.shrt_run — 다 받은 가장 최근 발표분(DB fcst_short_run), 없으면 가장 최근 것
fn shrt_run(cx: &Cx, tmfc: Option<&str>) -> Res<Option<(String, Vec<String>)>> {
    let mut runs = runs(&cx.keys("shrt")?)?;
    if runs.is_empty() {
        return Ok(None);
    }
    let pick = |runs: &mut HashMap<String, Vec<String>>, t: &str| {
        let mut efs = runs.remove(t).unwrap_or_default();
        efs.sort();
        Some((t.to_owned(), efs))
    };
    if let Some(t) = tmfc
        && runs.contains_key(t)
    {
        return Ok(pick(&mut runs, t));
    }
    let mut st = cx
        .con
        .prepare("SELECT tmfc FROM fcst_short_run WHERE complete=1 ORDER BY tmfc DESC")?;
    let mut rows = st.query([])?;
    let mut done = None;
    while let Some(r) = rows.next()? {
        if let ValueRef::Text(t) = r.get_ref(0)?
            && let Ok(t) = std::str::from_utf8(t)
            && runs.contains_key(t)
        {
            done = Some(t.to_owned());
            break;
        }
    }
    let t = match done {
        Some(t) => t,
        None => runs.keys().max().or_pass()?.clone(),
    };
    Ok(pick(&mut runs, &t))
}

/// 파이썬 판 gridview._day_of — 대상시각 H 는 (H-1)~H 시 몫
fn day_of(tmef: &str) -> Res<String> {
    let head: String = tmef.chars().take(10).collect();
    if head.len() != 10 {
        return Err(Pass.into());
    }
    let t = fixed(&head).or_pass()?;
    Ok((t - Duration::hours(1)).format("%Y%m%d").to_string())
}

/// 파이썬 판 gridview.shrt_sum — (그날 합 | None, 그날 대상시각들, 30 에 막힌 칸 수)
#[allow(clippy::type_complexity)]
fn shrt_sum(
    cx: &Cx,
    tmfc: &str,
    tmefs: &[String],
    day: &str,
) -> Res<(Option<Vec<f64>>, Vec<String>, usize)> {
    let mut hours = Vec::new();
    for t in tmefs {
        if day_of(t)? == day {
            hours.push(t.clone());
        }
    }
    let mut tot: Option<Vec<f64>> = None;
    let mut capped: Option<Vec<bool>> = None;
    for t in &hours {
        let Some(a) = cx.load("shrt", &format!("{tmfc}_{t}"))? else {
            continue;
        };
        let c: Vec<bool> = a.iter().map(|&x| x >= PCP_CAP - 1e-9).collect();
        capped = Some(match capped {
            None => c,
            Some(p) => p.iter().zip(&c).map(|(a, b)| *a || *b).collect(),
        });
        tot = Some(match tot {
            None => a,
            Some(s) => s.iter().zip(&a).map(|(x, y)| x + y).collect(),
        });
    }
    let n = capped.map_or(0, |c| c.iter().filter(|x| **x).count());
    Ok((tot, hours, n))
}

// ── 누적(acc) ─────────────────────────────────────────────────────────

/// 파이썬 판 gridview.valid_date. ASCII 가 아닌 8 · 10 글자는 Pass(유니코드 숫자를 파이썬이 읽는다).
pub(crate) fn valid_date(s: &str) -> Res<bool> {
    let n = s.chars().count();
    if !s.is_ascii() && (n == 8 || n == 10) {
        return Err(Pass.into());
    }
    Ok((n == 8 || n == 10) && fixed(s).is_some())
}

/// since 를 거른 것 — today · yesterday · 날짜(YYYYMMDD[HH]) 아니면 None
fn since_ok(v: Option<&Value>) -> Res<Option<String>> {
    Ok(match v {
        Some(Value::String(s)) if s == "today" || s == "yesterday" || valid_date(s)? => {
            Some(s.clone())
        }
        _ => None,
    })
}

/// 파이썬 `int(x)` — 설정의 acc_hours. 확실하지 않은 모양은 Pass.
fn py_int(v: &Value) -> Res<i64> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => Ok(i),
            (None, Some(f)) if f.is_finite() && f.abs() < 1e15 => Ok(f.trunc() as i64),
            _ => Err(Pass.into()),
        },
        _ => Err(Pass.into()),
    }
}

/// 파이썬 판 gridview.acc_window — 주지 않으면 지도 설정(강수 누적 카드의 구간)
fn acc_window(cx: &Cx, hours: Option<i64>, since: Option<&str>) -> Res<(i64, Option<String>)> {
    let mut since_v = since.map(|s| Value::String(s.to_owned()));
    let mut h = hours.unwrap_or(0);
    if hours.is_none() || since.is_none() {
        let st = cx.map()?;
        if hours.is_none() {
            h = match st.get("acc_hours") {
                Some(v) if pyval::truthy(v) => py_int(v)?,
                _ => 12,
            };
        }
        if since.is_none() {
            since_v = st.get("acc_from").cloned();
            if since_v.as_ref().and_then(Value::as_str) == Some("date") {
                since_v = st.get("acc_date").cloned();
            }
        }
    }
    Ok((h, since_ok(since_v.as_ref())?))
}

/// 파이썬 판 gridview.span_hours
fn span_hours(since: Option<&str>, end: NaiveDateTime, hours: i64) -> i64 {
    let midnight = end.date().and_hms_opt(0, 0, 0).unwrap_or(end);
    let d0 = match since {
        Some("today") => Some(midnight),
        Some("yesterday") => Some(midnight - Duration::days(1)),
        Some(s) => fixed(s),
        None => None,
    };
    let Some(d0) = d0 else {
        return hours.clamp(1, ACC_SPAN_MAX);
    };
    let cap = if matches!(since, Some("today" | "yesterday")) {
        48
    } else {
        ACC_SPAN_MAX
    };
    (end - d0).num_seconds().div_euclid(3600).min(cap).max(1)
}

/// 파이썬 판 gridview._acc_keys(test 거짓) — (구간 정시 키, 그중 받은 것)
fn acc_keys(cx: &Cx, hours: i64, since: Option<&str>) -> Res<(Vec<String>, Vec<String>)> {
    let ks: Vec<String> = cx
        .keys("obs60")?
        .into_iter()
        .filter(|k| k.ends_with("00"))
        .collect();
    let Some(last) = ks.last() else {
        return lookup("정시 60분 격자가 아직 없다");
    };
    let last = dt(last)?;
    let hours = span_hours(since, last, hours);
    let want: Vec<String> = (0..hours)
        .rev()
        .map(|h| key_of(last - Duration::hours(h)))
        .collect();
    let have = want
        .iter()
        .filter(|k| cx.has("obs60", k))
        .cloned()
        .collect();
    Ok((want, have))
}

/// 파이썬 판 gridview._grid_tail_key — 정시 after 뒤 같은 날의 가장 최근 일강수 격자
fn grid_tail_key(cx: &Cx, after: &str) -> Res<Option<String>> {
    let day = pyval::head(after, 8);
    let ks: Vec<String> = cx
        .keys("obsday")?
        .into_iter()
        .filter(|k| pyval::head(k, 8) == day && k.as_str() > after)
        .collect();
    let midnight = after.get(8..) == Some("0000");
    if ks.is_empty() || (!midnight && !cx.has("obsday", after)) {
        return Ok(None);
    }
    Ok(ks.last().cloned())
}

/// 파이썬 판 gridview._grid_tail — 일강수 증분(음수는 0, 결측은 결측)
fn grid_tail(cx: &Cx, after: &str, key: &str) -> Res<Vec<f64>> {
    let cur = cx.load("obsday", key)?.or_pass()?;
    let base = if after.get(8..) == Some("0000") {
        None
    } else {
        Some(cx.load("obsday", after)?.or_pass()?)
    };
    Ok(cur
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let d = c - base.as_ref().map_or(0.0, |b| b[i]);
            if d.is_nan() { d } else { d.max(0.0) }
        })
        .collect())
}

struct AccSum {
    want: Vec<String>,
    have: Vec<String>,
    total: Vec<f64>,
    tail: Option<String>,
    tail_arr: Option<Vec<f64>>,
}

/// 파이썬 판 gridview.acc_sum(test 거짓) — 정시 60분 격자를 칸마다 더하고 '지금' 칸(일강수 증분)을 더한다.
/// 한 장씩 읽어 더한다(파이썬 판처럼 다 들고 있지 않는다 — 192장이면 240MB).
fn acc_sum(cx: &Cx, hours: i64, since: Option<&str>) -> Res<AccSum> {
    let (want, have) = acc_keys(cx, hours, since)?;
    acc_sum_of(cx, want, have)
}

fn acc_sum_of(cx: &Cx, want: Vec<String>, have: Vec<String>) -> Res<AccSum> {
    let last = want.last().or_pass()?.clone();
    let tk = grid_tail_key(cx, &last)?;
    let mut total: Option<Vec<f64>> = None;
    for k in want.iter().filter(|k| have.contains(k)) {
        let Some(a) = cx.load("obs60", k)? else {
            continue;
        };
        total = Some(match total {
            None => a,
            Some(t) => t.iter().zip(&a).map(|(x, y)| x + y).collect(),
        });
    }
    let Some(mut total) = total else {
        return lookup("이 구간에 받은 정시 격자가 없다");
    };
    let tail_arr = match &tk {
        Some(k) => Some(grid_tail(cx, &last, k)?),
        None => None,
    };
    if let Some(t) = &tail_arr {
        for (x, &y) in total.iter_mut().zip(t) {
            if y.is_finite() {
                *x += y;
            }
        }
    }
    Ok(AccSum {
        want,
        have,
        total,
        tail: tk,
        tail_arr,
    })
}

/// 파이썬 판 gridview.siguns_of — 'all' 은 경남 전부. 모르는 시군 · 18곳 넘음은 Lookup.
fn siguns_of(sigun: Option<&str>) -> Res<Vec<String>> {
    let Some(s) = truthy_str(sigun) else {
        return Ok(Vec::new());
    };
    // str.strip() 과 trim() 이 다르게 볼 수 있는 제어 글자는 파이썬 판이
    if s.chars().any(char::is_control) {
        return Err(Pass.into());
    }
    let gn = GEO.gn_names();
    if s == "all" {
        return Ok(gn);
    }
    let names: Vec<&str> = s
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .collect();
    let bad: Vec<&str> = names
        .iter()
        .copied()
        .filter(|x| !gn.iter().any(|g| g == x))
        .collect();
    if !bad.is_empty() {
        return lookup(format!("모르는 시군: {}", bad.join(", ")));
    }
    let mut out: Vec<String> = Vec::new();
    for n in names {
        if !out.iter().any(|o| o == n) {
            out.push(n.to_owned());
        }
    }
    if out.len() > 18 {
        return lookup("시군은 18곳까지");
    }
    Ok(out)
}

/// 파이썬 판 gridview.acc(test 거짓) — 격자 누적 표
fn acc(cx: &Cx, hours: i64, sigun: Option<&str>, since: Option<&str>) -> Res<Value> {
    let (want, have) = acc_keys(cx, hours, since)?;
    let n_want = want.len();
    let missing = n_want - have.len();
    let s = acc_sum_of(cx, want, have)?;
    let last = s.want.last().or_pass()?.clone();
    let mut keys = s.want.clone();
    let mut h1 = None;
    if let Some(t) = &s.tail {
        keys.push(t.clone());
        if cx.has("obs60", t) {
            // 파이썬 판은 표를 (받은 정시들 · 지금 칸)으로 기억한다 — 60분 격자가 일강수 격자보다 늦게 왔으면
            // 그 전에 기억한 표(h1 없음)를 낼 수 있어 넘긴다
            let mtime = |store: &str| {
                std::fs::metadata(cx.root.join(store).join(format!("{t}.u16.gz")))
                    .and_then(|m| m.modified())
            };
            if !crate::nopy::on() && mtime("obs60")? > mtime("obsday")? {
                return Err(Pass.into());
            }
            h1 = Some(cx.load("obs60", t)?.or_pass()?);
        }
    }
    let sg = match truthy_str(sigun) {
        Some(_) => Some(siguns_of(sigun)?),
        None => None,
    };
    let (mut rows, cells) = gridnum::acc_table(&s.total, keys.len(), sg.as_deref(), h1.as_deref());
    // 줄마다 그 칸의 매시 값 — 한 장씩 다시 읽어 채운다
    let mut fill = |fi: usize, f: &[f64]| {
        for (row, cell) in rows.iter_mut().zip(&cells) {
            if let Some(i) = cell
                && f[*i].is_finite()
            {
                row["d"][fi] = json!(round_n(f[*i], 1));
            }
        }
    };
    if cells.iter().any(Option::is_some) {
        for (fi, k) in s.want.iter().enumerate() {
            if s.have.contains(k)
                && let Some(f) = cx.load("obs60", k)?
            {
                fill(fi, &f);
            }
        }
        if let Some(t) = &s.tail_arr {
            fill(s.want.len(), t);
        }
    }
    let mut src = "기상청 고해상도 격자(500m) · 매시 60분 합".to_owned();
    if let Some(t) = &s.tail {
        src += &format!(
            " + {}:00~{}:{}(일강수 차)",
            last.get(8..10).unwrap_or(""),
            t.get(8..10).or_pass()?,
            t.get(10..12).or_pass()?
        );
    }
    let mut out = json!({"basis": "grid", "hours": n_want, "frames": keys,
        "tm": s.tail.clone().unwrap_or(last), "sigun": sigun, "missing": missing, "test": false,
        "src": src, "rows": rows});
    if let Some(t) = &s.tail {
        out["tail"] = json!(t);
    }
    Ok(out)
}

// ── 관측소 ────────────────────────────────────────────────────────────

/// 파이썬 판 gridview._kma_gn_base — 기상청 AWS + 경남 AWS 자리(key = 비활성 열쇠)
fn kma_gn_base() -> Res<Vec<Map<String, Value>>> {
    let mut out = Vec::new();
    for s in STATIONS["stations"].as_array().or_pass()? {
        let mut b = Map::new();
        for k in ["stn", "name", "sigun", "x", "y", "ht"] {
            b.insert(k.into(), s.get(k).or_pass()?.clone());
        }
        b.insert("org".into(), json!("kma"));
        out.push(b);
    }
    out.extend(
        sites::gn_sites()
            .iter()
            .filter_map(|s| s.as_object().cloned()),
    );
    for b in &mut out {
        let t = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or_default();
        let key = sites::off_key(t("stn"), t("name"), t("sigun"), t("org"));
        b.insert("key".into(), json!(key));
    }
    Ok(out)
}

fn stn_of(b: &Map<String, Value>) -> &str {
    b.get("stn").and_then(Value::as_str).unwrap_or_default()
}

/// 파이썬 판 gridview._mark_off — 한 곳씩 끈 지점은 q 'off'. 내부망 밖의 경남 지점은 값을 비워 'none' —
/// 행망 PC 가 이 답을 받아 제 스방으로 채운다(fill_gn 은 'off' 를 건너뛴다). 화면은 밖에서는 그 점을 그리지 않는다(setting.gn_off)
fn mark_off(cx: &Cx, mut rows: Vec<Map<String, Value>>) -> Res<Vec<Map<String, Value>>> {
    let off = cx.off()?;
    for r in &mut rows {
        let Some(k) = r.get("key").and_then(Value::as_str) else {
            continue;
        };
        if off.one(k) {
            r.insert("q".into(), json!("off"));
        } else if off.gn_out(k) {
            r.insert("v".into(), Value::Null);
            r.insert("q".into(), json!("none"));
        }
    }
    Ok(rows)
}

fn with(b: &Map<String, Value>, more: Vec<(&str, Value)>) -> Map<String, Value> {
    let mut r = b.clone();
    for (k, v) in more {
        r.insert(k.into(), v);
    }
    r
}

/// 강수량 칸 — REAL · NULL 만(글자면 파이썬 판이 비교하다 500, 정수는 REAL 칸에 들 수 없다)
fn real(v: ValueRef<'_>) -> Res<Option<f64>> {
    match v {
        ValueRef::Null => Ok(None),
        ValueRef::Real(f) if f.is_finite() => Ok(Some(f)),
        _ => Err(Pass.into()),
    }
}

fn text(v: ValueRef<'_>) -> Res<String> {
    match v {
        ValueRef::Text(t) => Ok(std::str::from_utf8(t)?.to_owned()),
        _ => Err(Pass.into()),
    }
}

fn opt_text(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Text(t) => std::str::from_utf8(t).ok().map(str::to_owned),
        _ => None,
    }
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// 파이썬 판 gridview._gn_hourly — 경남 AWS 정시 강수량(스방 칸을 기상청 칸으로 한 칸 밀어 목록 지점에 짝짓는다)
fn gn_hourly(cx: &Cx, want: &[String]) -> Res<HashMap<String, Vec<Option<f64>>>> {
    let mut gk: HashMap<(String, String), String> = HashMap::new();
    for s in sites::gn_sites() {
        let t = |k: &str| s[k].as_str().unwrap_or_default().to_owned();
        gk.insert((t("sigun"), t("name")), t("stn"));
    }
    let kma: HashSet<&str> = STATIONS["stations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["stn"].as_str())
        .collect();
    let back = want
        .iter()
        .map(|k| {
            Ok((dt12(k)? - Duration::hours(1))
                .format("%Y-%m-%d %H:00")
                .to_string())
        })
        .collect::<Res<Vec<String>>>()?;
    let mut st = cx.con.prepare(&format!(
        "SELECT stn, name, sigun, tm, mm FROM bangjae_hourly WHERE tm IN ({})",
        placeholders(back.len())
    ))?;
    let mut rows = st.query(rusqlite::params_from_iter(back.iter()))?;
    let mut out: HashMap<String, Vec<Option<f64>>> = HashMap::new();
    while let Some(r) = rows.next()? {
        let stn = text(r.get_ref(0)?)?;
        if kma.contains(stn.as_str()) {
            continue;
        }
        let (name, sigun) = (text(r.get_ref(1)?)?, text(r.get_ref(2)?)?);
        let Some(a) = sites::aws_site(&name, &sites::sigun_of(&stn, &sigun), false) else {
            continue;
        };
        if a["org"].as_str() != Some("gn") {
            continue;
        }
        let key = (
            a["sigun"].as_str().unwrap_or_default().to_owned(),
            a["name"].as_str().unwrap_or_default().to_owned(),
        );
        if let Some(g) = gk.get(&key) {
            let v = real(r.get_ref(4)?)?;
            out.entry(g.clone())
                .or_default()
                .push(v.filter(|v| *v >= 0.0));
        }
    }
    Ok(out)
}

/// 받는 곳 모드(행망 PC, origin.rs) — 서버가 준 `/api/grid/stations` 답의 경남 AWS 줄(org gn)을 이 PC 스방 표로 채운다.
/// 서버(gisang.day)는 스방(내부망)에 못 닿아 그 줄이 늘 'none' 이다. 정시 칸 = 답의 `from` 부터 src 의 'N시간 합' 만큼
/// (station_sums 와 같은 want). 경남 AWS 는 매분 자료가 없어 정시 칸만 — 진행 중 칸은 기상청 줄에만 붙는다.
/// 'AWS 1시간'(aws60 — `from` 없음): 정시를 골랐으면 그 1시간, '지금'(매분 칸 HH:MM)이면 경남은 직전 정시 1시간(HH:00)으로
/// 채우고 src 에 그렇게 적는다(기상청은 직전 60분 매분).
/// 채운 줄이 하나라도 있으면 true. 칸을 못 읽으면(모양이 다름) 아무것도 바꾸지 않는다
pub(crate) fn fill_gn(con: &Connection, v: &mut Value) -> anyhow::Result<bool> {
    let src = v["src"].as_str().unwrap_or_default().to_owned();
    let tm = v["tm"].as_str().and_then(|t| dt12(t).ok());
    let live = v["live"].as_str().is_some_and(|l| !l.is_empty());
    let hour_only = v.get("from").is_none_or(Value::is_null);
    let (from, n) = if hour_only {
        // aws60 — 정시면 그 시각, 매분 칸이면 그 앞 정시(그 시까지 끝난 1시간)
        let Some(t) = tm else {
            return Ok(false);
        };
        (t - Duration::minutes(i64::from(t.minute())), 1)
    } else {
        let Some(from) = v["from"].as_str().and_then(|f| dt12(f).ok()) else {
            return Ok(false);
        };
        let n = src
            .split("시간 합")
            .next()
            .and_then(|h| h.rsplit(' ').next())
            .and_then(|h| h.parse::<i64>().ok())
            // 기상청 값이 하나도 없어 src 가 빈 답 — 진행 중 칸이 없으면 from ~ tm 정시 수
            .or_else(|| {
                (!live)
                    .then(|| tm.map(|t| (t - from).num_hours() + 1))
                    .flatten()
            });
        let Some(n) = n.filter(|n| (1..=24 * 40).contains(n)) else {
            return Ok(false);
        };
        (from, n)
    };
    let want: Vec<String> = (0..n)
        .map(|i| (from + Duration::hours(i)).format("%Y%m%d%H%M").to_string())
        .collect();
    let cx = Cx::new(FsPath::new(""), con);
    let gn = gn_hourly(&cx, &want)?;
    if gn.is_empty() {
        return Ok(false);
    }
    let mut any = false;
    for r in v["rows"].as_array_mut().into_iter().flatten() {
        if r["org"].as_str() != Some("gn") || r["q"].as_str() == Some("off") {
            continue;
        }
        let Some(got) = r["stn"].as_str().and_then(|s| gn.get(s)) else {
            continue;
        };
        let ok: Vec<f64> = got.iter().flatten().copied().collect();
        if ok.is_empty() {
            r["v"] = Value::Null;
            r["q"] = json!("missing");
        } else {
            r["v"] = json!(round_n(py::sum(ok.iter().copied()), 1));
            r["q"] = json!(if ok.len() as i64 == n { "ok" } else { "part" });
            r["miss"] = json!(n - ok.len() as i64);
        }
        any = true;
    }
    if any && hour_only && tm != Some(from) {
        // aws60 '지금' — 기상청 매분 60분 + 경남 직전 정시 1시간
        let head = src.split(" — ").next().unwrap_or_default();
        v["src"] = json!(format!(
            "{head} — 경남 AWS 는 직전 정시 {}시 1시간(스방 · 이 PC)",
            from.format("%H")
        ));
    } else if any && src.is_empty() {
        v["src"] = json!(format!("경남 AWS(스방 · 이 PC) {n}시간 합"));
    } else if any && !src.contains("경남 AWS") {
        v["src"] = json!(src.replacen(
            "기상청 정시자료",
            "기상청 정시자료 + 경남 AWS(스방 · 이 PC)",
            1
        ));
    }
    Ok(any)
}

/// 파이썬 판 gridview._station_sums — 정시들(want)의 관측소 정시 강수량 합(+ '지금' 칸 tail)
fn station_sums(
    cx: &Cx,
    want: &[String],
    base: &[Map<String, Value>],
    tail: Option<&Tail>,
    live: Option<&str>,
) -> Res<Map<String, Value>> {
    let tms = want
        .iter()
        .map(|k| minute_key(k))
        .collect::<Res<Vec<_>>>()?;
    let mut vals: HashMap<String, Vec<Option<f64>>> = HashMap::new();
    {
        let mut st = cx.con.prepare(&format!(
            "SELECT stn, tm, rn_hr1, quality FROM obs_hourly WHERE tm IN ({})",
            placeholders(tms.len())
        ))?;
        let mut rows = st.query(rusqlite::params_from_iter(tms.iter()))?;
        while let Some(r) = rows.next()? {
            let stn = text(r.get_ref(0)?)?;
            let v = real(r.get_ref(2)?)?;
            let ok = opt_text(r.get_ref(3)?).as_deref() == Some("ok");
            vals.entry(stn)
                .or_default()
                .push(v.filter(|v| *v >= 0.0 && ok));
        }
    }
    let gn = gn_hourly(cx, want)?;
    let has_gn = !gn.is_empty();
    vals.extend(gn);
    let empty = HashMap::new();
    let tail = tail.unwrap_or(&empty);
    let mut rows = Vec::new();
    for b in base {
        let stn = stn_of(b);
        let mut got = vals.get(stn).cloned().unwrap_or_default();
        let mut n = want.len();
        if let Some(t) = tail.get(stn) {
            got.push(*t);
            n += 1;
        }
        if got.is_empty() {
            rows.push(with(b, vec![("v", Value::Null), ("q", json!("none"))]));
            continue;
        }
        let ok: Vec<f64> = got.iter().flatten().copied().collect();
        if ok.is_empty() {
            rows.push(with(b, vec![("v", Value::Null), ("q", json!("missing"))]));
        } else {
            rows.push(with(
                b,
                vec![
                    ("v", json!(round_n(py::sum(ok.iter().copied()), 1))),
                    ("q", json!(if ok.len() == n { "ok" } else { "part" })),
                    ("miss", json!(n - ok.len())),
                ],
            ));
        }
    }
    let last = want.last().or_pass()?;
    let mut src = if vals.is_empty() {
        String::new()
    } else {
        format!(
            "기상청 정시자료{} {}시간 합",
            if has_gn { " + 경남 AWS(스방)" } else { "" },
            want.len()
        )
    };
    let live = live.filter(|_| !tail.is_empty());
    if let Some(l) = live {
        src += &format!(
            " + {}:00~{}:{}(매분)",
            last.get(8..10).or_pass()?,
            l.get(8..10).or_pass()?,
            l.get(10..12).or_pass()?
        );
    }
    let mut out = fields(vec![
        ("tm", json!(live.unwrap_or(last))),
        ("from", json!(want[0])),
        (
            "status",
            json!(if !vals.is_empty() || !tail.is_empty() {
                "ok"
            } else {
                "none"
            }),
        ),
        ("src", json!(src)),
        ("rows", json!(mark_off(cx, rows)?)),
    ]);
    if let Some(l) = live {
        out.insert("live".into(), json!(l));
    }
    Ok(out)
}

/// 파이썬 판 gridview.live_minute — AWS 실시간 감시를 켰고 매분자료가 정시 after 보다 늦고 90분 안이면 그 분
fn live_minute(cx: &Cx, after: Option<&str>) -> Res<Option<String>> {
    if !cx.map()?.get("aws_live").is_some_and(pyval::truthy) {
        return Ok(None);
    }
    let tm: Option<String> = cx
        .con
        .query_row(
            "SELECT MAX(tm) AS tm FROM obs_minute WHERE quality='ok'",
            [],
            |r| {
                Ok(match r.get_ref(0)? {
                    ValueRef::Null => Ok(None),
                    ValueRef::Text(t) => std::str::from_utf8(t)
                        .map(|s| Some(s.to_owned()))
                        .map_err(|_| ()),
                    _ => Err(()),
                })
            },
        )?
        .map_err(|()| Pass)?;
    let Some(tm) = tm.filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let k = tm.replace(['-', ' ', ':'], "");
    if let Some(a) = truthy_str(after)
        && k.as_str() <= a
    {
        return Ok(None);
    }
    Ok((cx.now - dt(&k)? <= Duration::minutes(LIVE_MAX_MIN)).then_some(k))
}

/// 파이썬 판 queries.minute_tail(at 을 준 것) — 정시 after 뒤 그 매분까지 지점마다 RN_DAY 증분
fn minute_tail(cx: &Cx, after: &str, at: &str) -> Res<Option<Tail>> {
    if at <= after {
        return Ok(None);
    }
    let mut base_day: HashMap<String, f64> = HashMap::new();
    {
        let mut st = cx
            .con
            .prepare("SELECT stn, rn_day FROM obs_hourly WHERE tm=? AND quality='ok'")?;
        let mut rows = st.query([after])?;
        while let Some(r) = rows.next()? {
            if let Some(v) = real(r.get_ref(1)?)? {
                base_day.insert(text(r.get_ref(0)?)?, v);
            }
        }
        let mut st = cx
            .con
            .prepare("SELECT stn, rn_day FROM obs_minute WHERE tm=? AND quality='ok'")?;
        let mut rows = st.query([format!("{}00", pyval::head(after, 14))])?;
        while let Some(r) = rows.next()? {
            if let Some(v) = real(r.get_ref(1)?)? {
                base_day.entry(text(r.get_ref(0)?)?).or_insert(v);
            }
        }
    }
    let mut tail = HashMap::new();
    let mut st = cx
        .con
        .prepare("SELECT stn, rn_day, rn_60m, quality FROM obs_minute WHERE tm=?")?;
    let mut rows = st.query([at])?;
    while let Some(r) = rows.next()? {
        let stn = text(r.get_ref(0)?)?;
        let cur = real(r.get_ref(1)?)?;
        let ok = opt_text(r.get_ref(3)?).as_deref() == Some("ok");
        let v = match (ok, base_day.get(&stn), cur) {
            (true, Some(&b), Some(c)) if c >= b => Some(round_n(c - b, 1)),
            _ => None,
        };
        tail.insert(stn, v);
    }
    Ok(Some(tail))
}

/// 파이썬 판 gridview._acc_tail — 정시 after 뒤 ~ '지금'(또는 at) 지점마다 온 비
fn acc_tail(
    cx: &Cx,
    after: &str,
    base: &[Map<String, Value>],
    at: Option<String>,
) -> Res<(Option<String>, Tail)> {
    let live = match at {
        Some(a) => Some(a),
        None => live_minute(cx, Some(after))?,
    };
    let Some(live) = live.filter(|l| l.as_str() > after) else {
        return Ok((None, HashMap::new()));
    };
    let Some(mut out) = minute_tail(cx, &minute_key(after)?, &minute_key(&live)?)? else {
        return Ok((None, HashMap::new()));
    };
    let (t0, t1) = (dt(after)?, floor_hour(dt(&live)?));
    let mut keys = Vec::new();
    let mut t = t0;
    while t <= t1 {
        keys.push(key_of(t + Duration::hours(1)));
        t += Duration::hours(1);
    }
    let gn = gn_hourly(cx, &keys)?;
    if !gn.is_empty() {
        for b in base {
            let stn = stn_of(b);
            if b.get("org").and_then(Value::as_str) == Some("gn") || stn.starts_with('G') {
                let got: Vec<f64> = gn
                    .get(stn)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .copied()
                    .collect();
                out.insert(
                    stn.to_owned(),
                    (!got.is_empty()).then(|| round_n(py::sum(got), 1)),
                );
            }
        }
    }
    Ok((Some(live), out))
}

enum Upto {
    Minute,
    Grid,
    Key(String),
}

/// 파이썬 판 gridview._acc_station_values — 누적 층의 관측소 값
fn acc_station_values(
    cx: &Cx,
    hours: i64,
    since: Option<&str>,
    base: &[Map<String, Value>],
    upto: Upto,
) -> Res<Map<String, Value>> {
    let (want, _) = acc_keys(cx, hours, since)?;
    let last = want.last().or_pass()?.clone();
    let minute = matches!(upto, Upto::Minute);
    let at = match upto {
        Upto::Grid => grid_tail_key(cx, &last)?,
        Upto::Key(k) => Some(k),
        Upto::Minute => None,
    };
    let (lv, tail) = if minute || at.as_ref().is_some_and(|a| *a > last) {
        acc_tail(cx, &last, base, at)?
    } else {
        (None, HashMap::new())
    };
    station_sums(cx, &want, base, lv.as_ref().map(|_| &tail), lv.as_deref())
}

/// 파이썬 판 gridview._minute_values — AWS 1시간 '지금' 칸(기상청 매분자료 직전 60분)
fn minute_values(cx: &Cx, tm: &str, base: &[Map<String, Value>]) -> Res<Map<String, Value>> {
    let mut got: Tail = HashMap::new();
    let mut st = cx
        .con
        .prepare("SELECT stn, rn_60m, quality FROM obs_minute WHERE tm=?")?;
    let mut q = st.query([minute_key(tm)?])?;
    while let Some(r) = q.next()? {
        let v = real(r.get_ref(1)?)?;
        let ok = opt_text(r.get_ref(2)?).as_deref() == Some("ok");
        got.insert(text(r.get_ref(0)?)?, v.filter(|_| ok));
    }
    let rows = base
        .iter()
        .map(|b| match got.get(stn_of(b)) {
            None => with(b, vec![("v", Value::Null), ("q", json!("none"))]),
            Some(v) => {
                let v = v.filter(|v| *v >= 0.0);
                with(
                    b,
                    vec![
                        ("v", json!(v.map(|v| round_n(v, 1)))),
                        ("q", json!(if v.is_some() { "ok" } else { "missing" })),
                    ],
                )
            }
        })
        .collect();
    let src = if got.is_empty() {
        String::new()
    } else {
        format!(
            "기상청 매분자료 {}:{} · 직전 60분 — 경남 AWS 는 정시 자료라 정시 칸에만",
            &tm[8..10],
            &tm[10..12]
        )
    };
    Ok(fields(vec![
        ("tm", json!(tm)),
        ("status", json!(if got.is_empty() { "none" } else { "ok" })),
        ("live", json!(tm)),
        ("src", json!(src)),
        ("rows", json!(mark_off(cx, rows)?)),
    ]))
}

/// 관측소 값이 하나라도 든 정시인가(파이썬 판 _hour_pts 가 비지 않음)
fn hour_has_pts(cx: &Cx, k: &str, base: &[Map<String, Value>]) -> Res<bool> {
    let st = station_sums(cx, &[k.to_owned()], base, None, None)?;
    Ok(st["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|r| matches!(r["q"].as_str(), Some("ok" | "part")) && !r["v"].is_null()))
}

/// 파이썬 판 gridview.aws_hour_latest — 관측소 값이 든 가장 최근 정시(최근 넷까지)
fn aws_hour_latest(cx: &Cx, base: &[Map<String, Value>]) -> Res<Option<String>> {
    let ks: Vec<String> = cx
        .keys("obs60")?
        .into_iter()
        .filter(|k| k.ends_with("00"))
        .collect();
    for k in ks.iter().rev().take(4) {
        if hour_has_pts(cx, k, base)? {
            return Ok(Some(k.clone()));
        }
    }
    Ok(None)
}

const STN_VALUE: [(&str, &str, Option<&str>); 4] = [
    ("obs15", "rn_15m", None),
    ("obs60", "rn_60m", Some("rn_hr1")),
    ("obsday", "rn_day", Some("rn_day")),
    ("odam", "rn_60m", Some("rn_hr1")),
];

/// 파이썬 판 gridview.stations(사례 · 합성 아님)
fn stations(
    cx: &Cx,
    alt: Option<&Alt>,
    layer: &str,
    tm: Option<&str>,
    hours: Option<i64>,
    since: Option<&str>,
) -> Res<Value> {
    let st = &*STATIONS;
    let mut out = fields(vec![
        ("layer", json!(layer)),
        ("sites", st.get("source").or_pass()?.clone()),
        (
            "unsited",
            st.get("missing").cloned().unwrap_or_else(|| json!([])),
        ),
    ]);
    match alt {
        Some(Alt::Case(c)) => {
            // 사례에는 기상청 관측소만(그때 자료가 기상청뿐)
            let mut kma = Vec::new();
            for s in st["stations"].as_array().or_pass()? {
                let mut b = Map::new();
                for k in ["stn", "name", "sigun", "x", "y", "ht"] {
                    b.insert(k.into(), s.get(k).or_pass()?.clone());
                }
                b.insert("org".into(), json!("kma"));
                kma.push(b);
            }
            out.extend(case::stations(c, layer, tm, &kma)?);
            return Ok(Value::Object(out));
        }
        Some(Alt::Test) => {
            out.extend(synth::stations(cx, layer, truthy_str(tm))?);
            return Ok(Value::Object(out));
        }
        None => {}
    }
    let base = kma_gn_base()?;
    let kind = split(layer)?;
    let more = match kind {
        Kind::Acc | Kind::Aws => {
            let upto = match (kind, tm) {
                (Kind::Acc, _) => Upto::Grid,
                (_, Some(t)) if t.chars().count() == 12 && !t.is_ascii() => return Err(Pass.into()),
                (_, Some(t)) if t.len() == 12 && t.bytes().all(|b| b.is_ascii_digit()) => {
                    Upto::Key(t.to_owned())
                }
                _ => Upto::Minute,
            };
            let (h, s) = acc_window(cx, hours, since)?;
            acc_station_values(cx, h, s.as_deref(), &base, upto)?
        }
        Kind::Aws60 => {
            let tm = match truthy_str(tm) {
                Some(t) => t.to_owned(),
                None => {
                    let last = aws_hour_latest(cx, &base)?;
                    match live_minute(cx, last.as_deref())?.or(last) {
                        Some(t) => t,
                        None => return lookup("관측소 정시 강수량이 아직 없다"),
                    }
                }
            };
            // 시각 모양이 이상하면(파이썬 판은 읽어 보다 오류 · 빈 답) 파이썬 판이
            minute_key(&tm)?;
            let st = if tm.ends_with("00") {
                Some(station_sums(
                    cx,
                    std::slice::from_ref(&tm),
                    &base,
                    None,
                    None,
                )?)
            } else {
                None
            };
            let usable = st.as_ref().is_some_and(|s| {
                s["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| matches!(r["q"].as_str(), Some("ok" | "part")))
            });
            match st {
                Some(s) if usable => s,
                _ => minute_values(cx, &tm, &base)?,
            }
        }
        Kind::Vsrt(_) | Kind::Shrt(_) => fields(vec![
            ("tm", json!(tm)),
            ("status", json!("forecast")),
            ("src", json!("")),
            (
                "rows",
                json!(
                    base.iter()
                        .map(|b| with(b, vec![("v", Value::Null), ("q", Value::Null)]))
                        .collect::<Vec<_>>()
                ),
            ),
        ]),
        Kind::Obs(store) => {
            let tm = match truthy_str(tm) {
                Some(t) => t.to_owned(),
                None => frame(cx, kind, None, None, None)?.fields["tm"]
                    .as_str()
                    .or_pass()?
                    .to_owned(),
            };
            if tm.chars().count() != 12 || !tm.chars().all(|c| c.is_numeric()) {
                return lookup(format!("시각은 YYYYMMDDHHMI: {tm}"));
            }
            let key = minute_key(&tm)?;
            let (_, col, hcol) = STN_VALUE.iter().find(|(k, _, _)| *k == store).or_pass()?;
            let read = |table: &str, col: &str| -> Res<Vec<(String, Option<f64>)>> {
                let mut st = cx
                    .con
                    .prepare(&format!("SELECT stn, {col} FROM {table} WHERE tm=?"))?;
                let mut rows = st.query([&key])?;
                let mut out: Vec<(String, Option<f64>)> = Vec::new();
                while let Some(r) = rows.next()? {
                    let stn = text(r.get_ref(0)?)?;
                    let v = real(r.get_ref(1)?)?;
                    match out.iter_mut().find(|(s, _)| *s == stn) {
                        Some(slot) => slot.1 = v,
                        None => out.push((stn, v)),
                    }
                }
                Ok(out)
            };
            let mut got = read("obs_minute", col)?;
            let mut src = format!("기상청 매분자료 {}:{}", &tm[8..10], &tm[10..12]);
            if let Some(hcol) = hcol
                && !got.iter().any(|(_, v)| v.is_some())
                && &tm[10..12] == "00"
                && !(*hcol == "rn_day" && &tm[8..12] == "0000")
            {
                let hr = read("obs_hourly", hcol)?;
                if hr.iter().any(|(_, v)| v.is_some()) {
                    got = hr;
                    src = format!("기상청 정시자료 {}:00", &tm[8..10]);
                }
            }
            let rows = base
                .iter()
                .map(|b| match got.iter().find(|(s, _)| s == stn_of(b)) {
                    None => with(b, vec![("v", Value::Null), ("q", json!("none"))]),
                    Some((_, v)) => {
                        let v = v.filter(|v| *v >= 0.0);
                        with(
                            b,
                            vec![
                                ("v", json!(v.map(|v| round_n(v, 1)))),
                                ("q", json!(if v.is_some() { "ok" } else { "missing" })),
                            ],
                        )
                    }
                })
                .collect();
            fields(vec![
                ("tm", json!(tm)),
                ("status", json!(if got.is_empty() { "none" } else { "ok" })),
                (
                    "src",
                    json!(if got.is_empty() { String::new() } else { src }),
                ),
                ("rows", json!(mark_off(cx, rows)?)),
            ])
        }
    };
    out.extend(more);
    Ok(Value::Object(out))
}

// ── 재생 흐름(실황 · 격자) ─────────────────────────────────────────────

/// 파이썬 판 gridview.flow(src grid · test 거짓)
fn flow_live(cx: &Cx, hours: i64, step: i64) -> Res<Value> {
    let now = cx.now;
    let start = now - Duration::hours(hours);
    let ks = cx.keys("obs60")?;
    let mut frames: Vec<Value> = Vec::new();
    let last = ks.last().cloned();
    for k in &ks {
        let t = dt(k)?;
        let on_step = (i64::from(t.hour()) * 60 + i64::from(t.minute())) % step == 0;
        if start <= t && t <= now && (on_step || Some(k) == last.as_ref()) {
            frames.push(json!({"t": k, "kind": "obs", "layer": "obs60", "key": k}));
        }
    }
    let (tmfc, tmefs) = match grid::vsrt_run(&cx.keys("vsrt")?, None).or_pass()? {
        Some((t, efs)) => (Some(t), efs),
        None => (None, Vec::new()),
    };
    for (i, ef) in tmefs.iter().take(6).enumerate() {
        let n = i + 1;
        let tf = tmfc.as_deref().unwrap_or_default();
        frames.push(
            json!({"t": ef, "kind": "fcst", "layer": format!("vsrt+{n}"), "n": n,
            "key": format!("{tf}_{ef}"), "tmfc": tf}),
        );
    }
    let names = GEO.gn_names();
    let mut series: Vec<(String, Vec<Value>, Vec<Value>)> = names
        .iter()
        .chain(std::iter::once(&"경남".to_owned()))
        .map(|s| (s.clone(), Vec::new(), Vec::new()))
        .collect();
    for f in &frames {
        let (store, grid) = if f["kind"] == "obs" {
            ("obs60", Grid::Hr)
        } else {
            ("vsrt", Grid::Dfs)
        };
        let vals = match cx.load(store, f["key"].as_str().unwrap_or_default())? {
            Some(a) => gridnum::sigun_values(&gridnum::as_hr(grid, a)),
            None => Vec::new(),
        };
        for (s, mx, mean) in &mut series {
            let (a, b) = vals
                .iter()
                .find(|(n, _)| n == s)
                .map_or((None, None), |(_, v)| *v);
            mx.push(json!(a));
            mean.push(json!(b));
        }
    }
    let total = series.pop().or_pass()?;
    Ok(json!({
        "now": key_of(now), "start": key_of(start), "hours": hours, "step": step, "src": "grid",
        "tmfc": tmfc, "frames": frames,
        "series": series.into_iter().map(|(s, mx, mean)| json!({"sigun": s, "max": mx, "mean": mean})).collect::<Vec<_>>(),
        "total": {"max": total.1, "mean": total.2},
    }))
}

// ── 목록 · 지연(meta) ─────────────────────────────────────────────────

/// 파이썬 판 collectors.shortfc.base_of — 지금 받을 수 있는 가장 최근 단기 발표시각
fn base_of(now: NaiveDateTime) -> NaiveDateTime {
    const BASES: [u32; 8] = [2, 5, 8, 11, 14, 17, 20, 23];
    let t = now - Duration::minutes(20);
    for d in 0..2 {
        let day = floor_hour(t - Duration::days(d));
        for h in BASES.iter().rev() {
            if let Some(b) = day.with_hour(*h)
                && b <= t
            {
                return b;
            }
        }
    }
    t
}

/// 파이썬 판 gridview.meta
fn meta(cx: &Cx) -> Res<Value> {
    let now = cx.now;
    let map = cx.map()?;
    let base = kma_gn_base()?;
    let mut out = Vec::new();
    for info in VIEW["layers"].as_array().or_pass()? {
        let mut row = info.as_object().or_pass()?.clone();
        let id = row["id"].as_str().or_pass()?.to_owned();
        let stale_min = row.get("stale_min").and_then(Value::as_f64);
        let mut set = |k: &str, v: Value| {
            row.insert(k.into(), v);
        };
        let age_of = |k: Option<&str>| -> Res<Option<f64>> {
            k.map(|k| Ok(minutes(now - dt(k)?))).transpose()
        };
        let age = match id.as_str() {
            "vsrt" => {
                let (tmfc, tmefs) = match grid::vsrt_run(&cx.keys("vsrt")?, None).or_pass()? {
                    Some((t, efs)) => (Some(t), efs),
                    None => (None, Vec::new()),
                };
                set("tmfc", json!(tmfc));
                set("tmefs", json!(tmefs));
                set("tm", json!(tmfc));
                age_of(tmfc.as_deref())?
            }
            "aws60" => {
                let last = aws_hour_latest(cx, &base)?;
                let k = live_minute(cx, last.as_deref())?.or_else(|| last.clone());
                set("tm", json!(k));
                set("live", json!(k.is_some() && k != last));
                age_of(k.as_deref())?
            }
            "acc" | "aws" => {
                let ks: Vec<String> = cx
                    .keys("obs60")?
                    .into_iter()
                    .filter(|k| k.ends_with("00"))
                    .collect();
                let live = match ks.last() {
                    Some(l) if id == "aws" => live_minute(cx, Some(l))?,
                    Some(l) => grid_tail_key(cx, l)?,
                    None => None,
                };
                set("tm", json!(live.clone().or_else(|| ks.last().cloned())));
                set("frames", json!(ks.len()));
                set("live", json!(live.is_some()));
                age_of(ks.last().map(String::as_str))?
            }
            "shrt_today" | "shrt_tomorrow" => {
                match frame(cx, Kind::Shrt(id == "shrt_today"), None, None, None) {
                    Ok(fr) => {
                        let tmfc = fr.fields["tmfc"].as_str().or_pass()?.to_owned();
                        set("tmfc", json!(tmfc));
                        set("tm", json!(tmfc));
                        set("day", fr.fields["tm"].clone());
                        set("hours", fr.fields["hours"].clone());
                        set("capped", fr.fields["capped"].clone());
                        set(
                            "behind",
                            json!(dt(&tmfc)? < base_of(now - Duration::minutes(30))),
                        );
                    }
                    Err(e) => {
                        let msg = e.downcast::<Lookup>()?.0;
                        set("tm", Value::Null);
                        set("error", json!(msg));
                    }
                }
                None
            }
            kind => {
                let ks = cx.keys(kind)?;
                set("tm", json!(ks.last()));
                set("frames", json!(ks.len()));
                age_of(ks.last().map(String::as_str))?
            }
        };
        row.insert("age_min".into(), json!(age.map(|a| round_n(a, 1))));
        let stale = if id.starts_with("shrt_") {
            if row.get("tm").is_some_and(pyval::truthy) {
                json!(row.get("behind").is_some_and(pyval::truthy))
            } else {
                Value::Null
            }
        } else {
            match (age, stale_min) {
                (Some(a), Some(s)) => json!(a > s),
                (None, _) => Value::Null,
                (Some(_), None) => return Err(Pass.into()),
            }
        };
        row.insert("stale".into(), stale);
        out.push(Value::Object(row));
    }
    let mut status = Map::new();
    let mut st = cx.con.prepare(
        "SELECT kind, ok_at, tried_at, ok, detail FROM collect_log \
         WHERE kind IN ('grid','odam','forecast','short')",
    )?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let cell = |i: usize| -> Res<Value> { pyval::cell(r.get_ref(i)?).or_pass() };
        let ok = match r.get_ref(3)? {
            ValueRef::Null => false,
            ValueRef::Integer(i) => i != 0,
            ValueRef::Real(f) => f != 0.0,
            ValueRef::Text(t) | ValueRef::Blob(t) => !t.is_empty(),
        };
        status.insert(
            text(r.get_ref(0)?)?,
            json!({"ok_at": cell(1)?, "tried_at": cell(2)?, "ok": ok, "detail": cell(4)?}),
        );
    }
    let g = &GEO.raw;
    let mut proj = Map::new();
    for k in [
        "xo", "yo", "grid_m", "slat1", "slat2", "olon", "olat", "ellps",
    ] {
        proj.insert(k.into(), g["hr"].get(k).or_pass()?.clone());
    }
    Ok(json!({
        "now": key_of(now),
        "grids": {"hr": g["hr"]["bbox"], "dfs": g["dfs"]["bbox"], "dfs_to_hr": g["dfs_to_hr"], "proj": proj},
        "layers": out, "collect": status, "setting": with_gn(map),
    }))
}

// ── 쿼리 · 처리기 ─────────────────────────────────────────────────────

/// 화면이 경남 AWS 를 그리나 — 저장된 값이 아니라 내부망인지로(sites::gn_out)
fn with_gn(mut map: Map<String, Value>) -> Map<String, Value> {
    map.insert("gn_off".into(), json!(sites::gn_out()));
    map
}

/// 실황 대신 — 재현 사례 · 합성 격자(파이썬 판 없이만)
#[derive(Clone)]
enum Alt {
    Case(String),
    Test,
}

/// 한 장 — 실황 · 사례 · 합성
fn frame_of(
    cx: &Cx,
    alt: Option<&Alt>,
    layer: &str,
    tm: Option<&str>,
    hours: Option<i64>,
    since: Option<&str>,
) -> Res<Frame> {
    match alt {
        Some(Alt::Case(c)) => case::frame(c, layer, tm),
        Some(Alt::Test) => synth::frame(cx, split(layer)?, truthy_str(tm), hours, since),
        None => frame(cx, split(layer)?, tm, hours, since),
    }
}

/// 쿼리 — 파이썬 판(FastAPI)이 같은 값으로 읽을 것만. 422 · 애매한 것은 None.
struct Q(HashMap<&'static str, String>);

impl Q {
    fn parse(query: Option<&str>, known: &[&'static str]) -> Option<Self> {
        query::params(query, known).map(Self)
    }

    fn get(&self, k: &str) -> Option<&str> {
        self.0.get(k).map(String::as_str)
    }

    /// 파이썬 판 없이(GN_NO_PYTHON)만 — 재현 사례(case 가 빈 글이 아님)가 먼저, 그다음 합성(test 참)
    fn alt(&self) -> Option<Alt> {
        if !crate::nopy::on() {
            return None;
        }
        if let Some(c) = truthy_str(self.get("case")) {
            return Some(Alt::Case(c.to_owned()));
        }
        (self.get("test").and_then(grid::boolean) == Some(true)).then_some(Alt::Test)
    }

    /// 평범한 실황이거나 Rust 가 사례 · 합성을 맡을 때
    fn ours(&self) -> bool {
        self.plain() || self.alt().is_some()
    }

    /// test 가 거짓 · case 가 비었을 때만(합성 격자 · 재현 사례는 파이썬 판이)
    fn plain(&self) -> bool {
        self.get("test")
            .is_none_or(|t| grid::boolean(t) == Some(false))
            && truthy_str(self.get("case")).is_none()
    }

    /// 정수 lo..=hi(없으면 None). 모양이 다르거나 범위 밖이면 Err.
    fn int(&self, k: &str, lo: i64, hi: i64) -> Result<Option<i64>, ()> {
        match self.0.get(k) {
            None => Ok(None),
            v => query::int(v, 0, lo, hi).map(Some).ok_or(()),
        }
    }

    /// since — 파이썬 판 패턴(`hours` 를 받는 경로만 hours)
    fn since(&self, with_hours: bool) -> Result<Option<&str>, ()> {
        match self.get("since") {
            None => Ok(None),
            Some(s)
                if s == "today"
                    || s == "yesterday"
                    || (with_hours && s == "hours")
                    || ((s.len() == 8 || s.len() == 10)
                        && s.bytes().all(|b| b.is_ascii_digit())) =>
            {
                Ok(Some(s))
            }
            Some(_) => Err(()),
        }
    }
}

async fn run<F>(app: AppState, peer: SocketAddr, req: Request, make: F) -> Response
where
    F: FnOnce(&Cx) -> Res<Response> + Send + 'static,
{
    ported::read(app, peer, req, move |db, con| {
        let cx = Cx::new(&db.cache, con);
        answer(make(&cx))
    })
    .await
}

/// 상황판단(`situation`)이 파이썬 판처럼 '이 서버에 묻던' 격자 값 — 넘길 것(Pass)이면 Err, 파이썬 판 404(LookupError)면 Ok(None).
pub(crate) struct Asked;

impl Asked {
    fn of(r: Res<Value>) -> anyhow::Result<Option<Value>> {
        match r {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.is::<Lookup>() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// GET /api/ai/emdwin?basis=grid
    pub(crate) fn emdwin(cache: &FsPath, con: &Connection) -> anyhow::Result<Option<Value>> {
        Self::of(emdwin::emd_windows(&Cx::new(cache, con), "grid", None))
    }

    /// GET /api/ai/emdwin?basis=…&pts=… — 파이썬 판 없이(GN_NO_PYTHON) 판정이 그 자리에서 센다(AWS 면 IDW · 지구 자리)
    pub(crate) fn emdwin_with(
        cache: &FsPath,
        con: &Connection,
        basis: &str,
        points: Option<&[(String, (f64, f64))]>,
    ) -> anyhow::Result<Option<Value>> {
        Self::of(emdwin::emd_windows(&Cx::new(cache, con), basis, points))
    }

    /// GET /api/ai/ante
    pub(crate) fn ante(cache: &FsPath, con: &Connection) -> anyhow::Result<Option<Value>> {
        Self::of(emdwin::emd_antecedent(&Cx::new(cache, con)))
    }

    /// GET /api/grid/sigun?layer=shrt_today|shrt_tomorrow
    pub(crate) fn shrt_sigun(
        cache: &FsPath,
        con: &Connection,
        today: bool,
    ) -> anyhow::Result<Option<Value>> {
        let cx = Cx::new(cache, con);
        Self::of((|| {
            let fr = frame(&cx, Kind::Shrt(today), None, None, None)?;
            let mut out = fr.fields.clone();
            let hr = fr.hr(&cx)?;
            let layer = if today { "shrt_today" } else { "shrt_tomorrow" };
            out.insert("layer".into(), json!(layer));
            out.insert("rows".into(), json!(gridnum::sigun_stats(&hr)));
            Ok(Value::Object(out))
        })())
    }
}

async fn pass_on(app: AppState, peer: SocketAddr, req: Request) -> Response {
    crate::proxy::send(&app.up, peer, req).await
}

const LAYER_Q: [&str; 6] = ["layer", "tm", "test", "case", "hours", "since"];

/// (layer, tm, hours, since) + 사례 · 합성 — 시군 · 관측소 쿼리
fn layer_query(query: Option<&str>) -> Option<(LayerQuery, Option<Alt>)> {
    let q = Q::parse(query, &LAYER_Q)?;
    if !q.ours() {
        return None;
    }
    let hours = q.int("hours", 1, ACC_SPAN_MAX).ok()?;
    let since = q.since(true).ok()?.map(str::to_owned);
    Some((
        (
            q.get("layer")?.to_owned(),
            q.get("tm").map(str::to_owned),
            hours,
            since,
        ),
        q.alt(),
    ))
}

/// GET /api/grid/sigun — 시군별 최대 · 평균
pub async fn sigun(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let Some(((layer, tm, hours, since), alt)) = layer_query(query.as_deref()) else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        let fr = frame_of(
            cx,
            alt.as_ref(),
            &layer,
            tm.as_deref(),
            hours,
            since.as_deref(),
        )?;
        let mut out = fr.fields.clone();
        let hr = fr.hr(cx)?;
        out.insert("layer".into(), json!(layer));
        out.insert("rows".into(), json!(gridnum::sigun_stats(&hr)));
        Ok(ported::json(&Value::Object(out)))
    })
    .await
}

/// GET /api/grid/stations — 관측소 자리와 격자와 같은 시각의 실측값
pub async fn stations_route(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let Some(((layer, tm, hours, since), alt)) = layer_query(query.as_deref()) else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        let v = stations(
            cx,
            alt.as_ref(),
            &layer,
            tm.as_deref(),
            hours,
            since.as_deref(),
        )?;
        Ok(ported::json(&v))
    })
    .await
}

/// GET /api/grid/emd — 고른 시군 읍면동마다 그 층 최대
pub async fn emd(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let want = Q::parse(
        query.as_deref(),
        &["sigun", "layer", "tm", "test", "case", "hours"],
    )
    .filter(|q| q.ours() && q.int("hours", 1, 12).is_ok())
    .and_then(|q| {
        Some((
            q.get("sigun")?.to_owned(),
            q.get("layer").unwrap_or("obs60").to_owned(),
            q.get("tm").map(str::to_owned),
            q.int("hours", 1, 12).ok()?.unwrap_or(1),
            q.alt(),
        ))
    });
    let Some((sigun, layer, tm, hours, alt)) = want else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        let sg = siguns_of(Some(&sigun))?;
        if sg.is_empty() {
            return lookup("시군을 하나 이상 주어야 한다");
        }
        let (hr, mut out) = match &alt {
            Some(Alt::Case(c)) => case::emd(c, tm.as_deref(), hours)?,
            _ => {
                let fr = frame_of(cx, alt.as_ref(), &layer, tm.as_deref(), None, None)?;
                let out = fr.fields.clone();
                (fr.hr(cx)?, out)
            }
        };
        out.insert("rows".into(), json!(gridnum::emd_stats(&hr, &sg)));
        out.insert("layer".into(), json!(layer));
        out.insert("siguns".into(), json!(sg));
        Ok(ported::json(&Value::Object(out)))
    })
    .await
}

/// GET /api/grid/acctable — 격자 누적 표(사례 · 합성 아님)
pub async fn acctable(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let want = Q::parse(
        query.as_deref(),
        &["hours", "sigun", "test", "case", "tm", "since"],
    )
    .filter(Q::ours)
    .and_then(|q| {
        let hours = q.int("hours", 1, ACC_SPAN_MAX).ok()?.unwrap_or(12);
        let since = q.since(false).ok()?.map(str::to_owned);
        Some((
            hours,
            q.get("sigun").map(str::to_owned),
            since,
            q.get("tm").map(str::to_owned),
            q.alt(),
        ))
    });
    let Some((hours, sigun, since, tm, alt)) = want else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        let (sigun, since) = (sigun.as_deref(), since.as_deref());
        Ok(ported::json(&match &alt {
            Some(Alt::Case(c)) => case::acc_rows(c, tm.as_deref(), sigun)?,
            Some(Alt::Test) => synth::acc_table(cx, hours, sigun, since)?,
            None => acc(cx, hours, sigun, since)?,
        }))
    })
    .await
}

/// GET /api/grid/meta
pub async fn meta_route(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    run(app, peer, req, |cx| Ok(ported::json(&meta(cx)?))).await
}

/// GET /api/grid/flow(사례 아님) — grid.rs 가 넘겨준다. 실황 격자 흐름만, AWS 흐름 · 합성은 파이썬 판.
pub async fn flow(
    app: AppState,
    peer: SocketAddr,
    query: Option<String>,
    req: Request,
) -> Response {
    let want = Q::parse(query.as_deref(), &["hours", "step", "test", "case", "src"])
        .filter(|q| {
            q.ours()
                && q.get("src")
                    .is_none_or(|s| s == "grid" || (s == "aws" && crate::nopy::on()))
        })
        .and_then(|q| {
            let hours = q.int("hours", 1, 24).ok()?.unwrap_or(6);
            let step = match q.get("step") {
                None => 10,
                Some(s) => pyval::plain_int(s).filter(|s| [10, 20, 30, 60].contains(s))?,
            };
            Some((hours, step, q.get("src") == Some("aws"), q.alt().is_some()))
        });
    let Some((hours, step, aws, test)) = want else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        Ok(ported::json(&match (test, aws) {
            (true, _) => synth::flow(cx, hours, step, aws)?,
            (false, true) => synth::flow_aws(cx, hours)?,
            (false, false) => flow_live(cx, hours, step)?,
        }))
    })
    .await
}

/// GET /api/grid/emdday — 단기 오늘 · 내일 읍면동(파이썬 판 없이만 — grid.rs 가 넘겨준다)
pub async fn emdday(
    app: AppState,
    peer: SocketAddr,
    query: Option<String>,
    req: Request,
) -> Response {
    let want = Q::parse(query.as_deref(), &["layer", "sigun", "test"])
        .filter(|q| q.get("test").is_none_or(|t| grid::boolean(t).is_some()))
        .and_then(|q| {
            Some((
                q.get("layer")?.to_owned(),
                q.get("sigun").map(str::to_owned),
                q.get("test").and_then(grid::boolean) == Some(true),
            ))
        });
    let Some((layer, sigun, test)) = want.filter(|_| crate::nopy::on()) else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        Ok(ported::json(&synth::emd_day(
            cx,
            &layer,
            sigun.as_deref(),
            test,
        )?))
    })
    .await
}

/// GET /api/grid/testrain — 합성 지점(파이썬 판 없이만 — grid.rs 가 넘겨준다)
pub async fn testrain(
    app: AppState,
    peer: SocketAddr,
    query: Option<String>,
    req: Request,
) -> Response {
    let want = Q::parse(query.as_deref(), &["hours"])
        .and_then(|q| q.int("hours", 1, 48).ok())
        .map(|h| h.unwrap_or(12));
    let Some(hours) = want.filter(|_| crate::nopy::on()) else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        Ok(ported::json(&synth::test_rain(cx, hours)?))
    })
    .await
}

/// GET /api/grid/{acc | shrt_today | shrt_tomorrow} — 계산한 격자를 부호화해 gzip 으로. grid.rs 가 넘겨준다.
pub async fn computed_layer(
    app: AppState,
    peer: SocketAddr,
    layer: String,
    query: Option<String>,
    req: Request,
) -> Response {
    let want = Q::parse(query.as_deref(), &["tm", "test", "case", "hours", "since"])
        .filter(Q::ours)
        .and_then(|q| {
            let hours = q.int("hours", 1, ACC_SPAN_MAX).ok()?;
            let since = q.since(true).ok()?.map(str::to_owned);
            Some((q.get("tm").map(str::to_owned), hours, since, q.alt()))
        });
    let Some((tm, hours, since, alt)) = want else {
        return pass_on(app, peer, req).await;
    };
    run(app, peer, req, move |cx| {
        // 파이썬 판 없이(GN_NO_PYTHON)는 모든 층(사례 · 합성 · 파일 층 · 모르는 층은 404)을, 아니면 계산 층만
        if !crate::nopy::on() {
            let kind = split(&layer)?;
            if !matches!(kind, Kind::Acc | Kind::Shrt(_)) {
                return Err(Pass.into());
            }
        }
        let fr = frame_of(
            cx,
            alt.as_ref(),
            &layer,
            tm.as_deref(),
            hours,
            since.as_deref(),
        )?;
        let arr = match fr.arr {
            Arr::Data(ref a) => a.clone(),
            Arr::File(store, ref key) => cx.load(store, key)?.or_pass()?,
        };
        grid_response(&fr, &arr)
    })
    .await
}

/// 격자 응답 — gzip 한 u16 칸 + 머리(x-grid-*). 계산 층 · 받는 곳 모드의 AWS 면(aws_local)이 같이 쓴다
fn grid_response(fr: &Frame, arr: &[f64]) -> Res<Response> {
    {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
        gz.write_all(&gridnum::encode(arr))?;
        let body = gz.finish()?;
        let b = fr.grid.bbox();
        let mut res = (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CONTENT_ENCODING, "gzip"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            body,
        )
            .into_response();
        let hd = res.headers_mut();
        hd.insert("x-grid", HeaderValue::from_static(fr.grid.name()));
        hd.insert(
            "x-grid-shape",
            HeaderValue::from_str(&format!("{},{}", b.h, b.w))?,
        );
        let s = |v: &Value| match v {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        for (k, name) in [
            ("tm", "x-grid-tm"),
            ("tmfc", "x-grid-tmfc"),
            ("capped", "x-grid-capped"),
            ("from", "x-grid-from"),
            ("case", "x-grid-case"),
            ("n", "x-grid-n"),
            ("n_gn", "x-grid-ngn"),
            ("drop", "x-grid-drop"),
            ("live", "x-grid-live"),
        ] {
            if let Some(v) = fr.fields.get(k) {
                hd.insert(HeaderName::from_static(name), HeaderValue::from_str(&s(v))?);
            }
        }
        if let Some(Value::Array(h)) = fr.fields.get("hours") {
            let h: Vec<String> = h.iter().map(s).collect();
            hd.insert("x-grid-hours", HeaderValue::from_str(&h.join(","))?);
        }
        if fr.fields.get("test").is_some_and(pyval::truthy) {
            hd.insert("x-grid-test", HeaderValue::from_static("1"));
        }
        Ok(res)
    }
}

/// 받는 곳 모드(행망 PC, origin.rs) — AWS 면(aws · aws60)을 서버 관측소 답(`st` = /api/grid/stations, fill_gn 으로
/// 경남 AWS 를 채운 것)으로 이 PC 에서 다시 그린다(서버와 같은 IDW — emdwin). `sigun` 이면 시군 통계 JSON(/api/grid/sigun),
/// 아니면 격자 응답(/api/grid/{layer}). 값 있는 관측소가 없으면 None(서버 답을 그대로)
pub(crate) fn aws_local(layer: &str, st: &Value, sigun: bool) -> anyhow::Result<Option<Response>> {
    let Some(m) = st.as_object() else {
        return Ok(None);
    };
    // 누적 면은 빠진 시간이 많은 관측소를 뺀다(서버와 같게)
    let got = if layer == "aws" {
        emdwin::kept_pts(m).map(|k| (k.pts, k.drop))
    } else {
        emdwin::station_pts(m, &["ok", "part"]).map(|p| (p, 0))
    };
    let Ok((pts, drop)) = got else {
        return Ok(None);
    };
    let Some(arr) = emdwin::idw_surface(&pts) else {
        return Ok(None);
    };
    let mut f = fields(vec![
        ("grid", json!("hr")),
        ("tm", st["tm"].clone()),
        ("n", json!(pts.len())),
        ("n_gn", json!(emdwin::n_gn(&pts))),
    ]);
    if layer == "aws" {
        f.insert("from".into(), st["from"].clone());
        if drop > 0 {
            f.insert("drop".into(), json!(drop));
        }
    }
    if let Some(l) = st.get("live").filter(|l| !l.is_null()) {
        f.insert("live".into(), l.clone());
    }
    if sigun {
        let mut out = f;
        out.insert("layer".into(), json!(layer));
        out.insert(
            "rows".into(),
            json!(gridnum::sigun_stats(&gridnum::as_hr(Grid::Hr, arr))),
        );
        return Ok(Some(ported::json(&Value::Object(out))));
    }
    let fr = Frame {
        grid: Grid::Hr,
        fields: f,
        arr: Arr::Data(Vec::new()),
    };
    Ok(Some(grid_response(&fr, &arr)?))
}

#[cfg(test)]
mod origin_tests {
    use rusqlite::Connection;
    use serde_json::{Value, json};

    use super::{aws_local, fill_gn, kma_gn_base};

    /// 서버(스방 없음)가 준 꼴의 관측소 답 — 경남 AWS 는 모두 none, 기상청 몇 곳만 값
    fn server_answer() -> Value {
        let rows: Vec<Value> = kma_gn_base()
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(i, mut b)| {
                let gn = b["org"] == "gn";
                b.insert("v".into(), if gn { Value::Null } else { json!(i as f64) });
                b.insert("q".into(), json!(if gn { "none" } else { "ok" }));
                Value::Object(b)
            })
            .collect();
        json!({"tm": "202612112203", "from": "202612110100", "live": "202612112203", "status": "ok",
               "src": "기상청 정시자료 3시간 합 + 03:00~22:03(매분)", "rows": rows})
    }

    #[test]
    fn 받는_곳_모드_경남_aws_는_이_pc_스방으로_채운다() {
        let site = &crate::sites::gn_sites()[0];
        let (name, sigun) = (
            site["name"].as_str().unwrap(),
            site["sigun"].as_str().unwrap(),
        );
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE bangjae_hourly(tm TEXT, stn TEXT, name TEXT, sigun TEXT, mm REAL, fetched_at TEXT);")
            .unwrap();
        // 기상청 칸 01 · 02 · 03시 = 스방 00 · 01 · 02시(한 칸 밀림). 02시 칸은 비워 둔다 → part, miss 1
        for (tm, mm) in [("2026-12-11 00:00", 1.5), ("2026-12-11 01:00", 2.0)] {
            con.execute(
                "INSERT INTO bangjae_hourly VALUES(?1,'X1',?2,?3,?4,'2026-12-11 03:00')",
                rusqlite::params![tm, name, sigun, mm],
            )
            .unwrap();
        }
        let mut v = server_answer();
        assert!(fill_gn(&con, &mut v).unwrap());
        let r = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["stn"] == site["stn"])
            .unwrap();
        assert_eq!(
            (r["v"].as_f64(), r["q"].as_str(), r["miss"].as_i64()),
            (Some(3.5), Some("part"), Some(1))
        );
        assert!(v["src"].as_str().unwrap().contains("경남 AWS"));
        // 스방 자료가 없는 경남 지점은 그대로 none — 관측값이 아닌 것을 0 으로 만들지 않는다
        let none = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["org"] == "gn" && r["q"] == "none")
            .count();
        assert_eq!(none, crate::sites::gn_sites().len() - 1);

        // 면 — 기상청 + 채운 경남 1곳으로 IDW. 시군 통계 n 은 실제 쓴 관측소 수
        let s = aws_local("aws", &v, true).unwrap().unwrap();
        assert_eq!(s.status(), 200);
        let g = aws_local("aws", &v, false).unwrap().unwrap();
        assert_eq!(g.headers()["x-grid-from"], "202612110100");
        assert_eq!(g.headers()["x-grid-live"], "202612112203");
        let n: usize = g.headers()["x-grid-n"].to_str().unwrap().parse().unwrap();
        let kma = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["org"] == "kma")
            .count();
        assert_eq!(n, kma + 1);
    }

    #[test]
    fn aws_1시간_층도_경남을_채운다() {
        let site = &crate::sites::gn_sites()[0];
        let (name, sigun) = (
            site["name"].as_str().unwrap(),
            site["sigun"].as_str().unwrap(),
        );
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE bangjae_hourly(tm TEXT, stn TEXT, name TEXT, sigun TEXT, mm REAL, fetched_at TEXT);")
            .unwrap();
        // 기상청 22시 칸 = 스방 21시
        con.execute(
            "INSERT INTO bangjae_hourly VALUES('2026-12-11 21:00','X1',?1,?2,4.5,'')",
            rusqlite::params![name, sigun],
        )
        .unwrap();
        let row = |v: &Value| -> (Option<f64>, Option<String>) {
            let r = v["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["stn"] == site["stn"])
                .unwrap();
            (r["v"].as_f64(), r["q"].as_str().map(str::to_owned))
        };
        // 정시를 고른 1시간
        let mut v = server_answer();
        v.as_object_mut().unwrap().remove("from");
        v.as_object_mut().unwrap().remove("live");
        v["tm"] = json!("202612112200");
        v["src"] = json!("기상청 정시자료 1시간 합");
        assert!(fill_gn(&con, &mut v).unwrap());
        assert_eq!(row(&v), (Some(4.5), Some("ok".into())));
        assert!(
            v["src"]
                .as_str()
                .unwrap()
                .contains("경남 AWS(스방 · 이 PC)")
        );
        // '지금'(매분 22:37) — 경남은 직전 정시 22시 칸(스방 21시)
        let mut v = server_answer();
        v.as_object_mut().unwrap().remove("from");
        v["tm"] = json!("202612112237");
        v["live"] = json!("202612112237");
        v["src"] = json!("기상청 매분자료 22:37 · 직전 60분 — 경남 AWS 는 정시 자료라 정시 칸에만");
        assert!(fill_gn(&con, &mut v).unwrap());
        assert_eq!(row(&v), (Some(4.5), Some("ok".into())));
        assert_eq!(
            v["src"],
            "기상청 매분자료 22:37 · 직전 60분 — 경남 AWS 는 직전 정시 22시 1시간(스방 · 이 PC)"
        );
        let g = aws_local("aws60", &v, false).unwrap().unwrap();
        assert!(g.headers().get("x-grid-from").is_none());
    }

    #[test]
    fn 시간_수를_못_읽으면_손대지_않는다() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE bangjae_hourly(tm TEXT, stn TEXT, name TEXT, sigun TEXT, mm REAL, fetched_at TEXT);")
            .unwrap();
        let mut v = server_answer();
        v["src"] = json!("");
        let before = v.clone();
        assert!(!fill_gn(&con, &mut v).unwrap());
        assert_eq!(v, before);
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDateTime;
    use serde_json::Value;

    use super::{Kind, VIEW, base_of, dt, fixed, span_hours, split, valid_date};

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").unwrap()
    }

    #[test]
    fn view_file_has_layers_and_defaults() {
        // server/data/gridview.json — 층 목록 · 설정 기본값(이 저장소가 원본이다)
        let layers = VIEW["layers"].as_array().unwrap();
        assert!(!layers.is_empty());
        for l in layers {
            assert!(l.get("id").and_then(Value::as_str).is_some(), "{l}");
        }
        assert!(
            VIEW["setting_default"]
                .as_object()
                .is_some_and(|o| !o.is_empty())
        );
    }

    #[test]
    fn time_shapes() {
        assert_eq!(fixed("202601011230"), Some(t("202601011230")));
        assert_eq!(fixed("2026010112"), Some(t("202601011200")));
        assert_eq!(fixed("20260101"), Some(t("202601010000")));
        for bad in [
            "202613011230",
            "202602301200",
            "000001011200",
            "2026010112a0",
            "2026010",
        ] {
            assert_eq!(fixed(bad), None, "{bad}");
        }
        assert_eq!(dt("2026010110").unwrap(), t("202601011000"));
        assert_eq!(dt("202601011000_x").unwrap(), t("202601011000"));
        assert!(dt(".hidden").is_err());
        assert!(valid_date("20260101").unwrap());
        assert!(!valid_date("20261301").unwrap());
        assert!(!valid_date("2026").unwrap());
        assert!(valid_date("２０２６０１０１").is_err());
    }

    #[test]
    fn spans() {
        let end = t("202601031500");
        assert_eq!(span_hours(None, end, 12), 12);
        assert_eq!(span_hours(None, end, 999), 192);
        assert_eq!(span_hours(None, end, -3), 1);
        assert_eq!(span_hours(Some("today"), end, 12), 15);
        assert_eq!(span_hours(Some("yesterday"), end, 12), 39);
        assert_eq!(span_hours(Some("today"), t("202601030000"), 12), 1);
        assert_eq!(span_hours(Some("20260101"), end, 12), 63);
        assert_eq!(span_hours(Some("2026010118"), end, 12), 45);
        assert_eq!(span_hours(Some("20251201"), end, 12), 192);
        assert_eq!(span_hours(Some("20260104"), end, 12), 1);
    }

    #[test]
    fn short_base() {
        // 파이썬 판 shortfc.base_of 로 잰 값
        assert_eq!(base_of(t("202601031430")), t("202601031400"));
        assert_eq!(base_of(t("202601031419")), t("202601031100"));
        assert_eq!(base_of(t("202601030210")), t("202601022300"));
    }

    #[test]
    fn layer_names() {
        assert_eq!(split("acc").unwrap(), Kind::Acc);
        assert_eq!(split("shrt_tomorrow").unwrap(), Kind::Shrt(false));
        assert_eq!(split("vsrt+2").unwrap(), Kind::Vsrt(2));
        assert!(split("meta").is_err());
    }
}
