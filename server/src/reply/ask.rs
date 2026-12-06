//! `POST /api/reply/ask` — 지구 담당자에게 보낼 회신 링크 · 문자 글을 만든다(문자는 보내지 않는다 — 화면이 문자 앱을 연다).
//! 쓰기 스위치(`GN_WRITE=1`) **과** 위키 스위치(`GN_AI_WIKI=1` — 지구 표) 뒤. 파이썬 판 main.api_reply_ask + reply.ask 그대로.
//!
//! 차례(파이썬 판): need_login(Origin · 로그인 · WRITE_OK — write.rs 문) → 반복 제한(120번/10분 — 문) → `_contacts_pin(x-pin)`
//! (틀림은 연락처 · 회신 읽기와 같은 기억) → 시군 사용자는 자기 시군 지구만(403) → 지구마다 링크(없으면 `token_urlsafe(9)`) ·
//! 요청 기록(미리보기면 안 남김) · 지금 담당(없으면 연락처 파일 번호) → 번호마다 문자 글.
//!
//! **넘기는 판단은 모두 반복 제한을 세기 전에** 한다(`ready` — 문이 decide 앞에서 부른다). 넘긴 요청은 파이썬 판이 세므로
//! 두 프로세스가 같은 요청을 두 번 세지 않는다. 넘김: base 가 비었음(파이썬 판 `request.base_url` — 프록시 머리에 달렸다) ·
//! rids 가 목록이 아님 · 글 · 정수 아닌 지구 · `str()` 이 파이썬 표기인 note · info · base · x-pin 머리 둘 · 애매한 잠금 값 ·
//! 위키 스위치 꺼짐 · 다른 위키 폴더 · 못 읽는 위키/연락처 표 · 글 아닌 칸 · 번호에 ASCII 밖 숫자.

use std::path::Path;

use axum::http::{HeaderMap, HeaderValue, header};
use base64::Engine;
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};

use super::{Districts, NOTE, current, districts, mobile, now_s, rid_sigun, text};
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

/// 파이썬 판과 같은 값으로 읽힐 때만(FastAPI `body: dict` 는 문이 읽었다)
pub fn parse(d: &Dict, headers: &HeaderMap) -> Option<Args> {
    let rids = match get(d, "rids") {
        Some(PyVal::List(xs)) => xs
            .iter()
            .map(|x| match x {
                PyVal::Str(s) => Some(s.clone()),
                PyVal::Int(i) => Some(i.to_string()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?,
        // `or []` — 거짓인 값은 빈 목록, 참인 글 · dict 등은 파이썬 판이 글자 · 열쇠로 돈다(넘김)
        Some(v) if v.truthy() => return None,
        _ => Vec::new(),
    };
    let s = |k: &str| str_or_empty(get(d, k));
    let mut base = strip(&s("base")?).to_owned();
    if base.is_empty() {
        // 파이썬 판 str(request.base_url) — 프록시 머리에 달려 같은 값을 장담 못 해 넘겼다. 파이썬 판 없이는 Rust 가 정한다
        base = request_base(headers)?;
    }
    Some(Args {
        rids,
        note: s("note")?,
        base,
        info: s("info")?,
        preview: get(d, "preview") == Some(&PyVal::Bool(true)),
        single: get(d, "single") == Some(&PyVal::Bool(true)),
        pin: contacts::x_pin(headers)?,
    })
}

/// 파이썬 판 없이(`GN_NO_PYTHON=1`)만 — 빈 base 대신 `http(s)://<Host>/`. https 는 X-Forwarded-Proto(cloudflared)를 따른다
/// (꾸며도 그 손님이 받는 자기 문자 글의 링크 앞만 바뀐다). Host 가 없거나 이상하면 None(503).
fn request_base(headers: &HeaderMap) -> Option<String> {
    if !crate::nopy::on() {
        return None;
    }
    request_base_of(headers)
}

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

/// 파이썬 판 ask 의 people — 지금 담당(번호 있는 사람), 없으면 연락처 파일의 담당1 · 2(휴대폰 번호만). None = 넘김.
fn people(con: &Connection, state: &Path, rid: &str) -> rusqlite::Result<Option<People>> {
    let Some(now) = current(con, rid)? else {
        return Ok(None);
    };
    let out: People = now
        .iter()
        .filter(|p| !p.tel.is_empty())
        .map(|p| (p.who(), p.tel.clone(), format!("u{}", p.id)))
        .collect();
    if !out.is_empty() {
        return Ok(Some(out));
    }
    let Some(csv) = contacts::csv_rows(&state.join("contacts.csv")) else {
        return Ok(None);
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
        let Some(t) = mobile(raw) else {
            return Ok(None);
        };
        if !t.is_empty() {
            out.push((get(&format!("담당{i}")).to_owned(), t, i.to_owned()));
        }
    }
    Ok(Some(out))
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

/// 반복 제한을 세기 전 — Rust 가 끝까지 답할 수 있는가(읽기만)
pub fn ready(a: &Args, con: &Connection, state: &Path) -> rusqlite::Result<bool> {
    if !contacts::put_clear(con)? {
        return Ok(false);
    }
    let Some(d) = districts(con, state)? else {
        return Ok(false);
    };
    for rid in known(a, &d) {
        if people(con, state, rid)?.is_none() {
            return Ok(false);
        }
        let token = con
            .prepare_cached("SELECT token FROM duty_link WHERE rid=?1")?
            .query_map([rid], |r| Ok(text(r.get_ref(0)?)))?
            .next()
            .transpose()?;
        if token == Some(None) {
            return Ok(false);
        }
    }
    Ok(true)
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

/// 반복 제한을 지난 뒤 — `ready` 가 참이었다. None 은 그 사이 표가 바뀐 드문 경우(넘김).
pub fn run(a: Args, con: &mut Connection, state: &Path, who: &Who) -> anyhow::Result<Option<Out>> {
    if let Err(o) = contacts::check_pin(con, &a.pin) {
        return Ok(Some(o));
    }
    let Some(d) = districts(con, state)? else {
        return Ok(None);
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
            return Ok(Some(detail(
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
            return Ok(None);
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
        let Some(ps) = people(&tx, state, rid)? else {
            return Ok(None);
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
    Ok(Some(match out {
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
