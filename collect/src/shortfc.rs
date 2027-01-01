//! 단기예보 격자 수집 — 파이썬 판 app/collectors/shortfc.py.
//!
//! 발표(02 · 05 · … · 23시, +20분부터)마다 오늘~모레 끝까지 PCP 를 한 시각씩. 한 발표분을 다 받아야 완료,
//! 덜 받았으면 다음 주기에 빠진 시각만. 아직 안 나온 발표분이면 직전 발표분. 발표분 3개만 남긴다.

use std::{collections::HashSet, sync::Mutex};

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

/// shortfc._prune — 발표분 3개만. **칸이 있는** 발표만 센다: 받기에 실패한 발표도 줄(`fcst_short_run`)은 남아서, 그것까지 세면
/// 기상청이 9시간(발표 세 번) 끊긴 뒤 받아 둔 예보가 모두 지워졌다(2026-12-27). 끝까지 받은 가장 최근 발표도 남긴다.
fn prune(cx: &Ctx<'_>) -> Result<(), Fail> {
    gridstore::prune_runs(cx.st, "shrt");
    let keep: Vec<String> = {
        let mut stmt = cx
            .st
            .con
            .prepare("SELECT DISTINCT tmfc FROM fcst_short ORDER BY tmfc DESC LIMIT ?")?;
        stmt.query_map([KEEP as i64], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?
    };
    if keep.len() < KEEP {
        return Ok(());
    }
    let done: Option<String> = cx.st.con.query_row(
        "SELECT MAX(r.tmfc) FROM fcst_short_run r WHERE r.complete = 1
           AND EXISTS (SELECT 1 FROM fcst_short f WHERE f.tmfc = r.tmfc)",
        [],
        |r| r.get(0),
    )?;
    let third = &keep[keep.len() - 1];
    let last = done.as_ref().map_or(third, |d| d.min(third));
    let tx = cx.st.con.unchecked_transaction()?;
    tx.execute("DELETE FROM fcst_short WHERE tmfc < ?", [last])?;
    tx.execute("DELETE FROM fcst_short_run WHERE tmfc < ?", [last])?;
    tx.commit()?;
    Ok(())
}

/// 일 최저 · 최고 기온 칸 — 오늘 · 내일의 (요소, 효력 시각). 발표 뒤 효력만 있다
fn temp_plan(base: NaiveDateTime, today: NaiveDateTime) -> Vec<(&'static str, NaiveDateTime)> {
    (0..2)
        .flat_map(|d| [("TMN", d, 6), ("TMX", d, 15)])
        .map(|(var, d, h)| {
            let at = NaiveTime::from_hms_opt(h, 0, 0).expect("시");
            (var, (today.date() + Duration::days(d)).and_time(at))
        })
        .filter(|(_, ef)| *ef > base)
        .collect()
}

/// 비어 온 (발표 · 요소 · 효력) — 같은 발표에는 다시 묻지 않는다
static TEMP_EMPTY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 일 최저 · 최고 기온(기온 현황 팝업, 사용자 2027-01-01). 발표마다 많아야 네 번 부른다. 강수 예보와 따로라 실패해도 그쪽은 성공이다
async fn temps(cx: &Ctx<'_>, tmfc: &str, at: &str) -> Result<Option<String>, Fail> {
    let Ok(base) = NaiveDateTime::parse_from_str(&format!("{tmfc}00"), "%Y%m%d%H%M") else {
        return Ok(None);
    };
    for (var, ef) in temp_plan(base, cx.now) {
        let tmef = ef.format("%Y%m%d%H").to_string();
        let have: bool = cx.st.con.query_row(
            "SELECT EXISTS(SELECT 1 FROM fcst_temp WHERE tmef = ?1 AND var = ?2 AND tmfc >= ?3)",
            [&tmef, var, tmfc],
            |r| r.get(0),
        )?;
        let key = format!("{tmfc}{var}{tmef}");
        let empty = |k: &String| {
            TEMP_EMPTY
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(k)
        };
        if have || empty(&key) {
            continue;
        }
        let q = [
            ("tmfc", tmfc.to_owned()),
            ("tmef", format!("{tmef}00")),
            ("vars", var.to_owned()),
        ];
        let text = match cx
            .kma
            .fetch_text(cx.st, "/api/typ01/cgi-bin/url/nph-dfs_shrt_grd", &q, true)
            .await
        {
            Ok(t) => t,
            Err(e) => return Ok(Some(format!("{var} {tmef}: {e}"))),
        };
        let vals = gridstore::parse_grid(&text);
        if gridstore::empty(&vals) {
            let mut m = TEMP_EMPTY.lock().unwrap_or_else(|e| e.into_inner());
            if m.len() >= 32 {
                m.remove(0);
            }
            m.push(key);
            continue;
        }
        let tx = cx.st.con.unchecked_transaction()?;
        for (x, y) in cells() {
            let i = (y - 1) * gridstore::GRIDS.1 + (x - 1);
            let v = usize::try_from(i).ok().and_then(|i| vals.get(i).copied());
            let Some(v) = v.filter(|v| -50.0 < *v && *v < 60.0) else {
                continue;
            };
            tx.execute(
                "INSERT INTO fcst_temp(tmef, var, x, y, val, tmfc, fetched_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(tmef, var, x, y) DO UPDATE SET val=excluded.val, tmfc=excluded.tmfc, fetched_at=excluded.fetched_at",
                params![tmef, var, x, y, v, tmfc, at],
            )?;
        }
        tx.commit()?;
    }
    let old = (cx.now - Duration::days(2)).format("%Y%m%d%H").to_string();
    cx.st
        .con
        .execute("DELETE FROM fcst_temp WHERE tmef < ?1", [old])?;
    Ok(None)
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
    let warm = if res.missing {
        None
    } else {
        temps(cx, &res.tmfc, &at).await?
    };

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
    if let Some(w) = warm {
        msg.push_str(&format!(" · 기온 못 받음({})", py::head(&w, 120)));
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

    /// 최저는 06시 · 최고는 15시 칸, 발표 뒤 것만
    #[test]
    fn 기온_칸() {
        let p = |base, now| {
            temp_plan(t(base), t(now))
                .into_iter()
                .map(|(v, e)| format!("{v}{}", e.format("%d%H")))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            p("202701010500", "202701010530"),
            ["TMN0106", "TMX0115", "TMN0206", "TMX0215"]
        );
        assert_eq!(p("202701011700", "202701011840"), ["TMN0206", "TMX0215"]);
        // 자정 넘어 어제 23시 발표
        assert_eq!(p("202701012300", "202701020010")[0], "TMN0206");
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

    /// 칸이 있는 발표만 센다 — 끊긴 동안의 빈 발표가 받아 둔 예보를 밀어내지 않는다
    #[tokio::test]
    async fn 못_받은_발표는_세지_않는다() {
        let b = crate::testkit::Bench::new(|_| None).await;
        let run = |tmfc: &str, complete: bool, cells: bool| {
            b.st.con
                .execute(
                    "INSERT INTO fcst_short_run VALUES(?,?,'x')",
                    params![tmfc, complete],
                )
                .expect("발표");
            if cells {
                b.st.con
                    .execute(
                        "INSERT INTO fcst_short VALUES(?,'2026122800','PCP',1,1,0.0,'x')",
                        [tmfc],
                    )
                    .expect("칸");
            }
        };
        let left = |table: &str| -> Vec<String> {
            let sql = format!("SELECT DISTINCT tmfc FROM {table} ORDER BY tmfc");
            let mut q = b.st.con.prepare(&sql).expect("SQL");
            let v = q.query_map([], |r| r.get(0)).expect("읽기");
            v.collect::<Result<_, _>>().expect("줄")
        };
        let cx = b.at("202612271500");
        // 정상 — 지금처럼 셋만 남긴다
        for t in ["2026122602", "2026122605", "2026122608", "2026122611"] {
            run(t, true, true);
        }
        prune(&cx).expect("정리");
        let three = ["2026122605", "2026122608", "2026122611"];
        assert_eq!(left("fcst_short"), three);
        assert_eq!(left("fcst_short_run"), three);
        // 기상청이 끊겨 네 발표를 내리 못 받았다 — 하나도 지우지 않는다
        for t in ["2026122614", "2026122617", "2026122620", "2026122623"] {
            run(t, false, false);
            prune(&cx).expect("정리");
        }
        assert_eq!(left("fcst_short"), three);
        // 돌아왔지만 덜 받은 발표만 셋 — 끝까지 받은 마지막 것은 남긴다
        for t in ["2026122702", "2026122705", "2026122708"] {
            run(t, false, true);
        }
        prune(&cx).expect("정리");
        assert_eq!(left("fcst_short")[0], "2026122611");
        // 다시 다 받으면 셋만
        run("2026122711", true, true);
        prune(&cx).expect("정리");
        assert_eq!(
            left("fcst_short"),
            ["2026122705", "2026122708", "2026122711"]
        );
    }
}
