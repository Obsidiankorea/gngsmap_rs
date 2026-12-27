//! 시험 도구 — 이 컴퓨터 안의 가짜 기상청과 빈 저장소. 바깥은 부르지 않는다.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
};

use chrono::NaiveDateTime;

use crate::{Ctx, guard::Config, kma::Kma, store::Store};

pub fn t(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y%m%d%H%M").expect("시각")
}

/// 수집기 하나를 돌릴 자리 — 다 쓰면 폴더를 지운다
pub struct Bench {
    pub st: Store,
    pub kma: Kma,
    /// 가짜 기상청이 받은 주소(`경로?인자`, 받은 차례)
    pub seen: Arc<Mutex<Vec<String>>>,
    dir: PathBuf,
}

impl Bench {
    /// `reply` — 주소마다 답할 본문. None 이면 500
    pub async fn new(reply: impl Fn(&str) -> Option<String> + Send + 'static) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "gn-bench-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("폴더");
        let l = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", l.local_addr().expect("주소"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let url = req.split(' ').nth(1).unwrap_or("").to_owned();
                let (status, body) = match reply(&url) {
                    Some(b) => ("200 OK", b),
                    None => ("500 Internal Server Error", String::new()),
                };
                log.lock().expect("기록").push(url);
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(body.as_bytes()).await;
            }
        });
        let kma = Kma::new(&Config {
            state: dir.clone(),
            kma_base: base,
            kma_key: "FAKE".into(),
            timeout: 5.0,
            live: false,
            verify_tls: false,
        })
        .expect("클라이언트");
        Self {
            st: Store::open(&dir).expect("DB"),
            kma,
            seen,
            dir,
        }
    }

    pub fn at(&self, now: &str) -> Ctx<'_> {
        Ctx {
            kma: &self.kma,
            st: &self.st,
            now: t(now),
        }
    }

    /// 지금까지 받은 주소 가운데 `part` 가 든 것을 꺼내고 비운다
    pub fn asked(&self, part: &str) -> Vec<String> {
        let mut all = std::mem::take(&mut *self.seen.lock().expect("기록"));
        all.retain(|u| u.contains(part));
        all
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
