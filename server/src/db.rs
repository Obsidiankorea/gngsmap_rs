//! 파이썬 판 DB(gnweather.db) 읽기 — **읽기 전용**. 쓰기 · 수집은 아직 파이썬 판이 한다(PORTING.md).
//! 쓰기로 여는 것은 `open_rw` 하나뿐이고, 쓰기 스위치(GN_WRITE=1, `write.rs`)가 켜졌을 때만 불린다.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use rusqlite::{Connection, OpenFlags};

#[derive(Clone)]
pub struct Db {
    path: PathBuf,
    /// 격자 · 그림 캐시(파이썬 판 config.CACHE)
    pub cache: PathBuf,
    /// 파이썬 판 config.STATE(보고서 대기 파일 등)
    pub state: PathBuf,
    /// 쓰기로 연 횟수 — 스위치가 꺼져 있으면 0 이어야 한다(write::tests)
    rw_opens: Arc<AtomicUsize>,
}

impl Db {
    pub fn new(state_dir: PathBuf) -> Self {
        Self {
            path: state_dir.join("gnweather.db"),
            cache: state_dir.join("cache"),
            state: state_dir,
            rw_opens: Arc::default(),
        }
    }

    /// 쓰기 연결 — 파일이 없으면 만들지 않는다(파이썬 판 db.init, 파이썬 판 없이는 `schema.rs` 가 켤 때 만든다). 연 횟수를 센다(`rw_opens`).
    pub fn open_rw(&self) -> rusqlite::Result<Connection> {
        self.rw_opens.fetch_add(1, Ordering::SeqCst);
        let con = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        con.busy_timeout(Duration::from_secs(10))?;
        // 파이썬 판 db.connect 와 같게 — 크게 불어난 -wal 을 체크포인트 뒤 이 크기로 줄인다(연결마다의 설정)
        con.execute_batch("PRAGMA journal_size_limit=67108864")?;
        Ok(con)
    }

    #[cfg(test)]
    pub fn rw_opens(&self) -> usize {
        self.rw_opens.load(Ordering::SeqCst)
    }

    pub fn open(&self) -> rusqlite::Result<Connection> {
        let con = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        con.busy_timeout(Duration::from_secs(10))?;
        Ok(con)
    }
}
