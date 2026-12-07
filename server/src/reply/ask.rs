//! `POST /api/reply/ask` — 지구 담당자에게 보낼 회신 링크 · 문자 글을 만든다(문자는 보내지 않는다 — 화면이 문자 앱을 연다).
//! 쓰기 스위치(`GN_WRITE=1`) **과** 위키 스위치(`GN_AI_WIKI=1` — 지구 표) 뒤. 파이썬 판 main.api_reply_ask + reply.ask 그대로.
//!
//! 차례(파이썬 판): need_login(Origin · 로그인 · WRITE_OK — write.rs 문) → 반복 제한(120번/10분 — 문) → `_contacts_pin(x-pin)`
//! (틀림은 연락처 · 회신 읽기와 같은 기억) → 시군 사용자는 자기 시군 지구만(403) → 지구마다 링크(없으면 `token_urlsafe(9)`) ·
//! 요청 기록(미리보기면 안 남김) · 지금 담당(없으면 연락처 파일 번호) → 번호마다 문자 글.
//!
//! Rust 가 끝까지 답하지 못하는 까닭은 모두 [`Why`] 다. 파이썬 판이 있으면(이관 중) **반복 제한을 세기 전에** 넘기고
//! (`check` — 문이 decide 앞에서 부른다), 파이썬 판 없이(`GN_NO_PYTHON=1`, 운영)는 로그인 · 반복 제한을 지난 뒤
//! 그 까닭을 `{detail}` 로 답한다(뭉뚱그린 '파이썬 판 없이' 503 이 아니라). 까닭: 이상한 본문(400) · Host 없음(400) ·
//! 위키 스위치 꺼짐 · 못 읽는 위키/연락처 표 · 이상한 잠금 설정 · 글 아닌 칸(503/500).
//! 파이썬 판 없이는 파이썬 판과 같게 읽는다고 장담 못 해 넘기던 꼴(따옴표 든 연락처 파일 · ASCII 밖 숫자 든 번호)을 그냥 읽는다.

use std::path::Path;

use axum::http::{HeaderMap, HeaderValue, header};
use base64::Engine;
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};

use super::{Districts, NOTE, current, districts_from, mobile, now_s, rid_sigun, text};
use crate::{
    contacts::{self, truthy},
    events::SIGUN_FULL,
    pyjson::{Dict, PyVal, get, head, str_or_empty, strip},
    write::{Out, Who, detail, ok},
};

pub struct Args {
    /// `[str(x) for x in body.get("rids") or []]` — 겹친 것도 그대로(403 의 수를 센다)
    rids: Vec<String>,
    note: String,
    base: String,
    info: String,
    preview: bool,
    single: bool,
    pin: String,
}

/// Rust 가 답하지 못하는 까닭 — 파이썬 판이 있으면 넘기고, 없으면 이 까닭(상태 · 한국어)으로 답한다
#[derive(Debug, PartialEq, Eq)]
pub struct Why {
    code: u16,
    msg: String,
}

impl Why {
    fn new(code: u16, msg: impl Into<String>) -> Self {
        Self {
            code,
            msg: msg.into(),
        }
    }

    pub fn out(&self) -> Out {
        detail(self.code, &self.msg)
    }
}

/// 읽은 요청 — 못 읽었으면 그 까닭
pub type Req = Result<Args, Why>;

/// 처리기가 보는 바깥 — 파이썬 판 없이 도는가 · 위키 뿌리(위키 스위치). 시험은 직접 만든다.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub nopy: bool,
    pub wiki: Option<&'a Path>,
}

impl Env<'static> {
    pub fn now() -> Self {
        Self {
            nopy: crate::nopy::on(),
            wiki: crate::wiki::SWITCH.get().map(|w| w.root()),
        }
    }
}

/// 파이썬 판과 같은 값으로 읽힐 때만(FastAPI `body: dict` 는 문이 읽었다)
pub fn parse(d: &Dict, headers: &HeaderMap, env: Env<'_>) -> Req {
    let bad = |k: &str| Why::new(400, format!("{k} 는 글이어야 한다"));
    let rids = match get(d, "rids") {
        Some(PyVal::List(xs)) => xs
            .iter()
            .map(|x| match x {
                PyVal::Str(s) => Some(s.clone()),
                PyVal::Int(i) => Some(i.to_string()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Why::new(400, "rids 는 지역ID(글 · 정수) 목록이어야 한다"))?,
        // `or []` — 거짓인 값은 빈 목록, 참인 글 · dict 등은 파이썬 판이 글자 · 열쇠로 돈다(넘김)
        Some(v) if v.truthy() => return Err(Why::new(400, "rids 는 지역ID 목록이어야 한다")),
        _ => Vec::new(),
    };
    let s = |k: &str| str_or_empty(get(d, k)).ok_or_else(|| bad(k));
    let mut base = strip(&s("base")?).to_owned();
    if base.is_empty() {
        // 파이썬 판 str(request.base_url) — 프록시 머리에 달려 같은 값을 장담 못 해 넘겼다. 파이썬 판 없이는 Rust 가 정한다
        if !env.nopy {
            return Err(Why::new(503, "base 가 비었다(파이썬 판 request.base_url)"));
        }
        base = request_base_of(headers).ok_or_else(|| {
            Why::new(
                400,
                "링크 앞 주소를 정할 수 없다 — Host 머리가 없거나 이상하다(현장 회신 화면에서 바깥 주소를 넣는다)",
            )
        })?;
    }
    Ok(Args {
        rids,
        note: s("note")?,
        base,
        info: s("info")?,
        preview: get(d, "preview") == Some(&PyVal::Bool(true)),
        single: get(d, "single") == Some(&PyVal::Bool(true)),
        pin: contacts::x_pin(headers)
            .ok_or_else(|| Why::new(400, "x-pin 머리가 둘 이상이거나 글이 아니다"))?,
    })
}

/// 파이썬 판 없이(`GN_NO_PYTHON=1`)만 — 빈 base 대신 `http(s)://<Host>/`. https 는 X-Forwarded-Proto(cloudflared)를 따른다
/// (꾸며도 그 손님이 받는 자기 문자 글의 링크 앞만 바뀐다). Host 가 없거나 이상하면 None(400).
fn request_base_of(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(header::HOST)?.to_str().ok()?.trim();
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b))
    {
        return None;
    }
    let https = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("https"));
    Some(format!(
        "{}://{host}/",
        if https { "https" } else { "http" }
    ))
}

/// 지구마다 받는 사람 — (누구, 번호, 링크의 p)
type People = Vec<(String, String, String)>;

/// 파이썬 판 ask 의 people — 지금 담당(번호 있는 사람), 없으면 연락처 파일의 담당1 · 2(휴대폰 번호만).
fn people(
    con: &Connection,
    state: &Path,
    rid: &str,
    env: Env<'_>,
) -> rusqlite::Result<Result<People, Why>> {
    let Some(now) = current(con, rid)? else {
        return Ok(Err(Why::new(
            500,
            format!("지금 담당 표(duty_person)에 글 아닌 칸이 있다 — 지구 {rid}"),
        )));
    };
    let out: People = now
        .iter()
        .filter(|p| !p.tel.is_empty())
        .map(|p| (p.who(), p.tel.clone(), format!("u{}", p.id)))
        .collect();
    if !out.is_empty() {
        return Ok(Ok(out));
    }
    let csv = match contacts::csv_rows_why(&state.join("contacts.csv"), env.nopy) {
        Ok(c) => c,
        Err(e) => return Ok(Err(Why::new(503, e))),
    };
    let r = csv.iter().find(|(k, _)| k == rid).map(|(_, r)| r);
    let get = |k: &str| r.and_then(|r| truthy(r, k)).unwrap_or("");
    let mut out = People::new();
    for i in ["1", "2"] {
        let raw = [format!("담당{i}_연락처_정규화"), format!("담당{i}_연락처")]
            .iter()
            .map(|k| get(k))
            .find(|v| !v.is_empty())
            .unwrap_or("");
        // ASCII 밖 숫자 — 파이썬 판 int() 와 같게 읽는다고 장담 못 해 넘겼다. 파이썬 판 없이는 휴대폰 번호가 아니다
        let t = match mobile(raw) {
            Some(t) => t,
            None if env.nopy => String::new(),
            None => {
                return Ok(Err(Why::new(
                    503,
                    format!("연락처 파일의 담당{i} 번호에 ASCII 밖 숫자가 있다 — 지구 {rid}"),
                )));
            }
        };
        if !t.is_empty() {
            out.push((get(&format!("담당{i}")).to_owned(), t, i.to_owned()));
        }
    }
    Ok(Ok(out))
}

/// 지구 표 — 위키 스위치 꺼짐 · (파이썬 판이 있을 때) 다른 위키 폴더 · 못 읽는 표는 까닭
fn ask_districts(
    con: &Connection,
    state: &Path,
    env: Env<'_>,
) -> rusqlite::Result<Result<Districts, Why>> {
    let Some(root) = env.wiki else {
        return Ok(Err(Why::new(
            503,
            "위키 스위치(GN_AI_WIKI · GN_WIKI)가 꺼져 지구 표를 읽을 수 없다",
        )));
    };
    if !env.nopy && !crate::wiki::Wiki::same_folder(con)? {
        return Ok(Err(Why::new(503, "파이썬 판이 다른 위키 폴더를 읽는다")));
    }
    Ok(districts_from(state, root, env.nopy).map_err(|e| Why::new(503, e)))
}

/// `dict.fromkeys(rids)` 중 지구 표에 있는 것
fn known<'a>(a: &'a Args, d: &Districts) -> Vec<&'a str> {
    let mut seen: Vec<&str> = Vec::new();
    for r in &a.rids {
        if !seen.contains(&r.as_str()) {
            seen.push(r);
        }
    }
    seen.into_iter().filter(|r| d.contains_key(*r)).collect()
}

/// 반복 제한을 세기 전 — Rust 가 끝까지 답할 수 있는가(읽기만). 못 하면 그 까닭.
fn ready(
    a: &Args,
    con: &Connection,
    state: &Path,
    env: Env<'_>,
) -> rusqlite::Result<Result<(), Why>> {
    if !contacts::put_clear(con)? {
        return Ok(Err(Why::new(
            500,
            "연락처 잠금 번호 설정(contacts_pin)이 이상한 값이다 — 연락처 화면에서 잠금 번호를 다시 정한다",
        )));
    }
    let d = match ask_districts(con, state, env)? {
        Ok(d) => d,
        Err(w) => return Ok(Err(w)),
    };
    for rid in known(a, &d) {
        if let Err(w) = people(con, state, rid, env)? {
            return Ok(Err(w));
        }
        let token = con
            .prepare_cached("SELECT token FROM duty_link WHERE rid=?1")?
            .query_map([rid], |r| Ok(text(r.get_ref(0)?)))?
            .next()
            .transpose()?;
        if token == Some(None) {
            return Ok(Err(Why::new(
                500,
                format!("지구 링크 표(duty_link)의 링크 값이 글이 아니다 — 지구 {rid}"),
            )));
        }
    }
    Ok(Ok(()))
}

/// 읽은 요청을 `ready` 로 거른다 — DB 를 못 읽어도 까닭(파이썬 판이 있으면 그래도 넘긴다)
pub fn check(req: Req, con: &Connection, state: &Path, env: Env<'_>) -> Req {
    let a = req?;
    match ready(&a, con, state, env) {
        Ok(Ok(())) => Ok(a),
        Ok(Err(w)) => Err(w),
        Err(e) => Err(Why::new(500, format!("state DB 를 읽지 못했다 — {e}"))),
    }
}

/// 파이썬 판 reply.sms_one
fn sms_one(name: &str, place: &str, note: &str, url: &str, org: &str) -> String {
    let note = if note.is_empty() { NOTE } else { note };
    format!("[{org} 재난상황실] {name}({place}) — {note}\n{url}")
}

/// `secrets.token_urlsafe(9)`
fn token() -> anyhow::Result<String> {
    let mut b = [0u8; 9];
    getrandom::getrandom(&mut b).map_err(|e| anyhow::anyhow!("getrandom: {e}"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b))
}

/// 반복 제한을 지난 뒤 — `check` 를 지난 요청. 까닭(Err)은 그 사이 표가 바뀐 드문 경우 · DB 오류(아무것도 쓰기 전 · 되돌림).
pub fn run(
    a: Args,
    con: &mut Connection,
    state: &Path,
    who: &Who,
    env: Env<'_>,
) -> Result<Out, Why> {
    run_inner(a, con, state, who, env)
        .unwrap_or_else(|e| Err(Why::new(500, format!("회신 링크를 만들지 못했다 — {e}"))))
}

fn run_inner(
    a: Args,
    con: &mut Connection,
    state: &Path,
    who: &Who,
    env: Env<'_>,
) -> anyhow::Result<Result<Out, Why>> {
    if let Err(o) = contacts::check_pin(con, &a.pin) {
        return Ok(Ok(o));
    }
    let d = match ask_districts(con, state, env)? {
        Ok(d) => d,
        Err(w) => return Ok(Err(w)),
    };
    // _my_sigun — 시군 사용자의 (빈 글 아닌) 시군
    let mine = who
        .acct()
        .filter(|u| u.role == "sigun")
        .and_then(|u| u.sigun.clone())
        .filter(|s| !s.is_empty());
    if let Some(me) = &mine {
        let other = a
            .rids
            .iter()
            .filter(|r| rid_sigun(&d, r).as_deref() != Some(me.as_str()))
            .count();
        if other > 0 {
            return Ok(Ok(detail(
                403,
                &format!("{me} 지구가 아닌 것이 섞였다 — {other}곳"),
            )));
        }
    }
    let org = match &mine {
        Some(me) => SIGUN_FULL
            .iter()
            .find(|(k, _)| *k == me)
            .map_or(me.as_str(), |(_, f)| f)
            .to_owned(),
        None => "경남도".to_owned(),
    };
    let name_of = who
        .acct()
        .map(|u| {
            if u.name.is_empty() {
                u.login.clone()
            } else {
                u.name.clone()
            }
        })
        .unwrap_or_default();
    let by = match (name_of.is_empty(), &mine) {
        (false, Some(_)) => format!("{org} · {name_of}"),
        (false, None) => format!("도 · {name_of}"),
        (true, Some(_)) => org.clone(),
        (true, None) => "상황실".to_owned(),
    };
    let note = head(strip(&a.note), 200).to_owned();
    let info = head(strip(&a.info), 60).to_owned();
    let at = now_s();
    let base = a.base.trim_end_matches('/');
    let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (mut links, mut nophone) = (Vec::new(), Vec::new());
    // 번호(또는 single 이면 번호 · 지구)마다 — (열쇠, 누구, 번호, [(지구 이름, 링크)], 한 지구 글)
    type One = (String, String, String, Vec<(String, String)>, String);
    let mut by_tel: Vec<One> = Vec::new();
    for rid in known(&a, &d) {
        let z = &d[rid];
        tx.execute(
            "INSERT OR IGNORE INTO duty_link(rid, token, sigun, name, addr) VALUES(?1,?2,?3,?4,?5)",
            params![rid, token()?, z.sigun, z.name, z.addr],
        )?;
        let tok: Option<String> = tx
            .prepare_cached("SELECT token FROM duty_link WHERE rid=?1")?
            .query_map([rid], |r| Ok(text(r.get_ref(0)?)))?
            .next()
            .transpose()?
            .flatten();
        let Some(tok) = tok else {
            return Ok(Err(Why::new(
                500,
                format!("지구 링크 표(duty_link)의 링크 값이 글이 아니다 — 지구 {rid}"),
            )));
        };
        let url = format!("{base}/r/{tok}");
        links.push(json!({"rid": rid, "name": z.name, "url": url,
                          "sms": sms_one(&z.name, &z.place, &note, &url, &org)}));
        if !a.preview {
            tx.execute(
                "INSERT INTO duty_log(rid, at, kind, who, more, memo) VALUES(?1,?2,'ask',?3,?4,?5)",
                params![
                    rid,
                    at,
                    head(&by, 60),
                    (!info.is_empty()).then_some(&info),
                    note
                ],
            )?;
        }
        let ps = match people(&tx, state, rid, env)? {
            Ok(ps) => ps,
            Err(w) => return Ok(Err(w)),
        };
        for (w, tel, pk) in &ps {
            let u = format!("{url}?p={pk}");
            let key = if a.single {
                format!("{tel}\u{0}{rid}")
            } else {
                tel.clone()
            };
            let i = match by_tel.iter().position(|x| x.0 == key) {
                Some(i) => i,
                None => {
                    by_tel.push((
                        key,
                        w.clone(),
                        tel.clone(),
                        Vec::new(),
                        sms_one(&z.name, &z.place, &note, &u, &org),
                    ));
                    by_tel.len() - 1
                }
            };
            by_tel[i].3.push((z.name.clone(), u));
        }
        if ps.is_empty() {
            nophone.push(json!({"name": z.name, "url": url}));
        }
    }
    tx.commit()?;
    let head_line = format!(
        "[{org} 재난상황실] {}",
        if note.is_empty() { NOTE } else { &note }
    );
    let people: Vec<Value> = by_tel
        .into_iter()
        .map(|(_, w, tel, items, one)| {
            let sms = if a.single {
                one
            } else {
                let mut lines = vec![head_line.clone()];
                let n = items.len();
                lines.extend(items.iter().map(|(nm, u)| if n == 1 { u.clone() } else { format!("{nm} {u}") }));
                lines.join("\n")
            };
            json!({"who": w, "tel": tel, "names": items.iter().map(|x| &x.0).collect::<Vec<_>>(), "sms": sms})
        })
        .collect();
    let out = ok(&json!({"nophone": nophone, "links": links, "people": people, "demo": false}));
    Ok(Ok(match out {
        Out::Sec(mut r) => {
            r.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Out::Sec(r)
        }
        o => o,
    }))
}

#[cfg(test)]
mod base_tests {
    use axum::http::{HeaderMap, HeaderValue, header};

    use super::request_base_of;

    #[test]
    fn base_from_host() {
        let mut h = HeaderMap::new();
        assert_eq!(request_base_of(&h), None);
        h.insert(header::HOST, HeaderValue::from_static("gisang.day"));
        assert_eq!(request_base_of(&h).as_deref(), Some("http://gisang.day/"));
        h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        assert_eq!(request_base_of(&h).as_deref(), Some("https://gisang.day/"));
        h.insert(header::HOST, HeaderValue::from_static("a b/c"));
        assert_eq!(request_base_of(&h), None);
        h.insert(header::HOST, HeaderValue::from_static("192.168.0.5:8002"));
        assert_eq!(
            request_base_of(&h).as_deref(),
            Some("https://192.168.0.5:8002/")
        );
    }
}

#[cfg(test)]
mod nopy_tests {
    //! 운영(파이썬 판 없이) 그대로 — 화면의 미리보기 요청(x-pin 없음, Host gisang.day, cloudflared 의 https)이
    //! 뭉뚱그린 '파이썬 판 없이' 503 이 아니라 링크로 답하는가. 지어낸 지구 · 번호 · 임시 폴더만.
    use std::path::PathBuf;

    use axum::http::{HeaderMap, HeaderValue, header};
    use rusqlite::Connection;
    use serde_json::Value;

    use super::{Env, Req, Why, check, parse, run};
    use crate::{pyjson::body_dict, write::Who};

    const SCHEMA: &str = "
CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE duty_link (rid TEXT PRIMARY KEY, token TEXT NOT NULL UNIQUE, sigun TEXT NOT NULL, name TEXT NOT NULL, addr TEXT NOT NULL);
CREATE TABLE duty_person (id INTEGER PRIMARY KEY, rid TEXT NOT NULL, rank TEXT NOT NULL, name TEXT NOT NULL, tel TEXT NOT NULL,
  since TEXT NOT NULL, until TEXT);
CREATE TABLE duty_log (id INTEGER PRIMARY KEY, rid TEXT NOT NULL, at TEXT NOT NULL, kind TEXT NOT NULL, who TEXT NOT NULL,
  action TEXT, more TEXT, memo TEXT NOT NULL, photo TEXT);
";

    /// (state, wiki) 임시 폴더 — 연락처 파일은 따옴표 든 칸(쉼표 든 대피장소)이 있다(파이썬 판과 같게 읽는다고 장담 못 해 넘기던 꼴)
    fn dirs(tag: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("gn-ask-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (state, wiki) = (root.join("state"), root.join("wiki"));
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(wiki.join("data")).unwrap();
        std::fs::write(
            state.join("contacts.csv"),
            "\u{feff}지역ID,시군,읍면동,리,지구명,담당1,담당1_연락처,담당2,담당2_연락처,대피장소\n\
             T-001,가상군,가상면,가상리,시험지구,홍길동,010-0000-0001,,,\"마을회관, 2층\"\n",
        )
        .unwrap();
        std::fs::write(
            wiki.join("data").join(super::super::WIKI_TABLE),
            "지역ID,시군,읍면동,리,지구명,유형\nT-001,가상군,가상면,가상리,시험지구,급경사지\n",
        )
        .unwrap();
        (state, wiki)
    }

    fn con() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c
    }

    /// 화면(sjRpAsk)이 보내는 머리 — x-pin 없음
    fn headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, HeaderValue::from_static("gisang.day"));
        h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        h.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://gisang.day"),
        );
        h
    }

    fn req(body: &str, h: &HeaderMap, env: Env<'_>) -> Req {
        let d = body_dict(Some("application/json"), body.as_bytes()).unwrap();
        parse(&d, h, env)
    }

    fn json_of(o: crate::write::Out) -> (u16, Value) {
        let crate::write::Out::Sec(r) = o else {
            panic!("Sec 가 아니다")
        };
        let status = r.status().as_u16();
        let bytes =
            futures_util::FutureExt::now_or_never(axum::body::to_bytes(r.into_body(), usize::MAX))
                .unwrap()
                .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    const PREVIEW: &str = r#"{"rids": ["T-001"], "note": "대피 준비 확인", "base": "", "preview": true, "single": true, "info": "시험"}"#;

    #[test]
    fn preview_without_pin_answers_links() {
        let (state, wiki) = dirs("ok");
        let env = Env {
            nopy: true,
            wiki: Some(&wiki),
        };
        let mut c = con();
        let h = headers();
        let r = check(req(PREVIEW, &h, env), &c, &state, env);
        let a = r.unwrap_or_else(|w| panic!("까닭: {w:?}"));
        let out = run(a, &mut c, &state, &Who::Nobody, env).unwrap();
        let (status, j) = json_of(out);
        assert_eq!(status, 200, "{j}");
        let link = &j["links"][0];
        assert_eq!(link["rid"], "T-001");
        let url = link["url"].as_str().unwrap();
        assert!(url.starts_with("https://gisang.day/r/"), "{url}");
        assert_eq!(j["people"][0]["tel"], "01000000001");
        assert_eq!(j["people"][0]["who"], "홍길동");
        assert!(
            j["people"][0]["sms"]
                .as_str()
                .unwrap()
                .contains("대피 준비 확인")
        );
        // 미리보기는 요청 기록을 남기지 않는다 — 링크(token)만
        let logs: i64 = c
            .query_row("SELECT count(*) FROM duty_log", [], |r| r.get(0))
            .unwrap();
        assert_eq!(logs, 0);
        let _ = std::fs::remove_dir_all(state.parent().unwrap());
    }

    #[test]
    fn with_python_the_quoted_csv_still_hands_off() {
        // 이관 중(파이썬 판 있음)에는 예전처럼 까닭 = 넘김(문이 반복 제한 전에 넘긴다)
        let (state, wiki) = dirs("py");
        let env = Env {
            nopy: false,
            wiki: Some(&wiki),
        };
        let c = con();
        let h = headers();
        let mut body: Value = serde_json::from_str(PREVIEW).unwrap();
        body["base"] = "https://gisang.day/".into();
        // 파이썬 판이 있으면 DB 설정 ai_wiki 도 본다 — 비어 있게
        let r = check(req(&body.to_string(), &h, env), &c, &state, env);
        assert!(r.is_err());
        let _ = std::fs::remove_dir_all(state.parent().unwrap());
    }

    fn why(r: Req) -> Why {
        match r {
            Ok(_) => panic!("까닭이 있어야 한다"),
            Err(w) => w,
        }
    }

    #[test]
    fn real_causes_are_named() {
        let (state, wiki) = dirs("why");
        let on = Env {
            nopy: true,
            wiki: Some(&wiki),
        };
        let c = con();
        let h = headers();
        // 위키 스위치 꺼짐
        let off = Env {
            nopy: true,
            wiki: None,
        };
        let w = why(check(req(PREVIEW, &h, off), &c, &state, off));
        assert_eq!(w.code, 503);
        assert!(w.msg.contains("GN_AI_WIKI"), "{}", w.msg);
        // 연락처 파일이 폴더
        let st2 = state.parent().unwrap().join("state2");
        std::fs::create_dir_all(st2.join("contacts.csv")).unwrap();
        let w = why(check(req(PREVIEW, &h, on), &c, &st2, on));
        assert!(w.msg.contains("연락처 파일"), "{}", w.msg);
        // 위키 지구 표가 UTF-8 이 아님
        let wiki2 = state.parent().unwrap().join("wiki2");
        std::fs::create_dir_all(wiki2.join("data")).unwrap();
        std::fs::write(
            wiki2.join("data").join(super::super::WIKI_TABLE),
            [0xb0, 0xa1, b'\n'],
        )
        .unwrap();
        let env2 = Env {
            nopy: true,
            wiki: Some(&wiki2),
        };
        let w = why(check(req(PREVIEW, &h, env2), &c, &state, env2));
        assert!(w.msg.contains("위키 지구 표"), "{}", w.msg);
        // Host 없음 + 빈 base
        let w = why(req(PREVIEW, &HeaderMap::new(), on));
        assert_eq!(w.code, 400);
        assert!(w.msg.contains("Host"), "{}", w.msg);
        // rids 가 목록이 아님 · note 가 묶음
        let w = why(req(r#"{"rids": "T-001"}"#, &h, on));
        assert_eq!(w.code, 400);
        let w = why(req(r#"{"rids": [], "note": {"a": 1.5}}"#, &h, on));
        assert_eq!(w.code, 400, "{}", w.msg);
        // 이상한 잠금 설정
        c.execute("INSERT INTO setting VALUES ('contacts_pin', '[1]')", [])
            .unwrap();
        let w = why(check(req(PREVIEW, &h, on), &c, &state, on));
        assert!(w.msg.contains("contacts_pin"), "{}", w.msg);
        // 답의 꼴 — {detail}
        let (status, j) = json_of(w.out());
        assert_eq!(status, 500);
        assert!(j["detail"].as_str().unwrap().contains("잠금"));
        let _ = std::fs::remove_dir_all(state.parent().unwrap());
    }
}
