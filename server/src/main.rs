//! 경남 기상 대시보드 Rust 판 — 서버(docs/PORTING.md · docs/CUTOVER.md).
//!
//! 옮긴 경로는 아래 `Router` 에 하나씩 붙이고, 나머지는 전부 파이썬 판(gn-monitor)으로 그대로 넘긴다.
//! 넘길 때 방법 · 경로 · 쿼리 · 머리글(쿠키 포함) · 본문을 바꾸지 않는다. 운영은 `GN_NO_PYTHON=1`(nopy.rs) — 넘기지 않고 Rust 가 혼자 답한다.

mod account;
mod ai;
mod aiwatch;
mod alertage;
mod alerts;
mod auth;
mod cases;
mod clear;
mod clock;
mod collectwatch;
mod conf;
mod contacts;
/// 파이썬 `json.loads`(오류 글까지) · `str()` · `repr()` — 수집기(collect)와 같은 파일
#[allow(dead_code)]
#[path = "../../collect/src/pyjson.rs"]
mod cpyjson;
/// 파이썬 `bytes.decode("euc-kr", errors="replace")` — 수집기와 같은 파일
#[allow(dead_code)]
#[path = "../../collect/src/text.rs"]
mod ctext;
mod cutover;
mod db;
mod docs;
mod edit;
mod events;
mod flood;
mod forecast;
mod geocode;
mod grid;
mod gridcalc;
mod gridnum;
mod its;
mod keys;
mod layers;
mod live;
mod llm;
mod mapset;
mod meeting;
mod minute;
mod nopy;
mod obs;
mod ops;
mod origin;
mod outbound;
mod pages;
mod pccheck;
mod ported;
mod proxy;
mod py;
mod pyjson;
mod pyval;
mod pyzip;
mod qpf;
mod query;
mod rain;
mod raw;
mod regions;
mod reply;
mod reportdata;
mod reports;
mod repui;
mod river;
mod runner;
mod runtime;
mod safety;
mod samples;
mod schema;
mod screens;
mod script;
mod scrypt;
mod setting;
mod share;
mod short;
mod sites;
mod situation;
mod temp;
mod terrain;
mod tide;
mod tiles;
mod via;
mod watch;
mod wiki;
mod wind;
mod write;

use std::{net::SocketAddr, sync::Arc};

use axum::{Router, extract::DefaultBodyLimit, middleware, routing::any};
use tower_http::compression::{CompressionLayer, Predicate, predicate::SizeAbove};
use tracing_subscriber::EnvFilter;

#[derive(Clone)]
pub struct AppState {
    pub up: proxy::Upstream,
    pub db: Option<db::Db>,
    /// 보고서 서버 · 텔레그램을 부르는 스위치(GN_REPORTS=1) — 꺼져 있으면 None(보고서 창은 전부 파이썬 판으로)
    pub out: Option<Arc<outbound::Outbound>>,
    /// 조위 수집 스위치(GN_TIDE=1) — 꺼져 있으면 None(`/api/tide` 는 파이썬 판으로, 바깥 요청 0)
    pub tide: Option<Arc<tide::Tide>>,
}

fn main() -> anyhow::Result<()> {
    // 도커 HEALTHCHECK — `gn-server healthcheck`(127.0.0.1 의 /healthz 만 묻고 끝난다, cutover.rs)
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        std::process::exit(cutover::healthcheck_cli());
    }
    // PC 앱 [자료 비우기] — 수집 자료만 비우고 끝난다(clear.rs)
    if std::env::args().nth(1).as_deref() == Some("clear-collected") {
        std::process::exit(clear::cli(std::env::args().nth(2)));
    }
    // 받는 곳 gisang.day(GN_ORIGIN) — PC 런처가 띄운 '서버에서 받기': 수집 · DB 없이 서버 자료만 보여 준다(origin.rs).
    // 당분간은 옛 판 앱이 '자체 API'로 띄운 것도 같은 모양으로(via.rs)
    if let Some(o) = origin::from_env().or_else(via::from_env) {
        let (base, key) = o?;
        return origin_main(base, key);
    }
    // 키 파일(GN_KEYS_FILE) → 비어 있는 환경변수 — 런타임(스레드)을 만들기 전에(keys.rs)
    keys::preload();
    // 화면에서 넣은 키 때문에 못 떴으면 다음에는 빼고 켜게 적어 둔다(keys/win.rs — GN_KEYS_WIN=1 일 때만)
    let end = serve();
    keys::win::ended(&end);
    end
}

#[tokio::main]
async fn origin_main(base: String, key: String) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_ansi(cutover::ansi())
        .init();
    origin::serve(base, key).await
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    cutover::mark_start();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        // 색 글자(ANSI)는 터미널일 때만 — docker logs 에 이스케이프가 섞이지 않게(cutover.rs)
        .with_ansi(cutover::ansi())
        .init();
    keys::announce();

    let upstream = std::env::var("GN_UPSTREAM").unwrap_or_else(|_| "http://127.0.0.1:8000".into());
    let bind: SocketAddr = std::env::var("GN_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8002".into())
        .parse()?;

    // state 폴더(gnweather.db) — 없으면 옮긴 경로도 모두 파이썬 판으로 넘긴다(운영은 늘 있다).
    let db = std::env::var_os("GN_STATE").map(|p| db::Db::new(p.into()));
    // DB 만들기 · 고치기(db.init) — GN_NO_PYTHON=1 · GN_DB_INIT=1 일 때만(schema.rs)
    schema::prepare(db.as_ref())?;
    // 스방(GN_BANGJAE=1 — 보고서 PC 앱 [런처 열기]가 행망 PC 에서만 켠다): 10분마다 bangjae_rain · bangjae_hourly(collect bangjae.rs)
    if let (Some(c), Some(st)) = (
        gn_collect::bangjae::Conf::from_env(|k| std::env::var(k).ok()),
        std::env::var_os("GN_STATE"),
    ) {
        tokio::spawn(gn_collect::bangjae::run_loop(c, st.into()));
        tracing::info!("스방 수집 켜짐(GN_BANGJAE=1)");
    }
    let state = AppState {
        up: proxy::Upstream::new(&upstream)?,
        tide: tide::Tide::from_env(db.as_ref())?,
        db,
        out: outbound::Outbound::from_env()?,
    };
    // 조위(GN_TIDE=1) — Rust 가 자기 메모리에 따로 모은다(파이썬 판 수집도 그대로 돈다 — 호출이 두 배)
    match (&state.tide, &state.db) {
        (Some(t), Some(db)) => {
            tracing::warn!(
                "조위 스위치 켜짐(GN_TIDE=1) — /api/tide 를 Rust 가 답하고 조위 API 를 따로 부른다"
            );
            t.start(db.clone());
        }
        _ => tracing::info!("조위 스위치 꺼짐 — /api/tide 는 파이썬 판으로 넘긴다"),
    }
    match &state.out {
        Some(o) => tracing::warn!(
            report = %o.report,
            telegram = o.tg.is_some(),
            "바깥 호출 스위치 켜짐(GN_REPORTS=1) — 보고서 창 일부를 Rust 가 보고서 서버에 직접 묻는다"
        ),
        None => tracing::info!("바깥 호출 스위치 꺼짐 — 보고서 창은 파이썬 판으로 넘긴다"),
    }

    // 4단계 쓰기 — GN_WRITE=1 과 쓸 수 있는 GN_STATE 가 같이 있을 때만(없으면 오늘처럼 전부 파이썬 판으로)
    let writes = write::Writes::from_env(state.db.as_ref())?;
    match &writes {
        Some(_) => tracing::warn!(
            "쓰기 스위치 켜짐(GN_WRITE=1) — 로그인 · 계정 · 화면 저장 · 게시판 · 판단 기록 · 설정 일부를 Rust 가 쓴다"
        ),
        None => {
            tracing::info!("쓰기 스위치 꺼짐 — 쓰기는 전부 파이썬 판으로 넘긴다, DB 는 읽기 전용")
        }
    }
    // 현장 사진(GN_REPLY_PHOTO=1) — 링크 페이지 사진을 Rust 가 다시 써 state/replies 에. 쓰기 스위치도 있어야 한다
    if reply::photo::from_env(writes.is_some())? {
        tracing::warn!(
            "사진 스위치 켜짐(GN_REPLY_PHOTO=1) — 현장 링크 페이지 사진 중 파이썬 판이 틀림없이 받을 꼴을 Rust 가 다시 써 state/replies 에 쓴다"
        );
    }
    // 17시 대기(GN_REPORTS_TICK=1) — 걸기 · 풀기 · 1분 스케줄러를 Rust 가. 상태 파일을 쓰므로 쓰기 스위치도 있어야 한다
    if let Some(o) = state.out.clone().filter(|o| o.tick) {
        let (Some(_), Some(db)) = (&writes, &state.db) else {
            anyhow::bail!("GN_REPORTS_TICK=1 은 GN_WRITE=1(쓸 수 있는 GN_STATE)과 같이 켠다");
        };
        tracing::warn!(
            "17시 대기 스위치 켜짐(GN_REPORTS_TICK=1) — reports_wait.json 을 Rust 가 쓴다, 파이썬 판 스케줄러(reportwait)는 꺼져 있어야 한다"
        );
        // 1분 스케줄러. GN_REPORTS_TICK_EVERY=0 이면 걸 때의 한 바퀴만(파이썬 판 --no-collect 처럼 — 비교 시험용)
        let every = std::env::var("GN_REPORTS_TICK_EVERY").unwrap_or_else(|_| "60".into());
        match every.parse::<u64>() {
            Ok(0) => tracing::warn!("17시 대기 1분 스케줄러 끔(GN_REPORTS_TICK_EVERY=0)"),
            Ok(n) => reports::wait_start(o, db.state.clone(), n),
            Err(_) => anyhow::bail!("GN_REPORTS_TICK_EVERY 는 초(정수)"),
        }
    }
    // AI · 위키 읽기(GN_AI_WIKI=1) — 파이썬 판과 같은 위키 폴더를 읽기 전용으로 붙였을 때만
    match wiki::Wiki::from_env()? {
        Some(w) => {
            tracing::warn!(
                "위키 스위치 켜짐(GN_AI_WIKI=1) — 판정값 · 단계 · 위키 읽기 일부를 Rust 가 답한다"
            );
            let _ = wiki::SWITCH.set(w);
        }
        None => tracing::info!("위키 스위치 꺼짐 — AI · 위키 경로는 파이썬 판으로 넘긴다"),
    }
    // 지구 좌표(GN_GEOCODE=1) — 브이월드를 Rust 가 따로 부르고 메모리에만(약관). 꺼져 있으면(기본) 아무것도 하지 않는다
    match geocode::Geo::from_env(state.db.as_ref())? {
        Some(g) => {
            tracing::warn!(
                "지구 좌표 스위치 켜짐(GN_GEOCODE=1) — /api/geocode · /api/districts · /geo 를 Rust 가 답하고 브이월드를 따로 부른다"
            );
            let _ = geocode::SWITCH.set(g.clone());
            g.run();
        }
        None => tracing::info!(
            "지구 좌표 스위치 꺼짐 — /api/geocode · /api/districts 는 파이썬 판으로 넘긴다"
        ),
    }
    // 보고서 서버용 브이월드 타일(GN_VWORLD_TILE_URL) — 요청 때만 바깥을 부른다, 없으면(기본) 503
    match reportdata::vworld::Vworld::new(&|k: &str| std::env::var(k).ok())? {
        Some(v) => {
            tracing::warn!(
                live = v.live,
                "브이월드 타일 길 켜짐(GN_VWORLD_TILE_URL) — /api/report-data/vworld-tile 이 요청 때 대시보드 키로 받는다"
            );
            let _ = reportdata::vworld::SWITCH.set(std::sync::Arc::new(v));
        }
        None => tracing::info!("브이월드 타일 길 꺼짐 — /api/report-data/vworld-tile 은 503"),
    }
    // 하천 · ITS · 산사태 · 저수지(GN_RIVER · GN_ITS · GN_SAFETY) — 꺼져 있으면(기본) 아무것도 하지 않는다(live.rs)
    live::start(state.db.as_ref(), writes.is_some())?;
    // 침수흔적도(GN_SAFETY_FLOOD_KEY — 산사태 스위치와 같이) — 없으면(기본) 아무것도 하지 않는다(flood.rs)
    flood::start(state.db.as_ref())?;
    // 법령 · rhwp 감시 · 산사태정보시스템(GN_LAW · GN_RHWP · GN_SANSATAI) — 꺼져 있으면(기본) 아무것도 하지 않는다(watch.rs)
    watch::start(state.db.as_ref(), writes.is_some())?;
    // 기상청 대신 받기(GN_KMA_PASS=1) — 꺼져 있으면(기본) /api/kma/pass 는 파이썬 판으로(바깥 요청 0)
    raw::pass::Pass::start(state.db.as_ref().map(|d| d.state.as_path()))?;
    // AI 기준 근접 알림(GN_AIWATCH=1, 갈아타기 전용) — 꺼져 있으면(기본) 아무것도 하지 않는다(aiwatch.rs)
    aiwatch::start(&state, writes.is_some())?;
    // 운영 수집 고리(GN_COLLECT_ALL=1, 최종 갈아타기 전용) — 꺼져 있으면(기본) 아무것도 하지 않는다(runner.rs)
    runner::start(&state, writes.is_some())?;
    // PC 가 직접 모으는 중(GN_SELF_OK=1)이면 나스를 살피다 돌아오면 그만 부른다 — 서버에서는 아무것도 하지 않는다(via.rs)
    via::watch()?;
    // 수집 지킴이(GN_COLLECT_ALERT=1) — 특보 수집이 끊기면 텔레그램 한 통. 꺼져 있으면(기본) 아무것도 하지 않는다(collectwatch.rs)
    collectwatch::start(state.db.as_ref(), writes.is_some())?;
    // 파이썬 판 없이(GN_NO_PYTHON=1, 갈아타기 전용) — 꺼져 있으면(기본) 아무것도 하지 않는다(nopy.rs)
    nopy::start(&state, writes.is_some())?;
    let app = router(state, writes);

    tracing::info!(%bind, %upstream, "gn-server 시작 — 안 옮긴 경로는 파이썬 판으로 넘긴다");
    let listener = tokio::net::TcpListener::bind(bind).await?;
    keys::win::up();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(cutover::shutdown_signal())
    .await?;
    tracing::info!("gn-server 끝");
    Ok(())
}

/// 경로 표 — 옮긴 읽기 경로 + (스위치가 켜졌으면) 쓰기 문. 나머지는 파이썬 판으로 넘긴다.
/// 없앤 시연(스냅숏) 경로 — `/api/snaps` · `/api/snaps/{이름}` · `/snap/{이름}`. 시연 서버(gn-demo)와 굳히기는 2026-12 에 없앴다.
async fn demo_gone() -> axum::response::Response {
    let mut res = ported::json(&serde_json::json!({
        "detail": "시연(스냅숏) 기능은 없앴다 — 재현 사례(?case=)는 그대로 쓴다",
    }));
    *res.status_mut() = axum::http::StatusCode::GONE;
    res
}

fn router(state: AppState, writes: Option<Arc<write::Writes>>) -> Router {
    // 파이썬 판 GZipMiddleware(minimum_size=2000)와 같게 — 넘긴 응답은 파이썬 판이 누른 그대로 둔다
    let gzip = CompressionLayer::new().compress_when(
        SizeAbove::new(2000).and(tower_http::compression::predicate::NotForContentType::IMAGES),
    );

    let app = Router::new()
        // 옮긴 경로는 여기에
        .route("/api/alerts", any(alerts::handle).layer(gzip.clone()))
        .route("/api/minute", any(minute::handle).layer(gzip.clone()))
        .route("/api/rain", any(rain::handle).layer(gzip.clone()))
        .route("/api/forecast", any(forecast::handle).layer(gzip.clone()))
        .route("/api/short", any(short::handle).layer(gzip.clone()))
        .route("/api/qpf", any(qpf::frames).layer(gzip.clone()))
        .route("/api/qpf/legend", any(qpf::legend).layer(gzip.clone()))
        .route("/api/grid/geo/{name}", any(grid::geo).layer(gzip.clone()))
        .route("/api/grid/cases", any(grid::cases).layer(gzip.clone()))
        .route("/api/grid/case/{slug}", any(grid::case).layer(gzip.clone()))
        .route("/api/grid/flow", any(grid::flow).layer(gzip.clone()))
        .route(
            "/api/grid/meta",
            any(gridcalc::meta_route).layer(gzip.clone()),
        )
        .route("/api/grid/sigun", any(gridcalc::sigun).layer(gzip.clone()))
        .route(
            "/api/grid/stations",
            any(gridcalc::stations_route).layer(gzip.clone()),
        )
        .route("/api/grid/emd", any(gridcalc::emd).layer(gzip.clone()))
        .route(
            "/api/grid/acctable",
            any(gridcalc::acctable).layer(gzip.clone()),
        )
        // 격자 파일은 이미 gzip(Content-Encoding) — 그 밖의 /api/grid/{이름} 은 파이썬 판으로
        .route("/api/grid/{layer}", any(grid::layer))
        .route("/api/heat", any(obs::heat).layer(gzip.clone()))
        .route("/api/cold", any(obs::cold).layer(gzip.clone()))
        .route("/api/wind", any(wind::handle).layer(gzip.clone()))
        .route("/api/temp", any(temp::handle).layer(gzip.clone()))
        .route(
            "/api/temp/stations",
            any(temp::stations).layer(gzip.clone()),
        )
        .route("/api/snow", any(layers::snow).layer(gzip.clone()))
        .route("/api/bangjae", any(layers::bangjae).layer(gzip.clone()))
        .route("/api/bangjae/state", any(layers::bangjae_state))
        .route("/api/events", any(events::list).layer(gzip.clone()))
        .route("/api/events/{eid}", any(events::one).layer(gzip.clone()))
        .route("/api/posts", any(layers::posts).layer(gzip.clone()))
        .route("/api/posts/popup", any(layers::popups).layer(gzip.clone()))
        .route(
            "/api/sansatai/history",
            any(layers::sansatai_history).layer(gzip.clone()),
        )
        .route("/api/safety/flood", any(layers::flood).layer(gzip.clone()))
        .route(
            "/api/slide/vuln",
            any(layers::slide_vuln).layer(gzip.clone()),
        )
        .route("/api/clock.js", any(script::clock_js).layer(gzip.clone()))
        .route("/api/prefs.js", any(script::prefs_js).layer(gzip.clone()))
        .route("/api/settings", any(conf::settings).layer(gzip.clone()))
        .route("/api/settings/saver", any(conf::saver).layer(gzip.clone()))
        .route("/api/demo", any(cases::list).layer(gzip.clone()))
        .route("/api/demo/{slug}", any(cases::one).layer(gzip.clone()))
        .route("/api/ai/decisions", any(ai::decisions).layer(gzip.clone()))
        .route("/api/ai/shrt_emd", any(ai::shrt_emd).layer(gzip.clone()))
        .route("/api/ai/emdwin", any(gridcalc::emdwin).layer(gzip.clone()))
        .route("/api/ai/ante", any(gridcalc::ante).layer(gzip.clone()))
        .route("/api/bivar", any(gridcalc::bivar).layer(gzip.clone()))
        // 보고서 앱 화면(PC 앱과 같은 화면) — 보고서 서버로 넘긴다(repui.rs)
        .route("/rep", any(repui::handle))
        .route("/rep/{*rest}", any(repui::handle).layer(gzip.clone()))
        .route("/api/reports/wait", any(reports::wait).layer(gzip.clone()))
        .route(
            "/api/reports/wait/file",
            any(reports::wait_file).layer(gzip.clone()),
        )
        // 바깥 호출 스위치(GN_REPORTS=1)가 꺼져 있으면 아래 다섯은 처리기 첫 줄에서 그대로 넘긴다
        .route("/api/reports", any(reports::listing).layer(gzip.clone()))
        .route(
            "/api/reports/progress",
            any(reports::progress).layer(gzip.clone()),
        )
        .route(
            "/api/reports/phrases",
            any(reports::phrases).layer(gzip.clone()),
        )
        .route(
            "/api/reports/logos",
            any(reports::logos).layer(gzip.clone()),
        )
        .route(
            "/api/reports/logos/img",
            any(reports::logo_img).layer(gzip.clone()),
        )
        .route("/api/qpf/{tmfc}/{file}", any(qpf::frame))
        // 보고서 샘플 · 공유 링크 · 연락처 잠금 상태(읽기) — samples.rs · share.rs · contacts.rs
        .route(
            "/api/reports/sample/{rid}",
            any(samples::handle).layer(gzip.clone()),
        )
        .route(
            "/api/reports/sample/{rid}/{file}",
            any(samples::handle).layer(gzip.clone()),
        )
        .route("/t/{token}", any(share::handle).layer(gzip.clone()))
        .route(
            "/t/{token}/data.json",
            any(share::handle).layer(gzip.clone()),
        )
        .route(
            "/api/settings/contacts-pin",
            any(contacts::pin).layer(gzip.clone()),
        )
        .route("/api/contacts", any(contacts::list).layer(gzip.clone()))
        // 현장 회신 읽기 — reply.rs(위키가 드는 것은 위키 스위치가 꺼져 있으면 넘긴다)
        .route("/api/reply/list", any(reply::list).layer(gzip.clone()))
        .route(
            "/api/reply/board",
            any(reply::board_route).layer(gzip.clone()),
        )
        .route(
            "/api/reply/history",
            any(reply::history_route).layer(gzip.clone()),
        )
        .route(
            "/api/field/actions",
            any(reply::field_actions).layer(gzip.clone()),
        )
        .route(
            "/api/districts/shapes",
            any(reply::shapes).layer(gzip.clone()),
        )
        .route("/r/{token}", any(reply::page).layer(gzip.clone()))
        .route("/r/{token}/data", any(reply::page).layer(gzip.clone()))
        .route(
            "/r/{token}/photo/{id}",
            any(reply::page).layer(gzip.clone()),
        )
        // 파이썬 판 메모리 값(state/runtime.json) — runtime.rs. 파일이 없거나 오래되면 넘긴다
        .route("/api/status", any(runtime::status).layer(gzip.clone()))
        // 행망 PC 자가 점검 보고 읽기(쓰기 POST 는 가장 바깥 층 — pccheck::post_layer)
        .route("/api/pc/report", axum::routing::get(pccheck::get_route))
        .route("/api/origin", any(runtime::origin).layer(gzip.clone()))
        // 시연(스냅숏) 기능은 없앴다 — 옛 화면 · 북마크가 부르면 410
        .route("/api/snaps", any(demo_gone))
        .route("/api/snaps/{name}", any(demo_gone))
        .route("/snap/{name}", any(demo_gone))
        // 보고서 서버가 기상청 대신 읽는 원자료 — raw.rs(기계 열쇠는 파이썬 판에 물어 증명될 때만)
        .route("/api/alerts/raw", any(raw::alerts_raw).layer(gzip.clone()))
        .route("/api/kma/raw", any(raw::kma_raw).layer(gzip.clone()))
        // 보고서 서버용 읽기(파이썬 판에 없던 새 경로 — reportdata.rs, docs/REPORT-DATA.md)
        .route(
            "/api/report-data/aws-hourly",
            any(reportdata::aws_hourly).layer(gzip.clone()),
        )
        .route(
            "/api/report-data/tide",
            any(reportdata::tide).layer(gzip.clone()),
        )
        .route(
            "/api/report-data/nuri",
            any(reportdata::nuri).layer(gzip.clone()),
        )
        .route("/api/report-data/nuri/img", any(reportdata::nuri_img))
        .route("/api/report-data/slide-img", any(reportdata::slide_img))
        .route("/api/report-data/vworld-tile", any(reportdata::vworld_tile))
        .route("/", any(pages::root))
        .route("/index.html", any(pages::root))
        // 화면 파일 — 유효한 접속 · OPEN 일 때만 Rust, 나머지는 fallback 처럼 파이썬 판(screens.rs)
        .route("/map.html", any(screens::map))
        // 건강 확인(파이썬 판에 없던 새 경로 — cutover.rs)
        .route("/healthz", any(cutover::healthz));
    // 조위 스위치가 꺼져 있으면 경로 표에 없다 — 오늘처럼 fallback 이 파이썬 판으로 넘긴다
    let app = match &state.tide {
        Some(_) => app.route("/api/tide", any(tide::handle).layer(gzip.clone())),
        None => app,
    };
    let app = if river::SWITCH.get().is_some() {
        app.route("/api/river", any(river::handle).layer(gzip.clone()))
    } else {
        app
    };
    let app = if safety::SWITCH.get().is_some() {
        app.route("/api/safety", any(safety::handle).layer(gzip.clone()))
    } else {
        app
    };
    let app = if watch::LAW.get().is_some() {
        app.route("/api/law", any(watch::law_status).layer(gzip.clone()))
    } else {
        app
    };
    let app = if watch::sansatai::SWITCH.get().is_some() {
        app.route(
            "/api/sansatai",
            any(watch::sansatai::handle).layer(gzip.clone()),
        )
        .route(
            "/api/sansatai/risk.png",
            any(watch::sansatai::risk_png).layer(gzip.clone()),
        )
        .route(
            "/api/sansatai/at",
            any(watch::sansatai::risk_at).layer(gzip.clone()),
        )
    } else {
        app
    };
    let app = if raw::pass::SWITCH.get().is_some() {
        app.route("/api/kma/pass", any(raw::pass::handle).layer(gzip.clone()))
    } else {
        app
    };
    let app = if geocode::SWITCH.get().is_some() {
        app.route("/api/geocode", any(geocode::status).layer(gzip.clone()))
            .route(
                "/api/districts",
                any(geocode::districts).layer(gzip.clone()),
            )
            .route(
                "/api/districts/geo",
                any(geocode::districts_geo).layer(gzip.clone()),
            )
    } else {
        app
    };
    let app = if aiwatch::SWITCH.get().is_some() {
        app.route(
            "/api/settings/ai-alert",
            any(aiwatch::status_route).layer(gzip.clone()),
        )
    } else {
        app
    };
    let app = match wiki::SWITCH.get() {
        Some(w) => app.merge(wiki::routes(w.clone())),
        None => app,
    };
    let app = app
        .fallback(screens::serve)
        .with_state(state.clone())
        // 파일 올리기(보고서 서식 · 위키 그림)가 있어 본문 크기는 파이썬 판처럼 막지 않는다
        .layer(DefaultBodyLimit::disable());
    // 쓰기 문은 스위치가 켜졌을 때만 단다 — 꺼져 있으면 위 경로 그대로(쓰기는 read 처리기 · fallback 이 넘긴다)
    let app = match writes {
        Some(w) => app.layer(middleware::from_fn_with_state(
            write::Gate {
                app: state.clone(),
                w,
            },
            write::gate,
        )),
        None => app,
    };
    // 파이썬 판 없이(GN_NO_PYTHON=1) — 모든 요청의 로그인 문을 가장 바깥에(nopy.rs)
    let app = if nopy::on() {
        app.layer(middleware::from_fn(nopy::gate))
    } else {
        app
    };
    // 행망 PC 자가 점검 보고(POST /api/pc/report) — 보고 열쇠만 보고 로그인 · 쓰기 문 앞에서 답한다(pccheck.rs)
    let app = app.layer(middleware::from_fn_with_state(state, pccheck::post_layer));
    // 모든 응답에 돌고 있는 판(`x-gn-version`) — 배포됐는지 바깥에서 볼 수 있게(로그인 없이 /login.html 머리만 봐도 된다)
    app.layer(middleware::from_fn(version_header))
}

/// 응답 머리 `x-gn-version` — 이미지에 박힌 APP_VERSION(커밋 해시). 없으면 달지 않는다.
async fn version_header(
    req: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    static VERSION: std::sync::OnceLock<Option<axum::http::HeaderValue>> =
        std::sync::OnceLock::new();
    let mut res = next.run(req).await;
    let v = VERSION.get_or_init(|| {
        std::env::var("APP_VERSION")
            .ok()
            .and_then(|v| axum::http::HeaderValue::from_str(v.trim()).ok())
    });
    if let Some(v) = v {
        res.headers_mut().insert("x-gn-version", v.clone());
    }
    res
}

#[cfg(test)]
mod tests {
    /// 없앤 시연 경로는 410(옛 화면 · 북마크가 부르면 까닭이 보이게)
    #[tokio::test]
    async fn demo_routes_are_gone() {
        let res = super::demo_gone().await;
        assert_eq!(res.status(), axum::http::StatusCode::GONE);
        let body = axum::body::to_bytes(res.into_body(), 1 << 16)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(v["detail"].as_str().unwrap().contains("시연"));
    }
}
