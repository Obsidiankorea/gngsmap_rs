use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Router, extract::Request, routing::any};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::{Lookup, Wiki, fm_get, index_get, normal_abs, routes, walk};
use crate::{AppState, db::Db, proxy, router};

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let m: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |k| m.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone())
}

#[test]
fn switch_is_off_unless_exactly_one() {
    for s in ["", "0", "true", " 1", "1 "] {
        let got = Wiki::new(env(&[("GN_AI_WIKI", s), ("GN_WIKI", "/wiki")])).unwrap();
        assert!(got.is_none(), "{s:?}");
    }
    assert!(
        Wiki::new(env(&[("GN_AI_WIKI", "1"), ("GN_WIKI", "/wiki")]))
            .unwrap()
            .is_some()
    );
    // 켰는데 폴더가 없음 · 정리 안 된 경로 → 뜨지 않는다
    assert!(Wiki::new(env(&[("GN_AI_WIKI", "1")])).is_err());
    for bad in [
        "wiki", "/wiki/", "//wiki", "/a//b", "/a/./b", "/a/../b", "/",
    ] {
        assert!(!normal_abs(bad), "{bad}");
        assert!(
            Wiki::new(env(&[("GN_AI_WIKI", "1"), ("GN_WIKI", bad)])).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn frontmatter_like_python_re() {
    // 파이썬 3.13 re.search(r'^summary:\s*(.+)$', fm, re.M).group(1).strip() 으로 잰 값
    let cases = [
        ("summary: 가나 \n출처: x", "가나"),
        ("a: 1\nsummary:\n  다음줄\n", "다음줄"),
        ("summary:   \n", ""),
        ("summary:\n\n", ""),
        ("xsummary: no\nsummary: yes", "yes"),
        ("summary:\u{1c}\u{1d}z \u{1f}", "z"),
        ("summary:", ""),
        (" summary: 1", ""),
        ("summary:\u{3000} 전각 \u{3000}\nsummary: 둘", "전각"),
        ("summary:\n\nsummary: b", "summary: b"),
        ("summary: \n\n", ""),
    ];
    for (fm, want) in cases {
        assert_eq!(fm_get(fm, "summary"), want, "{fm:?}");
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gn-wiki-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[test]
fn walk_refuses_what_rglob_versions_may_disagree_on() {
    let root = tmp("walk");
    put(&root, "a/x.md", "x");
    put(&root, ".obsidian/o.md", "o");
    put(&root, "raw/r.md", "r");
    put(&root, "note.txt", "t");
    let t = walk(&root).unwrap();
    assert_eq!(t.md.len(), 3);
    assert!(matches!(index_get(&root, "x"), Lookup::Found(_)));
    assert!(
        matches!(index_get(&root, "r"), Lookup::Missing),
        "raw 는 목록에서 뺀다"
    );
    assert!(matches!(index_get(&root, "o"), Lookup::Missing));
    // 같은 이름 둘 → 넘김
    put(&root, "b/x.md", "x2");
    assert!(matches!(index_get(&root, "x"), Lookup::Unsure));
    std::fs::remove_file(root.join("b/x.md")).unwrap();
    for (what, make) in [
        (
            "md 폴더",
            Box::new(|r: &Path| std::fs::create_dir_all(r.join("d.md")).unwrap())
                as Box<dyn Fn(&Path)>,
        ),
        ("점 md", Box::new(|r: &Path| put(r, "c/.h.md", "h"))),
        (
            "바로가기",
            Box::new(|r: &Path| std::os::unix::fs::symlink("a", r.join("link")).unwrap()),
        ),
    ] {
        let r = tmp("walk-x");
        put(&r, "a/x.md", "x");
        make(&r);
        assert!(walk(&r).is_none(), "{what}");
        assert!(matches!(index_get(&r, "x"), Lookup::Unsure), "{what}");
        let _ = std::fs::remove_dir_all(&r);
    }
    // 없는 뿌리는 빈 나무(파이썬 rglob 도 빈 것)
    assert_eq!(walk(&root.join("none")).unwrap().md.len(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

// ── 요청 단위 — 가짜 파이썬 판 ────────────────────────────────────────

type Seen = Arc<Mutex<Vec<String>>>;

async fn fake_python() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(any(move |req: Request| {
        let log = log.clone();
        async move {
            log.lock()
                .unwrap()
                .push(format!("{} {}", req.method(), req.uri()));
            (
                axum::http::StatusCode::OK,
                [("content-type", "application/json")],
                r#"{"python": true}"#,
            )
        }
    }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

fn state(tag: &str) -> PathBuf {
    let dir = tmp(&format!("state-{tag}"));
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    con.execute_batch(
        "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE snapshot (kind TEXT, base_time TEXT, fetched_at TEXT, payload TEXT);
         CREATE TABLE collect_log (kind TEXT PRIMARY KEY, ok_at TEXT, tried_at TEXT, ok INTEGER, detail TEXT);
         CREATE TABLE app_user (id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
           role TEXT NOT NULL, sigun TEXT, pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1, created TEXT,
           last_login TEXT, pending INTEGER NOT NULL DEFAULT 0, must_change INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE app_session (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, created TEXT, expires TEXT, ip TEXT);
         INSERT INTO app_user (id, login, role, pw) VALUES (1, 'boss', 'admin', 'x');",
    )
    .unwrap();
    con.execute(
        "INSERT INTO app_session VALUES (?1, 1, '', '2999-01-01 00:00:00', '')",
        [crate::account::token_hash("admintok")],
    )
    .unwrap();
    dir
}

async fn serve(app: Router) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(l, app.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .unwrap()
    });
    addr
}

async fn send(addr: SocketAddr, m: reqwest::Method, path: &str) -> (u16, bool, Value) {
    let r = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .request(m, format!("http://{addr}{path}"))
        .header("host", "gisang.test:8002")
        .header("cookie", "gn_sess=admintok")
        .send()
        .await
        .unwrap();
    let by = r.headers().contains_key("x-gn-by");
    let st = r.status().as_u16();
    let text = r.text().await.unwrap();
    (st, by, serde_json::from_str(&text).unwrap_or(Value::Null))
}

const PATHS: [&str; 6] = [
    "/api/ai/rules",
    "/api/ai/ladder-list",
    "/api/ai/sigunstage",
    "/api/settings/ai-wiki",
    "/api/wiki/page?name=x",
    "/api/wiki/src?name=x",
];

fn wiki_dir(tag: &str) -> PathBuf {
    let root = tmp(&format!("root-{tag}"));
    put(&root, "tools/lookup.py", "");
    put(
        &root,
        "data/판정값.csv",
        "\u{feff}항목,값,설명\r\n비상1단계_호우주의보_시군,5,\"a, b\"\r\n",
    );
    put(
        &root,
        "a/x.md",
        "---\nsummary: 요약\n출처: 책\n---\n\n본문\r\n끝\n",
    );
    root
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_off_forwards_everything() {
    let (up, seen) = fake_python().await;
    let dir = state("off");
    let app = AppState {
        up: proxy::Upstream::new(&up).unwrap(),
        db: Some(Db::new(dir.clone())),
        out: None,
        tide: None,
    };
    // 스위치(SWITCH)를 넣지 않은 경로 표 — 오늘과 같다
    let addr = serve(router(app, None)).await;
    for p in PATHS.iter().chain(["/api/ai/wiki/reset"].iter()) {
        let (st, by, body) = send(addr, reqwest::Method::GET, p).await;
        assert_eq!((st, by, body), (200, false, json!({"python": true})), "{p}");
    }
    assert_eq!(seen.lock().unwrap().len(), PATHS.len() + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn switch_on_answers_only_when_sure() {
    let (up, seen) = fake_python().await;
    let dir = state("on");
    let root = wiki_dir("on");
    let w = Wiki::new(env(&[
        ("GN_AI_WIKI", "1"),
        ("GN_WIKI", root.to_str().unwrap()),
        ("GN_WIKI_DEFAULT", "/root/obsidian/재난"),
    ]))
    .unwrap()
    .unwrap();
    let mut w = Arc::into_inner(w).unwrap();
    w.fresh = Duration::ZERO;
    w.margin = Duration::ZERO;
    let w = Arc::new(w);
    let app = AppState {
        up: proxy::Upstream::new(&up).unwrap(),
        db: Some(Db::new(dir.clone())),
        out: None,
        tide: None,
    };
    let addr = serve(
        Router::new()
            .merge(routes(w.clone()))
            .fallback(proxy::forward)
            .with_state(app),
    )
    .await;
    let get = |p: &'static str| send(addr, reqwest::Method::GET, p);

    let (st, by, v) = get("/api/ai/rules").await;
    assert_eq!((st, by), (200, true));
    assert_eq!(v["v"]["비상1단계_호우주의보_시군"], 5);
    assert_eq!(v["src"], "위키(일부 기본값)");
    assert_eq!(v["err"][0], "비상2단계_호우경보_시군 줄이 없다");
    let (_, by, v) = get("/api/ai/ladder-list").await;
    assert!(by);
    assert_eq!(v["rows"].as_array().unwrap().len(), 22);
    assert_eq!(v["rows"][0]["rule"], "12시간 65㎜↑(실황)");
    let (_, by, v) = get("/api/ai/sigunstage").await;
    assert!(by);
    assert_eq!(v["do"], Value::Null);
    assert_eq!(v["sigun"]["거제"]["stage"], "평시");
    // 특보를 받은 적이 없는 DB — '해당 특보 없음' 이라 하지 않는다
    assert_eq!(v["alert_late"], json!(true));
    assert_eq!(v["sigun"]["거제"]["why"], "특보 확인 못 함(받은 적 없음)");
    let (_, by, v) = get("/api/settings/ai-wiki").await;
    assert!(by);
    assert_eq!(
        (v["md"].clone(), v["ok"].clone(), v["source"].clone()),
        (json!(1), json!(true), json!("환경변수"))
    );
    // 비운 적이 없으면 위키 글은 파이썬 판(그 판의 목록 기억과 같은지 모른다)
    assert!(seen.lock().unwrap().is_empty());
    let (_, by, _) = get("/api/wiki/page?name=x").await;
    assert!(!by);
    // 넘긴 비우기가 200 → 그 뒤로 폴더가 그대로면 Rust 가 답한다
    let (_, by, _) = send(addr, reqwest::Method::POST, "/api/ai/wiki/reset").await;
    assert!(!by);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (_, by, v) = get("/api/wiki/page?name=x").await;
    assert!(by, "{v}");
    assert_eq!(
        v,
        json!({"name": "x", "summary": "요약", "src": "책", "date": "", "path": "a/x.md", "text": "본문\n끝"})
    );
    let (_, by, v) = get("/api/wiki/src?name=x").await;
    assert!(by);
    assert_eq!(v["text"], "---\nsummary: 요약\n출처: 책\n---\n\n본문\n끝\n");
    assert_eq!(v["path"], "a/x.md");
    // 없는 이름(404) · 이름 없음(422)은 파이썬 판
    let (_, by, _) = get("/api/wiki/page?name=none").await;
    assert!(!by);
    let (_, by, _) = get("/api/wiki/page").await;
    assert!(!by);
    // 비운 뒤 폴더가 바뀌면(새 글) 다시 넘긴다
    tokio::time::sleep(Duration::from_millis(20)).await;
    put(&root, "b/y.md", "y");
    let (_, by, _) = get("/api/wiki/page?name=x").await;
    assert!(!by);
    // 설정 ai_wiki 가 다른 폴더를 가리키면 모두 넘긴다
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    con.execute(
        "INSERT INTO setting VALUES ('ai_wiki', '\"/elsewhere\"')",
        [],
    )
    .unwrap();
    for p in PATHS {
        let (_, by, _) = get(p).await;
        assert!(!by, "{p}");
    }
    con.execute("UPDATE setting SET value='\"  \"' WHERE key='ai_wiki'", [])
        .unwrap();
    let (_, by, _) = get("/api/ai/rules").await;
    assert!(by, "공백뿐인 설정은 비어 있는 것");
    // CSV 가 없으면 넘긴다(파이썬 판은 앞에 읽은 값을 5초 동안 내기도 한다)
    std::fs::remove_file(root.join("data/판정값.csv")).unwrap();
    let (_, by, _) = get("/api/ai/rules").await;
    assert!(!by);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn note_file_like_python_json_dumps_indent_1() {
    use std::os::unix::fs::PermissionsExt;
    let st = tmp("note");
    let got = super::note_write(
        &st,
        "a/b.md",
        "b",
        "줄\n\"따옴\" \\ \t",
        "관리자이름이아주길어서스무자를넘는다고치자",
        true,
    )
    .unwrap();
    assert_eq!(got["queued"], true);
    let d = st.join("wiki_requests");
    assert_eq!(
        std::fs::metadata(&d).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let files: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().unwrap().to_str().unwrap().to_owned();
    let sha = got["sha"].as_str().unwrap();
    assert_eq!(&name[14..], format!("_{}.json", &sha[..8]));
    assert_eq!(
        std::fs::metadata(&files[0]).unwrap().permissions().mode() & 0o777,
        0o644
    );
    let text = std::fs::read_to_string(&files[0]).unwrap();
    let at = &text[10..29];
    // 파이썬 3.13 json.dumps(d, ensure_ascii=False, indent=1) 로 잰 꼴(at 만 바꿈)
    let want = format!(
        "{{\n \"at\": \"{at}\",\n \"path\": \"a/b.md\",\n \"base\": \"b\",\n \"sha\": \"{sha}\",\n \"new\": false,\n \"who\": \"관리자이름이아주길어서스무자를넘는다고치\",\n \"from\": \"경남기상재난\",\n \"auto\": true,\n \"text\": \"줄\\n\\\"따옴\\\" \\\\ \\t\"\n}}"
    );
    assert_eq!(text, want);
    let _ = std::fs::remove_dir_all(&st);
}
