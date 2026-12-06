//! 화면이 맨 먼저 읽는 작은 스크립트 둘 — 파이썬 판 main.api_clock_js · api_prefs_js.
//!
//! - GET /api/clock.js — 시연이 아니면 `window.GN_NOW=<GN_NOW 의 ms 또는 null>;window.GN_SNAP=null;`
//! - GET /api/prefs.js — 계정마다 마지막 화면(설정 `view:<아이디>`, 없으면 `view:default`)
//!
//! 본문이 JSON 이 아니라 스크립트라 파이썬 `json.dumps` 글 모양(`", "` · `": "` · ensure_ascii)을 그대로 만든다.

use std::{fmt::Write, net::SocketAddr};

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use chrono::{Datelike, FixedOffset};
use rusqlite::Connection;
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;

use crate::{
    AppState,
    auth::User,
    clock, ported,
    pyval::truthy,
    setting::{self, Stored},
};

fn js(body: String) -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/javascript"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        body,
    )
        .into_response()
}

// ── clock.js ───────────────────────────────────────────────────────

pub async fn clock_js(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, _| Ok(clock_body().map(js))).await
}

/// 시연(SNAP_META)이 아닌 판의 본문. 멈춘 시각이 1989년 앞이면(서울 일광절약 · 옛 표준시) None.
fn clock_body() -> Option<String> {
    let now = match clock::pinned() {
        None => "null".to_owned(),
        Some(t) if t.year() >= 1989 => {
            let kst = FixedOffset::east_opt(9 * 3600)?;
            t.and_local_timezone(kst)
                .single()?
                .timestamp_millis()
                .to_string()
        }
        Some(_) => return None,
    };
    // 시연 서버(GN_DEMO — mapdemo.rs)면 그 시연
    let snap = crate::mapdemo::clock_snap().unwrap_or_else(|| "null".to_owned());
    Some(format!("window.GN_NOW={now};window.GN_SNAP={snap};"))
}

// ── prefs.js ───────────────────────────────────────────────────────

pub async fn prefs_js(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // 파이썬 판 없이(GN_NO_PYTHON) — 문이 통과시킨 손님은 파이썬 판 `_view_key` 처럼: 이 컴퓨터는 `view:local`(me 없음),
    // 기계 열쇠 · 계정 없는 서버는 열쇠 없음(처음 화면만)
    let passed = crate::nopy::passed(req.headers());
    ported::read_as(app, peer, req, move |_, con, u| {
        let got = match passed {
            Some(crate::nopy::Passed::Local) => prefs_for(con, Some("view:local".into()), None)?,
            Some(_) => prefs_for(con, None, None)?,
            None => prefs(con, u)?,
        };
        Ok(got.map(js))
    })
    .await
}

/// 설정 하나 — 파이썬 `db.get_setting(key, None)`. 없으면 `Some(None)`, 애매하면 None.
/// 값이 묶음이면 줄 차례(파이썬 dict 차례)도 같이 둔다.
/// 읽은 값과(묶음이면) 줄 차례
type Saved = (Value, Option<Pairs>);

fn view(con: &Connection, key: &str) -> rusqlite::Result<Option<Option<Saved>>> {
    let text = match setting::raw(con, key)? {
        Some(Stored::Missing) => return Ok(Some(None)),
        Some(Stored::Text(s)) => s,
        None => return Ok(None),
    };
    let Some(v) = setting::py_loads(&text) else {
        return Ok(None);
    };
    let pairs = if v.is_object() {
        match serde_json::from_str::<Pairs>(&text) {
            Ok(p) => Some(p),
            Err(_) => return Ok(None),
        }
    } else {
        None
    };
    Ok(Some(Some((v, pairs))))
}

fn prefs(con: &Connection, u: &User) -> rusqlite::Result<Option<String>> {
    // _view_key — 아이디가 비면 None(쿠키 사용자만 오므로 시연 · 기계 열쇠는 없다)
    let key = (!u.login.is_empty()).then(|| format!("view:{}", u.login));
    let me = key.is_some().then_some(u.login.as_str());
    prefs_for(con, key, me)
}

/// key = 설정 열쇠(`view:<아이디>`), me = 화면에 줄 아이디(이 컴퓨터는 없음)
fn prefs_for(
    con: &Connection,
    key: Option<String>,
    me: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    let mine = match &key {
        Some(k) => match view(con, k)? {
            Some(v) => v,
            None => return Ok(None),
        },
        None => None,
    };
    let Some(dflt) = view(con, "view:default")? else {
        return Ok(None);
    };
    let is = |v: &Option<Saved>| v.as_ref().is_some_and(|(v, _)| truthy(v));
    let (mine_t, dflt_t) = (is(&mine), is(&dflt));

    // at = str((mine or {}).get("_at") or "") — 글이 아닌 값은 str() 모양이 애매해 넘긴다
    let at = match &mine {
        Some((Value::Object(m), _)) if mine_t => match m.get("_at") {
            Some(Value::String(s)) => s.clone(),
            Some(v) if !truthy(v) => String::new(),
            None => String::new(),
            Some(_) => return Ok(None),
        },
        Some(_) if mine_t => return Ok(None), // 묶음이 아닌 값의 .get — 파이썬 판 500
        _ => String::new(),
    };
    // d = {x: v for x, v in (mine or dflt or {}).items() if x.startswith("gn-")}
    let src = if mine_t {
        mine.as_ref()
    } else if dflt_t {
        dflt.as_ref()
    } else {
        None
    };
    let mut d = Vec::new();
    if let Some((v, pairs)) = src {
        let Some(pairs) = pairs.as_ref().filter(|_| v.is_object()) else {
            return Ok(None); // .items() 가 없는 값 — 파이썬 판 500
        };
        for (k, v) in &pairs.0 {
            if k.starts_with("gn-") {
                match v {
                    Value::String(s) => d.push((k.as_str(), s.as_str())),
                    _ => return Ok(None), // 글이 아닌 값은 dumps 모양까지 맞추지 않는다
                }
            }
        }
    }
    let data = if d.is_empty() {
        "null".to_owned()
    } else {
        let items: Vec<String> = d
            .iter()
            .map(|(k, v)| format!("{}: {}", dumps(k, false), dumps(v, false)))
            .collect();
        format!("{{{}}}", items.join(", "))
    }
    .replace('<', "\\u003c");
    let me = match me {
        Some(login) => dumps(login, true),
        None => "null".to_owned(),
    };
    let b = |x: bool| if x { "true" } else { "false" };
    Ok(Some(format!(
        "(function(){{var d={data},me={me},at={at};window.GN_VIEW={{mine:{mine},def:{def},can:{can},me:me}};{REST}",
        at = dumps(&at, true),
        mine = b(mine_t),
        def = b(dflt_t),
        can = b(key.is_some()),
    )))
}

/// 파이썬 판 본문의 나머지(값이 들어가지 않는 부분) 그대로.
const REST: &str = concat!(
    "try{var S=localStorage,own=S.getItem('gnv-owner'),lat=S.getItem('gnv-at')||'',ks=[],i,x;",
    "for(i=0;i<S.length;i++){x=S.key(i);if(x.indexOf('gn-')===0&&x!=='gn-ct-pin')ks.push(x);}",
    "var put=!ks.length,clear=false;",
    "if(me){if(own&&own!==me){put=clear=true;}else if(!own){S.setItem('gnv-owner',me);}",
    "else if(at&&at>lat){put=clear=true;}}",
    "if(!put)return;if(clear)for(i=0;i<ks.length;i++)S.removeItem(ks[i]);",
    "if(d)for(x in d)S.setItem(x,d[x]);if(me){S.setItem('gnv-owner',me);S.setItem('gnv-at',at);}}catch(e){}})();",
);

/// 파이썬 `json.dumps(s, ensure_ascii=ascii)` — 글 하나.
pub fn dumps(s: &str, ascii: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            // ensure_ascii — ' '..'~' 밖은 전부 \uXXXX(DEL 포함), BMP 밖은 대리 짝
            c if ascii && !(' '..='~').contains(&c) => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// JSON 묶음의 줄을 글 차례대로 — 파이썬 dict 처럼 같은 이름은 처음 자리에 마지막 값.
#[derive(Debug, Default)]
struct Pairs(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Pairs {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Pairs;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON 묶음")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Pairs, A::Error> {
                let mut out: Vec<(String, Value)> = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, Value>()? {
                    match out.iter_mut().find(|(x, _)| *x == k) {
                        Some(slot) => slot.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(Pairs(out))
            }
        }
        de.deserialize_map(V)
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{dumps, prefs};
    use crate::auth::{Role, User};

    fn con() -> Connection {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        con
    }

    fn put(con: &Connection, k: &str, v: &str) {
        con.execute("INSERT OR REPLACE INTO setting VALUES (?1, ?2)", [k, v])
            .unwrap();
    }

    fn me(login: &str) -> User {
        User {
            id: 1,
            login: login.into(),
            role: Role::Do,
            sigun: None,
        }
    }

    fn head(s: &str) -> &str {
        &s[..s.find("try{").unwrap()]
    }

    #[test]
    fn python_dumps() {
        assert_eq!(
            dumps("a\"b\\c\n\u{1}\u{7f}<", false),
            "\"a\\\"b\\\\c\\n\\u0001\u{7f}<\""
        );
        assert_eq!(
            dumps("경남\u{7f}😀", true),
            "\"\\uacbd\\ub0a8\\u007f\\ud83d\\ude00\""
        );
        assert_eq!(dumps("경남", false), "\"경남\"");
    }

    #[test]
    fn mine_default_and_odd() {
        let c = con();
        let got = prefs(&c, &me("kim")).unwrap().unwrap();
        assert_eq!(
            head(&got),
            "(function(){var d=null,me=\"kim\",at=\"\";window.GN_VIEW={mine:false,def:false,can:true,me:me};"
        );
        put(
            &c,
            "view:default",
            r#"{"gn-b": "2", "x": "y", "gn-a": "<1>", "gn-b": "3"}"#,
        );
        let got = prefs(&c, &me("김")).unwrap().unwrap();
        assert_eq!(
            head(&got),
            "(function(){var d={\"gn-b\": \"3\", \"gn-a\": \"\\u003c1>\"},me=\"\\uae40\",at=\"\";window.GN_VIEW={mine:false,def:true,can:true,me:me};"
        );
        put(
            &c,
            "view:kim",
            r#"{"_at": "2026-12-01T10:00:00", "gn-z": "z"}"#,
        );
        let got = prefs(&c, &me("kim")).unwrap().unwrap();
        assert!(head(&got).starts_with("(function(){var d={\"gn-z\": \"z\"},me=\"kim\",at=\"2026-12-01T10:00:00\";window.GN_VIEW={mine:true,def:true"));
        // 빈 묶음은 거짓 — 처음 화면으로
        put(&c, "view:kim", "{}");
        assert!(
            prefs(&c, &me("kim"))
                .unwrap()
                .unwrap()
                .contains("mine:false,def:true")
        );
        // 파이썬 판이 오류를 내거나 모양이 애매한 것은 넘긴다
        for odd in [
            r#"[1]"#,
            r#"{"_at": 5, "gn-a": "x"}"#,
            r#"{"gn-a": 1}"#,
            "NaN",
            r#"{"gn-a": "\ud800"}"#,
        ] {
            put(&c, "view:kim", odd);
            assert_eq!(prefs(&c, &me("kim")).unwrap(), None, "{odd}");
        }
        // 거짓인 값(null · 0 · [])은 없는 것처럼
        for falsy in ["null", "0", "[]", "\"\""] {
            put(&c, "view:kim", falsy);
            assert!(
                prefs(&c, &me("kim"))
                    .unwrap()
                    .unwrap()
                    .contains("mine:false,def:true"),
                "{falsy}"
            );
        }
        put(&c, "view:kim", r#"{"_at": null, "gn-a": "1"}"#);
        assert!(prefs(&c, &me("kim")).unwrap().unwrap().contains("at=\"\";"));
    }
}
