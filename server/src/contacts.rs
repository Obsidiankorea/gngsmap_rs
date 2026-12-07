//! 연락처 잠금 번호 — 파이썬 판 main.api_contacts_pin_get(app/contacts.py `locked` · `FILE`).
//!
//! `GET /api/settings/contacts-pin` → `{"locked": bool(get_setting("contacts_pin", "")), "file": (state/contacts.csv).exists()}`.
//! 연락처 파일은 **열지 않는다**(있는지만). 잠금 번호 해시도 응답에 나가지 않는다.
//! 넘기는 것: 설정 칸이 글이 아님(json.loads TypeError → 500) · 파이썬 판과 같은 값으로 읽는다고 장담 못 하는 글.
//!
//! `PUT /api/settings/contacts-pin`(쓰기 스위치 GN_WRITE=1 — write.rs 문을 지난 뒤, 관리자만) — main.api_contacts_pin_put 차례 그대로:
//! 잠겨 있으면 `_contacts_pin(old)`(5분에 5번 틀리면 429 · 틀리면 401 + 틀린 시각 기억) → `set_pin`(new 가 있으면 숫자 4자리 이상, 아니면 400)
//! → `contacts_pin` = `json.dumps(sha256("gn-contacts:" + new).hexdigest())`(비우면 `""`) → GET 과 같은 답.
//! 틀린 횟수(`_PIN_FAIL`)는 **프로세스마다 따로**다 — 파이썬 판은 연락처 · 회신 경로의 틀림도 같이 센다(PORTING.md '알고 두는 차이').

use std::{
    net::SocketAddr,
    path::Path,
    sync::{Mutex, PoisonError},
};

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    AppState, account,
    auth::Role,
    cpyjson,
    events::SIGUN_FULL,
    ported,
    pyval::query_one,
    setting::{self, Stored},
    write::{Out, detail, internal, ok},
};

/// 저장된 잠금 값(파이썬 판 `db.get_setting("contacts_pin", "")`) — 애매하면 None.
fn want(con: &Connection) -> rusqlite::Result<Option<cpyjson::Val>> {
    Ok(match setting::raw(con, "contacts_pin")? {
        Some(Stored::Missing) => Some(cpyjson::Val::Str(String::new())),
        Some(Stored::Text(s)) => match cpyjson::loads(&s) {
            Ok(v) => Some(v),
            Err(cpyjson::Error::Decode(_)) => Some(cpyjson::Val::Str(String::new())),
            Err(cpyjson::Error::Unsupported(_)) => None,
        },
        None => None,
    })
}

/// 파이썬 판이 같은 길로 갈 것이 분명한가 — 잠겼으면 `hmac.compare_digest(want, _h(pin))` 가 되는 값(ASCII 글)이어야 한다
/// (글 아님 · ASCII 아닌 글은 TypeError → 500). 아니면 넘긴다(아무것도 쓰기 전).
pub(crate) fn put_clear(con: &Connection) -> rusqlite::Result<bool> {
    Ok(match want(con)? {
        Some(cpyjson::Val::Str(w)) => w.is_ascii(),
        Some(v) => !v.truthy(),
        None => false,
    })
}

/// 파이썬 판 contacts._h
fn pin_hash(pin: &str) -> String {
    Sha256::digest(format!("gn-contacts:{pin}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 파이썬 판 `hmac.compare_digest` — 길이가 같으면 내용과 상관없이 같은 시간
fn same_digest(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// 파이썬 판 main._PIN_FAIL — 잠금 번호 틀린 시각(이 프로세스)
static PIN_FAIL: Mutex<Vec<f64>> = Mutex::new(Vec::new());

/// 파이썬 판 main._contacts_pin — 5분에 5번 틀렸으면 **잠금이 없어도** 429, 잠겨 있고 틀리면 401(+ 틀린 시각).
/// `put_clear` 를 본 뒤에 부른다.
pub(crate) fn check_pin(con: &Connection, pin: &str) -> Result<(), Out> {
    let Ok(Some(w)) = want(con) else {
        return Err(internal());
    };
    let now = account::epoch();
    let mut fails = PIN_FAIL.lock().unwrap_or_else(PoisonError::into_inner);
    fails.retain(|t| now - t < 300.0);
    if fails.len() >= 5 {
        return Err(detail(429, "잠금 번호를 여러 번 틀렸다 — 5분 뒤 다시"));
    }
    // pin_ok: `not want or compare_digest(want, _h(pin))`
    match w {
        w if !w.truthy() => Ok(()),
        cpyjson::Val::Str(w) if same_digest(&w, &pin_hash(pin)) => Ok(()),
        cpyjson::Val::Str(_) => {
            fails.push(now);
            Err(detail(401, "잠금 번호가 필요하다"))
        }
        _ => Err(internal()),
    }
}

/// 파이썬 판 contacts.pin_ok(pin) — 틀려도 세지 않는다(파견 현황판의 메모 보이기). `put_clear` 를 본 뒤에 부른다.
pub(crate) fn pin_ok(con: &Connection, pin: &str) -> rusqlite::Result<Option<bool>> {
    Ok(match want(con)? {
        Some(w) if !w.truthy() => Some(true),
        Some(cpyjson::Val::Str(w)) => Some(same_digest(&w, &pin_hash(pin))),
        _ => None,
    })
}

/// PUT 처리기 — `new` 는 `str(body.get("new") or "")`(아직 strip 전), `old` 는 `str(body.get("old") or "")`.
/// 문(write.rs)이 `put_clear` 를 본 뒤 부른다.
pub(crate) fn put_pin(con: &Connection, state: &Path, old: &str, new: &str) -> Out {
    // `if contacts.locked(): _contacts_pin(old)` — 잠금이 없으면 틀린 횟수도 보지 않는다
    match locked(con) {
        Ok(Some(true)) => {
            if let Err(o) = check_pin(con, old) {
                return o;
            }
        }
        Ok(Some(false)) => {}
        _ => return internal(),
    }
    // set_pin — pin_ok(old) 는 위에서 맞았다(또는 잠금 없음)
    let new = crate::pyjson::strip(new);
    if !new.is_empty() && (new.len() < 4 || !new.bytes().all(|b| b.is_ascii_digit())) {
        return detail(400, "숫자 4자리 이상");
    }
    let stored = if new.is_empty() {
        String::new()
    } else {
        pin_hash(new)
    };
    let wrote = con.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES('contacts_pin', ?1)",
        [format!("\"{stored}\"")],
    );
    match (wrote, pin_state(con, state)) {
        (Ok(_), Ok(Some(v))) => ok(&v),
        _ => internal(),
    }
}

/// 파이썬 판 contacts.locked() — 애매하면 None.
pub(crate) fn locked(con: &Connection) -> rusqlite::Result<Option<bool>> {
    Ok(match setting::raw(con, "contacts_pin")? {
        Some(Stored::Missing) => Some(false),
        Some(Stored::Text(s)) => match cpyjson::loads(&s) {
            Ok(v) => Some(v.truthy()),
            // JSONDecodeError 면 기본값 "" — 그 밖(깊은 중첩 RecursionError 등)은 장담 못 한다
            Err(cpyjson::Error::Decode(_)) => Some(false),
            Err(cpyjson::Error::Unsupported(_)) => None,
        },
        None => None,
    })
}

/// `{locked, file}` — 쓰기(PUT) 뒤에도 같은 답을 낸다(파이썬 판 `return await api_contacts_pin_get()`).
pub(crate) fn pin_state(
    con: &Connection,
    state: &Path,
) -> rusqlite::Result<Option<serde_json::Value>> {
    Ok(locked(con)?.map(|l| json!({"locked": l, "file": state.join("contacts.csv").exists()})))
}

pub async fn pin(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // 쿼리가 붙어도 FastAPI 는 보지 않는다
    ported::read(app, peer, req, |db, con| {
        Ok(pin_state(con, &db.state)?.map(|v| ported::json(&v)))
    })
    .await
}

// ── GET /api/contacts — 시군 우려지역 담당자(잠금 번호 뒤) ─────────────────

/// csv.DictReader 줄 하나 — 이름 → 값(짧은 줄의 남은 이름은 restval None — 같은 이름이 뒤에 또 있으면 앞 값을 None 으로 덮는다)
pub(crate) type Row = Vec<(String, Option<String>)>;

/// 지역ID → [{who, tel}] — 넣은 차례 그대로
type People = Vec<(String, Vec<Value>)>;

pub(crate) fn field<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    r.iter()
        .find(|(n, _)| n == k)
        .and_then(|(_, v)| v.as_deref())
}

/// `r.get(k)` 가 참인 글일 때만
pub(crate) fn truthy<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    field(r, k).filter(|v| !v.is_empty())
}

/// 파이썬 판 contacts._rows — `{지역ID: 줄}`(같은 지역ID 는 처음 자리 · 마지막 줄). 파일이 없으면 빈 것.
/// 파이썬 csv 와 같게 읽는다고 장담 못 하는 파일(따옴표 · NUL · 아주 긴 줄 · 첫 줄이 빔 · UTF-8 아님 · 폴더 · 못 읽음)은 None(넘긴다).
pub(crate) fn csv_rows(file: &Path) -> Option<Vec<(String, Row)>> {
    let bytes = match std::fs::metadata(file) {
        Err(_) => return Some(Vec::new()), // FILE.stat() OSError → {}
        Ok(m) if !m.is_file() => return None,
        Ok(_) => std::fs::read(file).ok()?,
    };
    let text = String::from_utf8(bytes).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.contains(['"', '\0']) {
        return None;
    }
    // newline="" + csv: \r\n · \r · \n 이 줄 끝, 빈 줄은 [](DictReader 가 건너뛴다)
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
        lines.push(&rest[..end]);
        rest = &rest[end..];
        rest = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix('\r'))
            .or_else(|| rest.strip_prefix('\n'))
            .unwrap_or(rest);
    }
    if lines.iter().any(|l| l.chars().count() > 100_000) {
        return None; // csv.field_size_limit 131072
    }
    let mut it = lines.into_iter();
    let Some(head) = it.next() else {
        return Some(Vec::new());
    };
    if head.is_empty() {
        return None; // fieldnames = []
    }
    let names: Vec<&str> = head.split(',').collect();
    let mut out: Vec<(String, Row)> = Vec::new();
    for line in it.filter(|l| !l.is_empty()) {
        // dict(zip(fieldnames, row)) 다음 fieldnames[len(row):] 에 restval — 이름 차례대로 덮어쓰는 것과 같다
        let vals: Vec<&str> = line.split(',').collect();
        let mut row: Row = Vec::new();
        for (i, k) in names.iter().enumerate() {
            let v = vals.get(i).map(|v| (*v).to_owned());
            match row.iter_mut().find(|(n, _)| n == k) {
                Some(slot) => slot.1 = v,
                None => row.push(((*k).to_owned(), v)),
            }
        }
        let Some(rid) = field(&row, "지역ID")
            .filter(|r| !r.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };
        match out.iter_mut().find(|(r, _)| *r == rid) {
            Some(slot) => slot.1 = row,
            None => out.push((rid, row)),
        }
    }
    Some(out)
}

/// `csv_rows` 의 까닭 있는 판 — 못 읽으면 한국어 까닭. `lenient`(파이썬 판 없이)면 `csv_rows` 가 넘기던 꼴(따옴표 든 칸 ·
/// 빈 첫 줄)도 csv 규칙(따옴표 · 줄바꿈 든 칸)대로 다시 읽는다 — 같은 지역ID 는 처음 자리 · 마지막 줄.
pub(crate) fn csv_rows_why(file: &Path, lenient: bool) -> Result<Vec<(String, Row)>, String> {
    if let Some(rows) = csv_rows(file) {
        return Ok(rows);
    }
    const NAME: &str = "연락처 파일(state/contacts.csv)";
    match std::fs::metadata(file) {
        Ok(m) if !m.is_file() => return Err(format!("{NAME}이 파일이 아니다")),
        Err(e) => return Err(format!("{NAME}을 읽지 못했다 — {e}")),
        Ok(_) => {}
    }
    let bytes = std::fs::read(file).map_err(|e| format!("{NAME}을 읽지 못했다 — {e}"))?;
    if !lenient {
        return Err(format!(
            "{NAME}을 파이썬 판과 같게 읽는다고 장담할 수 없는 꼴이다"
        ));
    }
    let rows = crate::reply::dict_csv_bytes(bytes)
        .ok_or_else(|| format!("{NAME}이 UTF-8 csv 가 아니다(또는 NUL · 아주 긴 칸)"))?;
    let mut out: Vec<(String, Row)> = Vec::new();
    for row in rows {
        let Some(rid) = truthy(&row, "지역ID").map(str::to_owned) else {
            continue;
        };
        match out.iter_mut().find(|(r, _)| *r == rid) {
            Some(slot) => slot.1 = row,
            None => out.push((rid, row)),
        }
    }
    Ok(out)
}

/// 파이썬 판 reply.current_by_sigun —지역ID → [{who, tel}](링크 페이지에서 등록한 지금 담당). 글 아닌 칸이면 None.
fn live(con: &Connection, sigun_full: Option<&str>) -> anyhow::Result<Option<People>> {
    let mut st = con.prepare(
        "SELECT p.rid, p.rank, p.name, p.tel FROM duty_person p JOIN duty_link l ON l.rid = p.rid \
         WHERE p.until IS NULL AND (?1 IS NULL OR l.sigun = ?1) ORDER BY p.id",
    )?;
    let mut rows = st.query([sigun_full])?;
    let mut out: People = Vec::new();
    while let Some(r) = rows.next()? {
        let text = |i| match r.get_ref(i) {
            Ok(rusqlite::types::ValueRef::Text(t)) => {
                std::str::from_utf8(t).ok().map(str::to_owned)
            }
            _ => None,
        };
        let (Some(rid), Some(rank), Some(name), Some(tel)) = (text(0), text(1), text(2), text(3))
        else {
            return Ok(None);
        };
        let who = crate::pyjson::strip(&format!("{rank} {name}")).to_owned();
        let one = json!({"who": who, "tel": tel});
        match out.iter_mut().find(|(r, _)| *r == rid) {
            Some(slot) => slot.1.push(one),
            None => out.push((rid, vec![one])),
        }
    }
    Ok(Some(out))
}

/// 파이썬 판 contacts.of_sigun
fn of_sigun(con: &Connection, state: &Path, sigun: &str) -> anyhow::Result<Option<Value>> {
    let Some(rows) = csv_rows(&state.join("contacts.csv")) else {
        return Ok(None);
    };
    let full = SIGUN_FULL
        .iter()
        .find(|(k, _)| *k == sigun)
        .map_or(sigun, |(_, v)| v);
    let Some(live) = live(con, (sigun != "all").then_some(full))? else {
        return Ok(None);
    };
    if rows.is_empty() && live.is_empty() {
        return Ok(Some(json!({"on": false, "people": {}, "check": {}})));
    }
    let mut people = serde_json::Map::new();
    let mut check = serde_json::Map::new();
    for (rid, r) in &rows {
        if sigun != "all" && field(r, "시군") != Some(full) {
            continue;
        }
        let list: Vec<Value> = ["1", "2"]
            .iter()
            .filter(|i| {
                truthy(r, &format!("담당{i}_연락처"))
                    .or(truthy(r, &format!("담당{i}")))
                    .is_some()
            })
            .map(|i| {
                let who = truthy(r, &format!("담당{i}")).unwrap_or("");
                let tel = truthy(r, &format!("담당{i}_연락처_정규화"))
                    .or(truthy(r, &format!("담당{i}_연락처")))
                    .unwrap_or("");
                json!({"who": who, "tel": tel})
            })
            .collect();
        people.insert(rid.clone(), Value::Array(list));
        if let Some(c) = truthy(r, "연락처확인") {
            check.insert(rid.clone(), json!(c));
        }
    }
    for (rid, list) in live {
        people.insert(rid, Value::Array(list));
    }
    let n = people.len();
    Ok(Some(
        json!({"on": true, "people": people, "check": check, "n": n}),
    ))
}

/// `x-pin` 머리 하나(글로 읽히는 것) — 없으면 Some(""), 둘 이상 · 못 읽음은 None(넘긴다).
pub(crate) fn x_pin(h: &axum::http::HeaderMap) -> Option<String> {
    let mut all = h.get_all("x-pin").iter();
    match (all.next(), all.next()) {
        (None, _) => Some(String::new()),
        (Some(v), None) => v.to_str().ok().map(str::to_owned),
        _ => None,
    }
}

pub async fn list(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let sigun = query_one(req.uri().query(), "sigun");
    let pin = x_pin(req.headers());
    ported::read_as(app, peer, req, move |db, con, u| {
        // 빠짐(422) · 둘 이상 · 깨진 %XX · 못 읽는 머리는 파이썬 판
        let (Some(Some(sigun)), Some(pin)) = (sigun, pin) else {
            return Ok(None);
        };
        if sigun.contains('\u{fffd}') || !put_clear(con)? {
            return Ok(None);
        }
        if u.role == Role::Sigun
            && let Some(mine) = u.sigun.as_deref().filter(|m| !m.is_empty())
            && sigun != mine
        {
            let mut r =
                ported::json(&json!({"detail": format!("{mine} 사용자는 {mine} 연락처만 본다")}));
            *r.status_mut() = StatusCode::FORBIDDEN;
            return Ok(Some(r));
        }
        if let Err(o) = check_pin(con, &pin) {
            return Ok(match o {
                Out::Sec(r) => Some(r),
                Out::Bare(_) => None,
            });
        }
        Ok(of_sigun(con, &db.state, &sigun)?.map(|v| {
            let mut r = ported::json(&v);
            r.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            r
        }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn con(v: Option<&str>) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT)")
            .unwrap();
        if let Some(v) = v {
            c.execute("INSERT INTO setting VALUES ('contacts_pin', ?1)", [v])
                .unwrap();
        }
        c
    }

    #[test]
    fn locked_is_python_truthiness() {
        for (v, want) in [
            (None, Some(false)),
            (Some("\"\""), Some(false)),
            (Some("\"ab12\""), Some(true)),
            (Some("0"), Some(false)),
            (Some("1"), Some(true)),
            (Some("null"), Some(false)),
            (Some("[]"), Some(false)),
            (Some("NaN"), Some(true)),
            (Some("not json"), Some(false)),
            (Some(""), Some(false)),
            (Some(&"[".repeat(1200)), None),
        ] {
            assert_eq!(locked(&con(v)).unwrap(), want, "{v:?}");
        }
        let c = con(None);
        // 글 아닌 칸(바이트) — 파이썬 판 json.loads 가 바이트를 풀어 읽는다, 장담 못 함
        c.execute("INSERT INTO setting VALUES ('contacts_pin', X'31')", [])
            .unwrap();
        assert_eq!(locked(&c).unwrap(), None);
    }

    fn status(o: Out) -> (u16, serde_json::Value) {
        let (Out::Sec(r) | Out::Bare(r)) = o;
        let code = r.status().as_u16();
        let body =
            futures_util::FutureExt::now_or_never(axum::body::to_bytes(r.into_body(), usize::MAX))
                .unwrap()
                .unwrap();
        (code, serde_json::from_slice(&body).unwrap_or_default())
    }

    #[test]
    fn put_follows_python_order() {
        let c = con(None);
        let dir = std::env::temp_dir();
        assert!(put_clear(&c).unwrap());
        assert_eq!(status(put_pin(&c, &dir, "", "12a4")).0, 400);
        assert_eq!(status(put_pin(&c, &dir, "", " 123 ")).0, 400);
        let (code, v) = status(put_pin(&c, &dir, "", " 1234\t"));
        assert_eq!((code, &v["locked"]), (200, &json!(true)));
        let stored: String = c
            .query_row(
                "SELECT value FROM setting WHERE key='contacts_pin'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // 파이썬 json.dumps(hashlib.sha256(b"gn-contacts:1234").hexdigest())
        assert_eq!(
            stored,
            "\"cd466070c433940931f7e9bb74603007c4be3f2ba6ec02c13480eb58249f19da\""
        );
        for _ in 0..5 {
            assert_eq!(status(put_pin(&c, &dir, "9999", "")).0, 401);
        }
        // 다섯 번 틀리면 맞는 번호도 429
        assert_eq!(status(put_pin(&c, &dir, "1234", "")).0, 429);
        PIN_FAIL.lock().unwrap().clear();
        let (code, v) = status(put_pin(&c, &dir, "1234", ""));
        // 다섯 번 틀린 뒤 — 잠금이 없어도 연락처(_contacts_pin)는 429, PUT 은 잠금이 없으면 보지 않는다
        PIN_FAIL.lock().unwrap().extend([account::epoch(); 5]);
        assert_eq!(status(check_pin(&c, "").unwrap_err()).0, 429);
        assert_eq!(status(put_pin(&c, &dir, "", "")).0, 200);
        PIN_FAIL.lock().unwrap().clear();
        assert_eq!((code, &v["locked"]), (200, &json!(false)));
        // 글 아닌 · ASCII 아닌 잠금 값은 넘긴다(파이썬 판 compare_digest TypeError)
        for raw in ["5", "\"가나\"", "[1]"] {
            c.execute(
                "UPDATE setting SET value=?1 WHERE key='contacts_pin'",
                [raw],
            )
            .unwrap();
            assert!(!put_clear(&c).unwrap(), "{raw}");
        }
        for raw in ["0", "\"\"", "null", "x"] {
            c.execute(
                "UPDATE setting SET value=?1 WHERE key='contacts_pin'",
                [raw],
            )
            .unwrap();
            assert!(put_clear(&c).unwrap(), "{raw}");
        }
    }

    #[test]
    fn csv_like_python_dictreader() {
        let dir = std::env::temp_dir().join(format!("gn-contacts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("contacts.csv");
        std::fs::write(
            &f,
            "\u{feff}지역ID,시군,담당1,담당1_연락처,담당1_연락처_정규화,담당2,담당2_연락처,연락처확인,담당1\r\n\
             C-1,창원시,가짜하나,010-0000-0001,01000000001,가짜둘,010-0000-0002,12-01 확인,덮음\r\n\r\n\
             C-2,창원시,,,,,010-0000-0003\nC-3,창원시,가짜셋\rJ-1,진주시,가짜넷,010-0000-0004,,,,,,,넘침,더\n\
             ,창원시,빈아이디,010-0000-0009\nC-1,창원시,가짜다시,010-0000-0005\n",
        )
        .unwrap();
        let rows = csv_rows(&f).unwrap();
        type Got<'a> = Vec<(&'a str, Vec<(&'a str, Option<&'a str>)>)>;
        let got: Got = rows
            .iter()
            .map(|(k, r)| {
                (
                    k.as_str(),
                    r.iter().map(|(a, b)| (a.as_str(), b.as_deref())).collect(),
                )
            })
            .collect();
        // 파이썬 3.13 csv.DictReader(utf-8-sig, newline="") 로 잰 값
        let n = None;
        let e = Some("");
        let want = vec![
            (
                "C-1",
                vec![
                    ("지역ID", Some("C-1")),
                    ("시군", Some("창원시")),
                    ("담당1", n),
                    ("담당1_연락처", Some("010-0000-0005")),
                    ("담당1_연락처_정규화", n),
                    ("담당2", n),
                    ("담당2_연락처", n),
                    ("연락처확인", n),
                ],
            ),
            (
                "C-2",
                vec![
                    ("지역ID", Some("C-2")),
                    ("시군", Some("창원시")),
                    ("담당1", n),
                    ("담당1_연락처", e),
                    ("담당1_연락처_정규화", e),
                    ("담당2", e),
                    ("담당2_연락처", Some("010-0000-0003")),
                    ("연락처확인", n),
                ],
            ),
            (
                "C-3",
                vec![
                    ("지역ID", Some("C-3")),
                    ("시군", Some("창원시")),
                    ("담당1", n),
                    ("담당1_연락처", n),
                    ("담당1_연락처_정규화", n),
                    ("담당2", n),
                    ("담당2_연락처", n),
                    ("연락처확인", n),
                ],
            ),
            (
                "J-1",
                vec![
                    ("지역ID", Some("J-1")),
                    ("시군", Some("진주시")),
                    ("담당1", e),
                    ("담당1_연락처", Some("010-0000-0004")),
                    ("담당1_연락처_정규화", e),
                    ("담당2", e),
                    ("담당2_연락처", e),
                    ("연락처확인", e),
                ],
            ),
        ];
        assert_eq!(got, want);
        for bad in ["a,\"b\"\n", "\na,b\n", "a\0,b\n"] {
            std::fs::write(&f, bad).unwrap();
            assert!(csv_rows(&f).is_none(), "{bad:?}");
        }
        std::fs::write(&f, [0xff, 0xfe]).unwrap();
        assert!(csv_rows(&f).is_none());
        std::fs::write(&f, "").unwrap();
        assert_eq!(csv_rows(&f).unwrap().len(), 0);
        std::fs::remove_file(&f).unwrap();
        assert_eq!(csv_rows(&f).unwrap().len(), 0);
        std::fs::create_dir(&f).unwrap();
        assert!(csv_rows(&f).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
