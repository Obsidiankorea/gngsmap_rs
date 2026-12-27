//! 새 기상청 키가 어느 주소의 것인가 — 저장하기 전에 두 주소에 작은 자료(지금 발효 특보)를 하나씩 물어 고른다.
//!
//! API허브는 계정에 따라 부르는 주소가 다르다(`guard::KMA_HOSTS` — 기관 계정 `apihub-pub`, 일반 계정 `apihub`). 틀린 쪽은 키가 맞아도
//! HTTP 401 `유효한 인증키가 아닙니다.` 로 답한다.
//! - 받아 준 쪽을 고른다. 한도 초과(403 · 429)는 키가 맞는 것으로 본다. 둘 다 거부하면 저장하지 않는다.
//! - 닿지 못한 것은 거부가 아니다 — 지금 쓰는 주소가 답하지 않으면 그 주소로 두고 '확인하지 못했다'고 알린다.
//! - 키는 요청 주소에만 실린다: 따라가기(redirect)를 하지 않고, 오류 글(reqwest 는 주소를 적는다)도 받은 본문도 내보내지 않는다.

use std::time::Duration;

use gn_collect::guard;
use reqwest::Url;

use crate::ctext;

/// 물어볼 자료 — 수집기가 1분마다 받는 것과 같은 요청(collect alerts.rs)
const ASK: &str = "/api/typ01/url/wrn_now_data.php?fe=f&tm=&disp=1&help=0&authKey=";
/// 주소 차례(`guard::KMA_HOSTS`)대로 화면에 보이는 낱말
const KIND: [&str; 2] = ["기관용", "일반"];
/// 닿는 데 · 답을 다 받는 데(초) — 사람이 단추 앞에서 기다린다
const CONNECT: u64 = 6;
const TOTAL: u64 = 12;
/// 답을 가르는 데 읽는 앞부분(바이트)
const HEAD: usize = 4096;

/// 고를 수 있는 두 주소(기관용 · 일반 차례). 진짜 기상청은 `GN_COLLECT_LIVE=1` 일 때만, 아니면 시험이 준 loopback 둘
/// (`GN_KEYS_KMA_HOSTS=http://127.0.0.1:포트,http://127.0.0.1:포트`). 둘 다 아니면 None — 바깥에 묻지 않는다.
pub fn hosts(env: &impl Fn(&str) -> Option<String>) -> Option<[String; 2]> {
    if env("GN_COLLECT_LIVE").as_deref() == Some("1") {
        return Some(guard::KMA_HOSTS.map(str::to_owned));
    }
    let v = env("GN_KEYS_KMA_HOSTS")?;
    let (a, b) = v.split_once(',')?;
    let ok = |s: &str| Url::parse(s).is_ok_and(|u| guard::loopback_url(&u));
    (ok(a) && ok(b)).then(|| [a.to_owned(), b.to_owned()])
}

/// 이 주소를 화면에 부르는 낱말 — 둘 가운데 하나가 아니면 빈 글
pub fn kind(hosts: &[String; 2], base: &str) -> &'static str {
    hosts.iter().position(|h| h == base).map_or("", |i| KIND[i])
}

/// 한 주소의 답
#[derive(Debug, Clone, PartialEq)]
enum Said {
    /// 자료를 주었다
    Yes,
    /// 키는 알아보았으나 지금은 막았다(한도 초과 · 활용신청 전)
    Held,
    /// 유효한 인증키가 아니다
    No,
    /// 알 수 없다 — 까닭(키가 들지 않은 우리 글)
    Unsure(String),
}

/// 고른 것 — `base` 가 None 이면 주소를 적지 않는다(지금 쓰는 주소 그대로)
#[derive(Debug, PartialEq)]
pub struct Pick {
    pub base: Option<String>,
    pub note: String,
}

/// 새 키의 주소를 고른다. Err 는 저장하지 않는 까닭(화면 글). `now` = 지금 쓰는 주소.
pub async fn pick(
    env: &impl Fn(&str) -> Option<String>,
    now: Option<&str>,
    key: &str,
) -> Result<Pick, String> {
    let Some(hosts) = hosts(env) else {
        return Ok(Pick {
            base: None,
            note: "기상청에 묻지 않았다(시험 서버)".into(),
        });
    };
    let verify = guard::verify_tls(env("DISABLE_SSL_VERIFICATION").as_deref());
    let (a, b) = tokio::join!(ask(&hosts[0], key, verify), ask(&hosts[1], key, verify));
    let at = now.and_then(|n| hosts.iter().position(|h| h == n));
    decide([a, b], at).map(|(i, note)| Pick {
        base: i.map(|i| hosts[i].clone()),
        note,
    })
}

/// 두 답으로 고른다 — (주소 차례, 화면 글). `at` = 지금 쓰는 주소의 차례.
fn decide(said: [Said; 2], at: Option<usize>) -> Result<(Option<usize>, String), String> {
    // 자료를 준 쪽 > 막았지만 키를 아는 쪽. 둘이 같으면 지금 쓰는 쪽
    for want in [Said::Yes, Said::Held] {
        let hit: Vec<usize> = (0..2).filter(|i| said[*i] == want).collect();
        if let Some(i) = hit.iter().find(|i| Some(**i) == at).or(hit.first()) {
            let note = if want == Said::Yes {
                format!("기상청이 이 키를 받았다({} 주소)", KIND[*i])
            } else {
                format!(
                    "기상청이 이 키를 알아보았다({} 주소) — 다만 지금은 막아 두었다(하루 한도를 넘겼거나 활용신청 전)",
                    KIND[*i]
                )
            };
            return Ok((Some(*i), note));
        }
    }
    match &said {
        [Said::Unsure(a), Said::Unsure(b)] => Ok((
            at,
            format!(
                "기상청에 확인하지 못했다(기관용 {a} · 일반 {b}) — 주소는 쓰던 대로 둔다{}",
                at.map_or(String::new(), |i| format!("({})", KIND[i]))
            ),
        )),
        [Said::Unsure(why), Said::No] | [Said::No, Said::Unsure(why)] => {
            let i = usize::from(said[0] == Said::No); // 답하지 않은 쪽
            let text = format!(
                "{} 주소는 이 키를 거부했고, {} 주소는 확인하지 못했다({why})",
                KIND[1 - i],
                KIND[i]
            );
            if at == Some(i) {
                Ok((at, format!("{text} — 쓰던 {} 주소로 둔다", KIND[i])))
            } else {
                Err(format!(
                    "{text}. 지금 키를 그대로 둔다 — 조금 뒤 다시 해 본다"
                ))
            }
        }
        _ => Err(
            "기상청이 이 키를 받지 않는다(기관용 · 일반 두 주소 모두 '유효한 인증키가 아닙니다')"
                .into(),
        ),
    }
}

async fn ask(base: &str, key: &str, verify: bool) -> Said {
    let cli = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(CONNECT))
        .timeout(Duration::from_secs(TOTAL))
        .danger_accept_invalid_certs(!verify)
        .build();
    let Ok(cli) = cli else {
        return Said::Unsure("HTTP 연결을 만들지 못했다".into());
    };
    // 키는 켤 때와 같은 꼴 검사(win.rs `check`)를 지난 영숫자 · - · _ 뿐이라 그대로 싣는다
    let mut res = match cli.get(format!("{base}{ASK}{key}")).send().await {
        Ok(r) => r,
        // reqwest 오류 글에는 주소(키)가 든다 — 종류만
        Err(e) if e.is_connect() && e.is_timeout() => return Said::Unsure("연결 시간 초과".into()),
        Err(e) if e.is_timeout() => return Said::Unsure("답이 없음".into()),
        Err(e) if e.is_connect() => return Said::Unsure("연결 안 됨".into()),
        Err(_) => return Said::Unsure("연결이 끊김".into()),
    };
    let code = res.status().as_u16();
    let mut body = Vec::new();
    while body.len() < HEAD {
        match res.chunk().await {
            Ok(Some(c)) => body.extend_from_slice(&c),
            Ok(None) => break,
            // 앞부분이라도 왔으면 그것으로 가른다
            Err(_) if !body.is_empty() || code == 401 => break,
            Err(_) => return Said::Unsure("답을 받다가 끊김".into()),
        }
    }
    body.truncate(HEAD);
    read(code, &body)
}

/// 상태 코드 · 본문 앞부분 → 답
fn read(code: u16, body: &[u8]) -> Said {
    let text = match std::str::from_utf8(body) {
        Ok(t) => t.to_owned(),
        Err(e) if e.error_len().is_none() => {
            String::from_utf8_lossy(&body[..e.valid_up_to()]).into_owned()
        }
        Err(_) => ctext::euc_kr(body),
    };
    let text = text.trim_start_matches('\u{feff}').trim_start();
    // {"result":{"status":401,"message":"유효한 인증키가 아닙니다."}} — HTTP 상태와 다르게 올 수도 있어 본문 것을 먼저 본다
    let inner = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v["result"]["status"].as_u64())
        .and_then(|n| u16::try_from(n).ok());
    let bad_key = ["유효한 인증키가 아", "등록되지 않은", "SERVICE_KEY"]
        .iter()
        .any(|m| text.contains(m));
    match inner.unwrap_or(code) {
        401 => Said::No,
        _ if bad_key => Said::No,
        403 | 429 if text.starts_with('<') => {
            Said::Unsure(format!("방화벽 안내({code})")) // 키를 보고 한 답이 아니다
        }
        403 | 429 => Said::Held,
        200..=299 if text.contains("활용신청이 필요한") => Said::Held,
        200..=299 if text.starts_with('<') || text.is_empty() => {
            Said::Unsure("자료가 아닌 답".into())
        }
        200..=299 => Said::Yes,
        300..=399 => Said::Unsure("다른 곳으로 넘김".into()),
        n => Said::Unsure(format!("기상청 오류 {n}")),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        sync::{Arc, Mutex},
    };

    use super::*;

    const BAD: &str = r#"{"result":{"status":401,"message":"유효한 인증키가 아닙니다."}}"#;
    const OVER: &str = r#"{"result":{"status":403,"message":"하루 호출 한도를 넘었습니다."}}"#;
    const DATA: &str = "#START7777\n# REG_UP, REG_ID\nL1100000, L1100100\n#7777END\n";

    /// 늘 이렇게 답하는 가짜 기상청 — (주소, 받은 요청 첫 줄들)
    fn fake(status: &'static str, extra: &'static str, body: &str) -> (String, Seen) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}", l.local_addr().expect("주소"));
        let seen: Seen = Arc::default();
        let (s, body) = (seen.clone(), body.to_owned());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let mut b = [0u8; 4096];
                let n = c.read(&mut b).unwrap_or(0);
                let line = String::from_utf8_lossy(&b[..n]);
                s.lock()
                    .expect("잠금")
                    .push(line.lines().next().unwrap_or("").to_owned());
                let _ = write!(
                    c,
                    "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (base, seen)
    }
    type Seen = Arc<Mutex<Vec<String>>>;

    /// 아무도 듣지 않는 자리
    fn dead() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        format!("http://{}", l.local_addr().expect("주소"))
    }

    async fn go(a: &str, b: &str, now: &str) -> Result<Pick, String> {
        let hosts = format!("{a},{b}");
        let env = |k: &str| (k == "GN_KEYS_KMA_HOSTS").then(|| hosts.clone());
        pick(&env, Some(now), "KEY-abcdefgh_12345678").await
    }

    #[tokio::test]
    async fn 받아_주는_주소를_고른다() {
        let (yes, seen) = fake("200 OK", "", DATA);
        let (no, _) = fake("401 Unauthorized", "", BAD);
        let (over, _) = fake("403 Forbidden", "", OVER);
        let p = go(&no, &yes, &no).await.expect("고른다");
        assert_eq!(p.base.as_deref(), Some(yes.as_str()));
        assert!(p.note.contains("일반"), "{}", p.note);
        let line = seen.lock().expect("잠금")[0].clone();
        assert!(
            line.starts_with("GET /api/typ01/url/wrn_now_data.php?fe=f&tm=&disp=1&help=0&authKey=KEY-abcdefgh_12345678 "),
            "{line}"
        );
        let p = go(&yes, &no, &no).await.expect("고른다");
        assert_eq!(p.base.as_deref(), Some(yes.as_str()));
        assert!(p.note.contains("기관용"), "{}", p.note);
        // 한도 초과는 키가 맞는 것 — 자료를 준 쪽이 있으면 그쪽이 먼저
        let p = go(&over, &no, &no).await.expect("고른다");
        assert_eq!(p.base.as_deref(), Some(over.as_str()));
        assert!(p.note.contains("막아"), "{}", p.note);
        let p = go(&over, &yes, &over).await.expect("고른다");
        assert_eq!(p.base.as_deref(), Some(yes.as_str()));
        // 둘 다 받으면 쓰던 쪽
        let (yes2, _) = fake("200 OK", "", DATA);
        let p = go(&yes, &yes2, &yes2).await.expect("고른다");
        assert_eq!(p.base.as_deref(), Some(yes2.as_str()));
    }

    #[tokio::test]
    async fn 거부하면_저장하지_않고_못_닿으면_막지_않는다() {
        let (no, _) = fake("401 Unauthorized", "", BAD);
        let (no2, _) = fake("401 Unauthorized", "", BAD);
        let e = go(&no, &no2, &no).await.expect_err("둘 다 거부");
        assert!(e.contains("받지 않는다"), "{e}");
        // 둘 다 안 닿음 — 쓰던 주소로
        let (d1, d2) = (dead(), dead());
        let p = go(&d1, &d2, &d2).await.expect("막지 않는다");
        assert_eq!(p.base.as_deref(), Some(d2.as_str()));
        assert!(p.note.contains("확인하지 못했다"), "{}", p.note);
        // 쓰던 쪽이 안 닿고 다른 쪽이 거부 — 쓰던 대로 저장하고 알린다
        let p = go(&d1, &no, &d1).await.expect("쓰던 주소");
        assert_eq!(p.base.as_deref(), Some(d1.as_str()));
        assert!(
            p.note.contains("일반 주소는 이 키를 거부") && p.note.contains("기관용 주소는 확인"),
            "{}",
            p.note
        );
        // 쓰던 쪽이 거부하고 다른 쪽이 안 닿음 — 되는 키를 안 되는 키로 바꾸지 않는다
        let e = go(&d1, &no, &no).await.expect_err("그대로 둔다");
        assert!(e.contains("그대로 둔다"), "{e}");
    }

    /// 넘김(3xx)을 따라가지 않는다 — 키가 다른 곳에 실려 가지 않게
    #[tokio::test]
    async fn 넘김을_따라가지_않는다() {
        let (other, seen) = fake("200 OK", "", DATA);
        let loc: &'static str =
            Box::leak(format!("location: {other}/x?authKey=KEY\r\n").into_boxed_str());
        let (hop, _) = fake("302 Found", loc, "");
        let (no, _) = fake("401 Unauthorized", "", BAD);
        let p = go(&hop, &no, &hop).await.expect("쓰던 주소");
        assert!(p.note.contains("다른 곳으로 넘김"), "{}", p.note);
        assert!(!p.note.contains("KEY"));
        assert!(seen.lock().expect("잠금").is_empty(), "따라갔다");
    }

    #[test]
    fn 답을_가른다() {
        assert_eq!(read(401, BAD.as_bytes()), Said::No);
        assert_eq!(read(401, b""), Said::No);
        assert_eq!(read(200, BAD.as_bytes()), Said::No);
        assert_eq!(read(403, BAD.as_bytes()), Said::No);
        assert_eq!(read(403, OVER.as_bytes()), Said::Held);
        assert_eq!(read(429, b""), Said::Held);
        assert_eq!(
            read(200, "활용신청이 필요한 API 입니다".as_bytes()),
            Said::Held
        );
        assert_eq!(read(200, DATA.as_bytes()), Said::Yes);
        for (code, body) in [
            (403, "<html>차단</html>"),
            (200, "<html>로그인</html>"),
            (200, ""),
            (302, ""),
            (500, ""),
            (404, ""),
        ] {
            assert!(
                matches!(read(code, body.as_bytes()), Said::Unsure(_)),
                "{code}"
            );
        }
    }

    #[test]
    fn 바깥은_진짜일_때만() {
        let env = |v: &'static [(&str, &str)]| {
            move |k: &str| v.iter().find(|(n, _)| *n == k).map(|(_, x)| x.to_string())
        };
        assert_eq!(hosts(&env(&[])), None);
        assert_eq!(
            hosts(&env(&[(
                "GN_KEYS_KMA_HOSTS",
                "http://127.0.0.1:1,https://apihub.kma.go.kr"
            )])),
            None
        );
        let h = hosts(&env(&[
            ("GN_COLLECT_LIVE", "1"),
            ("GN_KEYS_KMA_HOSTS", "http://127.0.0.1:1,http://127.0.0.1:2"),
        ]))
        .expect("진짜");
        assert_eq!(
            h,
            ["https://apihub-pub.kma.go.kr", "https://apihub.kma.go.kr"]
        );
        assert_eq!(kind(&h, "https://apihub-pub.kma.go.kr"), "기관용");
        assert_eq!(kind(&h, "https://apihub.kma.go.kr"), "일반");
        assert_eq!(kind(&h, "http://127.0.0.1:1"), "");
    }
}
