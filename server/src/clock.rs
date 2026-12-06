//! 지금 시각 — 파이썬 판 app/clock.py. `GN_NOW`(YYYYMMDDHHMM)가 있으면 그 시각에 멈추고,
//! 없으면 이 컴퓨터 시계(TZ — 도커 판은 Asia/Seoul)를 쓴다.

use std::sync::LazyLock;

use chrono::{Local, NaiveDateTime};

static PINNED: LazyLock<Option<NaiveDateTime>> = LazyLock::new(|| {
    // 시연 서버(GN_DEMO — mapdemo.rs)는 굳힌 시각(meta.now)
    crate::mapdemo::pinned().or_else(|| {
        std::env::var("GN_NOW")
            .ok()
            .and_then(|s| NaiveDateTime::parse_from_str(&s, "%Y%m%d%H%M").ok())
    })
});

pub fn now() -> NaiveDateTime {
    PINNED.unwrap_or_else(|| Local::now().naive_local())
}

/// 멈춘 시각(`GN_NOW`) — 실황이면 None(파이썬 판 clock.PINNED).
pub fn pinned() -> Option<NaiveDateTime> {
    *PINNED
}
