//! 밤 정리 시간표 — 파이썬 판 스케줄러의 `maint` 일(`sched.add_job(_nightly, "cron", hour=4, minute=20, max_instances=1, coalesce=True)`,
//! `AsyncIOScheduler(timezone="Asia/Seoul")`)을 `gn-collect maint-daily` 로.
//!
//! 한 번 도는 일은 `maint::nightly`(그대로) — 여기는 **언제 부르나**만이다. 켜는 문은 `maint::gate` 그대로(`GN_COLLECT_MAINT=1` + 표지 · DB 가
//! 이미 있는 시험 state) — 운영 state 에서는 돌지 않는다. 돌 때마다 문을 다시 본다(표지를 지우면 다음 차례에 멈춘다).
//!
//! APScheduler 3.11 과 같게:
//! - 다음 시각 = `CronTrigger(hour=4, minute=20).get_next_fire_time(None, now)` — 지금을 **초 단위로 올린**(`datetime_ceil`) 뒤
//!   그 시각 이상인 첫 04:20:00. 04:20:00.000 에 켜면 곧바로, 04:20:00.3 이면 다음 날(`maintdaily/cron_truth.json` — 파이썬 판으로 잰 값과 견준다).
//! - 늦음(`misfire_grace_time` 기본 1초): 깨어난 때가 그 시각보다 1초 **넘게** 늦으면 그 차례는 건너뛴다(컴퓨터가 잠들었다 깸 등).
//! - `coalesce` · `max_instances=1`: 한 번 도는 동안 지난 차례는 돌지 않는다 — Rust 는 돌고 난 뒤 지금부터 다음 시각을 다시 센다(같은 결과).
//! - 벽시계를 믿는다(파이썬 판 `datetime.now(tz)`) — 기다림은 단조 시계로 잘게(최대 60초) 자고, 깰 때마다 벽시계로 다시 본다(시계를 뒤로 돌리면 더 잔다).
//!
//! 시각대는 이 프로세스의 지역 시각(`TZ=Asia/Seoul` — 컨테이너에 넣는다. 서울은 일광 절약 시간이 없어 지역 시각이 곧 KST 다).
//! `GN_NOW` 가 있으면 거절한다(하루 시간표를 굳은 시각으로 돌 수 없다 — 한 번 돌기는 `gn-collect maint`).

use std::{process::ExitCode, time::Duration as StdDuration};

use chrono::{Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use crate::{maint, store};

/// `hour=4, minute=20`(second 는 CronTrigger 기본 0)
pub const AT: (u32, u32) = (4, 20);
/// APScheduler `_job_defaults["misfire_grace_time"]`(초) — 이보다 **넘게** 늦으면 건너뛴다
pub const GRACE: Duration = Duration::seconds(1);
/// 한 번에 자는 최대(단조 시계) — 깰 때마다 벽시계를 다시 본다
const NAP: StdDuration = StdDuration::from_secs(60);

/// `datetime_ceil` — 마이크로초가 있으면 다음 초로
fn ceil_second(t: NaiveDateTime) -> NaiveDateTime {
    if t.nanosecond() == 0 {
        t
    } else {
        t.with_nanosecond(0).expect("0 나노초") + Duration::seconds(1)
    }
}

/// 지금 뒤(같거나) 첫 04:20:00 — `CronTrigger(hour=4, minute=20).get_next_fire_time(None, now)`
pub fn next_fire(now: NaiveDateTime) -> NaiveDateTime {
    let t = ceil_second(now);
    let at = NaiveTime::from_hms_opt(AT.0, AT.1, 0).expect("04:20");
    let today = t.date().and_time(at);
    if today >= t {
        today
    } else {
        let next: NaiveDate = t.date().succ_opt().expect("다음 날");
        next.and_time(at)
    }
}

/// `gn-collect maint-daily` — 문을 보고(거절이면 2), 04:20 마다 `maint::nightly`. 문이 닫히면(표지 · DB 가 없어짐 · 스위치) 1 로 끝난다.
pub fn main() -> ExitCode {
    let get = |k: &str| std::env::var(k).ok();
    if get("GN_NOW").is_some_and(|v| !v.is_empty()) {
        eprintln!(
            "gn-collect 거절: maint-daily 는 GN_NOW 없이(벽시계) — 한 번 돌기는 gn-collect maint"
        );
        return ExitCode::from(2);
    }
    if let Err(why) = maint::gate(&get) {
        eprintln!("gn-collect 거절: {why}");
        return ExitCode::from(2);
    }
    println!(
        "maint-daily — 매일 {:02}:{:02}(지역 시각), 다음 {}",
        AT.0,
        AT.1,
        next_fire(wall())
    );
    let mut code = ExitCode::SUCCESS;
    run_loop(
        wall,
        std::thread::sleep,
        |_| {
            // 차례마다 문을 다시 본다 — 그사이 표지를 지웠으면 지우지 않고 멈춘다
            let state = match maint::gate(&get) {
                Ok(s) => s,
                Err(why) => {
                    println!("maint-daily 멈춤: {why}");
                    code = ExitCode::from(1);
                    return false;
                }
            };
            match store::Store::open(&state) {
                // 파이썬 판 _nightly 와 같게 지금 시각(datetime.now())으로 돈다 — 예외는 로그에만(스케줄러는 계속)
                Ok(st) => match maint::nightly(&st, &state, wall()) {
                    Ok(rep) if rep.auto => println!(
                        "ok maint — 지움 {:?} · 고아 qpf 폴더 {}",
                        rep.removed, rep.orphan_dirs
                    ),
                    Ok(_) => println!("ok maint — 자동 정리 꺼짐(retention.auto)"),
                    Err(e) => println!("err maint: {e}"),
                },
                Err(e) => println!("err maint: DB 를 못 연다: {e}"),
            }
            true
        },
        |turn| match turn {
            Turn::Ran(at) => println!("maint-daily {at} 차례"),
            Turn::Missed(at, late) => println!(
                "maint-daily {at} 차례를 건너뜀 — {:.1}초 늦게 깨었다(misfire_grace_time 1초)",
                late.num_milliseconds() as f64 / 1000.0
            ),
        },
        None,
    );
    code
}

fn wall() -> NaiveDateTime {
    Local::now().naive_local()
}

/// 차례 하나의 끝 — 고리가 무엇을 했나(시험 · 로그)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// 그 시각에 돌았다(run 이 참 = 계속)
    Ran(NaiveDateTime),
    /// 1초 넘게 늦게 깨어 건너뛰었다
    Missed(NaiveDateTime, Duration),
}

/// 고리 — `clock` 벽시계, `sleep` 단조 잠, `run(시각)` 한 번 돌기(거짓이면 멈춤). `turns` 차례를 다 돌면 끝(None = 끝없이).
pub fn run_loop(
    mut clock: impl FnMut() -> NaiveDateTime,
    mut sleep: impl FnMut(StdDuration),
    mut run: impl FnMut(NaiveDateTime) -> bool,
    mut log: impl FnMut(&Turn),
    turns: Option<usize>,
) {
    let mut done = 0;
    while turns.is_none_or(|n| done < n) {
        let fire = next_fire(clock());
        loop {
            let now = clock();
            if now >= fire {
                break;
            }
            let left = (fire - now).to_std().unwrap_or(StdDuration::ZERO);
            sleep(left.min(NAP));
        }
        let late = clock() - fire;
        done += 1;
        if late > GRACE {
            log(&Turn::Missed(fire, late));
            continue;
        }
        log(&Turn::Ran(fire));
        if !run(fire) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").expect(s)
    }

    /// 파이썬 판(APScheduler 3.11.3 CronTrigger)으로 잰 값 — `maintdaily/cron_truth.py`
    #[test]
    fn next_fire_same_as_apscheduler() {
        let truth: serde_json::Value =
            serde_json::from_str(include_str!("maintdaily/cron_truth.json")).expect("json");
        let defaults = &truth["job_defaults"];
        assert_eq!(defaults["misfire_grace_time"], 1);
        assert_eq!(defaults["coalesce"], true);
        assert_eq!(defaults["max_instances"], 1);
        let cases = truth["cases"].as_array().expect("cases");
        assert!(cases.len() >= 100, "{}", cases.len());
        for c in cases {
            let now = t(c[0].as_str().expect("now"));
            let want = t(c[1].as_str().expect("next"));
            assert_eq!(next_fire(now), want, "now {now}");
        }
    }

    /// 가짜 시계 — sleep 만큼 가고, 돌기는 `cost` 만큼 걸린다
    fn fake(
        start: &str,
        cost: Duration,
        jump: Option<(usize, Duration)>,
        turns: usize,
    ) -> Vec<Turn> {
        let now = Rc::new(Cell::new(t(start)));
        let naps = Rc::new(Cell::new(0usize));
        let mut seen = Vec::new();
        let (n1, n2, n3) = (now.clone(), now.clone(), now.clone());
        let nn = naps.clone();
        run_loop(
            move || n1.get(),
            move |d| {
                nn.set(nn.get() + 1);
                let mut d = Duration::from_std(d).expect("잠");
                if let Some((at, j)) = jump
                    && nn.get() == at
                {
                    d += j; // 이 잠 동안 컴퓨터가 잠들었다(또는 시계를 앞으로)
                }
                n2.set(n2.get() + d);
            },
            move |_| {
                n3.set(n3.get() + cost);
                true
            },
            |turn| seen.push(turn.clone()),
            Some(turns),
        );
        seen
    }

    #[test]
    fn loop_runs_daily_and_skips_late_wakeups() {
        let d = |s: &str| t(s);
        // 켠 때가 04:19:59 → 곧 04:20, 다음 날 04:20
        assert_eq!(
            fake("2026-12-06T04:19:59.000", Duration::minutes(3), None, 2),
            vec![
                Turn::Ran(d("2026-12-06T04:20:00.000")),
                Turn::Ran(d("2026-12-07T04:20:00.000"))
            ]
        );
        // 04:20:00.5 에 켬 → 다음 날(초 올림)
        assert_eq!(
            fake("2026-12-06T04:20:00.500", Duration::zero(), None, 1),
            vec![Turn::Ran(d("2026-12-07T04:20:00.000"))]
        );
        // 잠 하나가 2초 더 걸림(잠듦) → 그 차례는 늦음으로 건너뛰고 다음 날
        let got = fake(
            "2026-12-06T04:19:59.000",
            Duration::zero(),
            Some((1, Duration::seconds(2))),
            2,
        );
        assert_eq!(
            got,
            vec![
                Turn::Missed(d("2026-12-06T04:20:00.000"), Duration::seconds(2)),
                Turn::Ran(d("2026-12-07T04:20:00.000"))
            ]
        );
        // 딱 1초 늦음은 돈다(1초를 '넘게' 늦어야 건너뜀)
        let got = fake(
            "2026-12-06T04:19:59.000",
            Duration::zero(),
            Some((1, Duration::seconds(1))),
            1,
        );
        assert_eq!(got, vec![Turn::Ran(d("2026-12-06T04:20:00.000"))]);
        // 하루 넘게 걸린 정리 — 그동안의 차례는 없다(max_instances=1), 끝난 뒤 다음 04:20
        assert_eq!(
            fake("2026-12-06T04:19:00.000", Duration::hours(25), None, 2),
            vec![
                Turn::Ran(d("2026-12-06T04:20:00.000")),
                Turn::Ran(d("2026-12-08T04:20:00.000"))
            ]
        );
        // 하루를 넘는 기다림도 60초씩 자며 벽시계를 다시 본다
        let naps = Rc::new(Cell::new(0usize));
        let now = Rc::new(Cell::new(t("2026-12-06T05:00:00.000")));
        let (a, b, c) = (now.clone(), now.clone(), naps.clone());
        run_loop(
            move || a.get(),
            move |s| {
                assert!(s <= NAP);
                c.set(c.get() + 1);
                b.set(b.get() + Duration::from_std(s).expect("잠"));
            },
            |_| false,
            |_| {},
            Some(1),
        );
        assert_eq!(now.get(), t("2026-12-07T04:20:00.000"));
        assert_eq!(naps.get(), 23 * 60 + 20);
    }

    #[test]
    fn clock_set_back_sleeps_more() {
        // 깨어 보니 벽시계가 10분 뒤로 — 그 시각까지 다시 잔다
        let now = Rc::new(Cell::new(t("2026-12-06T04:19:30.000")));
        let calls = Rc::new(Cell::new(0usize));
        let (a, b, c) = (now.clone(), now.clone(), calls.clone());
        let mut ran = Vec::new();
        run_loop(
            move || a.get(),
            move |s| {
                c.set(c.get() + 1);
                let mut v = b.get() + Duration::from_std(s).expect("잠");
                if c.get() == 1 {
                    v -= Duration::minutes(10);
                }
                b.set(v);
            },
            |at| {
                ran.push(at);
                false
            },
            |_| {},
            Some(1),
        );
        assert_eq!(ran, vec![t("2026-12-06T04:20:00.000")]);
        assert!(calls.get() > 2);
    }
}
