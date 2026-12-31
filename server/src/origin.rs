//! 받는 곳 gisang.day — PC 에서 띄운 대시보드가 **수집하지 않고** 서버(gisang.day)가 받아 둔 것을 보여 준다.
//!
//! 보고서 PC 앱의 [런처 열기] › 'gisang.day 에서 받기' 가 이 모양으로 띄운다:
//! - `GN_ORIGIN` = 서버 주소(https://gisang.day), `GN_ORIGIN_KEY` = 서버 읽기 열쇠(서버의 기계 열쇠 `GN_API_KEY` — PC 공용 키 파일 `GN_SERVER_KEY`).
//! - 이 PC 의 DB · 수집기 · 바깥 API 는 하나도 켜지 않는다. 오는 요청을 그대로 서버에 묻고(열쇠를 붙여) 답을 돌려준다.
//! - **읽기만** — 서버의 기계 열쇠는 GET 만 통과하므로 GET · HEAD 밖은 여기서 405.
//!   예외 하나: 자가 점검 보고(pccheck.rs) — 보고 열쇠(`GN_PC_REPORT_KEY`)가 있으면 켠 뒤 2분, 그 뒤 30분마다
//!   점검 JSON(숫자 · 상태만, 스방 관측값 없음)을 `POST {GN_ORIGIN}/api/pc/report` 로 보낸다. 밖으로 나가는 쓰기는 이것뿐.
//!   같은 JSON 을 이 PC 에서 `GET /api/pc/selfcheck` 로 볼 수 있다.
//! - **이 PC 에서만** — 열쇠를 붙여 주는 다리라 늘 127.0.0.1 에만 연다(`GN_BIND` 가 바깥 주소여도 무시). 이 PC 가 아닌 Host 머리도 막는다.
//! - 값(열쇠)은 로그 · 오류 글에 내지 않는다.

use std::net::SocketAddr;

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use futures_util::TryStreamExt;

#[derive(Clone)]
pub struct Origin {
    base: String,
    key: HeaderValue,
    client: reqwest::Client,
    /// 스방(GN_BANGJAE=1, 행망 PC) — 이 PC 가 모은 스방 표가 든 state 폴더. 스방 경로만 여기서 답한다
    local: Option<std::path::PathBuf>,
    /// 받아 둔 묶음의 화면 폴더(GN_STATIC) — 지형 · 도로 · 물길 · 그림 · 외부 라이브러리는 서버에 묻지 않고 여기서
    assets: Option<std::path::PathBuf>,
}

/// 바뀌지 않는 지형 자료 폴더 — 묶음(static/)에 다 들어 있다. 화면(html · js · css)은 서버 판을 따른다
const ASSET_DIRS: [&str; 5] = ["terrain/", "roads/", "water/", "img/", "vendor/"];

/// 지형 자산 — 경계 · 칸 지도(바이너리에 든 것)와 묶음의 지형 · 도로 · 물길 파일. 없으면 None(서버에 묻는다)
async fn asset_here(dir: Option<&std::path::Path>, path: &str) -> Option<Response> {
    if let Some(n) = path.strip_prefix("/api/grid/geo/") {
        let &(_, kind, bytes) = crate::grid::GEO_FILES.iter().find(|(f, _, _)| *f == n)?;
        return Some(crate::grid::geo_response(kind, bytes));
    }
    let rel = path.strip_prefix('/')?;
    if !ASSET_DIRS.iter().any(|d| rel.starts_with(d))
        || !rel.split('/').all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
    {
        return None;
    }
    let b = tokio::fs::read(dir?.join(rel)).await.ok()?;
    let ct = match rel.rsplit('.').next() {
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    };
    Some(
        (
            [
                (header::CONTENT_TYPE, ct),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            b,
        )
            .into_response(),
    )
}

/// `GN_ORIGIN` 이 있으면 (주소, 열쇠) — 주소는 http(s) 만, 열쇠가 비면 None(열쇠 없이 서버를 부르면 로그인 화면만 온다)
pub fn from_env() -> Option<anyhow::Result<(String, String)>> {
    let base = std::env::var("GN_ORIGIN").ok()?;
    let base = base.trim().trim_end_matches('/').to_owned();
    if base.is_empty() {
        return None;
    }
    Some(
        check(
            &base,
            std::env::var("GN_ORIGIN_KEY").unwrap_or_default().trim(),
        )
        .map(|k| (base, k)),
    )
}

fn check(base: &str, key: &str) -> anyhow::Result<String> {
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        anyhow::bail!("GN_ORIGIN 은 https://주소 꼴이어야 한다");
    }
    if key.is_empty() {
        anyhow::bail!("GN_ORIGIN_KEY(서버 읽기 열쇠)가 비었다 — 서버 자료를 받을 수 없다");
    }
    Ok(key.to_owned())
}

impl Origin {
    pub fn new(base: &str, key: &str) -> anyhow::Result<Self> {
        let mut key = HeaderValue::from_str(key)
            .map_err(|_| anyhow::anyhow!("GN_ORIGIN_KEY 에 쓸 수 없는 글자가 있다"))?;
        key.set_sensitive(true);
        let client = reqwest::Client::builder()
            // 리다이렉트는 브라우저가 따라가게(주소는 아래 `local_location` 이 이 PC 것으로)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            key,
            client,
            local: None,
            assets: None,
        })
    }
}

/// 지도 관측소 점(`/api/grid/stations`) — 서버 답을 받아 경남 AWS 줄을 이 PC 스방 표로 채운다(gridcalc::fill_gn).
/// 서버는 스방에 못 닿아 경남 AWS 216곳이 늘 '값 없음'이었다. 못 받거나 못 채우면 None(그냥 넘긴다)
async fn stations_here(o: &Origin, state: &std::path::Path, path_q: &str) -> Option<Response> {
    let url = format!("{}{path_q}", o.base);
    let res = o
        .client
        .get(&url)
        .header(HeaderName::from_static("x-gn-key"), o.key.clone())
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .ok()
        .filter(|r| r.status().is_success())?;
    let mut v: serde_json::Value = serde_json::from_slice(&res.bytes().await.ok()?).ok()?;
    let db = state.join("gnweather.db");
    let v = tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        let con =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        con.busy_timeout(std::time::Duration::from_secs(5))?;
        crate::gridcalc::fill_gn(&con, &mut v)?;
        Ok(v)
    })
    .await
    .ok()?;
    match v {
        Ok(v) => Some(crate::ported::json(&v)),
        Err(e) => {
            tracing::warn!(error = %e, "지도 관측소 경남 AWS 를 못 채웠다 — 서버 답 그대로");
            None
        }
    }
}

/// 지도 틀 정보(`/api/grid/meta`) — 서버(내부망 밖)는 경남 AWS 를 안 쓴다고 답한다. 스방을 모으는 이 PC 는 늘 쓴다
async fn meta_here(o: &Origin, path_q: &str) -> Option<Response> {
    let res = o
        .client
        .get(format!("{}{path_q}", o.base))
        .header(HeaderName::from_static("x-gn-key"), o.key.clone())
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .ok()
        .filter(|r| r.status().is_success())?;
    let mut v: serde_json::Value = serde_json::from_slice(&res.bytes().await.ok()?).ok()?;
    v.get_mut("setting")?
        .as_object_mut()?
        .insert("gn_off".into(), false.into());
    Some(crate::ported::json(&v))
}

/// AWS 면(aws · aws60)과 그 시군 통계 — 서버 관측소 답에 이 PC 스방을 채워 이 PC 에서 IDW 로 다시 그린다.
/// 서버 면은 기상청 55곳만으로 그려져 오른쪽 카드(경남 AWS 위주)와 숫자 · 모양이 달랐다. 합성(test) · 재현(case)은 서버 그대로
async fn aws_surface_here(
    o: &Origin,
    state: &std::path::Path,
    path: &str,
    query: Option<&str>,
) -> Option<Response> {
    let pairs: Vec<(String, String)> = form_urlencoded::parse(query.unwrap_or("").as_bytes())
        .into_owned()
        .collect();
    let (layer, sigun) = match path {
        "/api/grid/aws" => ("aws".to_owned(), false),
        "/api/grid/aws60" => ("aws60".to_owned(), false),
        "/api/grid/sigun" => (
            pairs
                .iter()
                .find(|(k, _)| k == "layer")
                .map(|(_, v)| v.clone())
                .filter(|l| l == "aws" || l == "aws60")?,
            true,
        ),
        _ => return None,
    };
    // gn=0 — 화면에서 기상청AWS 만 고름: 서버 면이 바로 그것이다
    if pairs
        .iter()
        .any(|(k, v)| k == "test" || k == "case" || (k == "gn" && v == "0"))
    {
        return None;
    }
    // Serializer 는 Send 가 아니다 — await 전에 글로 끝낸다
    let q = {
        let mut q = form_urlencoded::Serializer::new(String::new());
        q.append_pair("layer", &layer);
        for (k, v) in pairs.iter().filter(|(k, _)| k != "layer") {
            q.append_pair(k, v);
        }
        q.finish()
    };
    let url = format!("{}/api/grid/stations?{q}", o.base);
    let res = o
        .client
        .get(&url)
        .header(HeaderName::from_static("x-gn-key"), o.key.clone())
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .ok()
        .filter(|r| r.status().is_success())?;
    let mut v: serde_json::Value = serde_json::from_slice(&res.bytes().await.ok()?).ok()?;
    let db = state.join("gnweather.db");
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Response>> {
        let con =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        con.busy_timeout(std::time::Duration::from_secs(5))?;
        if !crate::gridcalc::fill_gn(&con, &mut v)? {
            return Ok(None); // 채운 경남 AWS 가 없다 — 서버 면과 같다
        }
        crate::gridcalc::aws_local(&layer, &v, sigun)
    })
    .await
    .ok()?;
    match r {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "AWS 면을 이 PC 에서 못 그렸다 — 서버 면 그대로");
            None
        }
    }
}

/// 자가 점검(pccheck) — 이 PC 상태. 스방이 켜져 있으면 스방 수집 · 날마다 채운 시각 · 24시간 칸별 결측까지(값은 없이)
async fn selfcheck(o: &Origin) -> serde_json::Value {
    let mut v = crate::pccheck::base(&o.base, o.local.as_deref());
    if let Some(st) = o.local.clone() {
        const Q: &str = "src=bangjae&hours=24";
        let kma = kma_rows(o, Some(Q)).await;
        let db = st.join("gnweather.db");
        let got = tokio::task::spawn_blocking(
            move || -> anyhow::Result<(serde_json::Value, serde_json::Value)> {
                let con = rusqlite::Connection::open_with_flags(
                    &db,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )?;
                con.busy_timeout(std::time::Duration::from_secs(5))?;
                let d = crate::pccheck::db_check(&con, crate::clock::now().date())?;
                let from = match &kma {
                    Some(k) if crate::rain::kma_fits_now(k, 24) => "server",
                    Some(_) => "db(서버 칸 어긋남)",
                    None => "db(서버 못 받음)",
                };
                let r = crate::rain::bangjae_local(&con, Some(Q), kma.as_ref())?
                    .map_or(serde_json::Value::Null, |r| {
                        crate::pccheck::rain_check(&r, from)
                    });
                Ok((d, r))
            },
        )
        .await;
        match got {
            Ok(Ok((d, r))) => {
                v["bangjae"] = d;
                v["rain24"] = r;
            }
            Ok(Err(e)) => {
                v["error"] =
                    serde_json::json!(format!("{e:#}").chars().take(200).collect::<String>());
            }
            Err(_) => v["error"] = serde_json::json!("점검이 멈췄다"),
        }
    }
    v["reach"] = crate::pccheck::reach(); // 이번 바퀴 기상청 칸 받기까지 센 뒤
    crate::pccheck::cap(&mut v);
    v
}

/// 자가 점검 보고 고리 — 열쇠가 없으면 한 번 알리고 끝. 켠 뒤 2분, 그 뒤 30분마다. 실패는 다음 바퀴에(열쇠 값은 글에 없다)
async fn report_loop(o: Origin) {
    let Some(key) = crate::pccheck::pc_key() else {
        tracing::info!("자가 점검 보고 꺼짐 — 보고 열쇠(GN_PC_REPORT_KEY)가 없다");
        return;
    };
    let Ok(mut kv) = HeaderValue::from_str(&key) else {
        tracing::warn!("자가 점검 보고 꺼짐 — 보고 열쇠에 머리에 못 넣는 글자가 있다");
        return;
    };
    kv.set_sensitive(true);
    let url = format!("{}{}", o.base, crate::pccheck::PATH);
    tracing::info!(%url, "자가 점검 보고 켜짐 — 2분 뒤, 그 뒤 30분마다");
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;
    loop {
        let v = selfcheck(&o).await;
        let r = o
            .client
            .post(&url)
            .header(HeaderName::from_static("x-gn-report-key"), kv.clone())
            .header(header::CONTENT_TYPE, "application/json")
            .body(v.to_string())
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await;
        match r {
            Ok(r) if r.status().is_success() => tracing::debug!("자가 점검 보고 보냄"),
            Ok(r) => {
                tracing::info!(status = %r.status(), "자가 점검 보고를 서버가 받지 않았다 — 다음 바퀴에")
            }
            Err(e) => tracing::info!(error = %e, "자가 점검 보고를 못 보냈다 — 다음 바퀴에"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(30 * 60)).await;
    }
}

/// 스방 화면의 기상청 56개소 칸 — 같은 물음을 `src=kma` 로 서버에 묻는다(이 PC 는 기상청 자료를 쌓지 않는다). 못 받으면 None
async fn kma_rows(o: &Origin, query: Option<&str>) -> Option<serde_json::Value> {
    let q = crate::rain::kma_query(query)?;
    let url = format!("{}/api/rain?{q}", o.base);
    let res = o
        .client
        .get(&url)
        .header(HeaderName::from_static("x-gn-key"), o.key.clone())
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await;
    // 주소만(열쇠는 머리에만 있어 글에 안 나온다)
    let res = match res {
        Ok(r) if r.status().is_success() => {
            crate::pccheck::note_reach(true, "");
            r
        }
        Ok(r) => {
            crate::pccheck::note_reach(false, r.status().as_str());
            tracing::warn!(%url, status = %r.status(), "서버 기상청 칸을 못 받았다 — 이 PC DB 로");
            return None;
        }
        Err(e) => {
            crate::pccheck::note_reach(false, "연결");
            tracing::warn!(%url, error = %e, "서버 기상청 칸을 못 받았다 — 이 PC DB 로");
            return None;
        }
    };
    let b = res.bytes().await.ok()?;
    serde_json::from_slice(&b).ok()
}

/// 스방 경로를 이 PC DB 에서 — `/api/bangjae` · `/api/rain?src=bangjae` · `/api/temp`(시군 현재기온). 답을 못 만들면 None(서버에 묻는다 — 거기엔 스방이 없어 기상청으로 물러선다)
async fn bangjae_here(
    o: &Origin,
    state: &std::path::Path,
    path: &str,
    query: Option<&str>,
) -> Option<Response> {
    if !matches!(path, "/api/bangjae" | "/api/rain" | "/api/temp") {
        return None;
    }
    let kma = if path == "/api/rain" {
        kma_rows(o, query).await
    } else {
        None
    };
    let (db, path, query) = (
        state.join("gnweather.db"),
        path.to_owned(),
        query.map(str::to_owned),
    );
    let v = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<serde_json::Value>> {
        let con =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        con.busy_timeout(std::time::Duration::from_secs(5))?;
        if path == "/api/bangjae" {
            crate::layers::bangjae_rain(&con)
        } else if path == "/api/temp" {
            crate::temp::bangjae(&con, crate::clock::now())
        } else {
            crate::rain::bangjae_local(&con, query.as_deref(), kma.as_ref())
        }
    })
    .await
    .ok()?;
    match v {
        Ok(Some(v)) => Some(crate::ported::json(&v)),
        Ok(None) => None,
        Err(e) => {
            tracing::warn!(error = %e, "스방 표를 못 읽었다 — 서버에 묻는다");
            None
        }
    }
}

/// 이 PC 에서만 — 127.0.0.1 의 그 포트(GN_BIND 의 포트, 없으면 8002)
pub fn local_bind() -> SocketAddr {
    let port = std::env::var("GN_BIND")
        .ok()
        .and_then(|b| b.parse::<SocketAddr>().ok())
        .map_or(8002, |a| a.port());
    SocketAddr::from(([127, 0, 0, 1], port))
}

pub fn router(o: Origin) -> Router {
    Router::new()
        .route("/", any(relay))
        .route("/{*rest}", any(relay))
        .with_state(o)
}

pub async fn serve(base: String, key: String) -> anyhow::Result<()> {
    let mut o = Origin::new(&base, &key)?;
    // 스방(행망 PC) — 이 PC 가 스방을 모아 그 경로만 여기서 답한다(나머지 자료는 서버)
    if let (Some(c), Some(st)) = (
        gn_collect::bangjae::Conf::from_env(|k| std::env::var(k).ok()),
        std::env::var_os("GN_STATE"),
    ) {
        let st = std::path::PathBuf::from(st);
        gn_collect::store::Store::open(&st)?; // 표 만들기
        tokio::spawn(gn_collect::bangjae::run_loop(c, st.clone()));
        tracing::info!("스방 수집 켜짐 — 스방 경로는 이 PC 자료로");
        o.local = Some(st);
    }
    o.assets = std::env::var_os("GN_STATIC").map(std::path::PathBuf::from);
    crate::pccheck::started();
    tokio::spawn(report_loop(o.clone()));
    let bind = local_bind();
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!(%bind, origin = %base, "gn-server — 받는 곳 서버(수집 없음 · 읽기만 · 이 PC 에서만)");
    axum::serve(listener, router(o))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

/// 서버에 실어 보낼 손님 머리 — 열쇠는 따로 붙이고, 쿠키 · 인증 · Host 는 보내지 않는다
const PASS_REQ: [HeaderName; 6] = [
    header::ACCEPT,
    header::ACCEPT_LANGUAGE,
    header::RANGE,
    header::IF_NONE_MATCH,
    header::IF_MODIFIED_SINCE,
    header::CACHE_CONTROL,
];

/// 돌려줄 서버 머리 — 연결 머리 · 쿠키 · HSTS(이 PC 는 http)는 뺀다
fn pass_res(name: &HeaderName) -> bool {
    !matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
            | "set-cookie"
            | "strict-transport-security"
            | "alt-svc"
    )
}

/// 서버가 자기 주소로 돌려보내면(로그인 · /→/map.html) 이 PC 주소로
fn local_location(base: &str, loc: &str) -> String {
    match loc.strip_prefix(base) {
        Some("") => "/".into(),
        Some(rest) if rest.starts_with('/') => rest.into(),
        _ => loc.into(),
    }
}

async fn relay(State(o): State<Origin>, req: Request) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            "gisang.day 에서 받는 모드는 보기만 됩니다 — 바꾸기는 서버 화면(gisang.day)에서",
        )
            .into_response();
    }
    if let Some(h) = req.headers().get(header::HOST)
        && !crate::proxy::loopback_host(h.to_str().unwrap_or(""))
    {
        return (StatusCode::BAD_REQUEST, "이 PC 에서만 엽니다(localhost)").into_response();
    }
    let path_q = req
        .uri()
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_owned();
    // 자가 점검 — 이 PC 에서만(위 Host 검사 · 127.0.0.1 에만 연다). 보내지 않고 보여 주기만
    if req.uri().path() == "/api/pc/selfcheck" {
        return crate::ported::json(&selfcheck(&o).await);
    }
    // 스방 수집 진행 — 모으는 것은 이 PC 라 서버에 묻지 않는다
    if req.uri().path() == "/api/bangjae/state" {
        return crate::ported::json(&gn_collect::bangjae::progress());
    }
    if let Some(st) = &o.local
        && let Some(r) = bangjae_here(&o, st, req.uri().path(), req.uri().query()).await
    {
        return r;
    }
    if o.local.is_some()
        && req.uri().path() == "/api/grid/meta"
        && let Some(r) = meta_here(&o, &path_q).await
    {
        return r;
    }
    if let Some(st) = &o.local
        && req.uri().path() == "/api/grid/stations"
        && let Some(r) = stations_here(&o, st, &path_q).await
    {
        return r;
    }
    if let Some(st) = &o.local
        && let Some(r) = aws_surface_here(&o, st, req.uri().path(), req.uri().query()).await
    {
        return r;
    }
    // 지형 자산은 받아 둔 묶음에서 — 행망에서 서버가 느리거나 막혀도 지도 바탕은 바로 그린다
    if let Some(r) = asset_here(o.assets.as_deref(), req.uri().path()).await {
        return r;
    }
    let url = format!("{}{}", o.base, path_q);
    let mut headers = HeaderMap::new();
    for h in PASS_REQ {
        if let Some(v) = req.headers().get(&h) {
            headers.insert(h, v.clone());
        }
    }
    headers.insert(HeaderName::from_static("x-gn-key"), o.key.clone());
    let sent = o
        .client
        .request(req.method().clone(), &url)
        .headers(headers)
        .send()
        .await;
    match sent {
        Ok(res) => {
            let mut out = Response::builder().status(res.status());
            if let Some(h) = out.headers_mut() {
                for (k, v) in res.headers() {
                    if !pass_res(k) {
                        continue;
                    }
                    if k == header::LOCATION {
                        let loc = local_location(&o.base, v.to_str().unwrap_or(""));
                        if let Ok(v) = HeaderValue::from_str(&loc) {
                            h.append(k.clone(), v);
                        }
                    } else {
                        h.append(k.clone(), v.clone());
                    }
                }
            }
            let stream = res.bytes_stream().map_err(std::io::Error::other);
            out.body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
        }
        Err(e) => {
            // 주소만(열쇠는 머리에만 있어 글에 안 나온다)
            tracing::warn!(%url, error = %e, "받는 곳 서버에 닿지 못했다");
            (
                StatusCode::BAD_GATEWAY,
                "gisang.day 에 닿지 못했습니다 — 인터넷 · 서버 주소를 확인하세요",
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn 지형_자산은_묶음에서() {
        let d = std::env::temp_dir().join(format!("gn-asset-{}", std::process::id()));
        std::fs::create_dir_all(d.join("terrain")).unwrap();
        std::fs::write(d.join("terrain/terrain.json"), b"{}").unwrap();
        let ok = asset_here(Some(&d), "/terrain/terrain.json").await.unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        assert!(
            asset_here(Some(&d), "/api/grid/geo/gyeongnam.topo.json")
                .await
                .is_some()
        );
        assert!(
            asset_here(None, "/api/grid/geo/mask_emd.u16.gz")
                .await
                .is_some()
        );
        assert!(asset_here(Some(&d), "/terrain/../secret").await.is_none());
        assert!(asset_here(Some(&d), "/js/01-core.js").await.is_none()); // 화면은 서버 판
        assert!(asset_here(Some(&d), "/terrain/none.json").await.is_none()); // 없으면 서버에
        std::fs::remove_dir_all(d).ok();
    }
    use axum::{extract::Request as Req, routing::get};

    #[test]
    fn needs_https_and_key() {
        assert!(check("ftp://x", "k").is_err());
        assert!(check("https://gisang.day", "").is_err());
        assert_eq!(check("https://gisang.day", "k").unwrap(), "k");
    }

    #[test]
    fn location_back_to_this_pc() {
        let b = "https://gisang.day";
        assert_eq!(
            local_location(b, "https://gisang.day/map.html"),
            "/map.html"
        );
        assert_eq!(local_location(b, "https://gisang.day"), "/");
        assert_eq!(
            local_location(b, "/login.html?next=/"),
            "/login.html?next=/"
        );
        assert_eq!(
            local_location(b, "https://other.example/x"),
            "https://other.example/x"
        );
    }

    /// 가짜 서버(loopback)에 열쇠를 붙여 묻고, 쿠키 · 쓰기 · 바깥 Host 는 막는다
    #[tokio::test]
    async fn relays_reads_with_key_only() {
        let up = Router::new().route(
            "/{*p}",
            get(|r: Req| async move {
                let k = r
                    .headers()
                    .get("x-gn-key")
                    .map(|v| v.to_str().unwrap().to_owned());
                let c = r.headers().contains_key("cookie");
                (
                    [("set-cookie", "s=1"), ("location", "http://127.0.0.1:1/x")],
                    format!(
                        "{} key={k:?} cookie={c} q={:?}",
                        r.uri().path(),
                        r.uri().query()
                    ),
                )
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, up).await.unwrap() });
        let o = Origin::new(&format!("http://{addr}"), "k1").unwrap();
        let app = router(o);
        let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let me = l2.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l2, app).await.unwrap() });

        let c = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let r = c
            .get(format!("http://{me}/api/a?x=1"))
            .header("cookie", "gn=secret")
            .send()
            .await
            .unwrap();
        assert!(r.headers().get("set-cookie").is_none());
        let t = r.text().await.unwrap();
        assert_eq!(t, "/api/a key=Some(\"k1\") cookie=false q=Some(\"x=1\")");

        let r = c.post(format!("http://{me}/api/a")).send().await.unwrap();
        assert_eq!(r.status(), 405);
        let r = c
            .get(format!("http://{me}/api/a"))
            .header("host", "evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400);
    }

    /// 서버가 '경남 AWS 안 씀'이라 해도 스방을 모으는 PC 화면에는 '씀'으로 간다. 안 모으는 PC 는 서버 답 그대로
    #[tokio::test]
    async fn 내부망은_경남_aws_를_늘_쓴다() {
        async fn serve(r: Router) -> String {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let u = format!("http://{}", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
            u
        }
        let up = Router::new().route(
            "/api/grid/meta",
            get(|| async { r#"{"layers":[],"setting":{"gn_off":true,"x":1}}"# }),
        );
        let base = serve(up).await;
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        for (local, want) in [(Some(std::env::temp_dir()), false), (None, true)] {
            let mut o = Origin::new(&base, "k").unwrap();
            o.local = local;
            let me = serve(router(o)).await;
            let r = c.get(format!("{me}/api/grid/meta")).send().await.unwrap();
            let v: serde_json::Value = serde_json::from_slice(&r.bytes().await.unwrap()).unwrap();
            assert_eq!(v["setting"], serde_json::json!({"gn_off": want, "x": 1}));
        }
    }
}
