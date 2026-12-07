//! 보고서 서버용 읽기 경로 시험 — 가짜 자료 · loopback 가짜 날씨누리만(바깥 요청 없음).

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::Response,
    routing::get,
};
use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::Connection;
use serde_json::Value;

use super::{
    aws_hourly, gate_with, nuri, nuri_img, slide_img, slide_with, tide, vworld, vworld_tile,
};
use crate::AppState;

/// 운영 꼴 DB(schema.sql) + 계정 하나(쿠키 'adm') + 닿지 않는 파이썬 판(:9)
fn app(tag: &str) -> (AppState, PathBuf) {
    let dir = std::env::temp_dir().join(format!("gn-reportdata-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    gn_collect::store::init(&con).unwrap();
    con.execute(
        "INSERT INTO app_user (id, login, role, pw) VALUES (1, 'adm', 'admin', 'x')",
        [],
    )
    .unwrap();
    con.execute(
        "INSERT INTO app_session VALUES (?1, 1, '', '2999-01-01 00:00:00', '')",
        [crate::account::token_hash("adm")],
    )
    .unwrap();
    let app = AppState {
        up: crate::proxy::Upstream::new("http://127.0.0.1:9").unwrap(),
        db: Some(crate::db::Db::new(dir.clone())),
        out: None,
        tide: None,
    };
    (app, dir)
}

fn req(method: Method, uri: &str, signed: bool) -> Request {
    let mut r = Request::builder().method(method).uri(uri);
    if signed {
        r = r.header(header::COOKIE, "gn_sess=adm");
    }
    r.body(Body::empty()).unwrap()
}

async fn body(r: Response) -> (StatusCode, Vec<u8>) {
    let code = r.status();
    (
        code,
        to_bytes(r.into_body(), 1 << 24).await.unwrap().to_vec(),
    )
}

async fn json(r: Response) -> (StatusCode, Value) {
    let (c, b) = body(r).await;
    (c, serde_json::from_slice(&b).unwrap())
}

#[tokio::test]
async fn gate_wants_machine_key_or_session_and_get_only() {
    let (app, dir) = app("gate");
    let key = |k: &'static str| {
        let mut h = HeaderMap::new();
        h.insert("x-gn-key", HeaderValue::from_static(k));
        h
    };
    let mine = Some("right-key");
    assert!(
        gate_with(&app, &Method::GET, &key("right-key"), mine)
            .await
            .is_none()
    );
    let deny = gate_with(&app, &Method::GET, &key("wrong-key"), mine)
        .await
        .unwrap();
    assert_eq!(deny.status(), StatusCode::UNAUTHORIZED);
    // GN_API_KEY 가 비면 기계 열쇠로는 아무도
    assert!(
        gate_with(&app, &Method::GET, &key("right-key"), None)
            .await
            .is_some()
    );
    let post = gate_with(&app, &Method::POST, &key("right-key"), mine)
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
    // 경로마다 — 열쇠 · 쿠키 없으면 401
    for uri in [
        "/api/report-data/aws-hourly?from=202612070000",
        "/api/report-data/tide?obsCode=DT_0062&reqDate=20261207",
        "/api/report-data/nuri",
        "/api/report-data/nuri/img?name=a.png",
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=10&h=10",
        "/api/report-data/vworld-tile?layer=Base&z=7&x=109&y=49",
    ] {
        let r = match uri.split('?').next().unwrap() {
            "/api/report-data/aws-hourly" => {
                aws_hourly(State(app.clone()), req(Method::GET, uri, false)).await
            }
            "/api/report-data/tide" => tide(State(app.clone()), req(Method::GET, uri, false)).await,
            "/api/report-data/nuri" => nuri(State(app.clone()), req(Method::GET, uri, false)).await,
            "/api/report-data/slide-img" => {
                slide_img(State(app.clone()), req(Method::GET, uri, false)).await
            }
            "/api/report-data/vworld-tile" => {
                vworld_tile(State(app.clone()), req(Method::GET, uri, false)).await
            }
            _ => nuri_img(State(app.clone()), req(Method::GET, uri, false)).await,
        };
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 파이썬 판 없이(GN_NO_PYTHON=1) 문 — 기계 열쇠가 맞으면 새 경로도 MACHINE(GET 만)
#[test]
fn nopy_gate_admits_machine_key_on_report_data() {
    use crate::{
        auth::key_ok,
        write::{Login, need_login},
    };
    let con = crate::auth::tests::accounts();
    let peer: std::net::SocketAddr = "172.17.0.1:5000".parse().unwrap();
    for p in [
        "/api/report-data/aws-hourly",
        "/api/report-data/tide",
        "/api/report-data/nuri",
        "/api/report-data/nuri/img",
        "/api/report-data/slide-img",
        "/api/report-data/vworld-tile",
    ] {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, HeaderValue::from_static("172.17.0.1:8002"));
        h.insert("x-gn-key", HeaderValue::from_static("right-key"));
        let ok = key_ok(&h, Some("right-key"));
        assert!(
            matches!(
                need_login(&con, &h, peer, "GET", p, ok).unwrap(),
                Login::Machine
            ),
            "{p}"
        );
        assert!(
            matches!(
                need_login(&con, &h, peer, "GET", p, false).unwrap(),
                Login::Deny(401)
            ),
            "{p}"
        );
    }
}

#[tokio::test]
async fn aws_hourly_reads_obs_hourly_range() {
    let (app, dir) = app("aws");
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    for (stn, tm, rn, day, ta) in [
        ("255", "2026-12-07 01:00", Some(1.5), Some(2.0), Some(3.25)),
        ("155", "2026-12-07 01:00", Some(0.0), Some(0.5), None),
        ("155", "2026-12-07 02:00", None, None, Some(4.0)),
        ("155", "2026-12-06 23:00", Some(9.0), Some(9.0), Some(1.0)),
    ] {
        con.execute(
            "INSERT INTO obs_hourly (stn, tm, rn_hr1, rn_day, ta, quality, fetched_at, ws, hm)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'x', 2.5, 80)",
            rusqlite::params![
                stn,
                tm,
                rn,
                day,
                ta,
                if rn.is_some() { "ok" } else { "missing" }
            ],
        )
        .unwrap();
    }
    let get = |uri: &str| aws_hourly(State(app.clone()), req(Method::GET, uri, true));
    let (c, v) =
        json(get("/api/report-data/aws-hourly?from=202612070000&to=202612070200").await).await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!(v["from"], "202612070000");
    assert_eq!(v["oldest"], "202612062300");
    let rows = v["rows"].as_array().unwrap();
    let keys: Vec<(String, String)> = rows
        .iter()
        .map(|r| {
            (
                r["tm"].as_str().unwrap().into(),
                r["stn"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        keys,
        [
            ("202612070100".to_string(), "155".to_string()),
            ("202612070100".into(), "255".into()),
            ("202612070200".into(), "155".into())
        ]
    );
    assert_eq!(rows[1]["rn_hr1"], 1.5);
    assert_eq!(rows[1]["ta"], 3.25);
    assert_eq!(rows[1]["ws"], 2.5);
    assert_eq!(rows[1]["hm"], 80.0);
    assert_eq!(rows[1]["wd"], Value::Null);
    assert_eq!(rows[2]["quality"], "missing");
    // 지점 고르기
    let (_, v) =
        json(get("/api/report-data/aws-hourly?from=202612062300&to=202612070200&stn=155").await)
            .await;
    assert_eq!(v["rows"].as_array().unwrap().len(), 3);
    // 틀린 꼴 — 400
    for bad in [
        "/api/report-data/aws-hourly",
        "/api/report-data/aws-hourly?from=2026120700",
        "/api/report-data/aws-hourly?from=202612070010",
        "/api/report-data/aws-hourly?from=202612070000&to=202612060000",
        "/api/report-data/aws-hourly?from=202611010000&to=202612070000",
        "/api/report-data/aws-hourly?from=202612070000&stn=15a",
        "/api/report-data/aws-hourly?from=202612070000&from=202612070000",
    ] {
        assert_eq!(get(bad).await.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn tide_answers_like_the_data_go_kr_api() {
    let (mut app, dir) = app("tide");
    let uri =
        "/api/report-data/tide?obsCode=DT_0062&reqDate=20261207&serviceKey=x&type=json&min=10";
    // 조위가 꺼져 있으면 503
    let r = tide(State(app.clone()), req(Method::GET, uri, true)).await;
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    let t = crate::tide::Tide::new(
        |k| {
            [
                ("GN_TIDE", "1"),
                ("GN_TIDE_URL", "http://127.0.0.1:9/x"),
                ("GN_TIDE_KEY", "fakekey"),
                ("GN_TIDE_EVERY", "0"),
            ]
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| (*v).to_owned())
        },
        true,
    )
    .unwrap()
    .unwrap();
    app.tide = Some(t.clone());
    // 아직 받은 예측이 없으면 요청 때 받으러 간다 — 닿지 않으면 502 + 다시 묻지 말 것
    let r = tide(State(app.clone()), req(Method::GET, uri, true)).await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(r.headers()["x-gn-upstream-fail"], "1");
    let (_, v) = json(r).await;
    assert!(!v["detail"].as_str().unwrap().contains("fakekey"), "{v}");
    let pts: Vec<(String, Option<f64>)> = [
        "202612062350",
        "202612070000",
        "202612070010",
        "202612072350",
        "202612080000",
    ]
    .iter()
    .enumerate()
    .map(|(i, t)| ((*t).to_owned(), (i != 2).then_some(150.0 + i as f64)))
    .collect();
    t.seed_view(
        NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(),
        vec![("DT_0062", pts)],
    );
    let (c, v) = json(tide(State(app.clone()), req(Method::GET, uri, true)).await).await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!(v["header"]["resultCode"], "00");
    let items = v["body"]["items"]["item"].as_array().unwrap();
    let got: Vec<(&str, Value)> = items
        .iter()
        .map(|x| (x["obsrvnDt"].as_str().unwrap(), x["tdlvHgt"].clone()))
        .collect();
    assert_eq!(
        got,
        [
            ("2026-12-07 00:00", serde_json::json!(151.0)),
            ("2026-12-07 00:10", Value::Null),
            ("2026-12-07 23:50", serde_json::json!(153.0)),
        ]
    );
    assert_eq!(items[0]["obsvtrNm"], "마산");
    assert_eq!(v["body"]["totalCount"], 3);
    // 메모리에 없는 지점 · 날은 요청 때 받기(여기서는 닿지 않아 502) · 오늘 ±400일 밖 404 · 틀린 꼴 400
    let r = tide(
        State(app.clone()),
        req(
            Method::GET,
            "/api/report-data/tide?obsCode=DT_0029&reqDate=20261207",
            true,
        ),
    )
    .await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    let r = tide(
        State(app.clone()),
        req(
            Method::GET,
            "/api/report-data/tide?obsCode=DT_0062&reqDate=19000101",
            true,
        ),
    )
    .await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let (_, v) = json(r).await;
    assert!(v["detail"].as_str().unwrap().contains("±400"), "{v}");
    for bad in [
        "/api/report-data/tide?obsCode=DT_9999&reqDate=20261207",
        "/api/report-data/tide",
        "/api/report-data/tide?obsCode=DT_0062",
        "/api/report-data/tide?obsCode=DT_0062&reqDate=2026127",
        "/api/report-data/tide?obsCode=DT_0062&reqDate=20261332",
        "/api/report-data/tide?obsCode=DT_0062&reqDate=20261207&min=60",
    ] {
        let r = tide(State(app.clone()), req(Method::GET, bad, true)).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 가짜 날씨누리(loopback) — 받은 요청 수를 센다
async fn fake_nuri(warn: &'static str) -> (String, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let png = |n: usize| {
        let mut b = vec![0x89, b'P', b'N', b'G'];
        b.resize(n, 7);
        b
    };
    let (h1, h2, h3, h4) = (hits.clone(), hits.clone(), hits.clone(), hits.clone());
    let page = format!(
        r#"<div><img src="/w/repositary/image/wrn/img/{warn}" alt="특보 발효현황">
           <img src="/w/repositary/image/wrn/img/KTKO50_202612071000_108_109b.png" alt="예비특보 현황"></div>"#
    );
    let (p1, p2) = (png(2000), png(5000));
    let app = Router::new()
        .route(
            "/w/wnuri-fct2021/weather/warning.do",
            get(move || {
                h1.fetch_add(1, Ordering::SeqCst);
                let page = page.clone();
                async move { ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page) }
            }),
        )
        .route(
            "/w/special-report/list.do",
            get(move || {
                h2.fetch_add(1, Ordering::SeqCst);
                async {
                    (
                        [(header::CONTENT_TYPE, "text/html")],
                        r#"<a data-id="cmt:202612070430:5">부산 / 단기 전망</a>"#,
                    )
                }
            }),
        )
        .route(
            "/w/repositary/image/wrn/img/{name}",
            get(move || {
                h3.fetch_add(1, Ordering::SeqCst);
                let b = p1.clone();
                async move { ([(header::CONTENT_TYPE, "image/png")], b) }
            }),
        )
        .route(
            "/w/repositary/image/wrn_img/{name}",
            get(move || {
                h4.fetch_add(1, Ordering::SeqCst);
                let b = p2.clone();
                async move { ([(header::CONTENT_TYPE, "image/png")], b) }
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}"), hits)
}

#[tokio::test]
async fn nuri_collects_new_images_once_and_serves_history() {
    let (app, dir) = app("nuri");
    let (base, hits) = fake_nuri("KTKO50_202612070400_108_109.png").await;
    let conf =
        gn_collect::nuri::config(&|k: &str| (k == "GN_COLLECT_NURI_BASE").then(|| base.clone()))
            .unwrap()
            .unwrap();
    let n = gn_collect::nuri::Nuri::new(&conf).unwrap();
    let st = gn_collect::store::Store::open(&dir).unwrap();
    let t0 = NaiveDateTime::parse_from_str("202612071005", "%Y%m%d%H%M").unwrap();
    gn_collect::nuri::collect(&n, &st, t0).await.unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2 + 3, "목록 둘 + 그림 셋");
    // 다시 돌면 목록만(이름이 같은 그림은 받지 않는다)
    gn_collect::nuri::collect(&n, &st, t0 + chrono::TimeDelta::minutes(10))
        .await
        .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 5 + 2);
    let ok: i64 = st
        .con
        .query_row("SELECT ok FROM collect_log WHERE kind='nuri'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(ok, 1);

    let (c, v) = json(
        nuri(
            State(app.clone()),
            req(Method::GET, "/api/report-data/nuri", true),
        )
        .await,
    )
    .await;
    assert_eq!(c, StatusCode::OK);
    let imgs = v["images"].as_array().unwrap();
    let kinds: Vec<&str> = imgs.iter().map(|i| i["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["warn", "pre", "cmt"]);
    assert_eq!(imgs[0]["name"], "KTKO50_202612070400_108_109.png");
    assert_eq!(imgs[0]["issued"], "202612070400");
    assert_eq!(imgs[0]["at"], "202612071005");
    assert_eq!(imgs[0]["bytes"], 2000);
    assert_eq!(imgs[0]["path"], "wrn/img/KTKO50_202612070400_108_109.png");
    assert_eq!(imgs[2]["name"], "fax_wcmt_202612070430_159_5_1.png");
    assert_eq!(imgs[2]["issued"], "202612070430");
    // 받기 전 시각이면 없다
    let (_, v) = json(
        nuri(
            State(app.clone()),
            req(
                Method::GET,
                "/api/report-data/nuri?kind=warn&at=202612071000",
                true,
            ),
        )
        .await,
    )
    .await;
    assert_eq!(v["images"], serde_json::json!([]));
    // 그림 그대로
    let url = imgs[2]["url"].as_str().unwrap().to_owned();
    let r = nuri_img(State(app.clone()), req(Method::GET, &url, true)).await;
    assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
    let (c, b) = body(r).await;
    assert_eq!((c, b.len()), (StatusCode::OK, 5000));
    let r = nuri_img(
        State(app.clone()),
        req(Method::GET, "/api/report-data/nuri/img?name=none.png", true),
    )
    .await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    for bad in [
        "/api/report-data/nuri/img?name=../x",
        "/api/report-data/nuri/img",
    ] {
        let r = nuri_img(State(app.clone()), req(Method::GET, bad, true)).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad}");
    }

    // 특보가 바뀌면 새 지도 한 장 더 — 지난 것은 hours 로
    let (base2, _) = fake_nuri("KTKO50_202612071100_108_109.png").await;
    let conf2 =
        gn_collect::nuri::config(&|k: &str| (k == "GN_COLLECT_NURI_BASE").then(|| base2.clone()))
            .unwrap()
            .unwrap();
    let n2 = gn_collect::nuri::Nuri::new(&conf2).unwrap();
    gn_collect::nuri::collect(&n2, &st, t0 + chrono::TimeDelta::hours(1))
        .await
        .unwrap();
    let (_, v) = json(
        nuri(
            State(app.clone()),
            req(
                Method::GET,
                "/api/report-data/nuri?kind=warn&at=202612071200&hours=24",
                true,
            ),
        )
        .await,
    )
    .await;
    let names: Vec<&str> = v["images"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "KTKO50_202612071100_108_109.png",
            "KTKO50_202612070400_108_109.png"
        ]
    );
    let (_, v) = json(
        nuri(
            State(app.clone()),
            req(
                Method::GET,
                "/api/report-data/nuri?kind=warn&at=202612071030",
                true,
            ),
        )
        .await,
    )
    .await;
    assert_eq!(v["images"][0]["name"], "KTKO50_202612070400_108_109.png");
    for bad in [
        "/api/report-data/nuri?kind=x",
        "/api/report-data/nuri?hours=169",
        "/api/report-data/nuri?at=1",
    ] {
        let r = nuri(State(app.clone()), req(Method::GET, bad, true)).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn nuri_failure_is_reported_not_stored() {
    let dir = std::env::temp_dir().join(format!("gn-reportdata-nurifail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // 닿지 않는 loopback 포트
    let conf = gn_collect::nuri::config(&|k: &str| {
        (k == "GN_COLLECT_NURI_BASE").then(|| "http://127.0.0.1:9".to_string())
    })
    .unwrap()
    .unwrap();
    let n = gn_collect::nuri::Nuri::new(&conf).unwrap();
    let st = gn_collect::store::Store::open(&dir).unwrap();
    let e = gn_collect::nuri::collect(
        &n,
        &st,
        NaiveDateTime::parse_from_str("202612071005", "%Y%m%d%H%M").unwrap(),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(e.contains("특보 지도") && e.contains("날씨해설"), "{e}");
    let n: i64 = st
        .con
        .query_row("SELECT COUNT(*) FROM nuri_img", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// (지점, 시각, rn_hr1, rn_day, ta, quality)
type HourRow<'a> = (
    &'a str,
    &'a str,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    &'a str,
);

/// obs_hourly 에 가짜 정시 줄
fn put_hour(dir: &std::path::Path, rows: &[HourRow<'_>]) {
    let con = Connection::open(dir.join("gnweather.db")).unwrap();
    for (stn, tm, rn, day, ta, q) in rows {
        con.execute(
            "INSERT INTO obs_hourly (stn, tm, rn_hr1, rn_day, ta, quality, fetched_at, ws, wd, hm)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'x', NULL, NULL, NULL)",
            rusqlite::params![stn, tm, rn, day, ta, q],
        )
        .unwrap();
    }
}

async fn text(r: Response) -> (StatusCode, HeaderMap, String) {
    let h = r.headers().clone();
    let (c, b) = body(r).await;
    (c, h, String::from_utf8(b).unwrap())
}

/// 보고서 `rtable::snapshot`(var=RN) 그대로 — {stn: (RN_DAY, RN_HR1)}
fn report_rn(t: &str) -> std::collections::HashMap<String, (Option<f64>, Option<f64>)> {
    let num = |x: &str| x.parse::<f64>().ok().filter(|v| *v >= 0.0);
    t.trim()
        .split('\n')
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .filter(|p| p.len() >= 7)
        .map(|p| (p[1].to_string(), (num(p[4]), num(p[6]))))
        .collect()
}

#[tokio::test]
async fn aws_hourly_awsh_text_like_kma() {
    let (app, dir) = app("awsh");
    put_hour(
        &dir,
        &[
            (
                "155",
                "2026-12-07 01:00",
                Some(0.5),
                Some(12.5),
                Some(3.2),
                "ok",
            ),
            ("263", "2026-12-07 01:00", None, None, None, "missing"),
            (
                "255",
                "2026-12-07 01:00",
                Some(1.0),
                Some(2.0),
                Some(-1.5),
                "ok",
            ),
            (
                "155",
                "2026-12-07 03:00",
                Some(0.0),
                Some(13.0),
                Some(2.0),
                "ok",
            ),
        ],
    );
    let get = |uri: &str| aws_hourly(State(app.clone()), req(Method::GET, uri, true));
    // 한 정시(awsh.php 의 tm) · var=RN · authKey · help 는 버린다
    let (c, h, t) = text(
        get("/api/report-data/aws-hourly?format=awsh&var=RN&tm=202612070100&help=0&authKey=zz")
            .await,
    )
    .await;
    assert_eq!(c, StatusCode::OK);
    assert!(
        h[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert!(t.starts_with("#START7777\n# YYMMDDHHMI STN RE_SUM RE_QCM RN_DAY RN_DAY_MI RN_HR1\n#"));
    assert!(t.ends_with("#7777END\n"));
    let s = report_rn(&t);
    assert_eq!(s.len(), 2, "값 없는 263 은 줄이 없다: {t}");
    assert_eq!(s["155"], (Some(12.5), Some(0.5)));
    assert_eq!(s["255"], (Some(2.0), Some(1.0)));
    // 기온(var=TA) — 셋째 칸
    let (_, _, t) =
        text(get("/api/report-data/aws-hourly?format=awsh&var=TA&tm=202612070100").await).await;
    let ta: Vec<&str> = t
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split_whitespace().nth(2).unwrap())
        .collect();
    assert_eq!(ta, ["3.2", "-1.5"]);
    // 지점 고르기(stn=0 은 모두)
    let (_, _, t) =
        text(get("/api/report-data/aws-hourly?format=awsh&tm=202612070100&stn=255").await).await;
    assert_eq!(t.lines().filter(|l| !l.starts_with('#')).count(), 1);
    let (_, _, t) =
        text(get("/api/report-data/aws-hourly?format=awsh&tm=202612070100&stn=0").await).await;
    assert_eq!(t.lines().filter(|l| !l.starts_with('#')).count(), 2);
    // 분이 있으면 기상청처럼 머리줄만(0행)
    let (c, _, t) =
        text(get("/api/report-data/aws-hourly?format=awsh&tm=202612070110").await).await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!(t.lines().count(), 4);
    // 대시보드에 없는 정시 — 404(보고서는 pass · 직접 길로)
    let r = get("/api/report-data/aws-hourly?format=awsh&tm=202612070200").await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    // 기간(tm1 · tm2) — 빠진 정시는 머리에
    let (c, h, t) = text(
        get("/api/report-data/aws-hourly?format=awsh&var=RN&tm1=202612070100&tm2=202612070300")
            .await,
    )
    .await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!(h["x-gn-missing"], "202612070200");
    assert_eq!(h["x-gn-missing-count"], "1");
    let times: Vec<&str> = t
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(times, ["202612070100", "202612070100", "202612070300"]);
    // JSON 꼴도 tm 을 받는다
    let (c, v) = json(get("/api/report-data/aws-hourly?tm=202612070100").await).await;
    assert_eq!(c, StatusCode::OK);
    assert_eq!(v["rows"].as_array().unwrap().len(), 3);
    for bad in [
        "/api/report-data/aws-hourly?format=awsh&var=WS&tm=202612070100",
        "/api/report-data/aws-hourly?format=csv&tm=202612070100",
        "/api/report-data/aws-hourly?format=awsh&tm=202612070100&from=202612070100",
        "/api/report-data/aws-hourly?from=202612070100&tm1=202612070100",
        "/api/report-data/aws-hourly?tm=202612070110",
        "/api/report-data/aws-hourly?format=awsh&tm1=202612070110&tm2=202612070300",
    ] {
        assert_eq!(get(bad).await.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 가짜 공공데이터포털 조위(loopback) — 받은 serviceKey 를 센다
async fn fake_tide() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let s2 = seen.clone();
    let app = Router::new().route(
        "/tide",
        get(move |q: axum::extract::RawQuery| {
            let s2 = s2.clone();
            async move {
                let q = q.0.unwrap_or_default();
                s2.lock().unwrap().push(q.clone());
                let date = q
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("reqDate="))
                    .unwrap_or("")
                    .to_owned();
                let d = format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..8]);
                let body = serde_json::json!({
                    "header": {"resultCode": "00", "resultMsg": "NORMAL_SERVICE"},
                    "body": {"items": {"item": [
                        {"obsvtrNm": "거제도", "obsrvnDt": format!("{d} 00:00"), "bscTdlvHgt": 101.0, "tdlvHgt": 100.5},
                        {"obsvtrNm": "거제도", "obsrvnDt": format!("{d} 00:10"), "bscTdlvHgt": null, "tdlvHgt": 104}
                    ]}, "numOfRows": 144, "pageNo": 1, "totalCount": 2}
                });
                ([(header::CONTENT_TYPE, "application/json")], body.to_string())
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}/tide"), seen)
}

#[tokio::test]
async fn tide_fetches_days_outside_memory_on_request() {
    let (mut app, dir) = app("tidefetch");
    let (url, seen) = fake_tide().await;
    let t = crate::tide::Tide::new(
        |k| match k {
            "GN_TIDE" => Some("1".into()),
            "GN_TIDE_URL" => Some(url.clone()),
            "GN_TIDE_KEY" => Some("fake+key".into()),
            "GN_TIDE_EVERY" => Some("0".into()),
            _ => None,
        },
        true,
    )
    .unwrap()
    .unwrap();
    app.tide = Some(t);
    // 보고서 tide.rs 가 묻는 꼴 그대로(오늘 · 내일, 네 지점)
    let today = chrono::Local::now().date_naive();
    for code in ["DT_0062", "DT_0029", "DT_0014", "DT_0016"] {
        for n in 0..=1 {
            let d = (today + chrono::TimeDelta::days(n))
                .format("%Y%m%d")
                .to_string();
            let uri = format!(
                "/api/report-data/tide?serviceKey=x&type=json&obsCode={code}&reqDate={d}&min=10&numOfRows=144&pageNo=1"
            );
            let (c, v) = json(tide(State(app.clone()), req(Method::GET, &uri, true)).await).await;
            assert_eq!(c, StatusCode::OK, "{uri} {v}");
            // 보고서 파서: resultCode "00" · obsrvnDt '%Y-%m-%d %H:%M' · tdlvHgt 숫자
            assert_eq!(v["header"]["resultCode"], "00");
            let items = v["body"]["items"]["item"].as_array().unwrap();
            let pts: Vec<(NaiveDateTime, f64)> = items
                .iter()
                .filter_map(|x| {
                    Some((
                        NaiveDateTime::parse_from_str(x["obsrvnDt"].as_str()?, "%Y-%m-%d %H:%M")
                            .ok()?,
                        x["tdlvHgt"].as_f64()?,
                    ))
                })
                .collect();
            assert_eq!(pts.len(), 2);
            assert_eq!(pts[1].1, 104.0);
            assert_eq!(items[0]["bscTdlvHgt"], 101.0);
        }
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 8);
    // 대시보드 키로(보고서가 준 serviceKey=x 가 아니라), min=10 · 하루치
    assert!(
        seen.iter().all(|q| q.contains("serviceKey=fake%2Bkey")
            && q.contains("min=10")
            && q.contains("numOfRows=144")),
        "{seen:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 가짜 원본 등급 그림(raw_<anal>.png)을 둔 산사태 저장 폴더
fn slide_store(tag: &str, anal: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gn-slide-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let g = super::slide::tests::fake();
    let png = crate::watch::sansatai::risk::cells_png(
        &g.g,
        g.w,
        g.h,
        crate::watch::sansatai::risk::GradeSet::upto(5),
        1,
    )
    .unwrap();
    std::fs::write(d.join(format!("raw_{anal}.png")), png).unwrap();
    d
}

/// 보고서 slide.rs 가 위험도 그림에서 등급을 세는 규칙 그대로(알파 128 이상 · 색 ±24)
fn count_grades(png: &[u8]) -> ([u64; 5], u64, (u32, u32)) {
    const RGB: [[u8; 3]; 5] = [
        [255, 0, 0],
        [255, 201, 0],
        [182, 255, 142],
        [48, 194, 255],
        [0, 0, 255],
    ];
    // 이 판의 image 상자는 jpeg 만 — png 상자로 RGBA 를 푼다
    let mut dec = png::Decoder::new(std::io::Cursor::new(png));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0u8; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let mut n = [0u64; 5];
    let mut clear = 0;
    for p in buf[..info.buffer_size()].chunks(4) {
        if p[3] < 128 {
            clear += 1;
            continue;
        }
        if let Some(g) = RGB
            .iter()
            .position(|c| (0..3).all(|k| (c[k] as i32 - p[k] as i32).abs() <= 24))
        {
            n[g] += 1;
        }
    }
    (n, clear, (info.width, info.height))
}

#[tokio::test]
async fn slide_img_draws_the_report_box_from_stored_grades() {
    let (app, dir) = app("slide");
    let store = slide_store("ok", "2026120710");
    let call = |uri: &str| {
        let store = store.clone();
        slide_with(&app, req(Method::GET, uri, true), move |anal| {
            Some((store, anal.or(Some("2026120710".into()))))
        })
    };
    let r = call("/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=172&h=180").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["x-anal"], "2026120710");
    let (_, b) = body(r).await;
    let (n, clear, dim) = count_grades(&b);
    assert_eq!(dim, (172, 180));
    assert!(n[0] > 0 && n[4] > 0 && n[1] == 0, "{n:?}");
    assert!(clear > 0, "위도 35° 남쪽은 투명");
    assert_eq!(n.iter().sum::<u64>() + clear, 172 * 180);
    // g=1 — 5등급은 투명
    let (_, b) = body(
        call("/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=172&h=180&g=1").await,
    )
    .await;
    let (n1, _, _) = count_grades(&b);
    assert_eq!((n1[0], n1[4]), (n[0], 0));
    // 3857 미터 상자도 같은 그림
    let m = super::slide::parse_bbox("127.55,34.47,129.27,35.95", "4326").unwrap();
    let (_, b2) = body(
        call(&format!(
            "/api/report-data/slide-img?srs=3857&bbox={},{},{},{}&w=172&h=180",
            m[0], m[1], m[2], m[3]
        ))
        .await,
    )
    .await;
    assert_eq!(count_grades(&b2).0, n);
    // 저장 격자 밖 — 404(지어내지 않는다)
    let r = call("/api/report-data/slide-img?bbox=126.0,34.47,129.27,35.95&w=10&h=10").await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let (_, v) = json(r).await;
    assert!(v["detail"].as_str().unwrap().contains("밖으로"), "{v}");
    // 그 분석의 원본이 없다 — 404
    let r =
        call("/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=10&h=10&anal=2026120100")
            .await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    // 산사태 수집 꺼짐 — 503
    let r = slide_with(
        &app,
        req(
            Method::GET,
            "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=10&h=10",
            true,
        ),
        |_| None,
    )
    .await;
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    for bad in [
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27&w=10&h=10",
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=0&h=10",
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=5000&h=10",
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=4096&h=4096",
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=10&h=10&g=6",
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=10&h=10&srs=5186",
        "/api/report-data/slide-img?bbox=127.55,34.47,129.27,35.95&w=10&h=10&anal=1",
    ] {
        assert_eq!(call(bad).await.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let _ = std::fs::remove_dir_all(&store);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 가짜 브이월드 WMTS(loopback) — 받은 경로를 센다. 키가 `bad` 면 200 + 글(브이월드 오류 꼴)
async fn fake_vworld() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let s2 = seen.clone();
    let app = Router::new().fallback(move |uri: axum::http::Uri| {
        let s2 = s2.clone();
        async move {
            let p = uri.path().to_owned();
            s2.lock().unwrap().push(p.clone());
            if p.contains("/bad/") {
                return (
                    [(header::CONTENT_TYPE, "text/xml")],
                    b"<error>key bad</error>".to_vec(),
                );
            }
            let ct = if p.ends_with(".jpeg") {
                "image/jpeg"
            } else {
                "image/png"
            };
            (
                [(header::CONTENT_TYPE, ct)],
                format!("TILE{p}").into_bytes(),
            )
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}/req/wmts/1.0.0"), seen)
}

#[tokio::test]
async fn vworld_tile_fetches_once_and_hides_the_key() {
    let (base, seen) = fake_vworld().await;
    let v = vworld::Vworld::new(&|k: &str| match k {
        "GN_VWORLD_TILE_URL" => Some(base.clone()),
        "GN_GEOCODE_KEY" => Some("SECRET-KEY".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    let t = vworld::Tile::parse("Satellite", "10", "873", "401").unwrap();
    let r = v.tile(t.clone()).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(r.headers()["x-gn-cache"], "miss");
    let (_, b) = body(r).await;
    // 브이월드 주소 차례 …/{key}/{layer}/{z}/{y}/{x}.{ext} — slide.rs 와 같다, 바이트 그대로
    assert_eq!(
        b,
        b"TILE/req/wmts/1.0.0/SECRET-KEY/Satellite/10/401/873.jpeg"
    );
    let r = v.tile(t).await;
    assert_eq!(r.headers()["x-gn-cache"], "hit");
    assert_eq!(seen.lock().unwrap().len(), 1, "두 번째는 기억에서");
    // 기억은 200장까지
    for x in 0..205u32 {
        let _ = v
            .tile(vworld::Tile::parse("Hybrid", "10", &x.to_string(), "401").unwrap())
            .await;
    }
    assert_eq!(v.cache_len(), vworld::CACHE_N);
    // 그림이 아닌 답 · 닿지 않음 — 502, 키는 글에 없다
    let bad = vworld::Vworld::new(&|k: &str| match k {
        "GN_VWORLD_TILE_URL" => Some(base.clone()),
        "GN_GEOCODE_KEY" => Some("bad".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    let r = bad
        .tile(vworld::Tile::parse("Base", "7", "109", "49").unwrap())
        .await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    let (_, b) = body(r).await;
    assert!(
        !String::from_utf8_lossy(&b).contains("bad<"),
        "브이월드 글을 넘기지 않는다"
    );
    let off = vworld::Vworld::new(&|k: &str| match k {
        "GN_VWORLD_TILE_URL" => Some("http://127.0.0.1:9".into()),
        "GN_GEOCODE_KEY" => Some("SECRET-KEY".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    let r = off
        .tile(vworld::Tile::parse("Base", "7", "109", "49").unwrap())
        .await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    let (_, b) = body(r).await;
    assert!(!String::from_utf8_lossy(&b).contains("SECRET"));
}

#[tokio::test]
async fn vworld_tile_route_checks_params_then_switch() {
    let (app, dir) = app("vw");
    let get = |uri: &str| vworld_tile(State(app.clone()), req(Method::GET, uri, true));
    for bad in [
        "/api/report-data/vworld-tile?layer=Foo&z=7&x=1&y=1",
        "/api/report-data/vworld-tile?layer=Base&z=7&x=128&y=1",
        "/api/report-data/vworld-tile?layer=Base&z=7&x=1",
    ] {
        assert_eq!(get(bad).await.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    // 시험에서는 스위치를 켜지 않는다 — 503
    let r = get("/api/report-data/vworld-tile?layer=Base&z=7&x=109&y=49").await;
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    let _ = std::fs::remove_dir_all(&dir);
}
