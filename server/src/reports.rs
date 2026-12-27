//! 보고서 창 — 파이썬 판 app/reports.py · share.py 와 main.py 의 /api/reports* 처리기.
//!
//! 세 갈래(PORTING.md '4단계 보고서 창'):
//! - **읽기, 스위치 없음**: `GET /api/reports/wait` · `/api/reports/wait/file` — state 파일만 읽는다.
//! - **바깥 호출 스위치(`GN_REPORTS=1`, `outbound.rs`)**: 목록 `GET /api/reports` · `progress` · `phrases` · `logos` · `logos/img`
//!   (읽기 문 `ported`), 그리고 쓰기 스위치(`GN_WRITE=1`)도 켜졌을 때 `POST /api/reports/run` · `PUT /api/reports/logos/selected` ·
//!   `POST /api/reports/logos`(쓰기 문 `write::gate`). 꺼져 있으면 전부 파이썬 판으로 간다.
//! - **쓰기 스위치만(`GN_WRITE=1`)**: `PUT`/`DELETE /api/reports/layout` · `PUT /api/reports/meta/{rid}` — DB 설정 둘.
//!
//! - **17시 대기 스위치(`GN_REPORTS_TICK=1`, 위 둘도 있어야)**: `POST`/`DELETE /api/reports/wait` · 1분 스케줄러(`wait.rs`).
//!
//! 상황판단회의(작성 창)는 `meeting.rs` 로 본문을 만든다 — 하천 · 조위는 파이썬 판에 묻고, 위키 · 판정 캐시가 드는 경우는 넘긴다.
//! 안 옮긴 것: 샘플 받기(FileResponse 머리), 태풍 브리핑 샘플.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{Local, NaiveDate, NaiveDateTime};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::{
    AppState,
    cpyjson::{self, Val},
    db::Db,
    outbound::{Outbound, httpx_text},
    ported, proxy,
    pyjson::{head, strip},
    pyval::query_one,
    pyzip,
    setting::{self, Stored, py_loads},
    write::{Out, Route, Who, detail, internal, ok},
};

// ── 등록부(파이썬 판 REG) ────────────────────────────────────────────

/// `server/data/reports.json` — 파이썬 판 `reports.REG` · `GROUPS` · `KINDS` 를 그대로 뽑은 것(비교기가 목록 전체를 견준다).
const REG_JSON: &str = include_str!("../data/reports.json");
/// 썸네일 `server/data/static/img/reports/<id>.png` 이 있는 보고서(시험이 폴더와 견준다).
const THUMBS: [&str; 17] = [
    "alert",
    "cold",
    "combo",
    "daily",
    "gif",
    "meeting",
    "nature",
    "outlook",
    "report",
    "snow",
    "temp",
    "typhoon",
    "typhoon_brief",
    "typhoon_meeting",
    "weather",
    "winter",
    "winter5",
];
const LAYOUT_KEY: &str = "report_layout";
const META_KEY: &str = "report_meta";
const LOGO_MAX: usize = 2 * 1024 * 1024;
const SHARE_MAX: usize = 3 * 1024 * 1024;
const PH_TTL: u64 = 300;

struct Opt {
    key: String,
    label: String,
    kind: String,
    min: i64,
    max: i64,
    values: Vec<String>,
    max_len: usize,
}

struct Rep {
    id: String,
    name: String,
    group: String,
    job: String,
    ready: bool,
    wait: bool,
    compose: String,
    /// 상황판단회의 서식의 하천 수위 열 차례(파이썬 판 REG 의 river)
    river: Vec<String>,
    brief: bool,
    broken: String,
    opts: Vec<Opt>,
    /// 화면에 그대로 내는 칸(id · name · desc · opts · ready)
    view: Map<String, Value>,
}

struct Reg {
    groups: Vec<String>,
    kinds: Vec<String>,
    reps: Vec<Rep>,
}

static REG: LazyLock<Reg> = LazyLock::new(|| {
    let v: Value = serde_json::from_str(REG_JSON).expect("server/data/reports.json");
    let strs = |x: &Value| -> Vec<String> {
        x.as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect()
    };
    let s = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_owned();
    let reps = v["reg"]
        .as_array()
        .expect("reg")
        .iter()
        .map(|r| Rep {
            id: s(r, "id"),
            name: s(r, "name"),
            group: s(r, "group"),
            job: s(r, "job"),
            ready: r["ready"].as_bool().unwrap_or(false),
            wait: r["wait"].as_bool().unwrap_or(false),
            compose: s(r, "compose"),
            river: strs(&r["river"]),
            brief: r["brief"].as_str().is_some_and(|b| !b.is_empty()),
            broken: s(r, "broken"),
            opts: r["opts"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|o| Opt {
                    key: s(o, "key"),
                    label: s(o, "label"),
                    kind: s(o, "kind"),
                    min: o["min"].as_i64().unwrap_or(0),
                    max: o["max"].as_i64().unwrap_or(0),
                    values: o["values"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p[0].as_str().map(str::to_owned))
                        .collect(),
                    max_len: o["max"].as_u64().map_or(60, |m| m as usize),
                })
                .collect(),
            view: ["id", "name", "desc", "opts", "ready"]
                .iter()
                .map(|k| ((*k).to_owned(), r[*k].clone()))
                .collect(),
        })
        .collect();
    Reg {
        groups: strs(&v["groups"]),
        kinds: strs(&v["kinds"]),
        reps,
    }
});

fn rep(id: &str) -> Option<&'static Rep> {
    REG.reps.iter().find(|r| r.id == id)
}

/// 등록부(BY_ID)의 보고서 이름 — 샘플 받기(samples.rs)
pub(crate) fn rep_name(id: &str) -> Option<&'static str> {
    rep(id).map(|r| r.name.as_str())
}

// ── 파이썬 값 다루기 ────────────────────────────────────────────────

/// 파이썬 `for x in v` — 목록은 그 값, 글은 글자, dict 는 이름. 그 밖(숫자 · None · 참거짓)은 TypeError → None.
fn py_iter(v: &Val) -> Option<Vec<Val>> {
    match v {
        Val::List(l) => Some(l.clone()),
        Val::Str(s) => Some(s.chars().map(|c| Val::Str(c.to_string())).collect()),
        Val::Obj(d) => Some(d.iter().map(|(k, _)| Val::Str(k.clone())).collect()),
        _ => None,
    }
}

/// `v or []` 를 돌기 — 거짓이면 빈 것.
fn iter_or_empty(v: Option<&Val>) -> Option<Vec<Val>> {
    match v {
        Some(v) if v.truthy() => py_iter(v),
        _ => Some(Vec::new()),
    }
}

fn get<'a>(d: &'a [(String, Val)], k: &str) -> Option<&'a Val> {
    d.iter().find(|(x, _)| x == k).map(|(_, v)| v)
}

fn set(d: &mut Vec<(String, Val)>, k: &str, v: Val) {
    match d.iter_mut().find(|(x, _)| x == k) {
        Some(slot) => slot.1 = v,
        None => d.push((k.to_owned(), v)),
    }
}

/// `str(d.get(k) or "")`
fn str_or_empty(v: Option<&Val>) -> String {
    match v {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    }
}

/// `str(d.get(k))` — 없으면 "None".
fn py_str_of(v: Option<&Val>) -> String {
    v.map_or_else(|| "None".to_owned(), Val::py_str)
}

fn s(x: &str) -> Val {
    Val::Str(x.to_owned())
}

/// 응답 JSON — 파이썬 판 JSONResponse(allow_nan=False)가 못 내는 값(NaN · inf)과 i64 밖 정수는 None.
fn to_json(v: &Val) -> Option<Value> {
    Some(match v {
        Val::Null => Value::Null,
        Val::Bool(b) => Value::Bool(*b),
        Val::Int(i) => match i.parse::<i64>() {
            Ok(n) => n.into(),
            Err(_) => i.parse::<u64>().ok()?.into(),
        },
        Val::Float(f) => Value::Number(serde_json::Number::from_f64(*f)?),
        Val::Str(x) => Value::String(x.clone()),
        Val::List(l) => Value::Array(l.iter().map(to_json).collect::<Option<_>>()?),
        Val::Obj(d) => Value::Object(
            d.iter()
                .map(|(k, x)| Some((k.clone(), to_json(x)?)))
                .collect::<Option<_>>()?,
        ),
    })
}

/// 파이썬 `json.loads(바이트)` — utf-8(앞 BOM 은 떼어 읽는다). Err 는 `str(ValueError)`.
pub(crate) fn loads_bytes(b: &[u8]) -> Result<Val, String> {
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    // utf-16 · 32(0 바이트 · 다른 BOM)는 파이썬 판이 읽을 수도 있다 — 여기서는 못 읽은 것으로(PORTING.md)
    if b.starts_with(b"\xff\xfe") || b.starts_with(b"\xfe\xff") || b.iter().take(4).any(|x| *x == 0)
    {
        return Err("utf-16/32 JSON".into());
    }
    let text = std::str::from_utf8(b).map_err(|e| utf8_error(b, &e))?;
    match cpyjson::loads(text) {
        Ok(v) => Ok(v),
        Err(cpyjson::Error::Decode(m)) => Err(m),
        Err(cpyjson::Error::Unsupported(m)) => Err(m.to_owned()),
    }
}

/// 파이썬 UnicodeDecodeError 의 str — `'utf-8' codec can't decode byte 0xff in position 0: invalid start byte`.
fn utf8_error(b: &[u8], e: &std::str::Utf8Error) -> String {
    let at = e.valid_up_to();
    let first = b[at];
    match e.error_len() {
        None if b.len() - at > 1 => format!(
            "'utf-8' codec can't decode bytes in position {}-{}: unexpected end of data",
            at,
            b.len() - 1
        ),
        None => format!(
            "'utf-8' codec can't decode byte 0x{first:02x} in position {at}: unexpected end of data"
        ),
        Some(_) => {
            let why = if matches!(first, 0x80..=0xc1 | 0xf5..=0xff) {
                "invalid start byte"
            } else {
                "invalid continuation byte"
            };
            format!("'utf-8' codec can't decode byte 0x{first:02x} in position {at}: {why}")
        }
    }
}

/// 저장된 설정 — `db.get_setting(key, {})`. 줄 없음 · 못 읽는 JSON 은 빈 dict. 파이썬 판과 같은 값이 장담 안 되면 None.
fn stored(con: &Connection, key: &str) -> rusqlite::Result<Option<Val>> {
    Ok(match setting::raw(con, key)? {
        Some(Stored::Missing) => Some(Val::Obj(Vec::new())),
        Some(Stored::Text(t)) => match cpyjson::loads(&t) {
            Ok(v) => Some(v),
            Err(cpyjson::Error::Decode(_)) => Some(Val::Obj(Vec::new())),
            Err(cpyjson::Error::Unsupported(_)) => None,
        },
        None => None,
    })
}

fn put_setting(con: &Connection, key: &str, v: &Val) -> rusqlite::Result<()> {
    con.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES(?1,?2)",
        [key, &v.dumps()],
    )?;
    Ok(())
}

// ── 폴더 · 차례 · 참고자료 ──────────────────────────────────────────

struct Layout {
    groups: Vec<String>,
    place: Vec<(String, String)>,
    order: Vec<String>,
}

impl Layout {
    fn json(&self) -> Value {
        json!({
            "groups": self.groups,
            "place": self.place.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect::<Map<_, _>>(),
            "order": self.order,
        })
    }
}

/// 파이썬 판 reports.layout — 저장 값 `s`(get_setting 결과) 위에 기본을 채운다. 파이썬 판이 500 을 낼 모양이면 None.
fn layout_of(saved: &Val) -> Option<Layout> {
    let st: Vec<(String, Val)> = match saved {
        Val::Obj(d) => d.clone(),
        v if !v.truthy() => Vec::new(),
        _ => return None, // s.get 이 없다
    };
    let mut groups: Vec<String> = iter_or_empty(get(&st, "groups"))?
        .into_iter()
        .filter_map(|g| match g {
            Val::Str(x) if !strip(&x).is_empty() => Some(x),
            _ => None,
        })
        .collect();
    if groups.is_empty() {
        groups = REG.groups.clone();
    }
    let place_src: Vec<(String, Val)> = match get(&st, "place") {
        Some(Val::Obj(d)) => d.clone(),
        Some(v) if v.truthy() => return None,
        _ => Vec::new(),
    };
    let place = REG
        .reps
        .iter()
        .map(|r| {
            let g = match get(&place_src, &r.id) {
                Some(v) if v.truthy() => v.clone(),
                _ => s(&r.group),
            };
            let g = match g {
                Val::Str(x) if groups.contains(&x) => x,
                _ => groups[0].clone(),
            };
            (r.id.clone(), g)
        })
        .collect();
    let raw = get(&st, "order").filter(|v| v.truthy());
    let mut order = Vec::new();
    for x in iter_or_empty(raw)? {
        match x {
            Val::List(_) | Val::Obj(_) => return None, // x in BY_ID — 해시할 수 없다
            Val::Str(id) if rep(&id).is_some() => order.push(id),
            _ => {}
        }
    }
    for r in &REG.reps {
        // r.id not in (s.get("order") or [])
        let inside = match raw {
            None => false,
            Some(Val::List(l)) => l.iter().any(|x| matches!(x, Val::Str(y) if *y == r.id)),
            Some(Val::Str(t)) => t.contains(r.id.as_str()),
            Some(Val::Obj(d)) => d.iter().any(|(k, _)| *k == r.id),
            Some(_) => return None,
        };
        if !inside {
            order.push(r.id.clone());
        }
    }
    Some(Layout {
        groups,
        place,
        order,
    })
}

/// 파이썬 판 reports.meta — dict 가 아니면 빈 것.
fn meta_of(m: Val) -> Vec<(String, Val)> {
    match m {
        Val::Obj(d) => d,
        _ => Vec::new(),
    }
}

// ── 시연 · 샘플 파일(목록의 spl) ────────────────────────────────────

fn snaps(db: &Db) -> PathBuf {
    std::env::var_os("GN_SNAPS")
        .filter(|v| !v.is_empty())
        .map_or_else(|| db.state.join("snaps"), PathBuf::from)
}

/// 폴더에서 `앞{가운데}뒤` 꼴 이름들(파이썬 pathlib glob `앞*뒤`). 글로 못 읽는 이름이 있으면 Err(넘긴다).
fn glob(dir: &Path, pre: &str, post: &str) -> Result<Vec<PathBuf>, ()> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_str().ok_or(())?;
        if name.len() >= pre.len() + post.len() && name.starts_with(pre) && name.ends_with(post) {
            out.push(e.path());
        }
    }
    out.sort();
    Ok(out)
}

/// 파이썬 3.13 `Path.suffix`
fn suffix(p: &Path) -> String {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[i..].to_owned(),
        _ => String::new(),
    }
}

/// 파이썬 판 reports.sample
fn sample(dir: &Path, rid: &str) -> Result<Option<PathBuf>, ()> {
    if !dir.exists() {
        return Ok(None);
    }
    Ok(glob(dir, &format!("{rid}."), "")?
        .into_iter()
        .find(|p| p.is_file()))
}

/// 파이썬 판 reports.spl — Err 는 파이썬 판이 500 을 낼 모양(넘긴다).
fn spl(dir: &Path, rid: &str) -> Result<Value, ()> {
    let index = match std::fs::read(dir.join("index.json")) {
        Err(_) => return Ok(Value::Null),
        Ok(b) => match std::str::from_utf8(&b) {
            Err(_) => return Ok(Value::Null),
            Ok(t) => match cpyjson::loads(t) {
                Ok(v) => v,
                Err(cpyjson::Error::Decode(_)) => return Ok(Value::Null),
                Err(cpyjson::Error::Unsupported(_)) => return Err(()),
            },
        },
    };
    let Val::Obj(index) = index else {
        return Err(()); // .get 이 없다
    };
    let case = get(&index, rid).cloned().unwrap_or(Val::Null);
    let Some(f) = sample(dir, rid)? else {
        return Ok(Value::Null);
    };
    if !case.truthy() {
        return Ok(Value::Null);
    }
    let pages = glob(&dir.join("view"), &format!("{rid}-"), ".png")?.len();
    Ok(json!({
        "ext": suffix(&f).trim_start_matches('.'),
        "pages": pages,
        "case": case.py_str(),
    }))
}

// ── 머리 · 파일 이름 ────────────────────────────────────────────────

/// 파이썬 판 reports.media
pub(crate) fn media(name: &str) -> &'static str {
    let ext = name
        .rfind('.')
        .map_or(String::new(), |i| name[i..].to_lowercase());
    match ext.as_str() {
        ".hwp" | ".hwpx" => "application/x-hwp",
        ".png" => "image/png",
        ".gif" => "image/gif",
        ".zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// 파이썬 `urllib.parse.quote(s)`(safe='/') — utf-8 바이트를 %XX 로.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 파이썬 판 reports.disposition — 한글 이름은 RFC 5987(filename*), 옛 브라우저용 filename 은 ASCII 로.
pub fn disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ascii = if ascii.is_empty() {
        "report.hwp".to_owned()
    } else {
        ascii
    };
    format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{}",
        quote(name)
    )
}

/// 파이썬 판 reports.file_name — `\d{8}_\d{6}_[^_]+_(.+)$` 의 앞머리를 뗀다(ASCII 숫자만 숫자로 본다).
fn file_name(stored: &str, r: &Rep, now: NaiveDateTime) -> String {
    let c: Vec<char> = stored.chars().collect();
    let digits = |a: usize, b: usize| c.len() >= b && c[a..b].iter().all(char::is_ascii_digit);
    if digits(0, 8) && c.get(8) == Some(&'_') && digits(9, 15) && c.get(15) == Some(&'_') {
        let rest: String = c[16..].iter().collect();
        if let Some(u) = rest.find('_').filter(|u| *u > 0) {
            let tail = &rest[u + 1..];
            let tail = tail.strip_suffix('\n').unwrap_or(tail);
            if !tail.is_empty() && !tail.contains('\n') {
                return tail.to_owned();
            }
        }
    }
    if stored.is_empty() {
        format!("{}_{}.hwp", r.name, now.format("%Y%m%d%H%M"))
    } else {
        stored.to_owned()
    }
}

// ── 옵션(파이썬 판 reports._opts) ───────────────────────────────────

/// 파이썬 `datetime.strptime(v, "%Y%m%d%H%M")` 가 받는가 — ASCII 숫자만 든 글에서.
fn strptime_ok(v: &str) -> bool {
    let b = v.as_bytes();
    // 정규식 차례 그대로: 갈래를 앞에서부터, 처음 맞은 것(끝까지 먹었는지는 뒤에서 본다)
    fn alts(b: &[u8], i: usize, which: usize) -> Vec<(usize, u32)> {
        let d = |k: usize| b.get(i + k).copied().filter(u8::is_ascii_digit);
        let two = |p: fn(u8, u8) -> bool| match (d(0), d(1)) {
            (Some(x), Some(y)) if p(x, y) => {
                Some((i + 2, u32::from(x - b'0') * 10 + u32::from(y - b'0')))
            }
            _ => None,
        };
        let one = |p: fn(u8) -> bool| match d(0) {
            Some(x) if p(x) => Some((i + 1, u32::from(x - b'0'))),
            _ => None,
        };
        match which {
            // m: 1[0-2]|0[1-9]|[1-9]
            0 => [
                two(|x, y| x == b'1' && (b'0'..=b'2').contains(&y)),
                two(|x, y| x == b'0' && y != b'0'),
                one(|x| x != b'0'),
            ]
            .into_iter()
            .flatten()
            .collect(),
            // d: 3[01]|[12]\d|0[1-9]|[1-9]
            1 => [
                two(|x, y| x == b'3' && (y == b'0' || y == b'1')),
                two(|x, _| x == b'1' || x == b'2'),
                two(|x, y| x == b'0' && y != b'0'),
                one(|x| x != b'0'),
            ]
            .into_iter()
            .flatten()
            .collect(),
            // H: 2[0-3]|[0-1]\d|\d
            2 => [
                two(|x, y| x == b'2' && y <= b'3'),
                two(|x, _| x <= b'1'),
                one(|_| true),
            ]
            .into_iter()
            .flatten()
            .collect(),
            // M: [0-5]\d|\d
            _ => [two(|x, _| x <= b'5'), one(|_| true)]
                .into_iter()
                .flatten()
                .collect(),
        }
    }
    fn walk(b: &[u8], i: usize, k: usize, got: &mut Vec<u32>) -> Option<usize> {
        if k == 4 {
            return Some(i);
        }
        for (j, v) in alts(b, i, k) {
            got.push(v);
            if let Some(end) = walk(b, j, k + 1, got) {
                return Some(end);
            }
            got.pop();
        }
        None
    }
    if b.len() < 4 || !b[..4].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let year: i32 = v[..4].parse().unwrap_or(0);
    let mut got = Vec::new();
    match walk(b, 4, 0, &mut got) {
        Some(end) if end == b.len() => {
            year >= 1 && NaiveDate::from_ymd_opt(year, got[0], got[1]).is_some()
        }
        _ => false,
    }
}

/// `Ok(질의)` · `Err(Some(글))`(파이썬 판 ValueError → 400) · `Err(None)`(같은 답 장담 못 함 → 넘긴다).
fn opts_query(r: &Rep, opts: &[(String, Val)]) -> Result<Vec<(String, String)>, Option<String>> {
    let mut out = Vec::new();
    for o in &r.opts {
        let Some(raw) = get(opts, &o.key) else {
            continue;
        };
        match raw {
            Val::Null => continue,
            Val::Str(x) if x.is_empty() => continue,
            Val::List(l) if l.is_empty() => continue,
            _ => {}
        }
        let lab = &o.label;
        let v = match o.kind.as_str() {
            "bool" => {
                let yes = match raw {
                    Val::Bool(b) => *b,
                    Val::Int(i) => i == "1",
                    Val::Float(f) => *f == 1.0,
                    Val::Str(x) => matches!(x.as_str(), "1" | "true" | "on"),
                    _ => false,
                };
                if yes { "1" } else { "0" }.to_owned()
            }
            "multi" => {
                let vs: Vec<String> = match raw {
                    Val::List(l) => l.iter().map(Val::py_str).collect(),
                    other => other.py_str().split(',').map(str::to_owned).collect(),
                };
                let mut got: Vec<String> = Vec::new();
                for x in vs {
                    let x = strip(&x);
                    if o.values.iter().any(|v| v == x) && !got.iter().any(|g| g == x) {
                        got.push(x.to_owned());
                    }
                }
                if got.is_empty() {
                    return Err(Some(format!("{lab}을 하나 이상 골라 주세요")));
                }
                got.join(",")
            }
            kind => {
                let v = strip(&raw.py_str()).to_owned();
                // 파이썬 \d · int() 는 유니코드 숫자도 받는다 — 그런 글은 넘긴다
                if v.chars().any(|c| c.is_numeric() && !c.is_ascii_digit()) {
                    return Err(None);
                }
                match kind {
                    "datetime" => {
                        let d: String = v.chars().filter(char::is_ascii_digit).take(12).collect();
                        if !strptime_ok(&d) {
                            return Err(Some(format!(
                                "{lab}은 YYYYMMDDHHMM 열두 자리로 넣어 주세요"
                            )));
                        }
                        d
                    }
                    "int" => {
                        let n = (!v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                            .then(|| v.parse::<u128>().ok())
                            .flatten();
                        if !n.is_some_and(|n| {
                            i128::from(o.min) <= n as i128 && n as i128 <= i128::from(o.max)
                        }) {
                            return Err(Some(format!(
                                "{lab}은 {}~{} 사이 숫자로 넣어 주세요",
                                o.min, o.max
                            )));
                        }
                        v
                    }
                    "choice" => {
                        if !o.values.contains(&v) {
                            return Err(Some(format!("{lab}에서 고를 수 없는 값입니다")));
                        }
                        v
                    }
                    "text" => head(&v, o.max_len).to_owned(),
                    _ => v,
                }
            }
        };
        out.push((o.key.clone(), v));
    }
    Ok(out)
}

// ── 쓰기 문이 받는 요청 ─────────────────────────────────────────────

/// `POST /api/reports/run` 본문을 미리 읽은 것.
pub struct Run {
    rid: String,
    tg: bool,
    dl: bool,
    /// None = 없거나 준비 중인 보고서, Err = 옵션 꼴이 틀림(400 글)
    q: Option<Result<Vec<(String, String)>, String>>,
    /// 작성 창 보고서(상황판단회의)의 고른 문구 · 켠 묶음
    compose: Option<Compose>,
}

/// 파이썬 판 fetch 의 compose 갈래가 본문을 읽은 것 — items(picked) 와 extras 의 on.
pub struct Compose {
    items: Val,
    on: [bool; 4],
}

/// 바깥을 부르는 쓰기를 처리할 때 쓰는 것 — 파이썬 판에 묻기(하천 · 조위)는 손님의 머리글 그대로.
pub struct Ctx<'a> {
    pub out: &'a std::sync::Arc<Outbound>,
    pub db: &'a Db,
    pub up: &'a proxy::Upstream,
    pub peer: SocketAddr,
    pub headers: &'a axum::http::HeaderMap,
    /// 조위 스위치(GN_TIDE=1)가 켜졌으면 상황판단회의의 조위도 이 메모리(이 서버 `/api/tide` 와 같은 값)
    pub tide: Option<&'a std::sync::Arc<crate::tide::Tide>>,
}

pub enum Req {
    Run(Run),
    LogoSelect(String),
    LogoUpload {
        name: String,
        data: Vec<u8>,
        too_big: bool,
    },
    Layout(Result<Val, String>),
    LayoutReset,
    Meta {
        rid: String,
        refs: Vec<(String, String)>,
        memo: String,
    },
    /// rid 를 모름 → 400
    MetaUnknown,
    /// 17시 대기 걸기(`POST /api/reports/wait`) — 대기 스위치(GN_REPORTS_TICK=1)일 때만
    WaitSet {
        rid: String,
        opts: Val,
        tg: bool,
    },
    /// 17시 대기 풀기(`DELETE /api/reports/wait?id=`)
    WaitCancel(String),
}

/// FastAPI `body: dict` — 파이썬 판과 같은 dict 로 읽힐 것이 확실할 때만.
fn body_obj(ct: Option<&str>, body: &[u8]) -> Option<Vec<(String, Val)>> {
    crate::pyjson::body_dict(ct, body)?;
    match cpyjson::loads(std::str::from_utf8(body).ok()?).ok()? {
        Val::Obj(d) => Some(d),
        _ => None,
    }
}

impl Req {
    /// 같은 답을 장담할 수 없으면 None — 쓰기 문이 아무것도 하기 전에 파이썬 판으로 넘긴다.
    pub fn parse(
        route: Route,
        path: &str,
        query: Option<&str>,
        headers: &axum::http::HeaderMap,
        ct: Option<&str>,
        body: &[u8],
    ) -> Option<Self> {
        Some(match route {
            Route::ReportRun => {
                let d = body_obj(ct, body)?;
                let rid = str_or_empty(get(&d, "id"));
                let tg = matches!(get(&d, "tg"), Some(Val::Bool(true)));
                let dl = !matches!(get(&d, "dl"), Some(Val::Bool(false)));
                let opts = match get(&d, "opts") {
                    Some(Val::Obj(o)) => o.clone(),
                    _ => Vec::new(),
                };
                let mut compose = None;
                let q = match rep(&rid).filter(|r| r.ready) {
                    // 작성 창 보고서(상황판단회의) — 문구 · 켠 묶음을 미리 읽는다(하천 · 특보 시군 등은 call 에서)
                    Some(r) if r.compose != "meeting" && !r.compose.is_empty() => return None,
                    Some(r) => Some(match opts_query(r, &opts) {
                        Ok(q) => Ok(q),
                        Err(Some(m)) => Err(m),
                        Err(None) => return None,
                    }),
                    None => None,
                };
                if rep(&rid).is_some_and(|r| r.ready && !r.compose.is_empty()) {
                    let pick = |k: &str| match get(&d, k) {
                        Some(v @ Val::Obj(_)) => Some(v),
                        _ => None,
                    };
                    compose = Some(Compose {
                        items: crate::meeting::items(pick("items"))?,
                        on: crate::meeting::on_flags(pick("extra")),
                    });
                }
                Self::Run(Run {
                    rid,
                    tg,
                    dl,
                    q,
                    compose,
                })
            }
            Route::LogoSelect => {
                let d = body_obj(ct, body)?;
                Self::LogoSelect(head(&str_or_empty(get(&d, "name")), 80).to_owned())
            }
            Route::LogoUpload => {
                // name: str = "로고" — 둘 이상 · 깨진 %XX 는 넘긴다
                let name = query_one(query, "name")?;
                if name.as_deref().is_some_and(|n| n.contains('\u{fffd}')) {
                    return None;
                }
                let name = name.unwrap_or_else(|| "로고".to_owned());
                let name = if name.is_empty() {
                    "로고".to_owned()
                } else {
                    name
                };
                // int(request.headers.get("content-length") or 0)
                let too_big = match headers.get(header::CONTENT_LENGTH) {
                    None => false,
                    Some(v) => v.to_str().ok()?.trim().parse::<u64>().ok()? > LOGO_MAX as u64,
                };
                Self::LogoUpload {
                    name: head(&name, 80).to_owned(),
                    data: body.to_vec(),
                    too_big,
                }
            }
            Route::LayoutPut => Self::Layout(layout_body(&body_obj(ct, body)?)?),
            Route::LayoutReset => Self::LayoutReset,
            Route::MetaPut => {
                let rid = path.strip_prefix("/api/reports/meta/")?;
                if rid.is_empty() || rid.contains('/') {
                    return None;
                }
                let d = body_obj(ct, body)?;
                if rep(rid).is_none() {
                    return Some(Self::MetaUnknown);
                }
                let refs = match get(&d, "refs") {
                    Some(v) if v.truthy() => match v {
                        Val::List(l) => l.iter().take(30).cloned().collect(),
                        Val::Str(_) => Vec::new(), // 글자를 돌면 dict 가 아니다
                        _ => return None,          // 자르기 TypeError(500)
                    },
                    _ => Vec::new(),
                };
                let refs = refs
                    .iter()
                    .filter_map(|x| match x {
                        Val::Obj(o) => {
                            let name = str_or_empty(get(o, "name"));
                            let name = strip(&name);
                            (!name.is_empty()).then(|| {
                                let w = str_or_empty(get(o, "where"));
                                (head(name, 80).to_owned(), head(strip(&w), 120).to_owned())
                            })
                        }
                        _ => None,
                    })
                    .collect();
                let memo = str_or_empty(get(&d, "memo"));
                Self::Meta {
                    rid: rid.to_owned(),
                    refs,
                    memo: head(strip(&memo), 2000).to_owned(),
                }
            }
            Route::WaitSet => {
                let d = body_obj(ct, body)?;
                let rid = str_or_empty(get(&d, "id"));
                let opts = match get(&d, "opts") {
                    Some(v @ Val::Obj(_)) => v.clone(),
                    _ => Val::Obj(Vec::new()),
                };
                Self::WaitSet {
                    rid,
                    opts,
                    tg: matches!(get(&d, "tg"), Some(Val::Bool(true))),
                }
            }
            Route::WaitCancel => {
                // id: str — 빠짐(422) · 둘 이상 · 깨진 %XX 는 넘긴다
                let id = query_one(query, "id")??;
                if id.contains('\u{fffd}') {
                    return None;
                }
                Self::WaitCancel(id)
            }
            _ => return None,
        })
    }

    /// 바깥(보고서 서버 · 텔레그램)을 부르거나 state 파일(17시 대기)을 쓰는가 — 아니면 DB 만 쓴다.
    pub fn outbound(&self) -> bool {
        matches!(
            self,
            Self::Run(_)
                | Self::LogoSelect(_)
                | Self::LogoUpload { .. }
                | Self::WaitSet { .. }
                | Self::WaitCancel(_)
        )
    }
}

/// set_layout 의 본문 — Ok(저장할 값) · Err(400 글). 파이썬 판이 500 을 낼 모양이면 None.
fn layout_body(d: &[(String, Val)]) -> Option<Result<Val, String>> {
    let groups: Vec<String> = iter_or_empty(get(d, "groups"))?
        .iter()
        .map(|g| head(strip(&g.py_str()), 20).to_owned())
        .collect();
    let mut uniq = groups.clone();
    uniq.sort();
    uniq.dedup();
    if groups.is_empty()
        || groups.len() > 30
        || uniq.len() != groups.len()
        || groups.iter().any(String::is_empty)
    {
        return Some(Err("폴더 이름은 1~20자, 겹치지 않게, 30개까지".into()));
    }
    let place_src = match get(d, "place") {
        Some(Val::Obj(o)) => o.clone(),
        Some(v) if v.truthy() => return None, // .items() 가 없다
        _ => Vec::new(),
    };
    let place: Vec<(String, Val)> = place_src
        .into_iter()
        .filter_map(|(k, v)| {
            let v = v.py_str();
            (rep(&k).is_some() && groups.contains(&v)).then_some((k, Val::Str(v)))
        })
        .collect();
    let mut order: Vec<Val> = Vec::new();
    for x in iter_or_empty(get(d, "order"))? {
        let x = x.py_str();
        if rep(&x).is_some() && !order.iter().any(|o| matches!(o, Val::Str(y) if *y == x)) {
            order.push(Val::Str(x));
        }
    }
    Some(Ok(Val::Obj(vec![
        (
            "groups".into(),
            Val::List(groups.into_iter().map(Val::Str).collect()),
        ),
        ("place".into(), Val::Obj(place)),
        ("order".into(), Val::List(order)),
    ])))
}

/// DB 만 쓰는 셋(폴더 · 차례 · 참고자료). 쓰기 문이 로그인 판단 · 반복 제한을 지난 뒤 부른다.
pub fn db_handle(req: Req, who: &Who, con: &Connection) -> Out {
    let run = || -> anyhow::Result<Out> {
        Ok(match req {
            Req::Layout(Err(m)) => detail(400, &m),
            Req::Layout(Ok(v)) => {
                put_setting(con, LAYOUT_KEY, &v)?;
                layout_reply(con)?
            }
            Req::LayoutReset => {
                put_setting(con, LAYOUT_KEY, &Val::Obj(Vec::new()))?;
                layout_reply(con)?
            }
            Req::MetaUnknown => detail(400, "모르는 보고서"),
            Req::Meta { rid, refs, memo } => {
                let Some(m) = stored(con, META_KEY)? else {
                    anyhow::bail!("못 읽는 report_meta");
                };
                let mut m = meta_of(m);
                let by = match who {
                    Who::User(a) if !a.name.is_empty() => a.name.clone(),
                    Who::User(a) => a.login.clone(),
                    _ => String::new(),
                };
                if refs.is_empty() && memo.is_empty() {
                    m.retain(|(k, _)| *k != rid);
                } else {
                    let refs = refs
                        .into_iter()
                        .map(|(n, w)| {
                            Val::Obj(vec![
                                ("name".into(), Val::Str(n)),
                                ("where".into(), Val::Str(w)),
                            ])
                        })
                        .collect();
                    set(
                        &mut m,
                        &rid,
                        Val::Obj(vec![
                            ("refs".into(), Val::List(refs)),
                            ("memo".into(), Val::Str(memo)),
                            ("by".into(), Val::Str(head(&by, 40).to_owned())),
                            (
                                "at".into(),
                                Val::Str(Local::now().format("%Y-%m-%d %H:%M").to_string()),
                            ),
                        ]),
                    );
                }
                put_setting(con, META_KEY, &Val::Obj(m.clone()))?;
                let one = get(&m, &rid).filter(|v| v.truthy()).cloned();
                match one.map(|v| to_json(&v)) {
                    None => ok(&json!({})),
                    Some(Some(v)) => ok(&v),
                    Some(None) => internal(),
                }
            }
            _ => internal(),
        })
    };
    run().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "보고서 창 설정 쓰기 실패");
        internal()
    })
}

fn layout_reply(con: &Connection) -> anyhow::Result<Out> {
    let Some(s) = stored(con, LAYOUT_KEY)? else {
        return Ok(internal());
    };
    Ok(match layout_of(&s) {
        Some(l) => ok(&l.json()),
        None => internal(),
    })
}

// ── 읽기 경로 ───────────────────────────────────────────────────────

pub async fn wait(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |db, _| {
        Ok(wait_state(&db.state.join("reports_wait.json"))
            .map(|w| ported::json(&json!({"wait": w}))))
    })
    .await
}

const WAIT_KEYS: [&str; 9] = [
    "state", "status", "since", "until", "at", "name", "tg", "tg_st", "why",
];

fn wait_state(file: &Path) -> Option<Value> {
    let d = match std::fs::read(file) {
        Ok(b) => match py_loads(std::str::from_utf8(&b).ok()?)? {
            Value::Object(d) => d,
            _ => return None, // d.items() 가 없다
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(_) => return None,
    };
    let mut out = Map::new();
    for (k, v) in d {
        let Value::Object(v) = v else {
            return None; // v.get 이 없다
        };
        let one: Map<String, Value> = WAIT_KEYS
            .iter()
            .map(|x| ((*x).to_owned(), v.get(*x).cloned().unwrap_or(Value::Null)))
            .collect();
        out.insert(k, Value::Object(one));
    }
    Some(Value::Object(out))
}

/// GET /api/reports/wait/file?id= — 17시 대기로 만들어 둔 파일(파이썬 판 reports.wait_file). state 를 읽기만 한다.
pub async fn wait_file(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let id = query_one(req.uri().query(), "id");
    ported::read(app, peer, req, move |db, _| {
        // 빠짐(422) · 둘 이상 · 깨진 %XX 는 넘긴다
        let Some(Some(id)) = id.filter(|i| i.as_deref().is_none_or(|s| !s.contains('\u{fffd}')))
        else {
            return Ok(None);
        };
        Ok(wait_file_of(&db.state, &id))
    })
    .await
}

fn wait_file_of(state: &Path, rid: &str) -> Option<Response> {
    let d = match std::fs::read(state.join("reports_wait.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return None,
        Ok(b) => match cpyjson::loads(std::str::from_utf8(&b).ok()?).ok()? {
            Val::Obj(d) => d,
            _ => return None,
        },
    };
    let none = || {
        let mut r = ported::json(&json!({"detail": "준비된 17시 보고서가 없습니다"}));
        *r.status_mut() = StatusCode::NOT_FOUND;
        Some(r)
    };
    let x = match get(&d, rid) {
        Some(Val::Obj(x)) => x.clone(),
        Some(v) if v.truthy() => return None, // x.get 이 없다
        _ => Vec::new(),
    };
    if !matches!(get(&x, "state"), Some(Val::Str(s)) if s == "ready") {
        return none();
    }
    let file = match get(&x, "file") {
        Some(Val::Str(f)) if !f.is_empty() => f.clone(),
        Some(v) if v.truthy() => return None, // Path / 글 아님
        _ => return none(),
    };
    let path = state.join("reports").join(&file);
    if !path.is_file() {
        return none();
    }
    let Some(Val::Str(name)) = get(&x, "name") else {
        return None; // disposition(글 아님) — 파이썬 판 500
    };
    let data = std::fs::read(&path).ok()?;
    file_response(
        data,
        "application/x-hwp",
        name,
        &[("cache-control", "no-store")],
    )
}

fn file_response(data: Vec<u8>, ct: &str, name: &str, more: &[(&str, &str)]) -> Option<Response> {
    let mut b = Response::builder()
        .header(header::CONTENT_TYPE, ct)
        .header(header::CONTENT_DISPOSITION, disposition(name));
    for (k, v) in more {
        b = b.header(*k, *v);
    }
    b.body(Body::from(data)).ok()
}

/// GET /api/reports — 보고서 창 목록. 스위치가 꺼져 있으면 파이썬 판(그 판의 키 유무를 보여 준다).
pub async fn listing(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(out) = app.out.clone() else {
        return proxy::send(&app.up, peer, req).await;
    };
    let tg = out.tg.is_some();
    ported::read(app, peer, req, move |db, con| {
        Ok(listing_json(db, con, tg)?.map(|v| ported::json(&v)))
    })
    .await
}

fn listing_json(db: &Db, con: &Connection, tg: bool) -> anyhow::Result<Option<Value>> {
    let (Some(lay), Some(mt)) = (stored(con, LAYOUT_KEY)?, stored(con, META_KEY)?) else {
        return Ok(None);
    };
    let Some(lay) = layout_of(&lay) else {
        return Ok(None);
    };
    let mt = meta_of(if mt.truthy() {
        mt
    } else {
        Val::Obj(Vec::new())
    });
    // rank = {rid: i} — 같은 것이 둘이면 뒤 자리
    let rank = |id: &str| lay.order.iter().rposition(|x| x == id);
    let mut reps: Vec<&Rep> = REG.reps.iter().collect();
    if reps.iter().any(|r| rank(&r.id).is_none()) {
        return Ok(None); // rank[...] KeyError
    }
    reps.sort_by_key(|r| rank(&r.id));
    let dir = snaps(db).join("_reports");
    let mut rows = Vec::new();
    for r in reps {
        let mut row = r.view.clone();
        let place = lay
            .place
            .iter()
            .find(|(k, _)| *k == r.id)
            .map(|(_, g)| g.clone());
        let meta = match get(&mt, &r.id).filter(|v| v.truthy()) {
            None => Value::Null,
            Some(v) => match to_json(v) {
                Some(v) => v,
                None => return Ok(None),
            },
        };
        let Ok(spl) = spl(&dir, &r.id) else {
            return Ok(None);
        };
        for (k, v) in [
            ("group", json!(place)),
            ("home", json!(r.group)),
            ("meta", meta),
            ("wait", json!(r.wait)),
            ("compose", json!(r.compose)),
            ("brief", json!(r.brief)),
            ("spl", spl),
            ("broken", json!(r.broken)),
            ("thumb", json!(THUMBS.contains(&r.id.as_str()))),
        ] {
            row.insert(k.to_owned(), v);
        }
        rows.push(Value::Object(row));
    }
    let missing: Vec<&str> = if tg {
        vec![]
    } else {
        vec!["TELEGRAM_BOT_TOKEN · TELEGRAM_CHAT_ID"]
    };
    Ok(Some(json!({
        "reports": rows,
        "groups": lay.groups,
        "ready": true,
        "tg": tg,
        "demo": false,
        "missing": missing,
    })))
}

/// 보고서 서버를 부르는 GET 경로의 공통 — 스위치 · 로그인(유효한 접속) · 받는 곳 local 일 때만 `make`.
async fn outbound_get<F, Fut>(app: AppState, peer: SocketAddr, req: Request, make: F) -> Response
where
    F: FnOnce(std::sync::Arc<Outbound>) -> Fut,
    Fut: std::future::Future<Output = Option<Response>>,
{
    if let Some(out) = app.out.clone()
        && ported::allowed(&app, req.method().clone(), req.headers().clone()).await
        && let Some(res) = make(out).await
    {
        return res;
    }
    proxy::send(&app.up, peer, req).await
}

/// HTTPException(code, detail) — 보안 머리를 단다.
fn http_err(code: u16, msg: &str) -> Response {
    let mut r = ported::json(&json!({"detail": msg}));
    *r.status_mut() = StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_GATEWAY);
    ported::stamp(r)
}

/// 잡지 않은 예외 — starlette ServerErrorMiddleware 의 500(보안 머리 없음).
fn crash() -> Response {
    let mut r = (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "Internal Server Error",
    )
        .into_response();
    r.headers_mut()
        .insert("x-gn-by", HeaderValue::from_static("rust"));
    r
}

struct Got {
    status: u16,
    body: Vec<u8>,
}

async fn send(rb: reqwest::RequestBuilder) -> Result<Got, String> {
    let res = rb.send().await.map_err(|e| httpx_text(&e))?;
    let status = res.status().as_u16();
    let body = res.bytes().await.map_err(|e| httpx_text(&e))?;
    Ok(Got {
        status,
        body: body.to_vec(),
    })
}

/// 파이썬 판 reports._jaenan 의 실패.
enum JErr {
    /// 보고서 서버 400(ValueError)
    Value(String),
    /// 연결 실패 · 그 밖의 상태(RuntimeError)
    Runtime(String),
    /// 잡지 않은 예외(500)
    Crash,
}

async fn jaenan(out: &Outbound, rb: reqwest::RequestBuilder) -> Result<Got, JErr> {
    let got = send(rb.header(header::AUTHORIZATION, out.bearer()))
        .await
        .map_err(|t| JErr::Runtime(out.mask(&format!("보고서 서버에 연결하지 못했다 — {t}"))))?;
    if got.status != 200 {
        let why = match loads_bytes(&got.body) {
            Ok(Val::Obj(d)) => get(&d, "error").cloned().unwrap_or(Val::Null),
            Ok(_) => return Err(JErr::Crash),
            Err(_) => s(""),
        };
        let msg = if why.truthy() {
            why.py_str()
        } else {
            format!("보고서 서버 {}", got.status)
        };
        let msg = out.mask(&msg);
        return Err(if got.status == 400 {
            JErr::Value(msg)
        } else {
            JErr::Runtime(msg)
        });
    }
    Ok(got)
}

fn url(out: &Outbound, path: &str) -> String {
    format!("{}{path}", out.report)
}

/// GET /api/reports/progress — 보고서 서버가 지금 만드는 것(4초).
pub async fn progress(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    outbound_get(app, peer, req, |out| async move {
        let rb = out
            .quick
            .get(url(&out, "/api/progress"))
            .header(header::AUTHORIZATION, out.bearer())
            .header(header::USER_AGENT, "gn-monitor/1");
        let body = match send(rb).await {
            Err(_) => Some(json!({"running": false, "err": "보고서 서버에 묻지 못했다"})),
            Ok(g) if g.status != 200 => progress_of(&Val::Obj(Vec::new())),
            Ok(g) => match loads_bytes(&g.body) {
                Err(_) => Some(json!({"running": false, "err": "보고서 서버에 묻지 못했다"})),
                Ok(j) => progress_of(&j),
            },
        };
        Some(match body {
            Some(b) => {
                let mut r = ported::json(&b);
                r.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                ported::stamp(r)
            }
            None => crash(),
        })
    })
    .await
}

fn progress_of(j: &Val) -> Option<Value> {
    const KEEP: [&str; 6] = ["running", "job", "elapsed", "calls", "last", "basis"];
    let Val::Obj(d) = j else {
        return None; // j.get 이 없다
    };
    let pick = |d: &[(String, Val)]| -> Option<Map<String, Value>> {
        KEEP.iter()
            .map(|k| Some(((*k).to_owned(), to_json(get(d, k).unwrap_or(&Val::Null))?)))
            .collect()
    };
    let mut out = if d.is_empty() {
        let mut m = Map::new();
        m.insert("running".into(), Value::Bool(false));
        m
    } else {
        pick(d)?
    };
    let jobs = iter_or_empty(get(d, "jobs"))?
        .iter()
        .map(|x| match x {
            Val::Obj(x) => pick(x).map(Value::Object),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    out.insert("jobs".into(), Value::Array(jobs));
    Some(Value::Object(out))
}

/// GET /api/reports/phrases — 상황판단회의 문구 후보(보고서 서버, 5분 기억).
pub async fn phrases(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    outbound_get(app, peer, req, |out| async move {
        let cached = out.phrases.lock().ok().and_then(|c| {
            c.as_ref()
                .filter(|(t, _)| t.elapsed().as_secs() < PH_TTL)
                .map(|(_, v)| v.clone())
        });
        if let Some(v) = cached {
            return Some(ported::stamp(ported::json(&v)));
        }
        let got = jaenan(&out, out.short.get(url(&out, "/api/phrases/meeting"))).await;
        let j = match got {
            Ok(g) => match loads_bytes(&g.body) {
                Ok(j) => j,
                Err(m) => return Some(http_err(502, head(&out.mask(&m), 200))),
            },
            Err(JErr::Value(m) | JErr::Runtime(m)) => {
                return Some(http_err(502, head(&out.mask(&m), 200)));
            }
            Err(JErr::Crash) => return Some(crash()),
        };
        let Some(v) = phrases_of(&j) else {
            return Some(crash());
        };
        if let Ok(mut c) = out.phrases.lock() {
            *c = Some((Instant::now(), v.clone()));
        }
        Some(ported::stamp(ported::json(&v)))
    })
    .await
}

fn phrases_of(j: &Val) -> Option<Value> {
    let Val::Obj(d) = j else {
        return None;
    };
    let pick = |xs: Option<&Val>| -> Option<Value> {
        let mut out = Vec::new();
        for x in iter_or_empty(xs)? {
            let Val::Obj(x) = x else { continue };
            if !get(&x, "text").is_some_and(Val::truthy) {
                continue;
            }
            let kinds: Vec<Value> = iter_or_empty(get(&x, "kinds"))?
                .into_iter()
                .filter_map(|k| match k {
                    Val::Str(k) if REG.kinds.contains(&k) => Some(Value::String(k)),
                    _ => None,
                })
                .collect();
            let subs: Vec<Value> = iter_or_empty(get(&x, "subs"))?
                .iter()
                .map(|y| Value::String(y.py_str()))
                .collect();
            out.push(json!({"text": str_or_empty(get(&x, "text")), "kinds": kinds, "subs": subs}));
        }
        Some(Value::Array(out))
    };
    Some(json!({"유의사항": pick(get(d, "유의사항"))?, "조치계획": pick(get(d, "조치계획"))?}))
}

/// GET /api/reports/logos — 로고 그림 목록 · 고른 것.
pub async fn logos(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    outbound_get(app, peer, req, |out| async move {
        let got = match jaenan(&out, out.short.get(url(&out, "/api/logos"))).await {
            Ok(g) => g,
            Err(JErr::Runtime(m)) => return Some(http_err(502, head(&out.mask(&m), 200))),
            // ValueError(보고서 서버 400)는 이 처리기가 잡지 않는다
            Err(JErr::Value(_) | JErr::Crash) => return Some(crash()),
        };
        let Ok(Val::Obj(j)) = loads_bytes(&got.body) else {
            return Some(crash());
        };
        let list = (|| {
            iter_or_empty(get(&j, "logos"))?
                .iter()
                .map(|x| match x {
                    Val::Obj(x) => Some(json!({
                        "name": to_json(get(x, "name")?)?,
                        "user": get(x, "user").is_some_and(Val::truthy),
                    })),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
        })();
        let sel = to_json(get(&j, "selected").unwrap_or(&Val::Null));
        let def = to_json(get(&j, "default").unwrap_or(&Val::Null));
        Some(match (list, sel, def) {
            (Some(l), Some(s), Some(d)) => ported::stamp(ported::json(
                &json!({"logos": l, "selected": s, "default": d}),
            )),
            _ => crash(),
        })
    })
    .await
}

/// GET /api/reports/logos/img?name= — 로고 그림 바이트.
pub async fn logo_img(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let name = query_one(req.uri().query(), "name");
    outbound_get(app, peer, req, |out| async move {
        let name = name??;
        if name.contains('\u{fffd}') {
            return None;
        }
        let rb = out
            .short
            .get(url(&out, "/api/logos/img"))
            .query(&[("name", name.as_str())]);
        Some(match jaenan(&out, rb).await {
            Ok(g) => {
                let r = Response::builder()
                    .header(header::CONTENT_TYPE, "image/png")
                    .header(header::CACHE_CONTROL, "private, max-age=300")
                    .body(Body::from(g.body));
                match r {
                    Ok(r) => ported::stamp(r),
                    Err(_) => crash(),
                }
            }
            Err(JErr::Value(m) | JErr::Runtime(m)) => http_err(404, head(&out.mask(&m), 200)),
            Err(JErr::Crash) => crash(),
        })
    })
    .await
}

// ── 바깥을 부르는 쓰기(쓰기 문 안에서) ──────────────────────────────

/// 쓰기 문이 로그인 판단 · 반복 제한을 지난 뒤 부른다. `state` 는 파이썬 판 config.STATE(태풍 브리핑 share 폴더).
pub async fn call(req: Req, cx: &Ctx<'_>) -> Option<Out> {
    let out: &Outbound = cx.out;
    Some(match req {
        Req::Run(r) => return run(r, cx).await,
        Req::WaitSet { rid, opts, tg } => return wait::set(cx, &rid, opts, tg),
        Req::WaitCancel(rid) => return wait::cancel(&cx.db.state, &rid),
        Req::LogoSelect(name) => {
            let body = Val::Obj(vec![("name".into(), Val::Str(name))]);
            let rb = out
                .short
                .put(url(out, "/api/logos/selected"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(compact_json(&body));
            match jaenan(out, rb).await {
                Ok(g) => match loads_bytes(&g.body) {
                    Ok(Val::Obj(j)) => match get(&j, "selected").filter(|v| v.truthy()) {
                        None => ok(&json!({"selected": ""})),
                        Some(v) => match to_json(v) {
                            Some(v) => ok(&json!({"selected": v})),
                            None => internal(),
                        },
                    },
                    Ok(_) => internal(),
                    Err(m) => detail(400, &m),
                },
                Err(JErr::Value(m)) => detail(400, &m),
                Err(JErr::Runtime(m)) => detail(502, head(&out.mask(&m), 200)),
                Err(JErr::Crash) => internal(),
            }
        }
        Req::LogoUpload {
            name,
            data,
            too_big,
        } => {
            if too_big || data.is_empty() || data.len() > LOGO_MAX {
                return Some(detail(400, "그림은 2MB 이하로 올려 주세요"));
            }
            if logo_kind(&data).is_none() {
                return Some(detail(400, "PNG · JPG · WEBP 그림만 올릴 수 있습니다"));
            }
            let rb = out
                .short
                .post(url(out, "/api/logos"))
                .query(&[("name", name.as_str())])
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(data);
            match jaenan(out, rb).await {
                Ok(g) => match loads_bytes(&g.body) {
                    Ok(Val::Obj(j)) => match get(&j, "name").filter(|v| v.truthy()) {
                        None => ok(&json!({"name": ""})),
                        Some(v) => match to_json(v) {
                            Some(v) => ok(&json!({"name": v})),
                            None => internal(),
                        },
                    },
                    Ok(_) => internal(),
                    Err(m) => detail(400, &m),
                },
                Err(JErr::Value(m)) => detail(400, &m),
                Err(JErr::Runtime(m)) => detail(502, head(&out.mask(&m), 200)),
                Err(JErr::Crash) => internal(),
            }
        }
        _ => internal(),
    })
}

/// httpx `json=` 본문 — `json.dumps(ensure_ascii=False, separators=(",", ":"))`.
fn compact_json(v: &Val) -> Vec<u8> {
    to_json(v).map_or_else(Vec::new, |j| j.to_string().into_bytes())
}

/// 파이썬 판 reports.logo_kind
fn logo_kind(d: &[u8]) -> Option<&'static str> {
    if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if d.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// 파이썬 판 reports.fetch 의 실패.
enum Fail {
    /// RuntimeError — 502 (토큰을 지운 글)
    Runtime(String),
    /// Waiting — 17시 발표 전(글 = 보고서 서버의 status, 토큰을 지운 것). 처리기는 잡지 않는다(500), 대기 한 바퀴는 잡는다
    Waiting(String),
    /// 잡지 않은 예외 — 500
    Crash,
}

/// 보고서 하나를 만들어 받는다 → (파일들, 브리핑 바이트, basis, warn).
struct Fetched {
    files: Vec<(String, Vec<u8>)>,
    brief: Option<Vec<u8>>,
    basis: Vec<Val>,
    warn: String,
}

/// 파이썬 판 reports._file_url — 받은 파일 주소가 보고서 서버 그 자리인가(`@다른곳` 이면 토큰이 밖으로 간다).
/// 못 읽는 주소는 파이썬 판도 InvalidURL(500).
fn file_url(base: &str, full: &str) -> Result<reqwest::Url, Fail> {
    let b = reqwest::Url::parse(base).map_err(|_| Fail::Crash)?;
    let u = reqwest::Url::parse(full).map_err(|_| Fail::Crash)?;
    let same = u.scheme() == b.scheme()
        && u.host_str() == b.host_str()
        && u.port_or_known_default() == b.port_or_known_default()
        && u.username().is_empty()
        && u.password().is_none();
    if !same {
        // 보고서 서버 밖 주소로는 토큰을 보내지 않는다
        tracing::warn!("보고서 서버가 준 파일 주소가 그 서버 밖을 가리킨다 — 받지 않는다");
        return Err(Fail::Runtime(
            "보고서 파일 주소가 보고서 서버 밖이다".into(),
        ));
    }
    Ok(u)
}

/// 지금 [`fetch`] 로 만들고 있는 보고서 수
static MAKING: AtomicUsize = AtomicUsize::new(0);

struct Making;
impl Making {
    fn start() -> Self {
        MAKING.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for Making {
    fn drop(&mut self) {
        MAKING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 이 서버가 보고서를 만들고 있나 — 키를 바꿔 스스로 끝내기 전에 본다(keys/win.rs)
pub(crate) fn busy() -> bool {
    MAKING.load(Ordering::SeqCst) > 0 || wait::ticking()
}

/// 보고서 서버가 만들고 있다고 하나(4초 안에 답이 없으면 아니라고 본다) — 만드는 동안 이 서버의 자료를 읽는다
pub(crate) async fn making(out: &Outbound) -> bool {
    let rb = out
        .quick
        .get(url(out, "/api/progress"))
        .header(header::AUTHORIZATION, out.bearer());
    match send(rb).await {
        Ok(g) if g.status == 200 => loads_bytes(&g.body)
            .ok()
            .and_then(|j| progress_of(&j))
            .is_some_and(|v| v["running"] == true),
        _ => false,
    }
}

/// `post` = 작성 창 보고서의 (본문 JSON, 이번 요청에 넣은 우리 자료 시각) — 있으면 POST.
async fn fetch(
    out: &Outbound,
    r: &Rep,
    q: &[(String, String)],
    post: Option<(String, Vec<Val>)>,
) -> Result<Fetched, Fail> {
    let _making = Making::start();
    let conn = |t: String| Fail::Runtime(out.mask(&format!("보고서 서버에 연결하지 못했다 — {t}")));
    let run_url = url(out, &format!("/api/run/{}", r.job));
    let (mut rb, local) = match post {
        Some((body, local)) => (
            out.long
                .post(run_url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(body),
            local,
        ),
        None => (out.long.get(run_url), Vec::new()),
    };
    if !q.is_empty() {
        rb = rb.query(q);
    }
    let res = send(rb.header(header::AUTHORIZATION, out.bearer()))
        .await
        .map_err(conn)?;
    let j = match loads_bytes(&res.body) {
        Ok(Val::Obj(d)) => d,
        Ok(_) => return Err(Fail::Crash),
        Err(_) => Vec::new(),
    };
    if res.status == 200 && get(&j, "waiting").is_some_and(Val::truthy) {
        let st = match get(&j, "status").filter(|v| v.truthy()) {
            Some(v) => v.py_str(),
            None => "17시 발표 전".into(),
        };
        return Err(Fail::Waiting(out.mask(&st)));
    }
    let files_v = get(&j, "files");
    if res.status != 200
        || !get(&j, "ok").is_some_and(Val::truthy)
        || !files_v.is_some_and(Val::truthy)
    {
        let why = match get(&j, "error").filter(|v| v.truthy()) {
            Some(v) => v.py_str(),
            None => "파일을 만들지 못했다".into(),
        };
        return Err(Fail::Runtime(
            out.mask(&format!("보고서 서버 {} — {why}", res.status)),
        ));
    }
    let files = files_v.and_then(py_iter).ok_or(Fail::Crash)?;
    let names = match get(&j, "names").filter(|v| v.truthy()) {
        Some(n) => py_iter(n).ok_or(Fail::Crash)?,
        None => files
            .iter()
            .map(|f| match f {
                Val::Str(f) => Ok(s(f.rsplit_once('/').map_or(f.as_str(), |(_, t)| t))),
                _ => Err(Fail::Crash),
            })
            .collect::<Result<_, _>>()?,
    };
    let pairs: Vec<(Val, Val)> = files.into_iter().zip(names).collect();
    let mut hwp = Vec::new();
    for (f, n) in &pairs {
        let Val::Str(fs) = f else {
            return Err(Fail::Crash); // x[0].lower()
        };
        let low = fs.to_lowercase();
        if low.ends_with(".hwp") || low.ends_with(".hwpx") {
            hwp.push((f.clone(), n.clone()));
        }
    }
    let take: Vec<(Val, Val)> = if hwp.is_empty() {
        pairs.clone()
    } else {
        hwp.into_iter().take(1).collect()
    };
    let now = Local::now().naive_local();
    let mut got_files = Vec::new();
    for (f, stored) in take {
        let Val::Str(f) = f else {
            return Err(Fail::Crash);
        };
        let u = file_url(&out.report, &url(out, &f))?;
        let got = send(out.long.get(u).header(header::AUTHORIZATION, out.bearer()))
            .await
            .map_err(conn)?;
        if got.status != 200 || got.body.is_empty() {
            return Err(Fail::Runtime(
                out.mask(&format!("보고서 파일을 받지 못했다({})", got.status)),
            ));
        }
        let Val::Str(stored) = stored else {
            return Err(Fail::Crash); // re.match(글 아님)
        };
        got_files.push((file_name(&stored, r, now), got.body));
    }
    let mut brief = None;
    let mut brief_at = None;
    for (f, stored) in &pairs {
        let Val::Str(st) = stored else {
            return Err(Fail::Crash); // stored.endswith
        };
        if st.ends_with(".brief.json") && brief_at.is_none() {
            brief_at = Some(f.clone());
        }
    }
    if let Some(f) = brief_at {
        let Val::Str(f) = f else {
            return Err(Fail::Crash);
        };
        let u = file_url(&out.report, &url(out, &f))?;
        let got = send(out.long.get(u).header(header::AUTHORIZATION, out.bearer()))
            .await
            .map_err(conn)?;
        if got.status == 200 && !got.body.is_empty() {
            brief = Some(got.body);
        }
    }
    let mut basis = Vec::new();
    for x in iter_or_empty(get(&j, "basis")).ok_or(Fail::Crash)? {
        if let Val::Obj(x) = x {
            basis.push(Val::Obj(vec![
                ("name".into(), s(head(&py_str_of(get(&x, "name")), 60))),
                ("at".into(), s(head(&py_str_of(get(&x, "at")), 120))),
            ]));
        }
    }
    basis.truncate(20);
    basis.extend(local);
    let warn = warn_text(get(&j, "warn")).ok_or(Fail::Crash)?;
    if !warn.is_empty() {
        basis.insert(
            0,
            Val::Obj(vec![
                ("name".into(), s("⚠️ 기상청 조회 실패 — 그 칸 확인 필요")),
                ("at".into(), s(&warn)),
                ("warn".into(), Val::Bool(true)),
            ]),
        );
    }
    Ok(Fetched {
        files: got_files,
        brief,
        basis,
        warn,
    })
}

/// 파이썬 int(참거짓 포함) 값.
fn py_int(v: &Val) -> Option<Result<i128, ()>> {
    match v {
        Val::Bool(b) => Some(Ok(i128::from(*b))),
        Val::Int(i) => Some(i.parse().map_err(|_| ())),
        _ => None,
    }
}

/// 파이썬 판 reports.warn_text
fn warn_text(warn: Option<&Val>) -> Option<String> {
    let mut out = Vec::new();
    for x in iter_or_empty(warn)? {
        let Val::Obj(x) = x else { continue };
        let (Some(label), Some(f), Some(t)) = (get(&x, "label"), get(&x, "fail"), get(&x, "total"))
        else {
            continue;
        };
        if !label.truthy() {
            continue;
        }
        let (Some(fi), Some(ti)) = (py_int(f), py_int(t)) else {
            continue;
        };
        let (Ok(fi), Ok(ti)) = (fi, ti) else {
            return None; // i128 밖 — 셈을 장담 못 함
        };
        out.push(format!(
            "{} {}/{}번{}",
            head(&label.py_str(), 20),
            f.py_str(),
            t.py_str(),
            if fi >= ti { "(못 받음)" } else { "" }
        ));
    }
    out.truncate(10);
    Some(out.join(" · "))
}

/// 파이썬 `secrets.token_urlsafe(12)`
fn token_urlsafe() -> Option<String> {
    use base64::Engine;
    let mut b = [0u8; 12];
    getrandom::getrandom(&mut b).ok()?;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b))
}

/// 파이썬 판 share.save — 태풍 브리핑 자료를 state/share/<토큰>.json 에 두고 토큰. Err 는 파이썬 판도 링크 없이 넘어가는 것.
fn share_save(state: &Path, data: &[u8]) -> Result<String, String> {
    if data.len() > SHARE_MAX {
        return Err("브리핑 자료가 너무 크다".into());
    }
    let text = std::str::from_utf8(data).map_err(|e| e.to_string())?;
    let d = cpyjson::loads(text).map_err(|e| format!("{e:?}"))?;
    let ok = matches!(&d, Val::Obj(o)
        if matches!(get(o, "frames"), Some(Val::List(_)))
            && py_str_of(Some(get(o, "base").unwrap_or(&s("")))).starts_with("data:image/"));
    if !ok {
        return Err("브리핑 자료 꼴이 아니다".into());
    }
    let dir = state.join("share");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // _prune — 30일 지난 것
    let cut = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 86400);
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".json"))
                && std::fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t < cut)
            {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    let tok = token_urlsafe().ok_or("난수")?;
    std::fs::write(dir.join(format!("{tok}.json")), data).map_err(|e| e.to_string())?;
    Ok(tok)
}

/// httpx 의 multipart 이름 값 — `"` → %22, `\` → `\\`, 제어 글자(ESC 빼고) → %XX.
fn form_param(name: &str, value: &str) -> String {
    let mut v = String::new();
    for c in value.chars() {
        match c {
            '"' => v.push_str("%22"),
            '\\' => v.push_str("\\\\"),
            c if (c as u32) <= 0x1f && c != '\x1b' => v.push_str(&format!("%{:02X}", c as u32)),
            c => v.push(c),
        }
    }
    format!("{name}=\"{v}\"")
}

/// 파이썬 판 reports.send_tg — 그림은 sendPhoto · GIF 는 sendAnimation · 나머지는 sendDocument.
async fn send_tg(out: &Outbound, name: &str, data: &[u8], caption: &str) -> Result<(), String> {
    let Some(tg) = &out.tg else {
        return Err("텔레그램 키(TELEGRAM_BOT_TOKEN · TELEGRAM_CHAT_ID)가 없다".into());
    };
    let ct = media(name);
    let (method, field) = match ct {
        "image/png" => ("sendPhoto", "photo"),
        "image/gif" => ("sendAnimation", "animation"),
        _ => ("sendDocument", "document"),
    };
    let mut rnd = [0u8; 16];
    getrandom::getrandom(&mut rnd).map_err(|e| e.to_string())?;
    let boundary: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
    let mut body = Vec::new();
    for (k, v) in [
        ("chat_id", tg.chat.as_str()),
        ("caption", head(caption, 1000)),
    ] {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; {}\r\n\r\n{v}\r\n",
                form_param("name", k)
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; {}; {}\r\nContent-Type: {ct}\r\n\r\n",
            form_param("name", field),
            form_param("filename", name)
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let rb = out
        .tg_client
        .post(format!("{}/bot{}/{method}", tg.api, tg.token))
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body);
    match send(rb).await {
        Ok(g) if g.status == 200 => Ok(()),
        Ok(g) => Err(format!("텔레그램 {}", g.status)),
        Err(t) => Err(out.mask(&format!("텔레그램에 연결하지 못했다 — {t}"))),
    }
}

/// None = 파이썬 판으로 넘긴다(작성 창 보고서의 본문을 같게 만들 수 없을 때 — 바깥을 부르기 전에만).
async fn run(r: Run, cx: &Ctx<'_>) -> Option<Out> {
    let out: &Outbound = cx.out;
    let state = &cx.db.state;
    if !r.dl && !r.tg {
        return Some(detail(400, "받기나 텔레그램 중 하나는 골라 주세요"));
    }
    let (Some(rp), Some(q)) = (rep(&r.rid).filter(|x| x.ready), r.q) else {
        return Some(detail(400, "없거나 아직 준비 중인 보고서입니다"));
    };
    let q = match q {
        Ok(q) => q,
        Err(m) => return Some(detail(400, &m)),
    };
    let post = match &r.compose {
        Some(c) => Some(compose(cx, rp, c, &q).await?),
        None => None,
    };
    Some(finish_run(r.tg, r.dl, rp, fetch(out, rp, &q, post).await, out, state).await)
}

/// 파이썬 판 fetch 의 compose 갈래 — (본문 JSON, 우리 자료 시각). 같은 값을 장담 못 하면 None(넘긴다).
/// 차례: DB(특보 시군 · 적설) → 위키가 드는지 → 조위 묻기 → 하천 묻기(파이썬 판 `/api/river` 는 키가 있고 아직 한 번도
/// 못 받았으면 그 자리에서 수집한다 — 그래서 넘길 일을 다 가린 뒤 맨 끝에 묻는다).
async fn compose(
    cx: &Ctx<'_>,
    rp: &Rep,
    c: &Compose,
    q: &[(String, String)],
) -> Option<(String, Vec<Val>)> {
    use crate::meeting::{self, PARTS};
    let db = cx.db.clone();
    let on = c.on;
    let kinds = q.iter().find(|(k, _)| k == "kinds").map(|(_, v)| v.clone());
    let local_part = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<_>> {
        let con = db.open()?;
        let Some(a) = meeting::alert_siguns(&con)? else {
            return Ok(None);
        };
        // 특보 시군이 있는 '과거사례' — 위키 CSV(위키 스위치 · 같은 폴더일 때만, 아니면 넘긴다)
        let past = if on[1] && !a.sgs.is_empty() {
            let Some(w) = crate::wiki::SWITCH.get() else {
                return Ok(None);
            };
            if !crate::wiki::Wiki::same_folder(&con)? {
                return Ok(None);
            }
            let kinds = meeting::past_kinds(kinds.as_deref(), &a.names);
            match meeting::past::past_lines(w.root(), &a.sgs, &kinds) {
                Some(v) => Some(v),
                None => return Ok(None),
            }
        } else {
            None
        };
        let snow = if on[3] {
            match meeting::snow_lines(&con, &a.sgs)? {
                Some(x) => Some(x),
                None => return Ok(None),
            }
        } else {
            None
        };
        Ok(Some((a, snow, past)))
    })
    .await
    .ok()?;
    let (a, snow, past) = match local_part {
        Ok(Some(x)) => x,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!(error = %e, "상황판단회의 — DB 를 못 읽어 파이썬 판으로 넘긴다");
            return None;
        }
    };
    let mut more: Vec<(String, Val)> = Vec::new();
    let mut basis: Vec<Val> = meeting::alert_basis(&a).into_iter().collect();
    if on[0] && !a.sgs.is_empty() && crate::nopy::on() {
        // 파이썬 판 없이 — 특보 시군이 있는 '특보지역현황'을 Rust 판정으로(meeting/district.rs)
        let w = crate::wiki::SWITCH.get()?;
        let j = crate::situation::judge_meeting_all(cx.db.clone()).await;
        let judged = j
            .as_ref()
            .and_then(|v| Some((v["rows"].as_array()?.as_slice(), v["computed_at"].as_str()?)));
        let (t, b) = meeting::district::district_lines(w.root(), &a.sgs, judged);
        more.push((PARTS[0].into(), t));
        basis.extend(b);
    } else if on[0] {
        more.push((PARTS[0].into(), meeting::no_alert(&a)?));
    }
    if on[1] {
        let v = match past {
            Some(v) => v,
            None => meeting::no_past(&a)?,
        };
        more.push((PARTS[1].into(), v));
    }
    if on[2] {
        // 조위 스위치가 켜졌으면 이 서버가 답하는 `/api/tide`(Rust 메모리), 꺼져 있으면 파이썬 판에 묻는다
        let st = match cx.tide {
            Some(t) => crate::tide::status_for_meeting(t)?,
            None => ask_python(cx, "/api/tide").await?,
        };
        if let Some((t, b)) = meeting::tide_lines(&st, &a.sgs, &a.names)? {
            more.push((PARTS[2].into(), t));
            basis.extend(b);
        }
    }
    if let Some(Some((t, b))) = snow {
        more.push((PARTS[3].into(), t));
        basis.extend(b);
    }
    let mut body = match &c.items {
        Val::Obj(o) => o.clone(),
        _ => return None,
    };
    let mut local = Vec::new();
    if !rp.river.is_empty() {
        // 하천 스위치(GN_RIVER=1)가 켜졌으면 이 서버가 답하는 값(Rust 메모리), 꺼져 있으면 파이썬 판에 묻는다
        let st = match crate::river::SWITCH.get() {
            Some(r) => crate::river::status_for_meeting(r)?,
            None => ask_python(cx, "/api/river").await?,
        };
        let Some((rows, b)) = meeting::river_rows(&st, &rp.river) else {
            tracing::info!("상황판단회의 — 하천 수위 모양을 장담 못 해 파이썬 판으로 넘긴다");
            return None;
        };
        body.push(("수위".into(), rows));
        local.extend(b);
    }
    local.extend(basis);
    body.extend(more);
    Some((meeting::compact(&Val::Obj(body))?, local))
}

/// 파이썬 판에 GET 으로 묻기 — 200 · JSON dict 일 때만.
async fn ask_python(cx: &Ctx<'_>, path: &str) -> Option<Val> {
    let (status, body) = proxy::probe(cx.up, cx.peer, cx.headers, path).await?;
    if status != 200 {
        tracing::info!(
            path,
            status,
            "파이썬 판이 답하지 않아 상황판단회의를 넘긴다"
        );
        return None;
    }
    match loads_bytes(&body) {
        Ok(v @ Val::Obj(_)) => Some(v),
        _ => {
            tracing::info!(path, "파이썬 판 답을 못 읽어 상황판단회의를 넘긴다");
            None
        }
    }
}

async fn finish_run(
    tg: bool,
    dl: bool,
    rp: &Rep,
    got: Result<Fetched, Fail>,
    out: &Outbound,
    state: &Path,
) -> Out {
    let f = match got {
        Ok(f) => f,
        Err(Fail::Runtime(m)) => return detail(502, head(&out.mask(&m), 300)),
        // Waiting 은 이 처리기가 잡지 않는다(파이썬 판 500)
        Err(Fail::Waiting(_) | Fail::Crash) => return internal(),
    };
    let mut share = String::new();
    if let Some(b) = &f.brief {
        match share_save(state, b) {
            Ok(tok) => share = format!("{}/t/{tok}", out.public_url),
            Err(e) => tracing::warn!(error = %e, "태풍 브리핑 링크를 못 만들었다"),
        }
    }
    let mut st = "off";
    let mut why = String::new();
    if tg {
        st = "ok";
        for (i, (n, d)) in f.files.iter().enumerate() {
            let mut cap = format!("📄 {} — 경남 강수 지도에서 보냄", rp.name);
            if !share.is_empty() {
                cap.push_str(&format!("\n📱 휴대폰 브리핑: {share}"));
            }
            if !f.warn.is_empty() {
                cap.push_str(&format!("\n⚠️ 기상청 조회 실패: {} — 확인 필요", f.warn));
            }
            if let Err(e) = send_tg(out, n, d, if i == 0 { &cap } else { "" }).await {
                st = "fail";
                why = head(&out.mask(&e), 200).to_owned();
                break;
            }
        }
    }
    let now = Local::now().naive_local();
    let (name, data) = if f.files.len() == 1 {
        f.files.into_iter().next().unwrap_or_default()
    } else {
        match pyzip::stored(&f.files, now) {
            Some(z) => (format!("{}_{}.zip", rp.name, now.format("%Y%m%d%H%M")), z),
            None => return internal(),
        }
    };
    let basis = Val::List(f.basis);
    if !dl {
        if st == "fail" {
            return detail(502, &why);
        }
        return match to_json(&basis) {
            Some(b) => ok(&json!({"ok": true, "name": name, "tg": st, "basis": b, "share": share})),
            None => internal(),
        };
    }
    let xb = quote(&basis.dumps());
    let mut res = Response::builder()
        .header(header::CONTENT_TYPE, media(&name))
        .header(header::CONTENT_DISPOSITION, disposition(&name))
        .header("x-tg", st)
        .header("x-basis", xb)
        .header("x-share", share.as_str())
        .header(
            "access-control-expose-headers",
            "X-Tg, X-Basis, X-Share, Content-Disposition",
        )
        .header(header::CACHE_CONTROL, "no-store");
    if let Some(h) = res.headers_mut() {
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(data.len()));
    }
    match res.body(Body::from(data)) {
        Ok(r) => Out::Sec(r),
        Err(_) => internal(),
    }
}

mod wait;
pub use wait::start as wait_start;

#[cfg(test)]
mod tests;
