use super::*;

#[test]
fn params_like_fastapi_or_pass() {
    let p = |q: &str| params(Some(q));
    let base = Params {
        sigun: "all".into(),
        k: 1.0,
        add_h: 0.0,
        add_24: 0.0,
        series: false,
        sb: None,
        min: 0.0,
        keep: None,
    };
    assert_eq!(params(None), Some(base.clone()));
    assert_eq!(
        p("sigun=%EC%B0%BD%EC%9B%90&k=5&series=1&sb=grid&min=50&r=G1&add_h=500&add_24=2.5&fresh=1"),
        Some(Params {
            sigun: "창원".into(),
            k: 3.0,
            add_h: 100.0,
            add_24: 2.5,
            series: true,
            sb: Some("grid"),
            min: 50.0,
            keep: Some("G1".into()),
        })
    );
    // max(0.5, min(3.0, k)) · sb 가 grid/aws 가 아니면 None · r="" 은 None
    assert_eq!(
        p("k=0.1&sb=x&r=&series=0"),
        Some(Params {
            k: 0.5,
            ..base.clone()
        })
    );
    for bad in [
        "k=1e0",
        "k=abc",
        "k=-1",
        "k=.5",
        "k=%201",
        "series=true",
        "series=01",
        "series=-1",
        "fresh=x",
        "min=-5",
        "sigun=a&sigun=b",
        "sigun=%FF",
        "sigun=a%0A",
        "r=%0A",
    ] {
        assert_eq!(p(bad), None, "{bad}");
    }
}

#[test]
fn slide_and_soil_rules() {
    assert_eq!(slide_word("산사태 경보 발령 시"), Some("경보"));
    assert_eq!(slide_word("산사태예보 발령 시"), Some("예보"));
    assert_eq!(slide_word("산사태\u{3000}주의보\t발령"), Some("주의보"));
    assert_eq!(slide_word("산사태 위험 · 산사태 경보발령"), Some("경보"));
    assert_eq!(slide_word("산사태 경보 시"), None);
    assert_eq!(soil_need("토양함수율 90% 이상"), Ok(Some(90)));
    assert_eq!(soil_need("토양 함수지수 80 % 또는"), Ok(Some(80)));
    assert_eq!(soil_need("토양함수 9a 80%"), Ok(Some(80)));
    assert_eq!(soil_need("토양함수율 190%"), Ok(Some(190)));
    // [^%]{0,30}? — 30글자 넘게 떨어진 수 · % 를 지난 수는 아니다
    assert_eq!(
        soil_need(&format!("토양함수{} 90%", "가".repeat(31))),
        Ok(None)
    );
    assert_eq!(soil_need("토양함수 % 90%"), Ok(None));
    assert_eq!(soil_need("토양함수 ٩٠%"), Err(()));
    let sl = json!({"fcst": {"lv": 1}, "pred": null});
    assert_eq!(slide_site("산사태 경보 발령 시", &sl), Ok(Some(0)));
    assert_eq!(slide_site("산사태예보 발령 시", &sl), Ok(Some(100)));
    assert_eq!(slide_site("시간당 30mm", &sl), Ok(None));
    assert_eq!(
        soil_site("토양함수율 90%", Some(Num::I(1))),
        Ok(json!({"need": 90, "st": "check", "lv": 1, "now": "80~100%(주의보)"}))
    );
    assert_eq!(
        soil_site("토양함수율 80%", Some(Num::I(0))),
        Ok(json!({"need": 80, "st": "no", "lv": 0, "now": "80% 미만(발령 없음)"}))
    );
    assert_eq!(
        soil_site("토양함수율 100%", Some(Num::F(2.0))).map(|v| v["st"].clone()),
        Ok(json!("met"))
    );
    assert_eq!(
        soil_site("토양함수율 90%", None).map(|v| v["st"].clone()),
        Ok(json!("unknown"))
    );
}

#[test]
fn label_hours_and_sums() {
    assert_eq!(tail_hour("14"), Ok(Some(14)));
    assert_eq!(tail_hour("내일 03"), Ok(Some(3)));
    assert_eq!(tail_hour("123"), Ok(Some(23)));
    assert_eq!(tail_hour("오늘"), Ok(None));
    assert_eq!(tail_hour(""), Ok(None));
    assert_eq!(py_sum(&[]), Num::I(0));
    assert_eq!(py_sum(&[Num::I(0), Num::I(0)]), Num::I(0));
    assert_eq!(
        py_sum(&[Num::I(0), Num::F(0.1), Num::F(0.2)]),
        Num::F(0.30000000000000004)
    );
    assert_eq!(py_sum(&[Num::I(2), Num::F(0.5)]), Num::F(2.5));
    assert_eq!(first_max([Num::F(1.0), Num::I(1)]), Some(Num::F(1.0)));
    assert!(
        acc_label("일/누적") && acc_label("24시간") && !acc_label("1시간") && !acc_label("15분")
    );
}

#[test]
fn site_area_like_python() {
    // 파이썬 판 ai.site_area("12시간 80mm 이고 24시간 110mm 또는 시간당 30mm", "산사태") 로 잰 값
    assert_eq!(
        site_area("12시간 80mm 이고 24시간 110mm 또는 시간당 30mm", "산사태").unwrap(),
        json!([{"stage": "지구 기준", "note": "12시간 80mm 이고 24시간 110mm 또는 시간당 30mm", "kind": "text", "x": null, "y": null,
                "lab": "12시간 80㎜ 그리고 24시간 110㎜"},
               {"stage": "지구 기준", "note": "12시간 80mm 이고 24시간 110mm 또는 시간당 30mm", "kind": "band", "x": null, "y": 30.0,
                "lab": "시간당 30㎜"}])
    );
    assert_eq!(
        site_area("3시간 90mm", "하천").unwrap(),
        json!([{"stage": "지구 기준", "note": "3시간 90mm", "kind": "band", "x": null, "y": 30.0, "lab": "3시간 90㎜(시간당 30㎜꼴)"}])
    );
}

#[test]
fn past_trail() {
    let sr = json!({"pl": [[10.0, 1.0, null]], "v": []});
    let got = past_of(sr, Some(&json!([1.0, null, 4.0, 8.0]))).unwrap();
    // 거꾸로: 8 → [2.0, 4.0], 4 → [0, None](10-12<0 → int 0), null → [0, 1.0]
    assert_eq!(
        got["pp"],
        json!([[0, 1.0, null], [0, null, null], [2.0, 4.0, null]])
    );
    assert_eq!(
        past_of(json!(null), Some(&json!([1.0]))).unwrap(),
        json!(null)
    );
    assert!(
        past_of(json!({"pl": [[null, 1, null]]}), Some(&json!([1.0, 2.0])))
            .unwrap()
            .get("pp")
            .is_none()
    );
}

#[test]
fn gauge_token() {
    assert_eq!(gauge::token_of("/r/abc/gauge"), Some("abc"));
    assert_eq!(gauge::token_of("/r//gauge"), None);
    assert_eq!(gauge::token_of("/r/a%20b/gauge"), None);
    assert_eq!(gauge::token_of("/r/abc/data"), None);
}

/// 산림청 자료를 3시간 넘게 못 받았으면 '발령 없음' 이 아니라 모름 — 그 안의 발령은 거두지 않는다
#[test]
fn slide_unknown_when_old() {
    let t = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
    let safety = |got: Option<&str>, on: bool| {
        json!({"at": {"pred": got, "fcst": got}, "pred": [],
               "fcst": [{"sigun": "창원", "kind": "산사태주의보", "lv": 1, "at": "2026-07-01 09:00", "on": on}]})
    };
    let rule = "산사태 주의보 발령 시";
    let now = t("2026-07-01 10:00");
    // 막 받은 때 — 새 칸 없이 앞과 같다
    let s = slide_of(
        &safety(Some("2026-07-01T09:50:00.123456"), true),
        "창원",
        now,
    )
    .unwrap();
    assert_eq!(
        s,
        json!({"fcst": {"kind": "산사태주의보", "lv": 1, "at": "2026-07-01 09:00"}, "pred": null})
    );
    assert!(!slide_unk(rule, &s));
    // 네 시간 전에 받은 '발령 중' — 남겨 두되 모름을 단다
    let s = slide_of(&safety(Some("2026-07-01T05:50:00"), true), "창원", now).unwrap();
    assert_eq!(slide_site(rule, &s), Ok(Some(100)));
    assert_eq!(s["late"], "2026-07-01T05:50:00");
    // 네 시간 전에 받은 '없음' · 받은 적 없음
    let s = slide_of(&safety(Some("2026-07-01T05:50:00"), false), "창원", now).unwrap();
    assert!(slide_unk(rule, &s) && !slide_unk("시간당 30mm", &s));
    let s = slide_of(&safety(None, false), "창원", now).unwrap();
    assert_eq!(s["late"], "모름");
    // 사흘 지난 발령은 '발령 중' 으로 남지 않는다
    let s = slide_of(
        &safety(Some("2026-07-01T09:50:00"), true),
        "창원",
        t("2026-07-04 10:00"),
    )
    .unwrap();
    assert_eq!(s["fcst"], json!(null));
}

#[test]
fn river_miss_names_stations() {
    assert_eq!(
        river_miss(&json!({"stage": 0, "name": "가교", "wl": 1.0})),
        None
    );
    assert_eq!(river_miss(&json!(null)), None);
    let rv = json!({"stage": 0, "name": "세천교", "wl": 2.1, "late": "14:10",
                    "gone": [{"name": "남강교", "late": "13:50", "stage": 0}]});
    assert_eq!(
        river_miss(&rv).as_deref(),
        Some("세천교 모름(14:10 값 2.10m), 남강교(13:50 뒤)")
    );
}
