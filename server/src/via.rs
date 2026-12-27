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
//!
//! 풀 때는 [`ON`] 을 false 로(화면 글은 `data/static/js/11-misc.js` 의 `VIA_NOTE`).

use std::net::SocketAddr;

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
    let text = crate::keys::file()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    Some(match server_key(&text) {
        Some(k) => {
            eprintln!("{NOTE} — 수집하지 않는다");
            Ok((SERVER.into(), k))
        }
        None => Err(anyhow::anyhow!(
            "{NOTE}. 서버 읽기 열쇠(GN_SERVER_KEY)가 이 PC 에 없다 — 보고서 앱의 설정 › API 키에 넣고 다시 연다"
        )),
    })
}

/// PC 앱의 '자체 API' 켜기인가(dashlocal.rs 가 넣는 환경변수). 비상 허락(`GN_SELF_OK=1`)이 붙었으면 아니다
fn pc_self_api(env: impl Fn(&str) -> Option<String>) -> bool {
    env("GN_SELF_OK").is_none_or(|v| v.trim() != "1") && pc_own(env)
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

/// PC 키 파일에서 서버 읽기 열쇠 — `GN_SERVER_KEY`, 없으면 `GN_API_KEY`(`GN_URL` 이 비었거나 gisang.day 일 때만 — 다른 서버의 열쇠는 보내지 않는다)
fn server_key(text: &str) -> Option<String> {
    let kv = crate::keys::parse(text.trim_start_matches('\u{feff}'));
    let get = |k: &str| {
        kv.iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.trim().trim_matches('"').to_owned())
            .filter(|v| !v.is_empty())
    };
    get("GN_SERVER_KEY").or_else(|| {
        get("GN_URL")
            .is_none_or(|u| u.trim_end_matches('/') == SERVER)
            .then(|| get("GN_API_KEY"))
            .flatten()
    })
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
}
