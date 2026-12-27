//! 운영 수집 고리 — 문 · 파이썬 판 알아보기 · 칸 · 가짜 기상청(loopback)으로 수동 조회 한 번.

use std::{
    io::{Read, Write as _},
    net::TcpListener,
    path::PathBuf,
    sync::{
        Mutex as StdMutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use super::*;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let m: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |k| m.get(k).cloned()
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gn-runner-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("폴더");
    d
}

fn no_file(_: &Path) -> std::io::Result<String> {
    Err(std::io::Error::other("읽지 않는다"))
}

const OK: [(&str, &str); 3] = [
    ("GN_COLLECT_ALL", "1"),
    ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:8860"),
    ("GN_COLLECT_KMA_KEY", "FAKE-KEY"),
];

#[test]
fn switch_off_by_default_and_strict_when_on() {
    let d = tmp("conf");
    let st = Some(d.as_path());
    assert!(conf(&env(&[]), no_file, st, true).unwrap().is_none());
    assert!(
        conf(&env(&[("GN_COLLECT_ALL", "")]), no_file, st, true)
            .unwrap()
            .is_none()
    );
    let c = conf(&env(&OK), no_file, st, true).unwrap().expect("켜짐");
    assert!(!c.kma.live);
    assert!(c.skip.is_empty());
    let with = |extra: &[(&'static str, &'static str)]| {
        let mut v: Vec<(&str, &str)> = OK.to_vec();
        v.retain(|(k, _)| !extra.iter().any(|(e, _)| e == k));
        v.extend_from_slice(extra);
        v
    };
    // 거절 — (환경, 쓰기)
    for (pairs, writes, why) in [
        (with(&[("GN_COLLECT_ALL", "true")]), true, "1 이 아님"),
        (OK.to_vec(), false, "GN_WRITE 없음"),
        (
            with(&[("GN_COLLECT_STATE", "/tmp/x")]),
            true,
            "시험 state 변수",
        ),
        (
            with(&[("GN_COLLECT_KMA_BASE", "https://apihub-pub.kma.go.kr")]),
            true,
            "진짜 기상청인데 LIVE 없음",
        ),
        (
            with(&[
                ("GN_COLLECT_KMA_BASE", "https://apihub.kma.go.kr"),
                ("GN_COLLECT_LIVE", "1"),
            ]),
            true,
            "다른 기상청 호스트",
        ),
        (
            with(&[("GN_COLLECT_KMA_BASE", "http://10.0.0.1:1")]),
            true,
            "바깥 주소",
        ),
        (
            vec![
                ("GN_COLLECT_ALL", "1"),
                ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:1"),
            ],
            true,
            "키 없음",
        ),
        (
            with(&[("GN_COLLECT_SKIP", "rain,tide")]),
            true,
            "모르는 이름",
        ),
    ] {
        assert!(conf(&env(&pairs), no_file, st, writes).is_err(), "{why}");
    }
    assert!(conf(&env(&OK), no_file, None, true).is_err(), "state 없음");
    // 진짜 기상청은 LIVE=1 + 글자 그대로만
    let live = conf(
        &env(&with(&[
            ("GN_COLLECT_KMA_BASE", "https://apihub-pub.kma.go.kr"),
            ("GN_COLLECT_LIVE", "1"),
        ])),
        no_file,
        st,
        true,
    )
    .unwrap()
    .expect("live");
    assert!(live.kma.live);
    // 키 파일은 한 덩이만 — api_keys.txt 꼴은 거절, 거절 글에 키가 없다
    let e = conf(
        &env(&[
            ("GN_COLLECT_ALL", "1"),
            ("GN_COLLECT_KMA_BASE", "http://127.0.0.1:1"),
            ("GN_COLLECT_KMA_KEY_FILE", "/run/k"),
        ]),
        |_: &Path| Ok("ORG_API_KEY=SECRETX\n".to_string()),
        st,
        true,
    )
    .expect_err("이름=값 파일");
    assert!(!format!("{e:#}").contains("SECRETX"));
    let c = conf(
        &env(&with(&[("GN_COLLECT_SKIP", " qpf , maint,qpf")])),
        no_file,
        st,
        true,
    )
    .unwrap()
    .expect("skip");
    assert_eq!(c.skip, ["qpf", "maint"]);
    // 시험 state 표지가 있으면 운영 state 가 아니다
    std::fs::write(d.join(guard::MARK), "").expect("표지");
    assert!(conf(&env(&OK), no_file, st, true).is_err(), "시험 표지");
    std::fs::remove_dir_all(&d).ok();
}

/// 날씨누리 그림 수집기 — GN_COLLECT_NURI_BASE 가 없으면 꺼짐, 진짜 날씨누리는 GN_COLLECT_LIVE=1 과 글자 그대로일 때만
#[test]
fn nuri_collector_is_opt_in() {
    let d = tmp("nuri");
    let st = Some(d.as_path());
    let c = conf(&env(&OK), no_file, st, true).unwrap().expect("켜짐");
    assert!(c.nuri.is_none());
    let mut v = OK.to_vec();
    v.push(("GN_COLLECT_NURI_BASE", "http://127.0.0.1:8861"));
    v.push(("GN_COLLECT_SKIP", "nuri"));
    let c = conf(&env(&v), no_file, st, true).unwrap().expect("켜짐");
    assert_eq!(c.nuri.as_ref().map(|n| n.live), Some(false));
    assert_eq!(c.skip, ["nuri"]);
    let mut v = OK.to_vec();
    v.push(("GN_COLLECT_NURI_BASE", "https://www.weather.go.kr"));
    assert!(
        conf(&env(&v), no_file, st, true).is_err(),
        "LIVE 없이 진짜 주소"
    );
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn sees_python_scheduler_in_runtime_json() {
    let d = tmp("py");
    let now = now_secs();
    assert_eq!(python_scheduler(&d, now), None, "파일 없음");
    let put = |v: Value| std::fs::write(d.join("runtime.json"), v.to_string()).expect("쓰기");
    put(json!({"v": 1, "pid": 7, "at": now - 5.0, "collecting": true}));
    assert!(python_scheduler(&d, now).is_some_and(|w| w.contains("collecting=true")));
    put(json!({"v": 1, "pid": 7, "at": now - 5.0, "collecting": false}));
    assert_eq!(
        python_scheduler(&d, now),
        None,
        "NO_COLLECT · 멈춘 스케줄러"
    );
    put(json!({"v": 1, "pid": 7, "at": now - 200.0, "collecting": true}));
    assert_eq!(python_scheduler(&d, now), None, "낡음(파이썬 판이 꺼졌다)");
    put(json!({"v": 1, "at": now - 5.0}));
    assert!(python_scheduler(&d, now).is_some(), "collecting 칸 없음");
    std::fs::write(d.join("runtime.json"), "{쓰다 만").expect("쓰기");
    assert!(python_scheduler(&d, now).is_some(), "갓 바뀐 깨진 파일");
    assert_eq!(python_scheduler(&d, now + 1000.0), None, "오래된 깨진 파일");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn refuses_when_someone_else_collected_recently() {
    let con = Connection::open_in_memory().unwrap();
    con.execute_batch(
        "CREATE TABLE collect_log (kind TEXT PRIMARY KEY, ok_at TEXT, tried_at TEXT, ok INTEGER NOT NULL DEFAULT 0, detail TEXT)",
    )
    .unwrap();
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
    let now = t("2026-12-06 10:00:30");
    assert_eq!(foreign_recent(&con, now, None).unwrap(), None, "빈 표");
    con.execute(
        "INSERT INTO collect_log VALUES('alerts', '2026-12-06 09:59', '2026-12-06 09:59', 1, '')",
        [],
    )
    .unwrap();
    assert!(
        foreign_recent(&con, now, None).unwrap().is_some(),
        "1분 전 남의 기록"
    );
    assert_eq!(
        foreign_recent(&con, now, Some(t("2026-12-06 09:59:40"))).unwrap(),
        None,
        "이 고리가 그 뒤에 상태 파일을 썼다(다시 켬)"
    );
    assert!(
        foreign_recent(&con, now, Some(t("2026-12-06 09:40:00")))
            .unwrap()
            .is_some(),
        "이 고리의 상태 파일이 더 오래됨"
    );
    assert_eq!(
        foreign_recent(&con, t("2026-12-06 10:03:30"), None).unwrap(),
        None,
        "3분 넘게 조용함"
    );
}

/// 12-16 03:58 — 옛 서버가 산사태(sansatai, 이 고리 밖 watch 스케줄러) 줄을 쓴 직후 배포로 꺼졌다. 상태 파일은 그 전 30초 칸 시각.
/// 새 서버는 그 줄을 남의 수집으로 보면 안 된다. 이 고리 몫(rain · minute · nuri …)은 그대로 막는다.
#[test]
fn foreign_recent_counts_only_this_loops_kinds() {
    let con = Connection::open_in_memory().unwrap();
    con.execute(
        "CREATE TABLE collect_log (kind TEXT PRIMARY KEY, ok_at TEXT, tried_at TEXT, ok INTEGER NOT NULL DEFAULT 0, detail TEXT)",
        [],
    )
    .unwrap();
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
    let now = t("2026-12-16 03:58:29");
    let own = Some(t("2026-12-16 03:57:46"));
    let put = |kind: &str, at: &str| {
        con.execute(
            "INSERT OR REPLACE INTO collect_log VALUES(?1, ?2, ?2, 1, '')",
            [kind, at],
        )
        .unwrap();
    };
    put("minute", "2026-12-16 03:57");
    put("sansatai", "2026-12-16 03:58");
    put("bangjae", "2026-12-16 03:58");
    assert_eq!(
        foreign_recent(&con, now, own).unwrap(),
        None,
        "산사태 · 방재 줄은 이 고리 몫이 아니다 — 이 고리 몫의 마지막(03:57)은 상태 파일이 덮는다"
    );
    assert!(
        foreign_recent(&con, now, None).unwrap().is_some(),
        "상태 파일이 없으면 03:57 minute 도 남의 것"
    );
    for kind in ["rain", "minute", "nuri"] {
        put(kind, "2026-12-16 03:58");
        assert!(
            foreign_recent(&con, now, own).unwrap().is_some(),
            "{kind} 03:58 은 상태 파일(03:57)보다 새 남의 기록 — 파이썬 판 · 다른 수집기는 그대로 막는다"
        );
        put(kind, "2026-12-16 03:50");
    }
    put("rain", "2026-12-16 03:58");
    assert_eq!(
        foreign_recent(&con, now, Some(t("2026-12-16 03:58:01"))).unwrap(),
        None,
        "기록 전에 상태 파일을 먼저 쓴 이 고리의 03:58 기록"
    );
}

#[test]
fn refresh_query_and_kind_names() {
    for (q, ok) in [
        (None, true),
        (Some("force=true"), true),
        (Some("force=1"), true),
        (Some("force=YES"), true),
        (Some("force=off"), true),
        (Some("x=1"), true),
        (Some("force=maybe"), false),
        (Some("force=1&force=0"), false),
    ] {
        assert_eq!(force_ok(q), ok, "{q:?}");
    }
    assert_eq!(kind("rain"), Some("rain"));
    assert_eq!(kind("bangjae"), Some("bangjae"));
    assert_eq!(kind("tide"), None, "조위는 tide.rs");
    assert_eq!(kind("alerts_backfill"), None);
    assert_eq!(kind("nope"), None);
}

#[test]
fn ticks_skip_missed_slots() {
    let t0 = Instant::now();
    let s = Duration::from_secs(60);
    assert_eq!(next_tick(t0, s, t0 + Duration::from_secs(5)), t0 + s);
    assert_eq!(
        next_tick(t0, s, t0 + Duration::from_secs(185)),
        t0 + Duration::from_secs(240)
    );
}

#[test]
fn intervals_follow_settings_and_saver() {
    let d = tmp("iv");
    drop(Store::open(&d).expect("DB"));
    let db = Db::new(d.clone());
    let con = db.open().unwrap();
    let iv = ivs_of(&crate::conf::intervals(&con).unwrap().unwrap()).unwrap();
    assert_eq!(iv["alerts"], Duration::from_secs(60));
    assert_eq!(iv["rain"], Duration::from_secs(600));
    assert_eq!(iv.len(), KINDS.len());
    let rw = db.open_rw().unwrap();
    rw.execute(
        "INSERT INTO setting(key, value) VALUES('intervals', '{\"qpf\": 120}'), ('api_saver', '{\"on\": true, \"min\": 5}')",
        [],
    )
    .unwrap();
    let iv = ivs_of(&crate::conf::intervals(&con).unwrap().unwrap()).unwrap();
    assert_eq!(iv["qpf"], Duration::from_secs(300), "절약 모드 5분");
    assert_eq!(iv["alerts"], Duration::from_secs(60), "특보는 늦추지 않음");
    assert_eq!(iv["short"], Duration::from_secs(600));
    std::fs::remove_dir_all(&d).ok();
}

/// 가짜 기상청 — 모든 요청에 같은 답(바람 표), 받은 첫 줄을 적는다. 키가 실린 줄은 시험만 본다.
fn fake() -> (u16, Arc<AtomicUsize>, Arc<StdMutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = l.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let lines = Arc::new(StdMutex::new(Vec::new()));
    let (h, p) = (hits.clone(), lines.clone());
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { continue };
            let mut buf = [0u8; 8192];
            let n = c.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            p.lock()
                .unwrap()
                .push(req.lines().next().unwrap_or("").to_string());
            h.fetch_add(1, Ordering::SeqCst);
            let body = "# YYMMDD STN WS\n20261206 155 12.3\n";
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (port, hits, lines)
}

/// 수동 조회 · 채우기 · 잠금 — 고리를 띄워(켤 때 한 번은 모두 빼고) prefetch 를 손으로 한 번.
#[test]
fn manual_refresh_runs_collector_on_the_state() {
    let (port, hits, lines) = fake();
    let d = tmp("run");
    drop(Store::open(&d).expect("DB"));
    let db = Db::new(d.clone());
    let base = format!("http://127.0.0.1:{port}");
    let skip = KINDS.join(",") + ",maint";
    let c = conf(
        &env(&[
            ("GN_COLLECT_ALL", "1"),
            ("GN_COLLECT_KMA_BASE", &base),
            ("GN_COLLECT_KMA_KEY", "FAKE-KEY"),
            ("GN_COLLECT_HTTP_TIMEOUT", "5"),
            ("GN_COLLECT_SKIP", &skip),
        ]),
        no_file,
        Some(&d),
        true,
    )
    .unwrap()
    .unwrap();
    preflight(&db, Local::now().naive_local()).expect("빈 state 는 켜진다");
    let lock = take_lock(&d).expect("잠금");
    assert!(take_lock(&d).is_err(), "둘째 고리는 잠금을 못 잡는다");
    let r = Runner::spawn(db.clone(), c, lock, vec![("tide", false)]).expect("고리");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        // 켤 때 한 번 · 칸은 모두 뺐다 — 아무것도 부르지 않았다
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "뺀 수집기는 돌지 않는다");
        r.refresh("prefetch").await.expect("수동 조회");
        assert_eq!(hits.load(Ordering::SeqCst), 2, "prefetch 는 2번 부른다");
        assert!(!r.busy("prefetch"));
        assert!(r.refresh("bangjae").await.is_err(), "스방은 없다");
    });
    let con = db.open().unwrap();
    let ok: i64 = con
        .query_row(
            "SELECT ok FROM collect_log WHERE kind='prefetch'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ok, 1);
    assert!(
        lines
            .lock()
            .unwrap()
            .iter()
            .all(|l| l.starts_with("GET /api/typ01/url/sfc_aws_day.php?"))
    );
    // 파이썬 판이 나타나면 수동 조회도 쉰다
    std::fs::write(
        d.join("runtime.json"),
        json!({"v": 1, "at": now_secs(), "collecting": true}).to_string(),
    )
    .unwrap();
    let e = rt.block_on(r.refresh("prefetch")).expect_err("쉼");
    assert!(e.contains("collecting=true"), "{e}");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    // 기상청에 더 묻지 않기로 하면(via.rs — PC 자체 수집 중 나스가 돌아옴) 수동 조회도 나가지 않는다
    std::fs::remove_file(d.join("runtime.json")).unwrap();
    gn_collect::kma::reach(&base).close("나스가 돌아왔다");
    let e = rt.block_on(r.refresh("alerts")).expect_err("그만");
    assert!(e.contains("나스가 돌아왔다"), "{e}");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    // 상태 파일 — 키가 없다
    let status = std::fs::read_to_string(d.join(STATUS)).expect("상태 파일");
    assert!(!status.contains("FAKE-KEY"));
    let v: Value = serde_json::from_str(&status).unwrap();
    assert_eq!(v["kinds"]["prefetch"]["last_ok"], true);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn want_depth_writes_only_when_growing() {
    let d = tmp("depth");
    drop(Store::open(&d).expect("DB"));
    let db = Db::new(d.clone());
    let con = db.open().unwrap();
    assert_eq!(want_depth(&db, &con, 12).unwrap(), Some(false), "26 안");
    assert_eq!(want_depth(&db, &con, 48).unwrap(), Some(true));
    assert_eq!(
        crate::setting::get(&con, "rain_depth").unwrap(),
        Some(json!(50))
    );
    assert_eq!(want_depth(&db, &con, 500).unwrap(), Some(true));
    assert_eq!(
        crate::setting::get(&con, "rain_depth").unwrap(),
        Some(json!(200)),
        "최대 200"
    );
    db.open_rw()
        .unwrap()
        .execute(
            "UPDATE setting SET value='\"x\"' WHERE key='rain_depth'",
            [],
        )
        .unwrap();
    assert_eq!(
        want_depth(&db, &con, 12).unwrap(),
        None,
        "이상한 값은 넘긴다"
    );
    std::fs::remove_dir_all(&d).ok();
}
