//! 현장 링크 페이지의 쓰기(`POST /r/{token}` · `/seen` · `/stamp` · `/note` · `/join` · `/leave`) — 쓰기 스위치(`GN_WRITE=1`) 뒤.
//!
//! auth.OPEN('/r/') 이라 파이썬 판 문은 Origin 검사뿐이고 반복 제한(RATE)도 없다 — write.rs 문이 그대로 한다.
//! 본문은 FastAPI `body: dict` 가 아니라 reply._json(`json.loads(raw)` — Content-Type 을 보지 않고, dict 가 아니면 `{}`).
//! DB 의 duty_link · duty_person · duty_log 만 쓴다(파이썬 판 reply 는 이 표를 기억하지 않는다 — 매번 읽는다).
//!
//! 사진(`photo`)은 사진 스위치(`GN_REPLY_PHOTO=1`)가 켜졌고 파이썬 판이 틀림없이 받을 꼴일 때만 Rust 가 다시 쓴다(photo.rs).
//!
//! 넘기는 것(아무것도 쓰기 전): 사진(스위치 꺼짐 · 글 아님 · photo.rs 가 못 받는 꼴) · 6MB 넘는 본문(413) · 못 읽는 JSON(400) · UTF-8 아님 · BOM · NUL ·
//! 파이썬 판과 같은 값으로 못 읽는 JSON(NaN · 짝 없는 대리 글자 · 16자리 넘는 수) · `str()` 이 파이썬 표기인 값(소수 · 묶음) ·
//! `id` 가 참거짓 · 소수(`1 == True`) · 번호에 ASCII 밖 숫자(`\d`) · 글 아닌 칸 · 파이썬 csv 와 같게 못 읽는 연락처 파일.

use std::path::Path;

use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::json;

use super::{MAX_PEOPLE, STAMPS, current, mobile, now_s, person, text};
use crate::{
    pyjson::{self, Dict, PyVal, get, head, str_or_empty, strip},
    write::{Out, detail, ok},
};

/// 파이썬 판 reply.MAX_BODY
const MAX_BODY: usize = 6 * 1024 * 1024;
/// 파이썬 판 reply.ACTIONS(예전 회신 화면)
const ACTIONS: [&str; 4] = ["done", "doing", "not", "na"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Post {
    Answer,
    Seen,
    Stamp,
    Note,
    Join,
    Leave,
}

fn split(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/r/")?;
    let (tok, tail) = rest.split_once('/').unwrap_or((rest, ""));
    (!tok.is_empty()).then_some((tok, tail))
}

/// `POST /r/…` 중 옮긴 것
pub fn route(path: &str) -> Option<Post> {
    Some(match split(path)?.1 {
        "" => Post::Answer,
        "seen" => Post::Seen,
        "stamp" => Post::Stamp,
        "note" => Post::Note,
        "join" => Post::Join,
        "leave" => Post::Leave,
        _ => return None,
    })
}

pub struct Args {
    post: Post,
    token: String,
    d: Dict,
}

/// reply._json — 파이썬 판과 같은 dict 로 읽힐 때만(못 읽는 본문 · 413 은 파이썬 판이 답한다)
pub fn parse(post: Post, path: &str, body: &[u8]) -> Option<Args> {
    let token = split(path)?.0.to_owned();
    if post == Post::Seen {
        // page_seen 은 본문을 읽지 않는다
        return Some(Args {
            post,
            token,
            d: Dict::new(),
        });
    }
    // bytes 의 json.loads 는 BOM · UTF-16/32(NUL 꼴)을 알아서 푼다 — 그런 본문은 넘긴다
    if body.len() > MAX_BODY || body.contains(&0) || body.starts_with(b"\xef\xbb\xbf") {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    let d = match pyjson::loads(text)? {
        PyVal::Dict(d) => d,
        _ => Dict::new(),
    };
    Some(Args { post, token, d })
}

/// `p["id"] == body.get("id")`(p["id"] 는 정수) — 같을 수 있는 정수, 결코 같지 않음(None), 넘김(Err: 참거짓 · 소수)
fn id_of(v: Option<&PyVal>) -> Result<Option<i64>, ()> {
    match v {
        Some(PyVal::Int(i)) => Ok(Some(*i)),
        Some(PyVal::Bool(_) | PyVal::Float(_)) => Err(()),
        _ => Ok(None),
    }
}

/// `str(body.get(k) or "")` — 파이썬 표기가 필요한 값이면 None
fn s(d: &Dict, k: &str) -> Option<String> {
    str_or_empty(get(d, k))
}

fn truthy(d: &Dict, k: &str) -> bool {
    get(d, k).is_some_and(PyVal::truthy)
}

/// 파이썬 판 _plain — 꺾쇠 · 따옴표 · 제어 문자를 빼고 strip
fn plain(v: &str) -> String {
    let kept: String = v
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '<' | '>' | '"' | '\'' | '`' | '&' | '\0'..='\x1f' | '\x7f'
            )
        })
        .collect();
    strip(&kept).to_owned()
}

/// 지구 링크 → 지역ID. Some(None) = 없는 링크(404), None = 글 아닌 칸(넘김)
fn link(con: &Connection, token: &str) -> rusqlite::Result<Option<Option<String>>> {
    let got = con
        .prepare_cached("SELECT rid FROM duty_link WHERE token=?1")?
        .query_map([token], |r| Ok(text(r.get_ref(0)?)))?
        .next()
        .transpose()?;
    Ok(match got {
        None => Some(None),
        Some(Some(rid)) => Some(Some(rid)),
        Some(None) => None,
    })
}

/// 파이썬 판 _actor — 이 휴대폰에서 등록한 담당(id) → 받는 사람 자리(p) → '담당자'
fn actor(con: &Connection, rid: &str, d: &Dict, state: &Path) -> rusqlite::Result<Option<String>> {
    let Ok(id) = id_of(get(d, "id")) else {
        return Ok(None);
    };
    let Some(now) = current(con, rid)? else {
        return Ok(None);
    };
    if let Some(p) = id.and_then(|i| now.iter().find(|p| p.id == i)) {
        let w = p.who();
        return Ok(Some(if w.is_empty() { "담당자".into() } else { w }));
    }
    let Some(pk) = s(d, "p") else {
        return Ok(None);
    };
    Ok(
        person(con, rid, &pk, state)?.map(|p| match p.map(|p| p.who()) {
            Some(w) if !w.is_empty() => w,
            _ => "담당자".into(),
        }),
    )
}

/// 한 번 — None 은 넘김(아무것도 쓰지 않았다). 200 이 아니면 되돌린다(파이썬 판 db.tx 안의 HTTPException).
pub fn run(a: Args, con: &mut Connection, state: &Path) -> anyhow::Result<Option<Out>> {
    // 사진은 쓰기 잠금 전에 풀고 다시 쓴다(무거운 셈) — 받을 수 없는 꼴이면 아무것도 하지 않고 넘긴다
    let photo = match a.post {
        Post::Note | Post::Answer => match photo(&a.d) {
            Ok(p) => p,
            Err(()) => return Ok(None),
        },
        _ => None,
    };
    let tx = con.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let got = match a.post {
        Post::Seen => seen(&tx, &a.token)?,
        Post::Stamp => stamp(&tx, &a.token, &a.d, state)?,
        Post::Note => note(&tx, &a.token, &a.d, state, photo.as_deref())?,
        Post::Join => join(&tx, &a.token, &a.d, state)?,
        Post::Leave => leave(&tx, &a.token, &a.d)?,
        Post::Answer => answer(&tx, &a.token, &a.d, state, photo.as_deref())?,
    };
    match got {
        Some(Ok(v)) => {
            tx.commit()?;
            Ok(Some(ok(&v)))
        }
        // 오류 답 — 쓴 것(교대 표시 등)은 되돌린다
        Some(Err(o)) => Ok(Some(o)),
        None => Ok(None),
    }
}

type Got = Option<Result<serde_json::Value, Out>>;

/// `body.get("photo")` — 거짓이면 Ok(None), 다시 쓴 JPEG 면 Ok(Some), 그 밖(스위치 꺼짐 · 글 아님 · 못 받는 꼴)은 Err(넘김)
fn photo(d: &Dict) -> Result<Option<Vec<u8>>, ()> {
    match get(d, "photo") {
        // 파이썬 판 없이(GN_NO_PYTHON) — 넘기던 꼴도 Rust 가: 받을 수 있으면 다시 쓰고, 못 읽으면 빈 바이트(400 '사진을 읽지 못했습니다' 표시)
        Some(v) if v.truthy() && crate::nopy::on() => Ok(Some(match v {
            PyVal::Str(url) => super::photo::prepare_lenient(url).unwrap_or_default(),
            _ => Vec::new(),
        })),
        Some(v) if v.truthy() => match v {
            PyVal::Str(url) if super::photo::SWITCH.get().is_some() => {
                super::photo::prepare(url).map(Some).ok_or(())
            }
            _ => Err(()),
        },
        _ => Ok(None),
    }
}

/// 파이썬 판 `_photo` 의 저장 — `<state>/replies/<기록 번호>.jpg` 를 쓰고 그 줄의 photo 칸. 실패는 Err(되돌리고 넘긴다)
fn save_photo(con: &Connection, state: &Path, lid: i64, jpeg: &[u8]) -> anyhow::Result<()> {
    let dir = state.join("replies");
    std::fs::create_dir_all(&dir)?;
    let name = format!("{lid}.jpg");
    std::fs::write(dir.join(&name), jpeg)?;
    con.execute(
        "UPDATE duty_log SET photo=?1 WHERE id=?2",
        params![name, lid],
    )?;
    Ok(())
}

/// 파이썬 판 _photo 의 400(파이썬 판 없이 — 그 줄은 되돌린다)
fn bad_photo() -> Out {
    detail(400, "사진을 읽지 못했습니다")
}

fn not_found() -> Got {
    Some(Err(detail(404, "없는 링크입니다")))
}

fn log(con: &Connection, rid: &str, kind: &str, who: &str, memo: &str) -> rusqlite::Result<i64> {
    con.execute(
        "INSERT INTO duty_log(rid, at, kind, who, memo) VALUES(?1,?2,?3,?4,?5)",
        params![rid, now_s(), kind, who, memo],
    )?;
    Ok(con.last_insert_rowid())
}

/// 파이썬 판 reply.seen — 마지막 요청 뒤 처음 열면 '열람' 한 줄
fn seen(con: &Connection, token: &str) -> rusqlite::Result<Got> {
    let Some(rid) = link(con, token)? else {
        return Ok(None);
    };
    let Some(rid) = rid else {
        return Ok(not_found());
    };
    let last = con
        .prepare_cached(
            "SELECT kind FROM duty_log WHERE rid=?1 AND kind IN ('ask', 'view') ORDER BY id DESC LIMIT 1",
        )?
        .query_map([&rid], |r| Ok(text(r.get_ref(0)?)))?
        .next()
        .transpose()?;
    if last == Some(Some("ask".into())) {
        log(con, &rid, "view", "", "")?;
        return Ok(Some(Ok(json!({"ok": true, "new": true}))));
    }
    Ok(Some(Ok(json!({"ok": true, "new": false}))))
}

/// 파이썬 판 reply.stamp — 단계 단추 한 번 = 한 줄
fn stamp(con: &Connection, token: &str, d: &Dict, state: &Path) -> rusqlite::Result<Got> {
    let step = match get(d, "step") {
        Some(PyVal::Str(st)) if STAMPS.contains(&st.as_str()) || st == "undo" => st.clone(),
        _ => return Ok(Some(Err(detail(400, "모르는 단계입니다")))),
    };
    let Some(rid) = link(con, token)? else {
        return Ok(None);
    };
    let Some(rid) = rid else {
        return Ok(not_found());
    };
    let Some(who) = actor(con, &rid, d, state)? else {
        return Ok(None);
    };
    let at = now_s();
    con.execute(
        "INSERT INTO duty_log(rid, at, kind, who, action, more, memo) VALUES(?1,?2,'reply',?3,?4,NULL,'')",
        params![rid, at, who, step],
    )?;
    Ok(Some(Ok(json!({"ok": true, "at": at}))))
}

/// 파이썬 판 reply.note — 덧붙이는 말 · 사진(photo 는 run 이 미리 다시 쓴 것)
fn note(
    con: &Connection,
    token: &str,
    d: &Dict,
    state: &Path,
    photo: Option<&[u8]>,
) -> anyhow::Result<Got> {
    let Some(memo) = s(d, "memo") else {
        return Ok(None);
    };
    let memo = head(strip(&memo), 500).to_owned();
    if memo.is_empty() && photo.is_none() {
        return Ok(Some(Err(detail(400, "덧붙일 말이나 사진을 넣어 주세요"))));
    }
    let Some(rid) = link(con, token)? else {
        return Ok(None);
    };
    let Some(rid) = rid else {
        return Ok(not_found());
    };
    let Some(who) = actor(con, &rid, d, state)? else {
        return Ok(None);
    };
    let lid = log(con, &rid, "note", &who, &memo)?;
    if let Some(jpeg) = photo {
        if jpeg.is_empty() {
            return Ok(Some(Err(bad_photo())));
        }
        save_photo(con, state, lid, jpeg)?;
    }
    Ok(Some(Ok(json!({"ok": true}))))
}

/// 파이썬 판 reply.join — 담당 등록(지구마다 둘까지, fix 면 받는 사람 자리의 등록 담당을 교대로)
fn join(con: &Connection, token: &str, d: &Dict, state: &Path) -> rusqlite::Result<Got> {
    let (Some(rank), Some(name), Some(raw), Some(pk)) =
        (s(d, "rank"), s(d, "name"), s(d, "tel"), s(d, "p"))
    else {
        return Ok(None);
    };
    let rank = head(&plain(&rank), 20).to_owned();
    let name = head(&plain(&name), 20).to_owned();
    let raw = strip(&raw).to_owned();
    let Some(tel) = mobile(&raw) else {
        return Ok(None);
    };
    if name.is_empty() {
        return Ok(Some(Err(detail(400, "성명을 넣어 주세요"))));
    }
    if !raw.is_empty() && tel.is_empty() {
        return Ok(Some(Err(detail(
            400,
            "휴대폰 번호는 010… 로 넣거나 비워 두세요",
        ))));
    }
    let Some(rid) = link(con, token)? else {
        return Ok(None);
    };
    let Some(rid) = rid else {
        return Ok(not_found());
    };
    let Some(pp) = person(con, &rid, &pk, state)? else {
        return Ok(None);
    };
    // tel or (pp or {}).get("tel") or ""
    let tel = if tel.is_empty() {
        match pp.map(|p| p.tel()) {
            Some(None) => return Ok(None),
            Some(Some(t)) => t,
            None => String::new(),
        }
    } else {
        tel
    };
    let Some(mut now) = current(con, &rid)? else {
        return Ok(None);
    };
    let me = strip(&format!("{rank} {name}")).to_owned();
    if !tel.is_empty()
        && let Some(same) = now.iter().find(|p| p.tel == tel && p.who() == me)
    {
        return Ok(Some(Ok(json!({"id": same.id}))));
    }
    if truthy(d, "fix")
        && pk.starts_with('u')
        && let Some(i) = now.iter().position(|p| format!("u{}", p.id) == pk)
    {
        let old = now.remove(i);
        con.execute(
            "UPDATE duty_person SET until=?1 WHERE id=?2",
            params![now_s(), old.id],
        )?;
        log(con, &rid, "off", &old.who(), "")?;
    }
    if now.len() as i64 >= MAX_PEOPLE {
        return Ok(Some(Err(detail(
            409,
            &format!("담당자는 {MAX_PEOPLE}명까지입니다. 교대라면 앞 사람을 먼저 빼 주세요"),
        ))));
    }
    let at = now_s();
    con.execute(
        "INSERT INTO duty_person(rid, rank, name, tel, since) VALUES(?1,?2,?3,?4,?5)",
        params![rid, rank, name, tel, at],
    )?;
    let pid = con.last_insert_rowid();
    log(con, &rid, "on", &me, "")?;
    Ok(Some(Ok(json!({"id": pid}))))
}

/// 파이썬 판 reply.leave — 담당에서 빠짐(지난 담당으로 남는다)
fn leave(con: &Connection, token: &str, d: &Dict) -> rusqlite::Result<Got> {
    let Some(rid) = link(con, token)? else {
        return Ok(None);
    };
    let Some(rid) = rid else {
        return Ok(not_found());
    };
    let Ok(id) = id_of(get(d, "id")) else {
        return Ok(None);
    };
    let Some(now) = current(con, &rid)? else {
        return Ok(None);
    };
    let Some(p) = id.and_then(|i| now.iter().find(|p| p.id == i)) else {
        return Ok(Some(Err(detail(404, "지금 담당자가 아닙니다"))));
    };
    let at = now_s();
    con.execute(
        "UPDATE duty_person SET until=?1 WHERE id=?2",
        params![at, p.id],
    )?;
    log(con, &rid, "off", &p.who(), "")?;
    Ok(Some(Ok(json!({"ok": true}))))
}

/// 파이썬 판 reply.answer — 예전 회신 화면(조치 여부 + 추가 배치, 등록한 담당만, 사진은 run 이 미리 다시 쓴 것)
fn answer(
    con: &Connection,
    token: &str,
    d: &Dict,
    state: &Path,
    photo: Option<&[u8]>,
) -> anyhow::Result<Got> {
    let action = match get(d, "action") {
        Some(PyVal::Str(x)) if ACTIONS.contains(&x.as_str()) => Some(x.clone()),
        _ => None,
    };
    let more = match get(d, "more") {
        Some(PyVal::Str(x)) if x == "yes" || x == "no" => Some(x.clone()),
        _ => None,
    };
    let (Some(action), Some(more)) = (action, more) else {
        return Ok(Some(Err(detail(
            400,
            "조치 여부와 추가 배치 필요를 골라 주세요",
        ))));
    };
    let Some(memo) = s(d, "memo") else {
        return Ok(None);
    };
    let Some(rid) = link(con, token)? else {
        return Ok(None);
    };
    let Some(rid) = rid else {
        return Ok(not_found());
    };
    let Ok(id) = id_of(get(d, "id")) else {
        return Ok(None);
    };
    let Some(now) = current(con, &rid)? else {
        return Ok(None);
    };
    let Some(p) = id.and_then(|i| now.iter().find(|p| p.id == i)) else {
        return Ok(Some(Err(detail(400, "담당자로 등록한 뒤 보내 주세요"))));
    };
    con.execute(
        "INSERT INTO duty_log(rid, at, kind, who, action, more, memo) VALUES(?1,?2,'reply',?3,?4,?5,?6)",
        params![rid, now_s(), p.who(), action, more, head(strip(&memo), 500)],
    )?;
    if let Some(jpeg) = photo {
        if jpeg.is_empty() {
            return Ok(Some(Err(bad_photo()))); // 이 줄도 되돌린다(파이썬 판처럼)
        }
        // 사진이 깨졌으면 파이썬 판은 이 줄도 되돌린다 — 여기 오는 사진은 깨지지 않았다(photo.rs)
        save_photo(con, state, con.last_insert_rowid(), jpeg)?;
    }
    Ok(Some(Ok(json!({"ok": true}))))
}
