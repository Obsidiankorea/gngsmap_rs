//! 당분간 서버 경유(사용자 2026-12-26) — 기상청 API 호출 한도를 넘겨, PC 에서 띄운 대시보드는 스스로 기상청에서 모으지 않고
//! gisang.day 서버가 받아 둔 것을 보여 준다(origin.rs 와 같은 모양).
//!
//! 새 판 PC 앱은 처음부터 '서버에서 받기'(`GN_ORIGIN`)로만 띄운다(jaenan_rs `core/src/source.rs` 의 `VIA_SERVER`).
//! 이것은 **옛 판 앱**을 위한 것이다 — 이 묶음은 [런처 열기]마다 새 판으로 바뀌지만 앱은 옛 판일 수 있고, 옛 판은 사람이 '자체 API'를 골랐거나
//! 서버 자료가 30분 넘게 늦으면 저절로 '자체 API'(수집기 전부 · PC 마다 하루 만 번 넘게)로 띄운다.
//!
//! 서버(언레이드)는 걸리지 않는다 — PC 앱의 '자체 API'만 셋이 다 맞는다: `GN_BIND` 가 이 컴퓨터(127.0.0.1) · `GN_KEYS_FILE`(PC 키 파일) ·
//! `GN_COLLECT_LIVE=1`(진짜 기상청). 서버는 0.0.0.0 에 열고 키 파일이 없다.
//!
//! 예외 하나 — `GN_SELF_OK=1` 이면 막지 않는다. 새 판 앱이 '서버가 죽었을 때 내 키로 직접 받기'를 켜고 띄운 것이다(옛 판은 이 이름을 모른다).
//! 그렇게 뜬 동안은 이 프로그램이 스스로 서버를 살피다가, 돌아오면 기상청을 그만 부른다([`watch`]).
//!
//! 풀 때는 [`ON`] 을 false 로(화면 글은 `data/static/js/11-misc.js` 의 `VIA_NOTE`).

use std::{net::SocketAddr, time::Duration};

/// 켜져 있는 동안 PC 대시보드는 서버 자료만 보여 준다
const ON: bool = true;
const SERVER: &str = "https://gisang.day";
const NOTE: &str =
    "기상청 API 호출 한도를 넘겨, 당분간 PC 대시보드도 gisang.day 서버를 거쳐 받는다";

/// PC 앱이 '자체 API'로 띄운 것이면 대신 쓸 (서버 주소, 열쇠) — 아니면 None(그대로 뜬다).
/// 열쇠가 없으면 Err — 뜨지 않는다(스스로 모으지 않는다)
pub fn from_env() -> Option<anyhow::Result<(String, String)>> {
    if !ON || !pc_self_api(|k| std::env::var(k).ok()) {
        return None;
    }
    Some(match server_key(&key_text()) {
        Some(k) => {
            eprintln!("{NOTE} — 수집하지 않는다");
            Ok((SERVER.into(), k))
        }
        None => Err(anyhow::anyhow!(
            "{NOTE}. 서버 읽기 열쇠(GN_SERVER_KEY)가 이 PC 에 없다 — 보고서 앱의 설정 › API 키에 넣고 다시 연다"
        )),
    })
}

/// PC 키 파일의 글(없으면 빈 글)
fn key_text() -> String {
    crate::keys::file()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// PC 앱의 '자체 API' 켜기인가(dashlocal.rs 가 넣는 환경변수). 비상 허락(`GN_SELF_OK=1`)이 붙었으면 아니다
fn pc_self_api(env: impl Fn(&str) -> Option<String>) -> bool {
    !allowed(&env) && pc_own(env)
}

/// 비상 허락 — 앱이 나스가 멈춘 것을 확인했다
fn allowed(env: &impl Fn(&str) -> Option<String>) -> bool {
    env("GN_SELF_OK").is_some_and(|v| v.trim() == "1")
}

/// 나스가 멈춰 이 PC 가 직접 모으는 중인가 — [`own`] 에 비상 허락이 붙은 것
pub fn self_run() -> bool {
    pc_self_run(|k| std::env::var(k).ok())
}

fn pc_self_run(env: impl Fn(&str) -> Option<String>) -> bool {
    allowed(&env) && pc_own(env)
}

/// 이 PC 가 기상청에서 스스로 모으는 대시보드인가 — PC 에는 위키 · 도로 · 산사태 · 지구 좌표 자리가 없다(nopy.rs `start` 가 그것 없이도 띄운다)
pub fn own() -> bool {
    pc_own(|k| std::env::var(k).ok())
}

fn pc_own(env: impl Fn(&str) -> Option<String>) -> bool {
    let set = |k: &str| env(k).filter(|v| !v.trim().is_empty());
    set("GN_COLLECT_LIVE").as_deref() == Some("1")
        && set("GN_KEYS_FILE").is_some()
        && set("GN_BIND")
            .and_then(|b| b.parse::<SocketAddr>().ok())
            .is_some_and(|a| a.ip().is_loopback())
}

/// 나스를 살피는 사이와, 이만큼 이어서 살아 있으면 돌아온 것으로 보는 수(보고서 앱이 되돌리는 수와 같다)
const LOOK: Duration = Duration::from_secs(60);
const BACK_N: u32 = 5;
const STOPPED: &str =
    "나스가 돌아와 이 PC 는 기상청을 더 부르지 않는다 — 앱에서 지도를 다시 열면 나스에서 받는다";

/// 나스가 멈춰 이 PC 가 직접 모으는 동안([`self_run`]) 1분마다 나스를 살펴, 5번 이어서 살아 있으면 기상청을 더 부르지 않는다.
/// 되돌리는 것은 앱이 하지만, 앱이 죽으면 이 프로그램만 남아 나스와 같은 키로 하루 한도(3만 번)를 채운다 — 그래서 앱을 믿지 않고 스스로 멈춘다.
/// 프로그램은 떠 있다(받아 둔 것은 보인다). 다시 부르는 것은 앱이 `GN_SELF_OK` 로 새로 띄울 때만. 서버 · 개인 서버에서는 아무것도 하지 않는다
pub fn watch() -> anyhow::Result<()> {
    if !self_run() {
        return Ok(());
    }
    let cli = looker()?;
    let nas = servers(&key_text());
    let kma: Vec<String> = ["GN_COLLECT_KMA_BASE", "GN_KMA_PASS_URL"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .collect();
    tokio::spawn(async move {
        until_back(&cli, &nas, LOOK).await;
        stop(&kma);
    });
    Ok(())
}

/// 나스를 살피는 연결 — origin.rs 처럼 이 PC 의 프록시 · 인증서를 따른다(앱이 나스를 살피는 길과 같게). 열쇠는 보내지 않는다
fn looker() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
}

/// 살필 나스 주소 — gisang.day 와, 키 파일에 `GN_URL` 을 따로 적었으면 그것도(어느 쪽이든 답하면 살아 있는 것이다).
/// 이 컴퓨터를 가리키면 뺀다 — 이 프로그램 스스로를 나스로 볼 수 있다
fn servers(text: &str) -> Vec<String> {
    let mut out = vec![SERVER.to_owned()];
    out.extend(
        key_of(text, "GN_URL")
            .map(|u| u.trim_end_matches('/').to_owned())
            .filter(|u| u != SERVER && elsewhere(u)),
    );
    out
}

/// 이 컴퓨터가 아닌 http(s) 주소인가
fn elsewhere(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.host_str().is_some_and(|h| {
                h != "localhost"
                    && !h
                        .trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
            })
    })
}

/// 나스가 [`BACK_N`]번 이어서 살아 있을 때까지 기다린다
async fn until_back(cli: &reqwest::Client, nas: &[String], every: Duration) {
    let mut n = 0;
    while n < BACK_N {
        tokio::time::sleep(every).await;
        let mut up = false;
        for base in nas {
            up = up || alive(cli, base).await;
        }
        n = if up { n + 1 } else { 0 };
    }
}

/// `/healthz` 에 5xx 말고 무엇이든 답하면(로그인 안내도) 살아 있다 — 멈추면 Cloudflare 가 502 · 530 을 대신 답한다(앱 panels2.rs `nas_alive` 와 같다)
async fn alive(cli: &reqwest::Client, base: &str) -> bool {
    let got = cli.get(format!("{base}/healthz")).send().await;
    matches!(got, Ok(r) if r.status().as_u16() < 500)
}

/// 이 기상청 주소들에 더 묻지 않는다 — 수집 고리(runner.rs)와 대신 받기(raw/pass.rs)가 같이 본다
fn stop(kma: &[String]) {
    for base in kma {
        gn_collect::kma::reach(base).close(STOPPED);
    }
    tracing::warn!("{STOPPED}");
}

/// PC 키 파일에서 서버 읽기 열쇠 — `GN_SERVER_KEY`, 없으면 `GN_API_KEY`(`GN_URL` 이 비었거나 gisang.day 일 때만 — 다른 서버의 열쇠는 보내지 않는다)
fn server_key(text: &str) -> Option<String> {
    let get = |k: &str| key_of(text, k);
    get("GN_SERVER_KEY").or_else(|| {
        get("GN_URL")
            .is_none_or(|u| u.trim_end_matches('/') == SERVER)
            .then(|| get("GN_API_KEY"))
            .flatten()
    })
}

fn key_of(text: &str, name: &str) -> Option<String> {
    crate::keys::parse(text.trim_start_matches('\u{feff}'))
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.trim().trim_matches('"').to_owned())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(v: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| v.iter().find(|(n, _)| *n == k).map(|(_, x)| x.to_string())
    }

    #[test]
    fn pc_자체_api_만_걸린다() {
        // PC 앱 dashlocal.rs 의 '자체 API'
        let pc = [
            ("GN_BIND", "127.0.0.1:8012"),
            ("GN_KEYS_FILE", "C:\\Users\\USER\\.gisang\\api_keys.txt"),
            ("GN_COLLECT_ALL", "1"),
            ("GN_COLLECT_LIVE", "1"),
        ];
        assert!(pc_self_api(env(&pc)) && pc_own(env(&pc)));
        // 언레이드 서버 — 바깥에 열고 키 파일이 없다
        let nas = [
            ("GN_BIND", "0.0.0.0:8002"),
            ("GN_COLLECT_ALL", "1"),
            ("GN_COLLECT_LIVE", "1"),
        ];
        assert!(!pc_self_api(env(&nas)) && !pc_own(env(&nas)));
        // 서버에 키 파일을 붙여도, 시험(가짜 기상청)이어도 걸리지 않는다
        assert!(!pc_self_api(env(&[
            ("GN_BIND", "0.0.0.0:8002"),
            ("GN_KEYS_FILE", "/keys.txt"),
            ("GN_COLLECT_LIVE", "1"),
        ])));
        assert!(!pc_self_api(env(&[
            ("GN_BIND", "127.0.0.1:18014"),
            ("GN_KEYS_FILE", "/keys.txt"),
        ])));
        assert!(!pc_self_api(env(&[])));
    }

    #[test]
    fn 비상_허락이_있으면_막지_않는다() {
        let pc = |ok: &'static str| {
            pc_self_api(env(&[
                ("GN_BIND", "127.0.0.1:8012"),
                ("GN_KEYS_FILE", "/keys.txt"),
                ("GN_COLLECT_LIVE", "1"),
                ("GN_SELF_OK", ok),
            ]))
        };
        assert!(!pc("1"), "앱이 허락하고 띄운 것 — 그대로 뜬다");
        assert!(!pc(" 1 "));
        for no in ["", "0", "true"] {
            assert!(pc(no), "{no:?} — 지금처럼 서버 경유");
        }
    }

    #[test]
    fn 서버_열쇠는_그_서버_것만() {
        let k = |t: &str| server_key(t);
        assert_eq!(
            k("\u{feff}ORG_API_KEY=o\nGN_SERVER_KEY = s\nGN_API_KEY=a\n").as_deref(),
            Some("s")
        );
        assert_eq!(k("GN_API_KEY=a\n").as_deref(), Some("a"));
        assert_eq!(
            k("GN_URL=https://gisang.day/\nGN_API_KEY=a\n").as_deref(),
            Some("a")
        );
        assert_eq!(k("GN_URL=http://10.0.0.9:8002\nGN_API_KEY=a\n"), None);
        assert_eq!(k("ORG_API_KEY=o\nGN_SERVER_KEY=\n"), None);
    }

    /// 나스를 살피는 것은 비상 허락을 받고 스스로 모으는 PC 뿐 — 나스 · 개인 서버 · 서버를 거치는 PC 는 아니다
    #[test]
    fn 스스로_모으는_피시만_나스를_살핀다() {
        let run = |bind: &'static str, keys: &'static str, ok: &'static str| {
            pc_self_run(env(&[
                ("GN_BIND", bind),
                ("GN_KEYS_FILE", keys),
                ("GN_COLLECT_ALL", "1"),
                ("GN_COLLECT_LIVE", "1"),
                ("GN_SELF_OK", ok),
            ]))
        };
        assert!(run("127.0.0.1:8012", "/keys.txt", "1"));
        assert!(!run("127.0.0.1:8012", "/keys.txt", ""), "서버 경유 PC");
        for keys in ["", "/keys.txt"] {
            for ok in ["", "1"] {
                assert!(!run("0.0.0.0:8002", keys, ok), "나스 · 개인 서버");
            }
        }
        assert!(!run("127.0.0.1:8002", "", "1"), "키 파일이 없으면 서버다");
    }

    #[test]
    fn 살필_나스_주소() {
        assert_eq!(servers(""), [SERVER]);
        assert_eq!(servers("GN_URL=https://gisang.day/\n"), [SERVER]);
        assert_eq!(
            servers("\u{feff}GN_URL = \"http://10.0.0.9:8002/\"\n"),
            [SERVER, "http://10.0.0.9:8002"]
        );
        // 이 프로그램 스스로 · 주소가 아닌 것
        for own in [
            "http://127.0.0.1:8012",
            "http://localhost:8012",
            "http://[::1]:8012",
            "http://0.0.0.0:8012",
            "gisang.day",
        ] {
            assert_eq!(servers(&format!("GN_URL={own}\n")), [SERVER], "{own}");
        }
    }

    /// 차례대로 이 상태로 답하는 서버(끝나면 마지막 것) — (주소, 물은 수)
    fn answers(codes: &'static [u16]) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::{
            io::{Read, Write},
            sync::atomic::Ordering,
        };
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", l.local_addr().expect("주소"));
        let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = n.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let _ = c.read(&mut [0u8; 4096]);
                let i = seen.fetch_add(1, Ordering::SeqCst);
                let code = codes[i.min(codes.len() - 1)];
                let _ = write!(
                    c,
                    "HTTP/1.1 {code} x\r\nlocation: /login.html\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
            }
        });
        (base, n)
    }

    /// 나스가 5번 이어서 살아 있어야 멈춘다(고리 · 대신 받기가 정말 안 나가는지는 runner · raw/pass 시험)
    #[tokio::test]
    async fn 나스가_돌아오면_기상청을_더_부르지_않는다() {
        use std::sync::atomic::Ordering::SeqCst;
        // 멈춤 · 네 번 살았다가 다시 멈춤 · 그 뒤 죽 살아 있음(로그인 안내 303 도 산 것)
        let (nas, asked) = answers(&[530, 200, 200, 200, 200, 502, 303]);
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            format!("http://{}", l.local_addr().expect("주소"))
        };
        let kma = "http://127.0.0.1:9/via-back";
        let reach = gn_collect::kma::reach(kma);
        assert!(reach.ask("/api/x").is_ok());
        let cli = looker().expect("클라이언트");
        until_back(&cli, &[dead, nas], Duration::from_millis(1)).await;
        assert_eq!(asked.load(SeqCst), 11, "네 번으로는 멈추지 않는다");
        stop(&[kma.to_owned()]);
        assert_eq!(reach.ask("/api/x"), Err(STOPPED.to_owned()));
    }
}
