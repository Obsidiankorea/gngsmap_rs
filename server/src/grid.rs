//! GET /api/grid/* 중 계산이 없는 것 — 파이썬 판 main.api_grid_geo · api_grid_cases · api_grid_case ·
//! api_grid_flow(`case=` 만) · api_grid(저장한 격자 파일을 그대로 내주는 층만).
//!
//! 격자를 더하거나 펼치는(numpy) 경로 · 누적 · 단기 합은 gridcalc 가, 합성 격자(`test`) · 사례 층 · AWS 면 · emdday · testrain 은
//! 파이썬 판 없이(GN_NO_PYTHON)만 gridcalc 가 — 그 밖은 파이썬 판으로 넘긴다(PORTING.md).

use std::{net::SocketAddr, path::Path as FsPath, sync::LazyLock};

use axum::{
    extract::{ConnectInfo, Path, RawQuery, Request, State, rejection::PathRejection},
    http::{HeaderName, HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use crate::{AppState, gridcalc, ported, proxy};

/// server/data/geo 의 지도 자료(이 저장소가 원본, 바이너리에 넣는다).
/// (이름, 형식 — None 이면 이미 gzip 이라 Content-Encoding 으로, 내용)
pub(crate) const GEO_FILES: [(&str, Option<&str>, &[u8]); 7] = [
    (
        "gyeongnam.topo.json",
        Some("application/json"),
        include_bytes!("../data/geo/gyeongnam.topo.json"),
    ),
    (
        "grids.json",
        Some("application/json"),
        include_bytes!("../data/geo/grids.json"),
    ),
    (
        "stations.json",
        Some("application/json"),
        include_bytes!("../data/geo/stations.json"),
    ),
    (
        "emd.topo.json",
        Some("application/json"),
        include_bytes!("../data/geo/emd.topo.json"),
    ),
    (
        "ri.topo.json",
        Some("application/json"),
        include_bytes!("../data/geo/ri.topo.json"),
    ),
    (
        "mask_sigun.u8.gz",
        None,
        include_bytes!("../data/geo/mask_sigun.u8.gz"),
    ),
    (
        "mask_emd.u16.gz",
        None,
        include_bytes!("../data/geo/mask_emd.u16.gz"),
    ),
];

/// 재현 사례 server/data/cases/map/{사례}/meta.json — 이름 순(파이썬 판 listing 의 sorted glob 과 같게).
const CASES: [(&str, &str); 1] = [(
    "geoje-20260816",
    include_str!("../data/cases/map/geoje-20260816/meta.json"),
)];

/// 격자 이름 → (행 수, 열 수) — 파이썬 판 gridstore.shape
static SHAPES: LazyLock<Vec<(String, (u64, u64))>> = LazyLock::new(|| {
    let geo: Value = serde_json::from_slice(GEO_FILES[1].2).unwrap_or_default();
    ["hr", "dfs"]
        .into_iter()
        .filter_map(|g| {
            let b = &geo[g]["bbox"];
            Some((g.to_owned(), (b["h"].as_u64()?, b["w"].as_u64()?)))
        })
        .collect()
});

fn shape(grid: &str) -> Option<(u64, u64)> {
    SHAPES.iter().find(|(g, _)| g == grid).map(|(_, s)| *s)
}

/// 쿼리 — (이름, 값) 목록. 인코딩(% · +)이 든 것은 None(파이썬 판이 푼다).
struct Query<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Query<'a> {
    fn parse(q: Option<&'a str>) -> Option<Self> {
        let q = q.unwrap_or("");
        if q.contains(['%', '+']) {
            return None;
        }
        Some(Self(
            q.split('&')
                .filter(|kv| !kv.is_empty())
                .map(|kv| kv.split_once('=').unwrap_or((kv, "")))
                .collect(),
        ))
    }

    /// 같은 이름이 여럿이면 마지막 것(FastAPI 와 같게)
    fn get(&self, key: &str) -> Option<&'a str> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
    }

    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
}

fn digits(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// FastAPI `bool` 쿼리 — 확실한 낱말만. 그 밖은 None(파이썬 판이 422 를 만든다).
pub(crate) fn boolean(s: &str) -> Option<bool> {
    match s {
        "0" | "off" | "f" | "false" | "n" | "no" => Some(false),
        "1" | "on" | "t" | "true" | "y" | "yes" => Some(true),
        _ => None,
    }
}

// ── 경계 · 칸 지도 ────────────────────────────────────────────────────────

pub async fn geo(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    name: Result<Path<String>, PathRejection>,
    req: Request,
) -> Response {
    // 파이썬 판 FileResponse 는 ETag · Last-Modified 로 304 를 줄 수 있다 — 그런 물음은 그쪽에서
    // 파이썬 판 없이(GN_NO_PYTHON)는 늘 200(304 는 없다 — 다시 받는 양만)
    let conditional = !crate::nopy::on()
        && (req.headers().contains_key(header::IF_NONE_MATCH)
            || req.headers().contains_key(header::IF_MODIFIED_SINCE));
    let file = name
        .ok()
        .and_then(|Path(n)| GEO_FILES.iter().find(|(f, _, _)| *f == n));
    let (Some(&(_, kind, bytes)), false) = (file, conditional) else {
        if crate::nopy::on() {
            // 파이썬 판 없이 — 그 판처럼 404 '없는 파일'
            return ported::read(app, peer, req, |_, _| {
                Ok(Some(not_found("없는 파일".into())))
            })
            .await;
        }
        return proxy::send(&app.up, peer, req).await;
    };
    ported::read(app, peer, req, move |_, _| {
        Ok(Some(geo_response(kind, bytes)))
    })
    .await
}

/// 지도 자료 한 벌의 답 — 받는 곳 모드(origin.rs)도 서버에 묻지 않고 이것을 낸다
pub(crate) fn geo_response(kind: Option<&'static str>, bytes: &'static [u8]) -> Response {
    let cache = (header::CACHE_CONTROL, "public, max-age=86400");
    match kind {
        Some(ct) => ([(header::CONTENT_TYPE, ct), cache], bytes).into_response(),
        None => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CONTENT_ENCODING, "gzip"),
                cache,
            ],
            bytes,
        )
            .into_response(),
    }
}

/// 파이썬 판 없이(GN_NO_PYTHON)의 404(LookupError) — `{"detail": 글}`
fn not_found(msg: String) -> Response {
    let mut r = ported::json(&json!({ "detail": msg }));
    *r.status_mut() = axum::http::StatusCode::NOT_FOUND;
    r
}

/// 모르는 사례 — 파이썬 판 없이면 404, 아니면 None(파이썬 판이 답한다)
fn unknown_case(slug: &str) -> Option<Response> {
    crate::nopy::on().then(|| not_found(format!("모르는 사례: {slug}")))
}

// ── 재현 사례 ─────────────────────────────────────────────────────────────

pub(crate) fn case_meta(slug: &str) -> anyhow::Result<Option<Value>> {
    CASES
        .iter()
        .find(|(s, _)| *s == slug)
        .map(|(_, raw)| serde_json::from_str(raw))
        .transpose()
        .map_err(Into::into)
}

/// 파이썬 판 gridcase.listing
fn case_list() -> anyhow::Result<Value> {
    let rows = CASES
        .iter()
        .map(|(_, raw)| {
            let j: Value = serde_json::from_str(raw)?;
            Ok(["slug", "title", "start", "end", "peak"]
                .into_iter()
                .map(|k| (k.to_owned(), j.get(k).cloned().unwrap_or(Value::Null)))
                .collect())
        })
        .collect::<anyhow::Result<Vec<Value>>>()?;
    Ok(json!({"cases": rows}))
}

/// 파이썬 판 gridcase.flow — 칸이 빠졌으면(파이썬 판 KeyError) None.
fn case_flow(m: &Value) -> Option<Value> {
    let need = |v: &Value, k: &str| v.get(k).cloned();
    let frames = m.get("frames")?.as_array()?;
    let case = ["slug", "title", "start", "end", "peak"]
        .into_iter()
        .map(|k| Some((k.to_owned(), need(m, k)?)))
        .collect::<Option<serde_json::Map<_, _>>>()?;
    let series = m
        .get("series")?
        .as_array()?
        .iter()
        .map(|s| {
            let h1 = need(s, "h1")?;
            Some(json!({"sigun": need(s, "sigun")?, "mean": need(s, "h1m").unwrap_or(h1.clone()), "max": h1}))
        })
        .collect::<Option<Vec<_>>>()?;
    let total = m.get("total")?;
    let h1 = need(total, "h1")?;
    Some(json!({
        "now": need(m, "end")?,
        "start": need(m, "start")?,
        "hours": frames.len(),
        "step": 60,
        "tmfc": null,
        "frames": frames.iter().map(|t| json!({"t": t, "kind": "obs", "layer": "obs60", "key": t})).collect::<Vec<_>>(),
        "case": case,
        "series": series,
        "total": {"mean": need(total, "h1m").unwrap_or(h1.clone()), "max": h1},
    }))
}

pub async fn cases(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, _| Ok(Some(ported::json(&case_list()?)))).await
}

pub async fn case(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    slug: Result<Path<String>, PathRejection>,
    req: Request,
) -> Response {
    let Ok(Path(slug)) = slug else {
        return proxy::send(&app.up, peer, req).await;
    };
    ported::read(app, peer, req, move |_, _| {
        // 모르는 사례(404)는 파이썬 판이(파이썬 판 없이면 여기서)
        Ok(match case_meta(&slug)? {
            Some(m) => Some(ported::json(&m)),
            None => unknown_case(&slug),
        })
    })
    .await
}

/// `/api/grid/flow` 쿼리 중 `case=` 일 때만 사례 이름 — 다른 칸도 파이썬 판이 통과시킬 값이어야 한다.
fn flow_case(query: Option<&str>) -> Option<&str> {
    let q = Query::parse(query)?;
    let case = q.get("case").filter(|c| !c.is_empty())?;
    let ok = q
        .get("hours")
        .is_none_or(|h| digits(h).is_some_and(|h| (1..=24).contains(&h)))
        && q.get("step").is_none_or(|s| digits(s).is_some())
        && q.get("test").is_none_or(|t| boolean(t).is_some())
        && q.get("src").is_none_or(|s| matches!(s, "grid" | "aws"));
    ok.then_some(case)
}

pub async fn flow(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let Some(slug) = flow_case(query.as_deref()).map(str::to_owned) else {
        return gridcalc::flow(app, peer, query, req).await; // 실황 흐름(격자 계산)
    };
    ported::read(app, peer, req, move |_, _| {
        Ok(match case_meta(&slug)? {
            Some(m) => case_flow(&m).map(|v| ported::json(&v)),
            None => unknown_case(&slug),
        })
    })
    .await
}

// ── 한 층의 격자(파일 그대로) ─────────────────────────────────────────────

/// 파일 그대로 내주는 층 — (저장 층, 초단기면 +N)
#[derive(Debug, PartialEq)]
pub(crate) enum Stored {
    Obs(&'static str),
    Vsrt(usize),
}

/// 파이썬 판 gridview.split 중 파일 그대로인 층만. 나머지(계산하는 층 · 모르는 층)는 None.
pub(crate) fn stored(layer: &str) -> Option<Stored> {
    if let Some(rest) = layer.strip_prefix("vsrt") {
        let n = rest.trim_start_matches(['+', ' ']);
        let n = if n.is_empty() { 1 } else { digits(n)? };
        return (1..=6)
            .contains(&n)
            .then_some(Stored::Vsrt(usize::try_from(n).ok()?));
    }
    // ta = 기온(℃ + 100) — 겨울 화면의 분포
    ["obs15", "obs60", "obsday", "odam", "ta"]
        .into_iter()
        .find(|k| *k == layer)
        .map(Stored::Obs)
}

/// 파이썬 판 gridstore.keys — 이름 순. 글자로 못 읽는 이름이 있으면 None.
pub(crate) fn keys(root: &FsPath, layer: &str) -> std::io::Result<Option<Vec<String>>> {
    let dir = root.join(layer);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Some(Vec::new())),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for e in entries {
        let Ok(name) = e?.file_name().into_string() else {
            return Ok(None);
        };
        if let Some(k) = name.strip_suffix(".u16.gz") {
            out.push(k.to_owned());
        }
    }
    out.sort();
    Ok(Some(out))
}

/// 파이썬 판 gridview.vsrt_run — 'tmfc_tmef' 꼴이 아닌 이름이 있으면 None(파이썬 판은 500).
pub(crate) fn vsrt_run(ks: &[String], tm: Option<&str>) -> Option<Option<(String, Vec<String>)>> {
    let mut runs: Vec<(&str, &str)> = Vec::new();
    for k in ks {
        let mut parts = k.split('_');
        let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else {
            return None;
        };
        runs.push((a, b));
    }
    let Some(newest) = runs.iter().map(|(a, _)| *a).max() else {
        return Some(None);
    };
    let t = tm
        .filter(|t| runs.iter().any(|(a, _)| a == t))
        .unwrap_or(newest);
    let mut efs: Vec<String> = runs
        .iter()
        .filter(|(a, _)| *a == t)
        .map(|(_, b)| (*b).to_owned())
        .collect();
    efs.sort();
    Some(Some((t.to_owned(), efs)))
}

/// (저장 층, 키, 격자, 덧붙일 머리글) — 찾지 못하면 None(파이썬 판이 404 · 500 을 만든다).
type Found = (
    &'static str,
    String,
    &'static str,
    Vec<(&'static str, String)>,
);

fn find(root: &FsPath, layer: Stored, tm: Option<&str>) -> std::io::Result<Option<Found>> {
    match layer {
        Stored::Vsrt(n) => {
            let Some(ks) = keys(root, "vsrt")? else {
                return Ok(None);
            };
            let Some(Some((tmfc, efs))) = vsrt_run(&ks, tm) else {
                return Ok(None);
            };
            let Some(tmef) = efs.get(n - 1) else {
                return Ok(None);
            };
            Ok(Some((
                "vsrt",
                format!("{tmfc}_{tmef}"),
                "dfs",
                vec![
                    ("x-grid-tm", tmef.clone()),
                    ("x-grid-tmfc", tmfc),
                    ("x-grid-n", n.to_string()),
                ],
            )))
        }
        Stored::Obs(kind) => {
            let grid = if kind == "odam" { "dfs" } else { "hr" };
            let key = match tm {
                // 파일 이름이 되므로 숫자만 직접(폴더 밖으로 못 나가게) — 그 밖은 파이썬 판이
                Some(t) if digits(t).is_none() => return Ok(None),
                Some(t) => t.to_owned(),
                None => {
                    let Some(ks) = keys(root, kind)? else {
                        return Ok(None);
                    };
                    let Some(last) = ks.into_iter().next_back() else {
                        return Ok(None);
                    };
                    last
                }
            };
            Ok(Some((kind, key.clone(), grid, vec![("x-grid-tm", key)])))
        }
    }
}

pub async fn layer(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    layer: Result<Path<String>, PathRejection>,
    RawQuery(query): RawQuery,
    req: Request,
) -> Response {
    let layer_name = layer.ok().map(|Path(l)| l);
    let want = layer_name.as_deref().and_then(stored).and_then(|l| {
        let q = Query::parse(query.as_deref())?;
        // 사례 · 누적 구간(검사만 해도 422 가 날 수 있다) · 합성 격자는 파이썬 판이
        let plain = !q.has("case")
            && !q.has("hours")
            && !q.has("since")
            && q.get("test").is_none_or(|t| boolean(t) == Some(false));
        let tm = q.get("tm").filter(|t| !t.is_empty()).map(str::to_owned);
        plain.then_some((l, tm))
    });
    let Some((stored, tm)) = want else {
        // 계산하는 층(누적 · 단기 합)은 gridcalc 가, 그 밖은 파이썬 판이
        // 파이썬 판 없이(GN_NO_PYTHON)는 사례 · 합성 · AWS 면 · emdday · testrain 도 gridcalc 가
        let nopy = crate::nopy::on();
        return match layer_name {
            Some(l) if nopy && l == "emdday" => gridcalc::emdday(app, peer, query, req).await,
            Some(l) if nopy && l == "testrain" => gridcalc::testrain(app, peer, query, req).await,
            Some(l) if nopy || matches!(l.as_str(), "acc" | "shrt_today" | "shrt_tomorrow") => {
                gridcalc::computed_layer(app, peer, l, query, req).await
            }
            _ => proxy::send(&app.up, peer, req).await,
        };
    };
    ported::read(app, peer, req, move |db, _| {
        let root = db.cache.join("grid");
        // 파이썬 판 없이(GN_NO_PYTHON) — 없는 격자는 그 판처럼 404(LookupError)
        let missing = || {
            crate::nopy::on().then(|| {
                let mut r = crate::ported::json(
                    &serde_json::json!({"detail": "그 층 · 시각의 격자가 없다"}),
                );
                *r.status_mut() = axum::http::StatusCode::NOT_FOUND;
                r
            })
        };
        let Some((store, key, grid, extra)) = find(&root, stored, tm.as_deref())? else {
            return Ok(missing());
        };
        let body = match std::fs::read(root.join(store).join(format!("{key}.u16.gz"))) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(missing()),
            Err(e) => return Err(e.into()),
        };
        let Some((h, w)) = shape(grid) else {
            return Ok(None);
        };
        let mut res = (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CONTENT_ENCODING, "gzip"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            body,
        )
            .into_response();
        let hd = res.headers_mut();
        hd.insert("x-grid", HeaderValue::from_static(grid));
        hd.insert("x-grid-shape", HeaderValue::from_str(&format!("{h},{w}"))?);
        for (k, v) in extra {
            hd.insert(HeaderName::from_static(k), HeaderValue::from_str(&v)?);
        }
        Ok(Some(res))
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::{Value, json};

    use super::{
        CASES, GEO_FILES, Stored, boolean, case_flow, case_list, find, flow_case, keys, shape,
        stored, vsrt_run,
    };

    const CASES_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/cases/map");

    #[test]
    fn geo_files_are_known_shapes() {
        for (name, _, bytes) in GEO_FILES {
            assert!(!bytes.is_empty(), "{name}");
        }
        assert_eq!(shape("hr"), Some((378, 416)));
        assert_eq!(shape("dfs"), Some((40, 43)));
    }

    #[test]
    fn case_table_matches_folder() {
        // 사례를 더하거나 지우면 server/data/cases/map 과 CASES · gridcalc/case_files.rs 를 같이 고친다
        let mut slugs: Vec<String> = std::fs::read_dir(CASES_DIR)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.join("meta.json").exists())
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        slugs.sort();
        let ours: Vec<&str> = CASES.iter().map(|(s, _)| *s).collect();
        assert_eq!(slugs, ours);
        for (slug, raw) in CASES {
            assert!(
                serde_json::from_str::<Value>(raw).is_ok(),
                "{slug} meta.json"
            );
        }
    }

    #[test]
    fn case_listing_and_flow() {
        let list = case_list().unwrap();
        assert_eq!(list["cases"][0]["slug"], "geoje-20260816");
        let m: Value = serde_json::from_str(CASES[0].1).unwrap();
        let f = case_flow(&m).unwrap();
        assert_eq!(f["hours"], m["frames"].as_array().unwrap().len());
        assert_eq!(f["now"], m["end"]);
        let mini = json!({"slug": "a", "title": "t", "start": "1", "end": "2", "peak": "2",
            "frames": ["1", "2"], "series": [{"sigun": "x", "h1": [1, 2]}, {"sigun": "y", "h1": [0], "h1m": [0.5]}],
            "total": {"h1": [3]}});
        let f = case_flow(&mini).unwrap();
        assert_eq!(f["series"][0]["mean"], json!([1, 2]));
        assert_eq!(f["series"][1]["mean"], json!([0.5]));
        assert_eq!(f["total"], json!({"max": [3], "mean": [3]}));
        assert_eq!(
            f["frames"][1],
            json!({"t": "2", "kind": "obs", "layer": "obs60", "key": "2"})
        );
        let mut broken = mini.clone();
        broken["series"][0].as_object_mut().unwrap().remove("h1");
        assert!(case_flow(&broken).is_none());
    }

    #[test]
    fn flow_query() {
        assert_eq!(flow_case(Some("hours=6&step=10&case=a")), Some("a"));
        assert_eq!(flow_case(Some("case=a&test=1&src=aws&step=7")), Some("a"));
        for q in [
            "hours=6",
            "case=",
            "case=a&hours=0",
            "case=a&hours=25",
            "case=a&step=x",
            "case=a&test=maybe",
            "case=a&src=x",
            "case=a%2D",
            "case=a&hours=",
        ] {
            assert_eq!(flow_case(Some(q)), None, "{q}");
        }
        assert_eq!(boolean("no"), Some(false));
        assert_eq!(boolean("True"), None);
    }

    #[test]
    fn layer_names() {
        assert_eq!(stored("obs60"), Some(Stored::Obs("obs60")));
        assert_eq!(stored("ta"), Some(Stored::Obs("ta")));
        assert_eq!(stored("vsrt"), Some(Stored::Vsrt(1)));
        assert_eq!(stored("vsrt+3"), Some(Stored::Vsrt(3)));
        assert_eq!(stored("vsrt 06"), Some(Stored::Vsrt(6)));
        for l in [
            "vsrt+7",
            "vsrt0",
            "vsrtx",
            "acc",
            "aws60",
            "shrt_today",
            "meta",
            "vsrt-1",
        ] {
            assert_eq!(stored(l), None, "{l}");
        }
    }

    #[test]
    fn vsrt_runs() {
        let ks: Vec<String> = ["1_b", "1_a", "2_c", "2_d"].map(String::from).into();
        assert_eq!(
            vsrt_run(&ks, None),
            Some(Some(("2".into(), vec!["c".into(), "d".into()])))
        );
        assert_eq!(
            vsrt_run(&ks, Some("1")),
            Some(Some(("1".into(), vec!["a".into(), "b".into()])))
        );
        assert_eq!(vsrt_run(&ks, Some("9")).unwrap().unwrap().0, "2");
        assert_eq!(vsrt_run(&[], None), Some(None));
        assert_eq!(vsrt_run(&["1_2_3".into()], None), None);
    }

    #[test]
    fn stored_files() {
        let root = std::env::temp_dir().join(format!("gn-grid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("obs60")).unwrap();
        for k in ["202601010010", "202601010000", "x.tmp"] {
            std::fs::write(root.join("obs60").join(format!("{k}.u16.gz")), b"").unwrap();
        }
        std::fs::write(root.join("obs60/202601010020.u16.tmp"), b"").unwrap();
        assert_eq!(
            keys(&root, "obs60").unwrap().unwrap(),
            ["202601010000", "202601010010", "x.tmp"]
        );
        assert!(keys(&root, "odam").unwrap().unwrap().is_empty());
        let f = find(&root, Stored::Obs("obs60"), None).unwrap().unwrap();
        assert_eq!((f.0, f.1.as_str(), f.2), ("obs60", "x.tmp", "hr"));
        assert!(
            find(&root, Stored::Obs("obs60"), Some("../x"))
                .unwrap()
                .is_none()
        );
        assert!(find(&root, Stored::Obs("odam"), None).unwrap().is_none());
        assert!(find(&root, Stored::Vsrt(1), None).unwrap().is_none());
        assert!(Path::new(&root).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
