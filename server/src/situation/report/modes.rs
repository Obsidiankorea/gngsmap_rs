//! 파이썬 판 aireport 목적별 보고 — meeting(상황판단회의) · dept(단계별 부서 임무) · evac(대피 판단) · control(통제) · msg(재난문자) · brief(상황보고).

use std::rc::Rc;

use serde_json::{Map, Value, json};

use super::{
    R, Sit, body,
    body::{ante_note, each, fld_scope, lad, main_al, outlook_lines, site_name, stl, tide_summary},
    few, full, sec, when,
};
use crate::{
    situation::{Emd, family_of, num::Num, text},
    wiki::lookup::Found,
};

type Ov = super::ov::Ov;
type Row = super::ov::Row;

/// aireport._scope — 경남 전체면 특보 · 상황전파 시군(최대 6), 시군이면 그 시군
fn scope(r: &R, sigun: Option<&str>) -> Option<(Rc<Ov>, Vec<Rc<Sit>>)> {
    let o = r.ov()?;
    let sits = match sigun {
        Some(sg) => vec![r.sit(sg)?],
        None => o
            .rows
            .iter()
            .filter(|x| x.relay || !x.alerts.is_empty())
            .take(6)
            .map(|x| r.sit(x.sigun))
            .collect::<Option<_>>()?,
    };
    Some((o, sits))
}

/// `o["rows"] if not sigun else [그 시군]`
fn rows_of<'o>(o: &'o Ov, sigun: Option<&str>) -> Vec<&'o Row> {
    o.rows
        .iter()
        .filter(|x| sigun.is_none_or(|sg| x.sigun == sg))
        .collect()
}

/// aireport._hdr
fn hdr(o: &Ov, sigun: Option<&str>, title: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("scope".into(), json!(sigun.unwrap_or("경남")));
    m.insert(
        "title".into(),
        json!(format!("{} — {title}", sigun.map_or("경남 전체", full))),
    );
    m.insert("tm".into(), json!(o.tm));
    m
}

/// aireport._hits — (시군, 읍면동, 유형, 줄)
fn hits<'s>(
    sits: &'s [Rc<Sit>],
    stages: &[&str],
    states: &[&str],
) -> Option<Vec<(&'static str, &'s Emd, &'static str, &'s Value)>> {
    let mut out = Vec::new();
    for s in sits {
        for (e, fam, c) in each(s) {
            let (stage, st, _) = lad(c)?;
            if stages.contains(&stage) && states.contains(&st) {
                out.push((s.sigun, e, fam, c));
            }
        }
    }
    Some(out)
}

fn zf(x: Option<Num>) -> Num {
    x.filter(|v| v.truthy()).unwrap_or(Num::I(0))
}

/// aireport._calm — 비가 없고 올 우려도 없다(특보 · 예보 · 강수를 받지 못했으면 그렇게 말할 수 없다)
fn calm(r: &R, o: &Ov, rows: &[&Row], hit: bool) -> bool {
    !(hit
        || o.blind
        || o.groups
            .iter()
            .any(|g| g["name"].as_str().is_some_and(main_al))
        || r.snow_active()
        || rows.iter().any(|x| {
            x.relay
                || x.cbs
                || zf(x.fc_sum).ge(Num::I(30))
                || zf(x.fc_peak).ge(Num::I(20))
                || x.score() >= 0.5
        }))
}

/// aireport._quiet — 한가할 때의 짧은 보고
fn quiet(
    r: &R,
    o: &Ov,
    sigun: Option<&str>,
    rows: &[&Row],
    title: &str,
    refs: &[&str],
) -> Option<Map<String, Value>> {
    // max(rows, key=fc_sum or 0) — 같으면 앞의 것
    let mut top: Option<&Row> = None;
    for x in rows {
        if top.is_none_or(|t| zf(x.fc_sum).gt(zf(t.fc_sum))) {
            top = Some(x);
        }
    }
    let now = format!(
        "호우특보 없음 · 기준을 넘은 곳 없음 · {}",
        match top.and_then(|t| t.fc_sum.filter(|v| v.truthy()).map(|f| (t, f))) {
            Some((t, f)) => format!(
                "앞으로 {}시간 가장 많은 곳 {} {}㎜",
                o.have.hours(),
                t.sigun,
                f.g()
            ),
            None => format!("앞으로 {}시간 {}", o.have.hours(), o.no_rain_fc()),
        }
    );
    let mut items = vec![now];
    items.extend(
        outlook_lines(rows, 2)?
            .into_iter()
            .filter(|x| !x.contains("모두 큰 비 없음")),
    );
    items.extend(tide_summary(r)?);
    let mut m = hdr(o, sigun, &format!("{title} — 지금은 해당 없음"));
    m.insert(
        "sections".into(),
        json!([sec("지금", items), sec("참고 — 위키 · 책자", r.refs(refs)?)]),
    );
    Some(m)
}

/// aireport._judicial — ⚠️ 판례로 본 점검(없으면 None 이 아니라 Some(None))
fn judicial(r: &R, scene: &str, old: &[i64], record: &[&str], why: &str) -> Option<Option<Value>> {
    let sc = r.doc.pan_scenes()?;
    let nums: Vec<i64> = if sc.is_empty() {
        old.to_vec()
    } else {
        sc.iter()
            .find(|(k, _)| k == scene)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let mut items = vec![format!(
        "⚠️ {why} — 아래는 판례를 바탕으로 한 업무 점검 해석이다(판시 아님). 책임은 사무분장 · 관리청 · 정보를 안 시점 · 조치 가능성에 따라 다르다 ([[판례 인용규칙]])"
    )];
    for n in nums {
        let Some(c) = r.doc.pan(n, scene)? else {
            continue;
        };
        if !c.check.is_empty() {
            items.push(format!(
                "⚠️ [[{}]] — {} {}({} · 근거 {})",
                c.stem, c.court, c.date, c.status, c.grade
            ));
            items.extend(c.check.iter().map(|x| format!("☑ {x}")));
        } else {
            let mut s = format!(
                "⚠️ [[{}]] — {} {} {}({} · {} · 근거 {}): {}",
                c.stem, c.court, c.date, c.no, c.kind, c.status, c.grade, c.summary
            );
            if !c.apply.is_empty() {
                s += &format!(" ▶ 점검: {}", crate::pyjson::head(&c.apply, 230));
            }
            items.push(s);
        }
    }
    let rec = r.doc.record_items(record)?;
    if !rec.is_empty() {
        items.push(format!(
            "⚠️ 남겨 둘 기록 — {} (하지 않은 조치를 나중에 문서로 보충하지 않는다)",
            rec.iter().take(3).cloned().collect::<Vec<_>>().join(" / ")
        ));
    }
    Some((items.len() > 1).then(|| sec("⚠️ 판례로 본 점검", items)))
}

/// `{g['name']} {len(g['siguns'])}개 시군` 묶음 — 호우 · 대설 특보만
fn main_groups(o: &Ov) -> Option<Vec<(String, Vec<String>)>> {
    let mut out = Vec::new();
    for gp in &o.groups {
        let name = gp["name"].as_str()?;
        if main_al(name) {
            let sg: Option<Vec<String>> = gp
                .get("siguns")?
                .as_array()?
                .iter()
                .map(|x| x.as_str().map(str::to_owned))
                .collect();
            out.push((name.to_owned(), sg?));
        }
    }
    Some(out)
}

/// aireport._analogs — 지금 비 ↔ 위키 사례의 그때 비
fn analogs(r: &R, o: &Ov, siguns: &[String]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for (name, rows) in r.doc.cases()? {
        for sg in siguns {
            let Some((_, total, day, h1)) = rows.iter().find(|x| x.0 == *sg) else {
                continue;
            };
            let Some(now) = o.rows.iter().find(|x| x.sigun == sg) else {
                continue;
            };
            if now.r1.f() < 10.0 && now.r24.f() < 20.0 {
                continue;
            }
            let cmp1 = if now.r1.f() > *h1 {
                "시간당은 그때를 넘었다".to_owned()
            } else {
                format!("시간당은 그때보다 {:.0}㎜ 적다", h1 - now.r1.f())
            };
            let cmp24 = if now.r24.f() > *day {
                "24시간은 그때 최대일을 넘었다".to_owned()
            } else {
                format!("24시간은 그때 최대일보다 {:.0}㎜ 적다", day - now.r24.f())
            };
            out.push(format!(
                "{sg}: 지금 시간당 {}㎜ · 24시간 {}㎜ ↔ [[{name}]] 때 일최대 60분 {}㎜ · 최대일 {}㎜ · 누적 {}㎜ — {cmp1}, {cmp24}",
                now.r1.g(),
                now.r24.g(),
                Num::F(*h1).g(),
                Num::F(*day).g(),
                Num::F(*total).g()
            ));
        }
    }
    Some(out)
}

pub(super) fn meeting(r: &R, sigun: Option<&str>) -> Option<Map<String, Value>> {
    let (o, sits) = scope(r, sigun)?;
    let st = o.stage_name();
    let (name, chair) = match st {
        Some("초기대응") => ("예비 상황판단회의", "자연재난과장"),
        Some("비상 1단계") => ("초기 상황판단회의", "자연재난과장"),
        Some("비상 2단계") => ("본 상황판단회의", "도민안전본부장"),
        _ => ("상황판단회의(필요 시)", "본부장이 정한 사람"),
    };
    let rows = rows_of(&o, sigun);
    let mg = main_groups(&o)?;
    let mut wx = vec![format!(
        "특보: {}{}",
        r.age.text(&if mg.is_empty() {
            "호우 · 대설특보 없음".to_owned()
        } else {
            mg.iter()
                .map(|(n, s)| format!("{n} {}개 시군", s.len()))
                .collect::<Vec<_>>()
                .join(" · ")
        }),
        if o.computed {
            " (산출 · 가상)"
        } else {
            ""
        }
    )];
    let mut by24: Vec<&&Row> = rows.iter().collect();
    by24.sort_by(|a, b| {
        b.r24
            .f()
            .partial_cmp(&a.r24.f())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for x in by24.into_iter().take(6) {
        let emd = if x.r1.truthy() {
            format!("({})", x.emd1.as_deref()?)
        } else {
            String::new()
        };
        let mut s = format!(
            "{} — 시간당 최대 {}㎜{emd} · 3시간 {}㎜ · 24시간 {}㎜",
            x.sigun,
            x.r1.g(),
            x.r3.g(),
            x.r24.g()
        );
        if let Some(f) = x.fc_sum.filter(|v| v.truthy()) {
            s += &format!(" · 앞으로 {}시간 {}㎜", o.have.hours(), f.g());
        }
        wx.push(s);
    }
    wx.extend(outlook_lines(&rows, 4)?);
    wx.extend(tide_summary(r)?);
    if o.night {
        wx.push("야간 · 취약시간대(21~06시) — 일몰 전 사전대피 원칙을 이미 넘겼다".into());
    }
    let hit = hits(&sits, &["긴급대피", "사전대피"], &["met"])?;
    let mut dis = if hit.is_empty() {
        vec![r.none("대피 기준 해당 없음")]
    } else {
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        for (a, b, _, _) in &hit {
            if !pairs.contains(&(a, b.name.as_str())) {
                pairs.push((a, b.name.as_str()));
            }
        }
        let xs: Option<Vec<String>> = hit
            .iter()
            .map(|(a, b, f, c)| Some(format!("{a} {} {f} {}", b.name, c["stage"].as_str()?)))
            .collect();
        vec![format!(
            "대피 기준 해당 {}개 읍면동: {}",
            pairs.len(),
            few(xs?, 6)
        )]
    };
    let relay: Vec<String> = rows
        .iter()
        .filter(|x| x.relay)
        .map(|x| x.sigun.to_owned())
        .collect();
    if !relay.is_empty() {
        dis.push(format!(
            "상황전파 기준({}) 시군 {}곳: {}",
            r.relay_rule(),
            relay.len(),
            few(relay.clone(), 8)
        ));
    }
    let cbs: Vec<String> = rows
        .iter()
        .filter(|x| x.cbs)
        .map(|x| x.sigun.to_owned())
        .collect();
    if !cbs.is_empty() {
        dis.push(format!("긴급재난문자 기준 해당 가능: {}", few(cbs, 8)));
    }
    let mut risk_sg: Vec<String> = super::dedup(hit.iter().map(|(a, _, _, _)| (*a).to_owned()));
    if risk_sg.is_empty() {
        risk_sg = relay.iter().take(5).cloned().collect();
    }
    let mut decide = vec![format!(
        "비상근무 단계 — 지금 기준 {} → {name}(주재 {chair}) ([[상황판단회의]] · [[위기경보와 비상단계]])",
        st.map_or_else(|| r.no_stage("상시대비"), str::to_owned)
    )];
    if !risk_sg.is_empty() {
        decide.push(format!(
            "현장상황관리관 파견 시군 — {} ([[현장상황관리관]])",
            few(risk_sg.clone(), 6)
        ));
    }
    if !hit.is_empty() {
        decide.push(
            "도 → 시군 사전대피 권고 · 대피명령 요청 여부 ([[통제·대피 기준]] 실행 절차)".into(),
        );
    }
    decide.extend(
        [
            "대책본부 회의 개최 · 시군 지원(인력 · 장비 · 방재물자)",
            "학교 휴교 협의(교육청) — 등교 시간 전 호우 지속 예보면",
            "재난문자 · 재난방송 요청(통합지원본부장 → 지상파)",
        ]
        .map(str::to_owned),
    );
    if calm(r, &o, &rows, !hit.is_empty()) {
        return quiet(
            r,
            &o,
            sigun,
            &rows,
            "상황판단회의",
            &["상황판단회의", "위기경보와 비상단계"],
        );
    }
    let jud = judicial(
        r,
        "상황판단회의",
        &[18, 3, 19, 20],
        &["판단", "위험정보"],
        "상황판단회의 · 비상근무 단계에서",
    )?;
    let all_sg: Vec<String> = rows.iter().map(|x| x.sigun.to_owned()).collect();
    let base = if risk_sg.is_empty() {
        &all_sg
    } else {
        &risk_sg
    };
    let hist_sg: Vec<String> = if risk_sg.is_empty() {
        all_sg.iter().take(3).cloned().collect()
    } else {
        risk_sg.clone()
    };
    let cases = r.doc.cases()?;
    let mut past = analogs(r, &o, base)?;
    past.extend(
        r.doc
            .uosim(&base.iter().take(6).cloned().collect::<Vec<_>>())?,
    );
    past.extend(r.doc.history(&hist_sg, 4)?);
    past.push(format!(
        "강우 ↔ 피해 사례 비교는 위키에 사례 페이지가 있는 시군만 된다(지금 {})",
        few(
            cases
                .iter()
                .flat_map(|(_, rows)| rows.iter().map(|x| x.0.clone())),
            6
        )
    ));
    let mut secs = vec![
        sec("1. 기상상황(현황 · 전망)", wx),
        sec("2. 재난상황", dis),
        sec("3. 과거 재해이력 비교", past),
        sec("4. 논의 · 결정할 것", decide),
        sec(
            "5. 후속조치",
            [
                "비상근무 실시 · 회의 결과 시군 · 관계기관 전파",
                "현장상황지원관 파견 · 현장 비상지원본부(현장CP) 전진배치 검토",
                "상황전파 통화 기록 · 대피 · 통제 현황 집계(세대 · 인원)",
            ]
            .map(str::to_owned)
            .to_vec(),
        ),
    ];
    if let Some(j) = jud {
        secs.push(j);
    }
    let mut names: Vec<&str> = vec![
        "상황판단회의",
        "위기경보와 비상단계",
        "판례 업무별 적용",
        "경남 시군별 우심피해 이력",
        "경남 자연재난 피해 통계 2015-2024",
        "재해연보 읽는 법과 한계",
        "경남 자연재난 이력",
    ];
    names.extend(cases.iter().map(|(n, _)| n.as_str()));
    names.push("현장상황관리관");
    secs.push(sec("참고 — 위키 · 책자", r.refs(&names)?));
    let mut m = hdr(&o, sigun, &format!("{name} 자료"));
    m.insert("sections".into(), Value::Array(secs));
    Some(m)
}

/// dict 넣기 — 같은 열쇠는 자리는 처음, 값은 뒤
fn put<T>(m: &mut Vec<(String, T)>, k: String, v: T) {
    match m.iter_mut().find(|(x, _)| *x == k) {
        Some(slot) => slot.1 = v,
        None => m.push((k, v)),
    }
}

/// 파이썬 `s[:n]`(글자 단위)
fn cut(s: &str, n: usize) -> &str {
    crate::pyjson::head(s, n)
}

pub(super) fn dept(r: &R, sigun: Option<&str>) -> Option<Map<String, Value>> {
    let (o, sits) = scope(r, sigun)?;
    let st = o.stage_name();
    let rows = rows_of(&o, sigun);
    const PAGE: &str = "비상단계별 협업부서 임무";
    let mut cmd: Vec<(String, String)> = Vec::new();
    for c in r.doc.table(PAGE, "단계별 지휘")? {
        put(&mut cmd, c[0].clone(), c[1].clone());
    }
    let hit = hits(&sits, &["긴급대피", "사전대피"], &["met", "near"])?;
    if st.is_none() && calm(r, &o, &rows, !hit.is_empty()) {
        // _quiet 의 when 은 쓰지 않는다(파이썬 판 주석 안) — refs 만
        return quiet(
            r,
            &o,
            sigun,
            &rows,
            "단계별 부서 임무",
            &[PAGE, "위기경보와 비상단계"],
        );
    }
    let mut kinds: Vec<(String, Vec<String>)> = Vec::new();
    for c in r.doc.table(PAGE, "비상1~3단계 임무반")? {
        put(&mut kinds, c[0].clone(), c);
    }
    let mut why: Vec<(String, &str)> = Vec::new();
    let fams: Vec<&str> = hit.iter().map(|(_, _, f, _)| *f).collect();
    if !hit.is_empty() {
        for (k, _) in &kinds {
            if ["긴급 생활안정", "사회질서", "수습구조"]
                .iter()
                .any(|w| k.contains(w))
            {
                put(
                    &mut why,
                    k.clone(),
                    "대피 기준 해당 · 가까움 — 취약계층 대피 · 출입통제 · 강제대피 협조",
                );
            }
        }
    }
    if fams
        .iter()
        .any(|f| ["하천", "지하공간", "침수·해안"].contains(f))
        || rows
            .iter()
            .any(|x| x.alerts.iter().any(|a| a.starts_with("호우")))
    {
        for (k, _) in &kinds {
            if ["시설응급복구", "교통대책"].iter().any(|w| k.contains(w)) {
                put(
                    &mut why,
                    k.clone(),
                    "지하차도 · 하천 · 도로 통제 대상 — 시설 응급조치 · 우회",
                );
            }
        }
    }
    if rows.iter().any(|x| x.cbs || x.relay) {
        for (k, _) in &kinds {
            if k.contains("홍보") {
                put(
                    &mut why,
                    k.clone(),
                    "상황전파 · 재난문자 기준 — 주민 행동요령 홍보",
                );
            }
        }
    }
    let first: Vec<&String> = kinds
        .iter()
        .map(|(k, _)| k)
        .filter(|k| k.contains("상황관리 총괄"))
        .collect();
    let rel: Vec<&String> = kinds
        .iter()
        .map(|(k, _)| k)
        .filter(|k| why.iter().any(|(w, _)| w == *k) && !first.contains(k))
        .collect();
    let rest: Vec<&String> = kinds
        .iter()
        .map(|(k, _)| k)
        .filter(|k| !first.contains(k) && !rel.contains(k))
        .collect();
    let cget = |k: &str| {
        cmd.iter()
            .find(|(x, _)| x == k)
            .map_or("", |(_, v)| v.as_str())
    };
    let mut secs = vec![sec(
        "지금 단계",
        vec![format!(
            "{} — {}",
            st.map_or_else(|| r.no_stage("초기대응 이전(주의보 없음)"), str::to_owned),
            cut(
                if st == Some("초기대응") {
                    cget("초기대응")
                } else {
                    cget("비상1~3단계")
                },
                200
            )
        )],
    )];
    if let Some(s) = st
        && s != "초기대응"
    {
        let kind = |k: &str| kinds.iter().find(|(x, _)| x == k).map(|(_, c)| c);
        let mut items = Vec::new();
        for k in &first {
            let c = kind(k)?;
            items.push(format!("{k}: {} — {}", c[1], cut(c.get(2)?, 170)));
        }
        for k in &rel {
            let c = kind(k)?;
            let w = why.iter().find(|(x, _)| x == *k)?.1;
            items.push(format!("{k}: {} — {}  ◀ {w}", c[1], cut(c.get(2)?, 150)));
        }
        if !rest.is_empty() {
            items.push(format!(
                "그 밖의 반: {}",
                rest.iter()
                    .map(|k| drop_circled(k))
                    .collect::<Vec<_>>()
                    .join(" · ")
            ));
        }
        secs.push(sec("일을 맡는 반 — 지금 상황에 맞는 것 먼저", items));
    }
    let mut co: Vec<(String, String)> = Vec::new();
    for c in r.doc.table(PAGE, "협업기관")? {
        put(&mut co, c[0].clone(), c[1].clone());
    }
    let mut pick = vec![
        "창원기상대",
        "경상남도경찰청",
        "한국전력공사",
        "제39보병사단",
    ];
    if fams.contains(&"하천") {
        pick.extend(["한국농어촌공사", "한국수자원공사"]);
    }
    let mut firm: Vec<String> = co
        .iter()
        .filter(|(k, _)| {
            pick.iter()
                .any(|x| k.starts_with(cut(x, 6)) || k.contains(x))
        })
        .map(|(k, v)| format!("{k}: {}", cut(v, 140)))
        .take(6)
        .collect();
    if firm.is_empty() {
        firm.push("위키 표를 읽지 못했다".into());
    }
    secs.push(sec("협업기관 — 먼저 연락할 곳", firm));
    let nxt = match st.unwrap_or("") {
        "초기대응" => format!(
            "호우주의보 {}개 시군 이상 또는 호우경보 발표 → 비상 1단계(초기 상황판단회의)",
            r.rule("비상1단계_호우주의보_시군")
        ),
        "비상 1단계" => format!(
            "호우경보 {}개 시군 이상 → 비상 2단계(본 상황판단회의)",
            r.rule("비상2단계_호우경보_시군")
        ),
        "비상 2단계" => "더 오르는 단계는 없다 — 대책본부 운영 · 중앙 보고".into(),
        _ => "호우주의보 발표 → 초기대응".into(),
    };
    secs.push(sec("다음 단계", vec![nxt]));
    secs.push(sec(
        "참고 — 위키 · 책자",
        r.refs(&[
            PAGE,
            "상황근무체계",
            "재난안전대책본부 조직",
            "실국별 행동매뉴얼",
            "시군 상황관리반 행동매뉴얼",
        ])?,
    ));
    let mut m = hdr(&o, sigun, "단계별 부서 임무");
    m.insert("sections".into(), Value::Array(secs));
    Some(m)
}

/// `re.sub(r"^[①-⑬]\s*", "", k)`
fn drop_circled(k: &str) -> &str {
    match k.chars().next() {
        Some(c) if ('\u{2460}'..='\u{246c}').contains(&c) => k[c.len_utf8()..]
            .trim_start_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)),
        _ => k,
    }
}

pub(super) fn evac(r: &R, sigun: Option<&str>) -> Option<Map<String, Value>> {
    let (o, sits) = scope(r, sigun)?;
    let emerg = hits(&sits, &["긴급대피"], &["met"])?;
    let pre = hits(&sits, &["사전대피"], &["met", "near"])?;
    let rows = rows_of(&o, sigun);
    if calm(r, &o, &rows, !emerg.is_empty() || !pre.is_empty()) {
        return quiet(
            r,
            &o,
            sigun,
            &rows,
            "대피 판단",
            &["통제·대피 기준", "대피명령 길라잡이"],
        );
    }
    let rule = |c: &Value| c["rule"].as_str().map(str::to_owned);
    let mut e_items = Vec::new();
    for (a, b, f, c) in emerg.iter().take(12) {
        e_items.push(format!("{a} {} {f}: {}", b.name, rule(c)?));
    }
    if e_items.is_empty() {
        e_items.push(r.none("없음"));
    }
    let mut p_items = Vec::new();
    for (a, b, f, c) in pre.iter().take(12) {
        p_items.push(format!(
            "{a} {} {f}: {} ({})",
            b.name,
            rule(c)?,
            stl(c["st"].as_str()?)?
        ));
    }
    if p_items.is_empty() {
        // 사전대피는 예보로 본다 — 예보를 못 받았으면 '없음' 이 아니다
        p_items.push(if o.have.n == 0 {
            o.no_rain_fc()
        } else {
            r.none("없음")
        });
    }
    let mut tgt = Vec::new();
    for (a, b, f, _) in emerg.iter().chain(&pre) {
        let sb = r.sites_by(a)?;
        let Some((_, xs)) = sb.iter().find(|(k, _)| *k == b.name) else {
            continue;
        };
        for x in xs {
            if family_of(Found::field(x, "유형")) != *f {
                continue;
            }
            let ppl = body::field(x, "인원");
            let to = body::field(x, "대피장소");
            tgt.push(format!(
                "{a} {} — {} {}({}{}) → {}",
                b.name,
                body::field(x, "유형"),
                site_name(x),
                body::field(x, "리"),
                if ["", "-"].contains(&ppl) {
                    String::new()
                } else {
                    format!(", {ppl}명")
                },
                if to.is_empty() {
                    "대피장소 미기재"
                } else {
                    to
                }
            ));
        }
    }
    let mut tgt: Vec<String> = super::dedup(tgt).into_iter().take(20).collect();
    if tgt.is_empty() {
        tgt.push(r.none("해당 지구 없음"));
    }
    let mut secs = vec![
        sec("긴급대피 기준 — 실황으로 해당", e_items),
        sec("사전대피 기준 — 예보로 해당 · 가까움", p_items),
        sec("대상 지구 · 대피장소 (위키 우려지역)", tgt),
        sec(
            "판단 · 절차",
            vec![
                "사전대피 권고 = 행정지도(강제 · 과태료 없음) · 대피명령 = 행정처분(강제대피 · 200만원 이하 과태료) — [[대피명령 길라잡이]]".into(),
                "발령권자: 시장 · 군수 · 구청장(대책본부장) — 긴급하면 읍면동장이 주민대피명령 (재난안전법 제40조)".into(),
                format!(
                    "취약계층 먼저 · 일몰 전 사전대피 원칙{}",
                    if o.night {
                        " — 지금 야간: 대피로 · 이동 수단 안전 먼저 확인"
                    } else {
                        ""
                    }
                ),
                "사전대피는 예보, 긴급대피는 실황이 기준 — 지구별 원문 기준은 [[시군별 통제·대피계획]]".into(),
            ],
        ),
    ];
    if let Some(j) = judicial(
        r,
        "대피",
        &[1, 3, 22],
        &["위험정보", "대피"],
        "대피 판단 · 경보 전파에서",
    )? {
        secs.push(j);
    }
    secs.push(sec(
        "확인할 것",
        vec![
            format!("{} (사전대피 첫 조건: 산림청 예측정보)", ante_note(&sits)?),
            "원문 기준의 '그리고/또는' · 붙은 조건은 판정하지 않았다".into(),
        ],
    ));
    secs.push(sec(
        "참고 — 위키 · 책자",
        r.refs(&[
            "대피명령 길라잡이",
            "통제·대피 기준",
            "시군별 통제·대피계획",
            "주민대피관리계획",
            "판례 업무별 적용",
        ])?,
    ));
    let mut m = hdr(&o, sigun, "대피 판단");
    m.insert("sections".into(), Value::Array(secs));
    Some(m)
}

pub(super) fn control(r: &R, sigun: Option<&str>) -> Option<Map<String, Value>> {
    let (o, sits) = scope(r, sigun)?;
    let rows = rows_of(&o, sigun);
    let fld = fld_scope(r, sigun)?;
    if calm(r, &o, &rows, !fld.is_empty()) {
        return quiet(
            r,
            &o,
            sigun,
            &rows,
            "통제(지하차도 · 하천)",
            &["통제·대피 기준", "인명피해 우려지역"],
        );
    }
    let (mut under, mut banks) = (Vec::new(), Vec::new());
    for x in &rows {
        let sb = r.sites_by(x.sigun)?;
        let on = if x.alerts.iter().any(|a| a.starts_with("호우")) {
            "호우특보 발령 — 통제 기준 해당"
        } else if r.age.late {
            "특보 조회 실패"
        } else {
            "특보 없음"
        };
        for (e, xs) in &sb {
            for s in xs {
                let fam = family_of(Found::field(s, "유형"));
                let head = format!(
                    "{} {e} — {} {}({})",
                    x.sigun,
                    body::field(s, "유형"),
                    site_name(s),
                    body::field(s, "리")
                );
                if fam == "지하공간" && (!x.alerts.is_empty() || sigun.is_some()) {
                    under.push(format!("{head} · {on}"));
                } else if fam == "하천"
                    && (!x.alerts.is_empty()
                        || x.relay
                        || sigun.is_some()
                        || !body::flood_of(r, x.sigun)?.is_empty())
                {
                    banks.push(head);
                }
            }
        }
    }
    let pre15 = r.rule("지하공간_사전대피_15분");
    let mut hot15 = Vec::new();
    for s in &sits {
        for e in &s.emds {
            let m15 = zf(e.m15);
            let under_risk = e.risk.iter().any(|(f, n)| *f == "지하공간" && *n != 0);
            if m15.f() >= pre15 as f64 * 0.7 && under_risk {
                hot15.push(format!(
                    "{} {} — 15분 {}㎜ · 시간당 {}㎜ (지하공간 사전대피 15분 {pre15} · 긴급 15분 {} + 시간당 {}㎜)",
                    s.sigun,
                    e.name,
                    e.m15?.g(),
                    e.rain[0]?.g(),
                    r.rule("지하공간_긴급대피_15분"),
                    r.rule("지하공간_긴급대피_시우량")
                ));
            }
        }
    }
    let mut rv = Vec::new();
    for (a, b, f, c) in hits(&sits, &["통제", "사전대피", "긴급대피"], &["met", "near"])?
    {
        if f == "하천" {
            let (stage, st, rule) = lad(c)?;
            rv.push(format!(
                "{a} {} 하천 {stage}: {rule} ({})",
                b.name,
                stl(st)?
            ));
        }
    }
    let or = |mut v: Vec<String>, n: usize, empty: &str| {
        v.truncate(n);
        if v.is_empty() {
            v.push(empty.to_owned());
        }
        v
    };
    let mut secs = vec![
        sec(
            "지하차도 · 지하공간",
            or(
                under,
                20,
                &r.age
                    .miss()
                    .unwrap_or_else(|| "특보 시군에 지하공간 우려지역 없음".into()),
            ),
        ),
        sec(
            "지하공간 15분 강우 높은 곳",
            or(hot15, 10, &r.none("15분 14㎜ 넘은 지하공간 읍면동 없음")),
        ),
    ];
    if !fld.is_empty() {
        let xs: Option<Vec<String>> = fld.iter().map(|s| text::fld_text(s)).collect();
        secs.push(sec("홍수특보 발령", xs?));
    }
    secs.push(sec(
        "하천변 산책로 · 둔치주차장 · 세천 · 소교량",
        or(banks, 20, "대상 없음"),
    ));
    secs.push(sec(
        "하천 기준 대조",
        or(
            rv,
            10,
            &r.none(
                "하천 통제 · 대피 기준을 넘은 곳 없음(30㎜/h 3시간 지속 예보 · 누적 200㎜ + 30㎜/h)",
            ),
        ),
    ));
    secs.push(sec(
        "기준 · 유의",
        vec![
            "지하차도: 호우특보 발령 · 침수심 5㎝ 이상이면 통제. 4인 담당자(공무원 2 · 민간 1 · 경찰 1) — [[통제·대피 기준]]".into(),
            "하천: 30㎜/h 이상 3시간 지속 예보 · 홍수주의보면 통제".into(),
            "침수심 · CCTV · 제방 · 교량 수위는 대시보드에 없다 — 시군 · 현장 확인".into(),
        ],
    ));
    if let Some(j) = judicial(
        r,
        "통제",
        &[18, 4, 6, 11],
        &["대피", "시설"],
        "지하차도 · 하천 · 도로 통제에서",
    )? {
        secs.push(j);
    }
    secs.push(sec(
        "참고 — 위키 · 책자",
        r.refs(&[
            "통제·대피 기준",
            "인명피해 우려지역",
            "도로 침수 낙석 사면붕괴 확인사항",
            "판례 업무별 적용",
        ])?,
    ));
    let mut m = hdr(&o, sigun, "통제(지하차도 · 하천)");
    m.insert("sections".into(), Value::Array(secs));
    Some(m)
}

pub(super) fn msg(r: &R, sigun: Option<&str>) -> Option<Map<String, Value>> {
    let (o, sits) = scope(r, sigun)?;
    let rows = rows_of(&o, sigun);
    let cbs: Vec<String> = rows
        .iter()
        .filter(|x| x.cbs)
        .map(|x| format!("{} — 시간당 {}㎜ · 3시간 {}㎜", x.sigun, x.r1.g(), x.r3.g()))
        .collect();
    let fld = fld_scope(r, sigun)?;
    let near_hits = !hits(&sits, &["긴급대피", "사전대피"], &["met", "near"])?.is_empty();
    if calm(r, &o, &rows, !fld.is_empty() || near_hits) {
        return quiet(
            r,
            &o,
            sigun,
            &rows,
            "재난문자",
            &["재난문자 송출기준", "재난문자 표준문안"],
        );
    }
    let mut tbl: Vec<(String, String)> = Vec::new();
    for (a, b) in r.doc.rows("재난문자 표준문안")? {
        let k = crate::pyjson::strip(&a.replace("**", "")).to_owned();
        if !tbl.iter().any(|(x, _)| *x == k) {
            tbl.push((k, b));
        }
    }
    let mut want: Vec<String> = Vec::new();
    let mut lv2 = false;
    for s in &fld {
        lv2 |= Num::of(&s["fc"]["lv"])?.eq(Num::I(2));
    }
    if lv2 {
        want.push("홍수주의보".into());
    }
    if rows.iter().any(|x| !x.alerts.is_empty())
        && let Some(gn) = ["호우경보", "호우주의보"]
            .into_iter()
            .find(|gn| rows.iter().any(|x| x.alerts.iter().any(|a| a == gn)))
    {
        want.push(gn.into());
    }
    let em = !hits(&sits, &["긴급대피"], &["met"])?.is_empty();
    if em {
        want.push("대피명령 발령".into());
    }
    if !hits(&sits, &["사전대피"], &["met", "near"])?.is_empty() || em {
        want.push("사전대피권고".into());
    }
    let risk_relay = |fam: &str| {
        sits.iter().any(|s| {
            s.emds
                .iter()
                .any(|e| e.relay && e.risk.iter().any(|(f, n)| *f == fam && *n != 0))
        })
    };
    if risk_relay("산사태") {
        want.extend(["대응1".into(), "산사태 사전대비2".into()]);
    }
    if risk_relay("지하공간") {
        want.extend(["침수1".into(), "지하1".into()]);
    }
    let mut want = super::dedup(want);
    if want.is_empty() {
        want.push("사전대비1".into());
    }
    let mut texts: Vec<String> = want
        .iter()
        .filter_map(|k| {
            tbl.iter()
                .find(|(x, _)| x == k)
                .map(|(_, v)| format!("{k}: {v}"))
        })
        .collect();
    if texts.is_empty() {
        texts.push("위키 문안을 못 읽었다".into());
    }
    let mut secs = vec![sec(
        &format!("긴급재난문자 기준({}) — 기상청 송출", r.cbs_rule()),
        if cbs.is_empty() {
            vec![r.none("해당 없음")]
        } else {
            cbs
        },
    )];
    if !fld.is_empty() {
        let xs: Option<Vec<String>> = fld.iter().map(|s| text::fld_text(s)).collect();
        secs.push(sec(
            "홍수특보 — 홍수통제소장 송출, 시군은 송출 여부 확인",
            xs?,
        ));
    }
    secs.push(sec("상황에 맞는 표준문안 (90자 · ○○ 채우기)", texts));
    secs.push(sec(
        "송출 · 유의",
        vec![
            "대피 정보는 긴급재난문자 + 민방위 경보(사이렌) + 마을방송 + 현장 전파를 동시에 — [[통제·대피 기준]]".into(),
            "대피 지역 주변 주민에게도 알려 유입을 막는다 — [[대피명령 길라잡이]]".into(),
        ],
    ));
    secs.push(sec(
        "참고 — 위키 · 책자",
        r.refs(&[
            "재난문자 송출기준",
            "재난문자 표준문안",
            "대피명령 길라잡이",
        ])?,
    ));
    let mut m = hdr(&o, sigun, "재난문자");
    m.insert("sections".into(), Value::Array(secs));
    Some(m)
}

pub(super) fn brief(r: &R, sigun: Option<&str>) -> Option<Map<String, Value>> {
    let (o, sits) = scope(r, sigun)?;
    let rows = rows_of(&o, sigun);
    let t = when(&o.tm)?;
    let mg = main_groups(&o)?;
    let head = vec![
        format!(
            "{t} 현재 · 특보 {}{}",
            r.age.text(&if mg.is_empty() {
                "없음".to_owned()
            } else {
                mg.iter()
                    .map(|(n, s)| format!("{n} {}개 시군({})", s.len(), s.join("·")))
                    .collect::<Vec<_>>()
                    .join(" · ")
            }),
            if o.computed {
                " (산출 · 가상)"
            } else {
                ""
            }
        ),
        format!(
            "도 비상단계: {}",
            o.stage_name()
                .filter(|s| !s.is_empty())
                .map_or_else(|| r.no_stage("상시대비"), str::to_owned)
        ),
    ];
    let mut by24: Vec<&&Row> = rows.iter().collect();
    by24.sort_by(|a, b| {
        b.r24
            .f()
            .partial_cmp(&a.r24.f())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut rain = Vec::new();
    for x in by24 {
        if !(x.r24.truthy() || x.r1.truthy()) {
            continue;
        }
        let emd = x
            .emd3
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(x.emd1.as_deref())
            .unwrap_or("None");
        rain.push(format!(
            "{}: 시간당 {} · 3시간 {} · 24시간 {}㎜ (다우 {emd})",
            x.sigun,
            x.r1.g(),
            x.r3.g(),
            x.r24.g()
        ));
    }
    if rain.is_empty() {
        rain.push(r.none("비 없음"));
    }
    let hit = hits(&sits, &["긴급대피", "사전대피", "통제"], &["met"])?;
    let mut act = if hit.is_empty() {
        vec![r.none("기준 해당 없음")]
    } else {
        let xs: Option<Vec<String>> = hit
            .iter()
            .map(|(a, b, f, c)| Some(format!("{a} {} {f} {}", b.name, c["stage"].as_str()?)))
            .collect();
        vec![format!("{} — 기준 해당", few(xs?, 8))]
    };
    let relay = few(
        rows.iter().filter(|x| x.relay).map(|x| x.sigun.to_owned()),
        10,
    );
    act.push(format!(
        "상황전파 시군: {}",
        if relay.is_empty() { "없음" } else { &relay }
    ));
    let mut fc: Vec<&&Row> = rows.iter().filter(|x| zf(x.fc_sum).truthy()).collect();
    fc.sort_by(|a, b| {
        zf(b.fc_sum)
            .f()
            .partial_cmp(&zf(a.fc_sum).f())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut fcl = Vec::new();
    for x in fc.into_iter().take(5) {
        fcl.push(format!(
            "{} {} {}㎜(최대 시간당 {}㎜)",
            x.sigun,
            text::py_str(&x.fc_emd)?,
            x.fc_sum?.g(),
            x.fc_peak?.g()
        ));
    }
    if fcl.is_empty() {
        fcl.push(o.no_rain_fc());
    }
    let secs = vec![
        sec("1. 개요", head),
        sec("2. 시군별 강우(읍면동 최대 칸 · 격자 500m)", rain),
        sec("3. 기준 해당 · 조치", act),
        sec(
            &format!("4. 전망(초단기 앞으로 {}시간)", o.have.hours()),
            fcl,
        ),
        sec(
            "서식",
            vec![
                "표준 업무보고 1 · 2(기상상황 및 강우예상 · 호우 대처상황) 구성 — 18개 시군 강우량 · 다우지점 · 특보 · 레이더 ([[표준 문서 목록]])".into(),
                "다우지점은 관측소가 아니라 격자 최대 칸 읍면동이다 — 보고서에는 관측소 값(AWS)을 쓴다".into(),
            ],
        ),
        sec("참고 — 위키 · 책자", r.refs(&["표준 문서 목록", "위기경보와 비상단계"])?),
    ];
    let mut m = hdr(&o, sigun, "상황보고");
    m.insert("sections".into(), Value::Array(secs));
    Some(m)
}
