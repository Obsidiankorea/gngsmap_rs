//! 초단기예측 RN1 격자 수집 — 파이썬 판 app/collectors/forecast.py.
//!
//! 발표분(10분 칸에서 한 칸 물러선 것)마다 선행 1~6시간을 한 번씩. 빈 격자(전부 -99)면 직전 발표분으로 한 번 더.
//! 읍면동 값은 `fcst_rn1`, 경남 bbox 는 `cache/grid/vsrt/`.

use std::collections::{HashMap, HashSet};

use chrono::{Duration, NaiveDateTime, Timelike};
use rusqlite::params;

use crate::{Ctx, Fail, gridstore, kma::KmaError, py};

const HOURS_AHEAD: i64 = 6;

fn slot(now: NaiveDateTime) -> NaiveDateTime {
    let t = now
        .with_second(0)
        .and_then(|t| t.with_nanosecond(0))
        .expect("분");
    t - Duration::minutes(i64::from(t.minute() % 10)) - Duration::minutes(10)
}

async fn grid(cx: &Ctx<'_>, tmfc: &str, tmef: &str) -> Result<Vec<f64>, KmaError> {
    let text = cx
        .kma
        .fetch_text(
            cx.st,
            "/api/typ01/cgi-bin/url/nph-dfs_vsrt_grd",
            &[
                ("tmef", tmef.to_string()),
                ("vars", "RN1".into()),
                ("tmfc", tmfc.to_string()),
            ],
            true,
        )
        .await?;
    Ok(gridstore::parse_grid(&text))
}

/// forecast._pick — 격자 → {시군: {읍면동: 값}}(-90 이하는 0)
fn pick(vals: &[f64], width: i64) -> Vec<(String, String, f64)> {
    let mut out: HashMap<(String, String), f64> = HashMap::new();
    for c in &gridstore::GRIDS.0 {
        let i = (c.y - 1) * width + (c.x - 1);
        if i >= 0 && (i as usize) < vals.len() {
            let v = vals[i as usize];
            out.insert(
                (c.sigun.clone(), c.emd.clone()),
                if v <= -90.0 { 0.0 } else { v },
            );
        }
    }
    out.into_iter().map(|((s, e), v)| (s, e, v)).collect()
}

/// forecast.collect
pub async fn collect(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let base = slot(cx.now);
    let tmfc = base.format("%Y%m%d%H%M").to_string();
    let width = gridstore::GRIDS.1;

    let done: HashSet<String> = {
        let mut stmt = cx
            .st
            .con
            .prepare("SELECT DISTINCT tmef FROM fcst_rn1 WHERE tmfc=?")?;
        stmt.query_map([&tmfc], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?
    };

    let (mut saved, mut failed) = (0, Vec::<String>::new());
    for h in 1..=HOURS_AHEAD {
        let target = (base + Duration::hours(h)).with_minute(0).expect("정시");
        let tmef = target.format("%Y%m%d%H%M").to_string();
        if done.contains(&tmef) {
            continue;
        }
        let got = async {
            let mut vals = grid(cx, &tmfc, &tmef).await?;
            if gridstore::empty(&vals) {
                // 막 올라오는 중일 수 있다 — 직전 발표분으로 한 번 더
                let prev = (base - Duration::minutes(10))
                    .format("%Y%m%d%H%M")
                    .to_string();
                let alt = grid(cx, &prev, &tmef).await?;
                if gridstore::py_max(&alt).is_some_and(|m| m > -90.0) {
                    vals = alt;
                }
            }
            Ok::<_, KmaError>(vals)
        }
        .await;
        let vals = match got {
            Ok(v) => v,
            Err(e) => {
                failed.push(format!("{tmef}: {e}"));
                continue;
            }
        };
        // 두 발표 모두 비었다(전부 -99) — '비 0.0' 으로 굳히지 않는다. 다음 발표에서 다시 받는다
        if gridstore::empty(&vals) {
            failed.push(format!("{tmef}: 격자가 비어 있다"));
            continue;
        }
        let rows = pick(&vals, width);
        if rows.is_empty() {
            failed.push(format!("{tmef}: 격자 매칭 없음"));
            continue;
        }
        let stored = gridstore::crop_dfs(&vals).and_then(|a| {
            gridstore::save(cx.st, "vsrt", &format!("{tmfc}_{tmef}"), &a).map_err(|e| e.to_string())
        });
        if let Err(e) = stored {
            failed.push(format!("{tmef}: 지도 저장 실패 {e}"));
        }
        let tx = cx.st.con.unchecked_transaction()?;
        for (sig, emd, v) in &rows {
            tx.execute(
                "INSERT OR REPLACE INTO fcst_rn1
                           (tmfc, tmef, sigun, emd, rn1, fetched_at) VALUES(?,?,?,?,?,?)",
                params![tmfc, tmef, sig, emd, v, at],
            )?;
        }
        tx.commit()?;
        saved += 1;
    }

    gridstore::prune_runs(cx.st, "vsrt");
    let ok = saved > 0 || !done.is_empty();
    let mut detail = format!("발표 {} · {saved}구간", py::slice(&tmfc, 8, 12));
    if !failed.is_empty() {
        detail.push_str(&format!(" · 실패 {}", failed.len()));
    }
    cx.st.log_collect("forecast", ok, &at, &detail)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_steps_back_one() {
        let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").expect("시각");
        assert_eq!(slot(t("202612031447")), t("202612031430"));
        assert_eq!(slot(t("202612040003")), t("202612032350"));
    }

    /// 두 발표가 모두 빈 격자면 읍면동 '비 0.0' 으로 남기지 않는다. 0 이 든 격자(비 없음)는 그대로 남는다
    #[tokio::test]
    async fn 빈_격자는_비_없음이_아니다() {
        let run = async |v: &'static str| {
            let b = crate::testkit::Bench::new(move |_| Some(format!("{v} ").repeat(149 * 253)));
            let b = b.await;
            collect(&b.at("202612261720")).await.expect("수집");
            let n = |sql: &str| -> i64 { b.st.con.query_row(sql, [], |r| r.get(0)).expect("수") };
            (
                n("SELECT COUNT(*) FROM fcst_rn1"),
                n("SELECT ok FROM collect_log WHERE kind='forecast'"),
                b.asked("vsrt").len(),
            )
        };
        assert_eq!(run("-99.0").await, (0, 0, 12), "시각 여섯 × 두 발표");
        let (rows, ok, asked) = run("0.0").await;
        assert!(rows > 0 && rows % 6 == 0, "{rows}");
        assert_eq!((ok, asked), (1, 6));
    }
}
