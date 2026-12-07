//! `vworld-tile` — 브이월드 WMTS 타일을 **요청 때만** 대시보드 키로 받아 바이트 그대로 낸다(보고서 `rust/reports/src/slide.rs`
//! 의 `https://api.vworld.kr/req/wmts/1.0.0/{VWORLD_KEY}/{layer}/{z}/{y}/{x}.{ext}` 자리 — `Satellite`(jpeg) · `Hybrid`(png)).
//!
//! - 주소 `GN_VWORLD_TILE_URL` — loopback 만, 진짜는 `GN_VWORLD_TILE_LIVE=1` 과 글자 그대로의 [`LIVE_URL`] 일 때만(watch::addr — 다른 바깥 길과 같은 문).
//!   키는 지오코더와 같은 `GN_GEOCODE_KEY`(환경변수만). 주소가 없으면 꺼짐(503).
//! - 층 · 확장자는 브이월드 WMTS 그대로(`Base` · `white` · `midnight` · `Hybrid` → png, `Satellite` → jpeg). 층마다 확장자가 정해져 있어 받지 않는다.
//! - 작은 메모리 기억: 200장 · 1시간(가장 오래된 것부터 버린다), 동시 바깥 요청 4개. 디스크에는 두지 않는다.
//! - 키는 로그 · 오류 글에 넣지 않는다(오류는 상태 번호만, reqwest 오류는 주소를 떼고).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use axum::{
    body::Bytes,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use tokio::sync::Semaphore;

use crate::raw;

pub const LIVE_URL: &str = "https://api.vworld.kr/req/wmts/1.0.0";
/// 층 → 확장자(브이월드 WMTS)
pub const LAYERS: [(&str, &str); 5] = [
    ("Base", "png"),
    ("white", "png"),
    ("midnight", "png"),
    ("Hybrid", "png"),
    ("Satellite", "jpeg"),
];
pub const CACHE_N: usize = 200;
pub const CACHE_TTL: Duration = Duration::from_secs(3600);
/// 브이월드 최대 확대(19) · 타일 한 장 최대
pub const MAX_Z: u32 = 19;
const MAX_BYTES: usize = 4 << 20;

pub static SWITCH: OnceLock<Arc<Vworld>> = OnceLock::new();

/// 타일 하나(층, z, x=열, y=행)
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tile {
    pub layer: &'static str,
    pub ext: &'static str,
    pub z: u32,
    pub x: u32,
    pub y: u32,
}

impl Tile {
    /// 꼴이 맞으면 Some — 층은 [`LAYERS`] 글자 그대로, z 0..=19, x · y 는 0..2^z(숫자만, 앞 0 없음)
    pub fn parse(layer: &str, z: &str, x: &str, y: &str) -> Result<Self, &'static str> {
        let &(layer, ext) = LAYERS
            .iter()
            .find(|(l, _)| *l == layer)
            .ok_or("layer 는 Base · white · midnight · Hybrid · Satellite")?;
        let n = |s: &str| -> Option<u32> {
            (!s.is_empty()
                && s.len() <= 7
                && s.bytes().all(|b| b.is_ascii_digit())
                && (s == "0" || !s.starts_with('0')))
            .then(|| s.parse().ok())
            .flatten()
        };
        let z = n(z).filter(|z| *z <= MAX_Z).ok_or("z 는 0~19")?;
        let (x, y) = (n(x), n(y));
        let lim = 1u32 << z;
        match (x, y) {
            (Some(x), Some(y)) if x < lim && y < lim => Ok(Self {
                layer,
                ext,
                z,
                x,
                y,
            }),
            _ => Err("x · y 는 0 ~ 2^z-1(x = 열, y = 행)"),
        }
    }
}

pub struct Vworld {
    base: String,
    key: String,
    cli: reqwest::Client,
    cache: Mutex<HashMap<Tile, (Instant, &'static str, Bytes)>>,
    gate: Semaphore,
    pub live: bool,
}

impl Vworld {
    /// `GN_VWORLD_TILE_URL` 이 없으면 Ok(None). 있는데 키가 없거나 주소가 이상하면 Err(뜨지 않는다).
    pub fn new(get: &impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<Self>> {
        let Some((base, live)) = crate::watch::addr(
            get,
            "GN_VWORLD_TILE_URL",
            Some("GN_VWORLD_TILE_LIVE"),
            LIVE_URL,
        )?
        else {
            return Ok(None);
        };
        let Some(key) = crate::live::key(get, "GN_GEOCODE_KEY")? else {
            anyhow::bail!("GN_VWORLD_TILE_URL 이 있는데 GN_GEOCODE_KEY(브이월드 키)가 없다");
        };
        if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            anyhow::bail!("GN_GEOCODE_KEY 에 주소 경로에 넣을 수 없는 글자가 있다");
        }
        // 다른 바깥 길과 같은 TLS 규칙(DISABLE_SSL_VERIFICATION — 기본 검증 안 함)
        let verify = get("DISABLE_SSL_VERIFICATION").is_some_and(|v| {
            matches!(
                v.trim().to_lowercase().as_str(),
                "0" | "false" | "no" | "off" | ""
            )
        });
        let cli = crate::live::client(15, verify).map_err(anyhow::Error::msg)?;
        Ok(Some(Self {
            base: base.trim_end_matches('/').to_owned(),
            key,
            cli,
            cache: Mutex::new(HashMap::new()),
            gate: Semaphore::new(4),
            live,
        }))
    }

    fn cached(&self, t: &Tile) -> Option<(&'static str, Bytes)> {
        let c = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        c.get(t)
            .filter(|(at, _, _)| at.elapsed() < CACHE_TTL)
            .map(|(_, ct, b)| (*ct, b.clone()))
    }

    fn keep(&self, t: Tile, ct: &'static str, b: Bytes) {
        let mut c = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        c.retain(|_, (at, _, _)| at.elapsed() < CACHE_TTL);
        while c.len() >= CACHE_N {
            let Some(old) = c
                .iter()
                .min_by_key(|(_, (at, _, _))| *at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            c.remove(&old);
        }
        c.insert(t, (Instant::now(), ct, b));
    }

    #[cfg(test)]
    pub fn cache_len(&self) -> usize {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// 타일 하나 — 기억에 있으면 그것, 없으면 브이월드에서(바이트 그대로)
    pub async fn tile(&self, t: Tile) -> Response {
        if let Some((ct, b)) = self.cached(&t) {
            return ok(ct, b, true);
        }
        let Ok(_permit) = self.gate.acquire().await else {
            return raw::detail(StatusCode::SERVICE_UNAVAILABLE, "브이월드 타일 길이 닫혔다");
        };
        // 기다리는 동안 다른 요청이 받았을 수 있다
        if let Some((ct, b)) = self.cached(&t) {
            return ok(ct, b, true);
        }
        let url = format!(
            "{}/{}/{}/{}/{}/{}.{}",
            self.base, self.key, t.layer, t.z, t.y, t.x, t.ext
        );
        let res = match self.cli.get(&url).send().await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e.without_url(), layer = t.layer, z = t.z, "브이월드 타일을 못 받았다");
                return fail("브이월드에 닿지 않았다");
            }
        };
        let status = res.status();
        let ct = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| {
                s.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            });
        let ct: Option<&'static str> = match ct.as_deref() {
            Some("image/png") => Some("image/png"),
            Some("image/jpeg" | "image/jpg") => Some("image/jpeg"),
            _ => None,
        };
        if !status.is_success() {
            tracing::warn!(
                status = status.as_u16(),
                layer = t.layer,
                z = t.z,
                "브이월드 타일 오류"
            );
            return fail(&format!(
                "브이월드가 타일을 주지 않았다(상태 {})",
                status.as_u16()
            ));
        }
        let Some(ct) = ct else {
            // 브이월드는 키 오류 등을 200 + 글로 주기도 한다 — 그 글은 키가 들 수 있어 넘기지 않는다
            return fail("브이월드가 그림이 아닌 것을 줬다(키 · 층 확인)");
        };
        let body = match res.bytes().await {
            Ok(b) if b.len() <= MAX_BYTES => b,
            Ok(_) => return fail("브이월드 타일이 너무 크다"),
            Err(e) => {
                tracing::warn!(error = %e.without_url(), "브이월드 타일 본문을 못 읽었다");
                return fail("브이월드 타일 본문을 못 읽었다");
            }
        };
        self.keep(t, ct, body.clone());
        ok(ct, body, false)
    }
}

fn ok(ct: &'static str, b: Bytes, hit: bool) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "private, max-age=3600"),
            (
                header::HeaderName::from_static("x-gn-cache"),
                if hit { "hit" } else { "miss" },
            ),
        ],
        b,
    )
        .into_response()
}

/// 502 + 다시 묻지 말 것(`/api/kma/pass` 와 같은 표지)
fn fail(msg: &str) -> Response {
    let mut r = raw::detail(StatusCode::BAD_GATEWAY, msg);
    r.headers_mut().insert(
        header::HeaderName::from_static("x-gn-upstream-fail"),
        header::HeaderValue::from_static("1"),
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_params_are_strict() {
        let t = Tile::parse("Satellite", "10", "873", "401").unwrap();
        assert_eq!((t.ext, t.z, t.x, t.y), ("jpeg", 10, 873, 401));
        assert_eq!(Tile::parse("Hybrid", "0", "0", "0").unwrap().ext, "png");
        for (l, z, x, y) in [
            ("satellite", "10", "1", "1"),
            ("Satellite/../x", "10", "1", "1"),
            ("Base", "20", "1", "1"),
            ("Base", "10", "1024", "1"),
            ("Base", "10", "1", "-1"),
            ("Base", "010", "1", "1"),
            ("Base", "10", "1.0", "1"),
            ("Base", "", "1", "1"),
            ("Base", "1", "2", "0"),
        ] {
            assert!(Tile::parse(l, z, x, y).is_err(), "{l} {z} {x} {y}");
        }
    }

    #[test]
    fn switch_wants_loopback_or_live_and_a_key() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert!(Vworld::new(&env(&[])).unwrap().is_none());
        // 진짜 주소는 LIVE 없이는 거절
        assert!(
            Vworld::new(&env(&[
                ("GN_VWORLD_TILE_URL", LIVE_URL),
                ("GN_GEOCODE_KEY", "k")
            ]))
            .is_err()
        );
        let v = Vworld::new(&env(&[
            ("GN_VWORLD_TILE_URL", LIVE_URL),
            ("GN_VWORLD_TILE_LIVE", "1"),
            ("GN_GEOCODE_KEY", "ABCD-1234"),
        ]))
        .unwrap()
        .unwrap();
        assert!(v.live);
        // 키 없음 · 경로를 깰 키는 거절
        assert!(Vworld::new(&env(&[("GN_VWORLD_TILE_URL", "http://127.0.0.1:9")])).is_err());
        assert!(
            Vworld::new(&env(&[
                ("GN_VWORLD_TILE_URL", "http://127.0.0.1:9"),
                ("GN_GEOCODE_KEY", "a/b")
            ]))
            .is_err()
        );
    }
}
