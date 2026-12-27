//! gn-collect 라이브러리 — 수집기 · 문지기 · 밤 정리. 바이너리 `gn-collect`(main.rs, 시험 CLI)와
//! 서버(gn-server)의 운영 수집 고리(`server/src/runner.rs`, 스위치 `GN_COLLECT_ALL=1` — 꺼짐이 기본)가 같이 쓴다.
//!
//! 파이썬 판 `main.run_one` 처럼, 수집기가 예외로 끝나면 `collect_log` 에 **이 컴퓨터 시계**로 실패를 적는다(`record_failure`).

pub mod alerts;
pub mod bangjae;
pub mod forecast;
pub mod gridrain;
pub mod gridstore;
pub mod guard;
pub mod kma;
pub mod maint;
pub mod maintdaily;
pub mod nc;
pub mod nuri;
pub mod prefetch;
pub mod py;
pub mod pyjson;
pub mod qpf;
pub mod qpfimg;
pub mod rain;
pub mod safety;
pub mod shortfc;
pub mod snow;
pub mod store;
#[cfg(test)]
pub(crate) mod testkit;
pub mod text;

use chrono::{Local, NaiveDateTime};

/// 수집기 하나가 쓰는 것
pub struct Ctx<'a> {
    pub kma: &'a kma::Kma,
    pub st: &'a store::Store,
    /// 수집기의 '지금' — `GN_NOW`(YYYYMMDDHHMM) 또는 이 컴퓨터 시계. 파이썬 판 수집기는 `datetime.now()`.
    pub now: NaiveDateTime,
}

impl Ctx<'_> {
    /// 파이썬 판 `at = now.strftime("%Y-%m-%d %H:%M")`
    pub fn at(&self) -> String {
        self.now.format("%Y-%m-%d %H:%M").to_string()
    }
}

/// 수집기가 끝난 이유 — Display 는 파이썬 판 `str(e)` 와 같은 글(Db · Io · Unsupported 는 다를 수 있다)
#[derive(Debug)]
pub enum Fail {
    Kma(kma::KmaError),
    /// 파이썬 판이 낼 예외 글(ValueError · TypeError · AttributeError …)
    Py(String),
    Db(rusqlite::Error),
    Io(String),
    /// 파이썬 판과 같은 결과를 장담 못 하는 입력 — 쓰지 않고 멈춘다
    Unsupported(&'static str),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Kma(e) => f.write_str(&e.0),
            Fail::Py(m) | Fail::Io(m) => f.write_str(m),
            Fail::Db(e) => write!(f, "{e}"),
            Fail::Unsupported(why) => write!(f, "gn-collect 가 옮기지 않은 경우: {why}"),
        }
    }
}

impl From<kma::KmaError> for Fail {
    fn from(e: kma::KmaError) -> Self {
        Fail::Kma(e)
    }
}

impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        Fail::Db(e)
    }
}

pub const KINDS: [&str; 11] = [
    "alerts",
    "rain",
    "minute",
    "forecast",
    "short",
    "prefetch",
    "odam",
    "grid",
    "snow",
    "qpf",
    "alerts_backfill",
];

pub fn now_from_env() -> Result<NaiveDateTime, String> {
    match std::env::var("GN_NOW") {
        Ok(s) if !s.is_empty() => NaiveDateTime::parse_from_str(&s, "%Y%m%d%H%M")
            .map_err(|_| format!("GN_NOW 는 YYYYMMDDHHMM: {s:?}")),
        _ => Ok(Local::now().naive_local()),
    }
}

/// 수집기 하나 — kind 는 KINDS 안에서 골라 온다
pub async fn dispatch(kind: &str, cx: &Ctx<'_>) -> Result<(), Fail> {
    match kind {
        "alerts" => alerts::collect(cx).await,
        "rain" => rain::collect(cx).await,
        "minute" => rain::collect_minute(cx).await,
        "forecast" => forecast::collect(cx).await,
        "short" => shortfc::collect(cx).await,
        "prefetch" => prefetch::collect(cx).await,
        "odam" => gridrain::collect_odam(cx).await,
        "grid" => gridrain::collect_grid(cx).await,
        "snow" => snow::collect(cx).await,
        "qpf" => qpf::collect(cx).await,
        "alerts_backfill" => alerts::backfill_raw(cx).await.map(|n| {
            println!("특보 원자료 {n} 시각 채움");
        }),
        _ => Err(Fail::Unsupported("모르는 수집기")),
    }
}

/// main.run_one — 실패를 이 컴퓨터 시계로 적는다
pub fn record_failure(st: &store::Store, kind: &str, e: &Fail) {
    let wall = Local::now()
        .naive_local()
        .format("%Y-%m-%d %H:%M")
        .to_string();
    if let Err(e2) = st.log_collect(kind, false, &wall, &e.to_string()) {
        eprintln!("gn-collect: 실패 기록도 못 남겼다: {e2}");
    }
}
