//! GET /api/events · /api/events/{eid} — 파이썬 판 app/events.py listing · detail(+ reply.field_log): 호우 사건 묶음.

use std::net::SocketAddr;

use axum::{
    extract::{ConnectInfo, Path, RawQuery, Request, State},
    response::Response,
};
use rusqlite::{Connection, OptionalExtension, params, types::Value as Sql};
use serde_json::{Map, Value, json};

use crate::{
    AppState, ported,
    pyval::{cell, head, plain_int, query_one, row, sql_truthy},
};

/// 파이썬 판 ai.SIGUN_FULL(줄임 → 온 이름)
pub(crate) const SIGUN_FULL: [(&str, &str); 18] = [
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
/// 파이썬 판 reply.STEPS + reply.SIDE
const LAB: [(&str, &str); 7] = [
    ("ask", "요청"),
    ("view", "열람"),
    ("ack", "확인"),
    ("doing", "조치 중"),
    ("done", "조치 완료"),
    ("na", "해당 없음"),
    ("help", "지원 필요"),
];

pub async fn list(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |_, con| {
        // limit — 없으면 30, 분명한 정수만(나머지 · 422 는 파이썬 판)
        let limit = match query_one(query.as_deref(), "limit") {
            Some(None) => 30,
            Some(Some(v)) => match plain_int(&v) {
                Some(n) => n,
                None => return Ok(None),
            },
            None => return Ok(None),
        };
        Ok(listing(con, limit.clamp(1, 200))?.map(|rows| ported::json(&json!({"rows": rows}))))
    })
    .await
}

pub async fn one(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(eid): Path<String>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |_, con| {
        let Some(eid) = plain_int(&eid) else {
            return Ok(None);
        };
        // 없는 사건(404)도 파이썬 판이 답한다
        Ok(detail(con, eid)?.map(|d| ported::json(&d)))
    })
    .await
}

/// 사건 한 줄 — (id · start · end · last 는 JSON, alerts 는 읽은 JSON, 기간 a · b)
struct Event {
    head: Map<String, Value>,
    a: Sql,
    b: Sql,
}

fn event(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Event>> {
    let mut head = Map::new();
    for (i, k) in ["id", "start", "end", "last"].into_iter().enumerate() {
        let Some(v) = cell(r.get_ref(i)?) else {
            return Ok(None);
        };
        head.insert(k.into(), v);
    }
    // json.loads(ev["alerts"]) — 글자가 아니거나 serde 가 못 읽는 것(NaN 등)은 넘긴다
    let Ok(Some(alerts)) = r
        .get::<_, String>(4)
        .map(|s| serde_json::from_str::<Value>(&s).ok())
    else {
        return Ok(None);
    };
    head.insert("alerts".into(), alerts);
    let a: Sql = r.get(1)?;
    let end: Sql = r.get(2)?;
    let b = if sql_truthy(&end) {
        end
    } else {
        Sql::Text("9999".into())
    };
    Ok(Some(Event { head, a, b }))
}

const EVENT_COLS: &str = "SELECT id, start, end, last, alerts FROM event";

fn listing(con: &Connection, limit: i64) -> anyhow::Result<Option<Vec<Value>>> {
    let evs = con
        .prepare(&format!("{EVENT_COLS} ORDER BY id DESC LIMIT ?1"))?
        .query_map([limit], event)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for ev in evs {
        let Some(Event { mut head, a, b }) = ev else {
            return Ok(None);
        };
        let id = Sql::from(head["id"].as_i64());
        let (n, sg): (i64, Option<String>) = con.query_row(
            "SELECT COUNT(*) n, GROUP_CONCAT(DISTINCT sigun) sg FROM stage_log WHERE event=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let dn: i64 = con.query_row(
            "SELECT COUNT(*) FROM decision WHERE at>=?1 AND at<=?2 AND gone IS NULL",
            params![a, b],
            |r| r.get(0),
        )?;
        let siguns: Vec<&str> = match sg.as_deref() {
            Some(s) if !s.is_empty() => s.split(',').collect(),
            _ => Vec::new(),
        };
        head.insert("log".into(), n.into());
        head.insert("siguns".into(), siguns.into());
        head.insert("decisions".into(), dn.into());
        out.push(Value::Object(head));
    }
    Ok(Some(out))
}

/// `{"kind": kind, **dict(r)}` 줄들 — 못 옮기는 칸이 있으면 None
fn tagged(
    con: &Connection,
    sql: &str,
    p: impl rusqlite::Params,
    kind: &str,
) -> rusqlite::Result<Option<Vec<Map<String, Value>>>> {
    let mut st = con.prepare(sql)?;
    let rows = st
        .query_map(p, |r| {
            Ok(row(r)?.map(|m| {
                let mut out = Map::new();
                out.insert("kind".into(), kind.into());
                out.extend(m);
                out
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().collect())
}

fn detail(con: &Connection, eid: i64) -> anyhow::Result<Option<Value>> {
    let Some(ev) = con
        .query_row(&format!("{EVENT_COLS} WHERE id=?1"), [eid], event)
        .optional()?
    else {
        return Ok(None);
    };
    let Some(Event { mut head, a, b }) = ev else {
        return Ok(None);
    };
    let Some(mut rows) = tagged(
        con,
        "SELECT * FROM stage_log WHERE event=?1",
        [eid],
        "stage",
    )?
    else {
        return Ok(None);
    };
    let Some(dec) = tagged(
        con,
        "SELECT * FROM decision WHERE at>=?1 AND at<=?2 AND gone IS NULL",
        params![a, b],
        "decision",
    )?
    else {
        return Ok(None);
    };
    rows.extend(dec);
    // reply.field_log 은 a · b 에 .replace 를 쓴다 — 글자가 아니면 파이썬 판 500
    let (Sql::Text(a), Sql::Text(b)) = (&a, &b) else {
        return Ok(None);
    };
    let Some(field) = field_log(con, a, b)? else {
        return Ok(None);
    };
    rows.extend(field);
    // (at, kind) 순 — 둘 다 글자여야 파이썬이 견줄 수 있다
    if !rows
        .iter()
        .all(|r| r.get("at").is_some_and(Value::is_string) && r["kind"].is_string())
    {
        return Ok(None);
    }
    let key = |r: &Map<String, Value>| {
        (
            r["at"].as_str().unwrap_or_default().to_owned(),
            r["kind"].as_str().unwrap_or_default().to_owned(),
        )
    };
    rows.sort_by_key(key);
    head.insert("rows".into(), rows.into_iter().map(Value::Object).collect());
    Ok(Some(Value::Object(head)))
}

/// 파이썬 판 reply.field_log — 사건 기간의 현장 요청 · 회신 · 덧붙임(이름 · 메모 글 없이).
fn field_log(
    con: &Connection,
    a: &str,
    b: &str,
) -> rusqlite::Result<Option<Vec<Map<String, Value>>>> {
    let a = a.replace('T', " ");
    let b = b.replace('T', " ");
    let mut st = con.prepare(
        "SELECT l.at, l.kind, l.action, l.memo, l.photo, k.sigun, k.name FROM duty_log l \
         JOIN duty_link k ON k.rid = l.rid \
         WHERE l.at >= ?1 AND l.at <= ?2 AND l.kind IN ('ask', 'reply', 'note') ORDER BY l.id",
    )?;
    let got = st
        .query_map([head(&a, 16), head(&b, 16)], |r| {
            Ok((
                r.get::<_, Sql>(0)?,
                r.get::<_, Sql>(1)?,
                r.get::<_, Sql>(2)?,
                r.get::<_, Sql>(3)?,
                r.get::<_, Sql>(4)?,
                r.get::<_, Sql>(5)?,
                r.get::<_, Sql>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for (at, kind, action, memo, photo, sg, name) in got {
        // kind 는 IN (…) 로 글자, at · 시군은 글자여야 한다(파이썬 판 .replace · dict 열쇠)
        let (Sql::Text(at), Sql::Text(kind), Sql::Text(sg)) = (at, kind, sg) else {
            return Ok(None);
        };
        let action = match action {
            Sql::Null => None,
            Sql::Text(s) => Some(s),
            _ => return Ok(None),
        };
        if kind == "reply" && action.as_deref() == Some("undo") {
            continue;
        }
        let step: Value = match kind.as_str() {
            "ask" => "요청".into(),
            "note" => "덧붙임".into(),
            _ => match action.as_deref() {
                None => Value::Null,
                Some(act) => {
                    let k = if act == "not" { "ack" } else { act };
                    LAB.iter()
                        .find(|(c, _)| *c == k)
                        .map_or(act, |(_, l)| l)
                        .into()
                }
            },
        };
        let short = SIGUN_FULL
            .iter()
            .find(|(_, full)| *full == sg)
            .map_or(sg.as_str(), |(s, _)| s);
        let Some(name) = cell((&name).into()) else {
            return Ok(None);
        };
        let mut m = Map::new();
        m.insert("kind".into(), "field".into());
        m.insert("at".into(), format!("{}:00", at.replace(' ', "T")).into());
        m.insert("sigun".into(), short.into());
        m.insert("name".into(), name);
        m.insert("step".into(), step);
        m.insert("memo".into(), (sql_truthy(&memo) && kind != "ask").into());
        m.insert("photo".into(), sql_truthy(&photo).into());
        out.push(m);
    }
    Ok(Some(out))
}
