//! `gn-server clear-collected <state 폴더>` — 수집해 쌓은 자료만 비우고 끝난다(PC 앱 대시보드 판 [자료 비우기]).
//!
//! DB(gnweather.db) 안에는 다시 받을 수 있는 수집 자료와 다시 못 얻는 것(설정 · 계정 · 근무 · 게시물 · 판단 · 상황 기록)이
//! 같이 있다 — 파일을 통째로 지우지 않고 수집 표만 비운다. 대시보드가 꺼져 있을 때 부른다.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

/// 비우는 표 — 모두 기상청 · 스방에서 다시 받는 것. 여기 없는 표는 건드리지 않는다
const TABLES: [&str; 18] = [
    "obs_hourly",
    "obs_minute",
    "bangjae_hourly",
    "bangjae_rain",
    "bangjae_temp",
    "fcst_rn1",
    "fcst_short",
    "fcst_short_run",
    "fcst_temp",
    "qpf_frame",
    "qpf_publish",
    "sansatai_pred",
    "sansatai_risk",
    "kma_raw",
    "nuri_img",
    "alert_raw",
    "alert_raw_bf",
    "snapshot",
];

/// 비운 줄 수. 표를 모두 비우거나(한 묶음) 하나도 안 비운다
fn clear(state: &Path) -> anyhow::Result<usize> {
    let mut rows = 0;
    let db = state.join("gnweather.db");
    if db.is_file() {
        let mut con = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        con.busy_timeout(std::time::Duration::from_secs(10))?;
        let tx = con.transaction()?;
        for t in TABLES.into_iter().chain(["collect_log"]) {
            let has: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                [t],
                |r| r.get(0),
            )?;
            if has {
                rows += tx.execute(&format!("DELETE FROM {t}"), [])?;
            }
        }
        tx.commit()?;
        con.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?; // 파일 크기도 줄인다
    }
    // 받아 둔 격자 · 그림, 기상청 답 보관
    let cache = state.join("cache");
    if cache.is_dir() {
        std::fs::remove_dir_all(&cache)?;
    }
    for f in ["", "-wal", "-shm"] {
        let p = state.join(format!("kma_keep.sqlite{f}"));
        if p.is_file() {
            std::fs::remove_file(&p)?;
        }
    }
    Ok(rows)
}

/// 끝 코드 — 0 비움 · 1 못 비움(까닭은 stderr) · 2 폴더를 안 주었다
pub fn cli(dir: Option<String>) -> i32 {
    let Some(d) = dir.filter(|d| Path::new(d).is_dir()) else {
        eprintln!("비울 자료 폴더가 없다");
        return 2;
    };
    match clear(Path::new(&d)) {
        Ok(n) => {
            println!("cleared {n}");
            0
        }
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 수집_자료만_비운다() {
        let d = std::env::temp_dir().join(format!("gn-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("cache/grid")).unwrap();
        std::fs::write(d.join("cache/grid/a.gz"), "x").unwrap();
        std::fs::write(d.join("kma_keep.sqlite"), "x").unwrap();
        std::fs::write(d.join("contacts.csv"), "x").unwrap();
        gn_collect::store::Store::open(&d).unwrap(); // 진짜 표 모양
        let con = Connection::open(d.join("gnweather.db")).unwrap();
        // 비울 표 이름이 진짜 스키마에 다 있다(이름을 잘못 적으면 조용히 안 비워진다)
        for t in TABLES {
            con.prepare(&format!("SELECT * FROM {t}")).unwrap();
        }
        con.execute_batch(
            "INSERT INTO bangjae_hourly(tm, stn, name, sigun, mm, fetched_at) VALUES('2026-12-01 00:00','1','a','창원',1,'');
             INSERT INTO setting(key, value) VALUES('retention','{}');",
        )
        .unwrap();
        drop(con);
        assert!(clear(&d).unwrap() >= 1);
        let con = Connection::open(d.join("gnweather.db")).unwrap();
        let n = |t: &str| -> i64 {
            con.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((n("bangjae_hourly"), n("setting")), (0, 1));
        assert!(!d.join("cache").exists() && !d.join("kma_keep.sqlite").exists());
        assert!(d.join("contacts.csv").exists());
        drop(con);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
