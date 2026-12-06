//! 보고서 창 '샘플' 받기 — 파이썬 판 main.api_report_sample · api_report_sample_page(app/reports.py `spl` · `sample` · `spl_page`).
//!
//! - `GET /api/reports/sample/{rid}` — 등록부에 있는 보고서이고 `<SNAPS>/_reports/index.json` 에 사례 이름이 있고
//!   `<SNAPS>/_reports/<rid>.*` 파일(이름 차례로 첫 파일)이 있으면 그 파일을 `샘플_<이름><확장자>` 로.
//! - `GET /api/reports/sample/{rid}/{n}.png` — `<SNAPS>/_reports/view/<rid>-<n>.png`.
//!
//! SNAPS 는 파이썬 판 config.SNAPS 처럼 `GN_SNAPS`(비어 있지 않으면) 아니면 `<GN_STATE>/snaps` — 두 판의 환경이 같아야 한다
//! (언레이드 gn-monitor · gn-monitor-rs 모두 GN_SNAPS 없음).
//! 넘기는 것: 404(파이썬 판 글) · index.json 이 dict 아님(파이썬 판 500) · 못 읽는 JSON · 글 아닌 이름(surrogateescape) ·
//! 분명하지 않은 쪽 번호(`007` · `+1` · 음수 — FastAPI int 가 읽는 꼴) · `.png` 아닌 끝 · 인코딩된 경로. 로그인 · Range 는 `ported::read`.
//! FileResponse 의 ETag · Last-Modified · Accept-Ranges 머리는 붙이지 않는다(qpf 그림과 같은 약속).

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};

use axum::{
    extract::{ConnectInfo, Request, State},
    http::header,
    response::{IntoResponse, Response},
};

use crate::{AppState, cpyjson, ported, reports};

/// 파이썬 판 config.SNAPS
fn snaps(state: &Path) -> PathBuf {
    match std::env::var_os("GN_SNAPS").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => state.join("snaps"),
    }
}

/// 파이썬 판 reports.sample — `sorted(d.glob(f"{rid}.*"))` 중 첫 파일. 애매하면 Err(넘긴다), 없으면 Ok(None).
fn sample(d: &Path, rid: &str) -> Result<Option<PathBuf>, ()> {
    if !d.exists() {
        return Ok(None);
    }
    let Ok(rd) = std::fs::read_dir(d) else {
        return Err(());
    };
    let head = format!("{rid}.");
    let mut names = Vec::new();
    for e in rd {
        let e = e.map_err(|_| ())?;
        let name = e.file_name();
        match name.to_str() {
            Some(n) if n.starts_with(&head) => names.push(n.to_owned()),
            Some(_) => {}
            // 글이 아닌 이름 — 파이썬 판 차례(surrogateescape)를 따라 하지 않는다
            None if name.as_encoded_bytes().starts_with(head.as_bytes()) => return Err(()),
            None => {}
        }
    }
    // PosixPath 는 같은 폴더면 이름 글로 견준다 — 코드 포인트 차례 = UTF-8 바이트 차례
    names.sort();
    Ok(names.into_iter().map(|n| d.join(n)).find(|p| p.is_file()))
}

/// 파이썬 3.13 PurePath.suffix
fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

/// `/api/reports/sample/{rid}` — Ok(None) 이면 넘긴다.
fn file(snaps: &Path, rid: &str) -> Result<Option<Response>, ()> {
    let Some(rname) = reports::rep_name(rid) else {
        return Ok(None);
    };
    let d = snaps.join("_reports");
    // spl: json.loads(index.json).get(rid) — OSError · ValueError 면 None(404)
    let case = match std::fs::read(d.join("index.json")) {
        Err(_) => return Ok(None),
        Ok(b) => {
            let Ok(text) = String::from_utf8(b) else {
                return Ok(None);
            };
            // read_text 는 \r\n · \r 을 \n 으로 — JSON 값에는 차이가 없다(글 속 날 줄바꿈은 둘 다 오류)
            match cpyjson::loads(&text) {
                Ok(v @ cpyjson::Val::Obj(_)) => v.get(rid).is_some_and(cpyjson::Val::truthy),
                // 묶음 아님 — `.get` AttributeError(500), 못 읽음 — 파이썬 판이 같은 오류로 보는지 장담 못 함
                _ => return Err(()),
            }
        }
    };
    if !case {
        return Ok(None);
    }
    let Some(f) = sample(&d, rid)? else {
        return Ok(None);
    };
    let fname = f.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let name = format!("샘플_{rname}{}", suffix(fname));
    let Ok(data) = std::fs::read(&f) else {
        return Err(());
    };
    Ok(Some(
        (
            [
                (header::CONTENT_TYPE, reports::media(&name).to_owned()),
                (header::CONTENT_DISPOSITION, reports::disposition(&name)),
                (header::CACHE_CONTROL, "no-cache".to_owned()),
            ],
            data,
        )
            .into_response(),
    ))
}

/// FastAPI `n: int` 를 같은 수로 읽을 것이 분명한 글만(앞 0 · 부호 · 공백 · 밑줄 · 큰 수는 넘긴다).
fn page_no(s: &str) -> Option<u32> {
    let ok = s == "0"
        || (!s.is_empty()
            && s.len() <= 9
            && !s.starts_with('0')
            && s.bytes().all(|b| b.is_ascii_digit()));
    ok.then(|| s.parse().ok()).flatten()
}

/// `/api/reports/sample/{rid}/{n}.png`
fn page(snaps: &Path, rid: &str, n: &str) -> Option<Response> {
    let n = page_no(n)?;
    reports::rep_name(rid)?;
    let p = snaps
        .join("_reports")
        .join("view")
        .join(format!("{rid}-{n}.png"));
    if !p.is_file() {
        return None;
    }
    Some(
        (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            std::fs::read(p).ok()?,
        )
            .into_response(),
    )
}

pub async fn handle(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let path = req.uri().path().to_owned();
    ported::read(app, peer, req, move |db, _| {
        let Some(rest) = path.strip_prefix("/api/reports/sample/") else {
            return Ok(None);
        };
        if rest.contains('%') {
            return Ok(None);
        }
        let dir = snaps(&db.state);
        Ok(match rest.split_once('/') {
            None => file(&dir, rest).unwrap_or(None),
            Some((rid, last)) => last
                .strip_suffix(".png")
                .filter(|n| !n.contains('/'))
                .and_then(|n| page(&dir, rid, n)),
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffix_is_python_313() {
        for (n, s) in [
            ("weather.hwp", ".hwp"),
            ("weather.tar.gz", ".gz"),
            ("weather.", ""),
            (".hwp", ""),
            ("weather.HWPX", ".HWPX"),
        ] {
            assert_eq!(suffix(n), s, "{n}");
        }
    }

    #[test]
    fn page_numbers_only_plain() {
        assert_eq!(page_no("0"), Some(0));
        assert_eq!(page_no("12"), Some(12));
        for bad in [
            "",
            "007",
            "+1",
            "-1",
            " 1",
            "1_0",
            "1.0",
            "１",
            "1234567890",
        ] {
            assert_eq!(page_no(bad), None, "{bad}");
        }
    }

    #[test]
    fn picks_first_sorted_file_like_python() {
        let dir = std::env::temp_dir().join(format!("gn-samples-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = dir.join("_reports");
        std::fs::create_dir_all(d.join("weather.a")).unwrap(); // 폴더는 건너뛴다
        std::fs::create_dir_all(d.join("view")).unwrap();
        std::fs::write(d.join("weather.zip"), b"z").unwrap();
        std::fs::write(d.join("weather.hwp"), b"h").unwrap();
        std::fs::write(d.join("weatherx.aaa"), b"x").unwrap();
        std::fs::write(d.join("view/weather-1.png"), b"p").unwrap();
        assert_eq!(sample(&d, "weather").unwrap(), Some(d.join("weather.hwp")));
        // 사례 이름이 없으면 404(넘김) · 있으면 파일
        std::fs::write(d.join("index.json"), r#"{"weather": ""}"#).unwrap();
        assert!(file(&dir, "weather").unwrap().is_none());
        std::fs::write(d.join("index.json"), r#"{"weather": "2025 호우"}"#).unwrap();
        let r = file(&dir, "weather").unwrap().unwrap();
        assert_eq!(r.headers()[header::CONTENT_TYPE], "application/x-hwp");
        assert!(file(&dir, "nope").unwrap().is_none());
        std::fs::write(d.join("index.json"), "[1]").unwrap();
        assert!(file(&dir, "weather").is_err());
        assert!(page(&dir, "weather", "1").is_some());
        assert!(page(&dir, "weather", "2").is_none());
        assert!(page(&dir, "nope", "1").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
