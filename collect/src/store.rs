//! 시험 state 의 DB · 캐시 — 파이썬 판 app/db.py 중 수집기가 쓰는 것(init · log_collect · 설정 · 스냅숏 · 원자료).
//!
//! 표 모양은 `schema.sql`(옛 파이썬 판 db.py `SCHEMA` 에서 옮긴 글 — 이제 이 저장소가 원본)과 `_ADDED_COLUMNS`.
//! 파이썬 판 `with db.tx()` 하나가 여기 트랜잭션 하나다.

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{Local, Timelike};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    py,
    pyjson::{self, Val},
};

const SCHEMA: &str = include_str!("schema.sql");

/// db.py `_ADDED_COLUMNS` — 차례 그대로(표 칸 차례가 같아야 `SELECT *` 가 같다)
const ADDED_COLUMNS: [(&str, &[(&str, &str)]); 5] = [
    ("bangjae_rain", &[("daw_name", "TEXT"), ("daw_mm", "REAL")]),
    (
        "obs_minute",
        &[
            ("rn_15m", "REAL"),
            ("wss", "REAL"),
            ("ws10", "REAL"),
            ("wd10", "REAL"),
        ],
    ),
    (
        "obs_hourly",
        &[("ws", "REAL"), ("wd", "REAL"), ("hm", "REAL")],
    ),
    ("decision", &[("who", "TEXT"), ("gone", "TEXT")]),
    (
        "app_user",
        &[
            ("pending", "INTEGER NOT NULL DEFAULT 0"),
            ("must_change", "INTEGER NOT NULL DEFAULT 0"),
        ],
    ),
];

const WAL_LIMIT: i64 = 64 * 1024 * 1024;

/// db.init() — `journal_size_limit` · `SCHEMA`(WAL · `CREATE … IF NOT EXISTS`) · 빠진 칸만 `ALTER TABLE … ADD COLUMN`.
/// 몇 번 불러도 같다(있는 표 · 칸 · 줄은 건드리지 않는다 — 지우거나 바꾸는 문장이 없다). 서버(`gn-server` schema.rs)도 이것을 쓴다.
pub fn init(con: &Connection) -> rusqlite::Result<()> {
    con.execute_batch(&format!("PRAGMA journal_size_limit={WAL_LIMIT}"))?;
    con.execute_batch(SCHEMA)?;
    for (table, cols) in ADDED_COLUMNS {
        let have: Vec<String> = con
            .prepare(&format!("PRAGMA table_info({table})"))?
            .query_map([], |r| r.get(1))?
            .collect::<Result<_, _>>()?;
        for (name, typ) in cols {
            if !have.iter().any(|h| h == name) {
                con.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {typ}"))?;
            }
        }
    }
    Ok(())
}

pub struct Store {
    pub con: Connection,
    pub cache: PathBuf,
}

impl Store {
    /// db.init() 까지 — 표가 없으면 만든다.
    pub fn open(state: &Path) -> rusqlite::Result<Self> {
        let con = Connection::open(state.join("gnweather.db"))?;
        con.busy_timeout(Duration::from_secs(10))?;
        init(&con)?;
        let cache = state.join("cache");
        std::fs::create_dir_all(&cache).map_err(|e| {
            rusqlite::Error::ToSqlConversionFailure(Box::new(e)) // 폴더를 못 만들면 수집도 못 한다
        })?;
        Ok(Self { con, cache })
    }

    /// db.log_collect — 성공만 ok_at 을 옮긴다. detail 은 300글자까지.
    pub fn log_collect(
        &self,
        kind: &str,
        ok: bool,
        at: &str,
        detail: &str,
    ) -> rusqlite::Result<()> {
        self.con.execute(
            "INSERT INTO collect_log(kind, ok_at, tried_at, ok, detail)
               VALUES(?, ?, ?, ?, ?)
               ON CONFLICT(kind) DO UPDATE SET
                 tried_at=excluded.tried_at, ok=excluded.ok, detail=excluded.detail,
                 ok_at=CASE WHEN excluded.ok=1 THEN excluded.ok_at ELSE collect_log.ok_at END",
            params![
                kind,
                ok.then_some(at),
                at,
                i64::from(ok),
                py::head(detail, 300)
            ],
        )?;
        Ok(())
    }

    /// db.get_setting 의 원재료 — 없으면 None, JSON 이 아니면 Some(None)(파이썬 판은 기본값).
    pub fn setting(&self, key: &str) -> rusqlite::Result<Option<Option<Val>>> {
        let raw: Option<String> = self
            .con
            .query_row("SELECT value FROM setting WHERE key=?", [key], |r| r.get(0))
            .optional()?;
        Ok(raw.map(|t| pyjson::loads(&t).ok()))
    }

    /// db.put_setting — `json.dumps(value, ensure_ascii=False)`
    pub fn put_setting(&self, key: &str, value: &Val) -> rusqlite::Result<()> {
        self.con.execute(
            "INSERT OR REPLACE INTO setting(key, value) VALUES(?,?)",
            params![key, value.dumps()],
        )?;
        Ok(())
    }

    /// db.put_alert_raw_at — 지난 시각 채워 넣기
    pub fn put_alert_raw_at(&self, at: &str, body: &str) -> rusqlite::Result<()> {
        self.con.execute(
            "INSERT OR REPLACE INTO alert_raw_bf(at, body) VALUES(?,?)",
            params![at, body],
        )?;
        Ok(())
    }

    /// db.put_snapshot
    pub fn put_snapshot(
        &self,
        kind: &str,
        base: &str,
        at: &str,
        payload: &Val,
    ) -> rusqlite::Result<()> {
        self.con.execute(
            "INSERT OR REPLACE INTO snapshot(kind, base_time, fetched_at, payload) VALUES(?,?,?,?)",
            params![kind, base, at, payload.dumps()],
        )?;
        Ok(())
    }

    /// db.put_alert_raw — 마지막 것과 같으면 두지 않는다.
    pub fn put_alert_raw(&self, at: &str, body: &str) -> rusqlite::Result<bool> {
        let tx = self.con.unchecked_transaction()?;
        let last: Option<String> = tx
            .query_row(
                "SELECT body FROM alert_raw ORDER BY at DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if last.as_deref() == Some(body) {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR REPLACE INTO alert_raw(at, body) VALUES(?,?)",
            params![at, body],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// db.put_kma_raw — zlib(6). `at` 은 파이썬 판처럼 **이 컴퓨터 시계**, 그 분이 :07 이면 30시간 넘은 것을 지운다.
    pub fn put_kma_raw(&self, key: &str, ctype: &str, body: &[u8]) -> anyhow::Result<()> {
        let now = Local::now().naive_local();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
        z.write_all(body)?;
        let packed = z.finish()?;
        let tx = self.con.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO kma_raw(key, at, ctype, body) VALUES(?,?,?,?)",
            params![key, now.format("%Y-%m-%d %H:%M").to_string(), ctype, packed],
        )?;
        if now.minute() == 7 {
            let cut = now - chrono::Duration::hours(30);
            tx.execute(
                "DELETE FROM kma_raw WHERE at < ?",
                [cut.format("%Y-%m-%d %H:%M").to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// schema.sql 이 SQLite 에서 그대로 돌고(두 번 불러도), 덧붙인 칸(ADDED_COLUMNS)이 다 붙는다 — 이 저장소가 원본이다.
    #[test]
    fn schema_runs_in_sqlite() {
        let con = Connection::open_in_memory().expect("메모리 DB");
        init(&con).expect("init");
        init(&con).expect("두 번째 init");
        for (table, cols) in ADDED_COLUMNS {
            let have: Vec<String> = con
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap()
                .query_map([], |r| r.get(1))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            for (name, _) in cols {
                assert!(have.iter().any(|h| h == name), "{table}.{name}");
            }
        }
    }

    #[test]
    fn log_collect_keeps_last_ok() {
        let dir = std::env::temp_dir().join(format!("gn-collect-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("폴더");
        let st = Store::open(&dir).expect("DB");
        st.log_collect("rain", true, "2026-12-03 10:00", "좋음")
            .expect("쓰기");
        st.log_collect("rain", false, "2026-12-03 10:10", &"가".repeat(400))
            .expect("쓰기");
        let (ok_at, tried, ok, detail): (String, String, i64, String) = st
            .con
            .query_row(
                "SELECT ok_at, tried_at, ok, detail FROM collect_log",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .expect("읽기");
        assert_eq!(
            (ok_at.as_str(), tried.as_str(), ok),
            ("2026-12-03 10:00", "2026-12-03 10:10", 0)
        );
        assert_eq!(detail.chars().count(), 300);
        drop(st);
        std::fs::remove_dir_all(&dir).ok();
    }
}
