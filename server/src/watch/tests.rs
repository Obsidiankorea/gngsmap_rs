//! 스위치 읽기 — 꺼져 있으면 아무것도 읽지 않고, 켰는데 이상하면 뜨지 않는다.

use std::collections::HashMap;

use super::*;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let m: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |k| m.get(k).cloned()
}

fn db() -> Db {
    Db::new(std::env::temp_dir().join("gn-watch-test-none"))
}

#[test]
fn law_off_unless_exactly_one() {
    for s in ["", "0", "true", " 1"] {
        let g = env(&[("GN_LAW", s), ("GN_LAW_URL", "https://evil.example")]);
        assert!(
            law::Law::new(&g, false, Some(db()), true)
                .unwrap()
                .is_none(),
            "{s:?}"
        );
    }
}

#[test]
fn law_needs_write_loopback_and_list() {
    let ok = [
        ("GN_LAW", "1"),
        ("GN_LAW_URL", "http://127.0.0.1:9/DRF/lawSearch.do"),
        ("GN_LAW_OC", "fakeOC"),
        ("GN_LAW_WATCH", "/x/law_watch.json"),
    ];
    let l = law::Law::new(&env(&ok), false, Some(db()), true)
        .unwrap()
        .unwrap();
    assert!(l.on() && !l.live);
    // 쓰기 스위치 · state 없음 · 시연판
    assert!(law::Law::new(&env(&ok), false, Some(db()), false).is_err());
    assert!(law::Law::new(&env(&ok), false, None, true).is_err());
    assert!(law::Law::new(&env(&ok), true, Some(db()), true).is_err());
    // 진짜 주소는 GN_LAW_LIVE=1 과 글자 그대로일 때만
    let mut p = ok.to_vec();
    p[1] = ("GN_LAW_URL", law::LIVE_URL);
    assert!(law::Law::new(&env(&p), false, Some(db()), true).is_err());
    p.push(("GN_LAW_LIVE", "1"));
    assert!(
        law::Law::new(&env(&p), false, Some(db()), true)
            .unwrap()
            .unwrap()
            .live
    );
    p[1] = ("GN_LAW_URL", "https://www.law.go.kr/DRF/lawSearch.do/");
    assert!(law::Law::new(&env(&p), false, Some(db()), true).is_err());
    // OC 는 주소에 그대로 들어가는 글자만
    let mut p = ok.to_vec();
    p[2] = ("GN_LAW_OC", "a+b");
    assert!(law::Law::new(&env(&p), false, Some(db()), true).is_err());
    // OC 없으면 on 거짓(400)
    let l = law::Law::new(&env(&[ok[0], ok[1], ok[3]]), false, Some(db()), true)
        .unwrap()
        .unwrap();
    assert!(!l.on());
    assert!(law::Law::new(&env(&ok[..3]), false, Some(db()), true).is_err());
}

#[test]
fn rhwp_report_is_loopback_only() {
    let ok = [
        ("GN_RHWP", "1"),
        (
            "GN_RHWP_URL",
            "http://127.0.0.1:9/repos/edwardkim/rhwp/releases/latest",
        ),
        ("GN_RHWP_REPORT_URL", "http://127.0.0.1:8/"),
    ];
    assert!(
        rhwp::Rhwp::new(&env(&ok), false, Some(db()), true)
            .unwrap()
            .is_some()
    );
    let mut p = ok.to_vec();
    p[2] = ("GN_RHWP_REPORT_URL", "http://100.106.116.92:8080");
    assert!(rhwp::Rhwp::new(&env(&p), false, Some(db()), true).is_err());
    p.push(("GN_RHWP_LIVE", "1"));
    assert!(rhwp::Rhwp::new(&env(&p), false, Some(db()), true).is_err());
    let mut p = ok.to_vec();
    p[1] = ("GN_RHWP_URL", rhwp::LIVE_URL);
    assert!(rhwp::Rhwp::new(&env(&p), false, Some(db()), true).is_err());
    p.push(("GN_RHWP_LIVE", "1"));
    assert!(
        rhwp::Rhwp::new(&env(&p), false, Some(db()), true)
            .unwrap()
            .unwrap()
            .live
    );
}

#[test]
fn telegram_all_or_nothing_and_masked() {
    assert!(Tg::from_get(&env(&[])).unwrap().is_none());
    assert!(Tg::from_get(&env(&[("GN_TG_TOKEN", "t")])).is_err());
    assert!(
        Tg::from_get(&env(&[
            ("GN_TG_API", TG_LIVE),
            ("GN_TG_TOKEN", "t"),
            ("GN_TG_CHAT", "1")
        ]))
        .is_err()
    );
    let t = Tg::from_get(&env(&[
        ("GN_TG_API", TG_LIVE),
        ("GN_TG_LIVE", "1"),
        ("GN_TG_TOKEN", "12:ab/c+d"),
        ("GN_TG_CHAT", "1"),
    ]))
    .unwrap()
    .unwrap();
    assert!(t.live);
    assert_eq!(
        t.mask("x 12:ab/c+d y 12%3Aab%2Fc%2Bd z 12%3aab%2fc%2bd"),
        "x *** y *** z ***"
    );
    let t = Tg::from_get(&env(&[
        ("GN_TG_API", "http://127.0.0.1:9/"),
        ("GN_TG_TOKEN", "TOK"),
        ("GN_TG_CHAT", "1"),
    ]))
    .unwrap()
    .unwrap();
    assert!(!t.live && t.api == "http://127.0.0.1:9");
    assert!(
        Tg::from_get(&env(&[
            ("GN_TG_API", "http://127.0.0.1:9/bot"),
            ("GN_TG_TOKEN", "TOK"),
            ("GN_TG_CHAT", "1")
        ]))
        .is_err()
    );
}

#[test]
fn next_daily_time() {
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
    let at = NaiveTime::from_hms_opt(9, 10, 0).unwrap();
    assert_eq!(
        next_at(t("2026-12-06 09:09:59"), at),
        t("2026-12-06 09:10:00")
    );
    assert_eq!(
        next_at(t("2026-12-06 09:10:00"), at),
        t("2026-12-07 09:10:00")
    );
    assert_eq!(
        next_at(t("2026-12-31 23:00:00"), at),
        t("2027-01-01 09:10:00")
    );
}
