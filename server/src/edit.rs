//! 계정 밖 쓰기 — 파이썬 판 main.py 의 api_prefs_put · api_prefs_default · api_posts_add · api_posts_put ·
//! api_ai_decisions_post · api_ai_decisions_del · api_settings_retention · api_settings_qpf(+ posts.py ·
//! maint.put_cfg · db.put_setting). 쓰기 스위치가 켜졌을 때만 `write.rs` 가 부른다.
//!
//! 세 단계: `parse`(본문만 — 파이썬 표기가 필요한 값이면 None), `prepare`(저장된 설정과 합치기 — 읽기만),
//! `run`(로그인 판단 · 반복 제한을 지난 뒤 쓰기). 앞 두 단계가 None 이면 아무것도 안 하고 파이썬 판으로 넘긴다.

use chrono::Local;
use rusqlite::{Connection, types::Value as Sql};
use serde_json::{Value, json};

use crate::{
    ai::decision_rows,
    clock,
    layers::post_rows,
    pyjson::{Dict, PyVal, dumps, get, head, loads, py_int, set, str_or_empty, strip},
    setting::{self, Stored},
    write::{Out, Route, Who, detail, internal, ok},
};
use axum::response::IntoResponse;

const VIEW_SKIP: &str = "gn-ct-pin";
const POST_STATUS: [&str; 4] = ["open", "doing", "done", "no"];
const ACTS: [&str; 5] = [
    "통제 지시",
    "사전대피 권고",
    "대피명령 요청",
    "보류",
    "메모",
];
const DAY_CHOICES: [i64; 7] = [3, 7, 14, 30, 60, 90, 0];
/// (이름, 고를 수 있는 값, 파이썬 tuple 표기)
const QPF_ALLOWED: [(&str, &[i64], &str); 4] = [
    ("step", &[10, 20, 30], "(10, 20, 30)"),
    ("ahead", &[180, 240, 300, 360], "(180, 240, 300, 360)"),
    ("size", &[600, 900, 1200, 1800], "(600, 900, 1200, 1800)"),
    ("keep", &[1, 2, 3, 4, 5, 6], "(1, 2, 3, 4, 5, 6)"),
];

/// 파이썬 판 main.COLLECTORS 차례
const COLLECTORS: [&str; 12] = [
    "rain", "forecast", "minute", "alerts", "qpf", "bangjae", "short", "grid", "odam", "tide",
    "snow", "prefetch",
];
/// 파이썬 판 config.INTERVALS
const INTERVALS: [(&str, i64); 12] = [
    ("alerts", 60),
    ("rain", 600),
    ("minute", 60),
    ("forecast", 600),
    ("qpf", 60),
    ("bangjae", 600),
    ("short", 600),
    ("grid", 600),
    ("odam", 600),
    ("snow", 600),
    ("prefetch", 600),
    ("tide", 600),
];

/// 처리기가 낼 오류(상태, 글) 또는 값.
type Checked<T> = Result<T, (u16, String)>;

fn err<T>(code: u16, msg: &str) -> Checked<T> {
    Err((code, msg.to_owned()))
}

pub enum Args {
    Prefs {
        at: Option<String>,
        data: Checked<Dict>,
    },
    PrefsDefault {
        data: Option<Checked<Dict>>,
    },
    PostAdd {
        kind: String,
        title: String,
        body: String,
        popup: bool,
    },
    PostPut {
        id: i64,
        sets: Checked<Vec<(&'static str, Sql)>>,
    },
    DecisionAdd(Checked<Decision>),
    DecisionDel(i64),
    Retention {
        body: Retention,
        merged: Option<Dict>,
    },
    Qpf {
        body: Checked<Vec<(&'static str, i64)>>,
        merged: Option<Dict>,
    },
    /// 지도 판 설정 — `prepare` 가 저장된 설정 · 지금 시각으로 다 셈한다(mapset.rs)
    Map {
        body: Dict,
        cur: Option<Checked<Dict>>,
    },
    /// AI 할 일 적용 — (글, 했나) 들. `prepare` 가 저장된 task_done 에 얹은 값을 만든다
    Task {
        tasks: Checked<Vec<(String, bool)>>,
        cur: Option<Dict>,
    },
    /// 수집 주기(api_settings_intervals) — `prepare` 가 저장된 것과 합치고 쓴 뒤의 답까지 셈한다
    Intervals {
        body: Vec<(&'static str, i64)>,
        merged: Option<(Dict, Value)>,
    },
    /// 절약 모드(api_saver_put) — min 이 int() 오류면 400
    Saver {
        on: Option<bool>,
        alerts: Option<bool>,
        min: Option<Checked<i64>>,
        merged: Option<(Dict, Value)>,
    },
    /// 도 · 시군 단계 바꾸기(api_ai_sigunstage_put) — 위키 스위치(판정값)도 있어야
    Stage {
        sigun: String,
        stage: Option<String>,
        plan: Option<crate::wiki::StagePlan>,
    },
    /// 위키 고치기 요청 — `prepare` 가 위키 목록 · 지금 글로 갈래를 정한다(wiki.rs)
    Note {
        name: String,
        base: String,
        text: String,
        plan: Option<crate::wiki::NotePlan>,
    },
}

pub struct Decision {
    sigun_raw: String,
    cols: [Option<String>; 6],
    act: String,
    pct: Option<i64>,
}

#[derive(Default)]
pub struct Retention {
    obs_days: Option<i64>,
    log_days: Option<i64>,
    auto: Option<bool>,
}

/// main._view_clean — 화면 기억 중 gn-* 만, 값은 `str(v)[:20000]`. 파이썬 표기가 필요한 값이면 None.
fn view_clean(d: Option<&PyVal>) -> Option<Checked<Dict>> {
    let Some(PyVal::Dict(d)) = d else {
        return Some(err(400, "data"));
    };
    let mut out: Dict = Vec::new();
    for (k, v) in d {
        if k.starts_with("gn-") && k.chars().count() <= 40 && k != VIEW_SKIP {
            set(
                &mut out,
                k,
                PyVal::Str(head(&v.py_str()?, 20000).to_owned()),
            );
        }
    }
    let size = dumps(&PyVal::Dict(out.clone()))?.chars().count();
    Some(if size > 200_000 {
        err(413, "화면 기억이 너무 크다")
    } else {
        Ok(out)
    })
}

/// 파이썬 `str(d.get(k) or "").strip()[:n] or None`
fn short(d: &Dict, k: &str, n: usize) -> Option<Option<String>> {
    let s = str_or_empty(get(d, k))?;
    let s = head(strip(&s), n);
    Some((!s.is_empty()).then(|| s.to_owned()))
}

fn decision(d: &Dict) -> Option<Checked<Decision>> {
    let sigun = get(d, "sigun");
    let act = get(d, "act")
        .and_then(PyVal::as_str)
        .filter(|a| ACTS.contains(a));
    let (Some(sigun), Some(act)) = (sigun.filter(|s| s.truthy()), act) else {
        return Some(err(
            400,
            &format!("sigun 과 act({}) 가 필요하다", ACTS.join(" · ")),
        ));
    };
    // 글 아닌 시군은 목록 질의 · 비교 모양이 애매하다
    let sigun_raw = sigun.as_str()?.to_owned();
    let pct = match get(d, "pct") {
        Some(PyVal::Bool(b)) => Some(i64::from(*b)),
        Some(PyVal::Int(i)) => Some(*i),
        Some(f @ PyVal::Float(_)) => Some(py_int(f).ok()??),
        _ => None,
    };
    let cols = [
        short(d, "sigun", 10)?,
        short(d, "emd", 20)?,
        short(d, "fam", 10)?,
        short(d, "stage", 10)?,
        short(d, "eta", 20)?,
        short(d, "note", 300)?,
    ];
    // 빈 시군(공백뿐)은 NOT NULL 에 걸려 파이썬 판이 500
    cols[0].as_ref()?;
    Some(Ok(Decision {
        sigun_raw,
        cols,
        act: act.to_owned(),
        pct,
    }))
}

impl Args {
    pub fn parse(route: Route, d: &Dict) -> Option<Self> {
        Some(match route {
            Route::Prefs => {
                let at = match get(d, "at") {
                    Some(v) if v.truthy() => Some(head(&v.py_str()?, 32).to_owned()),
                    _ => None,
                };
                Self::Prefs {
                    at,
                    data: view_clean(get(d, "data"))?,
                }
            }
            Route::PrefsDefault => Self::PrefsDefault {
                data: match get(d, "data") {
                    None | Some(PyVal::Null) => None,
                    v => Some(view_clean(v)?),
                },
            },
            Route::PostAdd => Self::PostAdd {
                kind: match get(d, "kind") {
                    Some(v) if v.truthy() => v.py_str()?,
                    _ => "request".into(),
                },
                title: str_or_empty(get(d, "title"))?,
                body: str_or_empty(get(d, "body"))?,
                popup: get(d, "popup").is_some_and(PyVal::truthy),
            },
            Route::PostPut(id) => Self::PostPut {
                id,
                sets: post_sets(d)?,
            },
            Route::DecisionAdd => Self::DecisionAdd(decision(d)?),
            Route::Retention => {
                // int() 오류(None → TypeError 500, 'abc' → ValueError 글)는 파이썬 판이 낸다
                let int = |k| match get(d, k) {
                    None => Some(None),
                    Some(v) => py_int(v).ok().flatten().map(Some),
                };
                Self::Retention {
                    body: Retention {
                        obs_days: int("obs_days")?,
                        log_days: int("log_days")?,
                        auto: get(d, "auto").map(PyVal::truthy),
                    },
                    merged: None,
                }
            }
            Route::Qpf => {
                let mut got = Vec::new();
                let mut first_err = None;
                for (k, ok_vals, shown) in QPF_ALLOWED {
                    let Some(v) = get(d, k) else { continue };
                    match py_int(v) {
                        Ok(None) => return None,
                        Err(()) => {
                            first_err.get_or_insert((400, format!("{k}: 숫자가 아니다")));
                        }
                        Ok(Some(n)) if !ok_vals.contains(&n) => {
                            first_err
                                .get_or_insert((400, format!("{k}: {shown} 중 하나여야 한다")));
                        }
                        Ok(Some(n)) => got.push((k, n)),
                    }
                }
                Self::Qpf {
                    body: first_err.map_or(Ok(got), Err),
                    merged: None,
                }
            }
            Route::Intervals => {
                // int() 가 오류(500)거나 애매한 값이면 넘긴다
                let mut body = Vec::new();
                for k in COLLECTORS {
                    if let Some(v) = get(d, k) {
                        body.push((k, py_int(v).ok()??.clamp(30, 3600)));
                    }
                }
                Self::Intervals { body, merged: None }
            }
            Route::Saver => Self::Saver {
                on: get(d, "on").map(PyVal::truthy),
                alerts: get(d, "alerts").map(PyVal::truthy),
                min: match get(d, "min").map(py_int) {
                    None => None,
                    Some(Ok(Some(n))) => Some(Ok(n.clamp(1, 60))),
                    Some(Ok(None)) => return None,
                    // TypeError · ValueError — 파이썬 판이 잡아 400
                    Some(Err(())) => Some(err(400, "min: 1~60 분 숫자")),
                },
                merged: None,
            },
            Route::SigunStage => {
                // str(body.get("sigun") or "") · body.get("stage") or None — 글 아닌 참값은 파이썬 표기가 필요하다
                let text = |k| match get(d, k) {
                    Some(v) if v.truthy() => v.as_str().map(|s| Some(s.to_owned())),
                    _ => Some(None),
                };
                Self::Stage {
                    sigun: text("sigun")?.unwrap_or_default(),
                    stage: text("stage")?,
                    plan: None,
                }
            }
            Route::MapPut => Self::Map {
                body: d.clone(),
                cur: None,
            },
            Route::AiTask => Self::Task {
                tasks: tasks(d)?,
                cur: None,
            },
            Route::WikiNote => Self::Note {
                name: str_or_empty(get(d, "name"))?,
                base: str_or_empty(get(d, "base"))?,
                text: str_or_empty(get(d, "text"))?,
                plan: None,
            },
            _ => return None,
        })
    }

    /// 저장된 설정과 합친다(읽기만). 파이썬 표기가 필요한 저장 값이면 None.
    pub fn prepare(self, con: &Connection) -> anyhow::Result<Option<Self>> {
        Ok(match self {
            Self::Retention { body, .. } => {
                // c = dict(RETENTION_DEFAULT); c.update(get_setting("retention", {}) or {})
                let mut c: Dict = vec![
                    ("obs_days".into(), PyVal::Int(30)),
                    ("log_days".into(), PyVal::Int(30)),
                    ("auto".into(), PyVal::Bool(true)),
                ];
                match stored(con, "retention")? {
                    Some(None) => {}
                    Some(Some(PyVal::Dict(v))) => {
                        v.into_iter().for_each(|(k, x)| set(&mut c, &k, x))
                    }
                    Some(Some(v)) if !v.truthy() => {}
                    _ => return Ok(None),
                }
                if let Some(n) = body.obs_days.filter(|n| DAY_CHOICES.contains(n)) {
                    set(&mut c, "obs_days", PyVal::Int(n));
                }
                if let Some(n) = body.log_days {
                    set(&mut c, "log_days", PyVal::Int(n.max(0)));
                }
                if let Some(b) = body.auto {
                    set(&mut c, "auto", PyVal::Bool(b));
                }
                if dumps(&PyVal::Dict(c.clone())).is_none() {
                    return Ok(None);
                }
                Some(Self::Retention {
                    body,
                    merged: Some(c),
                })
            }
            Self::Qpf { body, .. } => {
                // cur = get_setting("qpf", QPF) — dict 면 기본값 위에 덮는다
                let mut c: Dict = vec![
                    ("step".into(), PyVal::Int(10)),
                    ("ahead".into(), PyVal::Int(360)),
                    ("size".into(), PyVal::Int(1800)),
                    ("keep".into(), PyVal::Int(3)),
                ];
                match stored(con, "qpf")? {
                    Some(None) => {}
                    Some(Some(PyVal::Dict(v))) => {
                        v.into_iter().for_each(|(k, x)| set(&mut c, &k, x))
                    }
                    _ => return Ok(None),
                }
                if let Ok(vals) = &body {
                    for (k, n) in vals {
                        set(&mut c, k, PyVal::Int(*n));
                    }
                    // frame_efs 의 int(c["step"]) · int(c["ahead"]) 와 저장 글이 분명해야 한다
                    let num = |k| get(&c, k).and_then(|v| py_int(v).ok().flatten());
                    if num("step").is_none()
                        || num("ahead").is_none()
                        || dumps(&PyVal::Dict(c.clone())).is_none()
                    {
                        return Ok(None);
                    }
                }
                Some(Self::Qpf {
                    body,
                    merged: Some(c),
                })
            }
            Self::Intervals { body, .. } => {
                // cur = base_intervals() — {**INTERVALS, **get_setting("intervals", INTERVALS)}(묶음만, 아니면 TypeError)
                let mut c = int_defaults(&INTERVALS);
                match stored(con, "intervals")? {
                    Some(None) => {}
                    Some(Some(PyVal::Dict(v))) => {
                        v.into_iter().for_each(|(k, x)| set(&mut c, &k, x))
                    }
                    _ => return Ok(None),
                }
                for (k, n) in &body {
                    set(&mut c, k, PyVal::Int(*n));
                }
                // 쓴 뒤 intervals() 가 500 을 낼 꼴(절약 모드 · 숫자 아닌 주기)이면 쓰지 않고 넘긴다
                trial(con, "intervals", &c, |con| {
                    Ok(crate::conf::intervals(con)?.map(|iv| json!({"intervals": iv})))
                })?
                .map(|answer| Self::Intervals {
                    body,
                    merged: Some((c, answer)),
                })
            }
            Self::Saver {
                on, alerts, min, ..
            } => {
                // cur = saver() — {"on": False, "min": 5, "alerts": False, **(get_setting("api_saver", {}) or {})}
                let mut c: Dict = vec![
                    ("on".into(), PyVal::Bool(false)),
                    ("min".into(), PyVal::Int(5)),
                    ("alerts".into(), PyVal::Bool(false)),
                ];
                match stored(con, "api_saver")? {
                    Some(None) => {}
                    Some(Some(PyVal::Dict(v))) => {
                        v.into_iter().for_each(|(k, x)| set(&mut c, &k, x))
                    }
                    Some(Some(v)) if !v.truthy() => {}
                    _ => return Ok(None),
                }
                // c["min"] = max(1, min(60, int(c["min"]))) — 저장된 값이 애매하면(500 일 수 있다) 넘긴다
                let Some(Ok(Some(m))) = get(&c, "min").map(py_int) else {
                    return Ok(None);
                };
                set(&mut c, "min", PyVal::Int(m.clamp(1, 60)));
                if let Some(b) = on {
                    set(&mut c, "on", PyVal::Bool(b));
                }
                if let Some(b) = alerts {
                    set(&mut c, "alerts", PyVal::Bool(b));
                }
                if let Some(Ok(n)) = &min {
                    set(&mut c, "min", PyVal::Int(*n));
                }
                trial(con, "api_saver", &c, crate::conf::saver_body)?.map(|answer| Self::Saver {
                    on,
                    alerts,
                    min,
                    merged: Some((c, answer)),
                })
            }
            Self::Stage { sigun, stage, .. } => {
                crate::wiki::stage_plan(con, &sigun, stage.as_deref())?.map(|plan| Self::Stage {
                    sigun,
                    stage,
                    plan: Some(plan),
                })
            }
            Self::Map { body, .. } => {
                crate::mapset::put(con, &body, clock::now())?.map(|cur| Self::Map {
                    body,
                    cur: Some(cur),
                })
            }
            // 400 은 DB 를 읽기 전에 — 그대로
            Self::Task {
                tasks: Ok(tasks), ..
            } => task_done(con, &tasks)?.map(|cur| Self::Task {
                tasks: Ok(tasks),
                cur: Some(cur),
            }),
            Self::Note {
                name, base, text, ..
            } => crate::wiki::note_plan(con, &name, &base, &text)?.map(|plan| Self::Note {
                name,
                base,
                text,
                plan: Some(plan),
            }),
            a => Some(a),
        })
    }

    pub fn run(self, who: &Who, con: &mut Connection) -> Out {
        match self.exec(who, con) {
            Ok(out) => out,
            Err(e) => {
                tracing::warn!(error = %e, "쓰기 실패");
                internal()
            }
        }
    }

    fn exec(self, who: &Who, con: &mut Connection) -> anyhow::Result<Out> {
        Ok(match self {
            Self::Prefs { at, data } => {
                let Some(key) = view_key(who) else {
                    return Ok(detail(403, "로그인한 계정만 저장한다"));
                };
                let at = at.unwrap_or_else(|| Local::now().format("%Y-%m-%dT%H:%M:%S").to_string());
                let mut data = match data {
                    Ok(d) => d,
                    Err((c, m)) => return Ok(detail(c, &m)),
                };
                set(&mut data, "_at", PyVal::Str(at.clone()));
                put_setting(con, &key, &PyVal::Dict(data))?;
                ok(&json!({"ok": true, "at": at}))
            }
            Self::PrefsDefault { data } => {
                let v = match data {
                    None => PyVal::Null,
                    Some(Ok(d)) => PyVal::Dict(d),
                    Some(Err((c, m))) => return Ok(detail(c, &m)),
                };
                put_setting(con, "view:default", &v)?;
                ok(&json!({"ok": true}))
            }
            Self::PostAdd {
                kind,
                title,
                body,
                popup,
            } => {
                if kind == "notice" && who.role().unwrap_or("admin") != "admin" {
                    return Ok(detail(403, "공지는 관리자만 쓴다"));
                }
                if !matches!(kind.as_str(), "notice" | "request") {
                    return Ok(detail(400, "kind — notice · request"));
                }
                let (title, body) = (head(strip(&title), 100), head(strip(&body), 4000));
                if title.is_empty() {
                    return Ok(detail(400, "제목을 쓰세요"));
                }
                let now = Local::now().format("%Y-%m-%d %H:%M").to_string();
                con.execute(
                    "INSERT INTO post(kind, title, body, author, created, updated, popup) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    rusqlite::params![kind, title, body, head(&author(who), 40), now, now, i64::from(popup && kind == "notice")],
                )?;
                post_one(con, con.last_insert_rowid())?
            }
            Self::PostPut { id, sets } => {
                let mut sets = match sets {
                    Ok(s) => s,
                    Err((c, m)) => return Ok(detail(c, &m)),
                };
                sets.push((
                    "updated",
                    Sql::Text(Local::now().format("%Y-%m-%d %H:%M").to_string()),
                ));
                let cols: Vec<String> = sets.iter().map(|(k, _)| format!("{k}=?")).collect();
                let mut vals: Vec<Sql> = sets.into_iter().map(|(_, v)| v).collect();
                vals.push(Sql::Integer(id));
                let n = con.execute(
                    &format!("UPDATE post SET {} WHERE id=?", cols.join(", ")),
                    rusqlite::params_from_iter(vals),
                )?;
                if n == 0 {
                    return Ok(detail(404, "없는 글"));
                }
                post_one(con, id)?
            }
            Self::DecisionAdd(d) => {
                let d = match d {
                    Ok(d) => d,
                    Err((c, m)) => return Ok(detail(c, &m)),
                };
                if let Some(mine) = my_sigun(who)
                    && d.sigun_raw != mine
                {
                    return Ok(detail(403, &format!("{mine} 판단만 남길 수 있다")));
                }
                let [sigun, emd, fam, stage, eta, note] = d.cols;
                con.execute(
                    "INSERT INTO decision(at, sigun, emd, fam, stage, act, pct, eta, note, who) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                    rusqlite::params![
                        clock::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                        sigun,
                        emd,
                        fam,
                        stage,
                        d.act,
                        d.pct,
                        eta,
                        note,
                        who.who_str()
                    ],
                )?;
                match decision_rows(con, Some(&d.sigun_raw), 50)? {
                    Some(v) => ok(&v),
                    None => internal(),
                }
            }
            Self::DecisionDel(id) => {
                let gone = format!(
                    "{} · {}",
                    clock::now().format("%Y-%m-%dT%H:%M:%S"),
                    who.who_str()
                );
                con.execute(
                    "UPDATE decision SET gone=?1 WHERE id=?2 AND gone IS NULL",
                    rusqlite::params![gone, id],
                )?;
                ok(&json!({"ok": true}))
            }
            Self::Retention { body, merged } => {
                if body.obs_days.is_some_and(|n| !DAY_CHOICES.contains(&n)) {
                    return Ok(detail(
                        400,
                        "보관 기간은 (3, 7, 14, 30, 60, 90, 0) 중 하나여야 한다",
                    ));
                }
                let c = PyVal::Dict(merged.unwrap_or_default());
                put_setting(con, "retention", &c)?;
                ok(&json!({"retention": c.to_json()}))
            }
            Self::Qpf { body, merged } => {
                if let Err((c, m)) = body {
                    return Ok(detail(c, &m));
                }
                let c = merged.unwrap_or_default();
                let num = |k| {
                    get(&c, k)
                        .and_then(|v| py_int(v).ok().flatten())
                        .unwrap_or(0)
                };
                let frames = frame_count(num("step"), num("ahead"));
                let c = PyVal::Dict(c);
                put_setting(con, "qpf", &c)?;
                ok(&json!({"qpf": c.to_json(), "frames": frames}))
            }
            Self::Note { plan, .. } => {
                use crate::wiki::NotePlan;
                match plan {
                    None => internal(), // prepare 를 거치지 않았다(버그) — 쓰지 않는다
                    Some(NotePlan::Bad(m)) => detail(400, m),
                    Some(NotePlan::Missing(m)) => detail(404, &m),
                    Some(NotePlan::Same { path }) => ok(&json!({"same": true, "path": path})),
                    Some(NotePlan::Conflict(v)) => {
                        let mut res = (
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            v.to_string(),
                        )
                            .into_response();
                        *res.status_mut() = axum::http::StatusCode::CONFLICT;
                        Out::Sec(res)
                    }
                    Some(NotePlan::Queue { path, base, text }) => {
                        // str(u.get("name") or u.get("login") or "?") · role == "admin"
                        let (who_name, admin) = match who {
                            Who::Nobody => ("?".to_owned(), false),
                            Who::Local => ("이 컴퓨터".to_owned(), true),
                            Who::User(a) => (
                                if a.name.is_empty() {
                                    a.login.clone()
                                } else {
                                    a.name.clone()
                                },
                                a.role == "admin",
                            ),
                        };
                        let Some(state) = con.path().and_then(|p| std::path::Path::new(p).parent())
                        else {
                            return Ok(internal());
                        };
                        ok(&crate::wiki::note_write(
                            state, &path, &base, &text, &who_name, admin,
                        )?)
                    }
                }
            }
            Self::Intervals { merged, .. } => {
                let Some((c, answer)) = merged else {
                    return Ok(internal()); // prepare 를 거치지 않았다(버그) — 쓰지 않는다
                };
                put_setting(con, "intervals", &PyVal::Dict(c))?;
                crate::runner::resched(); // reschedule_all — 운영 수집 고리가 켜졌을 때만
                ok(&answer)
            }
            Self::Saver { min, merged, .. } => {
                if let Some(Err((c, m))) = min {
                    return Ok(detail(c, &m));
                }
                let Some((c, answer)) = merged else {
                    return Ok(internal());
                };
                put_setting(con, "api_saver", &PyVal::Dict(c))?;
                crate::runner::resched();
                ok(&answer)
            }
            Self::Stage { plan, .. } => match plan {
                None => internal(),
                Some(crate::wiki::StagePlan::Bad(m)) => detail(400, &m),
                Some(crate::wiki::StagePlan::Write { text, body }) => {
                    con.execute(
                        "INSERT OR REPLACE INTO setting(key, value) VALUES('sigun_stage_over', ?1)",
                        [&text],
                    )?;
                    ok(&body)
                }
            },
            Self::Task { tasks, cur } => {
                if let Err((c, m)) = tasks {
                    return Ok(detail(c, &m));
                }
                let Some(cur) = cur else {
                    return Ok(internal()); // prepare 를 거치지 않았다(버그) — 쓰지 않는다
                };
                put_setting(con, "task_done", &PyVal::Dict(cur))?;
                ok(&json!({"ok": true}))
            }
            Self::Map { cur, .. } => match cur {
                Some(Ok(c)) => {
                    let c = PyVal::Dict(c);
                    put_setting(con, "map", &c)?;
                    ok(&json!({"map": c.to_json()}))
                }
                Some(Err((code, m))) => detail(code, &m),
                // prepare 를 거치지 않았다(버그) — 쓰지 않는다
                None => internal(),
            },
        })
    }
}

/// main.api_ai_task 의 본문 — `[{text, done}]`. 글 아닌 text(파이썬 `str()` 표기가 필요)면 None.
fn tasks(d: &Dict) -> Option<Checked<Vec<(String, bool)>>> {
    let raw = match get(d, "tasks") {
        Some(PyVal::List(l)) if !l.is_empty() && l.len() <= 50 => l,
        _ => return Some(err(400, "tasks 목록이 필요하다")),
    };
    let mut out = Vec::new();
    for t in raw {
        let PyVal::Dict(t) = t else { continue };
        let text = str_or_empty(get(t, "text"))?;
        out.push((
            strip(&text).to_owned(),
            get(t, "done").is_some_and(PyVal::truthy),
        ));
    }
    if out.is_empty()
        || out
            .iter()
            .any(|(t, _)| t.is_empty() || t.chars().count() > 500)
    {
        return Some(err(400, "할 일 글이 없거나 너무 길다"));
    }
    Some(Ok(out))
}

/// ai.set_tasks 가 쓸 값 — `tasks_done()`(24시간 지난 것 · 묶음 아닌 것 뺌) 위에 한 일은 넣고 안 한 일은 뺀다.
/// 파이썬 판이 500 을 낼 저장 값(묶음 아닌 참 값 · 글 아닌 at) · 파이썬 표기가 필요한 값이면 None.
fn task_done(con: &Connection, tasks: &[(String, bool)]) -> anyhow::Result<Option<Dict>> {
    let raw = match stored(con, "task_done")? {
        Some(None) => Vec::new(),
        Some(Some(PyVal::Dict(v))) => v,
        Some(Some(v)) if !v.truthy() => Vec::new(),
        _ => return Ok(None),
    };
    // 파이썬 판 datetime.now() — 이 컴퓨터 시계
    let now = Local::now().naive_local();
    let cut = (now - chrono::Duration::hours(24))
        .format("%Y%m%d%H%M")
        .to_string();
    let at = now.format("%Y%m%d%H%M").to_string();
    let mut cur: Dict = Vec::new();
    for (k, v) in raw {
        let PyVal::Dict(inner) = &v else { continue };
        let when = match get(inner, "at") {
            Some(PyVal::Str(s)) => s.clone(),
            Some(x) if x.truthy() => return Ok(None), // 글 아닌 값 >= 글 — TypeError
            _ => String::new(),
        };
        if when.as_str() >= cut.as_str() {
            cur.push((k, v));
        }
    }
    for (text, done) in tasks {
        let key = task_key(text);
        if *done {
            set(
                &mut cur,
                &key,
                PyVal::Dict(vec![
                    ("text".into(), PyVal::Str(text.clone())),
                    ("at".into(), PyVal::Str(at.clone())),
                ]),
            );
        } else {
            cur.retain(|(k, _)| *k != key);
        }
    }
    Ok(dumps(&PyVal::Dict(cur.clone())).map(|_| cur))
}

/// ai.task_key — `sha1(re.sub(r"\[\[|\]\]", "", text).encode()).hexdigest()[:12]`
pub(crate) fn task_key(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("[[") || rest.starts_with("]]") {
            rest = &rest[2..];
        } else {
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    sha1(plain.as_bytes())[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// SHA-1(FIPS 180-4) — 할 일 열쇠에만 쓴다(보안 용도 아님, 파이썬 판 hashlib.sha1 과 같은 값). 새 상자를 들이지 않았다.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, c) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*c);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// `len(qpf.frame_efs(c))` — step = max(10, int(step) // 10 * 10), range(step, ahead + 1, step)
fn frame_count(step: i64, ahead: i64) -> i64 {
    let step = i128::from(step).div_euclid(10).saturating_mul(10).max(10);
    let stop = i128::from(ahead) + 1;
    let n = if stop > step {
        (stop - step + step - 1) / step
    } else {
        0
    };
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// posts.update 의 SET 목록 — title · body · reply · status · popup · gone 중 온 것.
fn post_sets(d: &Dict) -> Option<Checked<Vec<(&'static str, Sql)>>> {
    let mut sets = Vec::new();
    for (k, n) in [("title", 100), ("body", 4000), ("reply", 2000)] {
        if let Some(v) = get(d, k) {
            let s = str_or_empty(Some(v))?;
            sets.push((k, Sql::Text(head(strip(&s), n).to_owned())));
        }
    }
    if let Some(st) = get(d, "status") {
        if !st.hashable() {
            return None; // `x not in STATUS` TypeError(500)
        }
        match st.as_str().filter(|s| POST_STATUS.contains(s)) {
            Some(s) => sets.push(("status", Sql::Text(s.to_owned()))),
            None => return Some(err(400, "status — open · doing · done · no")),
        }
    }
    for k in ["popup", "gone"] {
        if let Some(v) = get(d, k) {
            sets.push((k, Sql::Integer(i64::from(v.truthy()))));
        }
    }
    Some(if sets.is_empty() {
        err(400, "바꿀 것이 없다")
    } else {
        Ok(sets)
    })
}

fn post_one(con: &Connection, id: i64) -> anyhow::Result<Out> {
    let sql = format!(
        "SELECT id, kind, title, body, author, created, status, reply, popup, updated FROM post WHERE id={id}"
    );
    Ok(match post_rows(con, &sql)?.and_then(|mut v| v.pop()) {
        Some(row) => ok(&Value::Object(row)),
        None => internal(),
    })
}

/// main._view_key
fn view_key(who: &Who) -> Option<String> {
    match who {
        Who::Nobody => None,
        Who::Local => Some("view:local".into()),
        Who::User(a) => (!a.login.is_empty()).then(|| format!("view:{}", a.login)),
    }
}

/// api_posts_add 의 쓴 사람 — `(이름 or 아이디 or '이 컴퓨터')(시군)`.
fn author(who: &Who) -> String {
    match who {
        Who::Nobody | Who::Local => "이 컴퓨터".into(),
        Who::User(a) => {
            let name = [&a.name, &a.login]
                .into_iter()
                .find(|s| !s.is_empty())
                .map_or("이 컴퓨터", |s| s.as_str());
            match a.sigun.as_deref().filter(|s| !s.is_empty()) {
                Some(sg) => format!("{name}({sg})"),
                None => name.to_owned(),
            }
        }
    }
}

/// main._my_sigun
fn my_sigun(who: &Who) -> Option<&str> {
    who.acct()
        .filter(|a| a.role == "sigun")
        .and_then(|a| a.sigun.as_deref())
}

/// 저장된 설정 값 — 없으면 Some(None), 파이썬 `json.loads` 와 같은 값을 장담 못 하면 None.
fn stored(con: &Connection, key: &str) -> rusqlite::Result<Option<Option<PyVal>>> {
    Ok(match setting::raw(con, key)? {
        Some(Stored::Missing) => Some(None),
        Some(Stored::Text(s)) => loads(&s).map(Some),
        None => None,
    })
}

fn int_defaults(xs: &[(&str, i64)]) -> Dict {
    xs.iter()
        .map(|(k, v)| ((*k).to_owned(), PyVal::Int(*v)))
        .collect()
}

/// 설정을 써 본 뒤의 답을 셈하고 되돌린다 — 파이썬 판이 쓰고 나서 오류(500)를 낼 꼴이면 None(아무것도 안 쓰고 넘긴다).
fn trial(
    con: &Connection,
    key: &str,
    v: &Dict,
    answer: impl FnOnce(&Connection) -> rusqlite::Result<Option<Value>>,
) -> anyhow::Result<Option<Value>> {
    let tx = con.unchecked_transaction()?;
    put_setting(&tx, key, &PyVal::Dict(v.clone()))?;
    let got = answer(&tx)?;
    tx.rollback()?;
    Ok(got)
}

/// db.put_setting — 글은 파이썬 `json.dumps(v, ensure_ascii=False)` 그대로.
fn put_setting(con: &Connection, key: &str, v: &PyVal) -> anyhow::Result<()> {
    let Some(text) = dumps(v) else {
        anyhow::bail!("파이썬 표기를 못 만드는 설정 값");
    };
    con.execute(
        "INSERT OR REPLACE INTO setting(key, value) VALUES(?1,?2)",
        [key, &text],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{frame_count, sha1, task_key};

    #[test]
    fn task_key_like_python() {
        // 파이썬 3.13 hashlib.sha1 · ai.task_key 로 잰 값
        let hex = |b: [u8; 20]| -> String { b.iter().map(|x| format!("{x:02x}")).collect() };
        assert_eq!(hex(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(sha1(&[b'a'; 200])),
            "e61cfffe0d9195a525fc6cf06ca2d77119c24a40"
        );
        for (t, want) in [
            ("[[통제·대피 기준]] 확인", "0099447a5bcb"),
            ("][[]", "0f30fef4f3c8"),
            ("할 일 [[x]]]]y", "3cc3d091bbb3"),
        ] {
            assert_eq!(task_key(t), want, "{t}");
        }
    }

    #[test]
    fn frames_like_python() {
        // python: len(qpf.frame_efs({"step": s, "ahead": a}))
        for (s, a, n) in [
            (10, 360, 36),
            (20, 180, 9),
            (30, 240, 8),
            (-5, 100, 10),
            (7, 5, 0),
            (25, 100, 5),
            (10, 10, 1),
        ] {
            assert_eq!(frame_count(s, a), n, "{s} {a}");
        }
    }
}
