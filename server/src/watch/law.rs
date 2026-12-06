//! 법령 변경 감시 — 파이썬 판 app/lawwatch.py(check · status · run) 그대로.
//!
//! 파이썬 판에서 `RuntimeError` 로 잡히는 것(법제처 오류 · 검증 실패 · JSON 아님)은 [`Fail::Soft`] — `errors` 줄로,
//! 잡히지 않는 것(설정 꼴 · 위키 글이 UTF-8 아님 · 응답 값의 꼴이 TypeError 등)은 [`Fail::Hard`] — `law_last.err` 로.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use anyhow::bail;
use chrono::NaiveDateTime;
use rusqlite::Connection;

use super::{Resp, addr, client, fetch, need, raise_for_status, set_key, setting_raw, verify};
use crate::{
    cpyjson::{self, Val},
    db::Db,
    live::{self, py_eq},
    py,
    tide::quote_plus,
};

/// 진짜 법제처 — 파이썬 판 URLS[0]. `GN_LAW_LIVE=1` 일 때 이 글자 그대로만(두 번째 시도 http 도 진짜 주소).
pub const LIVE_URL: &str = "https://www.law.go.kr/DRF/lawSearch.do";
const LIVE_HTTP: &str = "http://www.law.go.kr/DRF/lawSearch.do";

/// 감시 종류 — 파이썬 판 SPEC
struct Spec {
    name: &'static str,
    serial: &'static str,
    promul: &'static str,
    nw: Option<u8>,
    pend: bool,
    page: &'static str,
}

fn spec(t: &str) -> Option<Spec> {
    Some(match t {
        "eflaw" => Spec {
            name: "법령명한글",
            serial: "법령일련번호",
            promul: "공포일자",
            nw: Some(3),
            pend: true,
            page: "법령",
        },
        "admrul" => Spec {
            name: "행정규칙명",
            serial: "행정규칙일련번호",
            promul: "발령일자",
            nw: None,
            pend: false,
            page: "행정규칙",
        },
        "ordin" => Spec {
            name: "자치법규명",
            serial: "자치법규일련번호",
            promul: "공포일자",
            nw: Some(3),
            pend: false,
            page: "자치법규",
        },
        _ => return None,
    })
}

/// 감시 목록 한 줄(config/law_watch.json)
struct Watch {
    name: String,
    target: String,
    org: Option<String>,
    aliases: Vec<String>,
}

impl Watch {
    /// 파이썬 판 `_key`
    fn key(&self) -> String {
        if self.target == "eflaw" {
            self.name.clone()
        } else {
            format!("{}:{}", self.target, self.name)
        }
    }
}

pub(crate) enum Fail {
    /// RuntimeError — 그 법령만 errors 줄로
    Soft(String),
    /// 잡지 않는 예외 — run 의 `law_last.err`
    Hard(String),
}

pub struct Law {
    urls: [String; 2],
    oc: Option<String>,
    verify: bool,
    watch_file: PathBuf,
    state: PathBuf,
    db: Db,
    cron: bool,
    pub live: bool,
    /// 한 번에 하나(스케줄러 · 시험 버튼)
    lock: tokio::sync::Mutex<()>,
}

impl Law {
    /// `GN_LAW=1` 이 아니면 Ok(None). 켰는데 이상하면 Err(뜨지 않는다).
    pub fn new(
        get: &impl Fn(&str) -> Option<String>,
        demo: bool,
        db: Option<Db>,
        writes: bool,
    ) -> anyhow::Result<Option<Self>> {
        if get("GN_LAW").as_deref() != Some("1") {
            return Ok(None);
        }
        let db = need("GN_LAW", demo, db, writes)?;
        let Some((url, live)) = addr(get, "GN_LAW_URL", Some("GN_LAW_LIVE"), LIVE_URL)? else {
            bail!("GN_LAW=1 인데 GN_LAW_URL 이 없다 — 기본값은 없다");
        };
        let oc = live::key(get, "GN_LAW_OC")?;
        // 오류 글의 주소에서 날것 · 인코딩 꼴이 같도록(가리기가 파이썬 판 `replace(oc, '***')` 와 같아진다)
        if oc.as_deref().is_some_and(|k| {
            !k.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c))
        }) {
            bail!("GN_LAW_OC 는 영숫자와 -._~ 만(주소 쿼리에 그대로 들어간다)");
        }
        let Some(watch_file) = get("GN_LAW_WATCH").filter(|s| !s.is_empty()) else {
            bail!("GN_LAW=1 인데 GN_LAW_WATCH(감시 목록 — 파이썬 판 config/law_watch.json)가 없다");
        };
        let cron = match get("GN_LAW_CRON").as_deref() {
            None | Some("1") => true,
            Some("0") => false,
            Some(_) => bail!("GN_LAW_CRON 은 0 또는 1"),
        };
        // 파이썬 판은 https 가 안 되면 http 로 한 번 더 — 시험(loopback)은 같은 주소에 두 번
        let urls = if live {
            [LIVE_URL.to_owned(), LIVE_HTTP.to_owned()]
        } else {
            [url.clone(), url]
        };
        Ok(Some(Self {
            urls,
            oc,
            verify: verify(get),
            watch_file: PathBuf::from(watch_file),
            state: db.state.clone(),
            db,
            cron,
            live,
            lock: tokio::sync::Mutex::new(()),
        }))
    }

    /// 파이썬 판 `bool(config.KEYS.get("LAW_OC"))`
    pub fn on(&self) -> bool {
        self.oc.is_some()
    }

    pub fn start(self: &std::sync::Arc<Self>) {
        if !self.cron {
            tracing::warn!("법령 감시 매일 일 끔(GN_LAW_CRON=0) — 시험 버튼으로만");
            return;
        }
        let me = self.clone();
        super::daily("lawwatch", self.db.clone(), 9, 10, move || {
            let me = me.clone();
            async move {
                me.run().await;
            }
        });
    }

    fn out_dir(&self) -> PathBuf {
        self.state.join("law").join("proposals")
    }

    /// 파이썬 판 status — 파일 이름이 UTF-8 이 아니면 None(파이썬 판으로).
    pub fn status(&self, con: &Connection) -> anyhow::Result<Option<Val>> {
        let last = match setting_raw(con, "law_last")? {
            Some(v @ Val::Obj(_)) => v,
            Some(v) if v.truthy() => v,
            _ => Val::Obj(Vec::new()),
        };
        let dir = self.out_dir();
        let mut names = Vec::new();
        if dir.exists() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                return Ok(None);
            };
            for e in rd {
                let e = e?;
                let Ok(n) = e.file_name().into_string() else {
                    return Ok(None);
                };
                if n.ends_with(".md") {
                    names.push(n);
                }
            }
        }
        names.sort();
        Ok(Some(cpyjson::obj([
            ("on", Val::Bool(self.on())),
            ("last", last),
            (
                "proposals",
                Val::List(names.into_iter().map(Val::Str).collect()),
            ),
        ])))
    }

    /// 파이썬 판 run — 결과 dict(키가 없으면 skipped).
    pub async fn run(&self) -> Val {
        let Some(oc) = self.oc.clone() else {
            return cpyjson::obj([("skipped", cpyjson::s("키 없음 또는 시연"))]);
        };
        let _one = self.lock.lock().await;
        let now = live::now();
        let at = now.format("%m.%d %H:%M").to_string();
        let r = self.check(&oc, now).await;
        let db = self.db.clone();
        let (last, out) = match r {
            Err(e) => {
                tracing::warn!(err = %e, "법령 감시 실패");
                let e = py::head(&e, 200).to_owned();
                (
                    cpyjson::obj([("at", cpyjson::s(&at)), ("err", cpyjson::s(&e))]),
                    cpyjson::obj([("error", cpyjson::s(&e))]),
                )
            }
            Ok(c) => {
                let names = || Val::List(c.changed.iter().map(|(n, _)| cpyjson::s(n)).collect());
                let errs =
                    |n: usize| Val::List(c.errors.iter().take(n).map(|e| cpyjson::s(e)).collect());
                let last = cpyjson::obj([
                    ("at", cpyjson::s(&at)),
                    ("checked", cpyjson::int(c.checked as i64)),
                    ("changed", names()),
                    ("errors", errs(5)),
                    ("first", Val::Bool(c.first)),
                ]);
                if !c.changed.is_empty()
                    && let Some(tg) = super::tg()
                {
                    let lines: Vec<String> = c
                        .changed
                        .iter()
                        .take(5)
                        .map(|(n, l)| format!("{n}: {}", l[0]))
                        .collect();
                    let text = format!(
                        "📜 법령 변경 감지 — {}\n위키를 고칠 제안 파일이 생겼다(법령 변경 제안). 검토 후 반영.",
                        lines.join(" · ")
                    );
                    if let Err(e) = tg.send(&text).await {
                        tracing::warn!(err = %py::head(&tg.mask(&e), 100), "법령 알림 실패");
                    }
                }
                let out = cpyjson::obj([
                    ("checked", cpyjson::int(c.checked as i64)),
                    ("errors", errs(usize::MAX)),
                    ("first", Val::Bool(c.first)),
                    ("changed", names()),
                ]);
                (last, out)
            }
        };
        let put = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            live::put_setting(&db.open_rw()?, "law_last", &last)
        })
        .await;
        if !matches!(put, Ok(Ok(()))) {
            tracing::warn!("법령 감시 — law_last 를 쓰지 못했다");
        }
        out
    }

    /// 파이썬 판 check. Err 는 잡지 않는 예외의 str.
    async fn check(&self, oc: &str, now: NaiveDateTime) -> Result<Checked, String> {
        let db = self.db.clone();
        let state = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Val>> {
            setting_raw(&db.open()?, "law_state")
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        // get_setting("law_state", {}) or {} — dict 가 아닌 참 값은 처음 `state.get` 에서 AttributeError(그 앞의 조회는 한다)
        let (mut state, odd) = match state {
            Some(Val::Obj(o)) => (o, None),
            Some(v) if v.truthy() => (Vec::new(), Some(v)),
            _ => (Vec::new(), None),
        };
        let first = state.is_empty() && odd.is_none();
        let list = self.watch_list()?;
        let cli = client(30, self.verify)?;
        let (mut changed, mut errors) = (Vec::new(), Vec::new());
        for w in &list {
            let sk = w.key();
            let new = match self.snap(&cli, oc, w).await {
                Ok(v) => v,
                Err(Fail::Soft(e)) => {
                    errors.push(e);
                    continue;
                }
                Err(Fail::Hard(e)) => return Err(e),
            };
            if !new.get("serial").is_some_and(Val::truthy)
                && !new.get("pending").is_some_and(Val::truthy)
            {
                errors.push(format!("{}: 법제처 목록에 없다(법령명 확인)", w.name));
                continue;
            }
            if let Some(v) = &odd {
                return Err(format!("'{}' object has no attribute 'get'", v.type_name()));
            }
            let old = state.iter().find(|(k, _)| *k == sk).map(|(_, v)| v.clone());
            let lines = changes(old.as_ref(), &new)?;
            if !lines.is_empty() {
                // 파이썬 판 _write 는 폴더를 먼저 만들고 인용 페이지를 찾는다
                std::fs::create_dir_all(self.out_dir()).map_err(|e| e.to_string())?;
                let cites = self.cites(w)?;
                write_proposal(&self.out_dir(), w, &lines, &cites, now)
                    .map_err(|e| e.to_string())?;
                changed.push((w.name.clone(), lines));
            }
            set_key(&mut state, &sk, new);
        }
        let db = self.db.clone();
        let v = odd.unwrap_or(Val::Obj(state));
        tokio::task::spawn_blocking(move || live::put_setting(&db.open_rw()?, "law_state", &v))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        // 파이썬 판은 목록을 한 번 더 읽어 센다
        let checked = self.watch_list()?.len();
        Ok(Checked {
            checked,
            changed,
            errors,
            first,
        })
    }

    /// 파이썬 판 watch_list — `json.loads(WATCH_FILE.read_text("utf-8"))["laws"]`.
    fn watch_list(&self) -> Result<Vec<Watch>, String> {
        let p = &self.watch_file;
        let raw = std::fs::read(p).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                format!("[Errno 2] No such file or directory: '{}'", p.display())
            }
            _ => format!("{e}"),
        })?;
        let text =
            std::str::from_utf8(&raw).map_err(|_| "감시 목록이 UTF-8 이 아니다".to_owned())?;
        let v = match cpyjson::loads(text) {
            Ok(v) => v,
            Err(cpyjson::Error::Decode(m)) => return Err(m),
            Err(cpyjson::Error::Unsupported(m)) => return Err(m.to_owned()),
        };
        let laws = match &v {
            Val::Obj(_) => v.get("laws").ok_or("'laws'")?,
            other => {
                return Err(format!(
                    "{} indices must be integers or slices, not str",
                    other.type_name()
                ));
            }
        };
        let Val::List(items) = laws else {
            return Err("감시 목록 laws 가 목록이 아니다".into());
        };
        let mut out = Vec::new();
        for w in items {
            let s = |k: &str| match w.get(k) {
                Some(Val::Str(x)) => Ok(Some(x.clone())),
                None => Ok(None),
                Some(_) => Err(format!("감시 목록의 {k} 가 글이 아니다")),
            };
            let Val::Obj(_) = w else {
                return Err("감시 목록 줄이 dict 가 아니다".into());
            };
            let name = s("name")?.ok_or("'name'")?;
            let target = s("target")?.unwrap_or_else(|| "eflaw".into());
            if spec(&target).is_none() {
                return Err(format!("'{target}'"));
            }
            let aliases = match w.get("aliases") {
                None => Vec::new(),
                Some(Val::List(l)) => l
                    .iter()
                    .map(|x| match x {
                        Val::Str(a) => Ok(a.clone()),
                        _ => Err("감시 목록의 aliases 에 글이 아닌 것".to_owned()),
                    })
                    .collect::<Result<_, _>>()?,
                Some(_) => return Err("감시 목록의 aliases 가 목록이 아니다".into()),
            };
            out.push(Watch {
                name,
                target,
                org: s("org")?,
                aliases,
            });
        }
        Ok(out)
    }

    /// 파이썬 판 _snap
    async fn snap(&self, cli: &reqwest::Client, oc: &str, w: &Watch) -> Result<Val, Fail> {
        let Some(sp) = spec(&w.target) else {
            return Err(Fail::Hard(format!("'{}'", w.target)));
        };
        let cur = self.fetch(cli, oc, w, &sp, sp.nw).await?;
        let pend = if sp.pend {
            self.fetch(cli, oc, w, &sp, Some(2)).await?
        } else {
            Vec::new()
        };
        let empty = Val::Obj(Vec::new());
        let c = cur.first().unwrap_or(&empty);
        let g = |x: &Val, k: &str| x.get(k).cloned().unwrap_or(Val::Null);
        let mut pending: Vec<String> = pend
            .iter()
            .map(|p| {
                format!(
                    "{}|{}|{}",
                    g(p, sp.serial).py_str(),
                    g(p, "시행일자").py_str(),
                    g(p, "제개정구분명").py_str()
                )
            })
            .collect();
        pending.sort();
        Ok(cpyjson::obj([
            ("serial", g(c, sp.serial)),
            ("enforce", g(c, "시행일자")),
            ("promul", g(c, sp.promul)),
            ("kind", g(c, "제개정구분명")),
            (
                "pending",
                Val::List(pending.into_iter().map(Val::Str).collect()),
            ),
        ]))
    }

    /// 파이썬 판 _fetch — 이름이 정확히 같은 줄들.
    async fn fetch(
        &self,
        cli: &reqwest::Client,
        oc: &str,
        w: &Watch,
        sp: &Spec,
        nw: Option<u8>,
    ) -> Result<Vec<Val>, Fail> {
        let mut q = vec![
            ("OC", oc.to_owned()),
            ("target", w.target.clone()),
            ("type", "JSON".to_owned()),
            ("query", w.name.clone()),
            ("display", "100".to_owned()),
        ];
        if let Some(n) = nw {
            q.push(("nw", n.to_string()));
        }
        let query = q
            .iter()
            .map(|(k, v)| format!("{k}={}", quote_plus(v)))
            .collect::<Vec<_>>()
            .join("&");
        let mut err = String::new();
        for base in &self.urls {
            let url = format!("{base}?{query}");
            match self.once(cli, &url, w, sp).await {
                Ok(rows) => return Ok(rows),
                Err(Fail::Soft(e)) => err = e,
                Err(hard) => return Err(hard),
            }
        }
        // 오류 글의 주소에 OC(가입 아이디)가 들어 있다
        let e = err.replace(oc, "***");
        Err(Fail::Soft(format!("{}: {}", w.name, py::head(&e, 150))))
    }

    async fn once(
        &self,
        cli: &reqwest::Client,
        url: &str,
        w: &Watch,
        sp: &Spec,
    ) -> Result<Vec<Val>, Fail> {
        let r: Resp = fetch(cli.get(url), true).await.map_err(Fail::Soft)?;
        raise_for_status(&r, url).map_err(Fail::Soft)?;
        let body = match crate::reports::loads_bytes(&r.body) {
            Ok(v) => v,
            Err(_) => {
                let t = r.text();
                let t = py::strip(py::head(&t, 120));
                return Err(Fail::Soft(if t.is_empty() {
                    "JSON 이 아닌 응답".into()
                } else {
                    t.to_owned()
                }));
            }
        };
        if let Val::Obj(_) = &body {
            let result = body.get("result").map_or(String::new(), Val::py_str);
            if result.contains("검증") {
                let msg = match body.get("msg") {
                    None => String::new(),
                    Some(Val::Str(s)) => py::head(s, 60).to_owned(),
                    Some(Val::List(l)) => Val::List(l.iter().take(60).cloned().collect()).py_str(),
                    Some(Val::Obj(_)) => return Err(Fail::Hard("slice(None, 60, None)".into())),
                    Some(v) => {
                        return Err(Fail::Hard(format!(
                            "'{}' object is not subscriptable",
                            v.type_name()
                        )));
                    }
                };
                return Err(Fail::Soft(format!(
                    "법제처 사용자 검증 실패 — 이 서버의 IP · 도메인을 법제처 OPEN API 에 등록해야 한다({msg})"
                )));
            }
        }
        let org = w.org.clone().unwrap_or_default();
        let mut out = Vec::new();
        for x in rows(&body, sp.name) {
            if !matches!(x.get(sp.name), Some(Val::Str(n)) if *n == w.name) {
                continue;
            }
            let hit = match x.get("지자체기관명") {
                None => true, // 기본값이 org 그대로 — `org in org`
                Some(Val::Str(s)) => s.contains(&org),
                Some(Val::List(l)) => l.iter().any(|i| py_eq(i, &Val::Str(org.clone()))),
                Some(Val::Obj(o)) => o.iter().any(|(k, _)| *k == org),
                Some(v) => {
                    return Err(Fail::Hard(format!(
                        "argument of type '{}' is not iterable",
                        v.type_name()
                    )));
                }
            };
            if hit {
                out.push(x.clone());
            }
        }
        Ok(out)
    }

    /// 파이썬 판 _cites — 위키에서 이 법령을 인용하는 페이지(.md 뗀 이름). 위키 폴더 고르기는 ai.wiki() 와 같게.
    fn cites(&self, w: &Watch) -> Result<Vec<String>, String> {
        let con = self.db.open().map_err(|e| e.to_string())?;
        let Some(root) = wiki_root(&con) else {
            return Ok(Vec::new());
        };
        let mut files = Vec::new();
        walk(&root, &mut Vec::new(), &mut files)?;
        files.sort();
        let keys: Vec<&str> = std::iter::once(w.name.as_str())
            .chain(w.aliases.iter().map(String::as_str))
            .collect();
        let mut hit = Vec::new();
        for parts in files {
            if parts.first().is_some_and(|p| p == "raw") {
                continue;
            }
            let p = parts.iter().fold(root.clone(), |a, b| a.join(b));
            let Ok(raw) = std::fs::read(&p) else {
                continue; // OSError(폴더 · 깨진 바로가기 · 권한)
            };
            let t = match std::str::from_utf8(&raw) {
                Ok(t) => t,
                // UnicodeDecodeError 는 파이썬 판이 잡지 않는다
                Err(_) => return Err(format!("위키 글이 UTF-8 이 아니다: {}", parts.join("/"))),
            };
            if keys.iter().any(|k| t.contains(k)) {
                let name = parts.last().cloned().unwrap_or_default();
                hit.push(stem(&name).to_owned());
            }
        }
        Ok(hit)
    }
}

pub(crate) struct Checked {
    checked: usize,
    changed: Vec<(String, Vec<String>)>,
    errors: Vec<String>,
    first: bool,
}

/// 파이썬 판 _rows — 이름 필드를 가진 dict 들(어디에 있든)
fn rows<'a>(v: &'a Val, field: &str) -> Vec<&'a Val> {
    match v {
        Val::Obj(o) => {
            if o.iter().any(|(k, _)| k == field) {
                vec![v]
            } else {
                o.iter().flat_map(|(_, x)| rows(x, field)).collect()
            }
        }
        Val::List(l) => l.iter().flat_map(|x| rows(x, field)).collect(),
        _ => Vec::new(),
    }
}

/// 파이썬 판 _changes — 이전 기억이 없으면 빈 목록.
fn changes(old: Option<&Val>, new: &Val) -> Result<Vec<String>, String> {
    let Some(old) = old else {
        return Ok(Vec::new());
    };
    if matches!(old, Val::Null) {
        return Ok(Vec::new());
    }
    let Val::Obj(_) = old else {
        return Err(format!(
            "'{}' object has no attribute 'get'",
            old.type_name()
        ));
    };
    let og = |k: &str| old.get(k).cloned().unwrap_or(Val::Null);
    let ng = |k: &str| new.get(k).cloned().unwrap_or(Val::Null);
    let mut out = Vec::new();
    if !(py_eq(&og("serial"), &ng("serial")) && py_eq(&og("enforce"), &ng("enforce"))) {
        out.push(format!(
            "현행 변경 — 시행일 {} → {} (공포 {}, {})",
            og("enforce").py_str(),
            ng("enforce").py_str(),
            ng("promul").py_str(),
            ng("kind").py_str()
        ));
    }
    let new_p: Vec<String> = match ng("pending") {
        Val::List(l) => l.iter().map(Val::py_str).collect(),
        _ => Vec::new(),
    };
    let old_p = og("pending");
    let had: HashSet<String> = match &old_p {
        v if !v.truthy() => HashSet::new(),
        Val::List(l) => {
            let mut s = HashSet::new();
            for x in l {
                match x {
                    Val::Str(t) => {
                        s.insert(t.clone());
                    }
                    Val::List(_) | Val::Obj(_) => {
                        return Err(format!("unhashable type: '{}'", x.type_name()));
                    }
                    // 글이 아닌 것은 새 글과 같을 일이 없다
                    _ => {}
                }
            }
            s
        }
        Val::Str(t) => t.chars().map(String::from).collect(),
        Val::Obj(o) => o.iter().map(|(k, _)| k.clone()).collect(),
        v => return Err(format!("'{}' object is not iterable", v.type_name())),
    };
    let mut fresh: Vec<String> = new_p
        .into_iter()
        .filter(|p| !had.contains(p))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    fresh.sort();
    for p in fresh {
        let mut f: Vec<&str> = p.split('|').collect();
        f.extend(["", ""]);
        out.push(format!(
            "시행예정 개정 공포 — 시행일 {} ({}, 법령일련번호 {})",
            f[1], f[2], f[0]
        ));
    }
    Ok(out)
}

/// 파이썬 `Path(f).stem`
fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

/// `re.sub(r'[^0-9A-Za-z가-힣]+', '_', name)`
fn safe_name(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || ('가'..='힣').contains(&c) {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push('_');
            gap = true;
        }
    }
    out
}

/// 파이썬 `urllib.parse.quote(name)`(safe='/')
fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 파이썬 판 _write — 같은 날 같은 법령이면 덮어쓴다.
fn write_proposal(
    dir: &Path,
    w: &Watch,
    lines: &[String],
    cites: &[String],
    now: NaiveDateTime,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let day = now.format("%Y-%m-%d").to_string();
    let f = dir.join(format!("{day}-{}.md", safe_name(&w.name)));
    let page = spec(&w.target).map_or("", |s| s.page);
    let mut t: Vec<String> = vec![
        "---".into(),
        "type: 제안".into(),
        "status: 검토대기".into(),
        format!("법령: {}", w.name),
        format!("종류: {page}"),
        format!("감지일: {day}"),
        "---".into(),
        format!("# 법령 변경 감지 — {}", w.name),
        String::new(),
    ];
    t.extend(lines.iter().map(|x| format!("- {x}")));
    t.push(String::new());
    t.push("## 위키에서 이 법령을 인용하는 페이지".into());
    if cites.is_empty() {
        t.push("- (찾지 못함)".into());
    } else {
        t.extend(cites.iter().map(|c| format!("- [[{c}]]")));
    }
    t.push(String::new());
    t.push(format!(
        "## 원문\n- https://www.law.go.kr/{page}/{}",
        quote(&w.name)
    ));
    t.push(String::new());
    t.push("## 할 일".into());
    t.push("1. 원문(신구조문 대비)으로 바뀐 조문을 확인한다.".into());
    t.push("2. 위 페이지의 해당 조문 · 판본 · 기준일을 고친다(숫자는 원문에서만).".into());
    t.push("3. [[log]] 에 한 줄 적고 이 파일의 status 를 `처리됨`으로 바꾼다.".into());
    t.push(String::new());
    std::fs::write(&f, t.join("\n"))?;
    Ok(f)
}

/// 파이썬 판 ai.wiki() — DB 설정 `ai_wiki`(글을 strip) > GN_WIKI > 기본(GN_WIKI_DEFAULT). 상대 경로 · 못 읽으면 None(인용 없음).
fn wiki_root(con: &Connection) -> Option<PathBuf> {
    let v = match crate::live::setting_val(con, "ai_wiki") {
        Ok(Some(v)) if v.truthy() => py::strip(&v.py_str()).to_owned(),
        Ok(_) => String::new(),
        Err(_) => String::new(),
    };
    let pick = if v.is_empty() {
        std::env::var("GN_WIKI")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("GN_WIKI_DEFAULT")
                    .ok()
                    .filter(|s| !s.is_empty())
            })?
    } else {
        v
    };
    let p = PathBuf::from(pick);
    p.is_absolute().then_some(p)
}

/// `root.rglob("*.md")` — 바로가기 폴더로는 내려가지 않는다(3.13). 이름이 UTF-8 이 아니면 Err(파이썬 판은 쓸 때 멈춘다).
fn walk(dir: &Path, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) -> Result<(), String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for e in rd.flatten() {
        let Ok(name) = e.file_name().into_string() else {
            return Err("위키 파일 이름이 UTF-8 이 아니다".into());
        };
        let Ok(ft) = e.file_type() else { continue };
        at.push(name.clone());
        if name.ends_with(".md") {
            out.push(at.clone());
        }
        if ft.is_dir() {
            walk(&e.path(), at, out)?;
        }
        at.pop();
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn safe_names_like_python_re() {
        // re.sub(r'[^0-9A-Za-z가-힣]+', '_', x) 로 잰 값
        assert_eq!(
            safe_name("재난 및 안전관리 기본법"),
            "재난_및_안전관리_기본법"
        );
        assert_eq!(safe_name("풍수해ㆍ지진재해보험법"), "풍수해_지진재해보험법");
        assert_eq!(safe_name("a--b..c"), "a_b_c");
        assert_eq!(safe_name("①법 (2)"), "_법_2_");
        assert_eq!(quote("재난 a/b"), "%EC%9E%AC%EB%82%9C%20a/b");
        assert_eq!(stem("a.b.md"), "a.b");
        assert_eq!(stem(".md"), ".md");
    }

    #[test]
    fn changes_like_python() {
        let new = cpyjson::loads(
            r#"{"serial": "2", "enforce": "20270101", "promul": "20261201", "kind": "일부개정", "pending": ["9|20270301|타법개정", "8|20270201|일부개정"]}"#,
        )
        .unwrap();
        assert!(changes(None, &new).unwrap().is_empty());
        let old = cpyjson::loads(
            r#"{"serial": "1", "enforce": "20260101", "pending": ["8|20270201|일부개정"]}"#,
        )
        .unwrap();
        assert_eq!(
            changes(Some(&old), &new).unwrap(),
            vec![
                "현행 변경 — 시행일 20260101 → 20270101 (공포 20261201, 일부개정)".to_owned(),
                "시행예정 개정 공포 — 시행일 20270301 (타법개정, 법령일련번호 9)".to_owned(),
            ]
        );
        // 숫자 1 과 글 "1" 은 다르다 · 1 과 1.0 은 같다
        let o2 = cpyjson::loads(r#"{"serial": 2.0, "enforce": "20270101"}"#).unwrap();
        let n2 = cpyjson::loads(r#"{"serial": 2, "enforce": "20270101", "promul": null, "kind": null, "pending": ["x"]}"#).unwrap();
        assert_eq!(
            changes(Some(&o2), &n2).unwrap(),
            vec!["시행예정 개정 공포 — 시행일  (, 법령일련번호 x)".to_owned()]
        );
    }
}
