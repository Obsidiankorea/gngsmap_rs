//! 지어낸 글로만 — 실제 위키 글을 옮기지 않는다.

use std::path::Path;

use super::{
    AlertRow, Pred, alert_rows, body, clean, evac_rows, forest_meanings, guide, guide_json,
    phrase_sections, ratios, resident_rows, section_items,
};

const ALERT: &str = "---
type: 기준
summary: 지어낸 글
---
# 가짜 위기경보

| 구분 | 가 | 나 |
|---|---|---|
| 단위 | 하나 | 둘 |

## 법령 표

| 단계 | 발령기준 | 조치기준 |
|---|---|---|
| 관심 | 관심 시기 | 장비 점검, 연락망 정비 |
| 주의 | 위험 / **산사태주의보 예측정보가 20% 이상의 시군**에서 | **주의·경계 공통**(칸 합침): 순찰 강화, 문자 전송(주민, 이장) |
| 경계 | **주의보 예측정보 40% 이상 또는 경보 예측정보 10% 이상**의 시군 | (위와 같음) |
| 심각 | **경보 예측정보 35% 이상**의 시군 | 앞 단계 조치, [[대책 회의\\|대책]] 마련 |

## 다른 표 (안 읽는다)

| 단계 | 판단기준 | 비고 |
|---|---|---|
| 관심 | 다른 것 | 감시 |
";

const EVAC: &str = "# 가짜 대피 기준

| 단계 | 산사태 재해 | 하천 재해 |
|---|---|---|
| **통제** | 예측 **주의보** [[예보 글|뜻]]<br>12시간 **1㎜ 이상** | 하천 a |
| **사전대피** | 예측 예비경보 이상<br>24시간 2㎜ | 하천 b |
| **긴급대피** | 예측 경보 | 하천 c |

| 단계 | 산사태 재해 (옛) |
|---|---|
| 통제 | 옛 값 |

## 실행 절차

1. 첫째 할 일 — [[상황판단회의]] 뒤
2. **둘째** 할 일

> [!warning] 덧붙임
> 목록이 아니다

## 다음 절

- 다른 절의 목록
";

const RESIDENT: &str = "# 가짜 주민 행동

## 징후

1. 물이 샌다

## 단계마다

| 단계 | 할 일 |
|---|---|
| **주의보** | 소식을 듣는다. 짐을 챙긴다 |
| **경보** | 대피한다(**가스 차단**). 이웃을 살핀다. |
";

const PHRASE: &str = "# 산사태 가짜 문안

## 산사태 — 우려될 때

- 첫 문안
- 둘째 문안

## 산사태 — 발생 시

| 상황 | 행동 |
|---|---|
| 집 | 높은 곳으로 |

## 홍수 예·경보 시

- 산사태가 아닌 절
";

const FOREST: &str = "# 가짜 예측정보

- **주의보**: 지수 80% — 대비
- **예비경보**: 경보까지 한 시간
- **경보**: 즉시 대피
- **주의보**: 두 번째는 무시
- **기타**: 무시
";

#[test]
fn strip_front_matter_and_links() {
    assert!(body(ALERT).starts_with("# 가짜 위기경보"));
    assert_eq!(body("# 머리말 없음"), "# 머리말 없음");
    assert_eq!(
        clean("**굵게** [[글#절|별칭]] · [[다른 글#절]] `코드`"),
        "굵게 별칭 · 다른 글 코드"
    );
}

#[test]
fn alert_table_rows_and_ratios() {
    let rows = alert_rows(body(ALERT));
    let stages: Vec<&str> = rows.iter().map(|r| r.stage.as_str()).collect();
    assert_eq!(stages, ["관심", "주의", "경계", "심각"]);
    assert_eq!(rows[0].actions, ["장비 점검", "연락망 정비"]);
    assert!(rows[0].ratios.is_empty());
    // 굵은 머리는 note, 괄호 안 쉼표는 자르지 않는다
    assert_eq!(rows[1].note.as_deref(), Some("주의·경계 공통(칸 합침)"));
    assert_eq!(rows[1].actions, ["순찰 강화", "문자 전송(주민, 이장)"]);
    assert_eq!(rows[1].ratios, [(Pred::Watch, 20)]);
    // '위와 같음' 은 앞 줄 조치
    assert_eq!(rows[2].actions, rows[1].actions);
    assert_eq!(rows[2].ratios, [(Pred::Watch, 40), (Pred::Warn, 10)]);
    assert_eq!(rows[3].actions, ["앞 단계 조치", "대책 마련"]);
    assert_eq!(rows[3].ratios, [(Pred::Warn, 35)]);
}

#[test]
fn ratio_words() {
    assert_eq!(
        ratios("산사태주의보 예측정보가 5% 이상"),
        [(Pred::Watch, 5)]
    );
    assert_eq!(ratios("경보 예측정보 125 % 이상"), [(Pred::Warn, 125)]);
    // 앞말이 주의보 · 경보가 아니면, 퍼센트가 없으면 읽지 않는다
    assert!(ratios("실황 예측정보 10% 이상").is_empty());
    assert!(ratios("주의보 예측정보가 많을 때").is_empty());
}

#[test]
fn evac_and_procedure() {
    let rows = evac_rows(EVAC);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].0, "통제");
    assert_eq!(rows[0].1, ["예측 주의보 뜻", "12시간 1㎜ 이상"]);
    assert_eq!(
        rows[2],
        ("긴급대피".to_owned(), vec!["예측 경보".to_owned()])
    );
    assert_eq!(
        section_items(EVAC, "실행 절차"),
        ["첫째 할 일 — 상황판단회의 뒤", "둘째 할 일"]
    );
}

#[test]
fn resident_phrase_forest() {
    let r = resident_rows(RESIDENT);
    assert_eq!(
        r[0],
        (
            "주의보".to_owned(),
            vec!["소식을 듣는다.".to_owned(), "짐을 챙긴다".to_owned()]
        )
    );
    assert_eq!(r[1].1, ["대피한다(가스 차단).", "이웃을 살핀다."]);
    let p = phrase_sections(PHRASE);
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].0, "산사태 — 우려될 때");
    assert_eq!(p[1].1, ["집 — 높은 곳으로"]);
    let f = forest_meanings(FOREST);
    assert_eq!(
        f.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["주의보", "예비경보", "경보"]
    );
    assert_eq!(f[0].1, "지수 80% — 대비");
}

#[test]
fn missing_or_odd_pages_give_empty_lists() {
    // 글이 없으면 found false · 빈 목록 — 실패하지 않는다
    let v = guide_json(&[None, None, None, None, None]);
    for k in ["alert", "evac", "resident", "phrases", "forest"] {
        assert_eq!(v[k]["found"], false, "{k}");
    }
    assert_eq!(v["alert"]["stages"], serde_json::json!([]));
    assert_eq!(v["evac"]["procedure"], serde_json::json!([]));
    // 글은 있는데 표 · 절이 없거나 깨짐
    let odd = Some("# 빈 글\n\n| 단계\n|---|\n\n## 실행\n".to_owned());
    let v = guide_json(&[odd.clone(), odd.clone(), odd.clone(), odd.clone(), odd]);
    assert_eq!(v["alert"]["found"], true);
    assert_eq!(v["alert"]["stages"], serde_json::json!([]));
    assert_eq!(v["resident"]["stages"], serde_json::json!([]));
    assert!(alert_rows("").is_empty() && evac_rows("|").is_empty());
    // 위키 폴더가 없어도
    let v = guide(Path::new("/없는/위키/폴더"));
    assert_eq!(v["evac"]["found"], false);
}

#[test]
fn whole_guide_from_folder() {
    let dir = std::env::temp_dir().join(format!("gn-guide-{}", std::process::id()));
    let sub = dir.join("대응").join("기준");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("산사태 위기경보 4단계.md"), ALERT).unwrap();
    std::fs::write(sub.join("통제·대피 기준.md"), EVAC).unwrap();
    std::fs::write(dir.join("산사태·홍수 행동요령.md"), PHRASE).unwrap();
    let v = guide(&dir);
    assert_eq!(v["alert"]["found"], true);
    assert_eq!(v["alert"]["stages"][1]["ratios"][0]["pct"], 20);
    assert_eq!(v["alert"]["stages"][2]["note"], "(위와 같음)");
    assert_eq!(v["evac"]["stages"][1]["stage"], "사전대피");
    assert_eq!(v["resident"]["found"], false);
    assert_eq!(v["phrases"]["sections"][0]["items"][1], "둘째 문안");
    let rows: Vec<AlertRow> = super::alert_rows_at(&dir).unwrap();
    assert_eq!(rows.len(), 4);
    std::fs::remove_dir_all(&dir).ok();
}
