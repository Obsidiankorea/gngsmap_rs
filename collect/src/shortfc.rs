//! 단기예보 격자 수집 — 파이썬 판 app/collectors/shortfc.py.
//!
//! 발표(02 · 05 · … · 23시, +20분부터)마다 오늘~모레 끝까지 PCP 를 한 시각씩. 한 발표분을 다 받아야 완료,
//! 덜 받았으면 다음 주기에 빠진 시각만. 아직 안 나온 발표분이면 직전 발표분. 발표분 3개만 남긴다.

use std::collections::HashSet;

use chrono::{Duration, NaiveDateTime, NaiveTime, Timelike};
use rusqlite::{OptionalExtension, params, types::Value as Sql};

use crate::{Ctx, Fail, gridstore, py};

const BASES: [u32; 8] = [2, 5, 8, 11, 14, 17, 20, 23];
const READY_MIN: i64 = 20;
const DAYS: i64 = 3;
const KEEP: usize = 3;

/// shortfc.base_of — 지금 받을 수 있는 가장 최근 발표시각
fn base_of(now: NaiveDateTime) -> NaiveDateTime {
    let t = now - Duration::minutes(READY_MIN);
    for d in 0..2 {
        let day = (t - Duration::days(d)).date();
        for h in BASES.iter().rev() {
            let b = day.and_time(NaiveTime::from_hms_opt(*h, 0, 0).expect("시"));
            if b <= t {
                return b;
            }
        }
    }
    unreachable!("이틀 안에 발표가 있다")
}

/// shortfc.plan — 이 발표분에서 받을 대상시각(오늘 · 내일 · 모레 강수량)
fn plan(base: NaiveDateTime, today: NaiveDateTime) -> Vec<NaiveDateTime> {
    let end = today.date().and_time(NaiveTime::MIN) + Duration::days(DAYS);
    let mut out = Vec::new();
    let mut t = base + Duration::hours(1);
    while t <= end {
        out.push(t);
        t += Duration::hours(1);
    }
    out
}

/// shortfc.cells — 읍면동이 걸친 격자 칸(겹침 없이)
fn cells() -> Vec<(i64, i64)> {
    let mut seen = Vec::new();
    let mut set = HashSet::new();
    for c in &gridstore::GRIDS.0 {
        if set.insert((c.x, c.y)) {
            seen.push((c.x, c.y));
        }
    }
    seen
}

fn sql_truthy(v: &Sql) -> bool {
    match v {
        Sql::Null => false,
        Sql::Integer(i) => *i != 0,
        Sql::Real(f) => *f != 0.0,
        Sql::Text(s) => !s.is_empty(),
        Sql::Blob(b) => !b.is_empty(),
    }
}

#[derive(Default)]
struct Res {
    tmfc: String,
    saved: usize,
    complete: bool,
    skipped: bool,
    missing: bool,
    failed: Vec<String>,
}

/// shortfc._fill — 한 발표분. 이미 받은 대상시각은 건너뛴다.
async fn fill(cx: &Ctx<'_>, base: NaiveDateTime, at: &str) -> Result<Res, Fail> {
    let tmfc = base.format("%Y%m%d%H").to_string();
    let width = gridstore::GRIDS.1;
    let xy = cells();
    let got: HashSet<String> = {
        let mut stmt = cx
            .st
            .con
            .prepare("SELECT DISTINCT var, tmef FROM fcst_short WHERE tmfc=?")?;
        stmt.query_map([&tmfc], |r| {
            Ok(format!(
                "{}{}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?
            ))
        })?
        .collect::<Result<_, _>>()?
    };
    let run: Option<Sql> = cx
        .st
        .con
        .query_row(
            "SELECT complete FROM fcst_short_run WHERE tmfc=?",
            [&tmfc],
            |r| r.get(0),
        )
        .optional()?;
    if run.as_ref().is_some_and(sql_truthy) {
        return Ok(Res {
            tmfc,
            complete: true,
            skipped: true,
            ..Res::default()
        });
    }

    let (mut saved, mut failed, mut pcp_end) = (0usize, Vec::<String>::new(), None::<String>);
    for t in plan(base, cx.now) {
        let var = "PCP";
        let tmef = t.format("%Y%m%d%H").to_string();
        if pcp_end.as_ref().is_some_and(|e| tmef > *e) {
            continue; // 선행시간 끝을 넘었다
        }
        if got.contains(&format!("{var}{tmef}")) {
            continue;
        }
        let text = cx
            .kma
            .fetch_text(
                cx.st,
                "/api/typ01/cgi-bin/url/nph-dfs_shrt_grd",
                &[
                    ("tmfc", tmfc.clone()),
                    ("tmef", format!("{tmef}00")),
                    ("vars", var.into()),
                ],
                true,
            )
            .await;
        let vals = match text {
            Ok(t) => gridstore::parse_grid(&t),
            Err(e) => {
                failed.push(format!("{var} {tmef}: {e}"));
                if saved == 0 && got.is_empty() {
                    break; // 첫 칸부터 막히면 더 두드리지 않는다
                }
                continue;
            }
        };
        if gridstore::empty(&vals) {
            if saved == 0 && got.is_empty() {
                return Ok(Res {
                    tmfc,
                    missing: true,
                    ..Res::default()
                });
            }
            pcp_end = Some(tmef);
            continue;
        }
        let stored = gridstore::crop_dfs(&vals).and_then(|a| {
            gridstore::save(cx.st, "shrt", &format!("{tmfc}_{tmef}"), &a).map_err(|e| e.to_string())
        });
        if let Err(e) = stored {
            failed.push(format!("{var} {tmef}: 지도 저장 실패 {e}"));
        }
        let tx = cx.st.con.unchecked_transaction()?;
        for &(x, y) in &xy {
            let i = (y - 1) * width + (x - 1);
            let v = (i >= 0 && (i as usize) < vals.len()).then(|| vals[i as usize]);
            let val = v.filter(|v| py::above(*v, -90.0));
            tx.execute(
                "INSERT OR REPLACE INTO fcst_short(tmfc, tmef, var, x, y, val, fetched_at)
                   VALUES(?,?,?,?,?,?,?)",
                params![tmfc, tmef, var, x, y, val, at],
            )?;
        }
        tx.commit()?;
        saved += 1;
    }

    let complete = failed.is_empty();
    cx.st.con.execute(
        "INSERT INTO fcst_short_run(tmfc, complete, fetched_at) VALUES(?,?,?)
               ON CONFLICT(tmfc) DO UPDATE SET complete=excluded.complete,
                 fetched_at=excluded.fetched_at",
        params![tmfc, i64::from(complete), at],
    )?;
    Ok(Res {
        tmfc,
        saved,
        complete,
        failed,
        ..Res::default()
    })
}

/// shortfc._prune
fn prune(cx: &Ctx<'_>) -> Result<(), Fail> {
    gridstore::prune_runs(cx.st, "shrt");
    let keep: Vec<String> = {
        let mut stmt = cx
            .st
            .con
            .prepare("SELECT tmfc FROM fcst_short_run ORDER BY tmfc DESC LIMIT ?")?;
        stmt.query_map([KEEP as i64], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?
    };
    if keep.len() < KEEP {
        return Ok(());
    }
    let last = &keep[keep.len() - 1];
    let tx = cx.st.con.unchecked_transaction()?;
    tx.execute("DELETE FROM fcst_short WHERE tmfc < ?", [last])?;
    tx.execute("DELETE FROM fcst_short_run WHERE tmfc < ?", [last])?;
    tx.commit()?;
    Ok(())
}

/// shortfc.collect
pub async fn collect(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let base = base_of(cx.now);
    let mut res = fill(cx, base, &at).await?;
    let mut note = None;
    if res.missing {
        let prev = base_of(base - Duration::minutes(1) + Duration::minutes(READY_MIN));
        res = fill(cx, prev, &at).await?;
        note = Some(format!("{:02}시 발표분 아직 없음", base.hour()));
    }
    prune(cx)?;

    let ok = res.complete || res.saved > 0;
    let mut msg = format!("발표 {}시", py::slice(&res.tmfc, 8, 10));
    if res.skipped {
        msg.push_str(" · 받아 둠");
    } else {
        msg.push_str(&format!(" · {}칸", res.saved));
    }
    if !res.failed.is_empty() {
        msg.push_str(&format!(" · 실패 {}", res.failed.len()));
    }
    if let Some(n) = note {
        msg.push_str(&format!(" · {n}"));
    }
    cx.st.log_collect("short", ok, &at, &msg)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").expect("시각")
    }

    #[test]
    fn base_and_plan() {
        assert_eq!(base_of(t("202612031419")), t("202612031100"));
        assert_eq!(base_of(t("202612031420")), t("202612031400"));
        assert_eq!(
            base_of(t("202612030210")),
            t("202612022300"),
            "자정 넘어 어제 23시"
        );
        let p = plan(t("202612032300"), t("202612032359"));
        assert_eq!(p.first(), Some(&t("202612040000")));
        assert_eq!(p.last(), Some(&t("202612060000")));
        assert_eq!(p.len(), 49);
    }
}
