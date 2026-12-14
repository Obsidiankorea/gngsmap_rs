//! 예보 · 특보 받아 두기 — `/api/kma/pass` 앞 칸(사용자 2026-12-14 "나올 때마다 받아서 저장해 두고 보고서는 거기서").
//!
//! - **예보**(단기 `fct_afs_*` · 기상개황 `VilageFcstMsgService` · 중기 `MidFcstInfoService` · 단기 `VilageFcstInfoService`):
//!   다음 발표(02·05·06·08·11·14·17·18·20·23시) + 12분까지 같은 답 — 발표가 바뀌기 전에는 내용이 같다.
//!   발표 직후 20분은 늦게 올라올 수 있어 3분만. 36시간 안에 물은 주소는 발표가 지나면 **스스로 다시 받아** 둔다.
//!   `GN_STATE/kma_keep.sqlite` 에 써서 다시 떠도 남는다.
//! - **특보**(`wrn_*`): 3분 — 1시간 안에 물은 주소는 3분마다 스스로 다시 받아, 보고서는 늘 받아 둔 것(바뀌면 3분 안에 들어온다).
//! - 그 밖: 지금처럼 1분(pass.rs TTL).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, FixedOffset, TimeZone, Timelike};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Class {
    Forecast,
    Alert,
    Other,
}

pub fn class(path: &str) -> Class {
    if path.contains("/fct_afs_")
        || path.contains("VilageFcstMsgService")
        || path.contains("MidFcstInfoService")
        || path.contains("VilageFcstInfoService")
    {
        Class::Forecast
    } else if path.contains("/wrn_") {
        Class::Alert
    } else {
        Class::Other
    }
}

/// 예보 발표 시각(시) — 단기 8번 · 중기 06 · 18 · 기상개황 05 · 11 · 17 을 합친 것
const ISSUE_H: [u32; 10] = [2, 5, 6, 8, 11, 14, 17, 18, 20, 23];
/// 발표 뒤 올라오기까지
const LAG_MIN: i64 = 12;
/// 발표 직후 이만큼은 짧게(늦게 올라올 수 있다)
const FRESH_MIN: i64 = 20;
pub const ALERT_HOLD: Duration = Duration::from_secs(180);
/// 스스로 다시 받는 것 — 예보는 36시간, 특보는 1시간 안에 물은 주소만
pub const WARM_FORECAST: Duration = Duration::from_secs(36 * 3600);
pub const WARM_ALERT: Duration = Duration::from_secs(3600);

fn kst() -> FixedOffset {
    FixedOffset::east_opt(9 * 3600).expect("+9")
}

pub fn secs(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn at(s: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(s.max(0) as u64)
}

/// 예보를 언제까지 같은 답으로 둘까 — 다음 발표 + 12분(발표 직후 20분 안이면 3분)
pub fn forecast_until(now: SystemTime) -> SystemTime {
    let n: DateTime<FixedOffset> = kst().timestamp_opt(secs(now), 0).single().expect("시각");
    let day0 = n
        .with_hour(0)
        .and_then(|d| d.with_minute(0))
        .and_then(|d| d.with_second(0))
        .expect("자정");
    let mut slots: Vec<i64> = vec![];
    for d in [-1i64, 0, 1] {
        for h in ISSUE_H {
            slots.push(day0.timestamp() + d * 86400 + h as i64 * 3600 + LAG_MIN * 60);
        }
    }
    let now_s = n.timestamp();
    let last = slots
        .iter()
        .copied()
        .filter(|s| *s <= now_s)
        .max()
        .unwrap_or(now_s);
    if now_s - last < (FRESH_MIN - LAG_MIN) * 60 {
        return now + Duration::from_secs(180);
    }
    let next = slots
        .iter()
        .copied()
        .find(|s| *s > now_s)
        .unwrap_or(now_s + 3600);
    at(next)
}

/// 다시 받을 것 (열쇠, 경로, 인자)
pub type Due = (String, String, Vec<(String, String)>);

pub struct Item {
    pub path: String,
    pub q: Vec<(String, String)>,
    pub ctype: String,
    pub body: Vec<u8>,
    pub until: SystemTime,
    pub asked: SystemTime,
    pub class: Class,
}

pub struct Keep {
    file: Option<PathBuf>,
    pub map: Mutex<HashMap<String, Item>>,
}

impl Keep {
    /// `state` 가 있으면 그 폴더 kma_keep.sqlite 에서 읽어 둔다(예보만 쓴다)
    pub fn new(state: Option<&Path>) -> Self {
        let file = state.map(|s| s.join("kma_keep.sqlite"));
        let k = Keep {
            file,
            map: Mutex::new(HashMap::new()),
        };
        if let Err(e) = k.load() {
            tracing::warn!("예보 받아 둔 것을 못 읽음 — {e}");
        }
        k
    }

    fn con(&self) -> rusqlite::Result<Option<rusqlite::Connection>> {
        let Some(f) = &self.file else { return Ok(None) };
        let c = rusqlite::Connection::open(f)?;
        c.busy_timeout(Duration::from_secs(5))?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS keep(key TEXT PRIMARY KEY, path TEXT, q TEXT, ctype TEXT, body BLOB, until INTEGER, asked INTEGER)",
        )?;
        Ok(Some(c))
    }

    fn load(&self) -> rusqlite::Result<()> {
        let Some(c) = self.con()? else { return Ok(()) };
        let old = secs(SystemTime::now()) - WARM_FORECAST.as_secs() as i64;
        c.execute("DELETE FROM keep WHERE asked < ?1", [old])?;
        let mut st = c.prepare("SELECT key, path, q, ctype, body, until, asked FROM keep")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Vec<u8>>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })?;
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        for (key, path, q, ctype, body, until, asked) in rows.flatten() {
            let q: Vec<(String, String)> = serde_json::from_str(&q).unwrap_or_default();
            m.insert(
                key,
                Item {
                    path,
                    q,
                    ctype,
                    body,
                    until: at(until),
                    asked: at(asked),
                    class: Class::Forecast,
                },
            );
        }
        tracing::info!("예보 받아 둔 것 {}개를 읽음(kma_keep.sqlite)", m.len());
        Ok(())
    }

    /// 아직 쓸 수 있는 답 — 물었다고 적어 둔다(스스로 다시 받기의 기준)
    pub fn get(&self, key: &str) -> Option<(String, Vec<u8>)> {
        let mut m = self.map.lock().ok()?;
        let it = m.get_mut(key)?;
        it.asked = SystemTime::now();
        (SystemTime::now() < it.until).then(|| (it.ctype.clone(), it.body.clone()))
    }

    pub fn put(
        &self,
        key: String,
        path: &str,
        q: &[(String, String)],
        ctype: String,
        body: Vec<u8>,
        asked: bool,
    ) {
        let class = class(path);
        if class == Class::Other {
            return;
        }
        let now = SystemTime::now();
        let until = match class {
            Class::Forecast => forecast_until(now),
            _ => now + ALERT_HOLD,
        };
        let Ok(mut m) = self.map.lock() else { return };
        let asked_at = match m.get(&key) {
            Some(o) if !asked => o.asked,
            _ => now,
        };
        if m.len() > 600 {
            let mut old: Vec<(SystemTime, String)> =
                m.iter().map(|(k, v)| (v.asked, k.clone())).collect();
            old.sort();
            for (_, k) in old.into_iter().take(200) {
                m.remove(&k);
            }
        }
        if class == Class::Forecast
            && let Ok(Some(c)) = self.con()
        {
            let _ = c.execute(
                "INSERT OR REPLACE INTO keep(key, path, q, ctype, body, until, asked) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                rusqlite::params![
                    key,
                    path,
                    serde_json::to_string(q).unwrap_or_default(),
                    ctype,
                    body,
                    secs(until),
                    secs(asked_at)
                ],
            );
        }
        m.insert(
            key,
            Item {
                path: path.to_owned(),
                q: q.to_vec(),
                ctype,
                body,
                until,
                asked: asked_at,
                class,
            },
        );
    }

    /// 못 받았으면 5분 뒤에 다시(기상청을 두드리지 않게)
    pub fn later(&self, key: &str) {
        if let Ok(mut m) = self.map.lock()
            && let Some(it) = m.get_mut(key)
        {
            it.until = SystemTime::now() + Duration::from_secs(300);
        }
    }

    /// 스스로 다시 받을 것 [(열쇠, 경로, 인자)] — 지난 것 중 요즘 물은 것만
    pub fn due(&self) -> Vec<Due> {
        let now = SystemTime::now();
        let Ok(m) = self.map.lock() else {
            return vec![];
        };
        m.iter()
            .filter(|(_, it)| it.until <= now)
            .filter(|(_, it)| {
                let warm = if it.class == Class::Forecast {
                    WARM_FORECAST
                } else {
                    WARM_ALERT
                };
                now.duration_since(it.asked).unwrap_or_default() < warm
            })
            .map(|(k, it)| (k.clone(), it.path.clone(), it.q.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kst_at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> SystemTime {
        at(kst()
            .with_ymd_and_hms(y, mo, d, h, mi, 0)
            .unwrap()
            .timestamp())
    }

    #[test]
    fn 종류() {
        assert_eq!(class("/api/typ01/url/fct_afs_dl2.php"), Class::Forecast);
        assert_eq!(
            class("/api/typ02/openApi/VilageFcstMsgService/getWthrSituation"),
            Class::Forecast
        );
        assert_eq!(class("/api/typ01/url/wrn_now_data.php"), Class::Alert);
        assert_eq!(class("/api/typ01/url/awsh.php"), Class::Other);
    }

    #[test]
    fn 다음_발표까지() {
        // 09:00 → 11:12 까지
        assert_eq!(
            forecast_until(kst_at(2026, 12, 14, 9, 0)),
            kst_at(2026, 12, 14, 11, 12)
        );
        // 05:15(05시 발표 직후, 아직 안 올라왔을 수 있다) → 3분
        let t = kst_at(2026, 12, 14, 5, 15);
        assert_eq!(forecast_until(t), t + Duration::from_secs(180));
        // 05:25 → 06:12(중기)
        assert_eq!(
            forecast_until(kst_at(2026, 12, 14, 5, 25)),
            kst_at(2026, 12, 14, 6, 12)
        );
        // 23:40 → 다음 날 02:12
        assert_eq!(
            forecast_until(kst_at(2026, 12, 14, 23, 40)),
            kst_at(2026, 12, 15, 2, 12)
        );
    }

    #[test]
    fn 받아_두고_다시_떠도() {
        let dir = std::env::temp_dir().join(format!("keep{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let k = Keep::new(Some(&dir));
        let q = vec![("tmfc1".to_string(), "2026121300".to_string())];
        k.put(
            "a".into(),
            "/api/typ01/url/fct_afs_dl2.php",
            &q,
            "text/plain".into(),
            b"x".to_vec(),
            true,
        );
        k.put(
            "b".into(),
            "/api/typ01/url/wrn_now_data.php",
            &[],
            "text/plain".into(),
            b"y".to_vec(),
            true,
        );
        k.put(
            "c".into(),
            "/api/typ01/url/awsh.php",
            &[],
            "text/plain".into(),
            b"z".to_vec(),
            true,
        );
        assert_eq!(k.get("a").unwrap().1, b"x");
        assert!(k.get("b").is_some() && k.get("c").is_none());
        let k2 = Keep::new(Some(&dir));
        assert_eq!(k2.get("a").unwrap().1, b"x", "예보는 다시 떠도 남는다");
        assert!(k2.get("b").is_none(), "특보는 파일에 쓰지 않는다");
        k2.later("a");
        assert!(k2.due().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
