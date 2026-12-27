//! GET /api/ai/watch — 파이썬 판 aiwatch.snapshot(근접 목록: 지도 표식 · 위험 아이콘).
//!
//! 파이썬 판은 이 답을 120초 기억하고(`_SNAP`), 그 안의 경남 개관(`aireport.overview`) · 시군 상황판단도 120초 기억한다(`aireport._TTL`).
//! `GN_AI_NOCACHE=1` 이면 셋 다 요청마다 새로 센다 — 상황판단(`/api/ai/situation`)과 같은 증명(runtime.json `ai_nocache`)으로 답한다.
//! 5분 알림(`aiwatch.run`)은 같은 훑기(`scan`)를 [`job`] 으로 꺼내 쓴다(`crate::aiwatch`, 스위치 `GN_AIWATCH=1` 뒤).

use chrono::NaiveDateTime;
use serde_json::{Map, Value, json};

use super::{Ctx, Emd, Group, alert_data, build, data_warn, found, groups, ladder, num::Num, text};
use crate::{
    clock,
    forecast::{self, Have},
    gridcalc::{self, Asked},
    layers,
    meeting::SIGUN_FULL,
};

const STAGE_RANK: [(&str, i64); 3] = [("긴급대피", 3), ("사전대피", 2), ("통제", 1)];

fn stage_rank(s: &str) -> i64 {
    STAGE_RANK
        .iter()
        .find(|(k, _)| *k == s)
        .map_or(0, |(_, v)| *v)
}

fn rank(st: &str) -> i64 {
    match st {
        "near" => 1,
        "met" => 2,
        _ => 0,
    }
}

/// 개관의 시군 한 줄 가운데 근접 목록이 보는 것
struct Row {
    sigun: &'static str,
    r3: Num,
    r24: Num,
    lv: i64,
    focus: bool,
}

/// emdwin 줄에서 시군마다 가장 큰 값 — 파이썬 판 overview.g(key)(같으면 앞의 것)
fn best(rows: &[Value], key: &str) -> Option<Vec<(String, Num)>> {
    let mut out: Vec<(String, Num)> = Vec::new();
    for r in rows {
        let Some(v) = Num::opt(r.get(key))? else {
            continue;
        };
        let sg = r.get("sig")?.as_str()?;
        match out.iter_mut().find(|(k, _)| k == sg) {
            Some(slot) => {
                if v.gt(slot.1) {
                    slot.1 = v;
                }
            }
            None => out.push((sg.to_owned(), v)),
        }
    }
    Some(out)
}

/// 파이썬 판 aireport.overview 가운데 근접 목록이 쓰는 것 — (줄 세운 시군들, 격자 시각, 사건 묶음이 보는 특보 이름, 늦거나 빠진 자료의 글)
#[allow(clippy::type_complexity)]
fn overview(
    cx: &Ctx,
) -> anyhow::Result<Option<(Vec<Row>, NaiveDateTime, Vec<String>, Vec<String>)>> {
    let Some(w) = Asked::emdwin(cx.cache, cx.con)? else {
        return Ok(None);
    };
    let rows = w["rows"].as_array().cloned().unwrap_or_default();
    let (Some(a1), Some(a3), Some(a24), Some(_)) = (
        best(&rows, "1h"),
        best(&rows, "3h"),
        best(&rows, "24h"),
        best(&rows, "15m"),
    ) else {
        return Ok(None);
    };
    let Some(tm) = w["tm"].as_str() else {
        return Ok(None);
    };
    if tm.len() != 12 || !tm.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let Some(now) = gridcalc::fixed(tm) else {
        return Ok(None);
    };
    let fc = forecast::forecast(cx.con, 6, clock::now(), None)?;
    let have = Have::read(cx.con, &fc, clock::now())?;
    let mut fcs: Vec<(String, &Value)> = Vec::new();
    for r in fc
        .get("sigun")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(s) = r.get("sigun").and_then(Value::as_str) else {
            return Ok(None);
        };
        super::put(&mut fcs, s.to_owned(), r);
    }
    let Some((al, age)) = alert_data(cx.con)? else {
        return Ok(None);
    };
    let Some(gs) = groups(&al) else {
        return Ok(None);
    };
    // events.alert_names — 바다 아닌 호우 · 태풍 · 대설 특보 이름(겹침 없이, 글자 차례)
    let names: Vec<String> = gs
        .iter()
        .filter(|g| {
            !g.sea
                && ["호우", "태풍", "대설"]
                    .iter()
                    .any(|p| g.name.starts_with(p))
        })
        .map(|g| g.name.to_owned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let pend: &[Value] = match al.get("pending") {
        None => &[],
        Some(Value::Array(a)) => a,
        Some(_) => return Ok(None),
    };
    // short_of — 시군마다 (오늘, 내일)
    let mut short: Vec<(String, [text::Short; 2])> = Vec::new();
    for (i, today) in [true, false].into_iter().enumerate() {
        let Some(j) = Asked::shrt_sigun(cx.cache, cx.con, today)? else {
            continue;
        };
        let tmfc = j.get("tmfc").cloned().unwrap_or(Value::Null);
        for r in j["rows"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if r.get("kind").and_then(Value::as_str) == Some("gn")
                && r.get("max").is_some_and(|m| !m.is_null())
            {
                let (Some(sg), Some(m)) = (r["sigun"].as_str(), Num::of(&r["max"])) else {
                    return Ok(None);
                };
                match short.iter_mut().find(|(k, _)| k == sg) {
                    Some(slot) => slot.1[i] = Some((m, tmfc.clone())),
                    None => {
                        let mut v: [text::Short; 2] = [None, None];
                        v[i] = Some((m, tmfc.clone()));
                        short.push((sg.to_owned(), v));
                    }
                }
            }
        }
    }
    let rules = cx.rules;
    let r = |k: &str| Num::I(rules.get(k));
    let z = |v: Option<&Num>| v.copied().filter(|x| x.truthy()).unwrap_or(Num::I(0));
    let get = |m: &[(String, Num)], sg: &str| m.iter().find(|(k, _)| k == sg).map(|(_, v)| *v);
    let mut out = Vec::new();
    for (sg, _) in SIGUN_FULL {
        let (v1, v3, v24) = (
            z(get(&a1, sg).as_ref()),
            z(get(&a3, sg).as_ref()),
            z(get(&a24, sg).as_ref()),
        );
        // 우려지역 — 파이썬 판은 시군마다 lookup 을 부른다(예외면 503)
        if found(cx, sg).is_none() {
            return Ok(None);
        }
        let f = fcs.iter().find(|(k, _)| k == sg).map(|(_, v)| *v);
        let (Some(fsum), Some(fpeak)) = (
            Num::opt(f.and_then(|f| f.get("sum"))),
            Num::opt(f.and_then(|f| f.get("peak"))),
        ) else {
            return Ok(None);
        };
        let alerts: Vec<&str> = gs
            .iter()
            .filter(|g| g.siguns.contains(&sg))
            .map(|g| g.name)
            .collect();
        let relay = v1.ge(r("상황전파_1시간")) || v24.ge(r("상황전파_일"));
        let cbs = (v1.ge(r("긴급재난문자_1시간")) && v3.ge(r("긴급재난문자_3시간")))
            || v1.ge(r("긴급재난문자_1시간_단독"));
        // outlook — 근접 목록은 쓰지 않지만 파이썬 판은 센다(예외를 낼 꼴이면 넘긴다)
        let Some((al_t, pd_t)) = outlook_inputs(&gs, pend, sg) else {
            return Ok(None);
        };
        let empty: [text::Short; 2] = [None, None];
        let sh = short
            .iter()
            .find(|(k, _)| k == sg)
            .map_or(&empty, |(_, v)| v);
        let zf = |x: Option<Num>| x.filter(|v| v.truthy()).unwrap_or(Num::I(0));
        if text::outlook(
            &al_t,
            &pd_t,
            [&sh[0], &sh[1]],
            v3,
            zf(fsum),
            zf(fpeak),
            now,
            &age,
            &have,
        )
        .is_none()
        {
            return Ok(None);
        }
        let lv = if alerts.contains(&"호우경보") {
            2
        } else if alerts.contains(&"호우주의보") {
            1
        } else {
            0
        };
        let focus = relay
            || cbs
            || !alerts.is_empty()
            || zf(fsum).ge(Num::I(30))
            || zf(fpeak).ge(Num::I(20));
        out.push(Row {
            sigun: sg,
            r3: v3,
            r24: v24,
            lv,
            focus,
        });
    }
    // sort(key=(-lv, -r3, -r24)) — 안정 정렬
    out.sort_by(|a, b| {
        (-a.lv)
            .cmp(&-b.lv)
            .then(
                (-a.r3.f())
                    .partial_cmp(&-b.r3.f())
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(
                (-a.r24.f())
                    .partial_cmp(&-b.r24.f())
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let warn = data_warn(&w, &age, &have, &cx.mem.river, clock::now());
    Ok(Some((out, now, names, warn)))
}

/// ai.alert_times(groups, sg) · 그 시군 예비특보(호우 · 태풍) — outlook 입력
#[allow(clippy::type_complexity)]
pub(super) fn outlook_inputs(
    gs: &[Group],
    pend: &[Value],
    sg: &str,
) -> Option<(Vec<(String, String)>, Vec<(String, String)>)> {
    let mut al_t = Vec::new();
    for g in gs.iter().filter(|g| g.siguns.contains(&sg) && !g.sea) {
        let at = match g.raw.get("at") {
            None | Some(Value::Null) => None,
            Some(x) if !text::truthy(x) => None,
            Some(Value::Object(o)) => o.get(sg).filter(|v| text::truthy(v)),
            Some(_) => return None,
        };
        al_t.push((
            g.name.to_owned(),
            text::at_text(at.or_else(|| g.raw.get("tmfc")))?,
        ));
    }
    let mut pd_t = Vec::new();
    for p in pend {
        let o = p.as_object()?;
        if o.get("sigun").and_then(Value::as_str) != Some(sg) {
            continue;
        }
        if let Some(n @ ("호우" | "태풍")) = o.get("name").and_then(Value::as_str) {
            pd_t.push((n.to_owned(), text::at_text(o.get("tmfc"))?));
        }
    }
    Some((al_t, pd_t))
}

/// 알릴 만한 것 하나 — (상태, (시군, 읍면동, 유형, 단계, 기준)) · 글 · %
struct Found {
    st: &'static str,
    x: [String; 5],
    gap: String,
    pct: Option<Value>,
}

/// 파이썬 dict 에 넣기 — 같은 열쇠면 자리는 처음, 값은 뒤
fn put(out: &mut Vec<(String, Found)>, k: String, v: Found) {
    match out.iter_mut().find(|(x, _)| *x == k) {
        Some(slot) => slot.1 = v,
        None => out.push((k, v)),
    }
}

/// 한 번 훑은 것 — 파이썬 판 `_scan` 의 지도(열쇠 → 상태 · 다섯 칸, `_GAP`) · `_STAGES` · `_DO` · `_GROUPS`
struct Scan {
    out: Vec<(String, Found)>,
    stages: Value,
    names: Vec<String>,
    /// 판정에 쓴 강수 격자의 시각
    tm: NaiveDateTime,
    /// 늦거나 빠진 자료의 글(정상이면 비어 있다)
    warn: Vec<String>,
}

/// 파이썬 판 aiwatch._scan — None 이면 장담 못 함.
/// 특보를 오래 확인하지 못한 동안에는 마지막 특보로 센 단계 · 충족이 그대로 남는다(`alertage`) — 5분 알림이 단계 내림을 쏟지 않는다
fn scan(cx: &Ctx) -> anyhow::Result<Option<Scan>> {
    let Some((rows, tm, names, warn)) = overview(cx)? else {
        return Ok(None);
    };
    let local = chrono::Local::now().naive_local();
    let Some(stages) = crate::wiki::stage::sigun_stages(cx.con, cx.rules, local)? else {
        return Ok(None);
    };
    let mut out: Vec<(String, Found)> = Vec::new();
    let st_do = &stages["do"];
    if text::truthy(st_do) {
        let (Some(stage), Some(why)) = (st_do["stage"].as_str(), st_do["why"].as_str()) else {
            return Ok(None);
        };
        put(
            &mut out,
            format!("stage|{stage}"),
            Found {
                st: "met",
                x: [
                    "도".into(),
                    stage.into(),
                    "비상단계".into(),
                    String::new(),
                    why.into(),
                ],
                gap: String::new(),
                pct: None,
            },
        );
    }
    // 대설 — 24시간 신적설이 특보 기준(5 · 20cm)을 넘었거나 70% 를 넘고 아직 오는 시군
    let Some(sd) = layers::snow_latest(cx.con)? else {
        return Ok(None);
    };
    let falling: Vec<&str> = match sd.get("falling") {
        None => Vec::new(),
        Some(Value::Array(a)) => match a.iter().map(Value::as_str).collect::<Option<Vec<_>>>() {
            Some(x) => x,
            None => return Ok(None),
        },
        Some(_) => return Ok(None),
    };
    let siguns = match sd.get("siguns") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(o)) => o.clone(),
        Some(x) if !text::truthy(x) => Map::new(),
        Some(_) => return Ok(None),
    };
    for (sg, v) in &siguns {
        let Some(v) = v.as_object() else {
            return Ok(None);
        };
        let Some(d24) = Num::opt(v.get("d24")) else {
            return Ok(None);
        };
        let d24 = d24.filter(|x| x.truthy()).unwrap_or(Num::I(0));
        let fall = falling.contains(&sg.as_str());
        for (lim, name) in [(20i64, "대설경보 기준"), (5, "대설주의보 기준")] {
            if d24.ge(Num::I(lim)) || (fall && d24.f() >= 0.7 * lim as f64) {
                let stn = match v.get("stn") {
                    Some(Value::String(s)) => s.clone(),
                    Some(x) if text::truthy(x) => return Ok(None),
                    _ => String::new(),
                };
                let Some(pct) = Num::F(d24.f() / lim as f64 * 100.0).round0() else {
                    return Ok(None);
                };
                put(
                    &mut out,
                    format!("snow|{sg}|{name}"),
                    Found {
                        st: if d24.ge(Num::I(lim)) { "met" } else { "near" },
                        x: [
                            sg.clone(),
                            stn,
                            "대설".into(),
                            name.into(),
                            format!("24시간 신적설 {lim}cm — 지금 {}cm", d24.g()),
                        ],
                        gap: format!("{}/{lim}cm", d24.g()),
                        pct: Some(json!(pct)),
                    },
                );
                break;
            }
        }
    }
    for row in rows.iter().filter(|r| r.focus).take(8) {
        let sg = row.sigun;
        let Some((_, emds)) = build(cx, sg, 1.0)? else {
            return Ok(None);
        };
        for e in &emds {
            scan_emd(&mut out, sg, e)?;
        }
    }
    Ok(Some(Scan {
        out,
        stages,
        names,
        tm,
        warn,
    }))
}

/// 알릴 만한 것 하나 — 파이썬 판 `_scan` 의 `열쇠: (상태, (시군, 읍면동, 유형, 단계, 기준))` 와 `_GAP[열쇠]["pct"]`
pub(crate) struct Hit {
    pub key: String,
    pub st: &'static str,
    pub x: [String; 5],
    pub pct: Option<Value>,
}

/// 5분 알림이 쓰는 훑기 — 근접 목록과 같은 셈(`scan`). `names` 는 사건 묶음(events.alert_names)이 보는 특보 이름.
pub(crate) struct Scanned {
    pub hits: Vec<Hit>,
    pub names: Vec<String>,
}

pub(crate) fn job(cx: &Ctx) -> anyhow::Result<Option<Scanned>> {
    let Some(sc) = scan(cx)? else {
        return Ok(None);
    };
    Ok(Some(Scanned {
        hits: sc
            .out
            .into_iter()
            .map(|(key, f)| Hit {
                key,
                st: f.st,
                x: f.x,
                pct: f.pct,
            })
            .collect(),
        names: sc.names,
    }))
}

/// 파이썬 판 aiwatch.snapshot(근접 목록) — None 이면 넘긴다
pub fn snapshot(cx: &Ctx) -> anyhow::Result<Option<Value>> {
    let Some(Scan {
        out,
        stages,
        tm,
        warn,
        ..
    }) = scan(cx)?
    else {
        return Ok(None);
    };
    let mut items: Vec<(String, Found)> = out;
    let stage_item = items
        .iter()
        .find(|(_, f)| f.x[2] == "비상단계")
        .map(|(_, f)| f.x[1].clone());
    items.retain(|(_, f)| f.x[2] != "비상단계");
    items.sort_by(|(_, a), (_, b)| {
        (-stage_rank(&a.x[3]))
            .cmp(&-stage_rank(&b.x[3]))
            .then((-rank(a.st)).cmp(&-rank(b.st)))
            .then(a.x[0].cmp(&b.x[0]))
            .then(a.x[1].cmp(&b.x[1]))
    });
    let mut sgs: Map<String, Value> = Map::new();
    for (_, i) in &items {
        let d = sgs
            .entry(i.x[0].clone())
            .or_insert_with(|| json!({"met": 0, "near": 0, "top": 0}));
        d[i.st] = json!(d[i.st].as_i64().unwrap_or(0) + 1);
        let top = d["top"]
            .as_i64()
            .unwrap_or(0)
            .max(stage_rank(&i.x[3]) * 10 + rank(i.st));
        d["top"] = json!(top);
    }
    let list: Vec<Value> = items
        .iter()
        .map(|(_, i)| {
            json!({"sigun": i.x[0], "emd": i.x[1], "fam": i.x[2], "stage": i.x[3], "rule": i.x[4], "st": i.st,
                   "gap": i.gap, "pct": i.pct.clone().unwrap_or(Value::Null)})
        })
        .collect();
    Ok(Some(json!({
        // at 은 강수 자료의 시각(답을 만든 때는 calc) — 세 시간 전 자료를 방금 것처럼 보이지 않게
        "at": tm.format("%m.%d %H:%M").to_string(), "calc": clock::now().format("%m.%d %H:%M").to_string(),
        "n": list.len(), "stage": stage_item,
        "sigun": sgs, "items": list, "stages": stages["sigun"], "do": stages["do"],
        "alert_at": stages["alert_at"], "alert_late": stages["alert_late"], "warn": warn,
    })))
}

/// 시군 상황판단의 읍면동 하나 — 기준 줄(충족 · 사전대피/긴급대피 근접) · 시군 지구 기준(70%↑)
fn scan_emd(out: &mut Vec<(String, Found)>, sg: &str, e: &Emd) -> anyhow::Result<()> {
    for (fam, cs) in &e.ladders {
        for c in cs {
            let (Some(st), Some(stage), Some(rule)) =
                (c["st"].as_str(), c["stage"].as_str(), c["rule"].as_str())
            else {
                anyhow::bail!("기준 줄 모양");
            };
            let ok = st == "met" || (st == "near" && stage != "통제");
            if !ok {
                continue;
            }
            let st: &'static str = if st == "met" { "met" } else { "near" };
            let Some(gap) = ladder::gap_text(c) else {
                anyhow::bail!("gap_text")
            };
            let pct = match c.get("gap") {
                None | Some(Value::Null) => None,
                Some(g) => Some(g.get("pct").cloned().unwrap_or(Value::Null)),
            };
            put(
                out,
                format!("{sg}|{}|{fam}|{stage}|{rule}", e.name),
                Found {
                    st,
                    x: [
                        sg.into(),
                        e.name.clone(),
                        (*fam).into(),
                        stage.into(),
                        rule.into(),
                    ],
                    gap,
                    pct,
                },
            );
        }
    }
    for (rule, _, p) in &e.sites {
        let Some(p) = *p else { continue };
        if p < 70 {
            continue;
        }
        put(
            out,
            format!("{sg}|{}|산사태|긴급대피|지구:{rule}", e.name),
            Found {
                st: if p >= 100 { "met" } else { "near" },
                x: [
                    sg.into(),
                    e.name.clone(),
                    "산사태".into(),
                    "긴급대피".into(),
                    format!("시군 지구 기준 — {rule}"),
                ],
                gap: format!("기준 {p}%"),
                pct: Some(json!(p)),
            },
        );
    }
    Ok(())
}
