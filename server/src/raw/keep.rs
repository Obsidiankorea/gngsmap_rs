//! 예보 · 특보 받아 두기 — `/api/kma/pass` 앞 칸(사용자 2026-12-14 "나올 때마다 받아서 저장해 두고 보고서는 거기서").
//!
//! - **예보**(단기 `fct_afs_*` · 기상개황 `VilageFcstMsgService` · 중기 `MidFcstInfoService` · 단기 `VilageFcstInfoService`):
//!   다음 발표(02·05·06·08·11·14·17·18·20·23시) + 12분까지 같은 답 — 발표가 바뀌기 전에는 내용이 같다.
//!   발표 직후 20분은 늦게 올라올 수 있어 3분만. 7일 안에 물은 주소는 발표가 지나면 **스스로 다시 받아** 둔다.
//!   **지난 발표만 물은 주소**(`tmfc2` 가 6시간 넘게 지난 것)는 답이 다시 바뀌지 않는다 — 하루 그대로 두고 스스로 다시 받지 않는다.
//!   중기예보에 이 규칙이 빠져 있어, 날마다 만든 보고서의 지난 주소가 7일치 쌓여 하루 4천 번쯤 헛되이 물었다(2026-12-27).
//!   기상개황 통보문 · 육상 단기(`LATE_PATHS`)는 05 · 11 · 17시 **정각부터** 새 발표가 보일 때까지 1분마다 —
//!   12분을 채우면 17:05 에 나온 발표를 PC 앱 [17시 대기] · [05시 대기]가 17:12 에야 봤다(사용자 2026-12-22).
//!   `GN_STATE/kma_keep.sqlite` 에 써서 다시 떠도 남는다.
//! - **특보**(`wrn_*`): 3분 — 36시간 안에 물은 주소는 3분마다 스스로 다시 받아, 보고서는 늘 받아 둔 것(바뀌면 3분 안에 들어온다).
//!   **지난 시각을 물은 특보**(`tm` · `tmfc2` 가 15분 넘게 지난 때 — 일일상황보고 06시 특보 등)는 답이 다시 바뀌지 않으니
//!   30일 동안 같은 답으로 두고 파일에도 쓴다 — 쌓아 두고 다시 꺼내 쓴다(사용자 2026-12-14 "특보정보는 캐쉬로 축적").
//!   새로 모으지는 않는다 — 보고서가 물은 것만(REPORT-DATA.md 계약).
//! - 그 밖: 지금처럼 1분(pass.rs TTL).
//!
//! **기한이 지났는데 다시 받지 못한 답**(2026-12-27): 전에는 기한만 늘려 새것처럼 주었다 — 기상청이 멈춘 동안 몇 시간 전 특보가 아무 표시 없이
//! 나갔다. 이제 받은 때를 함께 준다([`Got::Old`] → 머리 `X-GN-Got-At`). 특보는 요청에 `X-GN-Strict: 1` 이 있으면 주지 않는다([`Got::Fail`]) —
//! 이 머리를 모르는 옛 앱은 실패를 빈칸으로 적으므로 지금처럼 준다. 지난 시각을 물은 특보는 답이 바뀌지 않으니 어느 쪽이든 준다.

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
/// 지난 시각 특보 — 답이 바뀌지 않는다
pub const PAST_HOLD: Duration = Duration::from_secs(30 * 86400);
/// 이만큼 지난 시각이면 '지난 특보'(그 사이 늦게 올라온 특보가 있을 수 있어 조금 둔다)
const PAST_AFTER: Duration = Duration::from_secs(15 * 60);
/// 스스로 다시 받는 것 — 예보는 7일, 특보는 36시간 안에 물은 주소(사용자 2026-12-15 "특보 · 정시 예보는 미리 받아 둬서 바로").
/// 일일상황보고(아침) · 기상상황보고(저녁)는 하루에 한두 번 묻는다 — 예전 1시간 · 36시간이면 다음 보고 때 식어 있어 기상청을 새로 기다렸다
pub const WARM_FORECAST: Duration = Duration::from_secs(7 * 86400);
pub const WARM_ALERT: Duration = Duration::from_secs(36 * 3600);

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

/// 기상개황 통보문 · 육상 단기예보 — 05 · 11 · 17시 발표. 기상청이 늦게 올리는 날이 있다
const LATE_PATHS: [&str; 2] = ["VilageFcstMsgService/getWthrSituation", "/fct_afs_dl2.php"];
const LATE_H: [u32; 3] = [5, 11, 17];
/// 발표 뒤 이만큼까지는 옛 답이면 짧게 다시 받는다
const LATE_MAX_MIN: i64 = 90;

/// 새 발표를 기다리는 동안 다시 받는 사이
const LATE_HOLD: Duration = Duration::from_secs(60);

/// 지난 발표만 물은 주소인가(`tmfc2` 가 방금 지난 발표보다 앞) — 답이 다시 바뀌지 않으니 새 발표를 기다리지 않는다
fn past_issue(q: &[(String, String)], slot: &str) -> bool {
    q.iter()
        .find(|(k, _)| k == "tmfc2")
        .map(|(_, v)| v.as_str())
        .is_some_and(|v| v.len() >= 10 && v.get(..10) < slot.get(..10))
}

/// `h` 시간 앞 시각 'YYYYMMDDHHMM'
fn before_text(now: SystemTime, h: i64) -> String {
    kst()
        .timestamp_opt(secs(now) - h * 3600, 0)
        .single()
        .map(|t| t.format("%Y%m%d%H%M").to_string())
        .unwrap_or_default()
}

/// 통보문 · 육상 단기의 다음 발표 정각(05 · 11 · 17시) — 그 밖의 예보는 None
fn next_late(path: &str, now: SystemTime) -> Option<SystemTime> {
    if !LATE_PATHS.iter().any(|p| path.contains(p)) {
        return None;
    }
    let n: DateTime<FixedOffset> = kst().timestamp_opt(secs(now), 0).single()?;
    let day0 = n.with_hour(0)?.with_minute(0)?.with_second(0)?.timestamp();
    [0i64, 1]
        .iter()
        .flat_map(|d| {
            LATE_H
                .iter()
                .map(move |h| day0 + d * 86400 + *h as i64 * 3600)
        })
        .find(|s| *s > n.timestamp())
        .map(at)
}

/// 파일에서 읽은 기한 — 통보문 · 육상 단기는 다음 발표 정각을 넘지 않게(예전 판이 17:12 로 적어 둔 것이 그대로 남아
/// 17시 발표가 나왔는데 PC 앱이 계속 '대기'였다). 지난 발표만 물은 것은 그대로
fn capped(path: &str, q: &[(String, String)], until: SystemTime, now: SystemTime) -> SystemTime {
    match next_late(path, now) {
        Some(n) if !past_issue(q, &before_text(now, 6)) => until.min(n),
        _ => until,
    }
}

/// 답 안의 가장 새 발표 시각 'YYYYMMDDHHMM' — 통보문은 `<tmFc>`, 육상 단기는 줄마다 둘째 칸(TM_FC)
fn newest_issue(path: &str, body: &[u8]) -> Option<String> {
    let t = String::from_utf8_lossy(body);
    let pad = |d: &str| (d.len() >= 10).then(|| format!("{d:0<12}"));
    if path.contains("getWthrSituation") {
        t.split("<tmFc>")
            .skip(1)
            .filter_map(|r| {
                let d: String = r
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                pad(&d)
            })
            .max()
    } else {
        t.lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_whitespace().nth(1))
            .filter(|d| d.bytes().all(|b| b.is_ascii_digit()))
            .filter_map(pad)
            .max()
    }
}

/// 방금 지난 발표(05 · 11 · 17시)보다 옛 답인가 — 그러면 다음 발표까지 쥐지 않고 1분 뒤 다시 받는다.
/// 17시 통보문이 17:20 넘어 올라온 날 11시 답이 18:12 까지 남아 PC 앱 '17시 대기'가 끝내 못 보던 것(사용자 2026-12-18)
pub fn late(path: &str, q: &[(String, String)], body: &[u8], now: SystemTime) -> bool {
    if !LATE_PATHS.iter().any(|p| path.contains(p)) {
        return false;
    }
    let n: DateTime<FixedOffset> = kst().timestamp_opt(secs(now), 0).single().expect("시각");
    let Some(day0) = n
        .with_hour(0)
        .and_then(|d| d.with_minute(0))
        .and_then(|d| d.with_second(0))
    else {
        return false;
    };
    let Some(slot) = [-1i64, 0]
        .iter()
        .flat_map(|d| {
            LATE_H
                .iter()
                .map(move |h| day0 + chrono::Duration::seconds(d * 86400 + *h as i64 * 3600))
        })
        .filter(|s| *s <= n)
        .max()
    else {
        return false;
    };
    if (n - slot).num_minutes() > LATE_MAX_MIN {
        return false;
    }
    let slot = slot.format("%Y%m%d%H%M").to_string();
    !past_issue(q, &slot) && newest_issue(path, body).is_some_and(|t| t < slot)
}

/// 특보를 지난 시각으로 물었나 — `tm`(현황) · `tmfc2`(이력 끝)이 `PAST_AFTER` 넘게 지난 YYYYMMDDHH[MM]
pub fn past_alert(path: &str, q: &[(String, String)], now: SystemTime) -> bool {
    if class(path) != Class::Alert {
        return false;
    }
    let Some(v) = q
        .iter()
        .find(|(k, _)| k == "tm" || k == "tmfc2")
        .map(|(_, v)| v.as_str())
    else {
        return false;
    };
    let v = match v.len() {
        10 => format!("{v}00"),
        12 => v.to_owned(),
        _ => return false,
    };
    let Ok(t) = chrono::NaiveDateTime::parse_from_str(&v, "%Y%m%d%H%M") else {
        return false;
    };
    let Some(t) = kst().from_local_datetime(&t).single() else {
        return false;
    };
    secs(now) - t.timestamp() > PAST_AFTER.as_secs() as i64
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
    /// 기상청에서 실제로 받은 때
    pub got: SystemTime,
    /// 기한이 지나 다시 물었는데 못 받았다 — 이것이 있으면 기한 지난 답이다
    pub miss: Option<Miss>,
}

/// 다시 받지 못한 것 — 이때까지는 다시 묻지 않는다, 그 까닭
pub struct Miss {
    pub again: SystemTime,
    pub why: String,
}

/// 받아 둔 답을 물은 결과
#[derive(Debug, PartialEq)]
pub enum Got {
    /// 기한 안
    Fresh(String, Vec<u8>),
    /// 기한 지난 답 — 받은 때(한국 시각 `2026-12-26T18:40`)
    Old(String, Vec<u8>, String),
    /// 줄 수 없다 — 방금 물었는데 못 받은 까닭(다시 묻지 않는다)
    Fail(String),
    /// 받아 둔 것이 없다 — 묻는다
    None,
}

impl Item {
    /// 지금 특보인가 — 지난 시각을 물은 것은 답이 바뀌지 않는다
    fn now_alert(&self, now: SystemTime) -> bool {
        self.class == Class::Alert && !past_alert(&self.path, &self.q, now)
    }

    fn missed(&mut self, now: SystemTime, hold: Duration, why: &str) {
        let hold = if self.now_alert(now) { LATE_HOLD } else { hold };
        self.miss = Some(Miss {
            again: now + hold,
            why: why.to_owned(),
        });
    }
}

/// 한국 시각 `2026-12-26T18:40`
fn kst_text(t: SystemTime) -> String {
    kst()
        .timestamp_opt(secs(t), 0)
        .single()
        .map(|t| t.format("%Y-%m-%dT%H:%M").to_string())
        .unwrap_or_default()
}

pub struct Keep {
    file: Option<PathBuf>,
    pub map: Mutex<HashMap<String, Item>>,
}

impl Keep {
    /// `state` 가 있으면 그 폴더 kma_keep.sqlite 에서 읽어 둔다(예보 · 지난 시각 특보만 쓴다)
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
        // 받은 때(2026-12-27) — 예전 판이 만든 파일에 칸을 더한다. 예전 판은 이 칸을 몰라도 그대로 읽고 쓴다
        if c.prepare("SELECT got FROM keep LIMIT 1").is_err() {
            c.execute_batch("ALTER TABLE keep ADD COLUMN got INTEGER")?;
        }
        Ok(Some(c))
    }

    fn load(&self) -> rusqlite::Result<()> {
        let Some(c) = self.con()? else { return Ok(()) };
        let now = secs(SystemTime::now());
        let old = now - WARM_FORECAST.as_secs() as i64;
        // 오래 안 물었고 기한도 지난 것만 지운다 — 지난 시각 특보는 30일 기한까지 남는다
        c.execute(
            "DELETE FROM keep WHERE asked < ?1 AND until < ?2",
            [old, now],
        )?;
        // 예전 판이 쓴 줄은 받은 때가 없다 — 물은 때로(늘 받은 때보다 앞이거나 같다)
        let mut st = c.prepare(
            "SELECT key, path, q, ctype, body, until, asked, COALESCE(got, asked) FROM keep",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Vec<u8>>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })?;
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        for (key, path, q, ctype, body, until, asked, got) in rows.flatten() {
            let q: Vec<(String, String)> = serde_json::from_str(&q).unwrap_or_default();
            let class = class(&path);
            let until = capped(&path, &q, at(until), SystemTime::now());
            m.insert(
                key,
                Item {
                    path,
                    q,
                    ctype,
                    body,
                    until,
                    asked: at(asked),
                    class,
                    got: at(got),
                    miss: None,
                },
            );
        }
        tracing::info!(
            "예보 · 지난 특보 받아 둔 것 {}개를 읽음(kma_keep.sqlite)",
            m.len()
        );
        Ok(())
    }

    /// 아직 쓸 수 있는 답 — 물었다고 적어 둔다(스스로 다시 받기의 기준). `strict` 면 기한 지난 '지금 특보'는 주지 않는다
    pub fn get(&self, key: &str, strict: bool) -> Got {
        let Ok(mut m) = self.map.lock() else {
            return Got::None;
        };
        let Some(it) = m.get_mut(key) else {
            return Got::None;
        };
        let now = SystemTime::now();
        it.asked = now;
        match &it.miss {
            Some(miss) if strict && it.now_alert(now) => {
                if now < miss.again {
                    Got::Fail(miss.why.clone())
                } else {
                    Got::None
                }
            }
            _ if now >= it.until => Got::None,
            Some(_) => Got::Old(it.ctype.clone(), it.body.clone(), kst_text(it.got)),
            None => Got::Fresh(it.ctype.clone(), it.body.clone()),
        }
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
        let past = past_alert(path, q, now);
        let until = match class {
            Class::Forecast if late(path, q, &body, now) => now + LATE_HOLD,
            // 지난 발표만 물은 것 — 하루 그대로(발표 정각마다 옛것 수십 개를 다시 받느라 새 발표가 밀리지 않게)
            Class::Forecast if past_issue(q, &before_text(now, 6)) => {
                now + Duration::from_secs(86400)
            }
            Class::Forecast => {
                let u = forecast_until(now);
                next_late(path, now).map_or(u, |n| u.min(n))
            }
            _ if past => now + PAST_HOLD,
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
        if (class == Class::Forecast || past)
            && let Ok(Some(c)) = self.con()
        {
            let _ = c.execute(
                "INSERT OR REPLACE INTO keep(key, path, q, ctype, body, until, asked, got) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                rusqlite::params![
                    key,
                    path,
                    serde_json::to_string(q).unwrap_or_default(),
                    ctype,
                    body,
                    secs(until),
                    secs(asked_at),
                    secs(now)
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
                got: now,
                miss: None,
            },
        );
    }

    /// 못 받았으면 5분 뒤에 다시(기상청을 두드리지 않게) — 발표를 기다리는 통보문 · 육상 단기는 1분(그동안 옛 답이 나가므로).
    /// 지금 특보도 1분 — 그동안 특보를 받지 못한 채로 있다. `why` 는 못 받은 까닭(키를 가린 글)
    pub fn later(&self, key: &str, why: &str) {
        if let Ok(mut m) = self.map.lock()
            && let Some(it) = m.get_mut(key)
        {
            let now = SystemTime::now();
            let hold = if next_late(&it.path, now).is_some() {
                LATE_HOLD
            } else {
                Duration::from_secs(300)
            };
            it.until = now + hold;
            it.missed(now, hold, why);
        }
    }

    /// 물은 자리에서 못 받았다 — 받아 둔 '지금 특보'가 있으면 1분 동안은 바로 실패로 답한다. 기한은 늘리지 않는다
    pub fn failed(&self, key: &str, why: &str) {
        let now = SystemTime::now();
        if let Ok(mut m) = self.map.lock()
            && let Some(it) = m.get_mut(key)
            && it.now_alert(now)
        {
            it.missed(now, LATE_HOLD, why);
        }
    }

    /// 스스로 다시 받을 것 [(열쇠, 경로, 인자)] — 기한이 지난 것 중 요즘 물은 것만. 지난 발표만 물은 예보는 뺀다(답이 그대로다 —
    /// 사람이 다시 물으면 그때 한 번 받는다)
    pub fn due(&self) -> Vec<Due> {
        let now = SystemTime::now();
        let slot = before_text(now, 6);
        let Ok(m) = self.map.lock() else {
            return vec![];
        };
        m.iter()
            .filter(|(_, it)| it.miss.as_ref().map_or(it.until, |m| m.again) <= now)
            .filter(|(_, it)| it.class != Class::Forecast || !past_issue(&it.q, &slot))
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
    fn 늦게_올라온_발표는_짧게() {
        let w = "/api/typ02/openApi/VilageFcstMsgService/getWthrSituation";
        let x11 = b"<item><tmFc>202612181100</tmFc><wfSv1>x</wfSv1></item>";
        let x17 = b"<item><tmFc>202612181700</tmFc><wfSv1>x</wfSv1></item>";
        // 17:21 에 아직 11시 답 — 옛것
        assert!(late(w, &[], x11, kst_at(2026, 12, 18, 17, 21)));
        assert!(!late(w, &[], x17, kst_at(2026, 12, 18, 17, 21)));
        // 발표 뒤 90분이 넘으면 그냥 다음 발표까지
        assert!(!late(w, &[], x11, kst_at(2026, 12, 18, 18, 40)));
        // 15시 — 방금 지난 발표는 11시, 11시 답은 새것
        assert!(!late(w, &[], x11, kst_at(2026, 12, 18, 15, 0)));
        // 육상 단기 — 둘째 칸이 발표 시각(셋째 칸 효력 시각은 미래라도 보지 않는다)
        let d = "/api/typ01/url/fct_afs_dl2.php";
        let b11 = b"# REG_ID TM_FC TM_EF\n11H20301 202612181100 202612191200 A01\n";
        assert!(late(d, &[], b11, kst_at(2026, 12, 18, 17, 30)));
        let b17 = b"# REG_ID TM_FC TM_EF\n11H20301 202612181100 202612191200 A01\n11H20301 202612181700 202612200000 A01\n";
        assert!(!late(d, &[], b17, kst_at(2026, 12, 18, 17, 30)));
        // 다른 예보(중기 등)는 건드리지 않는다
        assert!(!late(
            "/api/typ02/openApi/MidFcstInfoService/getMidFcst",
            &[],
            x11,
            kst_at(2026, 12, 18, 17, 21)
        ));
        // 자정 넘어 00:30 — 방금 지난 발표는 전날 17시, 넘은 지 오래라 그냥
        assert!(!late(w, &[], x11, kst_at(2026, 12, 19, 0, 30)));
    }

    #[test]
    fn 통보문_육상단기는_발표_정각부터_새로() {
        let w = "/api/typ02/openApi/VilageFcstMsgService/getWthrSituation";
        let d = "/api/typ01/url/fct_afs_dl2.php";
        // 16:50 에 받은 것은 17:12 가 아니라 17:00 까지
        assert_eq!(
            next_late(w, kst_at(2026, 12, 22, 16, 50)),
            Some(kst_at(2026, 12, 22, 17, 0))
        );
        assert_eq!(
            next_late(d, kst_at(2026, 12, 22, 23, 30)),
            Some(kst_at(2026, 12, 23, 5, 0))
        );
        assert_eq!(
            next_late(
                "/api/typ01/url/fct_afs_wl.php",
                kst_at(2026, 12, 22, 16, 50)
            ),
            None
        );
        // 예전 판이 17:12 까지로 적어 둔 것도 읽을 때 17:00 까지로
        let (n, old) = (kst_at(2026, 12, 22, 16, 52), kst_at(2026, 12, 22, 17, 12));
        assert_eq!(capped(w, &[], old, n), kst_at(2026, 12, 22, 17, 0));
        assert_eq!(capped("/api/typ01/url/fct_afs_wl.php", &[], old, n), old);
        // 지난 발표만 물은 주소는 17시가 지나도 다시 받지 않는다 — 오늘까지 물은 주소는 기다린다
        let b = b"# REG_ID TM_FC TM_EF\n11H20301 202612221100 202612231200 A01\n";
        let q = |v: &str| vec![("tmfc2".to_string(), v.to_string())];
        let now = kst_at(2026, 12, 22, 17, 5);
        assert!(!late(d, &q("2026122211"), b, now));
        assert!(late(d, &q("2026122223"), b, now));
        let k = Keep::new(None);
        k.put(
            "old".into(),
            d,
            &q("2020010105"),
            "text/plain".into(),
            b.to_vec(),
            true,
        );
        let left = k.map.lock().unwrap()["old"]
            .until
            .duration_since(SystemTime::now());
        assert!(left.unwrap() > Duration::from_secs(80_000));
    }

    /// 지난 발표만 물은 주소는 스스로 다시 받지 않는다 — 중기(`wc` · `wl`)도, 파일에서 읽은 것도
    #[test]
    fn 지난_발표는_다시_받지_않는다() {
        let k = Keep::new(None);
        let now = SystemTime::now();
        let ask = |h: i64| vec![("tmfc2".to_string(), before_text(now, h)[..10].to_string())];
        let w = "/api/typ01/url/fct_afs_wc.php";
        for (key, path, q) in [
            ("지난 중기", w, ask(30)),
            ("지난 육상", "/api/typ01/url/fct_afs_wl.php", ask(24 * 6)),
            ("지난 단기", "/api/typ01/url/fct_afs_dl2.php", ask(30)),
            ("오늘 중기", w, ask(0)),
            (
                "통보문",
                "/api/typ02/openApi/VilageFcstMsgService/getWthrSituation",
                vec![],
            ),
        ] {
            k.put(
                key.into(),
                path,
                &q,
                "text/plain".into(),
                b"x".to_vec(),
                true,
            );
        }
        // 지난 것은 하루 그대로 둔다
        let left = k.map.lock().unwrap()["지난 중기"].until.duration_since(now);
        assert!(left.unwrap() > Duration::from_secs(80_000));
        // 기한이 모두 지났을 때(예전 판이 발표 시각까지로 적어 둔 것도 이렇다) 다시 받을 것은 살아 있는 둘뿐
        for it in k.map.lock().unwrap().values_mut() {
            it.until = now - Duration::from_secs(1);
        }
        let mut due: Vec<String> = k.due().into_iter().map(|d| d.0).collect();
        due.sort();
        assert_eq!(due, ["오늘 중기", "통보문"]);
        assert_eq!(
            k.get("지난 중기", false),
            Got::None,
            "사람이 물으면 그때 받는다"
        );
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
        let fresh = |b: &[u8]| Got::Fresh("text/plain".into(), b.to_vec());
        assert_eq!(k.get("a", false), fresh(b"x"));
        assert_eq!(k.get("b", true), fresh(b"y"));
        assert_eq!(k.get("c", false), Got::None);
        let k2 = Keep::new(Some(&dir));
        assert_eq!(k2.get("a", true), fresh(b"x"), "예보는 다시 떠도 남는다");
        assert_eq!(
            k2.get("b", false),
            Got::None,
            "지금 특보는 파일에 쓰지 않는다"
        );
        k2.later("a", "");
        assert!(k2.due().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 기한이 지났는데 다시 받지 못한 답 — 지금 특보는 X-GN-Strict 면 주지 않고, 그 밖에는 받은 때를 함께 준다
    #[test]
    fn 기한_지난_답은_받은_때를_함께_준다() {
        let k = Keep::new(None);
        let (w, now) = ("/api/typ01/url/wrn_now_data.php", SystemTime::now());
        let q = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        let put = |key: &str, path: &str, q: &[(String, String)]| {
            let body = key.as_bytes().to_vec();
            k.put(key.into(), path, q, "t".into(), body, true);
        };
        put("지금", w, &[]);
        put("지난", w, &q("tm", "202001010600"));
        put("예보", "/api/typ01/url/fct_afs_wl.php", &[]);
        let fresh = |key: &str| Got::Fresh("t".into(), key.as_bytes().to_vec());
        for key in ["지금", "지난", "예보"] {
            assert_eq!(k.get(key, true), fresh(key), "기한 안이면 지금처럼");
            assert_eq!(k.get(key, false), fresh(key));
        }
        // 두 시간 전에 받은 것을 다시 받다가 실패했다
        let got = now - Duration::from_secs(7200);
        for it in k.map.lock().unwrap().values_mut() {
            (it.got, it.until) = (got, now);
        }
        for key in ["지금", "지난", "예보"] {
            k.later(key, "까닭");
        }
        let old = |key: &str| Got::Old("t".into(), key.as_bytes().to_vec(), kst_text(got));
        assert_eq!(kst_text(at(1_798_278_000)), "2026-12-26T18:40");
        for key in ["지금", "지난", "예보"] {
            assert_eq!(k.get(key, false), old(key), "옛 앱에는 지금처럼 준다");
        }
        assert_eq!(k.get("지금", true), Got::Fail("까닭".into()));
        assert_eq!(
            k.get("지난", true),
            old("지난"),
            "지난 특보는 바뀌지 않는다"
        );
        assert_eq!(k.get("예보", true), old("예보"));
        // 1분 뒤에는 실제로 다시 묻는다 — 다른 것은 5분 뒤
        for it in k.map.lock().unwrap().values_mut() {
            let m = it.miss.as_mut().unwrap();
            m.again -= Duration::from_secs(61);
        }
        assert_eq!(k.get("지금", true), Got::None);
        assert_eq!(k.get("지금", false), old("지금"));
        assert_eq!(
            k.due().into_iter().map(|d| d.0).collect::<Vec<_>>(),
            ["지금"]
        );
        // 물은 자리에서 못 받아도 1분은 바로 실패 — 받으면 새것
        k.failed("지금", "또");
        assert_eq!(k.get("지금", true), Got::Fail("또".into()));
        put("지금", w, &[]);
        assert_eq!(k.get("지금", true), fresh("지금"));
        k.failed("없는 것", "");
        assert_eq!(k.get("없는 것", true), Got::None);
    }

    /// 예전 판이 만든 파일 — 받은 때 칸이 없어도 읽는다(물은 때로)
    #[test]
    fn 예전_파일도_읽는다() {
        let dir = std::env::temp_dir().join(format!("keepo{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = secs(SystemTime::now());
        let c = rusqlite::Connection::open(dir.join("kma_keep.sqlite")).unwrap();
        c.execute_batch("CREATE TABLE keep(key TEXT PRIMARY KEY, path TEXT, q TEXT, ctype TEXT, body BLOB, until INTEGER, asked INTEGER)").unwrap();
        c.execute(
            "INSERT INTO keep VALUES('a', '/api/typ01/url/fct_afs_wl.php', '[]', 't', x'78', ?1, ?2)",
            [now + 600, now - 3600],
        )
        .unwrap();
        drop(c);
        for _ in 0..2 {
            let k = Keep::new(Some(&dir));
            assert_eq!(k.get("a", true), Got::Fresh("t".into(), b"x".to_vec()));
            k.later("a", "까닭");
            assert_eq!(
                k.get("a", true),
                Got::Old("t".into(), b"x".to_vec(), kst_text(at(now - 3600)))
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 지난_시각_특보는_쌓아_둔다() {
        let now = kst_at(2026, 12, 14, 7, 0);
        let q = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        let w = "/api/typ01/url/wrn_now_data.php";
        assert!(past_alert(w, &q("tm", "202612140600"), now));
        assert!(past_alert(w, &q("tm", "2026121406"), now));
        assert!(
            !past_alert(w, &q("tm", "202612140650"), now),
            "10분 전은 아직"
        );
        assert!(!past_alert(w, &q("tm", ""), now), "지금 현황");
        assert!(past_alert(
            "/api/typ01/url/wrn_met_data.php",
            &q("tmfc2", "202612131800"),
            now
        ));
        assert!(!past_alert(
            "/api/typ01/url/fct_afs_dl.php",
            &q("tm", "202612140600"),
            now
        ));

        let dir = std::env::temp_dir().join(format!("keepw{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let k = Keep::new(Some(&dir));
        k.put(
            "p".into(),
            w,
            &q("tm", "202001010600"),
            "text/plain".into(),
            b"old".to_vec(),
            true,
        );
        let k2 = Keep::new(Some(&dir));
        assert_eq!(
            k2.get("p", true),
            Got::Fresh("text/plain".into(), b"old".to_vec()),
            "다시 떠도 남는다"
        );
        assert_eq!(k2.map.lock().unwrap()["p"].class, Class::Alert);
        assert!(k2.due().is_empty(), "다시 받지 않는다");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
