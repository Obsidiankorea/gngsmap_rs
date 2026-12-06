//! DB 만들기 · 고치기 — 파이썬 판 `db.init()`(서버가 켜질 때 한 번). 파이썬 판 없이 돌 때 Rust 가 표를 만든다.
//!
//! - 언제: `GN_NO_PYTHON=1`(파이썬 판이 꺼져 표를 만들 곳이 없다) 또는 `GN_DB_INIT=1`(정확히 이 글). 그 밖에는 **아무것도 하지 않는다**
//!   (파이썬 판과 나란히 돌 때는 지금처럼 파이썬 판이 만든다 — state 가 `:ro` 일 수도 있다).
//! - 무엇을: state · cache 폴더를 만들고(있으면 그대로), DB 파일이 없으면 만들고, 수집기와 같은 `gn_collect::store::init`
//!   (`journal_size_limit` · `schema.sql` = db.py `SCHEMA` 글 · `_ADDED_COLUMNS` 의 빠진 칸만 `ALTER TABLE … ADD COLUMN`).
//! - 지우지 않는다: `CREATE … IF NOT EXISTS` 와 빠진 칸 붙이기뿐이라 파이썬 판이 만든 DB 에 몇 번 돌아도 같다.
//!   돈 뒤에 표 · 칸이 하나라도 줄었으면(있을 수 없다) 오류로 멈춘다.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, bail};
use rusqlite::Connection;

use crate::db::Db;

/// 켤까 — `GN_NO_PYTHON=1` 이거나 `GN_DB_INIT=1`
pub fn wanted(get: &impl Fn(&str) -> Option<String>) -> bool {
    get("GN_NO_PYTHON").as_deref() == Some("1") || get("GN_DB_INIT").as_deref() == Some("1")
}

/// 표 이름 → 칸 이름들
type Shape = BTreeMap<String, Vec<String>>;

fn shape(con: &Connection) -> rusqlite::Result<Shape> {
    let names: Vec<String> = con
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = Shape::new();
    for t in names {
        let cols: Vec<String> = con
            .prepare(&format!(
                "PRAGMA table_info(\"{}\")",
                t.replace('"', "\"\"")
            ))?
            .query_map([], |r| r.get(1))?
            .collect::<Result<_, _>>()?;
        out.insert(t, cols);
    }
    Ok(out)
}

/// 만든 표 · 붙인 칸(사람이 읽는 것)
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Done {
    pub created_file: bool,
    pub tables: Vec<String>,
    pub columns: Vec<String>,
}

/// db.init() — 폴더 · 파일 · 표 · 빠진 칸. 몇 번 불러도 같다.
pub fn init(db: &Db) -> anyhow::Result<Done> {
    std::fs::create_dir_all(&db.state)
        .with_context(|| format!("state 폴더를 만들지 못했다: {}", db.state.display()))?;
    std::fs::create_dir_all(&db.cache)
        .with_context(|| format!("cache 폴더를 만들지 못했다: {}", db.cache.display()))?;
    let path = db.state.join("gnweather.db");
    let created_file = !path.exists();
    let con = Connection::open(&path)
        .with_context(|| format!("DB 를 열거나 만들지 못했다: {}", path.display()))?;
    con.busy_timeout(Duration::from_secs(10))?;
    let before = shape(&con)?;
    gn_collect::store::init(&con).context("표를 만들거나 칸을 붙이지 못했다")?;
    let after = shape(&con)?;
    let mut done = Done {
        created_file,
        ..Done::default()
    };
    for (t, cols) in &before {
        let Some(now) = after.get(t) else {
            bail!("DB 고치기 뒤에 표 {t} 가 없다");
        };
        if cols.iter().any(|c| !now.contains(c)) {
            bail!("DB 고치기 뒤에 표 {t} 의 칸이 줄었다");
        }
    }
    for (t, cols) in &after {
        match before.get(t) {
            None => done.tables.push(t.clone()),
            Some(old) => done.columns.extend(
                cols.iter()
                    .filter(|c| !old.contains(c))
                    .map(|c| format!("{t}.{c}")),
            ),
        }
    }
    Ok(done)
}

/// 서버가 켜질 때 — 스위치가 없으면 아무것도 하지 않는다. 켰는데 못 하면 뜨지 않는다.
pub fn prepare(db: Option<&Db>) -> anyhow::Result<()> {
    let get = |k: &str| std::env::var(k).ok();
    if !wanted(&get) {
        return Ok(());
    }
    let Some(db) = db else {
        tracing::info!("DB 만들기 — GN_STATE 가 없어 하지 않는다");
        return Ok(());
    };
    let d = init(db)?;
    if d.created_file || !d.tables.is_empty() || !d.columns.is_empty() {
        tracing::warn!(
            new_file = d.created_file,
            tables = d.tables.len(),
            columns = %d.columns.join(","),
            "DB 만들기 · 고치기(db.init) — 없던 표 · 칸을 붙였다"
        );
    } else {
        tracing::info!("DB 만들기 · 고치기(db.init) — 바꿀 것 없음");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("gn-schema-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn switch() {
        let on = |pairs: &'static [(&str, &str)]| {
            wanted(&|k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            })
        };
        assert!(!on(&[]));
        assert!(on(&[("GN_NO_PYTHON", "1")]));
        assert!(on(&[("GN_DB_INIT", "1")]));
        assert!(!on(&[("GN_DB_INIT", "yes")]));
    }

    #[test]
    fn creates_then_idempotent() {
        let d = tmp("new");
        let db = Db::new(d.join("state"));
        let first = init(&db).unwrap();
        assert!(first.created_file);
        assert!(first.tables.contains(&"app_user".to_string()));
        // 처음 관리자에 쓰는 칸(_ADDED_COLUMNS)이 있다 — schema.sql 만으로는 없다
        let con = db.open_rw().unwrap();
        let cols: Vec<String> = con
            .prepare("PRAGMA table_info(app_user)")
            .unwrap()
            .query_map([], |r| r.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(cols.contains(&"pending".into()) && cols.contains(&"must_change".into()));
        let mode: String = con
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        drop(con);
        let again = init(&db).unwrap();
        assert_eq!(again, Done::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn upgrades_old_db_without_touching_rows() {
        let d = tmp("old");
        let db = Db::new(d.clone());
        std::fs::create_dir_all(&d).unwrap();
        {
            // 옛 파이썬 판이 만든 모양 — pending · must_change 가 없고 줄이 있다, 모르는 표도 있다
            let con = Connection::open(d.join("gnweather.db")).unwrap();
            con.execute_batch(
                "CREATE TABLE app_user (id INTEGER PRIMARY KEY, login TEXT UNIQUE NOT NULL, name TEXT NOT NULL DEFAULT '',
                   role TEXT NOT NULL CHECK (role IN ('admin','do','sigun')), sigun TEXT,
                   pw TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1, created TEXT, last_login TEXT);
                 INSERT INTO app_user(login, role, pw) VALUES('kim', 'admin', 'x');
                 CREATE TABLE extra (a TEXT); INSERT INTO extra VALUES('keep');",
            )
            .unwrap();
        }
        let done = init(&db).unwrap();
        assert!(!done.created_file);
        assert_eq!(done.columns, ["app_user.pending", "app_user.must_change"]);
        assert!(done.tables.contains(&"setting".to_string()));
        let con = db.open().unwrap();
        let (login, pending): (String, i64) = con
            .query_row("SELECT login, pending FROM app_user", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((login.as_str(), pending), ("kim", 0));
        let extra: String = con
            .query_row("SELECT a FROM extra", [], |r| r.get(0))
            .unwrap();
        assert_eq!(extra, "keep");
        let _ = std::fs::remove_dir_all(&d);
    }
}
