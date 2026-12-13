//! 화면 파일 — 파이썬 판 `app.mount("/", StaticFiles(directory=STATIC, html=True))` · `GET /map.html`(map_page) 과
//! 그 둘레 미들웨어(need_login · no_cache_html · rate_and_headers · GZip)를 Rust 가 직접.
//!
//! 파일은 `server/data/static` — 화면의 원본이다(여기서 바로 고친다).
//! 이미지에서는 `/srv/static`(Dockerfile `GN_STATIC`). `GN_STATIC=` 처럼 비워 두면 꺼짐 — 전부 파이썬 판으로 넘긴다.
//!
//! **파이썬 판과 같은 답이 확실할 때만** 여기서 답한다. 나머지는 오늘처럼 넘긴다:
//! - GET · HEAD 가 아님 · Range 머리 · 이상한 경로(점으로 시작하는 마디 · `%` · 빈 마디 · 끝 `/`) · 폴더 · 없는 파일 ·
//!   표에 없는 확장자 · 파이썬 판 경로(`/api/` · `/t/` · `/r/` · `/snap/` · `/terrain/t/`)
//! - 로그인: OPEN(`/login.html` · `/css/pages.css` · `/favicon.ico`)은 쿠키 없이 답한다(decide 가 맨 먼저 통과시킨다).
//!   나머지는 유효한 접속 쿠키(`auth::may_read`)일 때만. 관리자 전용(`/admin.html`)은 관리자 쿠키의 GET(`auth::user`)만.
//!   HEAD 에 기계 열쇠 머리(X-GN-Key)가 있으면 넘긴다(파이썬 판은 열쇠가 맞으면 GET 밖은 403).
//!   로그인 없음(303 → /login.html) · 401 · 403 · 이 컴퓨터 · 계정 없는 서버 · 임시 비밀번호는 파이썬 판이.
//!
//! 머리는 starlette FileResponse 와 같은 셈: content-type(파이썬 mimetypes 기본 표 · text/* 는 `; charset=utf-8`) ·
//! content-length · last-modified · etag(`md5("{st_mtime}-{size}")`) · accept-ranges, If-None-Match · If-Modified-Since → 304.
//! html 은 `Cache-Control: no-cache, must-revalidate`, 모두 보안 머리. gzip 은 GZipMiddleware(2000 바이트 이상 · 그림 빼고)처럼.
//! ETag · Last-Modified 값은 파일 수정 시각에 달려 두 판(다른 이미지)에서 다르다 — 본문은 같다.

use std::{
    collections::HashMap,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::{Body, Bytes},
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};

use crate::{AppState, auth, ported, proxy};

/// 화면 폴더 — `GN_STATIC`(빈 값이면 꺼짐), 없으면 이 상자의 `data/static`. 폴더가 아니면 꺼짐.
static ROOT: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let dir = match std::env::var_os("GN_STATIC") {
        Some(d) if d.is_empty() => return None,
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/data/static")),
    };
    if dir.is_dir() {
        tracing::info!(dir = %dir.display(), "화면 파일을 Rust 가 낸다");
        Some(dir)
    } else {
        tracing::warn!(dir = %dir.display(), "화면 폴더가 없다 — 화면 파일은 파이썬 판으로 넘긴다");
        None
    }
});

/// 파이썬 판에 따로 있는 경로(StaticFiles 보다 먼저 맞는다) — 넘긴다
const ROUTES: [&str; 5] = ["/api/", "/t/", "/r/", "/snap/", "/terrain/t/"];

/// 파이썬 `mimetypes` 기본 표(키 파일 없이, 3.13 · 3.14 같음) 중 이 화면이 쓰는 것. 표에 없으면 넘긴다.
fn media_type(name: &str) -> Option<&'static str> {
    // `x.i16.gz` — 파이썬은 (None, 'gzip') → starlette 기본 application/octet-stream
    if name.ends_with(".i16.gz") {
        return Some("application/octet-stream");
    }
    let ext = name.rsplit_once('.')?.1;
    Some(match ext {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/vnd.microsoft.icon",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        _ => return None,
    })
}

/// starlette GZipMiddleware 가 누르지 않는 것(DEFAULT_EXCLUDED_CONTENT_TYPES 중 여기 나오는 것)
fn gzip_excluded(ct: &str) -> bool {
    matches!(ct, "image/png" | "image/jpeg" | "image/gif" | "image/webp")
}

/// 경로 → 화면 폴더 안 상대 경로. 글자 · 숫자 · `_` `-` `.` 마디만(점으로 시작 못 함), 아니면 None(넘긴다).
fn rel_path(path: &str) -> Option<&str> {
    if ROUTES.iter().any(|p| path.starts_with(p)) {
        return None;
    }
    let rel = path.strip_prefix('/')?;
    let ok = !rel.is_empty()
        && rel.split('/').all(|seg| {
            !seg.is_empty()
                && !seg.starts_with('.')
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        });
    ok.then_some(rel)
}

fn open_path(path: &str) -> bool {
    auth::OPEN.contains(&path)
}

/// 이 요청에 Rust 가 답해도 파이썬 판 need_login 과 같은가(통과가 확실한가)
async fn may_serve(app: &AppState, method: &Method, path: &str, headers: &HeaderMap) -> bool {
    if open_path(path) {
        return true;
    }
    if *method == Method::HEAD && headers.contains_key("x-gn-key") {
        return false;
    }
    let Some(db) = app.db.clone() else {
        return false;
    };
    let admin = auth::starts_any(path, &auth::ADMIN_ONLY);
    let (method, path, headers) = (method.clone(), path.to_owned(), headers.clone());
    let job = tokio::task::spawn_blocking(move || -> rusqlite::Result<bool> {
        let con = db.open()?;
        if admin {
            Ok(auth::user(&con, &headers, &method, &path)?
                .is_some_and(|u| u.role == auth::Role::Admin))
        } else {
            auth::may_read(&con, &headers)
        }
    });
    match job.await {
        Ok(Ok(ok)) => ok,
        Ok(Err(e)) => {
            tracing::warn!(%e, "접속을 못 읽어 화면을 파이썬 판으로 넘긴다");
            false
        }
        Err(e) => {
            tracing::warn!(%e, "접속 확인 실패 — 화면을 파이썬 판으로 넘긴다");
            false
        }
    }
}

/// 파이썬 `str(os.stat().st_mtime)` — float repr(정수면 `.0`)
fn py_mtime(m: SystemTime) -> Option<(String, i64)> {
    let d = m.duration_since(UNIX_EPOCH).ok()?;
    let secs = i64::try_from(d.as_secs()).ok()?;
    // CPython fill_time: (double)sec + nsec * 1e-9
    #[allow(clippy::cast_precision_loss)]
    let f = d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9;
    let s = format!("{f}");
    let s = if s.contains('.') { s } else { format!("{s}.0") };
    Some((s, secs))
}

fn http_date(secs: i64) -> Option<String> {
    let t = DateTime::<Utc>::from_timestamp(secs, 0)?;
    Some(t.format("%a, %d %b %Y %H:%M:%S GMT").to_string())
}

/// starlette StaticFiles.is_not_modified
fn not_modified(req: &HeaderMap, etag: &str, last_modified: &str) -> bool {
    if let Some(inm) = req
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
    {
        if inm.trim() == "*" {
            return true;
        }
        return inm
            .split(',')
            .any(|t| t.trim().trim_start_matches("W/") == etag);
    }
    let Some(ims) = req
        .get(header::IF_MODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    match (
        DateTime::parse_from_rfc2822(ims.trim()),
        DateTime::parse_from_rfc2822(last_modified),
    ) {
        (Ok(a), Ok(b)) => a >= b,
        _ => false,
    }
}

/// gzip 결과 기억 — (경로, 수정 시각, 크기)가 같으면 다시 누르지 않는다(water.json 5.7MB)
type GzCache = HashMap<PathBuf, (SystemTime, u64, Bytes)>;
static GZ: LazyLock<Mutex<GzCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn gzip(body: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(9));
    e.write_all(body)?;
    e.finish()
}

fn accepts_gzip(h: &HeaderMap) -> bool {
    h.get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("gzip"))
}

/// GZipMiddleware(minimum_size=2000) — 2000 바이트 이상 · 그림 아님이면 `Vary: Accept-Encoding`(gzip 을 안 받아도 —
/// IdentityResponder), 받는 쪽이 gzip 을 받으면 눌러서 content-length 를 고친다. HEAD · 304 는 본문이 비어 손대지 않는다.
fn compress(
    req: &HeaderMap,
    headers: &mut HeaderMap,
    ct: &str,
    body: Bytes,
    key: Option<(&Path, SystemTime)>,
) -> Bytes {
    if body.len() < 2000 || gzip_excluded(ct) {
        return body;
    }
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if !accepts_gzip(req) {
        return body;
    }
    let len = body.len() as u64;
    let cached = key.and_then(|(p, m)| {
        let g = GZ.lock().ok()?;
        let (cm, cl, b) = g.get(p)?;
        (*cm == m && *cl == len).then(|| b.clone())
    });
    let z = match cached {
        Some(z) => z,
        None => match gzip(&body) {
            Ok(z) => {
                let z = Bytes::from(z);
                if let (Some((p, m)), Ok(mut g)) = (key, GZ.lock()) {
                    g.insert(p.to_owned(), (m, len, z.clone()));
                }
                z
            }
            Err(_) => return body,
        },
    };
    headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(z.len()));
    z
}

fn finish(mut res: Response, ct: &str) -> Response {
    if ct.starts_with("text/html") {
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, must-revalidate"),
        );
    }
    ported::stamp(res)
}

/// 파일 하나 — 답할 수 없으면 None(넘긴다)
async fn file(root: &Path, rel: &str, method: &Method, req: &HeaderMap) -> Option<Response> {
    let ct = media_type(rel)?;
    let full = root.join(rel);
    let meta = tokio::fs::symlink_metadata(&full).await.ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta.modified().ok()?;
    let (mstr, secs) = py_mtime(mtime)?;
    let size = meta.len();
    let last_modified = http_date(secs)?;
    let etag = format!("\"{:032x}\"", md5(format!("{mstr}-{size}").as_bytes()));
    if not_modified(req, &etag, &last_modified) {
        // NotModifiedResponse — etag 만 남는다(content-type 이 없어 no_cache_html 도 붙이지 않는다)
        let res = (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
        return Some(ported::stamp(res));
    }
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    headers.insert(
        header::LAST_MODIFIED,
        HeaderValue::from_str(&last_modified).ok()?,
    );
    headers.insert(header::ETAG, HeaderValue::from_str(&etag).ok()?);
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    let body = if *method == Method::HEAD {
        Bytes::new()
    } else {
        let b = Bytes::from(tokio::fs::read(&full).await.ok()?);
        if b.len() as u64 != size {
            return None; // 읽는 사이 바뀌었다
        }
        compress(req, &mut headers, ct, b, Some((&full, mtime)))
    };
    let mut res = Response::new(Body::from(body));
    *res.headers_mut() = headers;
    Some(finish(res, ct))
}

/// md5 — 새 상자 없이(ETag 하나 셈). RFC 1321.
fn md5(data: &[u8]) -> u128 {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i: i32| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let v = (f64::from(i + 1).sin().abs() * 4_294_967_296.0) as u32;
            v
        })
        .collect();
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (
        0x6745_2301u32,
        0xefcd_ab89u32,
        0x98ba_dcfeu32,
        0x1032_5476u32,
    );
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..].copy_from_slice(&d0.to_le_bytes());
    u128::from_be_bytes(out)
}

/// fallback — 화면 파일이면 여기서, 아니면 오늘처럼 파이썬 판으로.
pub async fn serve(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (method, path, headers) = parts(&req);
    if let Some(res) = try_file(&app, &method, &path, &headers).await {
        return res;
    }
    proxy::forward(State(app), ConnectInfo(peer), req).await
}

/// (요청을 빌린 채 기다리지 않게 — Body 는 Sync 가 아니다) 방법 · 경로 · 머리글을 미리 떼어 둔다
fn parts(req: &Request) -> (Method, String, HeaderMap) {
    (
        req.method().clone(),
        req.uri().path().to_owned(),
        req.headers().clone(),
    )
}

async fn try_file(
    app: &AppState,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
) -> Option<Response> {
    let root = ROOT.as_ref()?;
    if !(*method == Method::GET || *method == Method::HEAD) || headers.contains_key(header::RANGE) {
        return None;
    }
    let rel = rel_path(path)?;
    // map.html 은 따로(`map`) — 여기 오면 경로 표 밖이라는 뜻이니 넘긴다
    if rel == "map.html" || rel == "index.html" {
        return None;
    }
    media_type(rel)?;
    if !may_serve(app, method, path, headers).await {
        return None;
    }
    file(root, rel, method, headers).await
}

/// `{{V}}` 를 바꾼 map.html — (v, 본문). 파이썬 판 `_MAP_PAGE` 처럼 v 가 바뀔 때만 다시 읽는다.
static MAP: Mutex<Option<(String, Bytes)>> = Mutex::new(None);

/// 파이썬 판 map_page 의 v — map.html · js/*.js · css/*.css 의 가장 늦은 st_mtime_ns 를 16진, 끝 10자
fn map_version(root: &Path) -> std::io::Result<String> {
    let mut best = mtime_ns(&root.join("map.html"))?;
    for (dir, ext) in [("js", "js"), ("css", "css")] {
        for e in std::fs::read_dir(root.join(dir))? {
            let e = e?;
            let name = e.file_name();
            let name = name.to_string_lossy();
            // glob("*.js") — 점으로 시작하는 이름은 빼고, 이름 끝이 .js 인 것(폴더여도 — 파이썬도 stat 한다)
            if !name.starts_with('.') && name.ends_with(&format!(".{ext}")) {
                best = best.max(mtime_ns(&e.path())?);
            }
        }
    }
    let hex = format!("{best:x}");
    Ok(hex[hex.len().saturating_sub(10)..].to_owned())
}

fn mtime_ns(p: &Path) -> std::io::Result<u128> {
    let m = std::fs::metadata(p)?.modified()?;
    Ok(m.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()))
}

fn map_page(root: &Path) -> std::io::Result<Bytes> {
    let v = map_version(root)?;
    let mut g = MAP.lock().map_err(|_| std::io::Error::other("map lock"))?;
    if let Some((cv, html)) = g.as_ref()
        && *cv == v
    {
        return Ok(html.clone());
    }
    let text = std::fs::read_to_string(root.join("map.html"))?;
    let html = Bytes::from(text.replace("{{V}}", &v));
    *g = Some((v, html.clone()));
    Ok(html)
}

/// `GET /map.html` — 파이썬 판 map_page(HTMLResponse: etag · last-modified 없음, 조건 요청도 안 본다)
pub async fn map(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    // 휴대폰이 쿼리 없이 지도 화면을 열면(즐겨찾기 · 탭 복원) 모바일 화면으로 — 판단은 첫 주소와 같다(pages::phone)
    if req.method() == Method::GET
        && req.uri().query().is_none_or(str::is_empty)
        && crate::pages::phone(req.headers())
    {
        return (
            axum::http::StatusCode::TEMPORARY_REDIRECT,
            [(header::LOCATION, "/m.html")],
        )
            .into_response();
    }
    let (method, path, headers) = parts(&req);
    if let Some(res) = try_map(&app, &method, &path, &headers).await {
        return res;
    }
    proxy::forward(State(app), ConnectInfo(peer), req).await
}

async fn try_map(
    app: &AppState,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
) -> Option<Response> {
    let root = ROOT.clone()?;
    if !(*method == Method::GET || *method == Method::HEAD) {
        return None;
    }
    if !may_serve(app, method, path, headers).await {
        return None;
    }
    // FastAPI 의 @app.get 은 HEAD 를 받지 않는다 — HEAD 는 StaticFiles 가 map.html 파일 그대로({{V}} 안 바꿈) 답한다
    if *method == Method::HEAD {
        return file(&root, "map.html", method, headers).await;
    }
    let html = match tokio::task::spawn_blocking(move || map_page(&root)).await {
        Ok(Ok(h)) => h,
        Ok(Err(e)) => {
            tracing::warn!(%e, "map.html 을 못 만들어 파이썬 판으로 넘긴다");
            return None;
        }
        Err(_) => return None,
    };
    let ct = "text/html; charset=utf-8";
    let mut out = HeaderMap::new();
    out.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    out.insert(header::CONTENT_LENGTH, HeaderValue::from(html.len()));
    let body = compress(headers, &mut out, ct, html, None);
    let mut res = Response::new(Body::from(body));
    *res.headers_mut() = out;
    Some(finish(res, ct))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.push(p.strip_prefix(root).unwrap().to_owned());
            }
        }
    }

    /// 이 화면의 모든 파일에 content-type 이 있다(없으면 넘김 — 새 확장자가 생기면 표에 더한다)
    #[test]
    fn every_file_has_type() {
        let dst = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/data/static"));
        let mut all = Vec::new();
        walk(dst, dst, &mut all);
        for f in all {
            let s = f.to_string_lossy();
            assert!(media_type(&s).is_some(), "{s}");
            assert!(rel_path(&format!("/{s}")).is_some(), "{s}");
        }
    }

    #[test]
    fn md5_like_hashlib() {
        // python3 -c "import hashlib;print(hashlib.md5(b'...').hexdigest())"
        assert_eq!(
            format!("{:032x}", md5(b"")),
            "d41d8cd98f00b204e9800998ecf8427e"
        );
        assert_eq!(
            format!("{:032x}", md5(b"1765000000.123456-23945")),
            "bf81ee78463a001855a0182e15ea834b"
        );
    }

    #[test]
    fn paths() {
        assert_eq!(rel_path("/js/01-core.js"), Some("js/01-core.js"));
        assert_eq!(rel_path("/terrain/relief.png"), Some("terrain/relief.png"));
        for p in [
            "/",
            "/js/",
            "/../x",
            "/.git/x",
            "/a//b",
            "/a%2e",
            "/api/status",
            "/t/x",
            "/r/x",
            "/snap/a",
            "/terrain/t/relief/1/2/3.png",
            "/a b",
        ] {
            assert_eq!(rel_path(p), None, "{p}");
        }
        assert_eq!(
            media_type("terrain/elev.i16.gz"),
            Some("application/octet-stream")
        );
        assert_eq!(media_type("x.gz"), None);
        assert_eq!(media_type("README"), None);
    }

    #[test]
    fn mtime_repr() {
        let t = UNIX_EPOCH + std::time::Duration::new(1_765_000_000, 0);
        assert_eq!(py_mtime(t).unwrap().0, "1765000000.0");
        let t = UNIX_EPOCH + std::time::Duration::new(1_765_000_000, 123_456_789);
        // python: 1765000000 + 123456789 * 1e-9
        assert_eq!(py_mtime(t).unwrap().0, "1765000000.1234567");
        assert_eq!(http_date(0).unwrap(), "Thu, 01 Jan 1970 00:00:00 GMT");
    }

    #[test]
    fn conditional() {
        let lm = "Sun, 06 Dec 2026 05:02:00 GMT";
        let mut h = HeaderMap::new();
        assert!(!not_modified(&h, "\"e\"", lm));
        h.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("W/\"x\", \"e\""),
        );
        assert!(not_modified(&h, "\"e\"", lm));
        h.insert(header::IF_MODIFIED_SINCE, HeaderValue::from_static(lm));
        h.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"x\""));
        assert!(
            !not_modified(&h, "\"e\"", lm),
            "If-None-Match 가 있으면 날짜는 안 본다"
        );
        h.remove(header::IF_NONE_MATCH);
        assert!(not_modified(&h, "\"e\"", lm));
        h.insert(
            header::IF_MODIFIED_SINCE,
            HeaderValue::from_static("Sun, 06 Dec 2026 05:01:59 GMT"),
        );
        assert!(!not_modified(&h, "\"e\"", lm));
    }
}
