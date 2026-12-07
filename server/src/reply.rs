//! 현장 회신 읽기 — 파이썬 판 app/reply.py(`rounds` · `rows` · `board` · `history` · `actions` · `form`)와 main 의 처리기.
//!
//! | 경로 | 문 | 위키 |
//! |---|---|---|
//! | `GET /api/reply/list` | 로그인(`auth::user`) → 잠금 번호(`_contacts_pin` — 틀린 횟수는 contacts.rs 와 같은 기억) | 시군 사용자만(지구 → 시군) |
//! | `GET /api/reply/history?rid=` | 위와 같음 → 시군 사용자는 자기 시군 지구만(403) → 없는 지구 404 | 시군 사용자만 |
//! | `GET /api/reply/board?hours=` | 로그인 → 잠금 번호가 맞으면 메모(`pin_ok` — 세지 않는다) | 늘(지구 → 시군) |
//! | `GET /api/field/actions?sigun=&hours=` | 로그인 | 없음 |
//! | `GET /r/{token}` · `/r/{token}/data?p=` · `/r/{token}/photo/{id}` | auth.OPEN — 누구나 | 화면 · 자료는 늘(지구 카드). 사진은 없음 |
//! | `GET /api/districts/shapes` | 로그인 | 늘(`data/지구필지.geojson(.gz)`) |
//!
//! 위키가 드는 것은 위키 스위치(`GN_AI_WIKI=1` — wiki.rs)가 켜져 있고 설정 `ai_wiki` 가 비었을 때만 Rust 가 답한다.
//! 파이썬 판 `_districts` 는 위키 CSV 를 부를 때마다 읽는다(기억 없음). 연락처 파일은 contacts.rs 와 같이 매번 읽는다.
//!
//! 넘기는 것(파이썬 판이 답한다): 시각 칸이 `YYYY-MM-DD HH:MM` 꼴이 아님(파이썬 판 strptime — 500 일 수 있다) · 글 아닌 칸 ·
//! 메모에 ASCII 밖 숫자(`\d` 는 유니코드) · 404 · 422 · 깨진 %XX · 같은 쿼리 둘 · 애매한 잠금 값 · 파이썬 csv 와 같게 읽는다고
//! 장담 못 하는 파일 · `p` 가 `u` + ASCII 밖 글자 · 사진 이름이 `<번호>.jpg` 가 아님.
//! 쓰기(`POST /api/reply/ask` · `/r/*` 의 POST)는 파이썬 판(스위치 뒤 — post.rs · ask.rs). 판정(`/r/{token}/gauge`)은 `situation::judge`.

use std::{collections::HashMap, net::SocketAddr, path::Path};

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::NaiveDateTime;
use rusqlite::{Connection, types::ValueRef};
use serde_json::{Map, Value, json};

use crate::{
    AppState,
    auth::{Role, User},
    clock,
    contacts::{self, Row, field, truthy},
    events::SIGUN_FULL,
    ported, proxy,
    pyjson::strip,
    pyval::{plain_int, query_one},
    query,
    wiki::{self, Wiki},
    write::Out,
};

/// 파이썬 판 reply.STEPS
const STEPS: [(&str, &str); 5] = [
    ("ask", "요청"),
    ("view", "열람"),
    ("ack", "확인"),
    ("doing", "조치 중"),
    ("done", "조치 완료"),
];
/// 파이썬 판 reply.SIDE
const SIDE: [(&str, &str); 2] = [("na", "해당 없음"), ("help", "지원 필요")];
/// 파이썬 판 STAMPS[:-1](undo 빼고)
pub(super) const STAMPS: [&str; 5] = ["ack", "doing", "done", "na", "help"];
pub(super) const NOTE: &str = "현장 조치 여부를 알려 주세요";
const IMP_WORDS: [&str; 18] = [
    "대피",
    "통제",
    "침수",
    "범람",
    "붕괴",
    "산사태",
    "낙석",
    "토석",
    "유실",
    "고립",
    "구조",
    "부상",
    "사망",
    "실종",
    "피해",
    "위험",
    "정전",
    "지원",
];
const WARN_MIN: i64 = 10;
pub(super) const MAX_PEOPLE: i64 = 2;
const FMT: &str = "%Y-%m-%d %H:%M";

/// 화면 폴더의 r.html(server/data/static) — 바이너리에 넣는다(파이썬 판은 부를 때마다 그 파일을 읽었다)
const PAGE: &[u8] = include_bytes!("../data/static/r.html");

// ── 칸 읽기 ─────────────────────────────────────────────────────────

/// 글 칸 — 글이 아니면(NULL · 수 · 바이트) None
pub(super) fn text(v: ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Text(t) => std::str::from_utf8(t).ok().map(str::to_owned),
        _ => None,
    }
}

/// NULL 이거나 글 — 그 밖은 Err
fn opt_text(v: ValueRef<'_>) -> Result<Option<String>, ()> {
    match v {
        ValueRef::Null => Ok(None),
        ValueRef::Text(t) => std::str::from_utf8(t)
            .map(|s| Some(s.to_owned()))
            .map_err(|_| ()),
        _ => Err(()),
    }
}

fn int(v: ValueRef<'_>) -> Option<i64> {
    match v {
        ValueRef::Integer(i) => Some(i),
        _ => None,
    }
}

/// 파이썬 판 strptime(at, "%Y-%m-%d %H:%M") 과 `at[11:16]` · `int(at[5:7])` 이 같은 뜻인 꼴만
fn when(at: &str) -> Option<NaiveDateTime> {
    let b = at.as_bytes();
    let shape = b.len() == 16
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 => *c == b':',
            _ => c.is_ascii_digit(),
        });
    if !shape {
        return None;
    }
    NaiveDateTime::parse_from_str(at, FMT)
        .ok()
        .filter(|t| chrono::Datelike::year(t) >= 1)
}

/// 파이썬 판 _mins(a, b) — 분(내림)
fn mins(a: &str, b: &str) -> Option<i64> {
    Some((when(b)? - when(a)?).num_seconds().div_euclid(60))
}

/// 파이썬 판 _t(at, base) — 요청한 날과 같으면 HH:MM, 다르면 날짜도
fn t_of(at: &str, base: Option<&str>) -> String {
    if base.is_some_and(|b| !b.is_empty() && b.get(..10) == at.get(..10)) {
        return at[11..16].to_owned();
    }
    let n = |s: &str| s.parse::<u32>().unwrap_or(0);
    format!("{}.{}. {}", n(&at[5..7]), n(&at[8..10]), &at[11..16])
}

pub(crate) fn now_s() -> String {
    clock::now().format(FMT).to_string()
}

/// 파이썬 판 reply.tags — IMP_WORDS 낱말 + `re.findall(r"\d+\s*(?:명|세대|가구)", m)[:3]`.
/// `\d` · `\s` 는 유니코드 — ASCII 밖 숫자가 있으면 None(넘김).
fn tags(memo: &str) -> Option<Vec<String>> {
    if memo.chars().any(|c| c.is_numeric() && !c.is_ascii_digit()) {
        return None;
    }
    let mut out: Vec<String> = IMP_WORDS
        .iter()
        .filter(|w| memo.contains(*w))
        .map(|w| (*w).to_owned())
        .collect();
    let cs: Vec<(usize, char)> = memo.char_indices().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        // \d+ 를 끝까지(짧게 되짚어도 뒤가 숫자라 맞지 않는다), \s* 도 끝까지(뒤 낱말은 공백으로 시작하지 않는다)
        let mut j = i;
        while j < cs.len() && cs[j].1.is_ascii_digit() {
            j += 1;
        }
        if j == i {
            i += 1;
            continue;
        }
        let mut k = j;
        while k < cs.len() && py_space(cs[k].1) {
            k += 1;
        }
        let rest = cs.get(k).map_or("", |(at, _)| &memo[*at..]);
        let word = ["명", "세대", "가구"].iter().find(|w| rest.starts_with(*w));
        match word {
            Some(w) => {
                let start = cs[i].0;
                let end = cs[k].0 + w.len();
                found.push(memo[start..end].to_owned());
                i = cs.partition_point(|(at, _)| *at < end);
            }
            None => i += 1,
        }
    }
    out.extend(found.into_iter().take(3));
    Some(out)
}

fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn lookup(k: &str) -> Option<&'static str> {
    STEPS
        .iter()
        .chain(SIDE.iter())
        .find(|(n, _)| *n == k)
        .map(|(_, l)| *l)
}

// ── rounds ───────────────────────────────────────────────────────────

struct Log {
    id: i64,
    at: String,
    kind: String,
    who: String,
    action: Option<String>,
    more: Option<String>,
    memo: String,
    photo: Option<String>,
}

const LOG_COLS: &str = "id, at, kind, who, action, more, memo, photo";

fn log_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Log>> {
    let (Some(id), Some(at), Some(kind), Some(who), Ok(action), Ok(more), Some(memo), Ok(photo)) = (
        int(r.get_ref(0)?),
        text(r.get_ref(1)?),
        text(r.get_ref(2)?),
        text(r.get_ref(3)?),
        opt_text(r.get_ref(4)?),
        opt_text(r.get_ref(5)?),
        text(r.get_ref(6)?),
        opt_text(r.get_ref(7)?),
    ) else {
        return Ok(None);
    };
    // 시각 꼴이 다르면 파이썬 판 strptime · 자르기가 같은 뜻인지 모른다
    if when(&at).is_none() {
        return Ok(None);
    }
    Ok(Some(Log {
        id,
        at,
        kind,
        who,
        action,
        more,
        memo,
        photo,
    }))
}

/// 지구 하나의 진행 기록(차례대로) — 못 옮기는 칸이 있으면 None
fn logs(con: &Connection, rid: &str) -> rusqlite::Result<Option<Vec<Log>>> {
    let mut st = con.prepare_cached(&format!(
        "SELECT {LOG_COLS} FROM duty_log WHERE rid=?1 ORDER BY id"
    ))?;
    let mut rows = st.query([rid])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        match log_row(r)? {
            Some(l) => out.push(l),
            None => return Ok(None),
        }
    }
    Ok(Some(out))
}

#[derive(Clone)]
struct Ev {
    id: i64,
    at: String,
    who: String,
    memo: String,
    photo: bool,
    k: Option<String>,
    /// 취소된 스탬프
    x: bool,
    /// undo 줄의 `of`(취소한 단계) — undo 가 아니면 None
    of: Option<Option<String>>,
}

struct Ask {
    at: String,
    memo: String,
    info: Option<String>,
    by: String,
}

struct Round {
    ask: Option<Ask>,
    ev: Vec<Ev>,
}

/// 파이썬 판 reply.rounds(con, rid, n, now) — 새 요청부터 n 개. None = 넘김.
fn rounds(
    con: &Connection,
    rid: &str,
    n: usize,
    now: &str,
) -> rusqlite::Result<Option<Vec<Value>>> {
    let Some(logs) = logs(con, rid)? else {
        return Ok(None);
    };
    let mut out: Vec<Round> = Vec::new();
    let mut has_cur = false;
    for l in logs {
        if l.kind == "ask" {
            out.push(Round {
                ask: Some(Ask {
                    at: l.at,
                    memo: if l.memo.is_empty() {
                        NOTE.into()
                    } else {
                        l.memo
                    },
                    info: l.more,
                    by: if l.who.is_empty() {
                        "상황실".into()
                    } else {
                        l.who
                    },
                }),
                ev: Vec::new(),
            });
            has_cur = true;
            continue;
        }
        if !has_cur {
            out.push(Round {
                ask: None,
                ev: Vec::new(),
            });
            has_cur = true;
        }
        let Some(cur) = out.last_mut() else {
            continue;
        };
        let e = Ev {
            id: l.id,
            at: l.at,
            who: l.who.clone(),
            memo: l.memo,
            photo: l.photo.is_some_and(|p| !p.is_empty()),
            k: None,
            x: false,
            of: None,
        };
        match (l.kind.as_str(), l.action.as_deref()) {
            ("view", _) => cur.ev.push(Ev {
                k: Some("view".into()),
                who: String::new(),
                ..e
            }),
            (k @ ("on" | "off" | "note"), _) => cur.ev.push(Ev {
                k: Some(k.into()),
                ..e
            }),
            ("reply", Some("undo")) => {
                let last = cur.ev.iter_mut().rev().find(|x| {
                    x.k.as_deref().is_some_and(|k| STAMPS.contains(&k)) && !x.x && x.who == l.who
                });
                let of = last.map(|x| {
                    x.x = true;
                    x.k.clone()
                });
                cur.ev.push(Ev {
                    k: Some("undo".into()),
                    of: Some(of.flatten()),
                    ..e
                });
            }
            ("reply", action) => {
                let k = match action {
                    Some("not") => Some("ack".to_owned()),
                    a => a.map(str::to_owned),
                };
                cur.ev.push(Ev { k, ..e.clone() });
                if l.more.as_deref() == Some("yes") {
                    cur.ev.push(Ev {
                        k: Some("help".into()),
                        memo: String::new(),
                        photo: false,
                        ..e
                    });
                }
            }
            _ => {}
        }
    }
    let mut done = Vec::with_capacity(out.len());
    for r in &out {
        match finish(r, now) {
            Some(v) => done.push(v),
            None => return Ok(None),
        }
    }
    done.reverse();
    done.truncate(n);
    Ok(Some(done))
}

/// 요청 한 번의 단계 표 · 지금 · 곁 · 경고 · 줄마다 표시
fn finish(r: &Round, now: &str) -> Option<Value> {
    let a = r.ask.as_ref();
    let a_at = a.map(|a| a.at.as_str());
    let live: Vec<&Ev> = r.ev.iter().filter(|x| !x.x).collect();
    let first = |k: &str| live.iter().find(|x| x.k.as_deref() == Some(k)).copied();
    let mut top: i64 = if a.is_some() { 0 } else { -1 };
    for (i, (k, _)) in STEPS.iter().enumerate().skip(1) {
        if first(k).is_some() {
            top = top.max(i as i64);
        }
    }
    let mut steps = Vec::new();
    for (i, (k, lab)) in STEPS.iter().enumerate() {
        let x: Option<(&str, &str)> = if *k == "ask" {
            a.map(|a| (a.at.as_str(), a.by.as_str()))
        } else {
            first(k).map(|e| (e.at.as_str(), e.who.as_str()))
        };
        let i = i as i64;
        let st = if x.is_some() {
            "done"
        } else if i < top {
            "skip"
        } else if i == top + 1 {
            "next"
        } else {
            "todo"
        };
        let plus = match (x, a_at) {
            (Some((at, _)), Some(base)) => json!(mins(base, at)?),
            _ => Value::Null,
        };
        steps.push(json!({
            "k": k, "label": lab, "st": st, "who": x.map_or("", |x| x.1),
            "t": x.map_or(String::new(), |x| t_of(x.0, a_at)), "plus": plus,
        }));
    }
    let now_lab = usize::try_from(top).map_or("요청 없음", |t| STEPS[t].1);
    let side: Vec<&str> = SIDE
        .iter()
        .filter(|(k, _)| live.iter().any(|x| x.k.as_deref() == Some(*k)))
        .map(|(_, l)| *l)
        .collect();
    let mut warn = Value::Null;
    if let Some(a) = a
        && top < 2
    {
        let m = mins(&a.at, now)?;
        if m >= WARN_MIN {
            let tail = if top == 1 { " (열람함)" } else { "" };
            warn = json!({"min": m, "text": format!("{m}분째 확인 없음{tail}")});
        }
    }
    let mut ev = Vec::with_capacity(r.ev.len());
    for x in &r.ev {
        let tg = tags(&x.memo)?;
        let imp =
            !x.x && (matches!(x.k.as_deref(), Some("done" | "help")) || x.photo || !tg.is_empty());
        let label = match x.k.as_deref() {
            None => Value::Null,
            Some(k) => Value::from(match lookup(k) {
                Some(l) => l.to_owned(),
                None => match k {
                    "on" => "담당자로 등록".into(),
                    "off" => "담당에서 빠짐".into(),
                    "note" => "덧붙임".into(),
                    "undo" => format!(
                        "취소 — {}",
                        x.of.clone()
                            .flatten()
                            .and_then(|o| lookup(&o))
                            .unwrap_or("")
                    ),
                    other => other.to_owned(),
                },
            }),
        };
        let mut m = Map::new();
        m.insert("id".into(), x.id.into());
        m.insert("at".into(), x.at.clone().into());
        m.insert("who".into(), x.who.clone().into());
        m.insert("memo".into(), x.memo.clone().into());
        m.insert("photo".into(), x.photo.into());
        m.insert("k".into(), x.k.clone().into());
        if x.x {
            m.insert("x".into(), true.into());
        }
        if let Some(of) = &x.of {
            m.insert("of".into(), of.clone().into());
        }
        m.insert("t".into(), t_of(&x.at, a_at).into());
        m.insert(
            "plus".into(),
            match a_at {
                Some(base) => json!(mins(base, &x.at)?),
                None => Value::Null,
            },
        );
        m.insert("tags".into(), tg.into());
        m.insert("imp".into(), imp.into());
        m.insert("label".into(), label);
        ev.push(Value::Object(m));
    }
    let ask = a.map_or(
        Value::Null,
        |a| json!({"at": a.at, "memo": a.memo, "info": a.info, "by": a.by}),
    );
    Some(json!({
        "ask": ask, "ev": ev, "steps": steps, "now": now_lab, "side": side, "warn": warn,
    }))
}

// ── 담당 ─────────────────────────────────────────────────────────────

pub(super) struct Person {
    pub(super) id: i64,
    rank: String,
    name: String,
    pub(super) tel: String,
    since: String,
}

impl Person {
    /// 파이썬 판 _who — `f"{rank} {name}".strip()`
    pub(super) fn who(&self) -> String {
        strip(&format!("{} {}", self.rank, self.name)).to_owned()
    }
}

/// 파이썬 판 _current — 지금 담당(차례대로). 글 아닌 칸이면 None.
pub(super) fn current(con: &Connection, rid: &str) -> rusqlite::Result<Option<Vec<Person>>> {
    let mut st = con.prepare_cached(
        "SELECT id, rank, name, tel, since FROM duty_person WHERE rid=?1 AND until IS NULL ORDER BY id",
    )?;
    let mut rows = st.query([rid])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let (Some(id), Some(rank), Some(name), Some(tel), Some(since)) = (
            int(r.get_ref(0)?),
            text(r.get_ref(1)?),
            text(r.get_ref(2)?),
            text(r.get_ref(3)?),
            text(r.get_ref(4)?),
        ) else {
            return Ok(None);
        };
        out.push(Person {
            id,
            rank,
            name,
            tel,
            since,
        });
    }
    Ok(Some(out))
}

/// 지구 줄(duty_link) — 표 차례 그대로. 글 아닌 칸이면 None.
fn links(con: &Connection, cols: &str, n: usize) -> rusqlite::Result<Option<Vec<Vec<String>>>> {
    let mut st = con.prepare(&format!("SELECT {cols} FROM duty_link"))?;
    let mut rows = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let mut one = Vec::with_capacity(n);
        for i in 0..n {
            match text(r.get_ref(i)?) {
                Some(s) => one.push(s),
                None => return Ok(None),
            }
        }
        out.push(one);
    }
    Ok(Some(out))
}

/// 마지막 요청 또는 회신 · 덧붙임 줄
fn last_of(con: &Connection, rid: &str, kinds: [&str; 2]) -> rusqlite::Result<Option<Option<Log>>> {
    let mut st = con.prepare_cached(&format!(
        "SELECT {LOG_COLS} FROM duty_log WHERE rid=?1 AND kind IN (?2, ?3) ORDER BY id DESC LIMIT 1"
    ))?;
    let mut rows = st.query([rid, kinds[0], kinds[1]])?;
    match rows.next()? {
        None => Ok(Some(None)),
        Some(r) => Ok(log_row(r)?.map(Some)),
    }
}

/// 파이썬 판 reply.rows() — 상황실 현황(이름 · 번호가 들어 있다, 잠금 번호 뒤)
fn rows(con: &Connection, now: &str) -> rusqlite::Result<Option<Vec<Value>>> {
    let Some(links) = links(con, "rid, token, name, addr", 4)? else {
        return Ok(None);
    };
    let mut out: Vec<(Option<String>, bool, Value)> = Vec::new();
    for l in links {
        let [rid, token, name, addr] = <[String; 4]>::try_from(l).unwrap_or_default();
        let (Some(a), Some(r), Some(people)) = (
            last_of(con, &rid, ["ask", "ask"])?,
            last_of(con, &rid, ["reply", "note"])?,
            current(con, &rid)?,
        ) else {
            return Ok(None);
        };
        if a.is_none() && r.is_none() && people.is_empty() {
            continue;
        }
        let Some(rd) = rounds(con, &rid, 1, now)? else {
            return Ok(None);
        };
        // bool(a and (not r or r[0] < a[0])) — 마지막 요청 뒤로 회신이 없다
        let waiting = a
            .as_ref()
            .is_some_and(|a| r.as_ref().is_none_or(|r| r.id < a.id));
        let asked_at = a.as_ref().map(|a| a.at.clone());
        let v = json!({
            "rid": rid, "token": token, "name": name, "addr": addr,
            "round": rd.into_iter().next(),
            "people": people.iter().map(|p| json!({"who": p.who(), "tel": p.tel})).collect::<Vec<_>>(),
            "asked_at": asked_at, "asked_by": a.as_ref().map(|a| &a.who),
            "note": a.as_ref().map(|a| &a.memo), "info": a.as_ref().map(|a| &a.more),
            "reply": r.as_ref().map(|r| json!({
                "id": r.id, "at": r.at, "who": r.who, "action": r.action, "more": r.more, "memo": r.memo,
                "photo": r.photo.as_deref().is_some_and(|p| !p.is_empty()),
            })),
            "waiting": waiting,
        });
        out.push((asked_at, waiting, v));
    }
    // sort(key=asked_at or "", reverse=True) 다음 sort(key=not waiting) — 둘 다 안정
    out.sort_by(|x, y| {
        y.0.as_deref()
            .unwrap_or("")
            .cmp(x.0.as_deref().unwrap_or(""))
    });
    out.sort_by_key(|x| !x.1);
    Ok(Some(out.into_iter().map(|x| x.2).collect()))
}

/// 파이썬 판 reply.history(rid) — 없는 지구면 Some(None)
fn history(con: &Connection, rid: &str, now: &str) -> rusqlite::Result<Option<Option<Value>>> {
    let got = con
        .prepare_cached("SELECT name, addr FROM duty_link WHERE rid=?1")?
        .query_map([rid], |r| Ok((text(r.get_ref(0)?), text(r.get_ref(1)?))))?
        .next()
        .transpose()?;
    let Some((name, addr)) = got else {
        return Ok(Some(None));
    };
    let (Some(name), Some(addr)) = (name, addr) else {
        return Ok(None);
    };
    Ok(rounds(con, rid, 50, now)?
        .map(|rd| Some(json!({"rid": rid, "name": name, "addr": addr, "rounds": rd}))))
}

fn since_of(now: &str, hours: i64) -> Option<String> {
    Some(
        (when(now)? - chrono::Duration::hours(hours))
            .format(FMT)
            .to_string(),
    )
}

pub(super) fn short_of(full: &str) -> &str {
    SIGUN_FULL
        .iter()
        .find(|(_, f)| *f == full)
        .map_or(full, |(s, _)| s)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// 파이썬 판 reply.actions(hours, now) — 이름 · 번호 · 메모 글 없음
pub(crate) fn actions(
    con: &Connection,
    hours: i64,
    now: &str,
) -> rusqlite::Result<Option<Vec<Value>>> {
    let Some(since) = since_of(now, hours) else {
        return Ok(None);
    };
    let Some(links) = links(con, "rid, sigun, name", 3)? else {
        return Ok(None);
    };
    let mut out: Vec<(Option<String>, bool, bool, Value)> = Vec::new();
    for l in links {
        let [rid, sg, name] = <[String; 3]>::try_from(l).unwrap_or_default();
        let Some(all) = rounds(con, &rid, 3, now)? else {
            return Ok(None);
        };
        let rd: Vec<&Value> = all
            .iter()
            .filter(|r| {
                r["ask"]
                    .get("at")
                    .and_then(Value::as_str)
                    .is_some_and(|at| at >= since.as_str())
                    || r["ev"]
                        .as_array()
                        .is_some_and(|ev| ev.iter().any(|e| s(e, "at") >= since.as_str()))
            })
            .collect();
        let Some(r0) = rd.first() else {
            continue;
        };
        let imp: Vec<Value> = rd
            .iter()
            .flat_map(|r| r["ev"].as_array().into_iter().flatten().rev())
            .filter(|e| e["imp"] == true && s(e, "at") >= since.as_str())
            .take(4)
            .map(|e| {
                json!({"t": &s(e, "at")[5..], "label": e["label"], "tags": e["tags"], "photo": e["photo"]})
            })
            .collect();
        let warn = r0["warn"].get("text").cloned().unwrap_or(Value::Null);
        let asked = r0["ask"]
            .get("at")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let helps = r0["side"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x == "지원 필요"));
        out.push((
            asked.clone(),
            warn.is_null(),
            !helps,
            json!({"sigun": short_of(&sg), "name": name, "now": r0["now"], "side": r0["side"],
                   "warn": warn, "asked": asked, "imp": imp}),
        ));
    }
    out.sort_by(|x, y| {
        y.0.as_deref()
            .unwrap_or("")
            .cmp(x.0.as_deref().unwrap_or(""))
    });
    out.sort_by_key(|x| (x.1, x.2));
    Ok(Some(out.into_iter().map(|x| x.3).collect()))
}

// ── 지구 표(위키 우려지역 CSV + 연락처 파일) ───────────────────────────

/// 지구 하나 — 파이썬 판 `_districts()` 의 (시군, 지구 이름, 주소, 시군 읍면동, 카드{kind · rule · shelter})
pub(super) struct Dz {
    pub(super) sigun: String,
    pub(super) name: String,
    pub(super) addr: String,
    pub(super) place: String,
    card: Value,
}

pub(super) type Districts = HashMap<String, Dz>;

/// `open(p, encoding="utf-8-sig", newline="")` + `csv.DictReader` — 없거나 폴더면 [](파이썬 판 OSError).
/// UTF-8 아님 · NUL · 아주 긴 칸 · 못 읽음(권한 — 파이썬 판은 root)은 None(넘김).
pub(crate) fn dict_csv(p: &Path) -> Option<Vec<Row>> {
    let bytes = match std::fs::read(p) {
        Ok(b) => b,
        // ENOENT · ENOTDIR · EISDIR · ELOOP
        Err(e) if matches!(e.raw_os_error(), Some(2 | 20 | 21 | 40)) => return Some(Vec::new()),
        Err(_) => return None,
    };
    dict_csv_bytes(bytes)
}

/// `dict_csv` 의 읽은 바이트 판 — 같은 파일을 이미 읽어 든 쪽(상황판단 · 판정)이 같은 바이트로
pub(crate) fn dict_csv_bytes(bytes: Vec<u8>) -> Option<Vec<Row>> {
    let text = String::from_utf8(bytes).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.contains('\0') {
        return None;
    }
    let records = wiki::rules::csv_records(text);
    if records
        .iter()
        .flatten()
        .any(|f| f.chars().count() > 100_000)
    {
        return None; // csv.field_size_limit 131072
    }
    let mut it = records.into_iter();
    let Some(names) = it.next() else {
        return Some(Vec::new());
    };
    let mut out = Vec::new();
    for vals in it.filter(|r| !r.is_empty()) {
        // dict(zip(fieldnames, row)) 다음 fieldnames[len(row):] 에 None — 이름 차례대로 덮어쓰는 것과 같다
        let mut row: Row = Vec::new();
        for (i, k) in names.iter().enumerate() {
            let v = vals.get(i).cloned();
            match row.iter_mut().find(|(n, _)| n == k) {
                Some(slot) => slot.1 = v,
                None => row.push((k.clone(), v)),
            }
        }
        out.push(row);
    }
    Some(out)
}

/// 파이썬 판 reply._districts() 중 시군 · 카드 — 위키 스위치가 꺼졌거나 다른 폴더 · 못 읽는 표면 None(넘김)
pub(super) fn districts(con: &Connection, state: &Path) -> rusqlite::Result<Option<Districts>> {
    let Some(w) = wiki::SWITCH.get() else {
        return Ok(None);
    };
    if !Wiki::same_folder(con)? {
        return Ok(None);
    }
    Ok(districts_from(state, w.root(), crate::nopy::on()).ok())
}

/// 위키 지구 표(위키 뿌리 아래 `data/` 에)
pub(super) const WIKI_TABLE: &str = "인명피해 우려지역.csv";

/// `districts` 의 파일 읽기 — 연락처 파일(state/contacts.csv) + 위키 지구 표(뒤가 이긴다). 못 읽으면 한국어 까닭.
/// `lenient`(파이썬 판 없이)면 따옴표 든 연락처 파일도 csv 규칙대로 읽는다(`contacts::csv_rows_why`).
pub(super) fn districts_from(
    state: &Path,
    wiki: &Path,
    lenient: bool,
) -> Result<Districts, String> {
    let people = contacts::csv_rows_why(&state.join("contacts.csv"), lenient)?;
    let table = wiki.join("data").join(WIKI_TABLE);
    let Some(src) = dict_csv(&table) else {
        return Err(match std::fs::read(&table) {
            Err(e) => format!("위키 지구 표(data/{WIKI_TABLE})를 읽지 못했다 — {e}"),
            Ok(_) => format!(
                "위키 지구 표(data/{WIKI_TABLE})가 UTF-8 csv 가 아니다(또는 NUL · 아주 긴 칸)"
            ),
        });
    };
    let mut out = Districts::new();
    // 뒤(위키)가 이긴다
    for r in people.iter().map(|(_, r)| r).chain(src.iter()) {
        let Some(rid) = truthy(r, "지역ID") else {
            continue;
        };
        let mut card = Map::new();
        for (k, c) in [
            ("kind", "유형"),
            ("rule", "대피기준"),
            ("shelter", "대피장소"),
        ] {
            let v = strip(field(r, c).unwrap_or(""));
            if !matches!(v, "" | "–" | "-") {
                card.insert(k.into(), v.into());
            }
        }
        // " ".join(x for x in (시군, 읍면동, 리) if x)
        let join = |ks: &[&str]| {
            ks.iter()
                .filter_map(|k| truthy(r, k))
                .collect::<Vec<_>>()
                .join(" ")
        };
        out.insert(
            rid.to_owned(),
            Dz {
                sigun: truthy(r, "시군").unwrap_or("").to_owned(),
                name: truthy(r, "지구명").unwrap_or(rid).to_owned(),
                addr: join(&["시군", "읍면동", "리"]),
                place: join(&["시군", "읍면동"]),
                card: Value::Object(card),
            },
        );
    }
    Ok(out)
}

/// 지역ID → 시군(줄임) — 파이썬 판 `{rid: short.get(v[0], v[0])}`
pub(super) fn rid_sigun(d: &Districts, rid: &str) -> Option<String> {
    d.get(rid).map(|z| short_of(&z.sigun).to_owned())
}

/// 현황판 시군 한 묶음 — (시군, 칸들, 지구 줄(경고 없음, 요청 시각, 줄))
type Group = (String, Map<String, Value>, Vec<(bool, String, Value)>);

/// 파이썬 판 reply.board(hours, now, notes)
fn board(
    con: &Connection,
    d: &Districts,
    hours: i64,
    now: &str,
    notes: bool,
) -> rusqlite::Result<Option<Vec<Value>>> {
    let Some(since) = since_of(now, hours) else {
        return Ok(None);
    };
    let Some(links) = links(con, "rid, name", 2)? else {
        return Ok(None);
    };
    let mut by: Vec<Group> = Vec::new();
    for l in links {
        let [rid, name] = <[String; 2]>::try_from(l).unwrap_or_default();
        let Some(rd) = rounds(con, &rid, 1, now)? else {
            return Ok(None);
        };
        let Some(r) = rd.into_iter().next() else {
            continue;
        };
        let Some(asked) = r["ask"]
            .get("at")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        if asked.as_str() < since.as_str() {
            continue;
        }
        let sg = rid_sigun(d, &rid)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "기타".into());
        let at = match by.iter().position(|g| g.0 == sg) {
            Some(i) => i,
            None => {
                let steps: Map<String, Value> = STEPS
                    .iter()
                    .map(|(_, l)| ((*l).to_owned(), json!(0)))
                    .collect();
                let g =
                    json!({"sigun": sg, "n": 0, "steps": steps, "warn": 0, "help": 0, "last": ""});
                let Value::Object(g) = g else {
                    return Ok(None);
                };
                by.push((sg.clone(), g, Vec::new()));
                by.len() - 1
            }
        };
        let g = &mut by[at];
        let warn = r["warn"].get("text").cloned().unwrap_or(Value::Null);
        let help = r["side"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x == "지원 필요"));
        let bump = |m: &mut Map<String, Value>, k: &str, by: i64| {
            let v = m.get(k).and_then(Value::as_i64).unwrap_or(0) + by;
            m.insert(k.into(), v.into());
        };
        bump(&mut g.1, "n", 1);
        if let Some(Value::Object(st)) = g.1.get_mut("steps") {
            bump(st, s(&r, "now"), 1);
        }
        bump(&mut g.1, "warn", i64::from(!warn.is_null()));
        bump(&mut g.1, "help", i64::from(help));
        let later = g.1.get("last").and_then(Value::as_str).unwrap_or("") < asked.as_str();
        if later {
            g.1.insert("last".into(), asked.clone().into());
        }
        let mut row = json!({
            "rid": rid, "name": name, "now": r["now"], "asked": asked, "by": r["ask"]["by"],
            "warn": warn, "side": r["side"],
            "steps": r["steps"].as_array().into_iter().flatten()
                .map(|x| json!({"label": x["label"], "st": x["st"], "t": x["t"]})).collect::<Vec<_>>(),
        });
        if notes {
            row["note"] = last_note(&r);
        }
        g.2.push((warn.is_null(), asked, row));
    }
    let order = |sg: &str| SIGUN_FULL.iter().position(|(k, _)| *k == sg).unwrap_or(99);
    let num = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_i64).unwrap_or(0);
    by.sort_by_key(|g| (-num(&g.1, "warn"), -num(&g.1, "help"), order(&g.0)));
    Ok(Some(
        by.into_iter()
            .map(|(_, mut g, mut rows)| {
                rows.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
                g.insert(
                    "rows".into(),
                    rows.into_iter().map(|x| x.2).collect::<Vec<_>>().into(),
                );
                Value::Object(g)
            })
            .collect(),
    ))
}

/// 파이썬 판 _last_note(r)
fn last_note(r: &Value) -> Value {
    r["ev"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|e| (!s(e, "memo").is_empty() || e["photo"] == true) && e.get("x").is_none())
        .map_or(
            Value::Null,
            |x| json!({"t": x["t"], "label": x["label"], "memo": x["memo"], "photo": x["photo"]}),
        )
}

// ── 링크 페이지(/r/…) ───────────────────────────────────────────────

/// 링크의 받는 사람 — 파이썬 판 `_person` 의 {rank, name, tel}
pub(super) struct Pw {
    pub(super) rank: String,
    pub(super) name: String,
    /// 현장 등록 담당은 DB 번호 그대로, 연락처 파일 담당은 `_mobile(…)` 할 글
    tel: Tel,
}

enum Tel {
    Db(String),
    Csv(String),
}

impl Pw {
    /// 파이썬 판 `p["tel"]` — 연락처 파일 번호에 ASCII 밖 숫자가 있으면 None(넘김)
    pub(super) fn tel(&self) -> Option<String> {
        match &self.tel {
            Tel::Db(t) => Some(t.clone()),
            Tel::Csv(raw) => mobile(raw),
        }
    }

    pub(super) fn who(&self) -> String {
        strip(&format!("{} {}", self.rank, self.name)).to_owned()
    }
}

/// 파이썬 판 _mobile — `re.sub(r"\D", "", tel)` 이 `01\d{8,9}` 이면 그 숫자, 아니면 "". 유니코드 숫자가 있으면 None(넘김).
pub(super) fn mobile(t: &str) -> Option<String> {
    if t.chars().any(|c| c.is_numeric() && !c.is_ascii_digit()) {
        return None;
    }
    let d: String = t.chars().filter(char::is_ascii_digit).collect();
    Some(if d.starts_with("01") && (10..=11).contains(&d.len()) {
        d
    } else {
        String::new()
    })
}

/// 파이썬 판 _person(con, rid, pk) — `pk` 는 `str(pk or "")`. 못 찾으면 Some(None), 넘김은 None.
/// 연락처 파일은 1 · 2 일 때만 읽는다(파이썬 판처럼).
pub(super) fn person(
    con: &Connection,
    rid: &str,
    pk: &str,
    state: &Path,
) -> rusqlite::Result<Option<Option<Pw>>> {
    if let Some(n) = pk.strip_prefix('u') {
        if !n.is_ascii() {
            return Ok(None); // str.isdigit 는 유니코드 숫자도 — int() 가 실패할 수 있다
        }
        if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
            if n.len() > 18 {
                return Ok(None);
            }
            let Ok(id) = n.parse::<i64>() else {
                return Ok(None);
            };
            let got = con
                .prepare_cached("SELECT rank, name, tel FROM duty_person WHERE id=?1 AND rid=?2")?
                .query_map(rusqlite::params![id, rid], |r| {
                    Ok((
                        text(r.get_ref(0)?),
                        text(r.get_ref(1)?),
                        text(r.get_ref(2)?),
                    ))
                })?
                .next()
                .transpose()?;
            return Ok(match got {
                None => Some(None),
                Some((Some(rank), Some(name), Some(tel))) => Some(Some(Pw {
                    rank,
                    name,
                    tel: Tel::Db(tel),
                })),
                Some(_) => None,
            });
        }
    }
    if pk == "1" || pk == "2" {
        let Some(people) = contacts::csv_rows(&state.join("contacts.csv")) else {
            return Ok(None);
        };
        let r = people.iter().find(|(k, _)| k == rid).map(|(_, r)| r);
        let get = |k: &str| r.and_then(|r| truthy(r, k)).unwrap_or("");
        let nm = strip(get(&format!("담당{pk}")));
        if !nm.is_empty() && nm != "–" && nm != "-" {
            let tel = Tel::Csv(
                [
                    format!("담당{pk}_연락처_정규화"),
                    format!("담당{pk}_연락처"),
                ]
                .iter()
                .map(|k| get(k))
                .find(|v| !v.is_empty())
                .unwrap_or("")
                .to_owned(),
            );
            return Ok(Some(Some(Pw {
                rank: strip(get(&format!("담당{pk}_직급"))).to_owned(),
                name: nm.to_owned(),
                tel,
            })));
        }
    }
    Ok(Some(None))
}

/// 파이썬 판 reply.form(token, pk) — 없는 링크면 Some(None)(404 는 파이썬 판이)
fn form(
    con: &Connection,
    state: &Path,
    token: &str,
    pk: &str,
) -> rusqlite::Result<Option<Option<Value>>> {
    let got = con
        .prepare_cached("SELECT rid, name, addr FROM duty_link WHERE token=?1")?
        .query_map([token], |r| {
            Ok((
                text(r.get_ref(0)?),
                text(r.get_ref(1)?),
                text(r.get_ref(2)?),
            ))
        })?
        .next()
        .transpose()?;
    let Some(got) = got else {
        return Ok(Some(None));
    };
    let (Some(rid), Some(name), Some(addr)) = got else {
        return Ok(None);
    };
    let now = now_s();
    let Some(mut rd) = rounds(con, &rid, 5, &now)? else {
        return Ok(None);
    };
    for r in &mut rd {
        if let Some(a) = r.get_mut("ask").and_then(Value::as_object_mut) {
            a.remove("info"); // 그때의 단계 · % 는 상황실 기록에만
        }
    }
    let Some(d) = districts(con, state)? else {
        return Ok(None);
    };
    let card = d.get(&rid).map_or_else(|| json!({}), |z| z.card.clone());
    let Some(people) = current(con, &rid)? else {
        return Ok(None);
    };
    let Some(pw) = person(con, &rid, pk, state)? else {
        return Ok(None);
    };
    let pwho = pw.map(|p| json!({"rank": p.rank, "name": p.name}));
    let mut past = Vec::new();
    {
        let mut st = con.prepare_cached(
            "SELECT rank, name, since, until FROM duty_person WHERE rid=?1 AND until IS NOT NULL ORDER BY id DESC LIMIT 20",
        )?;
        let mut rows = st.query([&rid])?;
        while let Some(r) = rows.next()? {
            let (Some(rank), Some(name), Some(since), Some(until)) = (
                text(r.get_ref(0)?),
                text(r.get_ref(1)?),
                text(r.get_ref(2)?),
                text(r.get_ref(3)?),
            ) else {
                return Ok(None);
            };
            past.push(json!({"rank": rank, "name": name, "since": since, "until": until}));
        }
    }
    let mut log = Vec::new();
    {
        let mut st = con.prepare_cached(&format!(
            "SELECT {LOG_COLS} FROM duty_log WHERE rid=?1 ORDER BY id DESC LIMIT 60"
        ))?;
        let mut rows = st.query([&rid])?;
        while let Some(r) = rows.next()? {
            let Some(l) = log_row(r)? else {
                return Ok(None);
            };
            let more = if l.kind == "ask" || matches!(l.more.as_deref(), Some("csv1" | "csv2")) {
                None
            } else {
                l.more
            };
            log.push(json!({
                "id": l.id, "at": l.at, "kind": l.kind, "who": l.who, "action": l.action, "more": more,
                "memo": l.memo, "photo": l.photo.is_some_and(|p| !p.is_empty()),
            }));
        }
    }
    Ok(Some(Some(json!({
        "name": name, "addr": addr, "card": card, "max": MAX_PEOPLE,
        "people": people.iter().map(|p| json!({"id": p.id, "rank": p.rank, "name": p.name, "since": p.since})).collect::<Vec<_>>(),
        "pwho": pwho, "rounds": rd, "now": now, "warn_min": WARN_MIN, "past": past, "log": log,
    }))))
}

// ── 처리기 ───────────────────────────────────────────────────────────

fn with_status(v: &Value, code: StatusCode) -> Response {
    let mut r = ported::json(v);
    *r.status_mut() = code;
    r
}

fn no_store(v: &Value) -> Response {
    let mut r = ported::json(v);
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// 시군 사용자면 그 시군(빈 글이 아닐 때) — 파이썬 판 `_my_sigun` 의 참인 값
fn mine(u: &User) -> Option<&str> {
    (u.role == Role::Sigun)
        .then_some(u.sigun.as_deref())
        .flatten()
        .filter(|s| !s.is_empty())
}

/// 잠금 번호 문(`_contacts_pin`) — 통과면 Ok, 답(401 · 429)이면 Err(Some), 넘김이면 Err(None)
fn pin_gate(con: &Connection, pin: &str) -> anyhow::Result<Result<(), Option<Response>>> {
    if !contacts::put_clear(con)? {
        return Ok(Err(None));
    }
    Ok(match contacts::check_pin(con, pin) {
        Ok(()) => Ok(()),
        Err(Out::Sec(r)) => Err(Some(r)),
        Err(Out::Bare(_)) => Err(None),
    })
}

pub async fn list(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let pin = contacts::x_pin(req.headers());
    ported::read_as(app, peer, req, move |db, con, u| {
        let Some(pin) = pin else {
            return Ok(None);
        };
        if let Err(r) = pin_gate(con, &pin)? {
            return Ok(r);
        }
        let Some(mut rows) = rows(con, &now_s())? else {
            return Ok(None);
        };
        if let Some(me) = mine(u) {
            let Some(d) = districts(con, &db.state)? else {
                return Ok(None);
            };
            rows.retain(|r| rid_sigun(&d, s(r, "rid")).as_deref() == Some(me));
        }
        Ok(Some(no_store(&json!({"rows": rows}))))
    })
    .await
}

pub async fn history_route(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let pin = contacts::x_pin(req.headers());
    let rid = query_one(req.uri().query(), "rid");
    ported::read_as(app, peer, req, move |db, con, u| {
        // 빠짐(422) · 둘 이상 · 깨진 %XX · 못 읽는 머리는 파이썬 판
        let (Some(Some(rid)), Some(pin)) = (rid, pin) else {
            return Ok(None);
        };
        if rid.contains('\u{fffd}') {
            return Ok(None);
        }
        if let Err(r) = pin_gate(con, &pin)? {
            return Ok(r);
        }
        if let Some(me) = mine(u) {
            let Some(d) = districts(con, &db.state)? else {
                return Ok(None);
            };
            if rid_sigun(&d, &rid).as_deref() != Some(me) {
                return Ok(Some(with_status(
                    &json!({"detail": format!("{me} 지구가 아니다")}),
                    StatusCode::FORBIDDEN,
                )));
            }
        }
        Ok(match history(con, &rid, &now_s())? {
            None => None,
            Some(None) => Some(with_status(
                &json!({"detail": "이 지구에는 현장 기록이 없다"}),
                StatusCode::NOT_FOUND,
            )),
            Some(Some(v)) => Some(no_store(&v)),
        })
    })
    .await
}

/// `hours` — Query(24, ge=1, le=168). 둘 이상 · 애매한 꼴 · 범위 밖(422)은 None
fn hours_param(q: Option<&str>) -> Option<i64> {
    match query_one(q, "hours")? {
        None => Some(24),
        Some(v) => query::int(Some(&v), 24, 1, 168),
    }
}

pub async fn board_route(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let pin = contacts::x_pin(req.headers());
    let hours = hours_param(req.uri().query());
    ported::read_as(app, peer, req, move |db, con, u| {
        let (Some(hours), Some(pin)) = (hours, pin) else {
            return Ok(None);
        };
        if !contacts::put_clear(con)? {
            return Ok(None);
        }
        let Some(notes) = contacts::pin_ok(con, &pin)? else {
            return Ok(None);
        };
        let Some(d) = districts(con, &db.state)? else {
            return Ok(None);
        };
        let Some(mut out) = board(con, &d, hours, &now_s(), notes)? else {
            return Ok(None);
        };
        if let Some(me) = mine(u) {
            out.retain(|g| s(g, "sigun") == me);
        }
        Ok(Some(no_store(&json!({"siguns": out, "hours": hours}))))
    })
    .await
}

pub async fn field_actions(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let hours = hours_param(req.uri().query());
    let sigun = query_one(req.uri().query(), "sigun");
    ported::read_as(app, peer, req, move |_, con, u| {
        let (Some(hours), Some(sigun)) = (hours, sigun) else {
            return Ok(None);
        };
        if sigun.as_deref().is_some_and(|s| s.contains('\u{fffd}')) {
            return Ok(None);
        }
        // `_my_sigun(request) or sigun` — 시군 사용자가 아니면 쿼리(빈 글이면 거르지 않는다)
        let sg = match u.role {
            Role::Sigun => u.sigun.clone().filter(|s| !s.is_empty()).or(sigun),
            _ => sigun,
        }
        .filter(|s| !s.is_empty());
        let Some(rows) = actions(con, hours, &now_s())? else {
            return Ok(None);
        };
        let rows: Vec<Value> = rows
            .into_iter()
            .filter(|r| sg.as_deref().is_none_or(|g| s(r, "sigun") == g))
            .collect();
        Ok(Some(no_store(&json!({"rows": rows}))))
    })
    .await
}

#[derive(Clone, Copy)]
enum Page {
    Html,
    Data,
    Photo(i64),
}

/// `/r/{token}`(…) — 토큰 · 종류. 인코딩된 경로 · 모르는 꼴은 None
fn page_of(path: &str) -> Option<(&str, Page)> {
    let rest = path.strip_prefix("/r/")?;
    if rest.contains('%') {
        return None;
    }
    let (tok, kind) = match rest.split_once('/') {
        None => (rest, Page::Html),
        Some((t, "data")) => (t, Page::Data),
        Some((t, p)) => (t, Page::Photo(plain_int(p.strip_prefix("photo/")?)?)),
    };
    (!tok.is_empty()).then_some((tok, kind))
}

/// 링크 페이지 답 — None 은 넘김(404 · 판정 · 쓰기 포함)
fn page_answer(
    con: &Connection,
    state: &Path,
    path: &str,
    query: Option<&str>,
) -> anyhow::Result<Option<Response>> {
    let Some((tok, kind)) = page_of(path) else {
        return Ok(None);
    };
    match kind {
        Page::Html => {
            // form(token) — 없는 링크면 404, 그 밖의 오류(500)도 파이썬 판과 같게 먼저 다 만들어 본다
            let Some(Some(_)) = form(con, state, tok, "")? else {
                return Ok(None);
            };
            Ok(Some(
                (
                    [
                        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                        // no_cache_html 미들웨어가 text/html 의 Cache-Control 을 바꾼다
                        (header::CACHE_CONTROL, "no-cache, must-revalidate"),
                    ],
                    PAGE,
                )
                    .into_response(),
            ))
        }
        Page::Data => {
            let Some(p) = query_one(query, "p") else {
                return Ok(None);
            };
            let p = p.unwrap_or_default();
            if p.contains('\u{fffd}') {
                return Ok(None);
            }
            Ok(form(con, state, tok, &p)?
                .flatten()
                .map(|v| ported::json(&v)))
        }
        Page::Photo(id) => {
            let rid = con
                .prepare_cached("SELECT rid FROM duty_link WHERE token=?1")?
                .query_map([tok], |r| Ok(text(r.get_ref(0)?)))?
                .next()
                .transpose()?;
            let Some(Some(rid)) = rid else {
                return Ok(None);
            };
            let got = con
                .prepare_cached("SELECT photo FROM duty_log WHERE id=?1 AND rid=?2")?
                .query_map(rusqlite::params![id, rid], |r| Ok(text(r.get_ref(0)?)))?
                .next()
                .transpose()?;
            // 이 판이 쓴 이름(<번호>.jpg)만 — 그 밖(경로 · 빈 것 · 없음)은 파이썬 판
            let Some(Some(name)) = got else {
                return Ok(None);
            };
            let ok_name = name
                .strip_suffix(".jpg")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if !ok_name {
                return Ok(None);
            }
            let f = state.join("replies").join(&name);
            if !f.is_file() {
                return Ok(None);
            }
            let Ok(b) = std::fs::read(&f) else {
                return Ok(None);
            };
            Ok(Some(
                (
                    [
                        (header::CONTENT_TYPE, "image/jpeg"),
                        (header::CACHE_CONTROL, "private, max-age=3600"),
                    ],
                    b,
                )
                    .into_response(),
            ))
        }
    }
}

/// `GET /r/{token}` · `/r/{token}/data` · `/r/{token}/photo/{id}` — auth.OPEN(로그인 · 받는 곳 판단 없음, 누구에게나 같은 답)
pub async fn page(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if req.method() == Method::GET
        && !req.headers().contains_key(header::RANGE)
        && let Some(db) = app.db.clone()
    {
        let path = req.uri().path().to_owned();
        let query = req.uri().query().map(str::to_owned);
        let job = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Response>> {
            let con = db.open()?;
            page_answer(&con, &db.state, &path, query.as_deref())
        });
        match job.await {
            Ok(Ok(Some(res))) => return ported::stamp(res),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "회신 링크 — 못 읽어 파이썬 판으로 넘긴다"),
            Err(e) => tracing::warn!(error = %e, "회신 링크 처리 실패 — 파이썬 판으로 넘긴다"),
        }
    }
    proxy::send(&app.up, peer, req).await
}

/// `GET /api/districts/shapes` — 위키 `data/지구필지.geojson.gz`(풀어서) · 없으면 `.geojson` · 그것도 없으면 빈 묶음
pub async fn shapes(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if req.uri().query().is_some() {
        return proxy::send(&app.up, peer, req).await;
    }
    ported::read(app, peer, req, |_, con| {
        let Some(w) = wiki::SWITCH.get() else {
            return Ok(None);
        };
        if !Wiki::same_folder(con)? {
            return Ok(None);
        }
        let d = w.root().join("data");
        let Some(body) = shapes_body(&d) else {
            return Ok(None);
        };
        Ok(Some(
            ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        ))
    })
    .await
}

const EMPTY_FC: &[u8] = br#"{"type":"FeatureCollection","features":[]}"#;

/// 파이썬 판과 같은 바이트를 장담할 때만 — gz 는 한 덩이(+ 끝 0 바이트)만 풀고, 그 밖(여러 덩이 · 깨짐 · 빈 파일 · 폴더 · 권한)은 None
fn shapes_body(d: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let gz = d.join("지구필지.geojson.gz");
    if wiki::exists(&gz)? {
        let m = std::fs::metadata(&gz).ok()?;
        if !m.is_file() {
            return None;
        }
        let raw = std::fs::read(&gz).ok()?;
        if raw.is_empty() {
            return None;
        }
        let mut dec = flate2::bufread::GzDecoder::new(raw.as_slice());
        let mut out = Vec::new();
        dec.read_to_end(&mut out).ok()?;
        let rest = dec.into_inner();
        if rest.iter().any(|b| *b != 0) {
            return None; // 다음 덩이 · 쓰레기 — 파이썬 판 gzip.decompress 갈래를 짐작하지 않는다
        }
        return Some(out);
    }
    let plain = d.join("지구필지.geojson");
    match std::fs::metadata(&plain) {
        Ok(m) if m.is_file() => std::fs::read(&plain).ok(),
        Ok(_) => None,
        Err(e) if matches!(e.raw_os_error(), Some(2 | 20)) => Some(EMPTY_FC.to_vec()),
        Err(_) => None,
    }
}

pub(crate) mod ask;
pub(crate) mod photo;
pub(crate) mod post;

#[cfg(test)]
mod tests;
