//! 침수흔적도(재난안전데이터 DSSP-IF-00117) — 파이썬 판 `safety.run()` 의 `flood` 갈래를 서버 안에서(7일마다). **꺼짐이 기본**.
//!
//! 산사태 · 저수지(`safety.rs`, `GN_SAFETY=1`)는 이 갈래를 받지 않고 '다른 곳이 받는다'(`GN_SAFETY_FLOOD`)만 알았다 —
//! 파이썬 판을 끄면 받을 곳이 없어 `cache/safety_flood.json` 이 낡는다. 수집 코드는 gn-collect `safety_flood` 그대로(`gn_collect::safety`).
//!
//! - 켜기: `GN_SAFETY_FLOOD_KEY`(파이썬 판 `SD_FLOODMAP_KEY`)가 있으면. 산사태 스위치(`GN_SAFETY=1` · `_CUTOVER=1` · `GN_WRITE=1`)가 켜져 있어야 한다
//!   — 같은 포털 주소(`GN_SAFETY_URL` · `GN_SAFETY_LIVE`) · 같은 하루 호출 수 표(`sd_calls_flood`)를 쓴다. 없으면 뜨지 않는다.
//! - 켜면 `/api/safety` 의 `keys.flood` 가 참이 된다(safety.rs — `GN_SAFETY_FLOOD` 와 같은 뜻).
//! - 때: 켠 지 60초 뒤, 그다음 `GN_SAFETY_FLOOD_EVERY` 초마다(기본 3600) 한 번 묻고, 파일이 7일 안이면 건너뛴다(파이썬 판 `_due`). 0 = 스스로 돌지 않음(시험).
//! - 실패는 로그만(파이썬 판처럼 메모리 · 로그 — collect_log 에 적지 않는다). 키는 수집기가 날것 · 인코딩 꼴 둘 다 `***` 로 가린다.

use std::time::Duration;

use anyhow::bail;
use gn_collect::{
    safety::{self, Outcome, Portal},
    store::Store,
};

use crate::db::Db;

/// 파이썬 판 키 이름을 Rust 판 이름으로 — 포털 주소 · 진짜인가는 산사태와 같은 변수
pub(crate) fn portal_get(get: &impl Fn(&str) -> Option<String>, k: &str) -> Option<String> {
    match k {
        "GN_COLLECT_SD_BASE" => get("GN_SAFETY_URL"),
        "GN_COLLECT_LIVE" => get("GN_SAFETY_LIVE"),
        "GN_COLLECT_SD_FLOODMAP_KEY" => get("GN_SAFETY_FLOOD_KEY"),
        "DISABLE_SSL_VERIFICATION" => get(k),
        _ => None,
    }
}

/// 켜는가 — 키가 있으면 참(빈 글은 없음)
pub fn wanted(get: &impl Fn(&str) -> Option<String>) -> bool {
    get("GN_SAFETY_FLOOD_KEY").is_some_and(|k| !k.is_empty())
}

/// main — 꺼져 있으면(키 없음) 아무것도 하지 않는다
pub fn start(db: Option<&Db>) -> anyhow::Result<()> {
    let get = |k: &str| std::env::var(k).ok();
    if !wanted(&get) {
        return Ok(());
    }
    if crate::safety::SWITCH.get().is_none() {
        bail!(
            "GN_SAFETY_FLOOD_KEY 는 산사태 스위치(GN_SAFETY=1 · GN_SAFETY_CUTOVER=1 · GN_WRITE=1)와 같이 — 같은 포털 · 같은 호출 수 표"
        );
    }
    let Some(db) = db else {
        bail!("GN_SAFETY_FLOOD_KEY 인데 GN_STATE 가 없다");
    };
    let portal = Portal::with_state(db.state.clone(), |k| portal_get(&get, k))
        .map_err(|e| anyhow::anyhow!("침수흔적도: {e}"))?;
    let every = match get("GN_SAFETY_FLOOD_EVERY").filter(|s| !s.is_empty()) {
        None => 3600,
        Some(s) => s
            .parse::<u64>()
            .map_err(|_| anyhow::anyhow!("GN_SAFETY_FLOOD_EVERY 는 초(0 이상 정수)"))?,
    };
    tracing::warn!(
        every,
        "침수흔적도 켜짐(GN_SAFETY_FLOOD_KEY) — 7일마다 재난안전데이터에서 받아 cache/safety_flood.json 을 쓴다"
    );
    if every == 0 {
        return Ok(());
    }
    // Store(rusqlite) 는 await 를 건너 Send 가 아니다 — 제 스레드 · 제 런타임(gn-collect safety_flood 와 같은 꼴)
    std::thread::Builder::new()
        .name("gn-flood".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::warn!(error = %e, "침수흔적도 — 런타임을 못 만든다, 멈춘다");
                    return;
                }
            };
            std::thread::sleep(Duration::from_secs(60));
            loop {
                once(&rt, &portal);
                std::thread::sleep(Duration::from_secs(every));
            }
        })?;
    Ok(())
}

fn once(rt: &tokio::runtime::Runtime, p: &Portal) {
    let st = match Store::open(&p.state) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "침수흔적도 — DB 를 못 연다");
            return;
        }
    };
    match rt.block_on(safety::collect(p, &st, crate::clock::now())) {
        Ok(Outcome::NotDue) => tracing::debug!("침수흔적도 — 7일 안, 건너뜀"),
        Ok(Outcome::Wrote(n)) => tracing::info!(n, "침수흔적도 받음"),
        Err(e) => tracing::warn!(error = %e, "침수흔적도 실패"),
    }
}

#[cfg(test)]
mod tests {
    use super::{portal_get, wanted};

    #[test]
    fn maps_names_and_hides_others() {
        let env = |k: &str| match k {
            "GN_SAFETY_URL" => Some("http://127.0.0.1:9/V2/api/".to_owned()),
            "GN_SAFETY_FLOOD_KEY" => Some("k".to_owned()),
            "GN_COLLECT_STATE" => Some("/elsewhere".to_owned()),
            _ => None,
        };
        assert_eq!(
            portal_get(&env, "GN_COLLECT_SD_BASE").as_deref(),
            Some("http://127.0.0.1:9/V2/api/")
        );
        assert_eq!(
            portal_get(&env, "GN_COLLECT_SD_FLOODMAP_KEY").as_deref(),
            Some("k")
        );
        // 시험 state 변수 등 다른 이름은 보이지 않는다
        assert_eq!(portal_get(&env, "GN_COLLECT_STATE"), None);
        assert!(wanted(&env));
        assert!(!wanted(&|_: &str| Some(String::new())));
    }

    #[test]
    fn portal_refuses_far_address_without_live() {
        let dir = std::env::temp_dir();
        let far = |k: &str| match k {
            "GN_COLLECT_SD_BASE" => Some("https://www.safetydata.go.kr/V2/api/".to_owned()),
            "GN_COLLECT_SD_FLOODMAP_KEY" => Some("k".to_owned()),
            _ => None,
        };
        assert!(gn_collect::safety::Portal::with_state(dir.clone(), far).is_err());
        let near = |k: &str| match k {
            "GN_COLLECT_SD_BASE" => Some("http://127.0.0.1:9/V2/api/".to_owned()),
            "GN_COLLECT_SD_FLOODMAP_KEY" => Some("k".to_owned()),
            _ => None,
        };
        assert!(gn_collect::safety::Portal::with_state(dir, near).is_ok());
    }
}
