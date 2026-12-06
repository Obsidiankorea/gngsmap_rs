//! 계정 · 접속 쓰기 — 파이썬 판 app/auth.py 의 hash_pw · check_pw · add · signup · reject · first_admin ·
//! update · change_pw · login · logout · users · any_user · who 를 그대로 옮긴 것. **쓰기 스위치(GN_WRITE)가
//! 켜졌을 때만** `write.rs` 가 부른다.
//!
//! 파이썬 판 프로세스 기억(_FAIL 잘못 넣은 횟수 · _SETUP 잠금)은 `Memory` 에 같은 모양으로 둔다 — 두 프로그램이
//! 같은 DB 를 쓰면 서로의 기억을 모른다(PORTING.md '갈아타기 조건').

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use chrono::{Duration, Local};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, types::ValueRef};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::{
    pyjson::{PyVal, head, strip},
    pyval::cell,
    scrypt::scrypt,
};

pub const ROLES: [(&str, &str); 3] = [
    ("admin", "도 관리자"),
    ("do", "도 사용자"),
    ("sigun", "시군 사용자"),
];
pub const SIGUNS: [&str; 18] = [
    "창원", "진주", "통영", "사천", "김해", "밀양", "거제", "양산", "의령", "함안", "창녕", "고성",
    "남해", "하동", "산청", "함양", "거창", "합천",
];
pub const DAYS: i64 = 14;
const NOPW: &str = "!";
const PENDING_MAX: i64 = 30;
const COLS: &str =
    "id, login, name, role, sigun, active, pending, must_change, created, last_login";

/// 파이썬 판 함수가 내는 예외 — 처리기가 상태 코드로 바꾼다.
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// ValueError
    Value(String),
    /// PermissionError
    Permission(String),
    /// LookupError
    Lookup(String),
    /// 파이썬 판이 500 을 낼 자리(모르는 역할 · 이상한 칸)
    Internal,
}

impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        tracing::warn!(error = %e, "계정 DB 오류");
        Self::Internal
    }
}

fn value(msg: &str) -> Fail {
    Fail::Value(msg.to_owned())
}

/// 파이썬 판 프로세스 기억 — `_FAIL`(아이디 → 실패 시각) · `_SETUP`.
#[derive(Default)]
pub struct Memory {
    fails: Mutex<HashMap<String, Vec<f64>>>,
    setup: Mutex<()>,
}

pub fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

pub fn now_s() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn later(days: i64) -> String {
    (Local::now() + Duration::days(days))
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

pub fn token_hash(tok: &str) -> String {
    Sha256::digest(tok.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn random<const N: usize>() -> Result<[u8; N], Fail> {
    let mut buf = [0u8; N];
    getrandom::getrandom(&mut buf).map_err(|e| {
        tracing::error!(error = %e, "난수를 얻지 못했다");
        Fail::Internal
    })?;
    Ok(buf)
}

/// `secrets.token_urlsafe(32)`
fn new_token() -> Result<String, Fail> {
    Ok(URL_SAFE_NO_PAD.encode(random::<32>()?))
}

// ── 비밀번호 ──────────────────────────────────────────────

fn derive(pw: &str, salt: &[u8]) -> Vec<u8> {
    scrypt(pw.as_bytes(), salt, 1 << 14, 8, 1, 32)
}

/// `scrypt$<salt b64>$<hash b64>`(표준 base64, 채움 있음).
pub fn hash_pw(pw: &str) -> Result<String, Fail> {
    let salt = random::<16>()?;
    Ok(format!(
        "scrypt${}${}",
        STANDARD.encode(salt),
        STANDARD.encode(derive(pw, &salt))
    ))
}

/// 파이썬 판 check_pw. 저장 값의 base64 가 표준 모양이 아니면(파이썬 판은 엉뚱한 글자를 버리고 읽을 수 있다)
/// 거짓 — hash_pw 가 만든 값만 있는 DB 에서는 같다.
pub fn check_pw(pw: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    let [kind, s, h] = parts[..] else {
        return false;
    };
    let (Ok(salt), Ok(want)) = (STANDARD.decode(s), STANDARD.decode(h)) else {
        return false;
    };
    let got = derive(pw, &salt);
    // hmac.compare_digest — 길이가 다르면 거짓, 같으면 끝까지 견준다
    let same =
        got.len() == want.len() && got.iter().zip(&want).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
    kind == "scrypt" && same
}

fn pw_ok(pw: &str) -> Option<&'static str> {
    (pw.chars().count() < 8).then_some("비밀번호는 8자 이상")
}

// ── 계정 ──────────────────────────────────────────────────

/// 계정 한 줄 — 파이썬 판 `_row(r)` 의 dict 와 판단에 쓰는 칸.
#[derive(Debug, Clone)]
pub struct Acct {
    pub id: i64,
    pub login: String,
    pub name: String,
    pub role: String,
    pub sigun: Option<String>,
    pub must_change: bool,
    pub row: Map<String, Value>,
}

fn int(r: &Row<'_>, i: usize) -> rusqlite::Result<Option<i64>> {
    Ok(match r.get_ref(i)? {
        ValueRef::Integer(v) => Some(v),
        _ => None,
    })
}

fn text(r: &Row<'_>, i: usize) -> rusqlite::Result<Option<String>> {
    Ok(match r.get_ref(i)? {
        ValueRef::Text(t) => std::str::from_utf8(t).ok().map(str::to_owned),
        _ => None,
    })
}

/// `COLS` 차례로 읽은 줄 → 계정. 파이썬 판이 500 을 내거나 다른 모양을 낼 칸(모르는 역할 · 글 아닌 이름 등)이면 None.
pub fn acct(r: &Row<'_>) -> rusqlite::Result<Option<Acct>> {
    let (Some(id), Some(login), Some(name), Some(role)) =
        (int(r, 0)?, text(r, 1)?, text(r, 2)?, text(r, 3)?)
    else {
        return Ok(None);
    };
    let Some(role_name) = ROLES.iter().find(|(k, _)| *k == role).map(|(_, n)| *n) else {
        return Ok(None);
    };
    let sigun = match r.get_ref(4)? {
        ValueRef::Null => None,
        ValueRef::Text(t) => match std::str::from_utf8(t) {
            Ok(s) => Some(s.to_owned()),
            Err(_) => return Ok(None),
        },
        _ => return Ok(None),
    };
    let flag = |i| -> rusqlite::Result<Option<bool>> { Ok(int(r, i)?.map(|v| v != 0)) };
    let (Some(active), Some(pending), Some(must_change)) = (flag(5)?, flag(6)?, flag(7)?) else {
        return Ok(None);
    };
    let (Some(created), Some(last_login)) = (cell(r.get_ref(8)?), cell(r.get_ref(9)?)) else {
        return Ok(None);
    };
    if !matches!(created, Value::Null | Value::String(_))
        || !matches!(last_login, Value::Null | Value::String(_))
    {
        return Ok(None);
    }
    let mut row = Map::new();
    row.insert("id".into(), id.into());
    row.insert("login".into(), login.clone().into());
    row.insert("name".into(), name.clone().into());
    row.insert("role".into(), role.clone().into());
    row.insert("role_name".into(), role_name.into());
    row.insert("sigun".into(), sigun.clone().into());
    row.insert("active".into(), active.into());
    row.insert("pending".into(), pending.into());
    row.insert("must_change".into(), must_change.into());
    row.insert("created".into(), created);
    row.insert("last_login".into(), last_login);
    Ok(Some(Acct {
        id,
        login,
        name,
        role,
        sigun,
        must_change,
        row,
    }))
}

fn one(con: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Option<Acct>, Fail> {
    match con.query_row(sql, p, acct).optional()? {
        None => Ok(None),
        Some(None) => Err(Fail::Internal),
        Some(Some(a)) => Ok(Some(a)),
    }
}

/// `_check(role, sigun)` — role 은 글이면 Some, 글이 아닌 (해시되는) 값이면 None.
fn check_role(role: Option<&str>, sigun: &PyVal) -> Option<&'static str> {
    if !role.is_some_and(|r| ROLES.iter().any(|(k, _)| *k == r)) {
        return Some("역할은 admin · do · sigun 중 하나");
    }
    let in_siguns = sigun.as_str().is_some_and(|s| SIGUNS.contains(&s));
    (role == Some("sigun") && !in_siguns).then_some("시군 사용자는 시군(창원 … 합천)을 골라야 한다")
}

pub fn users(con: &Connection) -> Result<Vec<Acct>, Fail> {
    let got = con
        .prepare(&format!(
            "SELECT {COLS} FROM app_user WHERE pw<>'{NOPW}' ORDER BY pending DESC, role, sigun, login"
        ))?
        .query_map([], acct)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    got.into_iter().map(|a| a.ok_or(Fail::Internal)).collect()
}

fn listed(con: &Connection, pick: impl Fn(&Acct) -> bool) -> Result<Acct, Fail> {
    // 파이썬 판 `next(u for u in users() if …)` — 없으면 StopIteration(500)
    users(con)?.into_iter().find(pick).ok_or(Fail::Internal)
}

pub fn add(
    con: &mut Connection,
    login: &str,
    pw: &str,
    role: &str,
    name: &str,
    sigun: &PyVal,
) -> Result<Acct, Fail> {
    let login = strip(login);
    let sigun = if role == "sigun" { sigun } else { &PyVal::Null };
    let why = (if !login.is_empty() && login.chars().count() <= 40 {
        None
    } else {
        Some("아이디를 넣는다(40자 이하)")
    })
    .or_else(|| check_role(Some(role), sigun))
    .or_else(|| pw_ok(pw));
    if let Some(why) = why {
        return Err(value(why));
    }
    let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx
        .query_row("SELECT 1 FROM app_user WHERE login=?1", [login], |_| Ok(()))
        .optional()?
        .is_some()
    {
        return Err(value("이미 있는 아이디"));
    }
    tx.execute(
        "INSERT INTO app_user (login, name, role, sigun, pw, created) VALUES (?1,?2,?3,?4,?5,?6)",
        rusqlite::params![
            login,
            head(strip(name), 40),
            role,
            sigun.as_str(),
            hash_pw(pw)?,
            now_s()
        ],
    )?;
    tx.commit()?;
    listed(con, |u| u.login == login)
}

pub fn signup(
    con: &mut Connection,
    login: &str,
    pw: &str,
    name: &str,
    role: &str,
    sigun: &PyVal,
) -> Result<Acct, Fail> {
    if !matches!(role, "do" | "sigun") {
        return Err(value("소속은 도 또는 시군"));
    }
    if strip(name).is_empty() {
        return Err(value("이름 · 부서를 넣어 주세요"));
    }
    let waiting: i64 = con.query_row("SELECT COUNT(*) FROM app_user WHERE pending=1", [], |r| {
        r.get(0)
    })?;
    if waiting >= PENDING_MAX {
        return Err(Fail::Permission(
            "승인을 기다리는 신청이 많다 — 관리자에게 직접 연락해 주세요".into(),
        ));
    }
    // 파이썬 판처럼 두 번에 나눠 쓴다(add 다음 승인 대기 표시) — 그 사이 아주 잠깐 켜진 계정이다(PORTING.md 보안 메모)
    let mut u = add(con, login, pw, role, name, sigun)?;
    con.execute(
        "UPDATE app_user SET active=0, pending=1 WHERE id=?1",
        [u.id],
    )?;
    u.row.insert("active".into(), false.into());
    u.row.insert("pending".into(), true.into());
    Ok(u)
}

pub fn reject(con: &Connection, uid: i64) -> Result<(), Fail> {
    if con.execute("DELETE FROM app_user WHERE id=?1 AND pending=1", [uid])? == 0 {
        return Err(Fail::Lookup("승인을 기다리는 신청이 아니다".into()));
    }
    Ok(())
}

pub fn first_admin(
    mem: &Memory,
    con: &mut Connection,
    login: &str,
    pw: &str,
    name: &str,
) -> Result<Acct, Fail> {
    let _held = mem
        .setup
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let any = con
        .query_row(
            &format!("SELECT 1 FROM app_user WHERE pw<>'{NOPW}' AND pending=0 LIMIT 1"),
            [],
            |_| Ok(()),
        )
        .optional()?;
    if any.is_some() {
        return Err(Fail::Permission(
            "이미 계정이 있다 — 관리자에게 계정을 받는다".into(),
        ));
    }
    add(
        con,
        login,
        pw,
        "admin",
        if name.is_empty() { "관리자" } else { name },
        &PyVal::Null,
    )
}

/// `update(uid, role=, sigun=, name=, active=, pw=, temp=)` — None 은 '안 줌'(파이썬 판 기본값 None).
pub struct Change {
    pub role: Option<PyVal>,
    pub sigun: Option<PyVal>,
    pub name: Option<String>,
    pub active: Option<bool>,
    pub pw: Option<String>,
    pub temp: bool,
}

pub fn update(con: &mut Connection, uid: i64, c: &Change) -> Result<Acct, Fail> {
    let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(r) = one(
        &tx,
        &format!("SELECT {COLS} FROM app_user WHERE id=?1"),
        [uid],
    )?
    else {
        return Err(Fail::Lookup("없는 계정".into()));
    };
    let raw_active: i64 = tx.query_row("SELECT active FROM app_user WHERE id=?1", [uid], |x| {
        x.get(0)
    })?;
    // nr = role or r["role"]
    let nr: PyVal = match &c.role {
        Some(v) if v.truthy() => v.clone(),
        _ => PyVal::Str(r.role.clone()),
    };
    let nr_str = nr.as_str();
    // ns = (sigun if sigun is not None else r["sigun"]) if nr == "sigun" else None
    let ns: PyVal = if nr_str == Some("sigun") {
        match &c.sigun {
            Some(v) => v.clone(),
            None => r.sigun.clone().map_or(PyVal::Null, PyVal::Str),
        }
    } else {
        PyVal::Null
    };
    let why = check_role(nr_str, &ns).or_else(|| c.pw.as_deref().and_then(pw_ok));
    if let Some(why) = why {
        return Err(value(why));
    }
    let na: i64 = c.active.map_or(raw_active, i64::from);
    let pending = r.row.get("pending") == Some(&Value::Bool(true));
    if na != 0 && pending {
        tx.execute("UPDATE app_user SET pending=0 WHERE id=?1", [uid])?;
    }
    if r.role == "admin" && (nr_str != Some("admin") || na == 0) {
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM app_user WHERE role='admin' AND active=1 AND id<>?1",
            [uid],
            |x| x.get(0),
        )?;
        if n == 0 {
            return Err(value("마지막 관리자는 내리거나 멈출 수 없다"));
        }
    }
    let (Some(nr_s), ns_s) = (nr_str, ns.as_str()) else {
        return Err(Fail::Internal);
    };
    let name = c.name.as_deref().unwrap_or(&r.name);
    tx.execute(
        "UPDATE app_user SET role=?1, sigun=?2, name=?3, active=?4 WHERE id=?5",
        rusqlite::params![nr_s, ns_s, head(strip(name), 40), na, uid],
    )?;
    if let Some(pw) = &c.pw {
        tx.execute(
            "UPDATE app_user SET pw=?1, must_change=?2 WHERE id=?3",
            rusqlite::params![hash_pw(pw)?, i64::from(c.temp), uid],
        )?;
    }
    if c.pw.is_some() || na == 0 || nr_s != r.role || ns_s != r.sigun.as_deref() {
        tx.execute("DELETE FROM app_session WHERE user_id=?1", [uid])?; // 권한 · 비밀번호가 바뀌면 다시 로그인
    }
    tx.commit()?;
    listed(con, |u| u.id == uid)
}

pub fn change_pw(con: &mut Connection, uid: i64, old: &str, new: &str) -> Result<Acct, Fail> {
    let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stored: Option<Option<String>> = tx
        .query_row(
            "SELECT pw FROM app_user WHERE id=?1 AND active=1",
            [uid],
            |r| text(r, 0),
        )
        .optional()?;
    let ok = match stored {
        None => false,
        Some(None) => return Err(Fail::Internal),
        Some(Some(s)) => check_pw(old, &s),
    };
    if !ok {
        return Err(value("지금 비밀번호가 맞지 않다"));
    }
    if let Some(why) = pw_ok(new).or((new == old).then_some("지금과 다른 비밀번호로")) {
        return Err(value(why));
    }
    tx.execute(
        "UPDATE app_user SET pw=?1, must_change=0 WHERE id=?2",
        rusqlite::params![hash_pw(new)?, uid],
    )?;
    tx.commit()?;
    listed(con, |u| u.id == uid)
}

// ── 접속 ──────────────────────────────────────────────────

/// 파이썬 `s.lower()` 대신 — 잘못 넣은 횟수의 열쇠로만 쓴다.
fn fail_key(login: &str) -> String {
    strip(login).to_lowercase()
}

/// 맞으면 (쿠키 값, 사용자). 사용자 dict 는 파이썬 판처럼 **로그인 시각을 적기 전** 줄이다.
pub fn login(
    mem: &Memory,
    con: &mut Connection,
    login: &str,
    pw: &str,
    ip: &str,
) -> Result<(String, Acct), Fail> {
    let key = fail_key(login);
    let now = epoch();
    {
        let mut fails = mem
            .fails
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let kept: Vec<f64> = fails
            .get(&key)
            .map(|v| v.iter().copied().filter(|t| now - t < 900.0).collect())
            .unwrap_or_default();
        let n = kept.len();
        fails.insert(key.clone(), kept);
        if n >= 10 {
            return Err(Fail::Permission(
                "잘못 넣은 횟수가 많다 — 15분 뒤에 다시".into(),
            ));
        }
    }
    let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found: Option<(Option<Acct>, Option<String>, Option<i64>)> = tx
        .query_row(
            &format!("SELECT {COLS}, pw, active FROM app_user WHERE login=?1"),
            [strip(login)],
            |r| Ok((acct(r)?, text(r, 10)?, int(r, 11)?)),
        )
        .optional()?;
    let mut ok = false;
    let mut user = None;
    if let Some((a, stored, active)) = found {
        let Some(stored) = stored else {
            return Err(Fail::Internal);
        };
        ok = check_pw(pw, &stored);
        if ok && active == Some(0) {
            if a.as_ref()
                .is_some_and(|a| a.row.get("pending") == Some(&Value::Bool(true)))
            {
                return Err(Fail::Permission(
                    "관리자 승인을 기다리는 중입니다 — 승인되면 로그인됩니다".into(),
                ));
            }
            ok = false;
        }
        user = a;
    }
    if !ok {
        mem.fails
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(key)
            .or_default()
            .push(now);
        return Err(value("아이디 또는 비밀번호가 맞지 않다"));
    }
    // 파이썬 판은 커밋 뒤 _row(r) 에서 모르는 역할이면 500 — 그 경우는 acct 가 None
    let tok = new_token()?;
    let uid: i64 = tx.query_row(
        "SELECT id FROM app_user WHERE login=?1",
        [strip(login)],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO app_session VALUES (?1,?2,?3,?4,?5)",
        rusqlite::params![token_hash(&tok), uid, now_s(), later(DAYS), head(ip, 64)],
    )?;
    tx.execute(
        "UPDATE app_user SET last_login=?1 WHERE id=?2",
        rusqlite::params![now_s(), uid],
    )?;
    tx.execute("DELETE FROM app_session WHERE expires < ?1", [now_s()])?;
    tx.commit()?;
    mem.fails
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&key);
    Ok((tok, user.ok_or(Fail::Internal)?))
}

pub fn logout(con: &Connection, tok: &str) -> Result<(), Fail> {
    con.execute(
        "DELETE FROM app_session WHERE token_hash=?1",
        [token_hash(tok)],
    )?;
    Ok(())
}

/// 계정이 하나라도 있나(켜진 · 비밀번호 있는). 파이썬 판은 10초 기억한다 — Rust 는 매번 본다.
pub fn any_user(con: &Connection) -> rusqlite::Result<bool> {
    Ok(con
        .query_row(
            &format!("SELECT 1 FROM app_user WHERE active=1 AND pw<>'{NOPW}' LIMIT 1"),
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// 쿠키의 사용자 — 켜진 계정 · 기한 남음. 하루에 한 번 기한을 늘린다(파이썬 판 who, 60초 기억은 없다).
/// `Err(())` 는 파이썬 판이 500 을 내거나 다른 모양을 낼 줄(모르는 역할 · 글 아닌 기한) — 부르는 쪽이 넘긴다.
pub fn who(con: &Connection, tok: &str) -> rusqlite::Result<Result<Option<Acct>, ()>> {
    if tok.is_empty() {
        return Ok(Ok(None));
    }
    let h = token_hash(tok);
    let got = con
        .query_row(
            "SELECT u.id, u.login, u.name, u.role, u.sigun, u.active, u.pending, u.must_change, u.created, \
             u.last_login, s.expires FROM app_session s JOIN app_user u ON u.id=s.user_id \
             WHERE s.token_hash=?1 AND u.active=1",
            [&h],
            |r| Ok((acct(r)?, text(r, 10)?)),
        )
        .optional()?;
    let Some((a, expires)) = got else {
        return Ok(Ok(None));
    };
    let Some(expires) = expires else {
        return Ok(Err(()));
    };
    if expires < now_s() {
        return Ok(Ok(None));
    }
    let Some(a) = a else {
        return Ok(Err(()));
    };
    if expires < later(DAYS - 1) {
        con.execute(
            "UPDATE app_session SET expires=?1 WHERE token_hash=?2",
            rusqlite::params![later(DAYS), h],
        )?;
    }
    Ok(Ok(Some(a)))
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{Change, Fail, Memory, PyVal, add, check_pw, hash_pw, login, update, users, who};

    /// 파이썬 판 db.SCHEMA 의 계정 · 접속 표(+ 뒤에 붙인 칸)
    pub fn db() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE app_user (
               id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
               role TEXT NOT NULL CHECK (role IN ('admin','do','sigun')), sigun TEXT,
               pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1, created TEXT, last_login TEXT,
               pending INTEGER NOT NULL DEFAULT 0, must_change INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE app_session (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT);",
        )
        .unwrap();
        con
    }

    #[test]
    fn python_hash_checks() {
        // python: auth.hash_pw('password1') — 파이썬 판이 만든 해시를 Rust 가 읽는다
        let py = "scrypt$W2OIfZ22JauN7dG9q7UvJw==$IjuqzFmMOqUlO9Rk1w8VwV21fn3vYHXqyo7i1JXai4c=";
        assert!(check_pw("password1", py));
        assert!(!check_pw("password2", py));
        let mine = hash_pw("비밀번호 길게").unwrap();
        assert!(mine.starts_with("scrypt$") && mine.matches('$').count() == 2);
        assert!(check_pw("비밀번호 길게", &mine));
        for odd in [
            "!",
            "",
            "scrypt$$",
            "md5$C/yv81y0nH9iLX/sumqMmA==$XLpNcHEOT/KQ/D9ix/+MSBY8uyBLtNPhq+Nbn6UKSTs=",
            "a$b$c$d",
        ] {
            assert!(!check_pw("password1", odd), "{odd}");
        }
    }

    #[test]
    fn login_lockout_and_last_admin() {
        let mut con = db();
        let mem = Memory::default();
        let adm = add(
            &mut con,
            " boss ",
            "password1",
            "admin",
            " 관리 ",
            &PyVal::Null,
        )
        .unwrap();
        assert_eq!((adm.login.as_str(), adm.name.as_str()), ("boss", "관리"));
        assert_eq!(
            add(&mut con, "boss", "password1", "do", "", &PyVal::Null).unwrap_err(),
            Fail::Value("이미 있는 아이디".into())
        );
        for _ in 0..10 {
            assert!(matches!(
                login(&mem, &mut con, "BOSS", "wrong", "").unwrap_err(),
                Fail::Value(_)
            ));
        }
        // 대소문자 · 공백이 달라도 같은 열쇠 — 맞는 비밀번호여도 막힌다
        assert!(matches!(
            login(&mem, &mut con, " Boss", "password1", "").unwrap_err(),
            Fail::Permission(_)
        ));
        let mem = Memory::default();
        let (tok, u) = login(&mem, &mut con, "boss", "password1", "10.0.0.1").unwrap();
        assert_eq!(
            u.row["last_login"],
            serde_json::Value::Null,
            "로그인 시각을 적기 전 줄"
        );
        assert_eq!(who(&con, &tok).unwrap().unwrap().unwrap().login, "boss");
        let demote = Change {
            role: Some(PyVal::Str("do".into())),
            sigun: None,
            name: None,
            active: None,
            pw: None,
            temp: false,
        };
        assert_eq!(
            update(&mut con, adm.id, &demote).unwrap_err(),
            Fail::Value("마지막 관리자는 내리거나 멈출 수 없다".into())
        );
        assert_eq!(users(&con).unwrap()[0].role, "admin", "되돌렸다");
        assert!(who(&con, &tok).unwrap().unwrap().is_some());
    }
}
