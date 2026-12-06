//! 강수 예측 그림 — 파이썬 판 queries.qpf_frames · collectors/qpf.legend · /api/qpf/{tmfc}/{ef}.png.

use std::{
    net::SocketAddr,
    path::{Path as FsPath, PathBuf},
};

use axum::{
    extract::{ConnectInfo, Path, Request, State},
    http::header,
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::{AppState, ported};

pub async fn frames(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(Some(ported::json(&frame_list(con)?)))
    })
    .await
}

pub async fn legend(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, |_, con| {
        Ok(match saved_legend(con)? {
            Some(v) => Some(ported::json(&v)),
            // 파이썬 판 없이 — 그 판의 404 를 Rust 가(아직 범례를 뽑지 못했다)
            None if crate::nopy::on() => {
                let mut r = ported::json(&serde_json::json!({"detail": "아직 범례를 뽑지 못했다"}));
                *r.status_mut() = axum::http::StatusCode::NOT_FOUND;
                Some(r)
            }
            None => None,
        })
    })
    .await
}

pub async fn frame(
    State(app): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((tmfc, file)): Path<(String, String)>,
    req: Request,
) -> Response {
    ported::read(app, peer, req, move |db, _| {
        let Some(path) = frame_path(&db.cache, &tmfc, &file) else {
            return Ok(None);
        };
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(
                (
                    [
                        (header::CONTENT_TYPE, "image/png"),
                        (header::CACHE_CONTROL, "public, max-age=86400"),
                    ],
                    bytes,
                )
                    .into_response(),
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    })
    .await
}

fn frame_list(con: &Connection) -> rusqlite::Result<Value> {
    let tmfc: Option<String> =
        con.query_row("SELECT MAX(tmfc) FROM qpf_frame", [], |r| r.get(0))?;
    let Some(tmfc) = tmfc.filter(|t| !t.is_empty()) else {
        return Ok(json!({"tmfc": null, "frames": []}));
    };
    let efs = con
        .prepare("SELECT ef FROM qpf_frame WHERE tmfc=?1 ORDER BY ef")?
        .query_map([&tmfc], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"tmfc": tmfc, "frames": efs}))
}

/// 색이 들어 있는 범례만 — 없으면 None(파이썬 판이 404 를 만든다).
fn saved_legend(con: &Connection) -> anyhow::Result<Option<Value>> {
    let raw: Option<String> = con
        .query_row(
            "SELECT value FROM setting WHERE key='qpf_legend'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let v: Value = serde_json::from_str(&raw)?;
    let has_colors = v
        .get("colors")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty());
    Ok(has_colors.then_some(v))
}

/// 숫자로만 된 이름만 직접 읽는다(폴더 밖으로 못 나가게). 그 밖의 꼴은 파이썬 판이 판단한다.
fn frame_path(cache: &FsPath, tmfc: &str, file: &str) -> Option<PathBuf> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ef = file.strip_suffix(".png")?;
    if !digits(tmfc) || !digits(ef) {
        return None;
    }
    let ef: u32 = ef.parse().ok()?;
    Some(cache.join("qpf").join(tmfc).join(format!("{ef:03}.png")))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rusqlite::Connection;
    use serde_json::json;

    use super::{frame_list, frame_path, saved_legend};

    #[test]
    fn newest_frames_in_order() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE qpf_frame (tmfc TEXT, ef INTEGER)")
            .unwrap();
        assert_eq!(
            frame_list(&con).unwrap(),
            json!({"tmfc": null, "frames": []})
        );
        con.execute_batch("INSERT INTO qpf_frame VALUES ('1',10),('2',20),('2',10)")
            .unwrap();
        assert_eq!(
            frame_list(&con).unwrap(),
            json!({"tmfc": "2", "frames": [10, 20]})
        );
    }

    #[test]
    fn legend_needs_colors() {
        let con = Connection::open_in_memory().unwrap();
        con.execute_batch("CREATE TABLE setting (key TEXT, value TEXT)")
            .unwrap();
        assert!(saved_legend(&con).unwrap().is_none());
        con.execute_batch("INSERT INTO setting VALUES ('qpf_legend','{\"colors\":[]}')")
            .unwrap();
        assert!(saved_legend(&con).unwrap().is_none());
        con.execute_batch("UPDATE setting SET value='{\"colors\":[\"#fff\"]}'")
            .unwrap();
        assert!(saved_legend(&con).unwrap().is_some());
    }

    #[test]
    fn frame_paths_stay_inside() {
        let c = Path::new("/c");
        assert_eq!(
            frame_path(c, "202601010000", "10.png").unwrap(),
            Path::new("/c/qpf/202601010000/010.png")
        );
        for (t, f) in [
            ("..", "10.png"),
            ("1", "../x.png"),
            ("1", "10"),
            ("1", "-1.png"),
            ("", "1.png"),
        ] {
            assert!(frame_path(c, t, f).is_none(), "{t} {f}");
        }
    }
}
