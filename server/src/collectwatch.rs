//! 수집 지킴이 — 특보 수집이 끊기면 텔레그램 한 통, 돌아오면 한 통(2026-12-27).
//!
//! 2026-12-26 저녁부터 기상청이 답하지 않았는데, 알리는 것은 지도 화면의 작은 '수집 지연' 표시뿐이라 화면을 안 보면 몰랐다.
//!
//! **기본은 꺼짐.** `GN_COLLECT_ALERT=1`(정확히) 일 때만 돈다. 같이 있어야 하는 것: `GN_COLLECT_ALL=1`(이 서버가 특보를 모은다) ·
//! `GN_WRITE=1` · 텔레그램 설정(`GN_TG_*` — watch.rs, 다른 알림과 같은 받는 곳).
//!
//! 5분마다 `collect_log` 에서 특보의 마지막 성공을 본다(수집 고리와 따로 돌아 고리가 멈춰도 안다). 10분을 넘으면 끊긴 것 —
//! 같은 말은 한 시간에 한 번까지, 끊겼다고 알린 것만 돌아왔다고 알린다. 알린 것은 DB 설정 `collect_down` 에 적어 다시 떠도 되풀이하지 않는다.

use std::sync::{Arc, Mutex, PoisonError};

use chrono::{NaiveDateTime, TimeDelta};
use rusqlite::{Connection, OptionalExtension};

use crate::{
    cpyjson::Val,
    db::Db,
    live, py,
    watch::{self, Tg},
};

const SW: &str = "GN_COLLECT_ALERT";
/// 몇 초마다 보나
const EVERY: u64 = 300;
/// 특보(1분마다)가 이만큼 못 들어오면 끊긴 것 — 절약 모드로 주기를 늘렸으면 그 3배
const LATE_MIN: i64 = 10;
/// 같은 말은 이만큼 지나야 다시
const AGAIN_MIN: i64 = 60;
/// DB 설정 이름
const KEY: &str = "collect_down";
/// `collect_log` 의 시각 꼴
const FMT: &str = "%Y-%m-%d %H:%M";

/// 알린 것
#[derive(Debug, Clone, Default, PartialEq)]
struct Told {
    /// 끊겼다고 알렸으면 마지막 성공 시각(돌아왔다고 알리면 None)
    from: Option<NaiveDateTime>,
    /// 끊겼다고 마지막으로 알린 때
    at: Option<NaiveDateTime>,
}

impl Told {
    fn of(v: Option<&Val>) -> Self {
        let t = |k: &str| match v.and_then(|v| v.get(k)) {
            Some(Val::Str(s)) => NaiveDateTime::parse_from_str(s, FMT).ok(),
            _ => None,
        };
        Self {
            from: t("from"),
            at: t("at"),
        }
    }

    fn val(&self) -> Val {
        let t =
            |t: Option<NaiveDateTime>| t.map_or(Val::Null, |t| Val::Str(t.format(FMT).to_string()));
        Val::Obj(vec![
            ("from".into(), t(self.from)),
            ("at".into(), t(self.at)),
        ])
    }
}

struct Seen {
    /// 특보를 마지막으로 받은 때
    ok_at: NaiveDateTime,
    why: String,
    late: TimeDelta,
}

/// 마지막 성공 — 한 번도 받은 적이 없으면 None(새로 깐 서버)
fn look(con: &Connection) -> anyhow::Result<Option<Seen>> {
    let row: Option<(Option<String>, Option<String>)> = con
        .query_row(
            "SELECT ok_at, detail FROM collect_log WHERE kind='alerts'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((Some(ok_at), why)) = row else {
        return Ok(None);
    };
    let every = crate::conf::intervals(con)?
        .and_then(|m| m.get("alerts").and_then(serde_json::Value::as_i64))
        .unwrap_or(60);
    Ok(Some(Seen {
        ok_at: NaiveDateTime::parse_from_str(&ok_at, FMT)?,
        why: why.unwrap_or_default(),
        late: TimeDelta::minutes(LATE_MIN).max(TimeDelta::seconds(every * 3)),
    }))
}

/// 보낼 글과, 보낸 뒤의 기억 — 보낼 것이 없으면 None
fn judge(s: &Seen, told: &Told, now: NaiveDateTime) -> Option<(String, Told)> {
    let hm = |t: NaiveDateTime| {
        let f = if t.date() == now.date() {
            "%H:%M"
        } else {
            "%m-%d %H:%M"
        };
        t.format(f).to_string()
    };
    let down = now - s.ok_at > s.late;
    match (down, told.from) {
        (true, None) => {
            if told
                .at
                .is_some_and(|t| now - t < TimeDelta::minutes(AGAIN_MIN))
            {
                return None; // 들쭉날쭉할 때 쏟아지지 않게
            }
            let why = s.why.split(" for url ").next().unwrap_or_default();
            Some((
                format!(
                    "[수집 끊김] 기상청 특보를 {}부터 받지 못하고 있습니다({}분째).\n대시보드와 보고서의 특보는 그때 것입니다 — 기상청 누리집에서 확인하세요.\n까닭: {}",
                    hm(s.ok_at),
                    (now - s.ok_at).num_minutes(),
                    py::head(why, 200)
                ),
                Told {
                    from: Some(s.ok_at),
                    at: Some(now),
                },
            ))
        }
        (false, Some(from)) => Some((
            format!(
                "[수집 돌아옴] 기상청 특보를 다시 받습니다 — 마지막으로 받은 때 {}({}부터 끊겼습니다).",
                hm(s.ok_at),
                hm(from)
            ),
            Told {
                from: None,
                at: told.at,
            },
        )),
        _ => None,
    }
}

struct Keeper {
    db: Db,
    tg: Arc<Tg>,
    /// 알린 것 — 처음은 DB 에서. DB 에 못 써도 같은 말을 되풀이하지 않게 여기도 둔다
    told: Mutex<Option<Told>>,
}

impl Keeper {
    async fn run(&self, now: NaiveDateTime) {
        let known = || self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let mem = known().clone();
        let db = self.db.clone();
        let read = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let con = db.open()?;
            let told = match mem {
                Some(t) => t,
                None => Told::of(live::setting_val(&con, KEY)?.as_ref()),
            };
            Ok((look(&con)?, told))
        })
        .await;
        let (seen, told) = match read {
            Ok(Ok((Some(s), t))) => (s, t),
            Ok(Ok((None, _))) | Err(_) => return,
            Ok(Err(e)) => {
                tracing::warn!(err = %e, "수집 지킴이 — 수집 기록을 읽지 못했다");
                return;
            }
        };
        let Some((text, next)) = judge(&seen, &told, now) else {
            *known() = Some(told);
            return;
        };
        if let Err(e) = self.tg.send(&text).await {
            tracing::warn!(err = %e, "수집 지킴이 — 텔레그램을 보내지 못했다(5분 뒤 다시)");
            return;
        }
        let (db, v) = (self.db.clone(), next.val());
        *known() = Some(next);
        let put =
            tokio::task::spawn_blocking(move || live::put_setting(&db.open_rw()?, KEY, &v)).await;
        if !matches!(put, Ok(Ok(()))) {
            tracing::warn!("수집 지킴이 — 알린 것을 DB 에 적지 못했다");
        }
    }
}

/// 스위치를 읽어 켠다(main — 수집 고리를 켠 뒤).
pub fn start(db: Option<&Db>, writes: bool) -> anyhow::Result<()> {
    let get = |k: &str| std::env::var(k).ok();
    if get(SW).as_deref() != Some("1") {
        tracing::info!("수집 지킴이 꺼짐({SW}) — 특보 수집이 끊겨도 텔레그램으로 알리지 않는다");
        return Ok(());
    }
    let db = watch::need(SW, db.cloned(), writes)?;
    let skip = get("GN_COLLECT_SKIP").unwrap_or_default();
    if crate::runner::SWITCH.get().is_none() || skip.split(',').any(|k| k.trim() == "alerts") {
        tracing::warn!(
            "{SW}=1 이지만 이 서버가 특보를 모으지 않는다(GN_COLLECT_ALL · GN_COLLECT_SKIP) — 수집 지킴이를 돌리지 않는다"
        );
        return Ok(());
    }
    let Some(tg) = watch::tg_init(&get)?.cloned() else {
        tracing::warn!("{SW}=1 이지만 텔레그램 설정(GN_TG_*)이 없다 — 수집 지킴이를 돌리지 않는다");
        return Ok(());
    };
    tracing::warn!(
        live = tg.live,
        "수집 지킴이 켜짐({SW}=1) — 특보 수집이 {LATE_MIN}분 넘게 끊기면 텔레그램 한 통, 돌아오면 한 통"
    );
    let k = Arc::new(Keeper {
        db: db.clone(),
        tg,
        told: Mutex::new(None),
    });
    live::schedule("collectwatch", db, EVERY, EVERY, move || {
        let k = k.clone();
        async move { k.run(live::now()).await }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, FMT).unwrap()
    }

    #[test]
    fn 한_번만_알린다() {
        let seen = |ok: &str| Seen {
            ok_at: t(ok),
            why: "/api/x 실패: 연결 시간 초과 for url 'http://h/x'".into(),
            late: TimeDelta::minutes(10),
        };
        let none = Told::default();
        // 정상 · 10분까지는 조용하다
        assert_eq!(
            judge(&seen("2026-12-26 17:18"), &none, t("2026-12-26 17:28")),
            None
        );
        let (text, told) =
            judge(&seen("2026-12-26 17:18"), &none, t("2026-12-26 17:30")).expect("끊김");
        assert!(
            text.starts_with("[수집 끊김] 기상청 특보를 17:18부터 받지 못하고 있습니다(12분째)."),
            "{text}"
        );
        assert!(
            text.ends_with("까닭: /api/x 실패: 연결 시간 초과"),
            "{text}"
        );
        // 이어지는 동안 — 되풀이하지 않는다
        for now in ["2026-12-26 17:35", "2026-12-27 09:00"] {
            assert_eq!(judge(&seen("2026-12-26 17:18"), &told, t(now)), None);
        }
        // 돌아오면 한 통
        let (text, back) =
            judge(&seen("2026-12-27 09:04"), &told, t("2026-12-27 09:05")).expect("돌아옴");
        assert_eq!(
            text,
            "[수집 돌아옴] 기상청 특보를 다시 받습니다 — 마지막으로 받은 때 09:04(12-26 17:18부터 끊겼습니다)."
        );
        assert_eq!(
            judge(&seen("2026-12-27 09:09"), &back, t("2026-12-27 09:10")),
            None
        );
        // 들쭉날쭉 — 끊겼다는 말은 한 시간에 한 번, 알리지 않은 끊김은 돌아온 것도 알리지 않는다
        let flap = Told {
            from: None,
            at: Some(t("2026-12-27 09:30")),
        };
        assert_eq!(
            judge(&seen("2026-12-27 09:50"), &flap, t("2026-12-27 10:05")),
            None
        );
        assert_eq!(
            judge(&seen("2026-12-27 10:09"), &flap, t("2026-12-27 10:10")),
            None
        );
        assert!(judge(&seen("2026-12-27 10:10"), &flap, t("2026-12-27 10:30")).is_some());
        // 적고 읽는다
        for x in [told, back, none] {
            assert_eq!(Told::of(Some(&x.val())), x);
        }
        assert_eq!(Told::of(None), Told::default());
    }

    #[test]
    fn 기록에서_읽는다() {
        let con = Connection::open_in_memory().unwrap();
        gn_collect::store::init(&con).unwrap();
        assert!(look(&con).unwrap().is_none(), "기록이 없다");
        let put = |ok_at: Option<&str>| {
            con.execute(
                "INSERT OR REPLACE INTO collect_log(kind, ok_at, tried_at, ok, detail) VALUES('alerts', ?1, 'x', 0, '까닭')",
                [ok_at],
            )
            .unwrap();
        };
        put(None);
        assert!(look(&con).unwrap().is_none(), "한 번도 받은 적이 없다");
        put(Some("2026-12-26 17:18"));
        let s = look(&con).unwrap().unwrap();
        assert_eq!(
            (s.ok_at, s.late),
            (t("2026-12-26 17:18"), TimeDelta::minutes(10))
        );
        // 절약 모드가 특보까지 늦췄으면 그 3배
        con.execute(
            "INSERT INTO setting(key, value) VALUES('api_saver', '{\"on\": true, \"min\": 10, \"alerts\": true}')",
            [],
        )
        .unwrap();
        assert_eq!(look(&con).unwrap().unwrap().late, TimeDelta::minutes(30));
    }

    /// 끊긴 동안 여러 번 보아도 한 통, 다시 떠도 되풀이하지 않는다 — 가짜 텔레그램(이 컴퓨터 안)
    #[tokio::test]
    async fn 텔레그램은_한_통() {
        use axum::{Router, extract::State, routing::post};
        let sent: Arc<Mutex<Vec<String>>> = Arc::default();
        let app = Router::new()
            .route(
                "/botTOK/sendMessage",
                post(
                    async |State(s): State<Arc<Mutex<Vec<String>>>>, body: String| {
                        s.lock().unwrap().push(body);
                        "{}"
                    },
                ),
            )
            .with_state(sent.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        let tg = Tg::from_get(&|k: &str| {
            Some(match k {
                "GN_TG_API" => api.clone(),
                "GN_TG_TOKEN" => "TOK".into(),
                "GN_TG_CHAT" => "1".into(),
                _ => return None,
            })
        })
        .unwrap()
        .unwrap();
        let tg = Arc::new(tg);
        let dir = std::env::temp_dir().join(format!("gn-collectwatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let st = gn_collect::store::Store::open(&dir).unwrap();
        st.log_collect("alerts", true, "2026-12-26 17:18", "특보 2건")
            .unwrap();
        st.log_collect("alerts", false, "2026-12-26 17:30", "연결 시간 초과")
            .unwrap();
        let keeper = || Keeper {
            db: Db::new(dir.clone()),
            tg: tg.clone(),
            told: Mutex::new(None),
        };
        let k = keeper();
        for now in [
            "2026-12-26 17:25",
            "2026-12-26 17:30",
            "2026-12-26 17:35",
            "2026-12-26 19:00",
        ] {
            k.run(t(now)).await;
        }
        keeper().run(t("2026-12-26 19:05")).await;
        let got = std::mem::take(&mut *sent.lock().unwrap());
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(
            got[0].contains("17:18부터") && got[0].contains("까닭: 연결 시간 초과"),
            "{got:?}"
        );
        st.log_collect("alerts", true, "2026-12-26 19:09", "특보 2건")
            .unwrap();
        for _ in 0..2 {
            k.run(t("2026-12-26 19:10")).await;
        }
        assert_eq!(sent.lock().unwrap().len(), 1, "돌아온 것도 한 통");
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
