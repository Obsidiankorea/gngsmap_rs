//! 지금 특보 — 가장 새 특보 스냅숏과, 그것을 **마지막으로 확인한 때**(`collect_log` 의 `ok_at`).
//!
//! 스냅숏 시각으로는 묵었는지 알 수 없다(특보가 며칠 그대로일 수 있다) — 받기에 성공할 때마다 움직이는 `ok_at` 으로 잰다.
//! 상황판단 · 비상단계 · 위험 목록 · AI 보고 · 현장 링크가 모두 이 읽기 하나를 쓴다.
//! 묵었어도 값은 그대로 준다 — 앞 특보로 센 단계 · 충족을 거두지 않아, 끊긴 동안 5분 알림이 단계 내림을 쏟지 않는다.
//! 지난 호우 사례 보기는 저장된 특보를 읽지 않아 여기를 지나지 않는다.

use chrono::{NaiveDateTime, TimeDelta};
use rusqlite::{Connection, OptionalExtension, types::ValueRef};
use serde_json::{Map, Value, json};

use crate::{
    clock, conf,
    cpyjson::{self, Val},
};

/// 이만큼(분) 확인하지 못했으면 '없음' 이라고 말하지 않는다
const LATE_MIN: i64 = 30;
/// 절약 모드로 특보를 더 뜸하게 받을 때 — 받는 주기에 더 봐 주는 분
const SLACK_MIN: i64 = 10;

/// 특보를 언제 마지막으로 확인했나
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Age {
    at: Option<NaiveDateTime>,
    /// 오래 확인하지 못했다(또는 받은 적이 없다) — '없음' 이라고 말하면 안 된다
    pub late: bool,
}

impl Age {
    pub fn new(at: Option<NaiveDateTime>, now: NaiveDateTime, limit: i64) -> Self {
        Self {
            at,
            late: at.is_none_or(|t| now - t > TimeDelta::minutes(limit)),
        }
    }

    /// '12.26. 17:18'
    pub fn at(&self) -> Option<String> {
        self.at.map(|t| t.format("%-m.%-d. %H:%M").to_string())
    }

    /// 특보 칸의 글 — 제때 받았으면 `names` 그대로, 늦었으면 '확인 못 함(마지막 12.26. 17:18 — 없음)'
    pub fn text(&self, names: &str) -> String {
        match (self.late, self.at()) {
            (false, _) => names.to_owned(),
            (true, Some(at)) => format!("확인 못 함(마지막 {at} — {names})"),
            (true, None) => "확인 못 함(받은 적 없음)".to_owned(),
        }
    }

    /// 보고 글 한 토막 — 늦었을 때만 '특보 조회 실패(마지막 확인 12.26. 17:18) — 날씨누리에서 확인'
    pub fn miss(&self) -> Option<String> {
        self.late.then(|| {
            let at = self
                .at()
                .map_or(String::new(), |t| format!("(마지막 확인 {t})"));
            format!("특보 조회 실패{at} — 날씨누리에서 확인")
        })
    }

    /// 답에 붙이는 두 칸 — `alert_at`(마지막 확인) · `alert_late`
    pub fn put(&self, o: &mut Map<String, Value>) {
        o.insert("alert_at".into(), json!(self.at()));
        o.insert("alert_late".into(), json!(self.late));
    }
}

/// 특보를 마지막으로 확인한 때 — 기준은 30분(설정으로 특보를 더 뜸하게 받으면 그 주기만큼 늘린다)
pub(crate) fn age(con: &Connection, now: NaiveDateTime) -> rusqlite::Result<Age> {
    let at: Option<Option<String>> = con
        .query_row(
            "SELECT ok_at FROM collect_log WHERE kind='alerts'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let at = at
        .flatten()
        .and_then(|t| NaiveDateTime::parse_from_str(t.trim(), "%Y-%m-%d %H:%M").ok());
    let every = conf::intervals(con)?
        .and_then(|iv| iv.get("alerts").and_then(Value::as_f64))
        .map_or(0, |s| (s / 60.0).ceil() as i64);
    Ok(Age::new(at, now, LATE_MIN.max(every + SLACK_MIN)))
}

/// `queries.alerts().get("data") or {}` 와 그 나이 — 모양이 애매하면(글 아님 · 짝 없는 서로게이트 · 묶음 아님) None.
pub(crate) fn read(con: &Connection) -> anyhow::Result<Option<(Val, Age)>> {
    let row = con
        .query_row(
            "SELECT payload FROM snapshot WHERE kind='alerts' ORDER BY base_time DESC LIMIT 1",
            [],
            |r| {
                Ok(match r.get_ref(0)? {
                    ValueRef::Text(t) => std::str::from_utf8(t).ok().map(str::to_owned),
                    _ => None,
                })
            },
        )
        .optional()?;
    let data = match row {
        None => Val::Null,
        Some(None) => return Ok(None),
        Some(Some(p)) => match cpyjson::loads(&p) {
            Ok(v) if !v.has_lone() => v,
            _ => return Ok(None),
        },
    };
    let data = match data {
        Val::Obj(_) => data,
        x if !x.truthy() => Val::Obj(Vec::new()),
        _ => return Ok(None),
    };
    Ok(Some((data, age(con, clock::now())?)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    /// 특보 · 비상단계가 읽는 표만 있는 DB — `ok_at` 은 마지막 성공(None = 받은 적 없음)
    pub(crate) fn db(ok_at: Option<&str>, payload: Option<&str>) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE snapshot (kind TEXT, base_time TEXT, fetched_at TEXT, payload TEXT);
             CREATE TABLE collect_log (kind TEXT PRIMARY KEY, ok_at TEXT, tried_at TEXT, ok INTEGER, detail TEXT);",
        )
        .unwrap();
        if let Some(at) = ok_at {
            c.execute(
                "INSERT INTO collect_log VALUES('alerts', ?1, ?1, 1, '0종')",
                [at],
            )
            .unwrap();
        }
        if let Some(p) = payload {
            c.execute(
                "INSERT INTO snapshot VALUES('alerts', '2026-07-01 00:00', '', ?1)",
                [p],
            )
            .unwrap();
        }
        c
    }

    #[test]
    fn late_by_last_success() {
        let c = db(Some("2026-12-26 17:18"), None);
        // 제때 — 글이 그대로
        let a = age(&c, t("2026-12-26 17:48")).unwrap();
        assert!(!a.late);
        assert_eq!(a.text("없음"), "없음");
        assert_eq!(a.miss(), None);
        // 30분 넘게 확인하지 못함
        let a = age(&c, t("2026-12-27 20:05")).unwrap();
        assert!(a.late);
        assert_eq!(a.text("없음"), "확인 못 함(마지막 12.26. 17:18 — 없음)");
        assert_eq!(
            a.miss().unwrap(),
            "특보 조회 실패(마지막 확인 12.26. 17:18) — 날씨누리에서 확인"
        );
        // 받은 적 없음 — 지난 값도 없다
        let a = age(&db(None, None), t("2026-12-27 20:05")).unwrap();
        assert!(a.late);
        assert_eq!(a.text("없음"), "확인 못 함(받은 적 없음)");
    }

    #[test]
    fn slower_setting_is_not_late() {
        // 절약 모드로 특보를 60분마다 받으면 30분이 아니라 그 주기로 잰다
        let c = db(Some("2026-12-26 17:18"), None);
        c.execute(
            "INSERT INTO setting VALUES('api_saver', '{\"on\": true, \"min\": 60, \"alerts\": true}')",
            [],
        )
        .unwrap();
        assert!(!age(&c, t("2026-12-26 18:20")).unwrap().late);
        assert!(age(&c, t("2026-12-26 18:29")).unwrap().late);
    }

    #[test]
    fn keeps_old_value() {
        let p = r#"{"groups": [{"name": "호우경보", "siguns": ["창원"]}]}"#;
        let (v, a) = read(&db(Some("2020-01-01 00:00"), Some(p)))
            .unwrap()
            .unwrap();
        assert!(a.late, "묵었다");
        assert!(v.get("groups").is_some(), "묵었어도 값은 그대로");
        // 글 아닌 모양은 넘긴다(앞과 같다)
        assert!(read(&db(None, Some("[1]"))).unwrap().is_none());
    }
}
