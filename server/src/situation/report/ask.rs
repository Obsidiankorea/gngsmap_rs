//! POST /api/ai/ask 의 규칙 쪽 — 파이썬 판 aireport.answer(예상 질문 q) · ask_free 의 맥락(자유 질문을 LLM 에 넘기기 전).
//!
//! 파이썬 판 없이(GN_NO_PYTHON)만 부른다(`crate::llm`) — 파이썬 판과 견주지 않는다(12-06 사용자 결정).
//! 숫자 · 기준 대조는 상황판단(`ai.situation`)과 보고(`aireport.report`)가 이미 한 것을 그대로 읽는다.
//! `_MISS`(위키 블록 문단을 못 찾음)는 파이썬 판처럼 프로세스 기억 — 예상 질문이 채우고 보고 '참고' 끝에 경고로, 위키 비우기가 지운다.

use std::{
    collections::BTreeSet,
    net::SocketAddr,
    sync::{Mutex, PoisonError},
};

use axum::http::HeaderMap;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::{
    CONTACTS, Q_SIG, R, WARN_H,
    body::{BASE_REFS, emd_line, field, site_name, stl},
    dedup,
    doc::splitlines,
    full, g, make_r, report_with, sec,
};
use crate::{
    AppState,
    situation::{brief8, compute, family_of, found, num::Num, prepare_with, text},
    wiki::lookup::Found,
};

/// aireport._MISS — 못 찾은 `[[문서#^ID]]`
static MISS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// 위키 비우기(`POST /api/ai/wiki/reset`)가 부른다 — aireport.reset_cache 의 `_MISS.clear()`
pub(crate) fn clear_miss() {
    MISS.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

/// _rule_warn 의 블록 문단 줄 — 못 찾은 것이 있을 때만
pub(super) fn miss_warn() -> Option<String> {
    let m = MISS.lock().unwrap_or_else(PoisonError::into_inner);
    (!m.is_empty()).then(|| {
        format!(
            "⚠️ 위키 문단을 못 찾았다 — {}. 예전 문장을 보였다 (블록 ID 확인, [[판정값]])",
            m.iter().cloned().collect::<Vec<_>>().join(", ")
        )
    })
}

/// `^(?:>\s*)+|^(?:\d+\.|[-*])\s+` — 앞의 콜아웃 '>' 들, 아니면 목록 머리 하나
fn strip_quote_or_list(s: &str) -> &str {
    if s.starts_with('>') {
        let mut t = s;
        while let Some(r) = t.strip_prefix('>') {
            t = r.trim_start();
        }
        return t;
    }
    strip_list(s)
}

/// `^(?:\d+\.|[-*])\s+`
fn strip_list(s: &str) -> &str {
    let rest = if let Some(r) = s.strip_prefix(['-', '*']) {
        r
    } else {
        let d = s.bytes().take_while(u8::is_ascii_digit).count();
        match s[d..].strip_prefix('.') {
            Some(r) if d > 0 => r,
            _ => return s,
        }
    };
    let t = rest.trim_start();
    if t.len() == rest.len() { s } else { t }
}

/// aireport._block(name, bid) — 끝에 ' ^bid' 가 붙은 줄
fn block_text(r: &R, name: &str, bid: &str) -> Option<String> {
    let t = r.doc.text(name)??;
    let tail = format!(" ^{bid}");
    for ln in splitlines(&t) {
        let ln = ln.trim_end();
        if let Some(head) = ln.strip_suffix(&tail) {
            let s = strip_quote_or_list(head.trim());
            return Some(strip_list(s).replace("**", "").trim().to_owned());
        }
    }
    None
}

/// aireport.block(link, fallback) — 못 찾으면 예전 문장과 `_MISS`
fn block(r: &R, link: &str, fallback: &str) -> String {
    let (name, bid) = link.split_once("#^").unwrap_or((link, ""));
    let key = format!("[[{link}]]");
    let mut m = MISS.lock().unwrap_or_else(PoisonError::into_inner);
    match block_text(r, name, bid) {
        Some(s) => {
            m.remove(&key);
            s
        }
        None => {
            m.insert(key);
            fallback.to_owned()
        }
    }
}

fn reff(r: &R, name: &str) -> String {
    r.doc.ref_(name).unwrap_or_else(|| format!("[[{name}]]"))
}

fn num_s(v: &Value) -> String {
    match Num::of(v) {
        Some(n) => n.repr(),
        None => text::py_str(v).unwrap_or_else(|| "None".into()),
    }
}

fn g_s(v: &Value) -> String {
    g(v).unwrap_or_else(|| num_s(v))
}

/// aireport.answer(base, qid, sigun)
pub(super) fn answer(r: &R, qid: &str, sigun: Option<&'static str>) -> Option<Value> {
    let mut secs: Vec<Value> = Vec::new();
    if qid == "book" {
        let mut names: Vec<String> = sigun.map(|s| full(s).to_owned()).into_iter().collect();
        names.extend(BASE_REFS.iter().map(|s| (*s).to_owned()));
        names.extend(
            ["재난문자 표준문안", "시군별 통제·대피계획", "상황판단회의"]
                .iter()
                .map(|s| (*s).to_owned()),
        );
        secs.push(sec(
            "책자 · 위키 페이지",
            dedup(names).iter().map(|n| reff(r, n)).collect(),
        ));
        secs.push(sec("연락처", vec![
            CONTACTS.to_owned(),
            "시군 상황실 · 스마트방재시스템 계정은 위키에 없다 — 원문 p.109~114 (위키 [[시군 상황관리반 행동매뉴얼]] '옮기지 않은 것')".into(),
        ]));
    } else if qid == "msg" {
        let rows = r.doc.rows("재난문자 표준문안").unwrap_or_default();
        let want = [
            "산사태",
            "대응1",
            "사전대비1",
            "대피",
            "호우경보",
            "호우주의보",
        ];
        let mut items: Vec<String> = rows
            .iter()
            .filter(|(a, _)| want.iter().any(|w| a.contains(w)))
            .take(8)
            .map(|(a, b)| format!("{a}: {b}"))
            .collect();
        if items.is_empty() {
            items.push("위키에서 문안 표를 못 읽었다".into());
        }
        secs.push(sec(
            "표준문안(위키 [[재난문자 표준문안]] — 90자, ○○에 시각 · 지역 · 대피소)",
            items,
        ));
        secs.push(sec(
            "송출 기준",
            vec![
                reff(r, "재난문자 송출기준"),
                format!("{} — 기상청 긴급재난문자", r.cbs_rule()),
            ],
        ));
    } else if let Some(sg) = sigun {
        answer_sigun(r, qid, sg, &mut secs)?;
    } else {
        answer_all(r, qid, &mut secs)?;
    }
    if secs.is_empty() {
        let msg = if Q_SIG.iter().any(|(k, _)| *k == qid) {
            "이 질문은 시군을 고른 뒤에 답한다"
        } else {
            "모르는 질문"
        };
        secs.push(sec("답", vec![msg.into()]));
    }
    // 받지 못한 자료 — 문안 · 연락처 말고는 모두 지금 자료로 답한다(정상이면 없다)
    if !["book", "msg"].contains(&qid) {
        let warn = r.warn();
        if !warn.is_empty() {
            secs.insert(0, sec(WARN_H, warn));
        }
    }
    Some(json!({"sections": secs, "source": "규칙(대시보드 수치 + 위키)"}))
}

fn answer_sigun(r: &R, qid: &str, sg: &'static str, secs: &mut Vec<Value>) -> Option<()> {
    let s = r.sit(sg)?;
    let sb = r.sites_by(sg)?;
    let fam_of = |x: &crate::wiki::lookup::Site| family_of(Found::field(x, "유형"));
    match qid {
        "order" => {
            let mut items = Vec::new();
            for e in s.emds.iter().filter(|e| !e.risk.is_empty()).take(6) {
                items.push(emd_line(&s, e, &sb)?);
            }
            secs.push(sec("먼저 볼 읍면동", items));
        }
        "sites" => {
            let items: Vec<String> = sb
                .iter()
                .flat_map(|(e, xs)| xs.iter().map(move |x| (e, x)))
                .filter(|(_, x)| fam_of(x) == "산사태")
                .map(|(e, x)| {
                    format!(
                        "{e} — {} {}({}, {}명) · 대피기준 '{}' · 대피장소 {}",
                        field(x, "유형"),
                        site_name(x),
                        field(x, "리"),
                        field(x, "인원"),
                        field(x, "대피기준"),
                        field(x, "대피장소")
                    )
                })
                .collect();
            let h = format!("산사태 지구 {}곳 (위키 [[{}]])", items.len(), full(sg));
            let mut items: Vec<String> = items.into_iter().take(30).collect();
            if items.is_empty() {
                items.push("없음".into());
            }
            secs.push(sec(&h, items));
        }
        "control" => {
            let mut items: Vec<String> = sb
                .iter()
                .flat_map(|(e, xs)| xs.iter().map(move |x| (e, x)))
                .filter(|(_, x)| matches!(fam_of(x), "하천" | "지하공간"))
                .map(|(e, x)| {
                    let to = match field(x, "대피장소") {
                        "" => field(x, "대피기준"),
                        t => t,
                    };
                    format!(
                        "{e} — {} {}({}) · {to}",
                        field(x, "유형"),
                        site_name(x),
                        field(x, "리")
                    )
                })
                .take(30)
                .collect();
            if items.is_empty() {
                items.push("없음".into());
            }
            secs.push(sec("통제 대상(하천변 · 둔치 · 지하차도 · 지하공간)", items));
            secs.push(sec("기준", vec!["지하차도: 호우특보 발령 시 통제 · 하천: 30㎜/h 이상 3시간 지속 예보 시 통제 (위키 [[통제·대피 기준]])".into()]));
        }
        "evac" => {
            let mut items = Vec::new();
            for e in &s.emds {
                for (fam, cs) in &e.ladders {
                    for c in cs {
                        let (stage, st, rule) =
                            (c["stage"].as_str()?, c["st"].as_str()?, c["rule"].as_str()?);
                        let word = match st {
                            "met" => "해당",
                            "near" => "가까움",
                            "unknown" => "모름(자료 없음)",
                            _ => continue,
                        };
                        if stage != "통제" {
                            items.push(format!("{} {fam} {stage} — {rule}: {word}", e.name));
                        }
                    }
                }
                if let Some((rule, conds, _)) = e.sites.first()
                    && !conds.is_empty()
                {
                    let parts: Vec<String> = conds
                        .iter()
                        .map(|c| {
                            format!(
                                "{} {}㎜(기준 {})",
                                text::py_str(&c["label"]).unwrap_or_default(),
                                num_s(&c["now"]),
                                g_s(&c["mm"])
                            )
                        })
                        .collect();
                    items.push(format!(
                        "{} 지구 원문 '{rule}' — 지금 {}",
                        e.name,
                        parts.join(", ")
                    ));
                }
            }
            let mut items: Vec<String> = items.into_iter().take(20).collect();
            if items.is_empty() {
                items.push(r.none("가까운 기준 없음"));
            }
            secs.push(sec("대피 기준 대조", items));
            secs.push(sec(
                "주의",
                vec![
                    "원문의 그리고/또는 · 토양함수 같은 붙은 조건은 판정하지 않는다".into(),
                    "대피명령은 시장·군수 권한 (위키 [[대피명령 길라잡이]])".into(),
                ],
            ));
        }
        _ => {}
    }
    Some(())
}

fn answer_all(r: &R, qid: &str, secs: &mut Vec<Value>) -> Option<()> {
    let o = r.ov()?;
    let rows = &o.rows;
    match qid {
        "relay" => {
            let mut items: Vec<String> = rows
                .iter()
                .filter(|x| x.relay)
                .map(|x| {
                    format!(
                        "{} — {} 시간당 {}㎜ · 24시간 {}㎜",
                        x.sigun,
                        x.emd1.as_deref().unwrap_or("None"),
                        x.r1.g(),
                        x.r24.g()
                    )
                })
                .collect();
            if items.is_empty() {
                items.push(r.none("없음"));
            }
            secs.push(sec(&format!("상황전파 대상({})", r.relay_rule()), items));
            secs.push(sec(
                "전파 방법",
                vec![
                    block(
                        r,
                        "시군 상황관리반 행동매뉴얼#^전파",
                        "두 경우 모두 유선으로 시군 재난상황실에 전파한다.",
                    ),
                    block(
                        r,
                        "시군 상황관리반 행동매뉴얼#^기록",
                        "기록할 것: 수신자 ↔ 송신자, 통화시간, 통화내용.",
                    ),
                    format!(
                        "문안 예시 · 근거 — {}",
                        reff(r, "시군 상황관리반 행동매뉴얼")
                    ),
                ],
            ));
        }
        "stage" => {
            let now = if text::truthy(&o.stage) {
                format!(
                    "{} — {}",
                    text::py_str(&o.stage["stage"])?,
                    text::py_str(&o.stage["why"])?
                )
            } else {
                r.no_stage("호우특보 없음 — 상시대비")
            };
            secs.push(sec("지금", vec![now]));
            let (a, b) = (
                r.rule("비상1단계_호우주의보_시군"),
                r.rule("비상2단계_호우경보_시군"),
            );
            secs.push(sec(
                "단계 기준(호우)",
                vec![
                    format!("초기대응: 주의보 {}개 시군 이하", a - 1),
                    format!("비상 1단계: 주의보 {a}개 시군 이상 · 경보 {}개 이하", b - 1),
                    format!("비상 2단계: 경보 {b}개 시군 이상 · 국지적 피해"),
                    "비상 3단계: 광역적 경보 · 광역적 피해".into(),
                    format!(
                        "{} — {}",
                        block(
                            r,
                            "위기경보와 비상단계#^특보제외",
                            "단계 기준이 되는 특보에서 도서지역 · 산지 · 먼바다는 제외한다."
                        ),
                        reff(r, "위기경보와 비상단계")
                    ),
                ],
            ));
        }
        "evac" => {
            let mut items = Vec::new();
            for x in rows.iter().filter(|x| x.relay || !x.alerts.is_empty()) {
                let s = r.sit(x.sigun)?;
                for e in &s.emds {
                    for (fam, cs) in &e.ladders {
                        for c in cs {
                            let (stage, st, rule) =
                                (c["stage"].as_str()?, c["st"].as_str()?, c["rule"].as_str()?);
                            if let Some(w) = stl(st)
                                && stage != "통제"
                            {
                                items.push(format!(
                                    "{} {} {fam} {stage} — {rule}: {w}",
                                    x.sigun, e.name
                                ));
                            }
                        }
                    }
                }
            }
            let mut items: Vec<String> = items.into_iter().take(25).collect();
            if items.is_empty() {
                items.push(r.none("없음"));
            }
            secs.push(sec("대피 기준 해당 · 가까움", items));
        }
        "control" => {
            const KINDS: [&str; 5] = [
                "지하차도",
                "하천변산책로",
                "둔치주차장",
                "지하시설,지하주차장,지하상가",
                "반지하주택가",
            ];
            let mut items = Vec::new();
            for x in rows.iter().filter(|x| !x.alerts.is_empty()) {
                let f = found(r.cx, x.sigun)?;
                let parts: Vec<String> = KINDS
                    .iter()
                    .filter_map(|t| {
                        let n = f
                            .sites
                            .iter()
                            .filter(|s| Found::field(s, "유형") == Some(*t))
                            .count();
                        (n > 0).then(|| format!("{t} {n}"))
                    })
                    .collect();
                if !parts.is_empty() {
                    items.push(format!(
                        "{}({}) — {}",
                        x.sigun,
                        x.alerts.join(", "),
                        parts.join(" · ")
                    ));
                }
            }
            if items.is_empty() {
                items.push(r.age.text("없음"));
            }
            secs.push(sec("특보 시군의 통제 대상(위키 우려지역)", items));
            secs.push(sec(
                "기준",
                vec![format!(
                    "지하차도는 호우특보 발령 시 통제 · 하천은 30㎜/h 3시간 지속 예보 시 통제 — {}",
                    reff(r, "통제·대피 기준")
                )],
            ));
        }
        "forecast" => {
            let mut fc: Vec<_> = rows
                .iter()
                .filter_map(|x| x.fc_sum.filter(|v| v.truthy()).map(|v| (x, v)))
                .collect();
            // sorted(key=-fc_sum) — 안정 정렬
            fc.sort_by(|a, b| {
                b.1.f()
                    .partial_cmp(&a.1.f())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut items: Vec<String> = fc
                .iter()
                .take(8)
                .map(|(x, v)| {
                    format!(
                        "{} {} — 앞으로 {}시간 {}㎜(최대 시간당 {}㎜)",
                        x.sigun,
                        text::py_str(&x.fc_emd).unwrap_or_else(|| "None".into()),
                        o.have.hours(),
                        v.g(),
                        x.fc_peak.map_or_else(|| "None".into(), Num::g)
                    )
                })
                .collect();
            if items.is_empty() {
                items.push(o.no_rain_fc());
            }
            let h = format!("초단기 예보(앞으로 {}시간, 읍면동 최대)", o.have.hours());
            secs.push(sec(&h, items));
            secs.push(sec(
                "주의",
                vec![
                    "초단기 예보 시우량은 30㎜ 에서 막혀 온다 — 그 위는 기상청 예보문 · 특보로 확인"
                        .into(),
                ],
            ));
        }
        _ => {}
    }
    Some(())
}

// ── 자유 질문 맥락(aireport.ask_free 가 LLM 에 주는 [지금 상황]) ─────────────

/// 판단 기록(사람이 누른 결정, 새것부터 12)
fn decisions(con: &Connection, sigun: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = con.prepare(
        "SELECT at, act, emd, fam, stage, pct, eta, note FROM decision WHERE sigun=?1 AND gone IS NULL ORDER BY id DESC LIMIT 12",
    )?;
    let rows = st.query_map([sigun], |r| {
        let at: String = r.get(0)?;
        let act: String = r.get(1)?;
        let opt = |i: usize| -> rusqlite::Result<String> {
            Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default())
        };
        let (emd, fam, stage) = (opt(2)?, opt(3)?, opt(4)?);
        let pct: Option<i64> = r.get(5)?;
        let eta = opt(6)?;
        let note = opt(7)?;
        let mut s = format!(
            "- {} {act} {emd} {fam} {stage}",
            crate::py::slice(&at, 5, 16)
        );
        if let Some(p) = pct {
            s += &format!(" · 그때 {p}%");
        }
        if !eta.is_empty() {
            s += &format!(" · {eta}시 예상");
        }
        if !note.is_empty() {
            s += &format!(" — {note}");
        }
        Ok(s)
    })?;
    rows.collect()
}

/// 지구 지역 여건 — `/api/districts/all` 의 그 시군 지구 중 경고(lv w) 꼬리표가 있는 것(많은 차례로 25)
fn district_flags(r: &R, sigun: &str) -> Vec<String> {
    let cx = r.cx;
    let Ok(Some(all)) =
        crate::geocode::districts_all(cx.con, cx.cache, &cx.mem.river, &cx.mem.safety)
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for d in all["rows"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if d["sigun"] != sigun {
            continue;
        }
        let w: Vec<&str> = d["tf"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|f| f["lv"] == "w")
            .filter_map(|f| f["t"].as_str())
            .collect();
        if w.is_empty() {
            continue;
        }
        out.push(format!(
            "{} {}({}): {}",
            d["emd"].as_str().unwrap_or_default(),
            d["name"].as_str().unwrap_or_default(),
            d["fam"].as_str().unwrap_or_default(),
            w.join(" · ")
        ));
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.matches('·').count()));
    out.truncate(25);
    out
}

/// [지금 상황] 글
fn context(r: &R, sigun: Option<&'static str>) -> Option<String> {
    let rep = report_with(r, sigun, "all", None)?;
    let mut parts = Vec::new();
    for s in rep["sections"].as_array()? {
        let items: Vec<String> = s["items"]
            .as_array()?
            .iter()
            .map(|i| format!("- {}", i.as_str().unwrap_or_default()))
            .collect();
        parts.push(format!(
            "[{}]\n{}",
            s["h"].as_str().unwrap_or_default(),
            items.join("\n")
        ));
    }
    let mut ctx = parts.join("\n");
    if let Some(sg) = sigun {
        let b = brief8(r.cx, sg).ok()??;
        ctx += &format!("\n\n[읍면동 수치]\n{b}");
        let tl = district_flags(r, sg);
        if !tl.is_empty() {
            ctx += "\n\n[지구 지역 여건(지형 · 과거 침수흔적 — 강우 판정 % 와 별개, 대피 판단 때 함께 볼 것)]\n";
            ctx += &tl
                .iter()
                .map(|x| format!("- {x}"))
                .collect::<Vec<_>>()
                .join("\n");
        }
        let dec = decisions(r.cx.con, sg).ok()?;
        if !dec.is_empty() {
            ctx += "\n\n[판단 기록(사람이 누른 결정, 새것부터)]\n";
            ctx += &dec.join("\n");
        }
    }
    Some(ctx)
}

// ── 들어오는 곳(crate::llm) ─────────────────────────────────────────

/// 예상 질문 답 — 셀 수 없으면 None(부르는 쪽 503)
pub(crate) async fn ask_preset(
    app: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    qid: String,
    sigun: Option<&'static str>,
) -> Option<Value> {
    if !crate::nopy::on() {
        return None;
    }
    let w = crate::wiki::SWITCH.get()?.clone();
    let (db, mem) = prepare_with(app, peer, headers).await?;
    let wk = w.clone();
    compute(db, w, mem, "예상 질문", move |cx| {
        Ok(make_r(cx, &wk).and_then(|r| answer(&r, &qid, sigun)))
    })
    .await
}

/// 자유 질문 맥락 — 셀 수 없으면 None
pub(crate) async fn ask_context(
    app: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
    sigun: Option<&'static str>,
) -> Option<String> {
    if !crate::nopy::on() {
        return None;
    }
    let w = crate::wiki::SWITCH.get()?.clone();
    let (db, mem) = prepare_with(app, peer, headers).await?;
    let wk = w.clone();
    let v = compute(db, w, mem, "자유 질문 맥락", move |cx| {
        Ok(make_r(cx, &wk)
            .and_then(|r| context(&r, sigun))
            .map(Value::String))
    })
    .await?;
    v.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{strip_list, strip_quote_or_list};

    #[test]
    fn block_strip_like_python() {
        // re.sub(r"^(?:>\s*)+|^(?:\d+\.|[-*])\s+", "", s) 다음 re.sub(r"^(?:\d+\.|[-*])\s+", "", s)
        assert_eq!(strip_quote_or_list("> > - 두 경우"), "- 두 경우");
        assert_eq!(strip_list(strip_quote_or_list("> > - 두 경우")), "두 경우");
        assert_eq!(strip_quote_or_list("12. 기록"), "기록");
        assert_eq!(strip_quote_or_list("-기록"), "-기록");
        assert_eq!(strip_quote_or_list("* **굵게**"), "**굵게**");
        assert_eq!(strip_list("3.x"), "3.x");
    }
}
