//! rhwp 새 판 알림 — 파이썬 판 app/rhwpwatch.py(_fetch · decide · run) 그대로.

use anyhow::bail;

use super::{addr, client, fetch, need, raise_for_status};
use crate::{
    cpyjson::{self, Val},
    db::Db,
    live::{self, py_eq},
    py,
};

/// 진짜 GitHub — 파이썬 판 LATEST. `GN_RHWP_LIVE=1` 일 때 이 글자 그대로만.
pub const LIVE_URL: &str = "https://api.github.com/repos/edwardkim/rhwp/releases/latest";

pub struct Rhwp {
    latest: String,
    report: String,
    db: Db,
    cron: bool,
    pub live: bool,
    lock: tokio::sync::Mutex<()>,
}

/// `GN_RHWP_REPORT_URL` — loopback, 또는 `GN_REPORT_LIVE=1` 이면 아무 http(s) 주인(쿼리 · 사용자는 거절 — `addr` 와 같은 검사)
fn report_addr(get: &impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<(String, bool)>> {
    if get("GN_REPORT_LIVE").as_deref() != Some("1") {
        return addr(get, "GN_RHWP_REPORT_URL", None, "");
    }
    // addr 가 loopback 밖을 거절하므로 같은 검사를 여기서 — 주소 글자를 박을 수 없는 서버
    let Some(raw) = get("GN_RHWP_REPORT_URL").filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let u = reqwest::Url::parse(&raw)
        .map_err(|e| anyhow::anyhow!("GN_RHWP_REPORT_URL 를 못 읽었다: {e}"))?;
    if (u.scheme() != "http" && u.scheme() != "https")
        || u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        bail!("GN_RHWP_REPORT_URL 은 http(s) 주소(쿼리 · 조각 · 사용자 없이)");
    }
    Ok(Some((raw, true)))
}

impl Rhwp {
    pub fn new(
        get: &impl Fn(&str) -> Option<String>,
        demo: bool,
        db: Option<Db>,
        writes: bool,
    ) -> anyhow::Result<Option<Self>> {
        if get("GN_RHWP").as_deref() != Some("1") {
            return Ok(None);
        }
        let db = need("GN_RHWP", demo, db, writes)?;
        let Some((latest, live)) = addr(get, "GN_RHWP_URL", Some("GN_RHWP_LIVE"), LIVE_URL)? else {
            bail!("GN_RHWP=1 인데 GN_RHWP_URL 이 없다 — 기본값은 없다");
        };
        // 보고서 서버는 loopback 만 — 갈아타기 때는 보고서 창과 같은 스위치(GN_REPORT_LIVE=1)로 진짜 보고서 서버(집 망 · Tailscale)
        let Some((report, _)) = report_addr(get)? else {
            bail!("GN_RHWP=1 인데 GN_RHWP_REPORT_URL(보고서 서버)이 없다 — 기본값은 없다");
        };
        let cron = match get("GN_RHWP_CRON").as_deref() {
            None | Some("1") => true,
            Some("0") => false,
            Some(_) => bail!("GN_RHWP_CRON 은 0 또는 1"),
        };
        Ok(Some(Self {
            latest,
            // reports.url() 의 rstrip("/")
            report: report.trim_end_matches('/').to_owned(),
            db,
            cron,
            live,
            lock: tokio::sync::Mutex::new(()),
        }))
    }

    pub fn start(self: &std::sync::Arc<Self>) {
        if !self.cron {
            tracing::warn!("rhwp 감시 매일 일 끔(GN_RHWP_CRON=0) — 시험 버튼으로만");
            return;
        }
        let me = self.clone();
        super::daily("rhwpwatch", self.db.clone(), 9, 15, move || {
            let me = me.clone();
            async move {
                me.run().await;
            }
        });
    }

    /// 파이썬 판 _fetch — (최신 릴리스, 보고서 서버의 판). Err 는 run 이 잡는 예외의 str.
    async fn fetch_both(&self) -> Result<(Val, Val), String> {
        let cli = client(20, true)?;
        let r = fetch(
            cli.get(&self.latest)
                .header("accept", "application/vnd.github+json"),
            true,
        )
        .await?;
        raise_for_status(&r, &self.latest)?;
        let rel = crate::reports::loads_bytes(&r.body)?;
        let url = format!("{}/health", self.report);
        let have = match fetch(cli.get(&url), true).await {
            Err(_) => cpyjson::s(""),
            Ok(h) => match crate::reports::loads_bytes(&h.body) {
                Err(_) => cpyjson::s(""),
                Ok(v @ Val::Obj(_)) => match v.get("rhwp") {
                    Some(x) if x.truthy() => x.clone(),
                    _ => cpyjson::s(""),
                },
                Ok(v) => {
                    return Err(format!("'{}' object has no attribute 'get'", v.type_name()));
                }
            },
        };
        Ok((rel, have))
    }

    /// 파이썬 판 run — None 은 파이썬 판도 잡지 않는 예외(시험 버튼이면 500).
    pub async fn run(&self) -> Option<Val> {
        let _one = self.lock.lock().await;
        let (rel, have) = match self.fetch_both().await {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!(err = %e, "rhwp 새 판 확인 실패");
                return Some(cpyjson::obj([("error", cpyjson::s(py::head(&e, 200)))]));
            }
        };
        let Val::Obj(_) = rel else {
            tracing::warn!("rhwp — 릴리스 응답이 dict 가 아니다(파이썬 판 AttributeError)");
            return None;
        };
        let tag = or_blank(rel.get("tag_name"));
        let db = self.db.clone();
        let told = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<Val>> {
            live::setting_val(&db.open()?, "rhwp_told")
        })
        .await;
        let told = match told {
            Ok(Ok(v)) => v.filter(Val::truthy).unwrap_or_else(|| cpyjson::s("")),
            _ => {
                tracing::warn!("rhwp — rhwp_told 를 못 읽었다");
                return None;
            }
        };
        let msg = decide(&rel, &have, &told);
        if let Some(m) = &msg
            && let Some(tg) = super::tg()
        {
            match tg.send(m).await {
                Ok(()) => {
                    let (db, t) = (self.db.clone(), tag.clone());
                    let put = tokio::task::spawn_blocking(move || {
                        live::put_setting(&db.open_rw()?, "rhwp_told", &t)
                    })
                    .await;
                    if !matches!(put, Ok(Ok(()))) {
                        tracing::warn!("rhwp — rhwp_told 를 쓰지 못했다");
                    }
                }
                Err(e) => tracing::warn!(err = %py::head(&tg.mask(&e), 100), "rhwp 알림 실패"),
            }
        }
        Some(cpyjson::obj([
            ("latest", tag),
            ("have", have),
            ("told", Val::Bool(msg.is_some())),
        ]))
    }
}

/// `x or ""`
fn or_blank(v: Option<&Val>) -> Val {
    match v {
        Some(x) if x.truthy() => x.clone(),
        _ => cpyjson::s(""),
    }
}

/// 파이썬 판 decide — 알릴 글(새 판이 아니거나 이미 알렸으면 None).
fn decide(rel: &Val, have: &Val, told: &Val) -> Option<String> {
    let tag = or_blank(rel.get("tag_name"));
    if !tag.truthy() || py_eq(&tag, have) || py_eq(&tag, told) {
        return None;
    }
    let have_s = if have.truthy() {
        have.py_str()
    } else {
        "판 모름".into()
    };
    Some(format!(
        "🧩 rhwp 새 판 {} — 보고서 서버는 {have_s}\n{}\n{}\n올리려면 Claude 에게 'rhwp 올려줘'(시험 뒤 커푸배).",
        tag.py_str(),
        or_blank(rel.get("name")).py_str(),
        or_blank(rel.get("html_url")).py_str()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_like_python() {
        let rel =
            cpyjson::loads(r#"{"tag_name": "v0.9.2", "name": "0.9.2", "html_url": "https://x/r"}"#)
                .unwrap();
        assert_eq!(
            decide(&rel, &cpyjson::s(""), &cpyjson::s("")).as_deref(),
            Some(
                "🧩 rhwp 새 판 v0.9.2 — 보고서 서버는 판 모름\n0.9.2\nhttps://x/r\n올리려면 Claude 에게 'rhwp 올려줘'(시험 뒤 커푸배)."
            )
        );
        assert!(decide(&rel, &cpyjson::s("v0.9.2"), &cpyjson::s("")).is_none());
        assert!(decide(&rel, &cpyjson::s("v0.9.1"), &cpyjson::s("v0.9.2")).is_none());
        let num = cpyjson::loads(r#"{"tag_name": 5}"#).unwrap();
        assert_eq!(
            decide(&num, &Val::Float(5.0), &cpyjson::s("")),
            None,
            "5 == 5.0"
        );
        assert!(
            decide(
                &cpyjson::loads("{}").unwrap(),
                &cpyjson::s(""),
                &cpyjson::s("")
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod report_addr_tests {
    use super::report_addr;

    fn env(p: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            p.iter()
                .find(|(a, _)| *a == k)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn live_report_server_only_with_switch() {
        static FAR: [(&str, &str); 1] = [("GN_RHWP_REPORT_URL", "http://100.106.116.92:8765")];
        assert!(report_addr(&env(&FAR)).is_err());
        static ON: [(&str, &str); 2] = [
            ("GN_RHWP_REPORT_URL", "http://100.106.116.92:8765"),
            ("GN_REPORT_LIVE", "1"),
        ];
        assert_eq!(
            report_addr(&env(&ON)).unwrap().unwrap().0,
            "http://100.106.116.92:8765"
        );
        static BAD: [(&str, &str); 2] = [
            ("GN_RHWP_REPORT_URL", "http://u:p@100.106.116.92:8765"),
            ("GN_REPORT_LIVE", "1"),
        ];
        assert!(report_addr(&env(&BAD)).is_err());
        static LOOP: [(&str, &str); 1] = [("GN_RHWP_REPORT_URL", "http://127.0.0.1:9")];
        assert!(report_addr(&env(&LOOP)).unwrap().is_some());
    }
}
