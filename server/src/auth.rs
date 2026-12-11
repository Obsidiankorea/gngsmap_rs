//! 로그인 확인 — 파이썬 판 app/auth.py 의 `decide` 중 '쿠키로 들어온 사람' 부분만.
//!
//! Rust 는 **통과가 확실할 때만** 직접 답한다. 401 · 403 · 기계 열쇠 · 이 컴퓨터 · 계정 없는 서버처럼
//! 나머지 판단은 요청을 파이썬 판으로 넘겨 거기서 하게 한다.
//! 접속 기한 늘리기(쓰기)는 하지 않는다 — 넘어가는 다른 요청에서 파이썬 판이 늘린다.
//!
//! 알고 두는 차이(파이썬 판 프로세스 안 기억):
//! - `any_user` 는 10초 기억한다 — 첫 계정을 **다른 프로세스**(CLI)로 만든 뒤 10초 안에는 파이썬 판이
//!   아직 '계정 없음(누구나 통과, 사용자 None)'으로 볼 수 있다. Rust 는 그 사이에도 쿠키 사용자로 답한다.
//! - `who` 는 60초 기억한다 — 그동안 멈춘 · 지운 접속은 파이썬 판이 아직 통과시킬 수 있다(Rust 는 넘긴다 — 같은 답).
//! - 기한 끝 바로 그 초에는 두 판의 시계 읽는 때가 조금 다르다.

use axum::http::{HeaderMap, Method, header};
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};

pub(crate) const COOKIE: &str = "gn_sess";

/// 파이썬 판 auth.OPEN — 여기 든 경로는 쿠키를 보지 않고 (0, None) 이다(사용자 없음).
pub(crate) const OPEN: [&str; 10] = [
    "/login.html",
    "/css/pages.css",
    "/api/auth/login",
    "/api/auth/me",
    "/api/auth/setup",
    "/api/auth/signup",
    "/api/status",
    "/favicon.ico",
    "/r/",
    "/t/",
];
/// 파이썬 판 auth.ADMIN_ONLY — 관리자가 아니면 쓰기는 막고, 읽기는 `ADMIN_READ` 만 막는다.
pub(crate) const ADMIN_ONLY: [&str; 12] = [
    "/api/settings",
    "/api/keys",
    "/api/update",
    "/api/server-update",
    "/api/origin",
    "/api/storage",
    "/api/ai/wiki",
    "/api/ai/task",
    "/api/ai/llm",
    "/api/districts/geo",
    "/api/auth/users",
    "/admin.html",
];
pub(crate) const ADMIN_READ: [&str; 3] = ["/api/keys", "/api/auth/users", "/admin.html"];
/// 파이썬 판 auth.LOOP_NAMES
pub(crate) const LOOP_NAMES: [&str; 3] = ["localhost", "127.0.0.1", "::1"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Admin,
    Do,
    Sigun,
}

impl Role {
    /// 파이썬 판 ROLES 에 없는 역할이면 None — 그 판 `_row` 가 KeyError(500)를 낸다.
    fn parse(s: &str) -> Option<Self> {
        match s {
            "admin" => Some(Self::Admin),
            "do" => Some(Self::Do),
            "sigun" => Some(Self::Sigun),
            _ => None,
        }
    }
}

/// 로그인한 사람 — 파이썬 판 `request.state.user`(auth._row) 중 옮긴 경로가 쓰는 칸.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub login: String,
    pub role: Role,
    pub sigun: Option<String>,
}

/// 쿠키 머리에서 접속 값 — 같은 이름이 여럿이면 마지막 것(starlette cookie_parser).
/// Cookie 머리가 둘 이상이면 None — starlette 는 **첫 머리만** 읽는데, 넘길 때는 모두 간다.
fn token(headers: &HeaderMap) -> Option<&str> {
    let mut all = headers.get_all(header::COOKIE).iter();
    let (Some(one), None) = (all.next(), all.next()) else {
        return None;
    };
    one.to_str()
        .ok()?
        .split(';')
        .filter_map(|kv| kv.split_once('='))
        .filter(|(k, _)| k.trim() == COOKIE)
        .map(|(_, v)| v.trim())
        .next_back()
        .filter(|v| !v.is_empty())
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 켜진 계정의 기한 남은 접속 · 임시 비밀번호 아님 · 아는 역할 — 아니면 None.
fn session(con: &Connection, tok: &str) -> rusqlite::Result<Option<User>> {
    let got = con
        .query_row(
            "SELECT u.id, u.login, u.role, u.sigun FROM app_session s JOIN app_user u ON u.id=s.user_id \
             WHERE s.token_hash=?1 AND u.active=1 AND u.must_change=0 \
             AND s.expires >= datetime('now','localtime')",
            [hash(tok)],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    Ok(got.and_then(|(id, login, role, sigun)| {
        Some(User {
            id,
            login,
            role: Role::parse(&role)?,
            sigun,
        })
    }))
}

/// 기계 열쇠 — Rust 의 `GN_API_KEY`(환경변수, 앞뒤 빈칸 뗌). 비었거나 없으면 None(기계 열쇠로는 아무도 통과하지 않는다).
/// 값은 로그 · 오류 글에 내지 않는다.
pub(crate) fn machine_key() -> Option<String> {
    std::env::var("GN_API_KEY")
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
}

/// 손님의 `X-GN-Key`(첫 것 — starlette 처럼)가 `mine` 과 맞나. `mine` 이 None 이면 늘 false.
pub(crate) fn key_ok(headers: &HeaderMap, mine: Option<&str>) -> bool {
    match (headers.get("x-gn-key"), mine) {
        (Some(k), Some(m)) => same(k.as_bytes(), m.as_bytes()),
        _ => false,
    }
}

/// 일정 시간 견주기(`hmac.compare_digest` 처럼 — 길이는 드러난다)
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// 켜진 계정의 기한 남은 접속이고 임시 비밀번호가 아니면 true — 읽기(GET) 중 관리자 전용이 아니고
/// 답이 사용자에 따라 달라지지 않는 경로에만 쓴다(사용자가 필요하면 `user`).
pub fn may_read(con: &Connection, headers: &HeaderMap) -> rusqlite::Result<bool> {
    // 파이썬 판 없이(GN_NO_PYTHON) — 문(nopy::gate)이 이미 통과시킨 이 컴퓨터 · 기계 열쇠 · 계정 없는 서버
    if crate::nopy::passed(headers).is_some() {
        return Ok(true);
    }
    match token(headers) {
        Some(tok) => Ok(session(con, tok)?.is_some()),
        None => Ok(false),
    }
}

/// 파이썬 판 `_hostname` — 'localhost:8000' · '[::1]:8000' · 'http://127.0.0.1:8000' → 이름만(소문자).
pub(crate) fn hostname(h: &str) -> String {
    let h = h.to_lowercase();
    let h = h.split_once("://").map_or(h.as_str(), |(_, r)| r);
    let h = h.split('/').next().unwrap_or("");
    if let Some(rest) = h.strip_prefix('[')
        && let Some(end) = rest.find(']')
    {
        return rest[..end].to_owned();
    }
    if h.matches(':').count() == 1 {
        return h.rsplit_once(':').map_or(h, |(n, _)| n).to_owned();
    }
    h.to_owned()
}

pub(crate) fn starts_any(path: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| path.starts_with(p))
}

/// 파이썬 판 `decide(path, method, …)` 가 **(0, 이 쿠키의 사용자)** 를 줄 것이 확실할 때만 그 사용자.
///
/// 확실하지 않으면 None(→ 파이썬 판): GET 이 아닌 것 · OPEN 경로(사용자 None) · 기계 열쇠 머리(맞으면 MACHINE) ·
/// loopback Host(이 컴퓨터면 LOCAL 관리자) · 쿠키 없음 · 401 · 임시 비밀번호 403 · 관리자 전용 403.
pub fn user(
    con: &Connection,
    headers: &HeaderMap,
    method: &Method,
    path: &str,
) -> rusqlite::Result<Option<User>> {
    if *method != Method::GET {
        return Ok(None);
    }
    // 파이썬 판 없이(GN_NO_PYTHON) — 문(nopy::gate)이 통과시킨 이 컴퓨터(LOCAL 관리자) · 기계 열쇠(MACHINE, 도)
    if let Some(p) = crate::nopy::passed(headers) {
        return Ok(p.user());
    }
    let open = OPEN
        .iter()
        .any(|p| path == *p || (p.ends_with('/') && path.starts_with(p)));
    if open || headers.contains_key("x-gn-key") {
        return Ok(None);
    }
    let loop_host = headers.get_all(header::HOST).iter().any(|h| {
        h.to_str()
            .map_or(true, |s| LOOP_NAMES.contains(&hostname(s).as_str()))
    });
    if loop_host {
        return Ok(None);
    }
    let Some(tok) = token(headers) else {
        return Ok(None);
    };
    let Some(u) = session(con, tok)? else {
        return Ok(None);
    };
    // 관리자 전용 — GET 은 계정 · 키 · 관리 화면만 막는다(설정 읽기는 화면이 늘 부른다)
    if u.role != Role::Admin && starts_any(path, &ADMIN_ONLY) && starts_any(path, &ADMIN_READ) {
        return Ok(None);
    }
    Ok(Some(u))
}

#[cfg(test)]
pub mod tests {
    use axum::http::{HeaderMap, HeaderValue, Method, header};
    use rusqlite::Connection;

    use super::{Role, User, hash, hostname, key_ok, may_read, same, user};

    /// 파이썬 판 db.SCHEMA 의 계정 · 접속 표(+ must_change · pending)와 계정 몇 개. 쿠키 값 = 아이디.
    pub fn accounts() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch(
            "CREATE TABLE app_user (
               id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
               role TEXT NOT NULL, sigun TEXT, pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1,
               created TEXT, last_login TEXT, pending INTEGER NOT NULL DEFAULT 0, must_change INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE app_session (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT);
             INSERT INTO app_user (id, login, role, sigun, pw) VALUES
               (1, 'adm', 'admin', NULL, 'x'), (2, 'dou', 'do', NULL, 'x'), (3, 'sg', 'sigun', '창원', 'x');
             INSERT INTO app_user (id, login, role, pw, must_change) VALUES (4, 'tmp', 'do', 'x', 1);
             INSERT INTO app_user (id, login, role, pw, active) VALUES (5, 'off', 'do', 'x', 0);
             INSERT INTO app_user (id, login, role, pw) VALUES (6, 'old', 'do', 'x'), (7, 'odd', 'guest', 'x');",
        )
        .unwrap();
        for (id, login) in [
            (1, "adm"),
            (2, "dou"),
            (3, "sg"),
            (4, "tmp"),
            (5, "off"),
            (6, "old"),
            (7, "odd"),
        ] {
            let exp = if login == "old" {
                "2000-01-01 00:00:00"
            } else {
                "2999-01-01 00:00:00"
            };
            con.execute(
                "INSERT INTO app_session VALUES (?1, ?2, '', ?3, '')",
                rusqlite::params![hash(login), id, exp],
            )
            .unwrap();
        }
        con
    }

    pub fn req(cookie: Option<&str>, host: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(c) = cookie {
            h.insert(header::COOKIE, HeaderValue::from_str(c).unwrap());
        }
        h.insert(header::HOST, HeaderValue::from_str(host).unwrap());
        h
    }

    const HOST: &str = "100.106.116.92:8002";

    fn who(con: &Connection, cookie: Option<&str>, path: &str) -> Option<User> {
        user(con, &req(cookie, HOST), &Method::GET, path).unwrap()
    }

    #[test]
    fn every_role() {
        let con = accounts();
        let adm = who(&con, Some("gn_sess=adm"), "/api/prefs.js").unwrap();
        assert_eq!(
            (adm.id, adm.login.as_str(), adm.role),
            (1, "adm", Role::Admin)
        );
        let dou = who(&con, Some("gn_sess=dou"), "/api/prefs.js").unwrap();
        assert_eq!((dou.role, dou.sigun.as_deref()), (Role::Do, None));
        let sg = who(&con, Some("x=1; gn_sess=sg"), "/api/prefs.js").unwrap();
        assert_eq!((sg.role, sg.sigun.as_deref()), (Role::Sigun, Some("창원")));
        // 임시 비밀번호(403) · 멈춘 계정 · 기한 지남(401) · 모르는 역할(500) · 없는 접속 · 쿠키 없음
        for c in [
            "gn_sess=tmp",
            "gn_sess=off",
            "gn_sess=old",
            "gn_sess=odd",
            "gn_sess=zzz",
            "gn_sess=",
        ] {
            assert_eq!(who(&con, Some(c), "/api/prefs.js"), None, "{c}");
            assert!(!may_read(&con, &req(Some(c), HOST)).unwrap(), "{c}");
        }
        assert_eq!(who(&con, None, "/api/prefs.js"), None);
        assert!(may_read(&con, &req(Some("gn_sess=sg"), HOST)).unwrap());
    }

    #[test]
    fn admin_only_like_decide() {
        let con = accounts();
        for c in ["gn_sess=adm", "gn_sess=dou", "gn_sess=sg"] {
            let admin = c.ends_with("adm");
            // 읽기도 관리자만
            for p in [
                "/api/keys",
                "/api/keydoc/x",
                "/api/auth/users",
                "/admin.html",
            ] {
                let want = admin || p == "/api/keydoc/x";
                assert_eq!(who(&con, Some(c), p).is_some(), want, "{c} {p}");
            }
            // 쓰기만 관리자 — 읽기(GET)는 누구나
            for p in [
                "/api/settings",
                "/api/settings/saver",
                "/api/server-update",
                "/api/districts/geo",
                "/api/settingsx",
            ] {
                assert!(who(&con, Some(c), p).is_some(), "{c} {p}");
            }
            let u = user(&con, &req(Some(c), HOST), &Method::POST, "/api/posts").unwrap();
            assert_eq!(u, None, "쓰기는 넘긴다");
            let u = user(&con, &req(Some(c), HOST), &Method::HEAD, "/api/settings").unwrap();
            assert_eq!(u, None, "HEAD 도 넘긴다");
        }
    }

    #[test]
    fn doubtful_goes_to_python() {
        let con = accounts();
        // OPEN 경로 — 파이썬 판은 사용자 None
        for p in [
            "/api/status",
            "/api/auth/me",
            "/r/abc",
            "/t/x/data.json",
            "/login.html",
        ] {
            assert_eq!(who(&con, Some("gn_sess=adm"), p), None, "{p}");
        }
        assert!(who(&con, Some("gn_sess=adm"), "/api/statusx").is_some());
        // 기계 열쇠 머리 — 맞으면 MACHINE
        let mut h = req(Some("gn_sess=dou"), HOST);
        h.insert("x-gn-key", HeaderValue::from_static("k"));
        assert_eq!(user(&con, &h, &Method::GET, "/api/prefs.js").unwrap(), None);
        // 이 컴퓨터(LOCAL)일 수 있다
        for host in [
            "localhost",
            "LOCALHOST:8000",
            "[::1]:80",
            "::1",
            "http://127.0.0.1:8000/x",
            "127.0.0.1",
        ] {
            let h = req(Some("gn_sess=dou"), host);
            assert_eq!(
                user(&con, &h, &Method::GET, "/api/prefs.js").unwrap(),
                None,
                "{host}"
            );
        }
        // Cookie 머리 둘 — 파이썬 판은 첫 것만 본다
        let mut h = req(Some("gn_sess=zzz"), HOST);
        h.append(header::COOKIE, HeaderValue::from_static("gn_sess=dou"));
        assert_eq!(user(&con, &h, &Method::GET, "/api/prefs.js").unwrap(), None);
        assert!(!may_read(&con, &h).unwrap());
        // 같은 머리 안에서는 마지막 것
        assert_eq!(who(&con, Some("gn_sess=dou; gn_sess=zzz"), "/api/x"), None);
        assert_eq!(
            who(&con, Some("gn_sess=zzz; gn_sess=sg"), "/api/x")
                .unwrap()
                .login,
            "sg"
        );
    }

    #[test]
    fn hostnames() {
        for (h, want) in [
            ("localhost:8000", "localhost"),
            ("[::1]:8000", "::1"),
            ("http://127.0.0.1:8000/a", "127.0.0.1"),
            ("::1", "::1"),
            ("gisang.day", "gisang.day"),
            ("a:b:c", "a:b:c"),
            ("", ""),
        ] {
            assert_eq!(hostname(h), want, "{h}");
        }
    }

    #[test]
    fn machine_key_compare() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
        let mut h = HeaderMap::new();
        assert!(!key_ok(&h, Some("k1")), "열쇠 없음");
        h.insert("x-gn-key", HeaderValue::from_static("k1"));
        assert!(key_ok(&h, Some("k1")), "맞는 열쇠");
        assert!(!key_ok(&h, Some("k2")), "틀린 열쇠");
        assert!(
            !key_ok(&h, None),
            "GN_API_KEY 가 비면 기계 열쇠로는 통과하지 않는다"
        );
        h.insert("x-gn-key", HeaderValue::from_static(""));
        assert!(!key_ok(&h, None), "빈 열쇠 · 빈 GN_API_KEY");
    }
}
