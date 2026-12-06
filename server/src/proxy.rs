//! 안 옮긴 경로 → 파이썬 판(gn-monitor)으로 넘기기. 갈아타기(5단계)에서 지운다.

use std::net::SocketAddr;

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::TryStreamExt;

use crate::AppState;

#[derive(Clone)]
pub struct Upstream {
    base: String,
    client: reqwest::Client,
}

impl Upstream {
    pub fn new(base: &str) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            // 연결을 다시 쓰지 않는다 — 파이썬 판은 500 뒤에 연결을 닫아, 그 연결을 다시 쓰면 다음 요청이 502 가 됐다.
            // 같은 컴퓨터끼리라 새로 잇는 값은 작다
            .pool_max_idle_per_host(0)
            // 리다이렉트(/ → /map.html, 로그인)는 브라우저가 따라가야 주소창이 맞다
            .redirect(reqwest::redirect::Policy::none())
            // 보고서 만들기는 몇 분 걸린다(파이썬 판 reports.TIMEOUT = 1500초)
            .timeout(std::time::Duration::from_secs(1800))
            .build()?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            client,
        })
    }
}

/// 연결마다 한 번만 뜻이 있는 머리글 — 넘기지 않는다(RFC 9110 7.6.1).
fn hop_by_hop(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "host"
            | "content-length"
    )
}

/// 'localhost:8000' · '[::1]:8000' · '127.0.0.1' → loopback 이름인가(파이썬 판 auth.LOOP_NAMES 와 같은 셈).
pub(crate) fn loopback_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        h.rsplit_once(':').map_or(h.as_str(), |(n, _)| n)
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1")
}

/// cloudflared · 도커 · 집 망처럼 이 컴퓨터나 사설 망에서 온 손님인가. 100.64.0.0/10(Tailscale)은 파이썬 `is_private` 처럼 아니다.
fn trusted_peer(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

/// X-Forwarded-For — 손님이 가져온 줄 뒤에 Rust 의 손님(peer)을 붙인다(보통의 프록시처럼).
/// uvicorn 은 연결해 온 곳을 믿을 때만(기본 127.0.0.1 — `FORWARDED_ALLOW_IPS`) 이 머리를 읽고, 오른쪽부터 믿지 않는 첫 주소를 손님으로 삼는다.
/// 그래서 파이썬 판이 보는 손님은 Rust 가 없을 때와 같다: 도커(게이트웨이로 옴 — 믿지 않음)면 머리를 안 보고,
/// 한 컴퓨터(127.0.0.1)면 peer 가 바깥이면 peer, peer 가 127.0.0.1(그 컴퓨터의 cloudflared 등)이면 그 앞 줄 — 파이썬 판에 바로 붙었을 때와 같은 셈.
/// ⚠️ 12-06 전에는 peer 하나로 **바꿔** 넣었다 — 한 컴퓨터 모양에서 그 컴퓨터의 cloudflared 를 거친 손님을 파이썬 판이 모두 127.0.0.1 로 봐
///    '서버를 켠 PC 에서만' 검사(`PUT /api/settings/ai-wiki` · 계정 없는 서버의 계정 만들기)와 `/api/auth/me` 의 이 컴퓨터 판단이 풀렸다(이관 때 차분 시험으로 찾았다 — monitoring-rs 기록).
fn forwarded_for(from: &HeaderMap, peer: SocketAddr, to: &mut HeaderMap) {
    // ⚠️ 파이썬 판은 **사설 손님**의 CF-Connecting-IP(반복 제한의 손님) · X-Forwarded-Proto(쿠키 Secure)를 믿는다(app/main.py).
    //    Rust 를 거치면 파이썬 판에는 늘 사설(도커)로 보이므로, Rust 의 손님이 사설이 아니면(:8002 로 바깥에서 바로 옴) 두 머리를 지운다 —
    //    파이썬 판에 바로 붙었을 때처럼 그 머리가 아무 힘도 없게.
    if !trusted_peer(peer.ip()) {
        to.remove("cf-connecting-ip");
        to.remove("x-forwarded-proto");
    }
    let mut chain: Vec<u8> = Vec::new();
    for v in from.get_all("x-forwarded-for") {
        if !chain.is_empty() {
            chain.extend_from_slice(b", ");
        }
        chain.extend_from_slice(v.as_bytes());
    }
    if !chain.is_empty() {
        chain.extend_from_slice(b", ");
    }
    chain.extend_from_slice(peer.ip().to_string().as_bytes());
    to.remove("x-forwarded-for");
    if let Ok(v) = HeaderValue::from_bytes(&chain) {
        to.insert(HeaderName::from_static("x-forwarded-for"), v);
    }
}

fn copy_headers(from: &HeaderMap, to: &mut HeaderMap) {
    for (k, v) in from {
        if !hop_by_hop(k) {
            to.append(k.clone(), v.clone());
        }
    }
}

pub async fn forward(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    send(&app.up, peer, req).await
}

pub async fn send(up: &Upstream, peer: SocketAddr, req: Request) -> Response {
    // 파이썬 판 없이(GN_NO_PYTHON=1) — 넘기지 않고 Rust 가 정한 답(nopy.rs)
    if crate::nopy::on() {
        return crate::nopy::refuse(peer, req).await;
    }
    relay(up, peer, req).await
}

/// 그대로 넘기기(파이썬 판 · 파이썬 판 없이는 시연 서버로만 — `nopy.rs`)
pub async fn relay(up: &Upstream, peer: SocketAddr, req: Request) -> Response {
    let path_q = req
        .uri()
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_owned();
    let url = format!("{}{}", up.base, path_q);
    let (parts, body) = req.into_parts();

    let mut headers = HeaderMap::new();
    copy_headers(&parts.headers, &mut headers);
    forwarded_for(&parts.headers, peer, &mut headers);
    // ⚠️ Host 는 브라우저가 보낸 그대로 넘긴다. 파이썬 판 auth.decide 는 '127.0.0.1 에서 + Host 가 localhost 류'면
    //    로그인 없이 관리자로 통과시킨다 — Host 를 upstream 주소(127.0.0.1:8000)로 바꾸면 바깥 손님이 관리자가 된다.
    //    Origin 검사(다른 사이트가 보낸 쓰기 막기)도 Host 와 견주므로 같이 맞아야 한다.
    if let Some(host) = parts.headers.get(header::HOST) {
        // 같은 컴퓨터에서 돌릴 때(upstream 127.0.0.1) 바깥 손님이 Host: localhost 를 꾸며 오면
        // 파이썬 판에는 '127.0.0.1 + localhost' 로 보여 관리자가 된다 — 이 컴퓨터가 아닌 손님의 loopback Host 는 막는다.
        if loopback_host(host.to_str().unwrap_or("")) && !peer.ip().is_loopback() {
            return (StatusCode::BAD_REQUEST, "잘못된 Host").into_response();
        }
        headers.insert(header::HOST, host.clone());
    }

    let body = reqwest::Body::wrap_stream(body.into_data_stream());
    let sent = up
        .client
        .request(parts.method, &url)
        .headers(headers)
        .body(body)
        .send()
        .await;

    match sent {
        Ok(res) => {
            let mut out = Response::builder().status(res.status());
            if let Some(h) = out.headers_mut() {
                copy_headers(res.headers(), h);
            }
            let stream = res.bytes_stream().map_err(std::io::Error::other);
            out.body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
        }
        Err(e) => {
            tracing::warn!(%url, error = %e, "파이썬 판에 넘기지 못했다");
            (
                StatusCode::BAD_GATEWAY,
                "파이썬 판(gn-monitor)에 닿지 못했다",
            )
                .into_response()
        }
    }
}

/// 파이썬 판에 GET 으로 묻기(상황판단회의의 하천 수위 · 조위 — 그 값은 파이썬 판 메모리에만 있다).
/// 손님의 머리글(쿠키 · Host)을 그대로 실어 파이썬 판이 같은 사람으로 판단하게 하고, 본문 · 누르기 머리는 뺀다.
/// 닿지 못하면 None.
pub async fn probe(
    up: &Upstream,
    peer: SocketAddr,
    from: &HeaderMap,
    path: &str,
) -> Option<(u16, Vec<u8>)> {
    if crate::nopy::on() {
        return None;
    }
    let mut headers = HeaderMap::new();
    copy_headers(from, &mut headers);
    for h in [
        header::CONTENT_TYPE,
        header::CONTENT_ENCODING,
        header::ACCEPT_ENCODING,
        header::EXPECT,
    ] {
        headers.remove(h);
    }
    forwarded_for(from, peer, &mut headers);
    if let Some(host) = from.get(header::HOST) {
        if loopback_host(host.to_str().unwrap_or("")) && !peer.ip().is_loopback() {
            return None;
        }
        headers.insert(header::HOST, host.clone());
    }
    let res = up
        .client
        .get(format!("{}{path}", up.base))
        .headers(headers)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| tracing::warn!(path, error = %e, "파이썬 판에 묻지 못했다"))
        .ok()?;
    let status = res.status().as_u16();
    let body = res.bytes().await.ok()?;
    Some((status, body.to_vec()))
}

/// 손님 없이 파이썬 판에 GET 으로 묻기(주기 일 — 5분 알림의 하천 · 조위 · 산사태 메모리).
/// 파이썬 판 `auth.decide` 가 '이 컴퓨터'(loopback 손님 + loopback Host)로 통과시키지 않게 Host 는 늘 `gn-monitor-rs` —
/// 운영(도커 게이트웨이 손님)과 시험(loopback)이 같은 갈래(계정 없음 · 기계 열쇠 `X-GN-Key`)를 지난다. 닿지 못하면 None.
pub async fn machine_get(up: &Upstream, path: &str, key: Option<&str>) -> Option<(u16, Vec<u8>)> {
    if crate::nopy::on() {
        return None;
    }
    let mut req = up
        .client
        .get(format!("{}{path}", up.base))
        .header(header::HOST, "gn-monitor-rs")
        .timeout(std::time::Duration::from_secs(30));
    if let Some(k) = key {
        req = req.header("x-gn-key", k);
    }
    let res = req
        .send()
        .await
        .map_err(|e| tracing::warn!(path, error = %e, "파이썬 판에 묻지 못했다"))
        .ok()?;
    let status = res.status().as_u16();
    let body = res.bytes().await.ok()?;
    Some((status, body.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::{HeaderMap, forwarded_for, loopback_host};

    #[test]
    fn outside_client_cannot_pose_as_cloudflare() {
        let mut from = HeaderMap::new();
        from.insert("cf-connecting-ip", "198.51.100.1".parse().unwrap());
        from.insert("x-forwarded-proto", "https".parse().unwrap());
        for (peer, kept) in [
            ("203.0.113.9:1", false),
            ("100.106.55.96:1", false),
            ("[2001:db8::1]:1", false),
            ("[::ffff:203.0.113.9]:1", false),
            ("172.17.0.1:1", true),
            ("192.168.45.5:1", true),
            ("127.0.0.1:1", true),
            ("[::1]:1", true),
        ] {
            let mut to = from.clone();
            forwarded_for(&from, peer.parse().unwrap(), &mut to);
            assert_eq!(to.contains_key("cf-connecting-ip"), kept, "{peer}");
            assert_eq!(to.contains_key("x-forwarded-proto"), kept, "{peer}");
        }
    }

    #[test]
    fn forwarded_for_appends_peer() {
        let peer: std::net::SocketAddr = "172.17.0.1:5000".parse().unwrap();
        let chain = |from: &[&str]| {
            let mut h = HeaderMap::new();
            for v in from {
                h.append("x-forwarded-for", v.parse().unwrap());
            }
            let mut to = h.clone();
            forwarded_for(&h, peer, &mut to);
            let all: Vec<_> = to.get_all("x-forwarded-for").iter().collect();
            assert_eq!(all.len(), 1);
            all[0].to_str().unwrap().to_owned()
        };
        assert_eq!(chain(&[]), "172.17.0.1");
        assert_eq!(chain(&["203.0.113.7"]), "203.0.113.7, 172.17.0.1");
        // 머리가 둘이면 uvicorn 처럼 ', ' 로 잇는다
        assert_eq!(
            chain(&["127.0.0.1", "198.51.100.1, 10.0.0.1"]),
            "127.0.0.1, 198.51.100.1, 10.0.0.1, 172.17.0.1"
        );
    }

    #[test]
    fn loopback_names() {
        for h in [
            "localhost",
            "LOCALHOST:8000",
            "127.0.0.1:8002",
            "[::1]:8000",
            "[::1]",
        ] {
            assert!(loopback_host(h), "{h}");
        }
        for h in [
            "gisang.day",
            "100.106.116.92:8002",
            "localhost.evil.com",
            "",
        ] {
            assert!(!loopback_host(h), "{h}");
        }
    }
}
