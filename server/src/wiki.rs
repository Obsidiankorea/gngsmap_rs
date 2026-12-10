//! AI · 위키 읽기 — 위키 폴더 스위치(`GN_AI_WIKI=1`, **기본 꺼짐**) 뒤.
//!
//! 파이썬 판은 위키 폴더를 DB 설정 `ai_wiki` > 그 프로세스의 `GN_WIKI` > 설치 경로 · 홈으로 고른다(`ai.wiki_source`).
//! Rust 는 파이썬 판의 환경을 볼 수 없으므로 **운영자가 같은 폴더를 같은 경로로 두 컨테이너에 붙이고**(Rust 는 읽기 전용)
//! Rust 의 `GN_WIKI` 를 파이썬 판의 `GN_WIKI` 와 같은 글로 둔다고 약속할 때만 켠다. 그래도 아래면 파이썬 판으로 넘긴다:
//!
//! - DB 설정 `ai_wiki` 가 비어 있지 않음(파이썬 판이 다른 폴더를 읽는다)
//! - 폴더 안에 바로가기(symlink) · `.md` 로 끝나는 폴더 · 점으로 시작하는 `.md` · UTF-8 아닌 이름 · 못 여는 폴더가 있음
//!   (파이썬 `rglob` 판마다의 갈래 — 짐작하지 않는다)
//! - 판정값 CSV 가 없거나 막 바뀜(`rules`) — 파이썬 판 5초 기억
//! - `/api/wiki/page` · `src`: 파이썬 판은 위키 목록(`aireport._index`)을 **비울 때까지** 기억한다. Rust 가 넘긴
//!   `POST /api/ai/wiki/reset` 이 200 으로 끝난 뒤로 폴더가 한 번도 바뀌지 않았을 때만(모든 폴더 · 그 글의 ctime 이 그 앞) 답한다.
//!
//! 경로: GET `/api/ai/rules` · `/api/ai/ladder-list` · `/api/ai/sigunstage` · `/api/settings/ai-wiki` · `/api/wiki/page` · `/api/wiki/src`
//! (+ 상황판단 묶음 `/api/ai/situation` · `watch` · `report` — `situation.rs`).

// 상황판단(`situation`)이 부른다
/// 산사태 단계별 해야 할 일(위키 글 읽기) — `/api/ai/landslide-guide` · 판정의 위기경보 비율
pub(crate) mod guide;
#[allow(dead_code)]
pub(crate) mod lookup;
pub(crate) mod rules;
pub(crate) mod stage;

use std::{
    net::SocketAddr,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use anyhow::bail;
use axum::{
    Extension, Router,
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::Response,
    routing::any,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower_http::compression::{CompressionLayer, Predicate, predicate::SizeAbove};

use crate::{
    AppState,
    cpyjson::{self, Val},
    ported, proxy,
    pyjson::strip,
    pyval::query_one,
    setting,
};
use rules::{Rules, ctime as file_ctime};

/// 비운 시각과 폴더 ctime 사이 여유(파일 시스템 시각 거칠기 · 시계)
const MARGIN: Duration = Duration::from_secs(2);

pub struct Wiki {
    /// 파이썬 판 GN_WIKI 와 같은 글(두 컨테이너에 같은 경로로 붙인 폴더)
    root: PathBuf,
    /// 파이썬 판 ai.DEFAULT_WIKI(그 프로세스의 설치 경로 · 홈으로 정해진다) — 없으면 `/api/settings/ai-wiki` 는 넘긴다
    default: Option<String>,
    /// Rust 가 넘긴 `POST /api/ai/wiki/reset` 이 200 으로 끝난 것 중 가장 늦게 보낸 시각
    reset: Mutex<Option<SystemTime>>,
    /// 판정값 CSV 가 이보다 새로 바뀌었으면 넘긴다(`rules::FRESH`) · 비운 시각과 ctime 사이 여유(`MARGIN`) — 시험만 줄인다
    fresh: Duration,
    margin: Duration,
}

impl Wiki {
    pub fn from_env() -> anyhow::Result<Option<Arc<Self>>> {
        Self::new(|k| std::env::var(k).ok())
    }

    pub fn new(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<Arc<Self>>> {
        if get("GN_AI_WIKI").as_deref() != Some("1") {
            return Ok(None);
        }
        let Some(root) = get("GN_WIKI").filter(|s| !s.is_empty()) else {
            bail!(
                "GN_AI_WIKI=1 인데 GN_WIKI 가 없다 — 파이썬 판 GN_WIKI 와 같은 글(같은 폴더를 같은 경로로 붙인 것)"
            );
        };
        if !normal_abs(&root) {
            bail!(
                "GN_WIKI 는 정리된 절대 경로여야 한다(끝 / · // · . · .. 없이) — 파이썬 str(Path(..)) 과 같은 글: {root}"
            );
        }
        let default = get("GN_WIKI_DEFAULT").filter(|s| !s.is_empty());
        Ok(Some(Arc::new(Self {
            root: PathBuf::from(root),
            default,
            reset: Mutex::new(None),
            fresh: rules::FRESH,
            margin: MARGIN,
        })))
    }

    /// 파이썬 판이 지금 이 폴더(GN_WIKI)를 읽는가 — DB 설정 `ai_wiki` 가 비어 있어야(`str(v or "").strip()` 이 빈 글).
    pub(crate) fn same_folder(con: &Connection) -> rusqlite::Result<bool> {
        // 파이썬 판 없이(GN_NO_PYTHON) — 폴더는 GN_WIKI 하나(DB 설정 `ai_wiki` 는 파이썬 판만 읽던 값 — 보지 않는다)
        if crate::nopy::on() {
            return Ok(true);
        }
        Ok(match setting::raw(con, "ai_wiki")? {
            None => false,
            Some(setting::Stored::Missing) => true,
            Some(setting::Stored::Text(s)) => match cpyjson::loads(&s) {
                Err(cpyjson::Error::Decode(_)) => true, // 못 읽으면 기본값 ""
                Err(cpyjson::Error::Unsupported(_)) => false,
                Ok(Val::Str(t)) => strip(&t).is_empty(),
                Ok(v) => !v.truthy(),
            },
        })
    }

    /// 위키 뿌리(파이썬 판 GN_WIKI 와 같은 글)
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// 위키 `tools/lookup.py` 가 옮긴 판이고 파이썬 판이 비운 뒤로 그 판을 쓰고 있다(`lookup::Code::check`)
    pub(crate) fn lookup_ready(&self) -> bool {
        lookup::Code::check(&self.root, self.reset_at(), self.margin)
    }

    /// `t`(폴더 · 글의 ctime)가 Rust 가 넘긴 마지막 비우기보다 앞인가(여유 포함) — 그 뒤 파이썬 판 위키 기억은 지금 폴더와 같다
    pub(crate) fn before_reset(&self, t: SystemTime) -> bool {
        // 파이썬 판 없이 — 견줄 위키 목록 기억이 없다(Rust 는 요청마다 읽는다)
        if crate::nopy::on() {
            return true;
        }
        self.reset_at().is_some_and(|r| t + self.margin < r)
    }

    fn reset_at(&self) -> Option<SystemTime> {
        *self
            .reset
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// `/a/b` 꼴 — 파이썬 `str(Path(s)) == s` 인 절대 경로(뿌리 `/` 하나만은 받지 않는다).
fn normal_abs(s: &str) -> bool {
    s.starts_with('/')
        && !s.starts_with("//")
        && s.len() > 1
        && !s.ends_with('/')
        && s[1..]
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

// ── 폴더 훑기(파이썬 `Path.rglob("*.md")` 중 판마다 같은 것만) ─────────────

struct Md {
    /// 위키 뿌리에서의 상대 경로 조각
    rel: Vec<String>,
    ctime: SystemTime,
}

struct Tree {
    md: Vec<Md>,
    /// 모든 폴더(뿌리 포함) 중 가장 늦은 ctime — 이름이 들고 나면 그 폴더의 ctime 이 바뀐다
    dir_ctime: SystemTime,
}

/// None = 파이썬 판과 같은 결과를 장담 못 하는 모양(바로가기 · `.md` 폴더 · 점 `.md` · UTF-8 아닌 이름 · 못 여는 폴더 · 특수 파일).
/// 뿌리가 폴더가 아니면 빈 나무.
fn walk(root: &Path) -> Option<Tree> {
    let mut tree = Tree {
        md: Vec::new(),
        dir_ctime: SystemTime::UNIX_EPOCH,
    };
    match std::fs::metadata(root) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Some(tree),
        Err(e) if absent(&e) => return Some(tree),
        Err(_) => return None,
    }
    let mut stack = vec![(root.to_path_buf(), Vec::<String>::new())];
    while let Some((dir, rel)) = stack.pop() {
        let meta = std::fs::metadata(&dir).ok()?;
        tree.dir_ctime = tree.dir_ctime.max(file_ctime(&meta).ok()?);
        for ent in std::fs::read_dir(&dir).ok()? {
            let ent = ent.ok()?;
            let name = ent.file_name().into_string().ok()?;
            let ft = ent.file_type().ok()?;
            let is_md = name.ends_with(".md");
            let mut sub = rel.clone();
            sub.push(name.clone());
            if ft.is_dir() {
                if is_md {
                    return None;
                }
                stack.push((ent.path(), sub));
            } else if ft.is_file() {
                if is_md {
                    if name.starts_with('.') {
                        return None;
                    }
                    let m = ent.metadata().ok()?;
                    tree.md.push(Md {
                        rel: sub,
                        ctime: file_ctime(&m).ok()?,
                    });
                }
            } else {
                return None;
            }
        }
    }
    Some(tree)
}

/// 파이썬 `Path.exists()` 가 조용히 거짓으로 보는 오류(ENOENT · ENOTDIR · EBADF · ELOOP)
fn absent(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(2 | 20 | 9 | 40))
}

/// `Path.exists()` · `is_dir()` — 그 밖의 오류는 None(넘김)
pub(crate) fn exists(p: &Path) -> Option<bool> {
    match std::fs::metadata(p) {
        Ok(_) => Some(true),
        Err(e) if absent(&e) => Some(false),
        Err(_) => None,
    }
}

fn root_parts(root: &Path) -> Vec<String> {
    root.components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str().map(str::to_owned),
            _ => None,
        })
        .collect()
}

/// ai.wiki_check(path)
pub(crate) fn wiki_check(root: &Path) -> Option<Value> {
    let is_dir = match std::fs::metadata(root) {
        Ok(m) => m.is_dir(),
        Err(e) if absent(&e) => false,
        Err(_) => return None,
    };
    let md = if is_dir {
        let tree = walk(root)?;
        let parts = root_parts(root);
        let hidden = parts.iter().any(|p| p == ".obsidian");
        if hidden {
            0
        } else {
            tree.md
                .iter()
                .filter(|m| !m.rel.iter().any(|p| p == ".obsidian"))
                .count()
        }
    } else {
        0
    };
    let lookup = exists(&root.join("tools").join("lookup.py"))?;
    let csv = exists(&root.join("data").join("인명피해 우려지역.csv"))?;
    let rules = exists(&root.join("data").join("판정값.csv"))?;
    Some(json!({
        "path": root.to_str()?, "dir": is_dir, "lookup": lookup, "csv": csv, "rules": rules,
        "md": md, "ok": is_dir && lookup && md > 0,
    }))
}

/// aireport._index().get(name) — (상대 경로 조각, 그 글 ctime, 나무). 없거나 이름이 둘 이상이면 None.
struct Found {
    rel: Vec<String>,
    ctime: SystemTime,
    dir_ctime: SystemTime,
}

enum Lookup {
    Found(Found),
    /// 목록에 없다(파이썬 판 404)
    Missing,
    /// 확실하지 않다(넘김)
    Unsure,
}

fn index_get(root: &Path, name: &str) -> Lookup {
    let Some(tree) = walk(root) else {
        return Lookup::Unsure;
    };
    const SKIP: [&str; 3] = [".obsidian", "_install", "raw"];
    if root_parts(root).iter().any(|p| SKIP.contains(&p.as_str())) {
        return Lookup::Missing;
    }
    let mut hits = tree.md.into_iter().filter(|m| {
        !m.rel.iter().any(|p| SKIP.contains(&p.as_str()))
            && m.rel
                .last()
                .and_then(|n| n.strip_suffix(".md"))
                .is_some_and(|stem| stem == name)
    });
    match (hits.next(), hits.next()) {
        (None, _) => Lookup::Missing,
        // 같은 이름이 둘 — 파이썬 판은 rglob 차례로 앞의 것(판마다 차례가 다를 수 있다). 파이썬 판 없이는 Rust 의 앞 것
        (Some(_), Some(_)) if !crate::nopy::on() => Lookup::Unsure,
        (Some(m), _) => Lookup::Found(Found {
            rel: m.rel,
            ctime: m.ctime,
            dir_ctime: tree.dir_ctime,
        }),
    }
}

/// 이름마다 위키 글 경로 — 폴더를 한 번만 훑는다(`index_get` 과 같은 거르기). 없음 · 확실하지 않음은 None
pub(crate) fn page_paths(root: &Path, names: &[&str]) -> Vec<Option<PathBuf>> {
    let Some(tree) = walk(root) else {
        return vec![None; names.len()];
    };
    const SKIP: [&str; 3] = [".obsidian", "_install", "raw"];
    if root_parts(root).iter().any(|p| SKIP.contains(&p.as_str())) {
        return vec![None; names.len()];
    }
    names
        .iter()
        .map(|name| {
            let mut hits = tree.md.iter().filter(|m| {
                !m.rel.iter().any(|p| SKIP.contains(&p.as_str()))
                    && m.rel
                        .last()
                        .and_then(|n| n.strip_suffix(".md"))
                        .is_some_and(|stem| stem == *name)
            });
            match (hits.next(), hits.next()) {
                (Some(m), None) => Some(m.rel.iter().fold(root.to_path_buf(), |p, c| p.join(c))),
                (Some(m), Some(_)) if crate::nopy::on() => {
                    Some(m.rel.iter().fold(root.to_path_buf(), |p, c| p.join(c)))
                }
                _ => None,
            }
        })
        .collect()
}

/// 파이썬 `re.search(rf"^{k}:\s*(.+)$", fm, re.M)` → `group(1).strip()`, 없으면 "".
pub(crate) fn fm_get(fm: &str, k: &str) -> String {
    let head = format!("{k}:");
    let mut at = 0;
    loop {
        let line = &fm[at..];
        if let Some(rest) = line.strip_prefix(&head) {
            // \s* 를 최대로 먹고 . 하나 이상(줄바꿈 아닌 글자)
            let ws_end = rest
                .char_indices()
                .find(|(_, c)| !py_space(*c))
                .map(|(i, _)| i);
            match ws_end {
                Some(i) => {
                    let tail = &rest[i..];
                    let end = tail.find('\n').unwrap_or(tail.len());
                    return strip(&tail[..end]).to_owned();
                }
                // 끝까지 공백 — 줄바꿈 아닌 공백이 하나라도 있으면 그 공백이 잡혀 strip 후 ""
                None if rest.chars().any(|c| c != '\n') => return String::new(),
                None => {}
            }
        }
        match fm[at..].find('\n') {
            Some(i) => at += i + 1,
            None => return String::new(),
        }
    }
}

fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// 파이썬 `read_text("utf-8")` — 보편 줄바꿈(\r\n · \r → \n). UTF-8 이 아니면 None(파이썬 판 500).
pub(crate) fn read_text(p: &Path) -> Option<String> {
    let b = std::fs::read(p).ok()?;
    let t = String::from_utf8(b).ok()?;
    Some(t.replace("\r\n", "\n").replace('\r', "\n"))
}

/// 이 요청을 Rust 가 답해도 되는가 — 위키 폴더가 파이썬 판과 같고(설정 `ai_wiki` 빈 값) 판정값을 읽을 수 있을 때.
pub(crate) fn sure_rules(w: &Wiki, con: &Connection) -> anyhow::Result<Option<Rules>> {
    if !Wiki::same_folder(con)? {
        return Ok(None);
    }
    Ok(Rules::read(&w.root, SystemTime::now(), w.fresh))
}

// ── 처리기 ──────────────────────────────────────────────────────────

/// 켠 스위치(main 이 한 번 넣는다). 비어 있으면 경로 표에 위키 경로가 없다 — 오늘처럼 fallback 이 파이썬 판으로 넘긴다.
pub static SWITCH: std::sync::OnceLock<Arc<Wiki>> = std::sync::OnceLock::new();

/// 스위치를 켰을 때 붙이는 경로들(main 의 gzip 과 같은 조건으로 누른다)
pub fn routes(w: Arc<Wiki>) -> Router<AppState> {
    let gzip = CompressionLayer::new().compress_when(
        SizeAbove::new(2000).and(tower_http::compression::predicate::NotForContentType::IMAGES),
    );
    Router::new()
        .route("/api/ai/rules", any(rules_route).layer(gzip.clone()))
        .route("/api/ai/ladder-list", any(ladder_list).layer(gzip.clone()))
        .route("/api/ai/sigunstage", any(sigunstage).layer(gzip.clone()))
        .route(
            "/api/settings/ai-wiki",
            any(settings_get).layer(gzip.clone()),
        )
        .route("/api/wiki/page", any(page).layer(gzip.clone()))
        .route("/api/wiki/src", any(src).layer(gzip.clone()))
        .route("/api/ai/wiki/reset", any(reset))
        .route(
            "/api/ai/landslide-guide",
            any(landslide_guide).layer(gzip.clone()),
        )
        .route(
            "/api/ai/situation",
            any(crate::situation::handle).layer(gzip.clone()),
        )
        .route(
            "/api/ai/watch",
            any(crate::situation::watch_handle).layer(gzip.clone()),
        )
        // 판정 — 상황판단과 같은 문(파이썬 판 GN_AI_NOCACHE 일 때만)
        .route(
            "/api/judge",
            any(crate::situation::judge).layer(gzip.clone()),
        )
        .route(
            "/r/{token}/gauge",
            any(crate::situation::judge_gauge).layer(gzip.clone()),
        )
        .route(
            "/api/ai/report",
            any(crate::situation::report_handle).layer(gzip),
        )
        .layer(Extension(w))
}

/// 쿼리가 없어야 하는 경로 — 파이썬 판은 쿼리를 보지 않지만, 깨진 쿼리 등은 그대로 넘긴다(애매함을 줄인다)
fn no_query(req: &Request) -> bool {
    req.uri().query().is_none()
}

pub async fn rules_route(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if !no_query(&req) {
        return proxy::send(&app.up, peer, req).await;
    }
    ported::read(app, peer, req, move |_, con| {
        Ok(sure_rules(&w, con)?.map(|r| ported::json(&r.to_json())))
    })
    .await
}

pub async fn ladder_list(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    if !no_query(&req) {
        return proxy::send(&app.up, peer, req).await;
    }
    ported::read(app, peer, req, move |_, con| {
        Ok(sure_rules(&w, con)?.map(|r| ported::json(&rules::ladder_list(&r))))
    })
    .await
}

pub async fn sigunstage(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // PUT(사람이 바꾸기)은 파이썬 판 — 위키 · 보고 기억을 비운다
    if !no_query(&req) {
        return proxy::send(&app.up, peer, req).await;
    }
    ported::read(app, peer, req, move |_, con| {
        let Some(r) = sure_rules(&w, con)? else {
            return Ok(None);
        };
        // 파이썬 판 datetime.now() — 이 컴퓨터 시계(GN_NOW 가 아니다)
        let now = chrono::Local::now().naive_local();
        Ok(stage::sigun_stages(con, &r, now)?.map(|v| ported::json(&v)))
    })
    .await
}

/// GET /api/ai/landslide-guide — 산사태 단계별 해야 할 일(위키 글에서만, 없으면 빈 목록 — 실패하지 않는다). 새 경로라 파이썬 판에 넘기지 않는다
pub async fn landslide_guide(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |_, _| {
        Ok(Some(ported::json(&guide::guide(&w.root))))
    })
    .await
}

pub async fn settings_get(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // PUT(폴더 바꾸기)은 파이썬 판 — 그 PC 에서만 받는다. 파이썬 판 없이는 기본 폴더를 몰라도 null 로 답한다
    if (w.default.is_none() && !crate::nopy::on()) || !no_query(&req) {
        return proxy::send(&app.up, peer, req).await;
    }
    ported::read(app, peer, req, move |_, con| {
        if !Wiki::same_folder(con)? {
            return Ok(None);
        }
        let Some(Value::Object(mut chk)) = wiki_check(&w.root) else {
            return Ok(None);
        };
        chk.insert("source".into(), "환경변수".into());
        chk.insert("default".into(), w.default.clone().into());
        Ok(Some(ported::json(&Value::Object(chk))))
    })
    .await
}

/// 이름 하나(`name`) — 둘 이상 · 빠짐(422) · 깨진 %XX 는 None.
fn name_param(req: &Request) -> Option<String> {
    query_one(req.uri().query(), "name")
        .flatten()
        .filter(|s| !s.contains('\u{fffd}'))
}

/// 위키 목록이 파이썬 판 기억과 같은가 — 비운 뒤로 폴더(와 그 글)가 바뀌지 않았다.
fn index_settled(w: &Wiki, f: &Found, file_too: bool) -> bool {
    // 파이썬 판 없이 — 견줄 위키 목록 기억이 없다
    if crate::nopy::on() {
        return true;
    }
    let Some(reset) = w.reset_at() else {
        return false;
    };
    let before = |t: SystemTime| t + w.margin < reset;
    before(f.dir_ctime) && (!file_too || before(f.ctime))
}

/// 파이썬 판 없이 — 위키 목록에 없는 이름(파이썬 판 HTTPException 404 글 그대로)
fn missing(name: &str) -> Response {
    let mut res = ported::json(&json!({"detail": format!("위키에 없는 문서: {name}")}));
    *res.status_mut() = StatusCode::NOT_FOUND;
    res
}

pub async fn page(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(name) = name_param(&req) else {
        return proxy::send(&app.up, peer, req).await;
    };
    ported::read(app, peer, req, move |_, con| {
        if !Wiki::same_folder(con)? {
            return Ok(None);
        }
        let f = match index_get(&w.root, &name) {
            Lookup::Found(f) => f,
            Lookup::Missing if crate::nopy::on() => return Ok(Some(missing(&name))),
            _ => return Ok(None), // 없는 이름(404)도 파이썬 판이 만든다
        };
        if !index_settled(&w, &f, true) {
            return Ok(None);
        }
        let p = f.rel.iter().fold(w.root.clone(), |p, c| p.join(c));
        let Some(t) = read_text(&p) else {
            return Ok(None);
        };
        let (fm, body) = match t.strip_prefix("---") {
            None => ("", t.as_str()),
            // t.split("---", 2) — [2] 가 없으면 IndexError(500)
            Some(rest) => match rest.split_once("---") {
                Some((fm, body)) => (fm, body),
                None => return Ok(None),
            },
        };
        let v = json!({
            "name": name, "summary": fm_get(fm, "summary"), "src": fm_get(fm, "출처"),
            "date": fm_get(fm, "기준일"), "path": f.rel.join("/"), "text": strip(body),
        });
        Ok(Some(ported::json(&v)))
    })
    .await
}

pub async fn src(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(name) = name_param(&req) else {
        return proxy::send(&app.up, peer, req).await;
    };
    ported::read(app, peer, req, move |_, con| {
        if !Wiki::same_folder(con)? {
            return Ok(None);
        }
        let f = match index_get(&w.root, &name) {
            Lookup::Found(f) => f,
            Lookup::Missing if crate::nopy::on() => return Ok(Some(missing(&name))),
            _ => return Ok(None),
        };
        if !index_settled(&w, &f, false) {
            return Ok(None);
        }
        let p = f.rel.iter().fold(w.root.clone(), |p, c| p.join(c));
        let Ok(b) = std::fs::read(&p) else {
            return Ok(None);
        };
        // decode("utf-8", "replace") — 깨진 바이트의 대체 글자 갈래는 옮기지 않았다(넘김). 파이썬 판 없이는 대체 글자로
        let text = match std::str::from_utf8(&b) {
            Ok(t) => std::borrow::Cow::Borrowed(t),
            Err(_) if crate::nopy::on() => String::from_utf8_lossy(&b),
            Err(_) => return Ok(None),
        };
        let sha: String = Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect();
        let v = json!({"name": name, "path": f.rel.join("/"), "text": text.replace("\r\n", "\n"), "sha": sha});
        let mut res = ported::json(&v);
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        Ok(Some(res))
    })
    .await
}

/// `POST /api/ai/wiki/reset` — 파이썬 판으로 넘기고, 200 이면 보낸 시각을 적는다(그 뒤 파이썬 판 위키 목록은 새로 읽힌다).
pub async fn reset(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let post = req.method() == Method::POST;
    // 파이썬 판 없이(GN_NO_PYTHON) — Rust 는 위키를 기억하지 않는다(요청마다 읽는다): 비울 것 없이 ai.wiki_check 만
    if post && crate::nopy::on() {
        crate::situation::clear_miss();
        return match wiki_check(&w.root) {
            Some(v) => ported::stamp(ported::json(&v)),
            None => proxy::send(&app.up, peer, req).await,
        };
    }
    let sent = SystemTime::now();
    let res = proxy::send(&app.up, peer, req).await;
    if post && res.status() == StatusCode::OK {
        let mut at = w
            .reset
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *at = Some(at.map_or(sent, |t| t.max(sent)));
    }
    res
}

/// 파이썬 판 없이 — `PUT /api/settings/ai-wiki`(ai.set_wiki). 서버를 켠 PC(127.0.0.1)에서만.
/// Rust 판의 위키 폴더는 환경변수 `GN_WIKI` 하나다 — 빈 값(설정 지우기)이나 그 폴더면 확인 결과로 200(쓸 것 없음),
/// 쓸 수 없는 폴더면 파이썬 판 400 글, 쓸 수 있는 다른 폴더면 400(바꾸는 길은 배포 설정).
pub async fn nopy_put(peer: SocketAddr, req: Request) -> Response {
    let detail = |code: StatusCode, m: String| {
        let mut r = ported::json(&json!({"detail": m}));
        *r.status_mut() = code;
        r
    };
    if !peer.ip().to_canonical().is_loopback() {
        return detail(
            StatusCode::FORBIDDEN,
            "위키 폴더는 서버를 켠 PC 의 화면에서만 바꿀 수 있다(서버는 환경변수 GN_WIKI)".into(),
        );
    }
    let Some(w) = SWITCH.get() else {
        return detail(
            StatusCode::SERVICE_UNAVAILABLE,
            "위키 스위치(GN_AI_WIKI)가 꺼져 있다".into(),
        );
    };
    let Ok(b) = axum::body::to_bytes(req.into_body(), 1 << 20).await else {
        return detail(StatusCode::BAD_REQUEST, "본문을 읽지 못했다".into());
    };
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&b) else {
        return detail(StatusCode::UNPROCESSABLE_ENTITY, "본문은 JSON 묶음".into());
    };
    let raw = match body.get("path") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if setting::truthy(v) => v.to_string(),
        _ => String::new(),
    };
    let path = raw.trim().trim_matches('"').to_owned();
    let root = w.root.clone();
    let got = tokio::task::spawn_blocking(move || -> Result<Value, (StatusCode, String)> {
        let bad = |why: &str, p: &str| (StatusCode::BAD_REQUEST, format!("위키로 쓸 수 없다 — {why}: {p}"));
        if path.starts_with("\\\\") || path.starts_with("//") {
            return Err(bad("폴더가 없다", &path));
        }
        if !path.is_empty() {
            let chk = wiki_check(Path::new(&path)).ok_or_else(|| bad("폴더를 다 읽지 못했다", &path))?;
            if chk["ok"] != true {
                let why = if chk["dir"] != true {
                    "폴더가 없다"
                } else if chk["lookup"] != true {
                    "tools/lookup.py 가 없다"
                } else {
                    "문서(.md)가 없다"
                };
                return Err(bad(why, &path));
            }
            let same = std::fs::canonicalize(&path).ok() == std::fs::canonicalize(&root).ok();
            if !same {
                return Err((
                    StatusCode::BAD_REQUEST,
                    format!(
                        "Rust 판은 위키 폴더를 서버 환경변수 GN_WIKI 로만 바꾼다(지금 {}) — 배포 설정에서 바꾼다: {path}",
                        root.display()
                    ),
                ));
            }
        }
        let Some(Value::Object(mut chk)) = wiki_check(&root) else {
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "위키 폴더를 읽지 못했다".into()));
        };
        chk.insert("saved".into(), json!(true));
        chk.insert("source".into(), json!("환경변수"));
        Ok(Value::Object(chk))
    })
    .await;
    match got {
        Ok(Ok(mut v)) => {
            v["default"] = json!(w.default);
            ported::json(&v)
        }
        Ok(Err((c, m))) => detail(c, m),
        Err(_) => detail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "위키 폴더를 읽지 못했다".into(),
        ),
    }
}

// ── 위키 고치기 요청(POST /api/wiki/note — 쓰기 스위치 GN_WRITE=1 도 있어야) ─────────────
//
// 위키에는 쓰지 않는다 — 파이썬 판 wikiedit.note 처럼 `state/wiki_requests/<시각>_<지문8>.json` 을 쌓는다(claude-dev 가 반영).

/// wikiedit.note 의 갈래 — 파이썬 판과 같은 답을 장담할 때만 만든다(`note_plan`).
/// PUT /api/ai/sigunstage(쓰기 스위치 · 위키 스위치) — 쓰기 전에 답까지 다 셈한다.
pub enum StagePlan {
    /// 400 글
    Bad(String),
    /// 설정 `sigun_stage_over` 에 쓸 글과 쓴 뒤의 답(`ai.sigun_stages`)
    Write { text: String, body: Value },
}

/// None = 넘긴다(위키 스위치 없음 · 판정값 애매 · 파이썬 판이 500 을 낼 모양). 파이썬 판의 보고 기억은 그 판이
/// DB 설정이 바뀐 것을 보고 스스로 비운다(monitoring main.sync_settings — 보고 · 근접 · 판정 요청마다 · 30초마다).
pub fn stage_plan(
    con: &Connection,
    sigun: &str,
    stage: Option<&str>,
) -> anyhow::Result<Option<StagePlan>> {
    let Some(w) = SWITCH.get() else {
        return Ok(None);
    };
    let Some(r) = sure_rules(w, con)? else {
        return Ok(None);
    };
    // 파이썬 판 datetime.now() — 이 컴퓨터 시계(GN_NOW 가 아니다)
    let now = chrono::Local::now().naive_local();
    Ok(match stage::put_text(con, sigun, stage, now)? {
        None => None,
        Some(stage::Put::Bad(m)) => Some(StagePlan::Bad(m)),
        Some(stage::Put::Write(text)) => {
            // 쓴 뒤의 답을 미리 — 파이썬 판이 쓰고 나서 500 을 낼 꼴이면 쓰지 않고 넘긴다
            let tx = con.unchecked_transaction()?;
            tx.execute(
                "INSERT OR REPLACE INTO setting(key, value) VALUES('sigun_stage_over', ?1)",
                [&text],
            )?;
            let body = stage::sigun_stages(&tx, &r, now)?;
            tx.rollback()?;
            body.map(|body| StagePlan::Write { text, body })
        }
    })
}

pub enum NotePlan {
    /// 400(빈 글 · 3MB 넘음)
    Bad(&'static str),
    /// 404 — 위키 목록에 없는 이름(파이썬 판 없이만)
    Missing(String),
    /// 지금 글과 같다
    Same { path: String },
    /// 그 사이 바뀌었다(409) — 지금 글(src)
    Conflict(Value),
    /// 요청 파일을 쓴다
    Queue {
        path: String,
        base: String,
        text: String,
    },
}

const NOTE_MAX: usize = 3 * 1024 * 1024;

/// None = 넘긴다(스위치 꺼짐 · 다른 폴더 · 목록 기억이 같은지 모름 · 없는 이름(404) · UTF-8 아닌 글).
pub fn note_plan(
    con: &Connection,
    name: &str,
    base: &str,
    text: &str,
) -> rusqlite::Result<Option<NotePlan>> {
    let text = text.replace("\r\n", "\n");
    // bytes.strip() — ASCII 공백만
    if text
        .trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c'])
        .is_empty()
    {
        return Ok(Some(NotePlan::Bad("빈 글은 저장하지 않는다")));
    }
    if text.len() > NOTE_MAX {
        return Ok(Some(NotePlan::Bad("글이 너무 크다(3MB 까지)")));
    }
    let Some(w) = SWITCH.get() else {
        return Ok(None);
    };
    if !Wiki::same_folder(con)? {
        return Ok(None);
    }
    let f = match index_get(&w.root, name) {
        Lookup::Found(f) => f,
        // 파이썬 판 없이 — 없는 이름은 wikiedit.src 의 LookupError(404) 그대로
        Lookup::Missing if crate::nopy::on() => {
            return Ok(Some(NotePlan::Missing(format!("위키에 없는 문서: {name}"))));
        }
        _ => return Ok(None),
    };
    if !index_settled(w, &f, false) {
        return Ok(None);
    }
    let p = f.rel.iter().fold(w.root.clone(), |p, c| p.join(c));
    let Ok(b) = std::fs::read(&p) else {
        return Ok(None);
    };
    let cur = match std::str::from_utf8(&b) {
        Ok(t) => std::borrow::Cow::Borrowed(t),
        Err(_) if crate::nopy::on() => String::from_utf8_lossy(&b),
        Err(_) => return Ok(None),
    };
    let cur = cur.replace("\r\n", "\n");
    let path = f.rel.join("/");
    if cur == text {
        return Ok(Some(NotePlan::Same { path }));
    }
    let sha = hex_sha(&b);
    if sha != base {
        return Ok(Some(NotePlan::Conflict(json!({
            "detail": "그 사이 다른 곳에서 고쳤다",
            "cur": {"name": name, "path": path, "text": cur, "sha": sha},
        }))));
    }
    Ok(Some(NotePlan::Queue {
        path,
        base: base.to_owned(),
        text,
    }))
}

fn hex_sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// 요청 파일을 쓰고 답을 낸다 — `json.dumps(…, ensure_ascii=False, indent=1)` · 폴더 755 · 파일 644 · `.tmp` 뒤 `os.replace`.
/// 권한(유닉스만 — 윈도 PC 대시보드는 그대로)
fn set_mode(p: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (p, mode);
        Ok(())
    }
}

pub fn note_write(
    state: &Path,
    path: &str,
    base: &str,
    text: &str,
    who: &str,
    admin: bool,
) -> std::io::Result<Value> {
    let new = hex_sha(text.as_bytes());
    let now = chrono::Local::now();
    let d = state.join("wiki_requests");
    std::fs::create_dir_all(&d)?;
    set_mode(&d, 0o755)?;
    let fname = format!("{}_{}.json", now.format("%Y%m%d%H%M%S"), &new[..8]);
    let who: String = who.chars().take(20).collect();
    let rec = [
        ("at", Val::Str(now.format("%Y-%m-%d %H:%M:%S").to_string())),
        ("path", Val::Str(path.to_owned())),
        ("base", Val::Str(base.to_owned())),
        ("sha", Val::Str(new.clone())),
        ("new", Val::Bool(false)),
        ("who", Val::Str(who)),
        ("from", Val::Str("경남기상재난".into())),
        ("auto", Val::Bool(admin)),
        ("text", Val::Str(text.to_owned())),
    ];
    let body = rec
        .iter()
        .map(|(k, v)| format!(" {}: {}", Val::Str((*k).into()).dumps(), v.dumps()))
        .collect::<Vec<_>>()
        .join(",\n");
    let tmp = d.join(format!(".{fname}.tmp"));
    std::fs::write(&tmp, format!("{{\n{body}\n}}"))?;
    set_mode(&tmp, 0o644)?;
    std::fs::rename(&tmp, d.join(&fname))?;
    Ok(json!({"same": false, "queued": true, "auto": admin, "path": path, "sha": new}))
}

#[cfg(test)]
mod tests;
