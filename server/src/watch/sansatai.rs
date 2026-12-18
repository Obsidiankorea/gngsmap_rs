//! 산림청 산사태정보시스템 — 파이썬 판 app/sansatai.py(run · status · load_cells · raw_path · cells_png)와
//! `GET /api/sansatai` · `GET /api/sansatai/risk.png`.
//!
//! **기본은 꺼짐.** `GN_SANSATAI=1`(+ `GN_WRITE=1`) 일 때만 — 갈아타기 전용: 파이썬 판처럼 `cache/sansatai/*`(원본 그림 ·
//! 칸 지도) · DB `sansatai_risk` · `sansatai_pred` · `collect_log` · `state/sansatai_zones.json` 을 쓴다. 켜기 전에 파이썬 판은
//! `SKIP_COLLECT=sansatai` 로 그 일을 끈다(아니면 호출이 두 배 · 같은 파일을 둘이 쓴다).
//! - `GN_SANSATAI_URL` — loopback 만. 진짜 주소는 `GN_SANSATAI_LIVE=1` 과 글자 그대로의 [`LIVE_URL`].
//! - `GN_SANSATAI_ID` · `GN_SANSATAI_PW` — 둘 다 있거나 둘 다 없어야(없으면 공개 위험도만). 오류 글에서 날것 · 인코딩 꼴을 가린다.
//! - `GN_SANSATAI_EVERY` — 초(기본 600, 켠 지 50초 뒤 첫 수집 · 0 = 스스로 돌지 않음 — 시험).
//!
//! 사용자 결정(12-06): ① risk.png 는 '풀어 낸 픽셀이 같다'(qpf 와 같은 규칙), ② 같은 분석 시각은 메모리의 마지막 분석 시각 +
//! `sub_<anal>.u8.gz` 가 있으면 건너뛴다(파이썬 판 그대로 — 다시 켜면 한 번 더 받는다), ③ 쿠키는 새 상자 없이 조금만(web.rs),
//! ④ 계정 갈래는 가짜 계정으로만 견줬다.

mod parse;
pub(crate) mod risk;
mod web;

use std::{
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use anyhow::{Context, bail};
use axum::{
    extract::{ConnectInfo, RawQuery, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{NaiveDateTime, TimeDelta};

use super::{addr, need, verify};
use crate::{
    AppState,
    cpyjson::{self, Val, obj},
    db::Db,
    live, ported, proxy, py,
    pyval::query_one,
};
use web::{Client, Cred, jget};

/// 진짜 산사태정보시스템 — 파이썬 판 BASE 기본값. `GN_SANSATAI_LIVE=1` 일 때 이 글자 그대로만.
pub const LIVE_URL: &str = "https://sansatai.forest.go.kr";
const RISK_SVC: &str = "/gis1/ictout/rtldm_risk_service/iserver/services";
const KEEP_RAW_H: i64 = 24;
const KEEP_GRID_D: i64 = 14;
const KEEP_SUB_D: i64 = 3;
const FIRST: u64 = 50;
const EVERY: u64 = 600;
const ZONE_EVERY_D: i64 = 30;
const ZONE_KEEP_LOG: usize = 50;
const INTRO_PATH: &str = "/systemInfo/prediction.do";
const SIGUN_CODES: [(&str, &str); 22] = [
    ("거제시", "48310"),
    ("거창군", "48880"),
    ("고성군", "48820"),
    ("김해시", "48250"),
    ("남해군", "48840"),
    ("밀양시", "48270"),
    ("사천시", "48240"),
    ("산청군", "48860"),
    ("양산시", "48330"),
    ("의령군", "48720"),
    ("진주시", "48170"),
    ("창녕군", "48740"),
    ("창원시 마산합포구", "48125"),
    ("창원시 마산회원구", "48127"),
    ("창원시 성산구", "48123"),
    ("창원시 의창구", "48121"),
    ("창원시 진해구", "48129"),
    ("통영시", "48220"),
    ("하동군", "48850"),
    ("함안군", "48730"),
    ("함양군", "48870"),
    ("합천군", "48890"),
];

pub static SWITCH: OnceLock<Arc<Sansatai>> = OnceLock::new();

/// 파이썬 판 `_LIVE`
#[derive(Default)]
struct Live {
    at: Vec<(String, Val)>,
    err: Vec<(String, Val)>,
    risk: Option<Val>,
    pred: Vec<Val>,
    status: Vec<Val>,
    mtn: Vec<Val>,
    aws: Vec<Val>,
    mid: Option<Val>,
    zones: Option<Val>,
    zones_try: Option<NaiveDateTime>,
}

/// 켜졌을 때의 설정 · 메모리. 계정이 들어 있어 `Debug` 를 붙이지 않는다.
pub struct Sansatai {
    base: String,
    cred: Option<Cred>,
    verify: bool,
    every: Option<u64>,
    pub live: bool,
    db: Db,
    one: tokio::sync::Mutex<()>,
    state: Mutex<Live>,
}

impl Sansatai {
    pub fn new(
        get: &impl Fn(&str) -> Option<String>,
        db: Option<Db>,
        writes: bool,
    ) -> anyhow::Result<Option<Self>> {
        if get("GN_SANSATAI").as_deref() != Some("1") {
            return Ok(None);
        }
        let db = need("GN_SANSATAI", db, writes)?;
        let Some((base, live)) = addr(get, "GN_SANSATAI_URL", Some("GN_SANSATAI_LIVE"), LIVE_URL)?
        else {
            bail!("GN_SANSATAI=1 인데 GN_SANSATAI_URL 이 없다 — 기본값은 없다");
        };
        let id = live::key(get, "GN_SANSATAI_ID")?;
        let pw = get("GN_SANSATAI_PW").filter(|s| !s.is_empty());
        if pw
            .as_deref()
            .is_some_and(|p| p.chars().any(char::is_control))
        {
            bail!("GN_SANSATAI_PW 에 제어 글자가 있다");
        }
        let cred = match (id, pw) {
            (None, None) => None,
            (Some(id), Some(pw)) => Some(Cred { id, pw }),
            _ => bail!("GN_SANSATAI_ID · GN_SANSATAI_PW 는 둘 다 있거나 둘 다 없어야 한다"),
        };
        let every = match get("GN_SANSATAI_EVERY").filter(|s| !s.is_empty()) {
            None => None,
            Some(s) => Some(
                s.parse::<u64>()
                    .context("GN_SANSATAI_EVERY 는 초(0 이상 정수)")?,
            ),
        };
        Ok(Some(Self {
            base: base.trim_end_matches('/').to_owned(),
            cred,
            verify: verify(get),
            every,
            live,
            db,
            one: tokio::sync::Mutex::new(()),
            state: Mutex::new(Live::default()),
        }))
    }

    pub fn start(self: &Arc<Self>) {
        let every = self.every.unwrap_or(EVERY);
        if every == 0 {
            tracing::warn!(
                "산사태정보시스템 스케줄러 끔(GN_SANSATAI_EVERY=0) — 첫 요청 · 시험 문으로만"
            );
            return;
        }
        let me = self.clone();
        live::schedule(
            "sansatai",
            self.db.clone(),
            FIRST.min(every),
            every,
            move || {
                let me = me.clone();
                async move { me.run().await }
            },
        );
    }

    fn st(&self) -> std::sync::MutexGuard<'_, Live> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn store(&self) -> PathBuf {
        self.db.state.join("cache").join("sansatai")
    }

    fn zone_file(&self) -> PathBuf {
        self.db.state.join("sansatai_zones.json")
    }

    /// 오류 글에서 계정(날것 · 인코딩 꼴)을 가린다 — 파이썬 판에는 계정이 오류 글에 들어갈 길이 없어 같은 글이다
    fn mask(&self, t: &str) -> String {
        match &self.cred {
            Some(c) => live::hide(&live::hide(t, &c.pw), &c.id),
            None => t.to_owned(),
        }
    }

    /// `_step` — 성공이면 at, 실패면 err(200자)
    fn mark<T>(&self, name: &str, now: NaiveDateTime, r: Result<T, String>) -> Option<T> {
        let mut st = self.st();
        match r {
            Ok(v) => {
                super::set_key(&mut st.at, name, Val::Str(live::iso(now)));
                st.err.retain(|(k, _)| k != name);
                Some(v)
            }
            Err(e) => {
                let e = py::head(&self.mask(&e), 200).to_owned();
                tracing::warn!(name, err = %e, "산사태정보시스템 실패");
                super::set_key(&mut st.err, name, Val::Str(e));
                None
            }
        }
    }

    /// 파이썬 판 run — 10분마다. 위험도는 새 분석 시각일 때만 그림을 받는다. 로그인 자료는 계정이 있을 때만.
    pub async fn run(&self) {
        let _one = self.one.lock().await;
        let now = live::now();
        let stamp = now.format("%Y-%m-%d %H:%M").to_string();
        let mut c = match Client::new(&self.base, self.verify) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(err = %e, "산사태정보시스템 연결을 만들지 못했다");
                return;
            }
        };
        let r = self.collect_risk(&mut c, now).await;
        let r = self.mark("risk", now, r);
        if let Some(v) = &r {
            self.st().risk = Some(v.clone());
        }
        let Some(cred) = &self.cred else {
            super::set_key(
                &mut self.st().err,
                "login",
                cpyjson::s("계정 없음 — 실황 · 예측 · 발령 현황 · 산악기상은 받지 않는다"),
            );
            let anal = r
                .as_ref()
                .and_then(|v| v.get("anal"))
                .map_or("실패".to_owned(), Val::py_str);
            self.log_collect(r.is_some(), &stamp, &format!("위험도 {anal} · 계정 없음"))
                .await;
            return;
        };
        let login = c.login(Some(cred)).await;
        if self.mark("login", now, login).is_none() {
            let e = self
                .st()
                .err
                .iter()
                .find(|(k, _)| k == "login")
                .map(|(_, v)| v.py_str())
                .unwrap_or_default();
            self.log_collect(false, &stamp, &e).await;
            return;
        }
        let fr = (now - TimeDelta::hours(6))
            .format("%Y-%m-%d %H:00:00")
            .to_string();
        let to = now.format("%Y-%m-%d %H:00:00").to_string();
        let pred = fetch_pred(&mut c, cred, &fr, &to).await;
        if let Some(p) = self.mark("pred", now, pred) {
            self.st().pred = p.clone();
            self.store_pred(p, now).await;
        }
        let day = now.format("%Y-%m-%d").to_string();
        let j = c
            .post(
                "/dgt/forecast/forecastStatusSearch.do",
                &data(&[
                    ("isSearch", "Y"),
                    ("pageIndex", "1"),
                    ("rows", "500"),
                    ("searchFrom", &day),
                    ("searchTo", &day),
                    ("searchTime", "00"),
                    ("searchToTime", "23"),
                    ("selectSidoCode", "48"),
                ]),
                Some(cred),
            )
            .await
            .and_then(|j| parse::parse_status(jget(&j, "forecastStatusList")?));
        if let Some(v) = self.mark("status", now, j) {
            self.st().status = v;
        }
        let j = c
            .post(
                "/dgt/forecast/selectMtnWeatherStatusAll.do",
                &data(&[
                    ("page", "1"),
                    ("rows", "200"),
                    ("wtherObsrrAddr", "경상남도"),
                    ("type", "QPM"),
                ]),
                Some(cred),
            )
            .await
            .and_then(|j| parse::parse_mtn(jget(&j, "rows")?));
        if let Some(v) = self.mark("mtn", now, j) {
            self.st().mtn = v;
        }
        let j = c
            .post(
                "/dgt/forecast/selectMountainAWS10mList.do",
                &data(&[
                    ("page", "1"),
                    ("rows", "200"),
                    ("wtherObsrrAddr", "경상남도"),
                ]),
                Some(cred),
            )
            .await
            .and_then(|j| parse::parse_aws(jget(&j, "rows")?));
        if let Some(v) = self.mark("aws", now, j) {
            self.st().aws = v;
        }
        let j = c
            .post(
                "/midterm/tankAlarmList.do",
                &data(&[("selectSidoCode", "48")]),
                Some(cred),
            )
            .await
            .and_then(|j| {
                Ok(match jget(&j, "tankAlarmList")? {
                    Some(v) if v.truthy() => parse::clean(v),
                    _ => Val::List(Vec::new()),
                })
            });
        if let Some(v) = self.mark("mid", now, j) {
            self.st().mid = Some(v);
        }
        let z = self.check_zones(&mut c, cred, now).await;
        if let Some(z) = self.mark("zones", now, z).flatten() {
            self.st().zones = Some(z);
        }
        let (bad, anal, npred) = {
            let st = self.st();
            let mut bad: Vec<String> = st.err.iter().map(|(k, _)| k.clone()).collect();
            bad.sort();
            let anal = st
                .risk
                .as_ref()
                .and_then(|v| v.get("anal"))
                .map_or("-".to_owned(), Val::py_str);
            (bad, anal, st.pred.len())
        };
        let mut detail = format!("위험도 {anal} · 예측 {npred}줄");
        if !bad.is_empty() {
            detail.push_str(&format!(" · 실패 {}", bad.join(", ")));
        }
        self.log_collect(bad.is_empty(), &stamp, &detail).await;
    }

    /// 파이썬 판 collect_risk — 새 분석 시각일 때만 그림을 받아 칸 지도 · 면적을 만든다.
    async fn collect_risk(&self, c: &mut Client, now: NaiveDateTime) -> Result<Val, String> {
        let r = c
            .get("/mhms_pub/mhms/lndsInfo/getRealTimeMapView.do", &[])
            .await?;
        let j = crate::reports::loads_bytes(&r.body)?;
        let url = match jget(&j, "serviceUrl")? {
            Some(v) if v.truthy() => match v {
                Val::Str(s) => s.clone(),
                o => {
                    return Err(format!(
                        "expected string or bytes-like object, got '{}'",
                        o.type_name()
                    ));
                }
            },
            _ => String::new(),
        };
        let anal = latest_anal(&url).ok_or("위험도 분석 시각을 못 읽었다")?;
        let sub_path = self.store().join(format!("sub_{anal}.u8.gz"));
        let have = self.st().risk.as_ref().and_then(|v| v.get("anal")).cloned();
        if have.is_some_and(|a| a == Val::Str(anal.clone())) && sub_path.exists() {
            return self.st().risk.clone().ok_or_else(String::new);
        }
        let (w, h) = risk::raw_size();
        let bounds = format!(
            "{{\"leftBottom\": {{\"x\": {}, \"y\": {}}}, \"rightTop\": {{\"x\": {}, \"y\": {}}}}}",
            py::float_repr(risk::BBOX[0]),
            py::float_repr(risk::BBOX[1]),
            py::float_repr(risk::BBOX[2]),
            py::float_repr(risk::BBOX[3])
        );
        let params = [
            ("width", w.to_string()),
            ("height", h.to_string()),
            ("transparent", "true".to_owned()),
            ("cacheEnabled", "false".to_owned()),
            ("viewBounds", bounds),
            ("prjCoordSys", "{\"epsgCode\": 4326}".to_owned()),
        ];
        let path = format!("{RISK_SVC}/map-real_time_hazard_{anal}/rest/maps/HAZARD/image.png");
        let r = c.get(&path, &params).await?;
        if !r.ctype.starts_with("image/") {
            return Err(format!("위험도 그림이 아니다: {}", py::head(&r.text(), 60)));
        }
        let png = r.body;
        let png2 = png.clone();
        let built = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let g = risk::grade_image(&png2)?;
            let sub = risk::to_sub(&g)?;
            let cells = risk::to_cells(&sub);
            let area = risk::sigun_area(&sub);
            Ok((sub, cells, area))
        })
        .await
        .map_err(|e| e.to_string())??;
        let (sub, cells, area) = built;
        let store = self.store();
        let (db, anal2) = (self.db.clone(), anal.clone());
        let area_val = Val::Obj(
            area.iter()
                .map(|(n, v)| {
                    (
                        n.clone(),
                        Val::List(v.iter().map(|x| Val::Float(*x)).collect()),
                    )
                })
                .collect(),
        );
        let s = summary(&anal, &area, &area_val);
        let gn = s.get("gn").cloned().unwrap_or(Val::Null);
        let fetched = live::iso(now);
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            std::fs::create_dir_all(&store)?;
            std::fs::write(store.join(format!("raw_{anal2}.png")), &png)?;
            save_u8(&store.join(format!("grid_{anal2}.u8.gz")), &cells)?;
            save_u8(&store.join(format!("sub_{anal2}.u8.gz")), &sub)?;
            let con = db.open_rw()?;
            con.busy_timeout(std::time::Duration::from_secs(10))?;
            con.execute(
                "INSERT OR REPLACE INTO sansatai_risk(anal, gn, sigun, fetched_at) VALUES(?,?,?,?)",
                rusqlite::params![anal2, gn.dumps(), area_val.dumps(), fetched],
            )?;
            prune(&store, now);
            Ok(())
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        Ok(s)
    }

    async fn store_pred(&self, rows: Vec<Val>, now: NaiveDateTime) {
        let db = self.db.clone();
        let at = live::iso(now);
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let mut con = db.open_rw()?;
            con.busy_timeout(std::time::Duration::from_secs(10))?;
            let tx = con.transaction()?;
            for r in &rows {
                let g = |k: &str| r.get(k).cloned().unwrap_or(Val::Null);
                let txt = |k: &str| match g(k) {
                    Val::Str(s) => s,
                    v => v.py_str(),
                };
                let joined = |k: &str| match g(k) {
                    Val::List(l) => l.iter().map(Val::py_str).collect::<Vec<_>>().join(","),
                    _ => String::new(),
                };
                let lv: i64 = txt("lv").parse().unwrap_or(0);
                tx.execute(
                    "INSERT OR REPLACE INTO sansatai_pred(anal, kind, sigun, gu, sta, lv, emd, emd_cd, fetched_at) VALUES(?,?,?,?,?,?,?,?,?)",
                    rusqlite::params![txt("anal"), txt("kind"), txt("sigun"), txt("gu"), txt("sta"), lv, joined("emd"), joined("emd_cd"), at],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await;
        if !matches!(r, Ok(Ok(()))) {
            tracing::warn!("산사태정보시스템 — 실황 · 예측을 DB 에 쓰지 못했다");
        }
    }

    /// 파이썬 판 db.log_collect
    async fn log_collect(&self, ok: bool, at: &str, detail: &str) {
        let (db, at, detail) = (
            self.db.clone(),
            at.to_owned(),
            py::head(detail, 300).to_owned(),
        );
        let r =
            tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                let con = db.open_rw()?;
                con.busy_timeout(std::time::Duration::from_secs(10))?;
                con.execute(
                "INSERT INTO collect_log(kind, ok_at, tried_at, ok, detail) VALUES(?, ?, ?, ?, ?)
                 ON CONFLICT(kind) DO UPDATE SET
                   tried_at=excluded.tried_at, ok=excluded.ok, detail=excluded.detail,
                   ok_at=CASE WHEN excluded.ok=1 THEN excluded.ok_at ELSE collect_log.ok_at END",
                rusqlite::params!["sansatai", ok.then_some(at.clone()), at, i64::from(ok), detail],
            )?;
                Ok(())
            })
            .await;
        if !matches!(r, Ok(Ok(()))) {
            tracing::warn!("산사태정보시스템 — collect_log 를 쓰지 못했다");
        }
    }

    /// 파이썬 판 load_zones — 못 읽으면 None
    fn load_zones(&self) -> Option<Val> {
        let raw = std::fs::read(self.zone_file()).ok()?;
        let t = std::str::from_utf8(&raw).ok()?;
        cpyjson::loads(t).ok()
    }

    /// 파이썬 판 check_zones — 한 달에 한 번 권역 · 기준값과 '한시적' 문구를 받아 지난번과 견준다. Ok(None) = 저장된 것 없음.
    async fn check_zones(
        &self,
        c: &mut Client,
        cred: &Cred,
        now: NaiveDateTime,
    ) -> Result<Option<Val>, String> {
        let saved = self.load_zones();
        if !zones_due(saved.as_ref(), now) {
            return Ok(saved);
        }
        let tried = self.st().zones_try;
        if tried.is_some_and(|t| now - t < TimeDelta::days(1)) {
            return Ok(saved);
        }
        self.st().zones_try = Some(now);
        let mut by = Vec::new();
        for (sg, code) in SIGUN_CODES {
            let tanks = fetch_tanks(c, cred, code).await?;
            by.push((sg.to_owned(), parse::parse_tanks(&tanks)?));
        }
        if by.iter().all(|(_, z)| z.is_empty()) {
            return Err(
                "KLES 탱크 목록이 비었다 — 화면 폼이 바뀌었을 수 있다(docs/api/sansatai.md)".into(),
            );
        }
        let Val::Obj(mut new) = parse::summarize(&by) else {
            return Err("권역 표를 만들지 못했다".into());
        };
        let intro = match c.get(INTRO_PATH, &[]).await {
            Ok(r) => parse::intro_note(&r.text()).map_or(Val::Null, Val::Str),
            Err(_) => match &saved {
                Some(Val::Obj(_)) => saved
                    .as_ref()
                    .and_then(|s| s.get("intro"))
                    .cloned()
                    .unwrap_or(Val::Null),
                Some(v) if v.truthy() => {
                    return Err(format!("'{}' object has no attribute 'get'", v.type_name()));
                }
                _ => Val::Null,
            },
        };
        new.push(("intro".into(), intro));
        let checked = live::iso(now);
        new.push(("checked".into(), Val::Str(checked.clone())));
        let new_v = Val::Obj(new.clone());
        let changes = parse::diff_zones(saved.as_ref(), &new_v)?;
        let mut log: Vec<Val> = if changes.is_empty() {
            Vec::new()
        } else {
            vec![obj([
                ("at", Val::Str(checked)),
                (
                    "changes",
                    Val::List(changes.iter().map(|x| cpyjson::s(x)).collect()),
                ),
            ])]
        };
        let old_log = match &saved {
            None => None,
            Some(v) if !v.truthy() => None,
            Some(v) => jget(v, "log")?.cloned(),
        };
        match old_log {
            None => {}
            Some(v) if !v.truthy() => {}
            Some(Val::List(l)) => log.extend(l),
            Some(Val::Str(s)) => log.extend(s.chars().map(|c| Val::Str(c.to_string()))),
            Some(Val::Obj(o)) => log.extend(o.into_iter().map(|(k, _)| Val::Str(k))),
            Some(v) => return Err(format!("'{}' object is not iterable", v.type_name())),
        }
        log.truncate(ZONE_KEEP_LOG);
        new.push(("log".into(), Val::List(log)));
        let new_v = Val::Obj(new);
        std::fs::write(self.zone_file(), dumps_indent1(&new_v)).map_err(|e| e.to_string())?;
        if !changes.is_empty() {
            tracing::warn!(changes = %changes.join(" / "), "산사태 KLES 권역 변경");
            if let Some(tg) = super::tg() {
                let text = format!(
                    "[산사태 권역 변경 · 산림청 KLES]\n{}\n위키 「산사태 예측정보와 토양함수지수」를 고칠 것",
                    changes
                        .iter()
                        .map(|x| format!("- {x}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                );
                if let Err(e) = tg.send(&text).await {
                    tracing::warn!(err = %tg.mask(&e), "권역 변경 알림 실패");
                }
            }
        }
        Ok(Some(new_v))
    }

    /// 파이썬 판 status — Err 는 파이썬 판도 500 인 꼴(권역 파일이 dict 아님 등).
    pub fn status(&self) -> Result<Val, String> {
        let st = self.st();
        let unissued: Vec<Val> = st
            .status
            .iter()
            .filter(|s| !s.get("issued").is_some_and(Val::truthy))
            .cloned()
            .collect();
        let zones = match st
            .zones
            .clone()
            .filter(Val::truthy)
            .or_else(|| self.load_zones())
        {
            None => Val::Null,
            Some(z) if !z.truthy() => Val::Null,
            Some(z) => zones_brief(&z)?,
        };
        let (w, h) = risk::raw_size();
        Ok(obj([
            ("demo", Val::Bool(false)),
            ("login", Val::Bool(self.cred.is_some())),
            ("at", Val::Obj(st.at.clone())),
            ("err", Val::Obj(st.err.clone())),
            ("risk", st.risk.clone().unwrap_or(Val::Null)),
            ("pred", Val::List(st.pred.clone())),
            ("status", Val::List(st.status.clone())),
            ("unissued", Val::List(unissued)),
            ("mtn", Val::List(st.mtn.clone())),
            ("aws", Val::List(st.aws.clone())),
            ("mid", st.mid.clone().unwrap_or(Val::List(Vec::new()))),
            ("zones", zones),
            (
                "grid",
                obj([
                    ("w", cpyjson::int(w as i64)),
                    ("h", cpyjson::int(h as i64)),
                    (
                        "bbox",
                        Val::List(risk::BBOX.iter().map(|x| Val::Float(*x)).collect()),
                    ),
                    ("px", Val::Float(risk::PX)),
                    ("sub", cpyjson::int(risk::SUB as i64)),
                ]),
            ),
        ]))
    }

    /// 가장 최근 분석 시각 — `anal or _LIVE risk.anal or _newest_grid()`
    pub(crate) fn pick_anal(&self, anal: Option<String>) -> Option<String> {
        anal.or_else(|| {
            self.st()
                .risk
                .as_ref()
                .and_then(|v| v.get("anal"))
                .filter(|v| v.truthy())
                .map(Val::py_str)
        })
        .or_else(|| newest_grid(&self.store()))
    }

    fn collected(&self) -> bool {
        !self.st().at.is_empty()
    }
}

/// 폼 짝(글자 그대로의 이름 · 값)
fn data<'a>(pairs: &[(&'a str, &str)]) -> Vec<(&'a str, String)> {
    pairs.iter().map(|(k, v)| (*k, (*v).to_owned())).collect()
}

/// `re.search(r"real_time_hazard_(\d{10})", url)` — 숫자는 ASCII 만(PORTING.md)
fn latest_anal(url: &str) -> Option<String> {
    let key = "real_time_hazard_";
    let mut from = 0;
    while let Some(i) = url[from..].find(key) {
        let at = from + i + key.len();
        let d: String = url[at..].chars().take(10).collect();
        if d.len() == 10 && d.bytes().all(|b| b.is_ascii_digit()) {
            return Some(d);
        }
        from = from + i + 1;
    }
    None
}

/// 파이썬 판 fetch_pred — 실황(0) · 예측(1)을 따로, 쪽마다.
async fn fetch_pred(c: &mut Client, cred: &Cred, fr: &str, to: &str) -> Result<Vec<Val>, String> {
    let mut out = Vec::new();
    for (ip, kind) in [("0", "실황"), ("1", "예측")] {
        let mut page = 1;
        loop {
            let j = c
                .post(
                    "/dgt/forecast/selectForecastList.do",
                    &[
                        ("isSearch", "Y".into()),
                        ("searchBtnType", "rltmList".into()),
                        ("pageIndex", page.to_string()),
                        ("rows", "500".into()),
                        ("searchDateType", "01".into()),
                        ("infoPeriod", ip.into()),
                        ("searchFrom", fr.into()),
                        ("searchTo", to.into()),
                        ("selectSidoCode", "48".into()),
                    ],
                    Some(cred),
                )
                .await?;
            let list = jget(&j, "forecastList")?;
            out.extend(parse::parse_pred(list, kind)?);
            let n = match list {
                Some(Val::List(l)) => l.len(),
                _ => 0,
            };
            if n < 500 || page >= 20 {
                break;
            }
            page += 1;
        }
    }
    Ok(out)
}

/// 파이썬 판 fetch_tanks — 한 시군(구)의 KLES 탱크 목록
async fn fetch_tanks(c: &mut Client, cred: &Cred, code: &str) -> Result<Vec<Val>, String> {
    let mut out: Vec<Val> = Vec::new();
    let mut page = 1;
    loop {
        let j = c
            .post(
                "/dgt/forecast/selectTankList.do",
                &[
                    ("keyword01", "48".into()),
                    ("keyword02", code.into()),
                    ("keyword03", String::new()),
                    ("rainInfo", "1".into()),
                    ("rainFrom", String::new()),
                    ("rainTo", String::new()),
                    ("st", String::new()),
                    ("st1", String::new()),
                    ("page", page.to_string()),
                    ("rows", "2000".into()),
                ],
                Some(cred),
            )
            .await?;
        let j = if j.truthy() { j } else { Val::Obj(Vec::new()) };
        let got = web::rows(jget(&j, "tankList")?)?;
        let n = got.len();
        for r in got {
            out.push(obj([
                (
                    "rainLttcId",
                    r.get("rainLttcId").cloned().unwrap_or(Val::Null),
                ),
                (
                    "modelDstrcId",
                    r.get("modelDstrcId").cloned().unwrap_or(Val::Null),
                ),
                (
                    "watchPndg",
                    r.get("watchPndg").cloned().unwrap_or(Val::Null),
                ),
                (
                    "wrnngPndg",
                    r.get("wrnngPndg").cloned().unwrap_or(Val::Null),
                ),
            ]));
        }
        let total = match parse::num(jget(&j, "totCnt")?)? {
            Some(Val::Int(s)) => s.parse::<f64>().unwrap_or(0.0),
            Some(Val::Float(f)) => f,
            _ => 0.0,
        };
        if n == 0 || out.len() as f64 >= total || page >= 20 {
            return Ok(out);
        }
        page += 1;
    }
}

/// 파이썬 판 zones_due — 30일 지났거나 기록을 못 읽으면 참
fn zones_due(saved: Option<&Val>, now: NaiveDateTime) -> bool {
    let Some(Val::Str(t)) = saved.and_then(|s| s.get("checked")) else {
        return true;
    };
    match fromisoformat(t) {
        Some(c) => now - c >= TimeDelta::days(ZONE_EVERY_D),
        None => true,
    }
}

/// `datetime.fromisoformat` 중 시간대 없는 흔한 꼴만 — 그 밖(시간대 · 다른 꼴)은 None(파이썬 판도 '때 됨')
fn fromisoformat(t: &str) -> Option<NaiveDateTime> {
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(d) = NaiveDateTime::parse_from_str(t, f) {
            return Some(d);
        }
    }
    chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// 파이썬 판 _zones_brief — 화면용
fn zones_brief(z: &Val) -> Result<Val, String> {
    let g = |k: &str| -> Result<Val, String> { Ok(jget(z, k)?.cloned().unwrap_or(Val::Null)) };
    let last = match g("log")? {
        v if !v.truthy() => Val::Null,
        Val::List(l) => l.first().cloned().unwrap_or(Val::Null),
        Val::Str(s) => Val::Str(s.chars().next().map(String::from).unwrap_or_default()),
        Val::Obj(_) => return Err("0".into()),
        v => return Err(format!("'{}' object is not subscriptable", v.type_name())),
    };
    Ok(obj([
        ("checked", g("checked")?),
        ("zones", g("zones")?),
        ("temp", g("temp")?),
        ("intro", g("intro")?),
        ("last_change", last),
    ]))
}

/// 파이썬 판 _risk_summary — 면적은 ㎢. top = 1 · 2등급 면적이 있는 시군(1등급 큰 순)
fn summary(anal: &str, area: &[(String, [f64; 5])], area_val: &Val) -> Val {
    let mut top: Vec<(&str, f64, f64)> = area
        .iter()
        .filter(|(n, v)| n != "경남" && (v[0] != 0.0 || v[1] != 0.0))
        .map(|(n, v)| (n.as_str(), v[0], v[1]))
        .collect();
    top.sort_by(|a, b| (-a.1).total_cmp(&-b.1).then((-a.2).total_cmp(&-b.2)));
    let gn = area
        .iter()
        .find(|(n, _)| n == "경남")
        .map_or(Val::Null, |(_, v)| {
            Val::List(v.iter().map(|x| Val::Float(*x)).collect())
        });
    let at = format!(
        "{}-{}-{} {}:00",
        py::slice(anal, 0, 4),
        py::slice(anal, 4, 6),
        py::slice(anal, 6, 8),
        py::from(anal, 8)
    );
    obj([
        ("anal", cpyjson::s(anal)),
        ("at", Val::Str(at)),
        ("unit", cpyjson::s("km2")),
        ("gn", gn),
        ("sigun", area_val.clone()),
        (
            "top",
            Val::List(
                top.into_iter()
                    .map(|(n, a, b)| {
                        obj([
                            ("sigun", cpyjson::s(n)),
                            ("g1", Val::Float(a)),
                            ("g2", Val::Float(b)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// `_save_u8` — gzip(6) 로 `.tmp` 에 쓰고 바꿔 넣는다(화면이 반쯤 쓴 파일을 읽지 않게)
fn save_u8(p: &Path, a: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = p.with_extension("tmp");
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
    enc.write_all(a)?;
    std::fs::write(&tmp, enc.finish()?)?;
    std::fs::rename(&tmp, p)
}

/// 파이썬 판 _prune — 파일 수정 시각이 (지금 - 둘 기간) 앞이면 지운다
fn prune(store: &Path, now: NaiveDateTime) {
    use chrono::TimeZone;
    let Ok(rd) = std::fs::read_dir(store) else {
        return;
    };
    let names: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok().map(|n| (n, e.path())))
        .collect();
    for (pre, suf, keep) in [
        ("raw_", ".png", TimeDelta::hours(KEEP_RAW_H)),
        ("grid_", ".u8.gz", TimeDelta::days(KEEP_GRID_D)),
        ("sub_", ".u8.gz", TimeDelta::days(KEEP_SUB_D)),
    ] {
        let Some(cut) = chrono::Local.from_local_datetime(&(now - keep)).earliest() else {
            continue;
        };
        let cut = std::time::UNIX_EPOCH
            + std::time::Duration::from_secs_f64(cut.timestamp_micros().max(0) as f64 / 1e6);
        for (n, p) in &names {
            if n.starts_with(pre) && n.ends_with(suf) && n.len() >= pre.len() + suf.len() {
                let old = std::fs::metadata(p)
                    .and_then(|m| m.modified())
                    .is_ok_and(|m| m < cut);
                if old {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

/// `sorted(STORE.glob("grid_*.u8.gz"))[-1].name[5:15]`
fn newest_grid(store: &Path) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(store)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("grid_") && n.ends_with(".u8.gz"))
        .collect();
    names.sort();
    names.last().map(|n| py::slice(n, 5, 15).to_owned())
}

/// 파이썬 `json.dumps(v, ensure_ascii=False, indent=1)`
fn dumps_indent1(v: &Val) -> String {
    fn go(v: &Val, depth: usize, out: &mut String) {
        let pad = |d: usize| format!("\n{}", " ".repeat(d));
        match v {
            Val::List(l) if !l.is_empty() => {
                out.push('[');
                for (i, x) in l.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&pad(depth + 1));
                    go(x, depth + 1, out);
                }
                out.push_str(&pad(depth));
                out.push(']');
            }
            Val::Obj(o) if !o.is_empty() => {
                out.push('{');
                for (i, (k, x)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&pad(depth + 1));
                    out.push_str(&Val::Str(k.clone()).dumps());
                    out.push_str(": ");
                    go(x, depth + 1, out);
                }
                out.push_str(&pad(depth));
                out.push('}');
            }
            x => out.push_str(&x.dumps()),
        }
    }
    let mut s = String::new();
    go(v, 0, &mut s);
    s
}

// ── 경로 ────────────────────────────────────────────────────────────

/// `GET /api/sansatai` — 첫 요청이 스케줄러보다 먼저 오면 그 자리에서 한 번 받는다(파이썬 판처럼).
pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let Some(s) = SWITCH.get().cloned() else {
        return proxy::send(&app.up, peer, req).await;
    };
    if !ported::allowed(&app, req.method().clone(), req.headers().clone()).await {
        return proxy::send(&app.up, peer, req).await;
    }
    if !s.collected() {
        s.run().await;
    }
    let st = tokio::task::spawn_blocking(move || s.status()).await;
    match st {
        Ok(Ok(v)) => live::respond(&v),
        _ => live::respond(&Val::Float(f64::NAN)), // 파이썬 판도 500(잡지 않는 예외)
    }
}

/// risk.png 쿼리 — FastAPI 가 같은 값으로 읽을 것이 분명한 꼴만(아니면 None → 파이썬 판이 422 등을 낸다)
/// 그릴 등급은 `g=1,2,3`(낱낱이 고른 것) 또는 옛 `max=3`(1~3) — 둘 다 주면 애매해 받지 않는다.
struct PngQ {
    anal: Option<String>,
    keep: risk::GradeSet,
    scale: usize,
    res: usize,
    raw: bool,
}

fn png_query(q: Option<&str>) -> Option<PngQ> {
    let small = |k: &str, lo: usize, hi: usize, def: usize| -> Option<usize> {
        match query_one(q, k)? {
            None => Some(def),
            Some(v) => {
                let n = crate::pyval::plain_int(&v)?;
                (n >= lo as i64 && n <= hi as i64).then_some(n as usize)
            }
        }
    };
    let anal = match query_one(q, "anal")? {
        None => None,
        Some(a) if a.len() == 10 && a.bytes().all(|b| b.is_ascii_digit()) => Some(a),
        Some(_) => return None,
    };
    let raw = match query_one(q, "raw")?.as_deref() {
        None | Some("0" | "false") => false,
        Some("1" | "true") => true,
        Some(_) => return None,
    };
    let res = small("res", 100, 500, 100)?;
    if res != 100 && res != 500 {
        return None;
    }
    let keep = match (query_one(q, "g")?, query_one(q, "max")?) {
        (Some(_), Some(_)) => return None,
        (Some(g), None) => risk::GradeSet::parse(&g)?,
        (None, _) => risk::GradeSet::upto(small("max", 1, 5, 5)? as u8),
    };
    Some(PngQ {
        anal,
        keep,
        scale: small("scale", 1, 8, 1)?,
        res,
        raw,
    })
}

fn detail(code: StatusCode, msg: &str) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({"detail": msg}).to_string(),
    )
        .into_response()
}

/// `GET /api/sansatai/risk.png` — 칸 지도 → 투명 PNG(풀어 낸 픽셀이 파이썬 판과 같다) · raw=1 은 원본 파일 그대로.
pub async fn risk_png(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let Some(s) = SWITCH.get().cloned() else {
        return proxy::send(&app.up, peer, req).await;
    };
    let Some(q) = png_query(query.as_deref()) else {
        return proxy::send(&app.up, peer, req).await;
    };
    let anal = s.pick_anal(q.anal.clone());
    let store = s.store();
    ported::read(app, peer, req, move |_, _| {
        let Some(anal) = anal else {
            return Ok(Some(detail(
                StatusCode::NOT_FOUND,
                if q.raw {
                    "원본 그림이 없다(하루만 둔다)"
                } else {
                    "위험도 칸 지도가 아직 없다"
                },
            )));
        };
        let cache = [(header::CACHE_CONTROL, "public, max-age=600")];
        if q.raw {
            let p = store.join(format!("raw_{anal}.png"));
            return Ok(Some(match std::fs::read(&p) {
                Ok(b) => (cache, [(header::CONTENT_TYPE, "image/png")], b).into_response(),
                Err(_) => detail(StatusCode::NOT_FOUND, "원본 그림이 없다(하루만 둔다)"),
            }));
        }
        let name = if q.res == 100 { "sub" } else { "grid" };
        let p = store.join(format!("{name}_{anal}.u8.gz"));
        let Ok(gz) = std::fs::read(&p) else {
            return Ok(Some(detail(
                StatusCode::NOT_FOUND,
                "위험도 칸 지도가 아직 없다",
            )));
        };
        let b = &crate::gridnum::GEO.hr;
        let k = if q.res == 100 { risk::SUB } else { 1 };
        let (w, h) = (b.w * k, b.h * k);
        let mut cells = Vec::new();
        // 크기가 맞지 않거나 풀 수 없으면 파이썬 판도 500(reshape · gzip 오류)
        let ok = flate2::read::MultiGzDecoder::new(gz.as_slice())
            .take((w * h + 1) as u64)
            .read_to_end(&mut cells)
            .is_ok()
            && cells.len() == w * h;
        if !ok {
            return Ok(Some(live::respond(&Val::Float(f64::NAN))));
        }
        let png = risk::cells_png(&cells, w, h, q.keep, q.scale).map_err(anyhow::Error::msg)?;
        let mut res = (cache, [(header::CONTENT_TYPE, "image/png")], png).into_response();
        if let Ok(v) = header::HeaderValue::from_str(&anal) {
            res.headers_mut().insert("x-anal", v);
        }
        Ok(Some(res))
    })
    .await
}

/// `GET /api/sansatai/at?lat=35.2&lon=128.1[&r=300]` — 받아 둔 최신 산림청 원본 등급(0.001°)에서 그 자리 등급과 둘레 r m(0~1000, 기본 300) 안
/// 등급별 픽셀 수(상황판단 창 지구 '지역 여건'). 1 등급이 가장 위험. 등급 그림이 없으면 404 — 지어내지 않는다.
pub async fn risk_at(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let Some(s) = SWITCH.get().cloned() else {
        return detail(StatusCode::SERVICE_UNAVAILABLE, "산사태 수집이 꺼져 있다");
    };
    let Some((lat, lon, r)) = at_query(query.as_deref()) else {
        return detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "lat · lon 은 경위도(경남 상자 안), r 은 0~1000m",
        );
    };
    let anal = s.pick_anal(None);
    let store = s.store();
    ported::read(app, peer, req, move |_, _| {
        let Some(anal) = anal else {
            return Ok(Some(detail(
                StatusCode::NOT_FOUND,
                "받아 둔 산림청 위험도가 아직 없다",
            )));
        };
        let Some(g) = crate::reportdata::slide_grades(&store, &anal).map_err(anyhow::Error::msg)?
        else {
            return Ok(Some(detail(
                StatusCode::NOT_FOUND,
                "원본 그림이 없다(하루만 둔다)",
            )));
        };
        let Some(a) = risk::around(&g, lat, lon, r) else {
            return Ok(Some(detail(
                StatusCode::NOT_FOUND,
                "그 자리는 산림청 등급 그림 밖이다",
            )));
        };
        Ok(Some(ported::json(&serde_json::json!({
            "anal": anal, "r": r, "at": a.at, "worst": a.worst(), "n": a.n,
        }))))
    })
    .await
}

fn at_query(q: Option<&str>) -> Option<(f64, f64, f64)> {
    let num = |k: &str| -> Option<Option<f64>> {
        Some(match query_one(q, k)? {
            None => None,
            Some(v) => Some(v.trim().parse::<f64>().ok().filter(|f| f.is_finite())?),
        })
    };
    let (Some(lat), Some(lon)) = (num("lat")?, num("lon")?) else {
        return None;
    };
    let r = num("r")?.unwrap_or(300.0);
    let ok = (risk::BBOX[1]..risk::BBOX[3]).contains(&lat)
        && (risk::BBOX[0]..risk::BBOX[2]).contains(&lon)
        && (0.0..=1000.0).contains(&r);
    ok.then_some((lat, lon, r))
}

/// 켠다(watch::start).
pub fn start(
    get: &impl Fn(&str) -> Option<String>,
    db: Option<&Db>,
    writes: bool,
) -> anyhow::Result<bool> {
    let Some(s) = Sansatai::new(get, db.cloned(), writes)? else {
        tracing::info!(
            "산사태정보시스템 스위치 꺼짐 — /api/sansatai · risk.png 는 파이썬 판으로 넘긴다"
        );
        return Ok(false);
    };
    tracing::warn!(
        login = s.cred.is_some(),
        "산사태정보시스템 스위치 켜짐(GN_SANSATAI=1, 갈아타기 전용) — /api/sansatai · risk.png 를 Rust 가 답하고 cache/sansatai · DB 를 쓴다, 파이썬 판은 SKIP_COLLECT=sansatai"
    );
    let live = s.live;
    let s = Arc::new(s);
    let _ = SWITCH.set(s.clone());
    s.start();
    Ok(live)
}

#[cfg(test)]
mod tests;
