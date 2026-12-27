//! 파이썬 판 aireport.overview — 경남 18시군 한 줄씩(읍면동 최대 칸 · 초단기 · 특보 · 전망 · 우려지역 수).
//! 근접 목록(`watch.rs`)이 보는 것보다 칸이 많다(보고 글에 나온다) — 셈은 같은 자리에서 같은 차례로.

use serde_json::Value;

use super::R;
use crate::{
    clock,
    forecast::{self, Have},
    gridcalc::{self, Asked},
    meeting::SIGUN_FULL,
    situation::{
        alert_data, data_warn, found, groups, num::Num, put, rain_old, text, watch::outlook_inputs,
    },
};

pub(in crate::situation) struct Row {
    pub sigun: &'static str,
    pub emd1: Option<String>,
    pub r1: Num,
    pub r3: Num,
    pub emd3: Option<String>,
    pub r24: Num,
    pub fc_sum: Option<Num>,
    pub fc_emd: Value,
    pub fc_peak: Option<Num>,
    pub alerts: Vec<String>,
    pub relay: bool,
    pub cbs: bool,
    /// ai.outlook(…) 의 dict
    pub outlook: Value,
}

impl Row {
    /// `r.get("outlook", {}).get("score", 0)`
    pub fn score(&self) -> f64 {
        self.outlook["score"].as_f64().unwrap_or(0.0)
    }
    pub fn has_parts(&self) -> bool {
        self.outlook["parts"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    }
}

pub(in crate::situation) struct Ov {
    pub tm: String,
    pub night: bool,
    /// 특보 묶음(원래 JSON — 보고가 `g["siguns"]` 를 바로 읽는 곳이 있다)
    pub groups: Vec<Value>,
    pub pending: Vec<Value>,
    /// ai.do_stage(groups) — 없으면 null
    pub stage: Value,
    pub rows: Vec<Row>,
    pub computed: bool,
    /// 예보를 얼마나 쥐고 있나
    pub have: Have,
    /// 늦거나 빠진 자료의 글(정상이면 비어 있다)
    pub warn: Vec<String>,
    /// 특보 · 초단기예보 · 강수 가운데 하나라도 지금 것이 없다 — '해당 없음' 을 말할 수 없다
    pub blind: bool,
}

impl Ov {
    /// (o["stage"] or {}).get("stage")
    pub fn stage_name(&self) -> Option<&str> {
        self.stage.get("stage").and_then(Value::as_str)
    }
    /// 초단기예보에 비가 없을 때의 글 — 예보를 못 받았으면 '없음' 이라 하지 않는다
    pub fn no_rain_fc(&self) -> String {
        self.have.vsrt_miss().map_or_else(
            || "비 예보 거의 없음".to_owned(),
            |m| format!("{m} — 확인 필요"),
        )
    }
}

/// emdwin 줄에서 시군마다 가장 큰 칸 — overview.g(key): {시군: (값, 읍면동)}(같으면 앞의 것)
fn best(rows: &[Value], key: &str) -> Option<Vec<(String, Num, String)>> {
    let mut out: Vec<(String, Num, String)> = Vec::new();
    for r in rows {
        let Some(v) = Num::opt(r.get(key))? else {
            continue;
        };
        let sg = r.get("sig")?.as_str()?;
        let name = r.get("emd")?.as_str()?;
        match out.iter_mut().find(|(k, _, _)| k == sg) {
            Some(slot) => {
                if v.gt(slot.1) {
                    slot.1 = v;
                    name.clone_into(&mut slot.2);
                }
            }
            None => out.push((sg.to_owned(), v, name.to_owned())),
        }
    }
    Some(out)
}

pub(in crate::situation) fn overview(r: &R) -> anyhow::Result<Option<Ov>> {
    let cx = r.cx;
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
    for x in fc
        .get("sigun")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(s) = x.get("sigun").and_then(Value::as_str) else {
            return Ok(None);
        };
        put(&mut fcs, s.to_owned(), x);
    }
    let Some((al, age)) = alert_data(cx.con)? else {
        return Ok(None);
    };
    let Some(gs) = groups(&al) else {
        return Ok(None);
    };
    let pend: Vec<Value> = match al.get("pending") {
        None => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Ok(None),
    };
    let short = shorts(r)?;
    let Some(short) = short else {
        return Ok(None);
    };
    let rule = |k: &str| Num::I(cx.rules.get(k));
    let z = |v: Option<Num>| v.filter(|x| x.truthy()).unwrap_or(Num::I(0));
    let get = |m: &[(String, Num, String)], sg: &str| {
        m.iter()
            .find(|(k, _, _)| k == sg)
            .map(|(_, v, n)| (*v, n.clone()))
    };
    let mut out = Vec::new();
    for (sg, _) in SIGUN_FULL {
        let (x1, x3, x24) = (get(&a1, sg), get(&a3, sg), get(&a24, sg));
        let (v1, v3, v24) = (
            z(x1.as_ref().map(|x| x.0)),
            z(x3.as_ref().map(|x| x.0)),
            z(x24.as_ref().map(|x| x.0)),
        );
        // 우려지역 — 파이썬 판은 시군마다 lookup 을 부른다(예외면 500)
        if found(cx, sg).is_none() {
            return Ok(None);
        }
        let fr = fcs.iter().find(|(k, _)| k == sg).map(|(_, v)| *v);
        let (Some(fsum), Some(fpeak)) = (
            Num::opt(fr.and_then(|f| f.get("sum"))),
            Num::opt(fr.and_then(|f| f.get("peak"))),
        ) else {
            return Ok(None);
        };
        let alerts: Vec<String> = gs
            .iter()
            .filter(|g| g.siguns.contains(&sg))
            .map(|g| g.name.to_owned())
            .collect();
        let relay = v1.ge(rule("상황전파_1시간")) || v24.ge(rule("상황전파_일"));
        let cbs = (v1.ge(rule("긴급재난문자_1시간")) && v3.ge(rule("긴급재난문자_3시간")))
            || v1.ge(rule("긴급재난문자_1시간_단독"));
        let Some((al_t, pd_t)) = outlook_inputs(&gs, &pend, sg) else {
            return Ok(None);
        };
        let empty: [text::Short; 2] = [None, None];
        let sh = short
            .iter()
            .find(|(k, _)| k == sg)
            .map_or(&empty, |(_, v)| v);
        let Some(ol) = text::outlook(
            &al_t,
            &pd_t,
            [&sh[0], &sh[1]],
            v3,
            z(fsum),
            z(fpeak),
            now,
            &age,
            &have,
        ) else {
            return Ok(None);
        };
        out.push(Row {
            sigun: sg,
            emd1: x1.map(|x| x.1),
            r1: v1,
            r3: v3,
            emd3: x3.map(|x| x.1),
            r24: v24,
            fc_sum: fsum,
            fc_emd: fr
                .and_then(|f| f.get("emd"))
                .cloned()
                .unwrap_or(Value::Null),
            fc_peak: fpeak,
            alerts,
            relay,
            cbs,
            outlook: ol.json(),
        });
    }
    // sort(key=(-lv, -r3, -r24)) — 안정 정렬
    let lv = |r: &Row| {
        if r.alerts.iter().any(|a| a == "호우경보") {
            2
        } else if r.alerts.iter().any(|a| a == "호우주의보") {
            1
        } else {
            0
        }
    };
    out.sort_by(|a, b| {
        lv(b)
            .cmp(&lv(a))
            .then(
                b.r3.f()
                    .partial_cmp(&a.r3.f())
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(
                b.r24
                    .f()
                    .partial_cmp(&a.r24.f())
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    let local = r.local;
    let Some(stages) = crate::wiki::stage::sigun_stages(cx.con, cx.rules, local)? else {
        return Ok(None);
    };
    Ok(Some(Ov {
        tm: tm.to_owned(),
        night: text::night(now),
        groups: gs.iter().map(|g| g.raw.clone()).collect(),
        pending: pend,
        stage: stages["do"].clone(),
        rows: out,
        computed: al.get("computed").is_some_and(text::truthy),
        warn: data_warn(&w, &age, &have, &cx.mem.river, clock::now()),
        blind: age.late || have.n == 0 || rain_old(&w["tm"], clock::now()).is_some(),
        have,
    }))
}

/// ai.short_of — 시군마다 (오늘, 내일) 단기예보 최대
#[allow(clippy::type_complexity)]
fn shorts(r: &R) -> anyhow::Result<Option<Vec<(String, [text::Short; 2])>>> {
    let cx = r.cx;
    let mut short: Vec<(String, [text::Short; 2])> = Vec::new();
    for (i, today) in [true, false].into_iter().enumerate() {
        let Some(j) = Asked::shrt_sigun(cx.cache, cx.con, today)? else {
            continue;
        };
        let tmfc = j.get("tmfc").cloned().unwrap_or(Value::Null);
        for x in j["rows"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if x.get("kind").and_then(Value::as_str) == Some("gn")
                && x.get("max").is_some_and(|m| !m.is_null())
            {
                let (Some(sg), Some(m)) = (x["sigun"].as_str(), Num::of(&x["max"])) else {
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
    Ok(Some(short))
}

/// 그 시군 예비특보 이름들(`[x["name"] for x in o["pending"] if x.get("sigun") == sg]`) — 이름이 글이 아니면 None
pub(in crate::situation) fn pending_names<'v>(pend: &'v [Value], sg: &str) -> Option<Vec<&'v str>> {
    let mut out = Vec::new();
    for p in pend {
        if p.get("sigun").and_then(Value::as_str) == Some(sg) {
            out.push(p.get("name")?.as_str()?);
        }
    }
    Some(out)
}
