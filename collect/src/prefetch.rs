//! 보고서용 미리 받기 — 파이썬 판 app/collectors/prefetch.py. 일 최대순간풍속 두 묶음(어제~오늘 · 오늘)을 받아
//! kma_raw 에 원문으로 둔다(보고서 서버가 /api/kma/raw 로 가져간다).

use chrono::Duration;

use crate::{Ctx, Fail, py};

const WIND: &str = "/api/typ01/url/sfc_aws_day.php";

pub async fn collect(cx: &Ctx<'_>) -> Result<(), Fail> {
    let at = cx.at();
    let today = cx.now.format("%Y%m%d").to_string();
    let yday = (cx.now - Duration::days(1)).format("%Y%m%d").to_string();
    let mut errs = Vec::new();
    for d1 in [&yday, &today] {
        let r = cx
            .kma
            .fetch_text(
                cx.st,
                WIND,
                &[
                    ("tm1", d1.clone()),
                    ("tm2", today.clone()),
                    ("obs", "ws_ins_max".into()),
                    ("stn", "0".into()),
                    ("disp", "0".into()),
                    ("help", "0".into()),
                ],
                false,
            )
            .await;
        if let Err(e) = r {
            errs.push(format!(
                "순간풍속 {}~: {}",
                py::from(d1, 4),
                py::head(&e.0, 60)
            ));
        }
    }
    let detail = if errs.is_empty() {
        "순간최대풍속 2묶음".to_string()
    } else {
        errs.join("; ")
    };
    cx.st
        .log_collect("prefetch", errs.is_empty(), &at, &detail)?;
    Ok(())
}
