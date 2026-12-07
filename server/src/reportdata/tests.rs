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

use super::{aws_hourly, gate_with, nuri, nuri_img, tide};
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
    ] {
        let r = match uri.split('?').next().unwrap() {
            "/api/report-data/aws-hourly" => {
                aws_hourly(State(app.clone()), req(Method::GET, uri, false)).await
            }
            "/api/report-data/tide" => tide(State(app.clone()), req(Method::GET, uri, false)).await,
            "/api/report-data/nuri" => nuri(State(app.clone()), req(Method::GET, uri, false)).await,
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
    // 아직 받은 예측이 없으면 503
    let r = tide(State(app.clone()), req(Method::GET, uri, true)).await;
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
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
    // 받지 않은 지점 503 · 받아 둔 밖의 날 404 · 틀린 꼴 400
    let r = tide(
        State(app.clone()),
        req(
            Method::GET,
            "/api/report-data/tide?obsCode=DT_0029&reqDate=20261207",
            true,
        ),
    )
    .await;
    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    let r = tide(
        State(app.clone()),
        req(
            Method::GET,
            "/api/report-data/tide?obsCode=DT_0062&reqDate=20261220",
            true,
        ),
    )
    .await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    for bad in [
        "/api/report-data/tide?obsCode=DT_9999&reqDate=20261207",
        "/api/report-data/tide",
        "/api/report-data/tide?obsCode=DT_0062",
        "/api/report-data/tide?obsCode=DT_0062&reqDate=2026127",
        "/api/report-data/tide?obsCode=DT_0062&reqDate=20261332",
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
