//! 지하차도 침수 위험 경보 — 파이썬 판 app/its.py(run · parse · status). `/api/river` 의 `road`.
//!
//! **기본은 꺼짐, 켜는 것은 갈아타기 때만.** 국가교통정보센터 API 는 **월 1000건**(파이썬 판 950에서 멈춤)이고 호출 수를
//! DB 설정 `its_calls` 로 센다. 파이썬 판과 나란히 켜면 호우특보 중 호출이 두 배가 되어 한도를 같이 깎으므로,
//! 이 스위치는 파이썬 판 ITS 를 끈 뒤(그 판 키 파일에서 ITS_KEY 를 지운 뒤)에만 켠다(PORTING.md 'ITS').
//! 그래서 `GN_ITS=1` 은 `GN_ITS_CUTOVER=1` · `GN_WRITE=1` · 키 · 주소가 다 있어야 뜬다 — 하나라도 없으면 **뜨지 않는다**.
//! - `GN_ITS_URL` — loopback 만. 진짜 주소는 `GN_ITS_LIVE=1` 과 글자 그대로의 [`LIVE_URL`].
//! - `GN_ITS_KEY` — 파이썬 판 ITS_KEY(환경변수로만).
//!
//! 꺼져 있으면 `/api/river` 의 `road` 는 파이썬 판의 것(river.rs).

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError},
};

use anyhow::{Context, bail};
use chrono::{NaiveDateTime, TimeDelta};

use crate::{
    cpyjson::{Val, obj},
    db::Db,
    live::{self, dget, py_eq, str_or_blank, unsupported},
    py,
};

/// 진짜 주소 — 파이썬 판 its.URL. `GN_ITS_LIVE=1` 일 때 이 글자 그대로만.
pub const LIVE_URL: &str = "https://openapi.its.go.kr:9443/disasterInfo";
/// 월 1000건 — 시험 호출 몫을 남기고 멈춘다
const STOP_AT: i64 = 950;
const SIGUN: [&str; 20] = [
    "창원", "마산", "진해", "진주", "통영", "사천", "김해", "밀양", "거제", "양산", "의령", "함안",
    "창녕", "고성", "남해", "하동", "산청", "함양", "거창", "합천",
];
/// 파이썬 판 스케줄러 — 15분마다(첫 수집도 15분 뒤)
const EVERY: u64 = 900;
/// 특보를 오래 확인하지 못한 동안 부르는 간격(분)
const LATE_EVERY: i64 = 60;

/// 표준노드링크 경남 링크(파이썬 판 data/geo/gn_links.json.gz 사본 — 시험이 원본과 견준다)
const LINKS_GZ: &[u8] = include_bytes!("../data/geo/gn_links.json.gz");

pub static SWITCH: OnceLock<Arc<Its>> = OnceLock::new();

/// 파이썬 판 its.gn_links — 링크 번호 → 칸 × 50 정수 x, y, x, y …
static LINKS: LazyLock<HashMap<String, Vec<i64>>> = LazyLock::new(|| match load_links(LINKS_GZ) {
    Ok(m) => m,
    Err(e) => {
        tracing::warn!(error = %e, "링크 선 파일을 못 읽었다");
        HashMap::new()
    }
});

fn load_links(gz: &[u8]) -> anyhow::Result<HashMap<String, Vec<i64>>> {
    use std::io::Read;
    let mut s = String::new();
    flate2::read::GzDecoder::new(gz).read_to_string(&mut s)?;
    let pk: serde_json::Value = serde_json::from_str(&s)?;
    let (Some(ids), Some(xys)) = (pk["id"].as_array(), pk["xy"].as_array()) else {
        bail!("id · xy 없음");
    };
    let mut n: i64 = 0;
    let mut out = HashMap::new();
    for (d, v) in ids.iter().zip(xys) {
        n += d.as_i64().context("id 가 정수 아님")?;
        let mut v: Vec<i64> = v
            .as_array()
            .context("xy 가 목록 아님")?
            .iter()
            .map(|x| x.as_i64().context("좌표가 정수 아님"))
            .collect::<Result<_, _>>()?;
        for i in 2..v.len() {
            v[i] += v[i - 2];
        }
        out.insert(n.to_string(), v);
    }
    Ok(out)
}

/// 파이썬 판 its.link_lines — 경남 링크 번호 → 칸 좌표 선(모르는 번호는 뺀다)
fn link_lines(ids: &[Val]) -> Val {
    Val::List(
        ids.iter()
            .filter_map(|k| match k {
                Val::Str(k) => LINKS.get(k).filter(|v| !v.is_empty()),
                _ => None,
            })
            .map(|v| {
                Val::List(
                    v.chunks(2)
                        .map(|p| {
                            Val::List(p.iter().map(|x| Val::Float(*x as f64 / 50.0)).collect())
                        })
                        .collect(),
                )
            })
            .collect(),
    )
}

struct Live {
    at: Option<String>,
    err: Option<String>,
    rows: Vec<Val>,
    /// 마지막으로 부른 때(실패도) — 특보를 모를 때 한 시간에 한 번으로 줄인다
    tried: Option<NaiveDateTime>,
}

pub struct Its {
    url: String,
    key: String,
    verify: bool,
    every: Option<u64>,
    db: Db,
    run: tokio::sync::Mutex<()>,
    state: Mutex<Live>,
}

impl Its {
    pub fn new(
        get: &impl Fn(&str) -> Option<String>,
        db: Option<Db>,
        writes: bool,
    ) -> anyhow::Result<Option<Self>> {
        let Some(c) = live::conf(get, "ITS", LIVE_URL, db.is_some())? else {
            return Ok(None);
        };
        if !c.cutover || !writes {
            bail!(
                "GN_ITS=1 은 갈아타기 전용 — GN_ITS_CUTOVER=1 과 GN_WRITE=1 이 같이 있어야 한다(월 1000건 한도를 DB its_calls 로 파이썬 판과 같이 센다). \
                 파이썬 판 ITS(ITS_KEY)를 먼저 끈다 — PORTING.md 'ITS'"
            );
        }
        let key = live::key(get, "GN_ITS_KEY")?
            .context("GN_ITS=1 인데 GN_ITS_KEY 가 없다 — 키 파일은 읽지 않는다")?;
        let Some(db) = db else {
            bail!("GN_ITS=1 인데 GN_STATE 가 없다")
        };
        Ok(Some(Self {
            url: c.url,
            key,
            verify: c.verify,
            every: c.every,
            db,
            run: tokio::sync::Mutex::new(()),
            state: Mutex::new(Live {
                at: None,
                err: None,
                rows: Vec::new(),
                tried: None,
            }),
        }))
    }

    pub fn start(self: &Arc<Self>) {
        let every = self.every.unwrap_or(EVERY);
        if every == 0 {
            tracing::warn!("ITS 스케줄러 끔(GN_ITS_EVERY=0) — 시험 문으로만");
            return;
        }
        let r = self.clone();
        live::schedule("its", self.db.clone(), every, every, move || {
            let r = r.clone();
            async move { r.run().await }
        });
    }

    fn set(&self, f: impl FnOnce(&mut Live)) {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// 파이썬 판 its.run — 호우특보가 없으면 부르지 않는다. 호출 수는 부르기 **전에** 올린다(실패도 한도에 든다).
    /// 특보를 오래 확인하지 못했으면 마지막 특보가 무엇이든 한 시간에 한 번([`turn`]) — '없음' 을 믿고 멈추지도, 옛 호우로 달 한도를 다 쓰지도 않는다.
    pub async fn run(&self) {
        let _one = self.run.lock().await;
        let now = live::now();
        let db = self.db.clone();
        let ym = now.format("%Y%m").to_string();
        let ym2 = ym.clone();
        let tried = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .tried;
        // 특보 · 호출 수 읽고, 부를 차례면 수+1 을 적는다 — 파이썬 판이 예외를 낼 꼴이면 아무것도 바꾸지 않는다(그 판 run 도 예외로 끝난다)
        let plan = tokio::task::spawn_blocking(move || -> anyhow::Result<Plan> {
            let con = db.open()?;
            if let Some(p) = turn(&con, tried, now)? {
                return Ok(p);
            }
            let n = live::calls_int(&live::calls_raw(&con, "its_calls", "ym", &ym2)?)?;
            if n >= STOP_AT {
                return Ok(Plan::Stop(n));
            }
            live::put_calls(&db.open_rw()?, "its_calls", "ym", &ym2, n + 1)?;
            Ok(Plan::Call)
        })
        .await;
        match plan {
            Ok(Ok(Plan::Quiet)) => self.set(|l| {
                l.rows.clear();
                l.err = None;
            }),
            Ok(Ok(Plan::Wait)) => {}
            Ok(Ok(Plan::Stop(n))) => {
                self.set(|l| l.err = Some(format!("이번 달 {n}건 — 다음 달까지 멈춤")))
            }
            Ok(Ok(Plan::Call)) => {
                self.set(|l| l.tried = Some(now));
                match self.fetch(now).await {
                    Ok(rows) => self.set(|l| {
                        l.at = Some(live::iso(now));
                        l.err = None;
                        l.rows = rows;
                    }),
                    Err(e) => {
                        let err = live::err_text(&e, &self.key, 160);
                        tracing::warn!(err = %err, "재난상황정보 수집 실패");
                        self.set(|l| l.err = Some(err));
                    }
                }
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "ITS — 파이썬 판이 예외를 낼 꼴이라 이번 수집을 건너뛴다")
            }
            Err(e) => tracing::warn!(error = %e, "ITS — 수집 준비 실패"),
        }
    }

    async fn fetch(&self, now: NaiveDateTime) -> Result<Vec<Val>, String> {
        let cli = live::client(30, self.verify)?;
        let q = live::query(&[
            ("apiKey", &self.key),
            ("category", "D"),
            ("eventType", "D03,D04"),
            ("getType", "json"),
            (
                "startDate",
                &(now - TimeDelta::days(1)).format("%Y%m%d").to_string(),
            ),
            ("endDate", &now.format("%Y%m%d").to_string()),
        ]);
        let j = live::get_json(&cli, &format!("{}?{q}", self.url))
            .await
            .map_err(live::Fetch::text)?;
        drop(cli);
        let h = match dget(&j, "header")? {
            Some(h) if h.truthy() => Some(h),
            _ => None,
        };
        let code = match h {
            Some(h) => dget(h, "resultCode")?.cloned(),
            None => None,
        };
        if !code
            .as_ref()
            .is_some_and(|c| py_eq(c, &Val::Int("0".into())))
        {
            let msg = h
                .and_then(|h| h.get("resultMsg"))
                .map_or("None".into(), Val::py_str);
            return Err(msg);
        }
        parse(&j, now)
    }

    /// 파이썬 판 its.status() — `{on, active, calls, at, err, rows(+lines)}`. 파이썬 판이 예외를 낼 꼴이면 Err(넘긴다).
    pub fn status(&self, con: &rusqlite::Connection) -> anyhow::Result<Val> {
        let active = live::hoou(con)?;
        let late = live::alert_late(con, live::now());
        let calls = live::calls_raw(
            con,
            "its_calls",
            "ym",
            &live::now().format("%Y%m").to_string(),
        )?;
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let rows: Vec<Val> = st
            .rows
            .iter()
            .map(|r| {
                let mut o = match r {
                    Val::Obj(o) => o.clone(),
                    _ => Vec::new(),
                };
                let ids = match r.get("ids") {
                    Some(Val::List(l)) => l.clone(),
                    _ => Vec::new(),
                };
                o.push(("lines".into(), link_lines(&ids)));
                Val::Obj(o)
            })
            .collect();
        let opt = |s: &Option<String>| s.clone().map_or(Val::Null, Val::Str);
        let mut out = vec![
            ("on".to_owned(), Val::Bool(true)),
            ("active".to_owned(), Val::Bool(active)),
            ("calls".to_owned(), calls),
            ("at".to_owned(), opt(&st.at)),
            ("err".to_owned(), opt(&st.err)),
            ("rows".to_owned(), Val::List(rows)),
        ];
        // 특보를 못 받고 있을 때만 붙는다 — '호우특보 때만 확인' · '경보 없음' 이라고 말할 수 없다
        if let Some(t) = late {
            out.push(("late".to_owned(), Val::Str(t)));
        }
        Ok(Val::Obj(out))
    }

    /// `/api/river` 의 road — 못 만들면 None(넘긴다).
    pub async fn status_async(self: &Arc<Self>) -> Option<Val> {
        let me = self.clone();
        let job = tokio::task::spawn_blocking(move || me.status(&me.db.open()?)).await;
        match job {
            Ok(Ok(v)) => Some(v),
            Ok(Err(e)) => {
                tracing::info!(error = %e, "ITS 상태를 장담 못 해 /api/river 를 파이썬 판으로 넘긴다");
                None
            }
            Err(_) => None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Plan {
    Quiet,
    /// 특보를 모르는 동안 — 아직 한 시간이 지나지 않았다(받아 둔 것은 그대로)
    Wait,
    Stop(i64),
    Call,
}

/// 지금 부를 차례가 아니면 그 까닭(Quiet · Wait), 부를 차례면 None
fn turn(
    con: &rusqlite::Connection,
    tried: Option<NaiveDateTime>,
    now: NaiveDateTime,
) -> anyhow::Result<Option<Plan>> {
    if live::alert_late(con, now).is_some() {
        let soon = tried.is_some_and(|t| now - t < TimeDelta::minutes(LATE_EVERY - 1));
        return Ok(soon.then_some(Plan::Wait));
    }
    Ok((!live::hoou(con)?).then_some(Plan::Quiet))
}

/// `re.sub(r"^.*\]|호우경보", "", s)` — 첫 줄의 마지막 `]` 까지(맨 앞에서만), 그리고 '호우경보' 모두.
fn clean_name(s: &str) -> String {
    let first = s.split('\n').next().unwrap_or("");
    let rest = match first.rfind(']') {
        Some(i) => &s[i + 1..],
        None => s,
    };
    rest.replace("호우경보", "")
}

/// 파이썬 판 its.parse — 응답 → 지금 걸린 경남 침수 위험 경보(시작 시각 새것부터).
fn parse(j: &Val, now: NaiveDateTime) -> Result<Vec<Val>, String> {
    let body = match dget(j, "body")? {
        Some(b) if b.truthy() => Some(b),
        _ => None,
    };
    let items = match body {
        Some(b) => dget(b, "items")?.filter(|v| v.truthy()),
        None => None,
    };
    let list: Vec<Val> = match items {
        None => Vec::new(),
        Some(Val::List(l)) => l.clone(),
        Some(Val::Obj(o)) => o.iter().map(|(k, _)| Val::Str(k.clone())).collect(),
        Some(Val::Str(s)) => s.chars().map(|c| Val::Str(c.to_string())).collect(),
        Some(v) => return Err(format!("'{}' object is not iterable", v.type_name())),
    };
    let stamp = now.format("%Y%m%d%H%M").to_string();
    let mut out: Vec<(String, Val)> = Vec::new();
    for x in &list {
        let soc = str_or_blank(dget(x, "socName")?)?;
        let name = py::strip(&clean_name(&soc)).to_owned();
        let links_s = str_or_blank(x.get("linkId"))?;
        let links: Vec<&str> = links_s.split(',').filter(|k| !k.is_empty()).collect();
        let end = match x.get("endDate") {
            Some(v) if v.truthy() => v.clone(),
            _ => Val::Str("-".into()),
        };
        let gn =
            SIGUN.iter().any(|s| name.contains(s)) || links.iter().any(|k| LINKS.contains_key(*k));
        let ev = x.get("eventType");
        let kind_ok = matches!(ev, Some(Val::Str(e)) if e == "D03" || e == "D04");
        if !(kind_ok && gn) {
            continue;
        }
        let live_now = match &end {
            Val::Str(e) if e == "-" => true,
            Val::Str(e) => py::head(e, 12) > stamp.as_str(),
            _ => return Err(unsupported("endDate 가 글 아님")),
        };
        if !live_now {
            continue;
        }
        let at = py::head(&str_or_blank(x.get("startDate"))?, 12).to_owned();
        let ids: Vec<Val> = links
            .iter()
            .filter(|k| LINKS.contains_key(**k))
            .map(|k| Val::Str((*k).into()))
            .collect();
        out.push((
            at.clone(),
            obj([
                (
                    "name",
                    Val::Str(if name.is_empty() {
                        "지역 이름 없음".into()
                    } else {
                        name
                    }),
                ),
                ("type", ev.cloned().unwrap_or(Val::Null)),
                ("at", Val::Str(at)),
                ("links", Val::Int(links.len().to_string())),
                ("ids", Val::List(ids)),
            ]),
        ));
    }
    // sorted(key=at, reverse=True) — 같은 시각은 들어온 차례
    out.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(out.into_iter().map(|(_, v)| v).collect())
}

#[cfg(test)]
mod tests;
