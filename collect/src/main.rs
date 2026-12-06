//! gn-collect — 경남 기상 대시보드 수집기(손으로 한 번 돌리는 CLI).
//!
//! - `gn-collect <kind>` — 수집기 하나를 한 번 돌고 끝난다.
//! - `gn-collect safety_flood` — 침수흔적도(재난안전데이터, safety.rs). 기상청이 아니라 포털 주소 · 키(`GN_COLLECT_SD_*`)를 본다.
//! - `gn-collect maint` — 밤 정리(백업 + 지우기, maint.rs). **지운다** — `GN_COLLECT_MAINT=1` 과 표지 있는 시험 state 에서만.
//! - `gn-collect maint-daily` — 하루 정리(maintdaily.rs).
//!
//! 수집기 코드는 라이브러리(lib.rs)에 있다 — 운영에서는 서버(gn-server)가 그것을 수집 고리(`GN_COLLECT_ALL=1`)에 쓴다.
//! 이 바이너리는 서버 이미지(Dockerfile)에 들지 않는다 — 시험 state 에 손으로 돌려 볼 때만 쓴다.
//! 켜는 조건은 `guard.rs` — 시험 state(`GN_COLLECT_STATE`) · 기상청 주소(`GN_COLLECT_KMA_BASE`, 기본 loopback 만,
//! `GN_COLLECT_LIVE=1` 이면 진짜 기상청 하나) · 키가 다 있어야 한다. 수집기 설명은 docs/COLLECTORS.md.

use std::process::ExitCode;

use chrono::{Local, NaiveDateTime};
use gn_collect::{
    Ctx, KINDS, dispatch, guard, kma, maint, maintdaily, now_from_env, record_failure, safety,
    store,
};

fn usage() -> ExitCode {
    eprintln!(
        "쓰는 법: gn-collect <{}> | maint | maint-daily | safety_flood  (docs/COLLECTORS.md)",
        KINDS.join("|")
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["maint"] => nightly(),
        ["maint-daily"] => maintdaily::main(),
        ["safety_flood"] => safety_flood(),
        [kind] if KINDS.contains(kind) => once(kind),
        [kind] if !kind.starts_with('-') => {
            eprintln!("모르는 수집기: {kind}");
            ExitCode::from(2)
        }
        _ => usage(),
    }
}

/// 켜기 — 문지기 · (한 번 돌기면 GN_NOW) · 폴더 · DB · 런타임. 차례는 예전 그대로(문지기 → GN_NOW → 폴더).
fn setup(
    want_now: bool,
) -> Result<
    (
        guard::Config,
        NaiveDateTime,
        store::Store,
        tokio::runtime::Runtime,
    ),
    String,
> {
    let cfg = guard::from_env(|k| std::env::var(k).ok())
        .map_err(|why| format!("gn-collect 거절: {why}"))?;
    let now = if want_now {
        now_from_env().map_err(|why| format!("gn-collect 거절: {why}"))?
    } else {
        Local::now().naive_local()
    };
    guard::prepare(&cfg.state).map_err(|e| format!("gn-collect: state 폴더를 못 만든다: {e}"))?;
    let st =
        store::Store::open(&cfg.state).map_err(|e| format!("gn-collect: DB 를 못 연다: {e}"))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("gn-collect: 런타임: {e}"))?;
    Ok((cfg, now, st, rt))
}

fn once(kind: &str) -> ExitCode {
    let (cfg, now, st, rt) = match setup(true) {
        Ok(x) => x,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::from(2);
        }
    };
    let client = match kma::Kma::new(&cfg) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("gn-collect: HTTP 클라이언트: {e}");
            return ExitCode::from(2);
        }
    };
    let cx = Ctx {
        kma: &client,
        st: &st,
        now,
    };
    match rt.block_on(dispatch(kind, &cx)) {
        Ok(()) => {
            println!("ok {kind}");
            ExitCode::SUCCESS
        }
        Err(e) if kind == "alerts_backfill" => {
            // 파이썬 판은 create_task 로 띄워 예외를 아무 데도 적지 않는다
            println!("err {kind}: {e}");
            ExitCode::from(1)
        }
        Err(e) => {
            record_failure(&st, kind, &e);
            println!("err {kind}: {e}");
            ExitCode::from(1)
        }
    }
}

/// 밤 정리(maint.rs) — 기상청을 부르지 않으므로 기상청 주소 · 키는 보지 않는다. 문은 `maint::gate`.
fn nightly() -> ExitCode {
    let get = |k: &str| std::env::var(k).ok();
    let state = match maint::gate(&get) {
        Ok(s) => s,
        Err(why) => {
            eprintln!("gn-collect 거절: {why}");
            return ExitCode::from(2);
        }
    };
    let now = match now_from_env() {
        Ok(n) => n,
        Err(why) => {
            eprintln!("gn-collect 거절: {why}");
            return ExitCode::from(2);
        }
    };
    let st = match store::Store::open(&state) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("gn-collect: DB 를 못 연다: {e}");
            return ExitCode::from(2);
        }
    };
    match maint::nightly(&st, &state, now) {
        Ok(rep) => {
            if rep.auto {
                println!(
                    "ok maint — 지움 {:?} · 고아 qpf 폴더 {}",
                    rep.removed, rep.orphan_dirs
                );
            } else {
                println!("ok maint — 자동 정리 꺼짐(retention.auto)");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            // 파이썬 판 _nightly 는 이 예외를 스케줄러 로그에만 남긴다(collect_log 없음)
            println!("err maint: {e}");
            ExitCode::from(1)
        }
    }
}

/// 침수흔적도(safety.rs) — 파이썬 판 safety.run 은 실패를 메모리에만 두므로 collect_log 에 적지 않는다
fn safety_flood() -> ExitCode {
    let p = match safety::Portal::from_env(|k| std::env::var(k).ok()) {
        Ok(p) => p,
        Err(why) => {
            eprintln!("gn-collect 거절: {why}");
            return ExitCode::from(2);
        }
    };
    let now = match now_from_env() {
        Ok(n) => n,
        Err(why) => {
            eprintln!("gn-collect 거절: {why}");
            return ExitCode::from(2);
        }
    };
    if let Err(e) = guard::prepare(&p.state) {
        eprintln!("gn-collect: state 폴더를 못 만든다: {e}");
        return ExitCode::from(2);
    }
    let st = match store::Store::open(&p.state) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("gn-collect: DB 를 못 연다: {e}");
            return ExitCode::from(2);
        }
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("gn-collect: 런타임: {e}");
            return ExitCode::from(2);
        }
    };
    match rt.block_on(safety::collect(&p, &st, now)) {
        Ok(o) => {
            println!("ok safety_flood {o:?}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("err safety_flood: {e}");
            ExitCode::from(1)
        }
    }
}
