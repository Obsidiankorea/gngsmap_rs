//! 현장 링크 페이지 '지금 비와 기준' — 파이썬 판 reply.gauge · weather · rain_card(판정 줄을 추린 것).

use std::{net::SocketAddr, sync::Arc};

use axum::{
    Extension,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, Method, header},
    response::Response,
};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use super::{Obj, Params, STAGES, build, more, nul, py_sum};
use crate::{
    AppState, clock,
    forecast::Have,
    meeting::{SIGUN_FULL, fmt_g},
    ported, proxy, runtime, setting,
    situation::{Ctx, compute, forecast, num::Num, py_str, truthy},
    wiki::Wiki,
};

/// reply._mm
fn mm(v: Num) -> String {
    format!("{}㎜", fmt_g(v.f()))
}

/// reply.weather — 그 지역 '지금 날씨' 한 묶음(특보 · 예비특보 · 지금 비 · 앞으로)
fn weather(
    cx: &Ctx,
    sg: &str,
    emd: &Value,
    rain: &Value,
    tm: &Value,
    warn: &[&str],
) -> anyhow::Result<Option<Value>> {
    let Some((al, age)) = crate::situation::alert_data(cx.con)? else {
        return Ok(None);
    };
    // groups · pending — 파이썬 판이 예외를 삼키는 꼴(글 아닌 at 등)은 넘긴다
    let mut alerts = Vec::new();
    let groups = match al.get("groups") {
        None => &Vec::new(),
        Some(Value::Array(a)) => a,
        Some(_) => return Ok(None),
    };
    for g in groups {
        let Some(go) = g.as_object() else {
            return Ok(None);
        };
        let siguns = match go.get("siguns") {
            None => &Vec::new(),
            Some(Value::Array(a)) => a,
            Some(_) => return Ok(None),
        };
        if !siguns.iter().any(|x| x == sg) {
            continue;
        }
        let Some(name) = go.get("name") else {
            return Ok(None);
        };
        let at_ = match go.get("at") {
            Some(Value::Object(o)) => o.get(sg).cloned().unwrap_or(Value::Null),
            Some(x) if truthy(x) => return Ok(None),
            _ => Value::Null,
        };
        let at_ = if truthy(&at_) {
            at_
        } else {
            go.get("tmfc").cloned().unwrap_or(Value::Null)
        };
        alerts.push(json!({"name": name, "at": at_}));
    }
    let mut pending = Vec::new();
    let pend = match al.get("pending") {
        None => &Vec::new(),
        Some(Value::Array(a)) => a,
        Some(_) => return Ok(None),
    };
    for x in pend {
        let Some(xo) = x.as_object() else {
            return Ok(None);
        };
        if xo.get("sigun").and_then(Value::as_str) == Some(sg) {
            pending.push(json!({"name": xo.get("name"), "at": xo.get("tmfc")}));
        }
    }
    let fc = forecast::forecast(cx.con, 6, clock::now(), Some(sg))?;
    let have = Have::read(cx.con, &fc, clock::now())?;
    let mut fco = Value::Null;
    let mut tmfc = Value::Null;
    let e = fc
        .get("emd_sigun")
        .and_then(Value::as_array)
        .and_then(|xs| xs.iter().find(|x| x.get("emd") == Some(emd)));
    if let Some(e) = e.filter(|e| truthy(e))
        && let Some(d) = e.get("d").filter(|d| truthy(d))
    {
        let dd: Vec<Num> = match d.as_array() {
            Some(a) => match a.iter().map(Num::of).collect::<Option<_>>() {
                Some(x) => x,
                None => return Ok(None),
            },
            None => return Ok(None),
        };
        let lab = match fc.get("labels") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut i = 0;
        for (k, x) in dd.iter().enumerate() {
            if x.gt(dd[i]) {
                i = k;
            }
        }
        fco = json!({"h3": py_sum(&dd[..dd.len().min(3)]).round1().json(), "h6": py_sum(&dd).round1().json(),
                     "peak": dd[i].json(), "peak_at": lab.get(i).cloned().unwrap_or(Value::Null)});
        tmfc = fc.get("tmfc").cloned().unwrap_or(Value::Null);
    }
    let mut lines: Vec<String> = Vec::new();
    let mut a: Vec<String> = Vec::new();
    for x in &alerts {
        let (Some(n), Some(t)) = (py_str(&x["name"]), py_str(&x["at"])) else {
            return Ok(None);
        };
        a.push(if truthy(&x["at"]) {
            format!("{n} 발효 중({t}~)")
        } else {
            format!("{n} 발효 중")
        });
    }
    for x in &pending {
        if !truthy(&x["name"]) {
            continue;
        }
        let (Some(n), Some(t)) = (py_str(&x["name"]), py_str(&x["at"])) else {
            return Ok(None);
        };
        a.push(if truthy(&x["at"]) {
            format!("{n} 예비특보({t})")
        } else {
            format!("{n} 예비특보")
        });
    }
    lines.push(if age.late {
        let was = if a.is_empty() {
            "없음".to_owned()
        } else {
            a.join(" · ")
        };
        format!("특보 {}.", age.text(&was))
    } else if a.is_empty() {
        "특보 없음.".into()
    } else {
        format!("{}.", a.join(" · "))
    });
    let mut now = Vec::new();
    for (k, h) in [("시간당", "1h"), ("3시간", "3h"), ("24시간", "24h")] {
        match rain.get(h) {
            None | Some(Value::Null) => {}
            Some(v) => match Num::of(v) {
                Some(x) => now.push(format!("{k} {}", mm(x))),
                None => return Ok(None),
            },
        }
    }
    if !now.is_empty() {
        lines.push(format!("지금 {}.", now.join(" · ")));
    }
    // 강수 자료가 멈췄거나 빠졌으면 — 받는 사람은 상황판단 창을 보지 못한다
    lines.extend(warn.iter().map(|x| format!("{x}.")));
    if let Value::Object(f) = &fco {
        let n = |k: &str| Num::of(&f[k]);
        let (Some(h3), Some(h6), Some(pk)) = (n("h3"), n("h6"), n("peak")) else {
            return Ok(None);
        };
        if h6.gt(Num::I(0)) {
            let tail = if truthy(&f["peak_at"]) {
                let Some(pa) = py_str(&f["peak_at"]) else {
                    return Ok(None);
                };
                format!(", {pa}시쯤 시간당 {}로 가장 셈.", mm(pk))
            } else {
                ".".into()
            };
            let n = have.hours();
            lines.push(if n > 3 {
                format!("앞으로 3시간 {} · {n}시간 {} 더{tail}", mm(h3), mm(h6))
            } else {
                format!("앞으로 {n}시간 {} 더{tail}", mm(h6))
            });
        } else {
            lines.push(format!("앞으로 {}시간 비 예보 없음.", have.hours()));
        }
    } else if let Some(m) = have.vsrt_miss() {
        lines.push(format!("{m} — 앞으로 올 비를 알 수 없음."));
    }
    Ok(Some(
        json!({"alerts": alerts, "pending": pending, "rain": rain, "fc": fco, "lines": lines, "tm": tm, "tmfc": tmfc,
               "alert_at": age.at(), "alert_late": age.late, "fc_n": have.n}),
    ))
}

/// reply._icon — 0 비 없음 · 1 약한 비 · 2 비 · 3 강한 비
fn icon(h1: Option<Num>) -> Value {
    match h1 {
        None => Value::Null,
        Some(h) if h.f() <= 0.0 => json!(0),
        Some(h) if h.f() < 3.0 => json!(1),
        Some(h) if h.f() < 15.0 => json!(2),
        Some(_) => json!(3),
    }
}

/// reply.gauge 의 답(판정 줄을 추린 것) — 판정을 이미 센 d 에서. None 이면 넘김
fn gauge_of(cx: &Ctx, d: &Value, rid: &str, sg: &str) -> anyhow::Result<Option<Value>> {
    let Some(r) = d["rows"]
        .as_array()
        .and_then(|rs| rs.iter().find(|x| x["id"] == rid))
    else {
        return Ok(Some(json!({})));
    };
    let b = &r["b"]["grid"];
    if !truthy(b) {
        return Ok(Some(json!({})));
    }
    let sr = match b.get("series") {
        Some(s) if truthy(s) => s,
        _ => nul(),
    };
    let rain = &b["rain"];
    let warn: Vec<&str> = d["warn_rain"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let Some(w) = weather(cx, sg, &r["emd"], rain, &d["tm"], &warn)? else {
        return Ok(None);
    };
    let mut st = Obj::new();
    let mut stages = Vec::new();
    if let Value::Object(bs) = &b["st"] {
        for k in STAGES {
            let Some(c) = bs.get(k) else { continue };
            let mut m = Obj::new();
            for x in [
                "pct", "met", "unk", "eta", "eta_h", "rule", "partial", "parts",
            ] {
                m.insert(x.into(), c.get(x).cloned().unwrap_or(Value::Null));
            }
            st.insert(k.into(), Value::Object(m));
            let state = if truthy(&c["met"]) {
                "need"
            } else if truthy(&c["unk"]) {
                "unk"
            } else if c.get("eta").is_some_and(truthy) {
                "soon"
            } else {
                "wait"
            };
            stages.push(json!({"k": k, "state": state, "pct": c["pct"], "eta": c.get("eta")}));
        }
    }
    let list = |k: &str| match sr.get(k) {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let (pl, t) = (list("pl"), list("t"));
    let mut out = json!({
        "weather": w, "at": d["computed_at"], "tm": d["tm"], "basis": "기상청 격자", "fam": r["fam"],
        "rule": if truthy(&r["rule"]) { r["rule"].clone() } else { json!("") }, "where": r["where"],
        "rain": rain, "top": b["top"], "site": b["site"], "site_slide": b.get("site_slide").is_some_and(truthy),
        "site_unk": b.get("site_unk").is_some_and(truthy),
        "site_parts": if b.get("site_parts").is_some_and(truthy) { b["site_parts"].clone() } else { json!([]) },
        "st": st, "series": {"t": t, "v": list("v")},
    });
    // rain_card
    let o = out.as_object_mut().ok_or_else(|| anyhow::anyhow!("obj"))?;
    let h1 = match rain.get("1h") {
        None | Some(Value::Null) => None,
        Some(v) => match Num::of(v) {
            Some(x) => Some(x),
            None => return Ok(None),
        },
    };
    o.insert("stages".into(), json!(stages));
    let p0 = pl.first();
    o.insert(
        "now".into(),
        json!({"h1": rain.get("1h"), "m15": p0.map_or(Value::Null, |p| p[2].clone()), "icon": icon(h1)}),
    );
    if let Some(p) = p0.filter(|p| !p[0].is_null()) {
        o.insert(
            "acc".into(),
            json!({"mm": p[0], "label": if r["fam"] == "산사태" { "24시간" } else { "48시간까지" }}),
        );
    }
    let mut nx = Vec::new();
    let mut nxs = Vec::new();
    for i in 0..6usize.min(t.len()).min(pl.len().saturating_sub(1)) {
        let v = &pl[i + 1][1];
        if !v.is_null() {
            let Some(x) = Num::of(v) else { return Ok(None) };
            nxs.push(x);
            nx.push(json!({"t": t[i], "mm": v}));
        }
    }
    if !nx.is_empty() {
        o.insert("next".into(), json!(nx));
        o.insert("fc6".into(), py_sum(&nxs).round1().json());
    }
    let pp = list("pp");
    let past: Vec<Value> = pp[pp.len().saturating_sub(6)..]
        .iter()
        .map(|x| x[1].clone())
        .filter(|v| !v.is_null())
        .collect();
    if !past.is_empty() {
        o.insert("past".into(), json!(past));
    }
    let mut ys: Vec<f64> = Vec::new();
    for a in list("site") {
        if matches!(a["kind"].as_str(), Some("band" | "rect")) && truthy(&a["y"]) {
            let Some(y) = a["y"].as_f64() else {
                return Ok(None);
            };
            ys.push(y);
        }
    }
    if let Some(m) = ys.into_iter().reduce(|a, b| if b < a { b } else { a }) {
        o.insert("hline".into(), json!(m));
    }
    if truthy(&r["pos"]) && !truthy(&r["approx"]) {
        o.insert("pos".into(), r["pos"].clone());
    }
    Ok(Some(out))
}

/// 현장 링크 손님은 로그인하지 않는다 — 파이썬 판에 묻는 것은 Rust 의 기계 열쇠(GN_API_KEY)로
fn machine_headers(from: &HeaderMap) -> Option<HeaderMap> {
    let key = std::env::var("GN_API_KEY")
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())?;
    let mut h = HeaderMap::new();
    h.insert("x-gn-key", HeaderValue::from_str(&key).ok()?);
    if let Some(host) = from.get(header::HOST) {
        h.insert(header::HOST, host.clone());
    }
    Some(h)
}

/// `/r/{token}/gauge` 의 token
pub(super) fn token_of(path: &str) -> Option<&str> {
    let t = path.strip_prefix("/r/")?.strip_suffix("/gauge")?;
    (!t.is_empty() && !t.contains('/') && !t.contains('%')).then_some(t)
}

pub async fn gauge(
    State(app): State<AppState>,
    Extension(w): Extension<Arc<Wiki>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let tok = token_of(req.uri().path()).map(str::to_owned);
    let got = match (tok, req.uri().query()) {
        (Some(t), None) => gauge_answer(&app, &w, peer, method, headers, t).await,
        _ => None,
    };
    match got {
        Some(v) => ported::stamp(ported::json(&v)),
        None => proxy::send(&app.up, peer, req).await,
    }
}

async fn gauge_answer(
    app: &AppState,
    w: &Arc<Wiki>,
    peer: SocketAddr,
    method: Method,
    headers: HeaderMap,
    tok: String,
) -> Option<Value> {
    if method != Method::GET || headers.contains_key(header::RANGE) {
        return None;
    }
    let db = app.db.clone()?;
    // 상황판단과 같은 문 — 파이썬 판이 시간 기억을 껐을 때만(시군이 경남이 아니어서 `{}` 인 답도 그 뒤에)
    if !crate::nopy::on() && !runtime::ai_nocache(&db.state) {
        return None;
    }
    // _link(token) → rid(없는 링크 404 는 파이썬 판이), 그 rid 의 시군 · 받는 곳 local
    let job = tokio::task::spawn_blocking(
        move || -> anyhow::Result<Option<(String, Option<String>)>> {
            let con = db.open()?;
            if !setting::origin_local(&con)? {
                return Ok(None);
            }
            let rid: Option<Option<String>> = con
                .query_row("SELECT rid FROM duty_link WHERE token=?1", [&tok], |r| {
                    r.get(0)
                })
                .optional()?;
            let Some(Some(rid)) = rid else {
                return Ok(None);
            };
            let sg: Option<Option<String>> = con
                .query_row("SELECT sigun FROM duty_link WHERE rid=?1", [&rid], |r| {
                    r.get(0)
                })
                .optional()?;
            let Some(sg) = sg else {
                return Ok(None);
            };
            Ok(Some((rid, sg)))
        },
    );
    let (rid, sg_full) = job.await.ok()?.ok()??;
    // next(k for k, v in SIGUN_FULL.items() if v == sg_full or k == sg_full) — 없으면 {}
    let Some(sg) = sg_full.and_then(|f| {
        SIGUN_FULL
            .iter()
            .find(|(k, v)| *v == f || *k == f)
            .map(|(k, _)| (*k).to_owned())
    }) else {
        return Some(json!({}));
    };
    // 로그인한 손님이면 그 쿠키로, 아니면 기계 열쇠로 묻는다(파이썬 판은 자기 자신에게 '이 컴퓨터'로 묻는다)
    let ask_h = if crate::nopy::on() || ported::allowed(app, method, headers.clone()).await {
        headers
    } else {
        machine_headers(&headers)?
    };
    let (db, mem) = crate::situation::prepare_with(app, peer, &ask_h).await?;
    let m = more(app, peer, &ask_h).await?;
    let p = Params {
        sigun: sg.clone(),
        k: 1.0,
        add_h: 0.0,
        add_24: 0.0,
        series: true,
        sb: Some("grid"),
        min: 0.0,
        keep: None,
    };
    compute(db, w.clone(), mem, "현장 링크 판정", move |cx| {
        let Some(d) = build(cx, &m, &p)? else {
            return Ok(None);
        };
        gauge_of(cx, &d, &rid, &sg)
    })
    .await
}
