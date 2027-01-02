"use strict";
/* ── 레이어 — 지도 위에 겹칠 것. 왼쪽 위 '레이어'에서 켜고 끈다(서버 설정 overlays) ──
   지금은 기상특보 하나. 차츰 늘린다(시군 위 막대 등) — OVL 에 한 줄 보태면 메뉴에 뜬다. */
const OVL = [
  { id: "alerts", label: "기상특보", short: "특보", key: "A" },
  { id: "stations", label: "관측소", short: "관측소", key: "S" },
  { id: "stnval", label: "지점 강수량 글자", short: "값", key: "V", parent: "stations" },
  { id: "river", label: "하천 · 댐", short: "하천", key: "D" },
  { id: "slide", label: "산사태 예보 · 예측", short: "산사태", key: "J" },
  { id: "reservoir", label: "위험저수지", short: "저수지", key: "K" },
  { id: "flood", label: "침수흔적", short: "침수흔적", key: "N" },
  { id: "district", label: "우려지역 지구", short: "지구", key: "U" },
  { id: "tide", label: "조위", short: "조위", key: "O" },
  { id: "temp", label: "기온", short: "기온", key: "E" },
  { id: "wind", label: "바람(흐름 · 센 곳)", short: "바람", key: "0" },
  { id: "snow", label: "눈 · 적설(구름 · cm)", short: "눈", key: "" },
  { id: "snowonly", label: "적설 — 많이 온 정도(시군 테두리 색)", short: "적설", key: "7", parent: "snow" },
  { id: "relief", label: "지형 음영(산 · 골짜기)", short: "지형", key: "Y", grp: "geo" },
  { id: "low", label: "저지대(표고 10m 이하)", short: "저지대", key: "Z", grp: "geo" },
  { id: "water", label: "강 · 호수 · 저수지", short: "물", key: "", grp: "geo" },
  { id: "waterall", label: "지방하천 늘 보기", short: "지방하천", key: "", parent: "water", grp: "geo" },
  { id: "waterlbl", label: "강 이름 표시(시군 확대)", short: "강 이름", key: "", parent: "water", grp: "geo" },
  { id: "bldg", label: "건물(사람 사는 곳)", short: "건물", key: "", grp: "geo" },
  { id: "roads", label: "도로망(고속 · 국도 · 지방도)", short: "도로", key: "8", grp: "geo" },
  { id: "roadlbl", label: "도로 이름 표시(시군 확대)", short: "도로 이름", key: "", parent: "roads", grp: "geo" },
  { id: "roadcol", label: "등급마다 다른 색(초록 · 주황 · 노랑 · 보라)", short: "도로 색", key: "", parent: "roads", grp: "geo" },
];
/* 레이어 묶음 — 같은 grp 는 한 줄로 */
const LY_GRP = { geo: "지형 · 지리" };
/* 딸린 것은 윈도 메뉴처럼 옆으로(사용자 27-01-01 '아래 레이어가 짤린다') — 켜진 층의 ▸ 에 올리거나 누르면 오른쪽 상자(#ly-sub)에. LY_SUB = 펼친 층 id 또는 묶음 이름 */
let LY_SUB = null, LY_SUB_T = 0;
/* 묶음 체크단추 — 누를 때마다 일부(저장) → 전부 끔 → 전부 켬 → 저장한 일부. 일부 상태에서 누르면 그 조합을 기억한다 */
let LY_GSAVE = {};
try { LY_GSAVE = JSON.parse(localStorage.getItem("gn-ly-gsave") || "{}") || {}; } catch {}
function grpCycle(g) {
  const ids = OVL.filter(x => x.grp === g).map(x => x.id), on = ids.filter(id => OV.has(id));
  let want;
  if (on.length && on.length < ids.length) { LY_GSAVE[g] = on; want = []; }
  else if (!on.length) want = ids;
  else { const sv = (LY_GSAVE[g] || []).filter(id => ids.includes(id)); want = sv.length && sv.length < ids.length ? sv : []; }
  try { localStorage.setItem("gn-ly-gsave", JSON.stringify(LY_GSAVE)); } catch {}
  for (const id of ids) if (OV.has(id) !== want.includes(id)) setOverlay(id, want.includes(id));
}
/* ⓘ 에 올리거나 누르면 뜨는 설명 — 레이어 목록·범례는 짧게 두고 긴 말은 여기에 */
const TIPS = new Map([
  ["ov-alerts", `<b>기상특보</b> — 종류는 시군 이름 옆 <b>그림</b>(눈사람 대설 · 온도계 한파 · 해 폭염 · 비구름 호우 · 바람 강풍 · 소용돌이 태풍 …), 등급은 그림의 <b>테두리</b>:
    노란 동그라미 주의보 · 빨간 육각 경보 · 보라 육각 중대경보. 시군 둘레에도 같은 색 선(주의보 점선 · 경보 실선) — 같은 등급 이웃은 합쳐 바깥에만 긋는다.
    18개 시군이 모두 같은 특보면 지도 위에 크게 하나. 면은 칠하지 않는다 — 강수 청색 면과 섞이지 않게.
    바다 특보 · 예비특보 · 발효 예정은 왼쪽 특보 줄과 바다 위젯 [특보] 탭에. 재현 사례에서는 <b>산출</b> 특보.`],
  ["ov-snow", `<b>눈 · 적설</b> — 지금 눈이 오는 시군은 이름 옆에 <b>눈 내리는 구름</b>(비/눈이면 눈송이 + 빗방울 — 오른쪽 클릭하면 모두 숨긴다), 눈이 오는 땅에는 옅은 <b>점무늬</b>(비/눈은 점 + 빗금 — 밑의 '움직임'에서 천천히 내리게 할 수 있다).
    색은 비와 같은 강수량 색이다(눈은 녹은 물 ㎜). 테두리가 없는 그림은 지금 날씨, 테두리가 있으면 특보다. 적설계는 'cm' 딱지 — 기본은 <b>오늘(0시부터) 신적설</b>이고 딱지를 오른쪽 클릭하면 24시간 · 3시간 · 누적적설 · 번갈아 보기로 바꾼다(빈 점은 새로 온 눈 없이 쌓여 있기만 한 곳). 앞으로 3시간 안에 눈이 될 시군은 점선 칩.
    <b>점선 딱지</b>('22시~ 눈 일부→대부분')는 앞으로 3시간 안의 <b>예상</b> — 기상청 초단기예측 강수형태(5km 격자)이고, 눈이 예상된 격자가 그 시군 땅을 덮는 넓이를 <b>극소</b>(10% 미만) · <b>일부</b>(50% 미만) · <b>대부분</b>(90% 미만) · <b>전지역</b>으로 적고, 넓어지면 '처음→가장 넓을 때'. 이름은 가장 넓은 시각의 것이고, 마우스를 올리면 시각마다 나온다.
    눈이 관측되거나 대설특보가 나면 저절로 켜진다. 강수형태는 기상청 동네예보 실황(5km 격자).`],
  ["ov-stations", `<b>관측소</b> — 경남 AWS 55곳의 실측을 지금 그린 격자와 <b>같은 시각</b>으로.
    마름모 속은 지도와 같은 색 단계라 둘레와 색이 다르면 격자와 실측이 어긋난 곳이다.
    ◇ 0 · × 기상청 결측 · 점선 = 그 시각 값을 못 받음. 점에 마우스를 올리면 실측 · 그 칸 격자 · 차이.
    예측 층에서는 자리만. 경남 AWS(내부망) 지점은 이 층에 없다 — 시군을 누르면 오른쪽 패널에 목록으로 나온다(막대 파랑 경남 · 청록 기상청).`],
  ["ov-river", `<b>하천 · 댐</b> — 경남 하천 수위 관측소(눈금 막대) · 댐 · 보를 홍수통제소 자료로. 막대 색은 수위 단계, 주의보부터는 번쩍인다. 네모 테두리는 그 지점에 걸린 홍수예보.
    낙동강 위쪽(경북 · 대구) 댐 · 보도 함께 — 경남으로 흘러드는 물이라 점선 둘레로. 점에 마우스를 올리면 수위 · 기준 수위 · 1시간 변화 · 방류. 10분마다 갱신.`],
  ["ov-slide", `<b>산사태 예보 · 예측</b> — 시장 · 군수가 낸 산사태 주의보 · 경보(예보)는 시군 이름에 테두리, 산림청 예측정보는 이름 옆 산 그림(갈색 주의보 · 빨강 경보).
    서버는 경남에 호우 · 태풍 특보가 있을 때만 받는다(범례에서 '늘 받기'로 바꿀 수 있다).
    작은 마름모는 <b>산사태취약지역</b>(노랑 토석류 · 빨강 산사태, 경상남도 지정현황 2026-05) — 올리면 지번 · 지정대피소. 켜고 끄기 · 설명은 우려지역 지구 패널에서.`],
  ["ov-reservoir", `<b>위험저수지</b> — 재해위험 저수지 계측기(수위계 · 경사계) 세모. 발령 중이면 단계 색(관심~대피), 해제면 회색. 마우스를 올리면 현수위 · 기준.`],
  ["ov-flood", `<b>침수흔적</b> — 2002년부터 실제 침수된 구역(행정안전부 침수흔적도)을 옅은 파랑 면으로. 마우스를 올리면 해 · 재해 이름 · 침수심.`],
  ["ov-district", `<b>우려지역 지구</b> — 위키 인명피해 우려지역 지구(산사태 · 하천 · 지하차도 · 해안 · 야영장 등)를 유형 색 점으로. 시군을 확대하면 필지 모양도.
    점에 마우스를 올리면 지구 이름 · 대피기준, 누르면 상황판단 창에서 그 지구를 연다. 좌표는 연속지적도 필지 중심(대표 한 점).`],
  ["ov-temp", `<b>기온</b> — 시군명을 그 시군 평균 기온 색으로, 이름 아래 막대는 그 시군에서 가장 낮은 지점 ~ 가장 높은 지점(흰 금 · 숫자 = 평균, 최저 · 최고 숫자는 메뉴에서). 기상청 AWS 정시 기온이다. 내부망 PC 에서는 <b>스방 시군 현재기온</b>을 쓴다 — 시군마다 한 값이라 숫자는 그 시각 기온, 막대는 그날 0시부터의 최저 ~ 최고(스방이 비면 기상청 값, 목록 머리에 적힌다). 막대를 <b>오른쪽 클릭</b>하면 그 시군 지점별 평균 · 최저 · 최고와 예상 최저 · 최고가 뜬다. 재생하면 그 시각 것으로 바뀐다. 산 위 지점(지리산 · 가야산)도 평균에 든다.
    마우스가 3초 쉬면 왼쪽 아이콘 자리에 시군별 목록과 온도 범례가 나오고, 움직이면 사라진다. 목록 차례는 관제순 · 오름 · 내림. 모두 레이어 메뉴의 기온 ▸ 에서 고른다. 폭염 화면(M)은 시군 면과 오른쪽 패널까지 기온으로 바뀐다.`],
  ["ov-wind", `<b>바람</b> — 흐르는 선은 기상청 AWS 55곳의 <b>10분 평균 바람</b>(방향 · 빠르기). 흰 선, 1시간 최대 순간풍속이 20m/s 를 넘은 곳은 <b>주황</b>, 26m/s 는 <b>빨강</b>.
    관측소 사이는 이어 그린 추정이라 관측소에서 멀면 흐려진다. 1분마다 갱신.
    범례 옆 표는 강풍특보가 걸린 시군마다 그 구역에서 가장 센 지점 — 막대는 평균(진하게)과 1시간 최대 순간(옅게), 노란 금은 주의보 기준 순간 20m/s. 끝줄은 특보 밖에서 가장 센 곳, 맨 밑 색 띠는 순간풍속 범례.
    ❚❚ 로 흐름을 멈춘다. 땅 색까지 바람으로 보려면 <b>강풍 화면</b>(왼쪽 위 아이콘 · M).`],
  ["ov-relief", `<b>지형 음영</b> — 산줄기 · 골짜기를 그늘(북서쪽 빛)로. 강수 색 위에 얇게 겹쳐 비가 산지인지 들판인지 읽힌다.
    시군 이상 확대하면 30m 자료 조각으로 바뀌고 등고선(100m 가는 선 · 500m 굵은 선)이 나온다 — 보이는 조각만 받아 느려지지 않는다.
    켜 두면 마우스 자리 <b>표고</b>(약, 125m 칸)도 풍선에 뜬다. 표고 = 공개 지형 타일(SRTM 등).`],
  ["ov-low", `<b>저지대</b> — 표고 0~10m 땅을 민트색으로(강수 청색과 안 겹치게)(낙동강 하구 · 김해 · 창원 · 해안 매립지 등). 배수 · 침수에 약한 곳을 짐작하는 용도.
    실제 침수 범위는 '침수흔적'과 같이 본다. 해안선 언저리는 표고 자료가 거칠어 바다 쪽으로 조금 번진다.`],
  ["ov-water", `<b>강 · 호수 · 저수지</b> — 국토지리정보원 연속수치지형도. 국가하천은 굵은 하늘색 선, 지방하천은 가는 선, 소하천은 시군을 고른 확대에서만.
    호수 · 저수지(1ha 이상)와 넓은 강의 물은 면으로. 경남 밖은 회색으로 흐리게. 켜면 지도 오른쪽 아래에 출처가 뜬다.`],
  ["ov-waterall", `<b>지방하천 늘 보기</b> — 끄면(기본) 지방하천은 시군을 고른 확대에서만 보인다. 켜면 경남 전체 화면에서도 — 줄기가 촘촘해 비 색이 덜 보인다.`],
  ["ov-waterlbl", `<b>강 이름 표시</b> — 시군을 골라 확대했을 때 국가 · 지방하천 이름을 강을 따라 단다(읍면동 이름 · 관측소 글자와 겹치지 않는 자리만). 이름은 국토지리정보원 하천중심선의 이름 칸.`],
  ["ov-roads", `<b>도로망</b> — 일반국도(모래색) · 지방도(국가지원지방도 포함, 회색) 선, 고속도로는 관할이 아니라 흐리게. <b>시군도</b>는 시군을 골라 확대했을 때만(그 시군 자료를 그때 받는다) — 침수가 잦은 이면 · 마을 길.
    선에 마우스를 올리면 도로 이름 · 노선 번호. 국가교통정보센터 전국 표준노드링크(2026-11-11 판)를 경남만 잘라 30m 로 줄인 것 — 교통 상황(통제 · 정체)은 아직 아니다.
    경남 밖은 고속도로만 흐리게. 나들목 · 분기점 연결로는 뺐다. 켜면 지도 오른쪽 아래에 출처가 뜬다.`],
  ["ov-roadlbl", `<b>도로 이름 표시</b> — 시군을 골라 확대했을 때 고속도로 · 국도 · 지방도 이름을 도로를 따라 단다(읍면동 · 강 이름 · 관측소 글자와 겹치지 않는 자리만).
    국도 · 지방도는 시군마다 이름이 바뀌어(○○대로) 그 노선에서 가장 긴 구간의 이름 하나를 단다. 이름이 없으면 '국도 14호선'처럼 번호로.`],
  ["ov-roadcol", `<b>등급마다 다른 색</b> — 기본은 비 색과 안 섞이게 모래 · 회색 계열이라 등급끼리 잘 안 갈린다. 켜면 고속도로 초록 · 국도 주황 · 지방도 노랑 · 시군도 보라로 또렷하게(고속도로도 덜 흐리게).`],
  ["ov-bldg", `<b>건물(사람 사는 곳)</b> — 경남 건물 전부(국토교통부 GIS건물통합정보, 약 160만 동)를 모래색으로. 진할수록 건물이 빽빽하다(시가지 · 아파트 단지), 옅은 점은 시골 마을.
    시군을 고르면 더 자세한 조각으로 바뀐다. 매월 갱신 자료 — 받은 달 기준. 켜면 지도 오른쪽 아래에 출처가 뜬다.`],
  ["ov-tide", `<b>조위</b> — 경남 해안 조위관측소의 바닷물 높이(해양조사원). 표식의 숫자는 지금 실측, 괄호는 예측과의 차이.
    마우스를 올리면 요약, 누르면 게이지 · 물결 팝업. 대조기 기간에는 아이콘 옆에 표시한다.`],
  ["ov-stnval", `<b>지점 강수량 글자</b> — 관측소 옆에 값을 단다. 센 곳부터 빈자리에만, 상위 셋은 지점 이름도.
    시군을 골랐으면 그 시군 지점만. 켜면 지도가 붐빌 수 있어 기본은 끔 — 점 색만으로도 단계는 읽힌다.`],
]);
let OV = new Set();
/* 켜진 레이어 아이콘 — 누르면 그 범례·설명이 오른쪽으로 펼쳐진다(다시 누르면 닫힌다). 하나씩만 */
/* 도로망 범례 — 등급 셋(선 굵기 · 색은 GL 층과 같은 테마 변수) */
function renderRoadLegend() {
  const box = $("ly-roads");
  box.hidden = !OV.has("roads") || LY_OPEN !== "roads";
  if (box.hidden) return;
  const ln = (c, w) => `<svg width="34" height="10" aria-hidden="true"><line x1="2" y1="5" x2="32" y2="5" stroke="var(${c})" stroke-width="${w}" stroke-linecap="round"/></svg>`;
  box.innerHTML = `<div class="hd2"><b>도로망</b><span>2026-11-11 판</span></div>`
    + [["--road-2", 2.2, "일반국도", ""], ["--road-3", 1.4, "지방도", "국가지원지방도 포함"], ["--road-4", 1, "시군도", "시군을 골라 확대했을 때만"], ["--road-1", 1.6, "고속도로", OV.has("roadcol") ? "관할 밖" : "흐리게(관할 밖)"]]
      .map(([c, w, n, d]) => `<div class="rr">${ln(c, w)}<b>${n}</b><span>${d}</span></div>`).join("")
    + `<div class="nt">선에 마우스를 올리면 이름 · 노선 번호. 골목길 · 연결로는 없다(원본에 시군도보다 작은 등급이 없다). 출처 국가교통정보센터 표준노드링크</div>`;
}
const OV_IC = {
  alerts: `<svg viewBox="0 0 24 24"><path d="M7 16.5a4.2 4.2 0 0 1-.5-8.3 5.6 5.6 0 0 1 10.8 1.3A3.5 3.5 0 0 1 17 16.5"/><path d="m12.6 12-2.4 3.6h2.8L11.4 20"/></svg>`,
  stations: `<svg viewBox="0 0 24 24"><path d="M12 4 20 12 12 20 4 12z"/><circle cx="12" cy="12" r="2" fill="currentColor" stroke="none"/></svg>`,
  roads: `<svg viewBox="0 0 24 24"><path d="M8 3 5 21M16 3l3 18"/><path d="M12 4v3M12 10.5v3M12 17v3"/></svg>`,
  tide: `<svg viewBox="0 0 24 24"><path d="M3 15c2.2-2 3.8-2 6 0s3.8 2 6 0 3.8-2 6 0"/><path d="M3 20c2.2-2 3.8-2 6 0s3.8 2 6 0 3.8-2 6 0" opacity=".5"/><path d="M12 11V3M8.8 6 12 3l3.2 3"/></svg>`,
  slide: `<svg viewBox="0 0 24 24"><path d="M3 19 9.5 8l3.5 6 2-3 6 8z"/><path d="m11 13 1.5 1.5M8 16l1.5 1" opacity=".6"/></svg>`,
  reservoir: `<svg viewBox="0 0 24 24"><path d="M12 4 21 19H3z"/><path d="M7.5 15.5c1.5-1 3-1 4.5 0s3 1 4.5 0" opacity=".7"/></svg>`,
  district: `<svg viewBox="0 0 24 24"><circle cx="7" cy="8" r="2.2"/><circle cx="16" cy="7" r="2.2"/><circle cx="11" cy="16" r="2.2"/><path d="M4 20h16" opacity=".5"/></svg>`,
  flood: `<svg viewBox="0 0 24 24"><path d="M4 6h16v12H4z" opacity=".5"/><path d="M4 14c2.7-2 5.3-2 8 0s5.3 2 8 0"/></svg>`,
  river: `<svg viewBox="0 0 24 24"><path d="M3 8.5c2.2-2 3.8-2 6 0s3.8 2 6 0 3.8-2 6 0"/><path d="M3 13.5c2.2-2 3.8-2 6 0s3.8 2 6 0 3.8-2 6 0"/><path d="M3 18.5c2.2-2 3.8-2 6 0s3.8 2 6 0 3.8-2 6 0" opacity=".5"/></svg>`,
};
let LY_OPEN = null;                     // 펼친 범례(stations) — 창마다 기억
try { LY_OPEN = localStorage.getItem("gn-map-lyopen") || null; } catch {}
if (LY_OPEN === "alerts") LY_OPEN = null;
/* 특보 줄 — 레이어 아이콘 밑에 얇게 세로로(지도 왼쪽 빈자리). 펼쳐 두면 지도가 그 오른쪽으로 비켜 선다(겹치지 않게).
   ⚠️ 예전에는 아이콘 오른쪽으로 340px 상자가 지도 북서쪽(함양 · 거창)을 덮어 평소엔 접어 뒀다(10-24 얇은 줄로).
   창마다 기억(gn-map-alopen) — 처음엔 펼침. 관측소 범례와 따로 논다(둘 다 펼칠 수 있다) */
let AL_OPEN = true, AL_POS = { dx: 0, dy: 0 };
try { const v = localStorage.getItem("gn-map-alopen"); if (v !== null) AL_OPEN = v === "1"; } catch {}
try { const p = JSON.parse(localStorage.getItem("gn-map-alpos") || "null"); if (p && isFinite(p.dx) && isFinite(p.dy)) AL_POS = p; } catch {}
/* 특보 줄 끌어 옮기기 — 머리를 잡고. 위로 올리면 아이콘을 덮는다(줄이 불투명이라 비치지 않는다). 두 번 누르면 제자리 */
{
  const al = $("ly-alerts");
  al.addEventListener("pointerdown", ev => {
    const hd = ev.target.closest("#al-hd");
    if (!hd || ev.button !== 0 || ev.target.closest(".fd, .inf, .als")) return;
    hd.setPointerCapture(ev.pointerId); al.classList.add("drag");
    const k = V?.k || 1, x0 = ev.clientX, y0 = ev.clientY, p0 = { ...AL_POS }, l0 = parseFloat(al.style.left) || 0, t0 = parseFloat(al.style.top) || 0;
    hd.onpointermove = e => { al.style.left = l0 + (e.clientX - x0) / k + "px"; al.style.top = t0 + (e.clientY - y0) / k + "px"; };
    hd.onpointerup = hd.onpointercancel = e => {
      hd.onpointermove = hd.onpointerup = null; al.classList.remove("drag");
      AL_POS = { dx: Math.round(p0.dx + (e.clientX - x0) / k), dy: Math.round(p0.dy + (e.clientY - y0) / k) };
      try { localStorage.setItem("gn-map-alpos", JSON.stringify(AL_POS)); } catch {}
      fitAlCol(); if (V) { camGo(true); placeSw(); }
    };
  });
  al.addEventListener("dblclick", ev => {
    if (!ev.target.closest("#al-hd") || ev.target.closest(".fd, .inf, .als")) return;
    AL_POS = { dx: 0, dy: 0 }; try { localStorage.removeItem("gn-map-alpos"); } catch {}
    fitAlCol(); if (V) { camGo(true); placeSw(); }
  });
}
const alShown = () => AL_OPEN && OV.has("alerts");
function setAlOpen(on) {
  AL_OPEN = on;
  try { localStorage.setItem("gn-map-alopen", on ? "1" : "0"); } catch {}
  alWake();                               // 아이콘 자리 모드 — 펼치면 3초 뒤 줄이 위로
  renderLayers();
  drawAlerts();                           // 바다 특보 글자 — 줄이 펼쳐져 있으면 줄이 적는다
  if (V) { camGo(true); placeSw(); }      // 지도가 줄 오른쪽으로 비켜 서거나 돌아온다
}
function setLyOpen(id) {
  LY_OPEN = id;
  if (id) { $("ly-menu").hidden = true; $("ly-btn").setAttribute("aria-expanded", "false"); }   // 같은 자리 — 하나만
  try { localStorage.setItem("gn-map-lyopen", id || ""); } catch {}
  renderLayers();
}
function renderLyIcons() {
  const box = $("ly-act");
  const lvTop = () => {                   // 지금 가장 센 특보 — 아이콘 색
    const lv = alLand().reduce((a, g) => ((LVRANK[g.lv] || 0) > (LVRANK[a] || 0) ? g.lv : a), null);
    return !lv ? "" : alAt().old ? "var(--ink-3)" : `var(--lv-${lv})`;      // 확인한 지 오래면 회색 — 접어 두면 숫자만 보인다
  };
  box.innerHTML = ["alerts", "stations", "river", ...SAF_IDS, "district", "tide", "roads"].filter(id => OV.has(id)).map(id => {
    const o = OVL.find(x => x.id === id);
    const hiR = RIV?.rows ? RIV.rows.filter(s => s.kind === "wl" && (s.stage ?? -1) >= 1 && selHas(s.sigun)).length : 0;
    const sfN = id === "district" ? 0 : safCount(id);
    const n = id === "alerts" && ALERTS && !ALERTS.err ? alLand().length + alSea().length : id === "river" ? hiR : id === "tide" ? tdHigh().length : sfN;
    const col = id === "alerts" ? lvTop() : id === "river" && hiR ? (rvMax() >= 1 ? RV_C[rvMax()] : "var(--ink-3)") : id === "tide" ? tdCol() : sfN ? "var(--lv-watch)" : "";
    return `<button class="ly-ic sm" data-d="${id}" aria-expanded="${id === "alerts" ? alShown() : LY_OPEN === id}" title="${o.label} — 눌러서 ${id === "alerts" ? "특보 줄 펼치기 · 접기" : "범례·설명"} (${o.key}: 끄기)"
      ${col ? `style="color:${col}"` : ""}>${OV_IC[id]}${n ? `<span class="bd" style="background:${col || "var(--ink-3)"}">${n}</span>` : ""}${id === "tide" ? tdSpringChip() : ""}</button>`;
  }).join("");
  for (const b of box.querySelectorAll("[data-d]")) b.onclick = () => (b.dataset.d === "alerts" ? setAlOpen(!AL_OPEN)
    : setLyOpen(LY_OPEN === b.dataset.d ? null : b.dataset.d));
  // 관측소 범례는 누른 아이콘 오른쪽 그 높이에. 특보 줄은 아이콘들 밑에 — 범례 위까지(넘치면 굴린다)
  const ic = box.querySelector(`[data-d="stations"]`);
  if (ic) $("ly-stn").style.top = ic.offsetTop + "px";
  const ir = box.querySelector(`[data-d="river"]`);
  if (ir) $("ly-river").style.top = ir.offsetTop + "px";
  for (const sid of SAF_IDS) { const b = box.querySelector(`[data-d="${sid}"]`); if (b) $(`ly-${sid}`).style.top = b.offsetTop + "px"; }
  const ird = box.querySelector(`[data-d="roads"]`);
  if (ird) $("ly-roads").style.top = ird.offsetTop + "px";
  const it = box.querySelector(`[data-d="tide"]`);
  if (it) { $("ly-tide").style.top = it.offsetTop + "px"; tdFit(); }
  if (AL_IDLE && !alShown()) alIdleSet(false);   // 특보 줄을 접거나 끄면 아이콘을 다시
  fitAlCol();
}
/* 특보 줄 자리 — 아이콘들 밑에서 범례 위까지(범례가 바뀌면 다시 — 기상청 색 누적은 범례가 길다) */
function fitAlCol() {
  if (TP_IDLE) tpList();                                       // 시군 기온 목록도 범례 위까지 다시 잰다
  const al = $("ly-alerts"), box = $("ly-act");
  if (al.hidden || al.classList.contains("drag")) return;
  const last = box.offsetHeight ? box : $("ly-btn"), k = V?.k || 1;
  // 기본 자리(아이콘들 밑) + 사람이 옮긴 만큼(AL_POS, 이 화면에 기억). 판 밖으로 나가지 않게
  al.style.left = AL_POS.dx + "px";
  al.style.top = (AL_IDLE ? $("ly-btn").offsetTop : last.offsetTop + last.offsetHeight + 8) + AL_POS.dy + "px";   // 아이콘 자리 모드에서 쉬는 동안은 맨 위로
  const st = $("stage").getBoundingClientRect();
  let r = al.getBoundingClientRect();
  if (r.top < st.top + 6) { al.style.top = parseFloat(al.style.top) + (st.top + 6 - r.top) / k + "px"; r = al.getBoundingClientRect(); }
  if (r.left < st.left + 4) { al.style.left = parseFloat(al.style.left) + (st.left + 4 - r.left) / k + "px"; r = al.getBoundingClientRect(); }
  if (TP_IDLE) {                                               // 쉬는 동안 아이콘 자리에 시군 기온 목록(06i) — 겹치면 그 밑으로
    const q = $("tplist").getBoundingClientRect();
    if (r.left < q.right && r.right > q.left && r.top < q.bottom + 8) { al.style.top = parseFloat(al.style.top) + (q.bottom + 10 - r.top) / k + "px"; r = al.getBoundingClientRect(); }
  }
  // 밑 끝 — 범례와 겹치는 세로 줄이면 범례 위까지, 아니면 판 밑까지
  const lg = $("legend").getBoundingClientRect();
  const bottom = r.left < lg.right && r.right > lg.left ? lg.top - 14 : st.bottom - 16;
  al.style.maxHeight = Math.max(100, (bottom - r.top) / k).toFixed(0) + "px";
  document.body.classList.toggle("tp-noal", TP_IDLE && (bottom - r.top) / k < 96);
  if (typeof placeSnowMsg === "function") placeSnowMsg();     // '지금 볼 것'은 특보 줄 밑
}
/* 특보 줄 자리(설정 › 화면 › 특보 알림) — below: 아이콘들 밑(기본) · rail: 아이콘 자리.
   rail 이면 마우스가 3초 쉬면 왼쪽 아이콘이 숨고 특보 줄이 맨 위로 올라간다. 마우스를 움직이면 아이콘이 다시 뜨고 줄은 그 밑으로.
   레이어 메뉴 · 범례를 펼쳐 두었거나 마우스가 왼쪽 막대 위에 있으면 숨지 않는다. 특보 줄을 접으면 아이콘은 늘 보인다. 이 화면마다 기억 */
let AL_RAIL = "below", AL_IDLE = false, AL_IDLE_T = null, AL_HOVER = false;
try { AL_RAIL = localStorage.getItem("gn-al-rail") || "below"; } catch {}
function alIdleSet(on) {
  on = !!on && AL_RAIL === "rail" && alShown();
  if (on === AL_IDLE) return;
  AL_IDLE = on;
  document.body.classList.toggle("al-idle", on);
  fitAlCol();
}
function alWake() {
  alIdleSet(false);
  clearTimeout(AL_IDLE_T);
  if (AL_RAIL !== "rail") return;
  AL_IDLE_T = setTimeout(function chk() {
    const busy = AL_HOVER || [...$("layers").querySelectorAll(".ly-pop")].some(p => p.id !== "ly-alerts" && !p.hidden);
    if (busy) { AL_IDLE_T = setTimeout(chk, 1000); return; }
    alIdleSet(true);
  }, 3000);
}
function setAlRail(v) {
  AL_RAIL = v === "rail" ? "rail" : "below";
  try { localStorage.setItem("gn-al-rail", AL_RAIL); } catch {}
  document.body.classList.toggle("al-railm", AL_RAIL === "rail");
  alWake();
}
document.addEventListener("pointermove", alWake, { passive: true });
$("layers").addEventListener("pointerenter", () => { AL_HOVER = true; });
$("layers").addEventListener("pointerleave", () => { AL_HOVER = false; });
setAlRail(AL_RAIL);
/* 한 줄 — 이름 · 키 · ⓘ(설명) · ▸(딸린 것). 딸린 항목은 부모가 꺼져 있으면 흐리게 */
const lyItem = (o, sub) => `<label class="ly-it${o.parent ? " sub" : ""}${o.parent && !OV.has(o.parent) ? " off" : ""}" data-row="${o.id}"${sub ? ' data-sub="1"' : ""}><input type="checkbox" data-ov="${o.id}" ${OV.has(o.id) ? "checked" : ""}${o.parent && !OV.has(o.parent) ? " disabled" : ""}>
    <b>${o.label}</b>${o.key ? `<kbd>${o.key}</kbd>` : "<span></span>"}<i class="inf" data-tip="ov-${o.id}" aria-label="설명">i</i>${sub ? lyMore(o.id, o.label) : "<span></span>"}</label>`;
const lyMore = (id, t) => `<button type="button" class="ly-mo" data-mo="${id}" aria-expanded="${LY_SUB === id}" aria-label="${t} 더 고르기">▸</button>`;
/* 층에 딸린 것 — 꺼진 층은 없다 */
function lyKids(id) {
  if (LY_GRP[id]) return OVL.filter(o => o.grp === id).map(o => lyItem(o)).join("");
  if (!OV.has(id)) return "";
  return OVL.filter(o => !o.grp && o.parent === id).map(o => lyItem(o)).join("") + (id === "snow" ? snowPaintRow() : id === "wind" ? windRow() : id === "temp" ? tempRow() : "");
}
function setLySub(id) {
  clearTimeout(LY_SUB_T);
  if (id === LY_SUB) return;
  LY_SUB = id;
  renderLyMenu();
}
/* 메뉴 · 옆 상자가 판 밖으로 나가지 않게 — 판이 낮으면 목록이 굴러가고, 옆 상자는 그 줄 높이에서 밑이 넘치면 위로, 오른쪽이 모자라면(폰) 왼쪽으로 물린다 */
function placeLyMenu() {
  const m = $("ly-menu"), list = m.querySelector(".ly-list"), sub = $("ly-sub");
  if (m.hidden || !list) return;
  const k = V?.k || 1, st = $("stage").getBoundingClientRect(), r = m.getBoundingClientRect(), room = Math.max(120, (st.bottom - r.top) / k - 14);
  list.style.maxHeight = room.toFixed(0) + "px";
  const row = LY_SUB && m.querySelector(`[data-row="${LY_SUB}"]`);
  if (sub.hidden || !row) return;
  sub.style.maxHeight = room.toFixed(0) + "px";
  const wide = (st.right - r.left) / k - sub.offsetWidth - 8;
  sub.style.left = Math.max(28, Math.min(m.offsetWidth + 3, wide)).toFixed(0) + "px";
  sub.style.top = Math.max(0, Math.min(row.offsetTop - list.scrollTop - 5, room - sub.offsetHeight)).toFixed(0) + "px";
}
function renderLyMenu() {
  const m = $("ly-menu"), was = m.querySelector(".ly-list")?.scrollTop || 0;
  let html = "";
  for (const o of OVL) {
    if (!o.grp) { if (!o.parent) html += lyItem(o, !!lyKids(o.id)); continue; }
    if (OVL.find(x => x.grp === o.grp) !== o) continue;            // 묶음은 첫 항목 자리에 한 번
    const its = OVL.filter(x => x.grp === o.grp), top = its.filter(x => !x.parent), on = top.filter(x => OV.has(x.id)).length;
    const all = its.filter(x => OV.has(x.id)).length;
    html += `<div class="ly-it ly-ghd" data-row="${o.grp}" data-sub="1"><input type="checkbox" class="ly-gck" data-gck="${o.grp}" data-mix="${all && all < its.length ? 1 : ""}" ${all === its.length ? "checked" : ""} aria-label="${LY_GRP[o.grp]} 전부 켜고 끄기">`
      + `<button type="button" class="ly-grp" data-mo="${o.grp}"><b>${LY_GRP[o.grp]}</b></button><small class="${on ? "on" : ""}">${on}/${top.length}</small><span></span>${lyMore(o.grp, LY_GRP[o.grp])}</div>`;
  }
  const kids = LY_SUB ? lyKids(LY_SUB) : "";
  if (!kids) LY_SUB = null;
  m.innerHTML = `<div class="ly-list">${html}</div><div id="ly-sub" class="${LY_GRP[LY_SUB] ? "g" : ""}"${kids ? "" : " hidden"}>${kids}</div>`;
  const list = m.querySelector(".ly-list");
  list.scrollTop = was; list.onscroll = placeLyMenu;
  m.querySelector(`[data-row="${LY_SUB}"]`)?.classList.add("op");
  for (const c of $("ly-menu").querySelectorAll("input[data-ov]")) c.onchange = () => { if (c.checked && !c.closest("#ly-sub")) LY_SUB = c.dataset.ov; setOverlay(c.dataset.ov, c.checked); };      // 켜면 딸린 것이 바로 옆에
  for (const b of $("ly-menu").querySelectorAll("button[data-snp]")) b.onclick = () => setSnowPaint(b.dataset.snp);
  for (const b of $("ly-menu").querySelectorAll("button[data-snm]")) b.onclick = () => setSnowMove(b.dataset.snm);
  for (const b of $("ly-menu").querySelectorAll("button[data-wdm]")) b.onclick = () => setWindMove(b.dataset.wdm);
  for (const b of $("ly-menu").querySelectorAll("button[data-wdt]")) b.onclick = () => setWindTbl(b.dataset.wdt === "1");
  for (const b of $("ly-menu").querySelectorAll("button[data-tp]")) b.onclick = () => setTemp(b.dataset.tp, b.dataset.v);
  for (const b of $("ly-menu").querySelectorAll("button[data-sni]")) b.onclick = () => setSnowIcon(b.dataset.sni === "on");
  for (const c of $("ly-menu").querySelectorAll("input[data-gck]")) { c.indeterminate = !!c.dataset.mix; c.onchange = () => grpCycle(c.dataset.gck); }
  for (const b of $("ly-menu").querySelectorAll("button[data-mo]")) b.onclick = ev => setLySub(ev.pointerType === "touch" && LY_SUB === b.dataset.mo ? null : b.dataset.mo);
  placeLyMenu();
}
/* 마우스 — 줄에 올리면 잠깐 뒤 그 줄 것으로. 옆 상자로 비스듬히 건너가는 동안 다른 줄을 스쳐도 닫히지 않게 조금 기다린다 */
$("ly-menu").addEventListener("pointerover", ev => {
  if (ev.pointerType === "touch") return;
  clearTimeout(LY_SUB_T);
  const row = ev.target.closest(".ly-list [data-row]");
  if (!row) return;
  const want = row.dataset.sub ? row.dataset.row : null;
  if (want !== LY_SUB) LY_SUB_T = setTimeout(() => setLySub(want), LY_SUB ? 280 : 120);
});
window.addEventListener("resize", placeLyMenu);
function renderLayers() {
  if (LY_OPEN && !OV.has(LY_OPEN)) LY_OPEN = null;
  renderLyMenu();
  renderAlertLegend();
  renderStnLegend();
  renderRiverLegend();
  renderSafetyLegend();
  districtLegend();
  renderTideLegend();
  renderRoadLegend();
  renderLyIcons();
}
function setOverlay(id, on) {
  on ? OV.add(id) : OV.delete(id);
  if (id === "snow") SNOW_AUTO = false;                    // 사람이 고른 것 — 이제 남긴다
  saveSetting({ overlays: [...OV] });
  if (id === "alerts") { if (on) loadAlerts(); else { ALERTS = null; drawAlerts(); draw(); swAlertsNew(); } if (V) { camGo(true); placeSw(); } }
  if (id === "stations") loadStations();
  if (id === "river") { if (on) setLyOpen("river"); loadRiver(); }
  if (SAF_IDS.includes(id)) { if (on) setLyOpen(id); loadSafety(); }
  if (id === "tide") { if (on) setLyOpen("tide"); loadTide(); }
  if (id === "temp") loadHeat();
  if (id === "wind") loadWind();
  if (id === "snow" && !on) SNOW_OFF = true;               // 끈 뒤로는 눈이 와도 이 창에서 저절로 켜지 않는다
  if (id === "snow" || id === "snowonly") { drawSnow(); buildLegend(); glLate(); drawLabels(); if (CARDS && !CARDS.err) renderCards(); }
  if (id === "district") { if (on) setLyOpen(id); loadDistrict(); }
  if (id === "stnval") drawStations();
  if (id === "relief" || id === "low" || id === "bldg") glTerrain();
  if (id === "roads" || id === "roadcol") { if (on) setLyOpen("roads"); glRoads(); }
  if (id === "roads" || id === "roadlbl") drawStations();       // 도로 이름(시군 확대) — 읍면동 이름과 같이 다시 단다
  if (id === "water" || id === "waterall" || id === "waterlbl") { glWater(); drawStations(); }
  renderLayers();
}
$("ly-btn").onclick = () => {
  const open = $("ly-menu").hidden;
  $("ly-menu").hidden = !open;
  $("ly-btn").setAttribute("aria-expanded", String(open));
  if (open) { LY_SUB = null; renderLyMenu(); } else clearTimeout(LY_SUB_T);
  if (open && LY_OPEN) setLyOpen(null);   // 메뉴와 범례가 같은 자리에 겹치지 않게
};
document.addEventListener("pointerdown", ev => {
  if (!$("ly-menu").hidden && !ev.target.closest?.("#layers")) {
    $("ly-menu").hidden = true; $("ly-btn").setAttribute("aria-expanded", "false");
  }
});

/* ── 기상특보 ─────────────────────────────────────────────────────────
   ⚠️ **면을 칠하지 않는다.** 강수는 청색 면이다 — 특보까지 면이면 두 색이 섞여 둘 다 못 읽는다.
   종류는 시군 이름 옆 **그림**(04b-wxart), 등급은 그 테두리와 시군 둘레 선 — 주의보 노랑 동그라미 · 점선, 경보 빨강 육각 · 실선, 중대경보 보라 육각 · 겹실선.
   ⚠️ 색만으로 가르지 않는다: 테두리 모양과 선 꼴이 같이 달라 흑백 · 색약에서도 갈린다.
   둘레 선은 같은 등급 이웃 시군을 **합쳐 바깥에만** 긋는다(12-26). 예전에는 시군마다 두르고 이름 밑에 '한파주의보' 딱지를 달아, 전역 특보면 점선과 딱지 열여덟 장이 지도를 덮었다.
   선은 제 땅 **안쪽**에만(제 모양으로 잘라 낸다) — 등급이 다른 이웃의 선과 겹치지 않는다. 일부 구역만(합천 서북부 등)이면 그 읍면만 두른다.
   바다 특보는 바다 위젯 · 특보 줄에(둘 다 없으면 바다 위에), 예비특보는 지도에 긋지 않는다(발효 전이다). */
let ALERTS = null, ALERTBOX = [];
const LVRANK = { severe: 3, warn: 2, watch: 1 };
const LVNAME = { severe: "중대경보", warn: "경보", watch: "주의보" };
/* '합천서북부' → ['합천', '서북'], '창원시' → ['창원', ''] — 시군 이름 뒤가 시 · 군 · 방위(…부)일 때만.
   ⚠️ 앞머리만 맞추면 '남해서부서쪽먼바다'(전남 쪽 바다)가 남해군 특보로 그려졌다. 바다 구역은 시군이 아니다 */
function regSig(reg) {
  if (/바다|해상/.test(reg)) return [null, ""];
  for (const s of ORDER_GN()) if (reg.startsWith(s)) {
    // ⚠️ API 가 세부구역을 '하동군북부'처럼 군을 붙여 주기도 한다(10-27) — 못 읽어 지도에 안 그어지고 줄에 날것으로 보였다
    const rest = reg.slice(s.length).replace(/^[시군](?=[동서남북중]{1,2}부$)/, "");
    if (rest === "" || rest === "시" || rest === "군") return [s, ""];
    if (/^[동서남북중]{1,2}부$/.test(rest)) return [s, rest.replace(/부$/, "")];
  }
  return [null, ""];
}
/* 세부구역 — 군마다 나뉜 특보구역(서버 domain/regions.py SUBZONES 와 같다). 다 들면 그 군 전체로 적는다 */
const SUBZ = { 합천: ["서북", "중", "남"], 산청: ["북", "서남", "동남"], 함양: ["중", "서북"], 거창: ["북", "남"], 하동: ["북", "남"] };
/* 세부구역의 읍면 — 기상청 특보구역 세분화(2026.6.1. 시행, 2026.5.12. 보도자료 붙임2). 지도에 그 구역만 두른다 */
const SUBZ_EMD = {
  합천: { 서북: ["가야면", "야로면", "묘산면", "봉산면", "대병면"], 중: ["합천읍", "용주면", "대양면", "율곡면", "쌍책면", "초계면", "적중면", "덕곡면", "청덕면"],
          남: ["쌍백면", "삼가면", "가회면"] },
  산청: { 북: ["산청읍", "차황면", "오부면", "생초면", "금서면"], 서남: ["삼장면", "시천면"], 동남: ["단성면", "신안면", "생비량면", "신등면"] },
  함양: { 서북: ["서상면", "서하면"], 중: ["마천면", "함양읍", "휴천면", "유림면", "수동면", "지곡면", "안의면", "백전면", "병곡면"] },
  거창: { 북: ["주상면", "웅양면", "고제면", "북상면", "위천면", "가북면"], 남: ["거창읍", "마리면", "남상면", "남하면", "신원면", "가조면"] },
  하동: { 북: ["화개면", "청암면", "악양면"], 남: ["하동읍", "적량면", "횡천면", "고전면", "금남면", "진교면", "양보면", "북천면", "옥종면", "금성면"] },
};
/* 한 시군의 특보 등급 — [{ lv, emd }]. emd 가 null 이면 시군 전체, 세부구역만 걸렸으면 그 읍면 이름들.
   세부마다 등급이 다르면(서남부 경보 · 북부 주의보) 등급마다 따로. 모르는 세부 이름(사례의 '산출')은 군 전체로 본다 */
function alertParts(sig, list) {
  const top = l => l.reduce((a, b) => (LVRANK[b.lv] > LVRANK[a.lv] ? b : a)).lv, subs = SUBZ[sig];
  if (!subs) return [{ lv: top(list), emd: null }];
  const by = {};
  for (const s of subs) {
    const hit = list.filter(it => it.sub === s || !subs.includes(it.sub));
    if (hit.length) (by[top(hit)] ||= []).push(s);
  }
  const lvs = Object.keys(by);
  return lvs.length === 1 && by[lvs[0]].length === subs.length ? [{ lv: lvs[0], emd: null }]
    : lvs.map(lv => ({ lv, emd: by[lv].flatMap(s => SUBZ_EMD[sig][s]) }));
}
/* 등급마다 합친 모양 { watch, warn, severe } — 시군 경계로. 세부구역만 걸린 군이 있으면 읍면 경계로 합친다(처음 한 번 받는다 — 그동안은 군 전체로 두른다) */
const ALZ = {};
function alertZones(bySig = ALERTS.bySig, slot = "all") {      // slot — 강풍 화면은 강풍 · 태풍만 추려 따로(06h)
  const part = Object.entries(bySig).map(([s, l]) => [s, alertParts(s, l)]);
  const sub = part.some(([, ps]) => ps.some(p => p.emd));
  if (sub && !ETOPO) ensureEmd().then(() => { if (ETOPO) drawAlerts(); });
  const fine = sub && !!ETOPO, key = JSON.stringify(part) + fine;
  if (ALZ[slot]?.key === key) return ALZ[slot].z;
  const T = fine ? ETOPO : TOPO, all = (fine ? T.objects.emd : T.objects.sigun).geometries, z = {};
  for (const lv of ["watch", "warn", "severe"]) {
    const on = {};                                             // 시군 → 읍면 이름들(null = 전체)
    for (const [s, ps] of part) for (const p of ps) if (p.lv === lv) on[s] = p.emd;
    const gs = all.filter(({ properties: p }) => p.kind !== "nb" && p.sigun in on && (!fine || !on[p.sigun] || on[p.sigun].includes(p.name)));
    if (gs.length) z[lv] = topojson.merge(T, gs);
  }
  ALZ[slot] = { key, z };
  return z;
}
const ringSize = r => Math.abs(ringArea(r)) / 2;                // 넓이(칸²) — ringArea 는 01b(감는 방향 부호, 두 배)
/* 경계 고리(칸 좌표) → 화면 4px 마다 다시 찍은 점 — 다섯 점 평균을 세 번 낸다(톱니가 펴져 굵은 선이 뭉치지 않는다) */
function ringPts(ring) {
  const G = GEN, r = ring.map(([x, y]) => [G.ox + (x - V.X0) * G.s, G.oy + (V.Y1 - y) * G.s]);
  let q = [], at = 0;
  for (let i = 0; i < r.length - 1; i++) {
    const [ax, ay] = r[i], [bx, by] = r[i + 1], L = Math.hypot(bx - ax, by - ay);
    if (!L) continue;
    for (; at <= L; at += 4) q.push([ax + (bx - ax) * at / L, ay + (by - ay) * at / L]);
    at -= L;
  }
  const n = q.length;
  if (n > 8) for (let k = 0; k < 3; k++) q = q.map((_, i) => {
    let x = 0, y = 0;
    for (let j = -2; j <= 2; j++) { const c = q[(i + j + n) % n]; x += c[0]; y += c[1]; }
    return [x / 5, y / 5];
  });
  return q;
}
const ptsPath = q => "M" + q.map(c => c[0].toFixed(1) + "," + c[1].toFixed(1)).join("L");
/* 둘레 선 길 — 확대하면(1.8배부터) 진짜 경계가 또렷이 보이므로 그대로 긋는다.
   ⚠️ 작은 섬까지 두르면 통영 · 거제 바다가 점선으로 어지럽다 — 15㎢(60칸) 넘는 땅만, 확대한 만큼 작은 것도 */
function zonePath(geom) {
  const G = GEN, z = G.s / V.u;
  const min = 60 / (z * z), big = geom.coordinates.filter(p => ringSize(p[0]) >= min).map(p => p.filter((r, i) => !i || ringSize(r) >= min));
  const polys = big.length ? big : geom.coordinates;
  if (z > 1.8) return PATH({ type: "MultiPolygon", coordinates: polys });
  return polys.flat().map(ring => ptsPath(ringPts(ring)) + "Z").join("");
}
/* 그 시군의 특보 — 이름마다 하나(세부구역은 모은다), 센 것부터 [{ name, lv, subs, whole }]. whole = 군 전체(세부가 다 들어도) */
function sigAlerts(sig) {
  const by = new Map(), z = SUBZ[sig];
  for (const it of (OV.has("alerts") && ALERTS?.bySig?.[sig]) || []) {
    if (!by.has(it.name)) by.set(it.name, { name: it.name, lv: it.lv, subs: new Set() });
    by.get(it.name).subs.add(it.sub || "");
  }
  return [...by.values()].map(a => ({ ...a, whole: !z || [...a.subs].some(x => !z.includes(x)) || z.every(x => a.subs.has(x)) }))
    .sort((a, b) => LVRANK[b.lv] - LVRANK[a.lv]);
}
/* 구역이 갈린 군 — 세부구역마다 걸린 특보가 다르거나 일부에만 걸렸다. 특보 묶음이 같은 구역끼리 모아 [{ al, subs }](특보 없는 구역은 뺀다). 군 전체가 같으면 null.
   ⚠️ 예전에는 이름 옆에 그 군의 특보를 다 달아 합천 서북부만 한파주의보인데 합천 전체가 그런 것처럼 읽혔다(01-01) */
function subGroups(sig, al = sigAlerts(sig)) {
  const z = SUBZ[sig];
  if (!z || !al.length || al.every(a => a.whole)) return null;
  const by = new Map();
  for (const s of z) {
    const hit = al.filter(a => a.whole || a.subs.has(s)), list = hit.filter((a, i) => hit.findIndex(b => WX.kind(b.name) === WX.kind(a.name)) === i);   // 같은 종류는 센 것 하나만(al 은 센 것부터)
    if (!list.length) continue;
    const k = list.map(a => a.name).sort().join("|");
    if (!by.has(k)) by.set(k, { k, al: list, subs: [] });
    by.get(k).subs.push(s);
  }
  return [...by.values()];
}
/* 묶음마다 땅 조각(화면 점)과 그 안에서 그림을 놓을 만한 자리들 — 가장자리에서 먼 정도(v)를 미리 재 둔다. w · h = 그림 줄 + 구역 글자의 크기 */
const inPoly = (q, x, y) => { let c = false; for (let i = 0, j = q.length - 1; i < q.length; j = i++) { const [a, b] = q[i], [p, r] = q[j]; if ((b > y) !== (r > y) && x < (p - a) * (y - b) / (r - b) + a) c = !c; } return c; };
const midIn = q => {                                            // 조각 안의 한 점 — 가운데 높이에서 가장 넓은 토막의 가운데
  const ys = q.map(p => p[1]), y = (Math.min(...ys) + Math.max(...ys)) / 2 + 0.01, xs = [];
  for (let i = 0, j = q.length - 1; i < q.length; j = i++) { const [a, b] = q[i], [p, r] = q[j]; if ((b > y) !== (r > y)) xs.push((p - a) * (y - b) / (r - b) + a); }
  xs.sort((a, b) => a - b);
  let best = [xs[0], y, -1];
  for (let i = 0; i + 1 < xs.length; i += 2) if (xs[i + 1] - xs[i] > best[2]) best = [(xs[i] + xs[i + 1]) / 2, y, xs[i + 1] - xs[i]];
  return best;
};
const SPLIT = new Map();
function subPolys(sig, g, size) {
  const key = [GEN.s, GEN.ox, GEN.oy, FSN].join(), id = sig + g.k + g.subs;
  if (SPLIT.get(id)?.key === key) return SPLIT.get(id).polys;
  const big = 60 / (GEN.s / V.u) ** 2, emd = subs => { const nm = subs.flatMap(s => SUBZ_EMD[sig][s]); return topojson.merge(ETOPO, ETOPO.objects.emd.geometries.filter(e => e.properties.sigun === sig && nm.includes(e.properties.name))).coordinates.map(p => p[0]); };
  const at = g.subs.map(s => [s, midIn(ringPts(emd([s]).reduce((a, b) => (ringSize(b) > ringSize(a) ? b : a))))]);
  const polys = emd(g.subs).filter(r => ringSize(r) > big).map(r => {
    const q = ringPts(r), xs = q.map(p => p[0]), ys = q.map(p => p[1]), x0 = Math.min(...xs), x1 = Math.max(...xs), y0 = Math.min(...ys), y1 = Math.max(...ys);
    const subs = at.filter(([, p]) => inPoly(q, p[0], p[1])).map(a => a[0]), { w, h } = size(g.al.length), f = FSN, step = Math.max(f * 0.2, (x1 - x0) / 60, (y1 - y0) / 60), spots = [];
    for (let y = y0 + step / 2; y < y1; y += step) for (let x = x0 + step / 2; x < x1; x += step) {
      if (!inPoly(q, x, y)) continue;
      let v = 1e9;
      for (let i = 0; i < q.length; i += 2) v = Math.min(v, Math.hypot(q[i][0] - x, q[i][1] - y));
      const out = [[-1, -1], [1, -1], [-1, 1], [1, 1]].filter(([a, b]) => !inPoly(q, x + a * w / 2, y + b * h / 2)).length;
      spots.push({ x, y, v: v - out * f * 0.35 });
    }
    return { subs, w, h, spots };
  });
  SPLIT.set(id, { key, polys });
  return polys;
}
/* 갈린 군 안의 구역 경계 — 두 구역의 등급이 같아 둘레 선이 하나로 합쳐진 곳에만 가는 점선을 긋는다(등급이 다르거나 한쪽이 비었으면 둘레 선이 이미 가른다) */
let SPLN = null;
function splitLines() {
  if (!ETOPO) return "";
  const of = {};
  for (const sig of Object.keys(SUBZ)) (subGroups(sig) || []).forEach((g, i) => g.subs.forEach(s => SUBZ_EMD[sig][s].forEach(e => { of[sig + e] = [i, g.al[0].lv]; })));
  const key = [GEN.s, GEN.ox, GEN.oy].join() + JSON.stringify(of);
  if (SPLN?.key === key) return SPLN.d;
  const id = p => of[p.sigun + p.name], w = Math.max(1.7, 2 * V.u / 3.74);
  const d = [...new Set(Object.values(of).map(o => o[1]))].map(l => {
    const m = topojson.mesh(ETOPO, ETOPO.objects.emd, (a, b) => { const p = id(a.properties), q = id(b.properties); return a !== b && a.properties.sigun === b.properties.sigun && !!p && !!q && p[0] !== q[0] && p[1] === l && q[1] === l; });
    const path = m.coordinates.map(c => ptsPath(c.map(([x, y]) => [GEN.ox + (x - V.X0) * GEN.s, GEN.oy + (V.Y1 - y) * GEN.s]))).join("");
    return !path ? "" : `<g class="wsp ${l}"><path class="k" d="${path}" stroke-width="${(w * 2.4).toFixed(1)}"/><path class="l" d="${path}" stroke-width="${w.toFixed(1)}" stroke-dasharray="${w.toFixed(1)} ${(w * 2.6).toFixed(1)}"/></g>`;
  }).join("");
  SPLN = { key, d };
  return d;
}
/* [[시군, 세부('' = 전체)], …] → '창원 · 진주 · 하동<sup>북부</sup>'. 관제순(창원 · 진주 · 통영 … 합천), 같은 시군은 한 번,
   세부는 윗첨자(둘이면 '북·서남부' — '부'는 끝에 한 번, 그 군의 세부가 다 들면 생략하고 시군만). 경남 열여덟이 다 들면 '경남 전역', 네 곳까지 빠지면 '경남 전역(거제 · 통영 제외)' */
function regsHtml(items) {
  const by = {};
  for (const [s, sub] of items) if (s) (by[s] ||= new Set()).add(sub || "");
  const all = ORDER_GN(), sigs = all.filter(s => by[s]);
  const whole = s => by[s].has("") || (!!SUBZ[s] && SUBZ[s].every(x => by[s].has(x)));
  if (sigs.length >= all.length - 4 && sigs.every(whole)) {
    const no = all.filter(s => !by[s]);
    return `<span class="rg">경남 전역</span>${no.length ? ` <small>(${no.join(" · ")} 제외)</small>` : ""}`;
  }
  return sigs.map(s => {
    const subs = whole(s) ? [] : [...new Set([...(SUBZ[s] || []), ...by[s]])].filter(x => x && by[s].has(x));
    return `<span class="rg">${s}${subs.length ? `<sup>${subs.join("·")}부</sup>` : ""}</span>`;
  }).join(" · ");
}
/* 특보 한 줄(발효 예정 · 예비)의 자리 — 육상은 [시군, 세부], 바다는 줄인 이름 */
function placeOf(p, acc) {
  const [s, sub] = regSig(p.reg || "");
  if (s || (p.sigun && !p.sea)) acc.land.push([s || p.sigun, s ? sub : ""]);
  else acc.sea.push(seaShort(p.reg || ""));
}
function parseAlerts(j) {
  const data = j?.data || { groups: [], pending: [] };
  const bySig = {}, land = [], sea = [];
  for (const g of data.groups || []) {
    // 바다 — 서버가 경남 바다만 준다. 혹시 육상으로 와도 구역 이름이 바다면 바다로(시군에 긋지 않는다)
    if (g.sea || (g.regions || []).every(r => /바다|해상/.test(r))) { sea.push({ ...g, sea: true }); continue; }
    const where = [], regs = [];
    for (const reg of g.regions || []) {
      const [s, sub] = regSig(reg);
      if (!s) continue;
      (bySig[s] ||= []).push({ name: g.name, lv: g.lv, sub });
      where.push(sub ? `${s}(${sub})` : s);
      regs.push([s, sub]);
    }
    land.push({ ...g, where: [...new Set(where)], regs });
  }
  return { base: j?.base_time, bySig, land, sea, pending: data.pending || [] };
}
function testAlerts() {
  const t = new Date(), hhmm = `${String(t.getHours()).padStart(2, "0")}:00`;
  return { base_time: `${t.toISOString().slice(0, 10)} ${hhmm}`, data: {
    groups: [
      { lv: "severe", name: "폭염중대경보", sea: false, tmfc: hhmm, regions: ["밀양"] },
      { lv: "warn", name: "호우경보", sea: false, tmfc: hhmm, regions: ["창원", "김해"] },
      { lv: "watch", name: "호우주의보", sea: false, tmfc: hhmm, regions: ["진주", "산청서남부", "함안"] },
      { lv: "watch", name: "강풍주의보", sea: false, tmfc: hhmm, regions: ["통영", "거제", "창원"] },
      { lv: "watch", name: "풍랑주의보", sea: true, tmfc: hhmm, regions: ["남해동부동쪽안쪽먼바다", "거제시동부앞바다"] },
    ],
    pending: [{ kind: "pre", name: "호우", reg: "하동", sigun: "하동", when: "25일 새벽(03~06시)" },
              { kind: "pre", name: "호우", reg: "남해", sigun: "남해", when: "25일 새벽(03~06시)" },
              { kind: "pre", name: "태풍", reg: "남해동부바깥먼바다", sigun: null, sea: true, when: "26일 오전(06~12시)" },
              { kind: "pre", name: "태풍", reg: "거제시동부앞바다", sigun: null, sea: true, when: "26일 오전(06~12시)" },
              { kind: "pre", name: "태풍", reg: "거제시", sigun: "거제", when: "26일 오후(12~18시)" },
              { kind: "pre", name: "태풍", reg: "통영시", sigun: "통영", when: "26일 오후(12~18시)" }] } };
}
/* 새 특보 알림 — 게임 미니맵 핑처럼 그 시군(세부구역이 있는 군은 그 구역만) 둘레가 크게 떠서 좁혀 들어오고(주의보 노랑 · 경보 노랑→빨강) 땅이 깜박인다.
   열쇠 = 시군|세부|특보 이름|단계 — ⚠️ 예전에는 시군까지만 봐서, 산청 북 · 서남부에 강풍주의보가 있으면 동남부에 새로 나도 깜박이지 않았다(01-01). 처음 열 때 이미 있던 특보는 두르지 않고, 새로 들거나 주의보가 경보로 오르면 두른다.
   ?ping=1 이면 처음 연 때의 특보도 두른다(?test=1 과 함께 보기 · 시연).
   설정 › 화면 › 특보 알림 — 핑(네 번 · 한 번 · 끔) · 소리(끔 · 작게 · 보통 · 크게). 이 화면(브라우저)마다 기억(벽면 화면만 소리를 켜게) */
let ALERT_SEEN = null;
const PING = new Map();                                        // 시군|세부 → { sig, sub, lv, until, demo }
let PING_ANIM = "4", PING_SND = 0, PING_SAY = false;           // 소리 0 끔 · 1 작게 · 2 보통 · 3 크게 / SAY 신호음 뒤에 말로도
try { PING_ANIM = localStorage.getItem("gn-ping-anim") || "4"; PING_SND = Math.max(0, Math.min(3, +localStorage.getItem("gn-ping-snd") || 0)); PING_SAY = localStorage.getItem("gn-ping-say") === "1"; } catch {}
const pingMs = () => PING_ANIM === "1" ? 2800 : 10600;         // 한 바퀴 2.6초 × 1 · 4
function setPing(anim, snd, say) {
  if (anim != null) PING_ANIM = anim;
  if (say != null) { PING_SAY = !!say; if (say && !PING_SND) snd = 2; }        // 말로 듣겠다면 소리도 켠다
  if (snd != null) {
    if (snd && !PING_SND && !ALPOP && !OV.has("alerts")) ALERT_ALL = null;          // 소리도 레이어도 끈 동안은 안 봤다 — 옛것과 견주지 않고 지금부터
    PING_SND = snd;
  }
  try { localStorage.setItem("gn-ping-anim", PING_ANIM); localStorage.setItem("gn-ping-snd", PING_SND); localStorage.setItem("gn-ping-say", PING_SAY ? "1" : "0"); } catch {}
  beepIcon();
}
function alertPing(a) {
  const keys = new Set();
  for (const [sig, list] of Object.entries(a.bySig)) for (const it of list)
    for (const sub of !SUBZ[sig] ? [""] : SUBZ[sig].includes(it.sub) ? [it.sub] : SUBZ[sig]) keys.add(`${sig}|${sub}|${it.name}|${it.lv}`);
  if (ALERT_SEEN || Q.get("ping") === "1") {
    const now = performance.now(), ms = pingMs();
    let any = false;
    for (const k of keys) {
      if (ALERT_SEEN?.has(k) || PING_ANIM === "off") continue;
      const [sig, sub, name, lv] = k.split("|"), id = `${sig}|${sub}`, old = PING.get(id);
      any = true;
      MARK_NEW.add(`${sig}|${name}|${lv}`);                                         // 이름 옆 그림도 한 번 튀어나온다(drawMarks)
      if (!old || old.until < now || LVRANK[lv] > LVRANK[old.lv]) PING.set(id, { sig, sub, lv, until: now + ms });
    }
    if (any) setTimeout(drawPing, ms + 50);
  }
  ALERT_SEEN = keys;
}
function drawPing() {
  const g = $("wping");
  if (!g) return;
  g.classList.toggle("once", PING_ANIM === "1");
  const now = performance.now(), out = [], by = new Map();        // 같은 군 · 같은 단계의 세부구역은 한 덩이로
  for (const [id, p] of PING) {
    if (p.until <= now) { PING.delete(id); continue; }
    if (!(p.demo || OV.has("alerts")) || !PATH) continue;
    const k = p.sig + p.lv;
    if (!by.has(k)) by.set(k, { ...p, subs: [] });
    if (p.sub) by.get(k).subs.push(p.sub);
  }
  if (!ETOPO && [...by.values()].some(p => p.subs.length)) ensureEmd().then(() => { if (ETOPO) drawPing(); });
  for (const p of by.values()) {
    const geo = zoneGeom(p.sig, p.subs), d = geo && PATH(geo);
    if (!d) continue;
    out.push(`<g class="wp ${p.lv === "watch" ? "watch" : p.lv === "severe" ? "severe" : "warn"}"><path class="f" d="${d}"/>`
      + `<path class="r" d="${d}"/></g>`);
  }
  g.innerHTML = out.join("");
}
/* 특보 소리 — 지난번 읽은 것과 구역|이름|단계를 견준다. 새로 나거나 오르면 '삐비빅'(경보가 나면 두 번), 풀리거나 내리면 낮게 내려가는 '띠로링'(사용자 27-01-01 '해제돼도, 약간 다른 소리로').
   둘이 한꺼번에 오면 삐비빅 → 띠로링. 말로 듣기(PING_SAY)를 켰으면 그 뒤에 '강풍주의보 발효. 합천 남부, 산청 북부.'
   시군 · 바다 · 발효 예정. 예비특보는 뺀다(사용자 12-26 '예비는 끄고'). 핑보다 넓다 — 핑은 새로 들거나 오른 시군만.
   실제 한 달 기록(11-26 ~ 12-26)으로 재니 여든다섯 번 — 하루 세 번쯤, 들락날락 없음.
   ⚠️ 못 읽은 것 · 아직 받은 적 없는 것(base 없음)은 '다 풀림'이 아니다 — 견주지 않고 넘어간다.
   지난번 것은 이 창(sessionStorage)에 적어 둔다 — 화면이 새로 뜨는 사이에 바뀐 것도 울린다 */
let ALERT_ALL = null;
try { ALERT_ALL = JSON.parse(sessionStorage.getItem("gn-alert-all")); } catch {}
function alertSound(a) {
  if (test || !a?.base) return;
  const now = [...a.land, ...a.sea].flatMap(g => (g.regions || []).map(r => `${r}|${g.name}|${g.lv}`)).concat(a.pending.filter(p => p.kind !== "pre").map(p => `${p.reg}|${p.name}|${p.kind}`)).sort();
  const was = ALERT_ALL;
  ALERT_ALL = now;
  try { sessionStorage.setItem("gn-alert-all", JSON.stringify(now)); } catch {}
  if (!Array.isArray(was)) return;
  const { up, down } = alertDiff(was, now);
  if (!up.length && !down.length) return;
  alertPop(up, down, a);                                       // 가운데 팝업(05b)
  if (PING_SND) alertBeep(up.length ? (up.some(x => x.n.includes("경보")) ? 2 : 1) : 0, down.length, now.join(), alertWords(up, down));
}
/* 두 때의 '구역|이름|단계'에서 { up: 새로 남 · 오름 · 발효 예정, down: 풀림 · 내림 · 예정 취소 } — 저마다 { r 구역, n 이름, how }.
   같은 구역 같은 종류는 가장 센 것 하나로 견준다 — 호우주의보가 경보로 오른 것은 '주의보 해제'가 아니다. 예정이던 것이 발효되면 발효만 */
function alertDiff(was, now) {
  const kind = n => n.replace(/(중대경보|경보|주의보)$/, "");
  const on = list => {
    const m = new Map();
    for (const k of list) {
      const [r, n, lv] = k.split("|"), v = LVRANK[lv], id = `${r}|${kind(n)}`;
      if (v && !(m.get(id)?.v >= v)) m.set(id, { r, n, v });
    }
    return m;
  };
  const a = on(was), b = on(now), up = [], down = [];
  for (const [id, x] of b) { const o = a.get(id); if (!o) up.push({ ...x, how: "발효" }); else if (x.v > o.v) up.push({ ...x, how: "격상" }); else if (x.v < o.v) down.push({ ...x, how: "로 낮춤" }); }
  for (const [id, o] of a) if (!b.has(id)) down.push({ ...o, how: "해제" });
  const later = l => l.filter(k => !LVRANK[k.split("|")[2]]), rose = new Set(up.map(x => kind(x.n)));
  for (const k of later(now)) if (!was.includes(k)) { const [r, n] = k.split("|"); up.push({ r, n, how: "발효 예정" }); }
  for (const k of later(was)) if (!now.includes(k)) { const [r, n] = k.split("|"); if (!rose.has(kind(n))) down.push({ r, n, how: "발효 예정 취소" }); }
  return { up, down };
}
/* 이름 · 어떻게가 같은 것끼리 모은다(팝업 05b · 읽어 줄 말) — [{ n, how, up, lv, sigs: [[시군, [세부…]]] 관제순(세부가 비면 전체), seas, all: 경남 전역 }] */
function alertGroups(up, down) {
  const by = new Map(), order = ORDER_GN();
  for (const [l, isUp] of [[up, true], [down, false]]) for (const x of l) {
    const k = x.n + x.how;
    if (!by.has(k)) by.set(k, { n: x.n, how: x.how, up: isUp, lv: /중대경보$/.test(x.n) ? "severe" : /경보$/.test(x.n) ? "warn" : "watch", regs: new Set() });
    by.get(k).regs.add(x.r);
  }
  return [...by.values()].map(({ regs, ...g }) => {
    const land = {}, seas = [];
    for (const r of regs) { const [s, sub] = regSig(r); if (s) (land[s] ||= []).push(sub); else seas.push(seaShort(r).replace(/\u00a0/g, " ")); }
    const sigs = order.filter(s => land[s]).map(s => [s, land[s].some(x => !SUBZ[s]?.includes(x)) || SUBZ[s].every(x => land[s].includes(x)) ? [] : SUBZ[s].filter(x => land[s].includes(x))]);
    return { ...g, sigs, seas, all: sigs.length === order.length && sigs.every(s => !s[1].length) };
  });
}
/* 읽어 줄 말 — 곳이 많으면 앞의 다섯만 */
function alertWords(up, down) {
  const some = (l, unit) => l.length > 6 ? `${l.slice(0, 5).join(", ")} 등 ${l.length}${unit}` : l.join(", ");
  return alertGroups(up, down).map(g => `${g.n}${g.how.startsWith("로 ") ? "" : " "}${g.how}. `
    + `${[g.all ? "경남 전역" : some(g.sigs.map(([s, subs]) => subs.length ? `${s} ${subs.join(", ")}부` : s), "개 시군"), some(g.seas, "개 바다")].filter(Boolean).join(", ")}.`).join(" ");
}
/* 지도에 지금 특보를 안 그릴 때(레이어 끔 · 재현 사례)도 소리나 팝업을 켰으면 바뀌는지는 본다 */
async function alertListen() {
  if (!(PING_SND || ALPOP) || test) return;
  try { alertSound(parseAlerts(await getJson("/api/alerts"))); } catch {}
}
/* 소리 장치 — 울릴 때만 깨우고 곧 재운다(켜 두면 PC 가 '소리 나는 중'으로 알고 절전에 못 든다).
   ⚠️ 인터넷 브라우저는 화면을 한 번도 누르지 않은 탭의 소리를 막는다 — 막혔으면 특보 줄의 스피커가 노래지고, 아무 데나 누르면 풀린다.
   회사 PC 앱의 대시보드 창(WebView2)은 누르지 않아도 난다.
   3초까지 기다린다 — HDMI · USB 스피커나 화면이 막 뜨는 중인 느린 PC 는 깨는 데 한참 걸린다(막힌 것과 가르려고) */
let BEEP_AC = null, BEEP_OK = null, BEEP_T = null;             // BEEP_OK — null 아직 모름 · false 막힘
async function beepOn() {
  try { BEEP_AC ||= new (window.AudioContext || window.webkitAudioContext)(); } catch { return null; }
  const ac = BEEP_AC;
  clearTimeout(BEEP_T);
  if (ac.state !== "running") await Promise.race([ac.resume().catch(() => {}), new Promise(r => setTimeout(r, 3000))]);
  BEEP_OK = ac.state === "running";
  beepIcon();
  clearTimeout(BEEP_T);
  BEEP_T = setTimeout(() => { if (ac.state === "running") ac.suspend(); }, 3000);
  return BEEP_OK ? ac : null;
}
for (const ev of ["pointerdown", "pointerup", "keydown"]) document.addEventListener(ev, () => { if (PING_SND && !BEEP_OK) beepOn(); }, { passive: true, capture: true });
/* '삐비빅' — 무전 신호음처럼 짧은 세 토막(0.27초). 파일 없이 만든다: 세모파에 네모파를 조금 섞고 위쪽을 깎아 귀를 찌르지 않게 */
const BEEP_VOL = [0, 0.05, 0.12, 0.28], BEEP = [[1976, 0, 0.07], [1976, 0.104, 0.04], [1976, 0.178, 0.056]];      // [높이 Hz, 시작, 길이 초]
function beepTone(ac, to, t0) {
  for (const [f, at, len] of BEEP) {
    const t = t0 + at, g = ac.createGain();
    g.gain.setValueAtTime(0, t); g.gain.linearRampToValueAtTime(1, t + 0.004);
    g.gain.setValueAtTime(1, t + len - 0.01); g.gain.linearRampToValueAtTime(0, t + len);
    g.connect(to);
    for (const [type, v] of [["triangle", 0.8], ["square", 0.2]]) {
      const o = ac.createOscillator(), m = ac.createGain();
      o.type = type; o.frequency.value = f; m.gain.value = v;
      o.connect(m).connect(g); o.start(t); o.stop(t + len + 0.01);
    }
  }
}
/* '띠로링' — 풀림. 삐비빅보다 낮고 둥근 소리 셋이 내려가며 이어져 사라진다(급한 일이 아니라는 느낌) */
const BEEP_END = [[1175, 0, 0.22], [988, 0.13, 0.24], [784, 0.26, 0.42]];
function offTone(ac, to, t0) {
  for (const [f, at, len] of BEEP_END) {
    const t = t0 + at, g = ac.createGain();
    g.gain.setValueAtTime(0, t); g.gain.linearRampToValueAtTime(1.15, t + 0.012); g.gain.exponentialRampToValueAtTime(0.01, t + len);
    g.connect(to);
    for (const [type, k, v] of [["sine", 1, 0.85], ["sine", 2, 0.14], ["triangle", 1, 0.2]]) {
      const o = ac.createOscillator(), m = ac.createGain();
      o.type = type; o.frequency.value = f * k; m.gain.value = v;
      o.connect(m).connect(g); o.start(t); o.stop(t + len + 0.01);
    }
  }
}
/* 말로 — 이 PC 에 깔린 한국어 음성(윈도 Heami)이 먼저다. 인터넷 음성은 행망에서 조용히 실패하므로 그것밖에 없을 때만. 음성이 아예 없으면 신호음만(null).
   브라우저는 음성 목록을 늦게 준다 — 한 번 물어 두면 그다음부터 온다 */
const sayVoice = () => {
  let l = [];
  try { l = speechSynthesis.getVoices().filter(v => /^ko/i.test(v.lang)); } catch {}
  return l.find(v => v.localService) || l[0] || null;
};
try { speechSynthesis.getVoices(); speechSynthesis.addEventListener("voiceschanged", () => { const n = document.getElementById("pf-voice"); if (n) n.textContent = sayNote(); }); } catch {}
const sayNote = () => { const v = sayVoice(); return v ? `음성: ${v.name}${v.localService ? "" : " — 인터넷이 있어야 난다"}` : "이 PC 에 한국어 음성이 없다 — 신호음만 난다"; };
function alertSay(text) {
  const v = sayVoice();
  if (!v || !text) return false;
  const u = new SpeechSynthesisUtterance(text);
  u.voice = v; u.lang = "ko-KR"; u.volume = [0, 0.4, 0.75, 1][PING_SND || 2]; u.rate = 1.05;
  speechSynthesis.cancel(); speechSynthesis.speak(u);
  return true;
}
/* up = 삐비빅 몇 번(0 = 없이) · down = 띠로링도. key 를 주면(특보가 정말 바뀐 때) 같은 PC 의 다른 지도 창이 방금 울린 것은 건너뛴다. 안 주면 미리 듣기 — 바로.
   say = 말로 듣기를 켰을 때 신호음 뒤에 읽을 말 */
async function alertBeep(up = 1, down = 0, key = null, say = "") {
  const ac = await beepOn();
  if (!ac) return false;
  if (key != null) try {
    const [at, k] = JSON.parse(localStorage.getItem("gn-beep") || "[]");
    if (k === key && Date.now() - at < 180000) return false;
    localStorage.setItem("gn-beep", JSON.stringify([Date.now(), key]));
  } catch {}
  const lp = ac.createBiquadFilter(), out = ac.createGain(), t = ac.currentTime + (key != null ? 0.4 : 0.04);   // 잠든 스피커가 깨느라 앞을 삼키지 않게 조금 늦게
  lp.type = "lowpass"; lp.frequency.value = 4200; out.gain.value = BEEP_VOL[PING_SND || 2];
  lp.connect(out).connect(ac.destination);
  let at = 0;
  for (let i = 0; i < up; i++, at += 0.55) beepTone(ac, lp, t + at);
  if (down) { if (up) at += 0.15; offTone(ac, lp, t + at); at += 0.75; }
  clearTimeout(alertBeep.say);
  if (PING_SAY && say) alertBeep.say = setTimeout(alertSay, (t - ac.currentTime + at) * 1000, say);
  return true;
}
/* 특보 줄 제목 옆 스피커 — 누르면 켜고 끈다(켤 때 한 번 들려준다). 크기는 설정 › 특보 알림 */
const beepSvg = () => `<svg viewBox="0 0 24 24" aria-hidden="true"><path class="s" d="M4 9.5v5h3.6L12.5 19V5L7.6 9.5z"/>${PING_SND ? `<path d="M15.8 9a4.2 4.2 0 0 1 0 6"/>${PING_SND > 1 ? '<path d="M18.4 6.4a8 8 0 0 1 0 11.2"/>' : ""}` : '<path d="M16 9.6l4.8 4.8M20.8 9.6 16 14.4"/>'}</svg>`;
function beepIcon() {
  const b = $("al-snd");
  if (!b) return;
  const lock = PING_SND > 0 && BEEP_OK === false;
  b.className = "als" + (PING_SND ? " on" : "") + (lock ? " lock" : "");
  b.setAttribute("aria-pressed", String(PING_SND > 0));
  b.title = lock ? "브라우저가 소리를 막고 있다 — 화면을 아무 데나 한 번 누르면 풀린다" : `특보가 나면 '삐비빅', 풀리면 '띠로링'${PING_SAY ? " + 음성" : ""} — ${PING_SND ? "켜짐(누르면 끔)" : "꺼짐(누르면 켬)"}. 크기 · 음성은 설정 › 특보 알림`;
  b.innerHTML = beepSvg();
}
const wxIconAt = (mx, my) => ALERTBOX.some(b => mx >= b.x0 && mx <= b.x1 && my >= b.y0 && my <= b.y1);
/* 그림 움직임 켜고 끄기 — 특보 줄 제목 옆 단추 · 그림 오른쪽 클릭 · 설정(WX.moving 이 기억) */
function setWxMove(on) {
  WX.moving(on);
  moveIcon();
  toast(on ? "특보 그림이 다시 움직인다" : "특보 그림을 멈췄다 — 새 특보가 뜰 때만 한 번 튀어나온다", 3000);
}
function moveIcon() {
  const b = $("al-mov"), on = WX.moving();
  if (!b) return;
  b.title = on ? "특보 그림 멈추기 — 그림이 5초마다 움직이지 않게(이 화면에만)" : "특보 그림 다시 움직이기";
  b.setAttribute("aria-label", on ? "특보 그림 멈추기" : "특보 그림 다시 움직이기");
  b.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true"><path class="s" d="${on ? "M7 5.5h3v13H7zM14 5.5h3v13h-3z" : "M8 5.5l10.5 6.5L8 18.5z"}"/></svg>`;
}
const SAY_DEMO = "강풍주의보 발효. 합천 남부, 산청 북부.", SAY_OFF = "한파주의보 해제. 거창 북부, 함양 서북부.";
/* 미리 보기(설정 › 특보 알림) — 시군 셋에 주의보 · 경보 · 중대경보 핑을 지금 고른 대로(소리도). 설정창은 그동안 비켜 준다 */
function pingDemo() {
  if (PING_SND) alertBeep(1, 0, null, SAY_DEMO);
  const ms = PING_ANIM === "off" ? 0 : pingMs();
  const box = $("prefs");
  box?.classList.add("peek");
  clearTimeout(pingDemo.t);
  pingDemo.t = setTimeout(() => box?.classList.remove("peek"), Math.max(1200, ms));
  if (!ms) return;
  const have = new Set(FEAT.map(f => f.properties.sigun));
  const want = ["거창", "진주", "하동"].filter(s => have.has(s));
  const sigs = want.length === 3 ? want : ORDER_GN().filter(s => have.has(s)).slice(0, 3);
  const now = performance.now();
  sigs.forEach((s, i) => PING.set(s + "|", { sig: s, sub: "", lv: ["watch", "warn", "severe"][i], until: now + ms, demo: true }));
  $("wping") && ($("wping").innerHTML = "");               // 처음부터 다시 돌게
  requestAnimationFrame(drawPing);
  setTimeout(drawPing, ms + 50);
}
let ALERT_SEQ = 0;
async function loadAlerts() {
  if (!OV.has("alerts") || CASE) alertListen();
  if (!OV.has("alerts")) return;
  if (CASE) {                             // 사례: 그 시각의 산출 특보
    ALERTS = CASEM ? caseAlerts() : null;
    drawAlerts(); draw(); renderAlertLegend(); swAlertsNew();
    return;
  }
  const my = ++ALERT_SEQ;
  let j;
  try { j = test ? testAlerts() : await getJson("/api/alerts"); }
  catch (e) { j = { err: e.message }; }
  if (my !== ALERT_SEQ) return;
  ALERTS = j.err ? { err: j.err } : parseAlerts(j);
  if (!j.err) { alertPing(ALERTS); alertSound(ALERTS); }
  drawAlerts(); draw(); renderAlertLegend(); swAlertsNew();
}

/* 경위도 → 500m 칸(정방향). 바다 특보 글자 자리를 경위도로 두려고 쓴다 */
const LCCF = (() => {
  const D = Math.PI / 180, a = 6378137, f = 1 / 298.257222101, e = Math.sqrt(f * (2 - f));
  const m = p => Math.cos(p) / Math.sqrt(1 - e * e * Math.sin(p) ** 2);
  const t = p => Math.tan(Math.PI / 4 - p / 2) / ((1 - e * Math.sin(p)) / (1 + e * Math.sin(p))) ** (e / 2);
  const p1 = 30 * D, p2 = 60 * D, p0 = 38 * D;
  const n = (Math.log(m(p1)) - Math.log(m(p2))) / (Math.log(t(p1)) - Math.log(t(p2)));
  const AF = a * m(p1) / (n * t(p1) ** n), rho0 = AF * t(p0) ** n;
  return (lon, lat) => {
    const rho = AF * t(lat * D) ** n, th = n * (lon - 126) * D;
    return [rho * Math.sin(th) / 500 + 880, (rho0 - rho * Math.cos(th)) / 500 + 1540];
  };
})();

/* 둘레 선 — 등급마다 하나. 어두운 띠(k) 위에 색 선(l)이라 여러 색조 비(기상청 색) 위에서도 보이고, 안쪽으로 옅게 번진다(g1 · g2) */
function zoneSvg(zones, cid) {
  const z = V.u / 3.74, w0 = Math.max(2.6, 3.9 * z), dz = Math.max(0.7, z);
  return Object.entries(zones).map(([lv, geom]) => {
    const d = zonePath(geom), w = w0 * (lv === "watch" ? 0.9 : 1.15);
    const L = (cls, sw, x = "") => `<path class="${cls}" d="${d}" stroke-width="${(sw * 2).toFixed(1)}"${x}/>`;   // 안쪽 절반만 보인다
    return `<clipPath id="${cid}-${lv}"><path d="${d}"/></clipPath><g class="wl ${lv}" clip-path="url(#${cid}-${lv})">`
      + L("g1", w + 9) + L("g2", w + 4.5) + L("k", w + 1.5) + L("l", w, lv === "watch" ? ` stroke-dasharray="${(15 * dz).toFixed(1)} ${(8 * dz).toFixed(1)}"` : "")
      + (lv === "severe" ? L("k", w * 0.66) + L("l", w * 0.33) : "") + "</g>";
  }).join("");
}
function drawAlerts(marks = true) {
  const gl = $("walerts");
  drawPing();
  if (!gl || ZA) return;                                       // 날아가는 중이면 다 와서 다시 그린다(camSet → buildBase)
  gl.classList.toggle("old", alAt().old);                      // 묵은 특보는 반투명(특보 줄 · 이름 옆 그림도 같이)
  if (!OV.has("alerts") || !ALERTS || ALERTS.err || !V || !V.s) gl.innerHTML = "";
  else gl.innerHTML = zoneSvg(alertZones(), "wlc") + splitLines();
  drawHeat();                                  // 폭염 화면의 특보 둘레
  if (marks) drawMarks();
  if (typeof drawSnowMsg === "function" && SNOW) drawSnowMsg();   // '지금 볼 것'의 대설특보 줄
}

/* ── 시군 이름 옆 그림 — 특보(테두리 있음)와 지금 오는 눈(테두리 없음, 06f snowFall) ──
   특보는 오른쪽 → 왼쪽 → 아래 → 위, 눈 구름은 왼쪽부터 빈자리에 놓는다. 이름 · 기온 · 순위 원 · 산사태 그림 · 조위 상자 · 적설 딱지 · 지도 위 판을 비킨다.
   강수 값 글자(drawLabels · drawStations)는 놓인 그림(ALERTBOX)을 비켜 단다.
   경남 열여덟 시군이 모두 같은 특보면 시군마다 달지 않고 바깥 테두리에 하나만 꿴다(rimSpot. 시군을 골랐으면 그 시군에) */
let MARK_NEW = new Set(), MARK_T = 0;                          // 새로 든 특보 '시군|이름|등급'(alertPing) — 다음에 한 번 튀어나온다
const wxAt = (x, y, s) => ` x="${x.toFixed(1)}" y="${y.toFixed(1)}" width="${s.toFixed(1)}" height="${s.toFixed(1)}"`;
const boxHit = (a, b) => Math.max(0, Math.min(a.x1, b.x1) - Math.max(a.x0, b.x0)) * Math.max(0, Math.min(a.y1, b.y1) - Math.max(a.y0, b.y0));
/* 비켜야 할 자리 — 지도 좌표(판은 지도 덩어리의 CSS 이동 MT 를 거꾸로). veil = 뒤가 안 보이는 판 — 이름이 그 밑이면 그 시군 그림도 안 단다(이웃 시군 것으로 읽힌다) */
function markBoxes() {
  const B = NAMEBOX.concat(SNBOX, tempBoxes()), f = FSN, m = MT, gn = FEAT.filter(t => t.properties.kind !== "nb");
  const at = sig => { const p = gn.find(t => t.properties.sigun === sig)?.properties; return p && [V.toX(p.lx), V.toY(p.ly), sig.length * f * 0.52]; };
  if (!CAM) for (const s of RANK_S) { const p = at(s); if (p) B.push({ x0: p[0] - p[2] - f * 0.92 - 4, x1: p[0] - p[2], y0: p[1] - f * 0.46, y1: p[1] + f * 0.46 }); }
  if (OV.has("slide") && SAF && !SAF.fail) {
    for (const s in safSlideOf(SAF.fcst)) { const p = at(s); if (p) B.push({ x0: p[0] - p[2] - 6, x1: p[0] + p[2] + 6, y0: p[1] - f * 0.8, y1: p[1] + f * 0.8 }); }
    for (const s in safSlideOf(SAF.pred)) { const p = at(s); if (p) B.push({ x0: p[0] + p[2], x1: p[0] + p[2] + f + 9, y0: p[1] - f * 0.5, y1: p[1] + f * 0.5 }); }
  }
  if (OV.has("tide")) for (const s of TID?.rows || []) if (s.x != null) B.push(tdBox(s));
  const st = $("stage").getBoundingClientRect(), box = (l, t, r, b, veil) => B.push({ x0: (l - m.tx) / m.sc, x1: (r - m.tx) / m.sc, y0: (t - m.ty) / m.sc, y1: (b - m.ty) / m.sc, veil });
  for (const el of [...["legend", "play", "hud", "tools", "wtbl"].map($), ...$("layers").children]) {
    if (!el || el.hidden || !el.offsetWidth) continue;
    const r = el.getBoundingClientRect();
    box(r.left - st.left - 4, r.top - st.top - 4, r.right - st.left + 4, r.bottom - st.top + 4, !/^(legend|play|hud|tools|wtbl)$/.test(el.id));
  }
  if (SNL) box(SNL[0] - 4, SNL[1], SNL[2] + 4, SNL[3] + 4, true);        // 쌓인 눈 목록(06f)
  if (SW_OB && !CAM) box(SW_OB[0] - 4, SW_OB[1] - 4, SW_OB[2] + 4, SW_OB[3] + 4, !swTxt());   // 바다 위젯 — 내용 칸만(접힌 메뉴 자리는 비어 있다)
  if (tlOn) box(V.W - tlWidth(), 0, V.W, V.H, true);
  return B;
}
/* 경남 땅인가 — 지도 좌표(#over) */
let GNID = null;
function gnLand(x, y) {
  const g = META.grids.hr, c = Math.round(V.fromX(x)) - g.i0, r = Math.round(V.fromY(y)) - g.j0;
  GNID ||= new Set(GEO.sigun.filter(s => s.kind === "gn").map(s => s.id));
  return c >= 0 && r >= 0 && c < g.w && r < g.h && GNID.has(MSIG[r * g.w + c]);
}
/* ── 경남 전역 특보 — 바깥 테두리 북쪽에 꿴다(사용자 12-26: 글씨가 크다 · 테두리에 딸린 느낌으로) ──
   그림은 구슬처럼 선 위에, 글자는 그 옆에서 테두리를 따라 휘어 바깥쪽에 얹힌다(가파른 데서는 읽기 어려워 옆에 반듯이). 10초에 한 번 테두리를 따라 조금 미끄러진다(rimGo).
   RIM = { line: 그려진 테두리 그대로의 점(서쪽 끝 함양 → 동쪽 끝 양산, 4px 마다), text: 글자가 타는 길, at: 그 길의 누적 거리, bent: 그 점의 기울기 · 꺾임이 글자를 읽기 어렵게 하는 정도 } */
let RIM = null, RIM_U = 0.5, RIM_DIR = 1;                       // RIM_U = 미끄러질 수 있는 길에서 지금 자리(0 ~ 1)
function rimOf() {
  const f = FSN, key = [GEN.s, GEN.ox, GEN.oy, f].join();
  if (RIM?.key === key) return RIM;
  const all = topojson.merge(TOPO, TOPO.objects.sigun.geometries.filter(g => g.properties.kind !== "nb")).coordinates.map(p => p[0]);
  const q = ringPts(all.reduce((a, b) => (ringSize(b) > ringSize(a) ? b : a))), n = q.length;
  let w = 0, e = 0;                                             // 북서쪽 끝 · 북동쪽 끝
  q.forEach(([x, y], i) => { if (x + y < q[w][0] + q[w][1]) w = i; if (x - y > q[e][0] - q[e][1]) e = i; });
  const arc = (i, j) => { const o = [q[i]]; while (i !== j) o.push(q[i = (i + 1) % n]); return o; }, my = l => l.reduce((s, p) => s + p[1], 0) / l.length;
  const a = arc(w, e), b = arc(e, w).reverse(), line = my(a) < my(b) ? a : b, N = line.length, in1 = i => Math.min(N - 1, Math.max(0, i));
  const even = (v, r) => v.map((_, i) => { let s = 0; for (let j = -r; j <= r; j++) s += v[in1(i + j)]; return s / (2 * r + 1); });
  let x = line.map(p => p[0]), y = line.map(p => p[1]);
  for (let k = 0; k < 3; k++) { const r = Math.max(3, Math.round(f * 0.34)); x = even(x, r); y = even(y, r); }        // 굴곡을 편 선
  const out = x.map((_, i) => { const dx = x[in1(i + 2)] - x[in1(i - 2)], dy = y[in1(i + 2)] - y[in1(i - 2)], L = Math.hypot(dx, dy) || 1; return [dy / L, -dx / L]; });   // 바깥 쪽
  const up = line.map((p, i) => Math.max(0, (p[0] - x[i]) * out[i][0] + (p[1] - y[i]) * out[i][1]));                // 편 선보다 바깥으로 튀어나온 만큼
  const lift = even(even(up.map((_, i) => Math.max(...up.slice(Math.max(0, i - 4), i + 5))), 4), 4);
  const text = x.map((_, i) => [x[i] + out[i][0] * (lift[i] + f * 0.26), y[i] + out[i][1] * (lift[i] + f * 0.26)]), at = [0];
  for (let i = 1; i < N; i++) at.push(at[i - 1] + Math.hypot(text[i][0] - text[i - 1][0], text[i][1] - text[i - 1][1]));
  const deg = text.map((_, i) => { const p = text[in1(i - 2)], r = text[in1(i + 2)]; return Math.atan2(r[1] - p[1], r[0] - p[0]) * 180 / Math.PI; });
  const bent = deg.map((d, i) => Math.max(0, Math.abs(d) - 25) * 0.04 + Math.max(0, Math.abs(deg[in1(i + 2)] - deg[in1(i - 2)]) - 14) * 0.06);
  return RIM = { key, line, text, at, bent, was: {} };
}
/* 테두리의 어디에 꿸까 — 그림(s)과 글자(크기 fs, 길이 tw)가 이름 · 판 · 다른 그림을 안 덮는 곳. 앞뒤가 비어 있으면 그만큼(많아야 4.5글자) 미끄러질 길 [i0, i1](line 의 번호)로 준다.
   side = 글자를 휘지 않고 그림 옆에 반듯이. 마땅한 곳이 없으면 null(테두리 북쪽이 화면 밖이거나 다 덮였다) */
function rimSpot(id, s, fs, tw, B, vis) {
  const R = rimOf(), f = FSN, N = R.line.length, ff = f * f, gap = s * 0.64;
  const bad = (x0, y0, x1, y1) => (x0 < vis.x0 || y0 < vis.y0 || x1 > vis.x1 || y1 > vis.y1 ? 1e4 : 3 * B.reduce((v, q) => v + boxHit({ x0, x1, y0, y1 }, q), 0));     // 덮는 것이 조금 휘는 것보다 나쁘다
  const cb = R.line.map(([x, y]) => bad(x - s / 2, y - s / 2, x + s / 2, y + s / 2)), sum = [0];
  R.text.forEach(([x, y], i) => sum.push(sum[i] + (bad(x - fs * 0.65, y - fs, x + fs * 0.65, y + fs * 0.4) + R.bent[i] * ff) * 4 / f));
  // 글자가 시작하는 곳(길 위의 거리) — 그림에서 gap 만큼 떨어진 첫 점
  const from = R.line.map(([x, y], i) => { let j = i; while (j < N - 1 && Math.hypot(R.text[j][0] - x, R.text[j][1] - y) < gap) j++; return j; });
  const to = from.map(j => { let k = j; while (k < N && R.at[k] < R.at[j] + tw) k++; return k; });
  const bow = i => (to[i] >= N ? 1e6 : cb[i] + sum[to[i]] - sum[from[i]] + Math.max(0, Math.abs(from[Math.min(N - 1, i + 1)] - from[i]) - 3) * ff);
  const side = i => {
    const [x, y] = R.line[i], x0 = x + gap, x1 = x0 + tw, y0 = y - fs * 0.62, y1 = y + fs * 0.62;
    let v = cb[i] + bad(x0, y0, x1, y1) + ff * 0.4;
    if (v > ff * 0.8) return v;
    for (const [a, b] of R.line) if (a > x0 - 3 && a < x1 + 3 && b > y0 - 3 && b < y1 + 3) v += ff * 0.12;            // 테두리가 글자를 지나간다
    for (let k = 0; k < 5; k++) if (gnLand(x0 + (x1 - x0) * k / 4, y)) v += ff * 0.3;
    return v;
  };
  const px = V.toX(1322), pick = (cost, flat) => {
    const free = R.line.map((_, i) => cost(i));
    let best = 0, bv = 1e9;
    free.forEach((v, i) => { v += Math.abs(R.line[i][0] - px) * 0.12; if (v < bv) { bv = v; best = i; } });
    if (free[best] > ff * 0.8) return null;
    const w = R.was[id], top = free[best] + ff * 0.12, ok = i => i >= 0 && i < N && free[i] <= top;
    let i0 = best, i1 = best;
    if (w?.flat === flat && free.slice(w.i0, w.i1 + 1).every(v => v <= top)) ({ i0, i1 } = w);     // 쓰던 자리가 아직 비었으면 그대로 — 다른 것이 바뀔 때마다 튀지 않게
    else while (i1 - i0 < f * 4.5 / 4 && (ok(i1 + 1) || ok(i0 - 1))) { if (ok(i1 + 1)) i1++; if (ok(i0 - 1)) i0--; }
    return R.was[id] = { i0, i1, flat, gap, from, to };
  };
  return pick(bow, false) || pick(side, true);
}
/* 지금 자리(RIM_U)에 놓는다 — 그리기는 어디에 둘지(data-r)만 정하고 자리는 여기서. 그래야 다시 그려도 미끄러지던 자리가 이어진다 */
function rimPut() {
  const R = RIM;
  if (R) $("wbadge")?.querySelectorAll(".wxr").forEach(e => {
    const w = R.was[e.dataset.r];
    if (!w) return;
    const u = w.i0 + (w.i1 - w.i0) * RIM_U, i = Math.floor(u), k = u - i, i2 = Math.min(w.i1, i + 1), p = R.line[i], q = R.line[i2];
    e.lastElementChild.setAttribute("transform", `translate(${(p[0] + (q[0] - p[0]) * k).toFixed(2)} ${(p[1] + (q[1] - p[1]) * k).toFixed(2)})`);
    const a = R.at[w.from[i]], d = (a + (R.at[w.from[i2]] - a) * k).toFixed(2);
    e.querySelectorAll("textPath").forEach(t => t.setAttribute("startOffset", d));
  });
}
function rimGo() {
  if (document.hidden || ZA || !WX.moving() || !$("wbadge")?.querySelector(".wxr")) return;
  if (RIM_U + RIM_DIR / 3 > 1.01 || RIM_U + RIM_DIR / 3 < -0.01) RIM_DIR = -RIM_DIR;
  const from = RIM_U, to = Math.min(1, Math.max(0, from + RIM_DIR / 3)), t0 = performance.now();
  let was = 0;
  requestAnimationFrame(function step(t) {
    const k = Math.min(1, Math.max(0, (t - t0) / 2600));
    if (k < 1 && t - was < 30) return requestAnimationFrame(step);      // 느린 움직임이라 1초에 서른 번이면 매끄럽다
    was = t; RIM_U = from + (to - from) * k * k * (3 - 2 * k); rimPut();
    if (k < 1) requestAnimationFrame(step);
  });
}
if (!matchMedia("(prefers-reduced-motion: reduce)").matches) setInterval(rimGo, 10000);
/* 테두리에 꿸 곳이 없을 때의 전역 특보 자리 — 지도 위쪽 합천과 창녕 사이 빈 곳이 첫째. 판 · 경남 땅과 겹치면 가장 가까운 빈 곳 */
function wholeSpot(w, h, B, vis) {
  const px = V.toX(1283), py = V.toY(1066) - h / 2;
  const cost = (x, y, lim) => {
    const b = { x0: x, x1: x + w, y0: y, y1: y + h };
    let v = Math.hypot(x - px, y - py) * 0.6;
    for (const q of B) { if (v >= lim) return v; v += boxHit(b, q); }
    for (let i = 0; i <= 6; i++) for (let j = 0; j <= 3; j++) if (gnLand(x + w * i / 6, y + h * j / 3)) v += 60;
    return v;
  };
  let best = { v: 1e9 };
  const put = (x, y) => { if (x < vis.x0 || y < vis.y0 || x + w > vis.x1 || y + h > vis.y1) return; const v = cost(x, y, best.v); if (v < best.v) best = { v, x, y }; };
  put(px, py);
  if (best.v > 0) for (let y = vis.y0; y + h <= vis.y1; y += 20) for (let x = vis.x0; x + w <= vis.x1; x += 20) put(x, y);
  return best.v < 1e9 ? best : null;
}
function drawMarks() {
  const g = $("wbadge");
  if (!g || ZA) return false;
  const out = [], f = FSN, m = MT, hide = selOn() && viewOut() === "hide", od = alAt().old ? " old" : "";     // od — 묵은 특보 그림(지금 눈은 아니다)
  ALERTBOX = []; SNICON = [];
  if (V?.s && FEAT) {
    const B = markBoxes(), vis = { x0: (4 - m.tx) / m.sc, x1: (V.W - 4 - m.tx) / m.sc, y0: (4 - m.ty) / m.sc, y1: (V.H - 4 - m.ty) / m.sc };
    const gn = FEAT.filter(t => t.properties.kind !== "nb").map(({ properties: p }) => ({ s: p.sigun, x: V.toX(p.lx), y: V.toY(p.ly), hw: p.sigun.length * f * 0.52, al: sigAlerts(p.sigun) }));
    const xa = Math.min(...gn.map(n => n.x)), xb = Math.max(...gn.map(n => n.x)), late = n => ((n.x - xa) / Math.max(1, xb - xa) * 0.55).toFixed(2) + "s";
    const fresh = (sig, a) => MARK_NEW.has(`${sig}|${a.name}|${a.lv}`) ? " wxnew" : "";
    const dim = n => selOn() && !isSel(n.s) ? " dim" : "";
    // 전역 — 열여덟 시군이 모두(군 전체로) 같은 특보
    const one = selOn() ? [] : (gn[0]?.al || []).filter(a => gn.every(n => n.al.some(b => b.name === a.name && b.whole)));
    const big = Math.max(1, 11.5 / (f * 0.58 * m.sc)), s1 = f * 1.4 * Math.min(1.35, big), fs = f * 0.58 * big, left = new Set();   // big = 작은 화면에서도 글자가 11.5px 은 되게(지도가 패널에 밀려 줄어든다)
    one.forEach(a => {
      const pop = gn.some(n => fresh(n.s, a)) ? " wxnew" : "", tw = (a.name.length + 2.3) * fs * 0.95, take = b => { B.push(b); ALERTBOX.push(b); };
      const label = `<tspan class="s">전역</tspan> <tspan class="${a.lv}">${a.name}</tspan>`, at = rimSpot(a.name, s1, fs, tw, B, vis);
      // 바깥 띠(hl) 먼저, 글자(in)는 그 위에 — 한 번에 그리면 옆 글자의 띠가 글자를 깎는다
      const two = (x, pos = "") => [["hl", `;stroke-width:${(fs * 0.34).toFixed(1)}px`], ["in", ""]].map(([c, st]) => `<text class="wxt ${c}"${pos} style="font-size:${fs.toFixed(1)}px${st}">${x}</text>`).join("");
      if (at) {
        out.push(`<g class="wxr${od}" data-r="${a.name}" data-at="${at.i0} ${at.i1}">${at.flat ? "" : two(`<textPath href="#wxr-path">${label}</textPath>`)}<g>${at.flat ? two(label, ` x="${at.gap.toFixed(1)}" y="${(fs * 0.36).toFixed(1)}"`) : ""}`
          + `<circle class="wxd" r="${(s1 * 0.4).toFixed(1)}"/><g class="wxb${pop}">${WX.badge(a.name, a.lv, wxAt(-s1 / 2, -s1 / 2, s1))}</g></g></g>`);
        for (let j = at.i0; ; j = Math.min(at.i1, j + 4)) {
          const [x, y] = RIM.line[j]; take({ x0: x - s1 / 2, x1: x + s1 / 2, y0: y - s1 / 2, y1: y + s1 / 2 });
          if (at.flat) take({ x0: x + at.gap, x1: x + at.gap + tw, y0: y - fs * 0.6, y1: y + fs * 0.6 });
          if (j === at.i1) break;
        }
        if (!at.flat) for (let j = at.from[at.i0]; j <= at.to[at.i1]; j += 3) { const [x, y] = RIM.text[j]; take({ x0: x - fs * 0.6, x1: x + fs * 0.6, y0: y - fs * 0.9, y1: y + fs * 0.35 }); }
      } else {
        const w = s1 * 1.12 + tw, b = wholeSpot(w, s1, B, vis);
        if (!b) { left.add(a.name); return; }
        out.push(`<g class="wxw${od}"><g class="wxb${pop}">${WX.badge(a.name, a.lv, wxAt(b.x, b.y, s1))}</g>` + two(label, ` x="${(b.x + s1 * 1.12).toFixed(1)}" y="${(b.y + s1 * 0.5 + fs * 0.36).toFixed(1)}"`) + "</g>");
        take({ x0: b.x, x1: b.x + w, y0: b.y, y1: b.y + s1 });
      }
    });
    if (out.some(x => x.includes("#wxr-path"))) out.unshift(`<path id="wxr-path" fill="none" d="${ptsPath(RIM.text)}"/>`);
    for (const n of gn) n.al = n.al.filter(a => left.has(a.name) || !one.some(o => o.name === a.name));      // 놓을 곳이 없던 것은 시군마다 단다
    const spot = (n, w, h, pref) => {
      const c = { r: [n.x + n.hw + f * 0.12, n.y - h / 2], l: [n.x - n.hw - f * 0.12 - w, n.y - h / 2], b: [n.x - w / 2, n.y + f * 1.4], t: [n.x - w / 2, n.y - f * 0.62 - h] };
      let best = null;
      pref.forEach((k, i) => {
        const [x, y] = c[k], b = { x0: x, x1: x + w, y0: y, y1: y + h };
        const v = B.reduce((sum, q) => sum + boxHit(b, q), i * 26) + (b.x0 < vis.x0 || b.y0 < vis.y0 || b.x1 > vis.x1 || b.y1 > vis.y1 ? 900 : 0);
        if (!best || v < best.v) best = { v, b };
      });
      B.push(best.b); ALERTBOX.push(best.b);
      return best.b;
    };
    const under = n => B.some(q => q.veil && n.x > q.x0 && n.x < q.x1 && n.y > q.y0 && n.y < q.y1);
    const seen = gn.filter(n => n.x > vis.x0 && n.x < vis.x1 && n.y > vis.y0 && n.y < vis.y1 && !(hide && !isSel(n.s)) && !under(n));   // 이름이 보이는 시군만
    const split = new Map(ETOPO ? gn.map(n => [n.s, subGroups(n.s, n.al)]).filter(e => e[1]) : []);     // 구역이 갈린 군 — 이름 옆이 아니라 그 구역 땅 위에(읍면 경계를 받기 전에는 예전대로 이름 옆)
    for (const n of seen) {
      if (split.has(n.s)) continue;
      // 같은 종류(호우경보 남부 · 호우주의보 북부)는 센 것 하나만
      const list = n.al.filter((a, i) => n.al.findIndex(b => WX.kind(b.name) === WX.kind(a.name)) === i);
      if (!list.length) continue;
      const s = f * 1.72, g1 = s * 0.97, b = spot(n, g1 * (list.length - 1) + s, s, ["r", "l", "b", "t"]);
      out.push(`<g class="wxm${dim(n)}${od}">` + list.map((a, i) => `<g class="wxb${fresh(n.s, a)}" style="--d:${late(n)}">${WX.badge(a.name, a.lv, wxAt(b.x0 + i * g1, b.y0, s))}</g>`).join("") + "</g>");
    }
    const s2 = f * 1.5, lb = f * 0.56, size = k => ({ w: s2 * (1 + 0.97 * (k - 1)), h: s2 + lb * 1.2 });
    for (const n of gn) {
      if (!split.has(n.s) || (hide && !isSel(n.s))) continue;
      for (const g of split.get(n.s)) for (const p of subPolys(n.s, g, size)) {
        let best = null;
        for (const { x, y, v: v0 } of p.spots) {
          if (best && v0 <= best.v) continue;
          const b = { x0: x - p.w / 2, x1: x + p.w / 2, y0: y - p.h / 2, y1: y + p.h / 2 };
          if (b.x0 < vis.x0 || b.y0 < vis.y0 || b.x1 > vis.x1 || b.y1 > vis.y1) continue;
          let v = v0, hid = 0;
          const e = f * 0.16, bb = { x0: b.x0 - e, x1: b.x1 + e, y0: b.y0 - e * 0.5, y1: b.y1 + e };      // 옆 이름에 닿아 보이지 않게 조금 넉넉히
          for (const q of B) { const o = boxHit(bb, q); if (o) { v -= o * 13 / f; if (q.veil) hid += o; } }
          if (hid < p.w * p.h * 0.25 && (!best || v > best.v)) best = { v, b, x };
        }
        if (!best) continue;
        B.push(best.b); ALERTBOX.push(best.b);
        out.push(`<g class="wxm wxz${dim(n)}${od}">` + g.al.map((a, i) => `<g class="wxb${fresh(n.s, a)}" style="--d:${late(n)}">${WX.badge(a.name, a.lv, wxAt(best.b.x0 + i * s2 * 0.97, best.b.y0, s2))}</g>`).join("")
          + `<text class="wxt zn" x="${best.x.toFixed(1)}" y="${(best.b.y1 - lb * 0.12).toFixed(1)}" style="font-size:${lb.toFixed(1)}px;stroke-width:${(lb * 0.3).toFixed(1)}px">${p.subs.join("·")}부</text></g>`);
      }
    }
    for (const n of seen) {
      const k = SNOW_ICON && snowFall(n.s);
      if (!k) continue;
      const s = f * SNOW_ICO, b = spot(n, s, s, ["l", "t", "b", "r"]);
      SNICON.push(b);
      out.push(`<g class="wxm${dim(n)}">${WX.badge(k === "snow" ? "지금눈" : "지금눈비", "", wxAt(b.x0, b.y0, s))}</g>`);
    }
    // 바다 특보 — 왼쪽 특보 줄도 바다 위젯도 없을 때만 바다 위에(거제 동남쪽 트인 바다). 어느 바다인지 둘째 줄에
    if (OV.has("alerts") && ALERTS?.sea?.length && !alShown() && !swOn() && !CAM) {
      const [cx, cy] = LCCF(128.98, 34.84), s = f * 1.5, x = V.toX(cx) - f * 2.6;   // ⚠️ 거제 남쪽(34.55°N)은 1920×1080 에서 재생 막대와 겹쳤다
      let y = V.toY(cy) - s / 2;
      for (const a of ALERTS.sea) {
        const r = (a.regions || []).map(seaShort), t = (cls, dy, k, str) => `<text class="wxt ${cls}" x="${(x + s * 1.1).toFixed(1)}" y="${(y + s * dy).toFixed(1)}" style="font-size:${(f * k).toFixed(1)}px;stroke-width:${(f * k * 0.2).toFixed(1)}px">${str}</text>`;
        out.push(`<g class="wxb">${WX.badge(a.name, a.lv, wxAt(x, y, s))}</g>` + t(a.lv, 0.44, 0.56, a.name)
          + (r.length ? t("s", 0.86, 0.42, r.slice(0, 3).join(" · ") + (r.length > 3 ? ` 외 ${r.length - 3}` : "")) : ""));
        ALERTBOX.push({ x0: x, x1: x + f * 6, y0: y, y1: y + s });
        y += s * 1.15;
      }
    }
  }
  const lk = $("lg-wx"), keys = lk && markKeys();
  if (lk && lk.wxWas !== keys) { lk.innerHTML = lk.wxWas = keys; fitAlCol(); }
  // 같은 그림이면 다시 쓰지 않는다(움직이던 것이 끊긴다). 막 튀어나오는 중인 것(wxnew)은 다음 그리기에서 떼지 않고 둔다
  const html = out.join(""), plain = html.replaceAll(" wxnew", "").replace(/wxc\d+/g, "wxc");
  MARK_NEW.clear();
  if (g.wxWas === plain && plain === html.replace(/wxc\d+/g, "wxc")) return false;
  g.innerHTML = html; g.wxWas = plain;
  rimPut();
  return true;
}
/* 판 · 순위 · 조위 · 기온이 바뀐 뒤 — 자리를 다시 보고, 달라졌으면 값 글자도 비켜 단다 */
let SW_LB = "";                                           // 값 글자를 마지막으로 놓을 때의 위젯 자리(drawLabels)
function marksLate() { clearTimeout(MARK_T); MARK_T = setTimeout(() => { const sw = SW_LB !== SW_AT; if (sw) drawTide(); placeSnowList(); if (drawMarks() || sw) drawLabels(); }, 150); }
/* 바다 위젯의 칸 — 지도 좌표(#over). 없거나 시군을 확대했으면 null. 값 글자(01) · 조위 상자(06b)가 비킨다 */
function swArea() {
  if (!SW_OB || CAM || !V) return null;
  const m = MT;
  return { x0: (SW_OB[0] - m.tx) / m.sc, y0: (SW_OB[1] - m.ty) / m.sc, x1: (SW_OB[2] - m.tx) / m.sc, y1: (SW_OB[3] - m.ty) / m.sc };
}
WX.pulse("wbadge", "sw-b", "ly-alerts");

const seaShort = r => r.replace(/^남해동부/, "").replace(/시동부앞바다$/, "앞바다").replace(/(먼바다|앞바다)$/, "\u00a0$1").trim();   // 붙임 빈칸 — '중간 / 먼바다'로 줄이 갈리지 않게

/* ── 바다 위젯(W) — 예측 상위 · 지금 오는 비 · 시군 평균 · 특보 ─────────────
   평소에는 내용만 보이고 탭 · 시각 · 범례가 든 메뉴(.sw-top)는 마우스를 올리면 위에서 내려온다(12-26). 모양(서버 설정 sea_look): 글자만(기본 — 테두리 · 바탕 없이,
   올리면 판이 나타난다) · 판. 칸(#sw)의 크기 · 자리는 메뉴까지 든 그대로라 올려도 내용이 움직이지 않는다 — 보이는 판(.sw-f)의 위 끝만 바뀐다(swFrame).
   올렸을 때 옆 · 아래 변과 모서리를 끌면 크기가 바뀐다(12-26)
   바다는 지도에서 남는 자리다 — 예전에는 바다 특보 글자만 떠 있었다(10-24). 탭: 예측 상위 · 지금 오는 비 · 시군 평균 · 특보. 고른 것은 서버 설정 sea_w(화면 모두 같이),
   자리는 이 브라우저에 기억(gn-map-sw — 화면 크기가 달라서). 위젯이 켜져 있으면 지도 위 바다 특보 글자는 그리지 않는다
   (위젯이 그 바다 자리를 쓴다 — 바다 특보는 왼쪽 특보 줄과 특보 탭에). 특보 탭은 10-24 에 판이 너무 커져 뺐다가, 판 크기를 고정하고
   안에서 줄이는 꼴로 되살렸다(12-26, renderAlertSw).
   예측 상위 · 지금 오는 비는 오른쪽 패널 카드와 같은 자료(CARDS)와 같은 그림(renderFc · renderNow)이다 */
const SW_MODES = ["fc", "now", "avg", "alert", "off"];
// 모든 탭이 같은 칸을 쓴다(돌려도 판이 들썩이지 않게, 10-24) — 예측 상위 열 줄이 기본, 빈자리가 모자라면 8 · 6 · 5 · 4 줄(swAuto). 지금 오는 비는 그 높이를 장소 칩으로 채운다
let SW_AT = "", SW_OB = null;                          // SW_OB 지도 글자 · 그림이 비킬 곳 [x0, y0, x1, y1](탭이 돌아도 그대로) · SW_AT 지난번 그것 — 달라지면 그 자리들을 다시 본다
const swTxt = () => SET.sea_look !== "box";              // 모양 — 글자만 | 판
/* 돌리기 — 서버 설정 sea_rot 초마다 예측 상위 → 지금 오는 비 → 시군 평균 → 특보(화면 재생과 따로. 특보는 있을 때만, 그때 비 예측이 비었으면 예측 상위는 건너뛴다). 보이는 탭(SW_ROT.m)은 이 화면에서만 바꾼다 */
const SW_ROT = { m: null, t: null };
const swRotOn = () => swOn() && +SET.sea_rot > 0;
const swHasAl = () => !!(OV.has("alerts") && ALERTS && !ALERTS.err && (ALERTS.land.length || ALERTS.sea.length || ALERTS.pending.length));
const swDry = () => !CASE && !!CARDS && !CARDS.err && !CARDS.fc?.fail && !((CARDS.fc?.rows?.[0]?.sum || 0) > 0);      // 앞으로 6시간 비 예측이 없다
/* 보이는 탭 — 예측 상위가 빈 판인데 특보가 있으면 특보를 대신 보인다(이 창에서 [예측]을 직접 눌렀으면 그대로 예측) */
let SW_PICK = false, SW_SHOWN = "";
const swView = () => {
  const m = (swRotOn() && SW_ROT.m) || swMode();
  return m === "fc" && !SW_PICK && swHasAl() && swDry() ? "alert" : m;
};
/* 특보가 바뀐 뒤 — 특보 탭을 보고 있거나, 특보 때문에 보일 탭이 달라졌으면 위젯을 다시 */
const swAlertsNew = () => { if (swOn() && (SW_SHOWN === "alert" || swView() !== SW_SHOWN)) renderSw(); };
function swProg() {                      // 머리 밑 가는 줄 — 다음 탭까지 남은 시간
  const pr = $("sw").querySelector(".sw-prog");
  pr.hidden = !swRotOn();
  if (pr.hidden) return;
  pr.classList.remove("run"); void pr.offsetWidth;    // 처음부터 다시 차게
  pr.style.setProperty("--d", `${SET.sea_rot}s`); pr.classList.add("run");
}
function swRotate(reset) {
  clearInterval(SW_ROT.t); SW_ROT.t = null;
  if (!swRotOn()) { SW_ROT.m = null; swProg(); return; }
  if (reset || !SW_ROT.m) SW_ROT.m = swMode();
  SW_ROT.t = setInterval(() => {
    const ms = SW_MODES.filter(m => m !== "off" && (m !== "alert" || swHasAl()) && (m !== "fc" || SW_PICK || !(swHasAl() && swDry())));
    SW_ROT.m = ms[(ms.indexOf(SW_ROT.m) + 1) % ms.length]; renderSw(); swProg();
  }, SET.sea_rot * 1000);
  swProg();
}
function setSwOpt(k, v) {
  SET[k] = v; saveSetting({ [k]: v });
  if (k === "sea_rot") swRotate(true);
  if (k === "sea_per") { CARDS = null; loadCards(); }    // 시군당 2곳은 읍면동 예측을 다 받아야 한다
  renderSw();
  if (k === "sea_look") marksLate();                     // 판이면 밑에 가린 시군 그림을 뗀다
}
/* 예측 상위 시군당 2곳 — 읍면동 예측(emd_sigun)에서 시군마다 큰 둘 */
function swFcRows() {
  const F = CARDS.fc;
  if (+SET.sea_per !== 2 || F.det || F.mode === "day" || !F.emdAll) return null;
  const by = {};
  for (const e of F.emdAll) (by[e.sigun] ||= []).push(e);
  return Object.values(by).flatMap(l => l.sort((a, b) => b.sum - a.sum).slice(0, 2))
    .map(e => ({ sig: e.sigun, label: e.emd, tag: e.sigun, d: e.d.slice(0, 6), sum: e.sum }));
}
/* 지금 오는 비 — 위 60분, 아래 15분 ×4(시간당 환산). 순위가 달라 두 묶음으로. 장소 + 값 칩을 한 줄에 2~3개,
   막대 길이 대신 테두리를 시우량 색으로 — 같은 높이에 더 많이 */
function renderNowSw(n) {
  const N = CARDS.now;
  if (N.cols) { renderNow(SW_T, n); return; }          // 사례 — 1시간 · 3시간 두 칸 그대로
  putAt($("sw-bt"), { t: N.tm || "—", old: !!N.old });
  if (N.fail) { $("sw-b").innerHTML = `<div class="sw-none">불러오지 못했다 — ${N.fail}</div>`; return; }
  $("sw-b").classList.toggle("oldv", !!N.old);
  $("sw-lg").innerHTML = miniLegend(SIU, "시우량", true, "시우량 범주(㎜/h) — 칩 테두리 색. 지도 1시간 · 예측 상위와 같은 자");
  const l60 = (N.r60 || []).filter(x => x.mm > 0), l15 = (N.r15 || []).filter(x => x.mm > 0);
  const cols = Math.max(1, Math.floor((SW_G.w - 16) / 119)), body = $("sw-b");
  const rows = Math.max(2, Math.floor((SW_G.h - 43) / 27));                // 43 = 묶음 머리 둘
  const sec = (head, list, nr, mul, none) => `<div class="nwh">${head}</div>` + (!list.length ? `<div class="sw-none">${none}</div>`
    : `<div class="nwg nws" style="--cols:${cols}">` + list.slice(0, nr * cols).map(x => {
      const v = x.mm * mul, c = rampColor(v, SIU, true) || "var(--line)", at = x.pos ? ` data-x="${x.pos.x}" data-y="${x.pos.y}"` : "";
      const tip = mul === 1 ? `60분 ${v.toFixed(1)}㎜` : `15분 ${x.mm.toFixed(1)}㎜ × 4 = 시간당 ${v.toFixed(1)}㎜`;
      return `<div class="nw${N.det ? " det" : ""}" data-s="${x.sig}"${at} style="--c:${c}" title="${x.sig} ${x.name} — ${tip}">`
        + `<span class="nm"><small>${N.det ? x.tag || "" : x.sig}</small>${x.name}</span><b>${v.toFixed(v >= 100 ? 0 : 1)}</b></div>`;
    }).join("") + `</div>`);
  const no60 = nowNone(N, N.r60, "지난 1시간 비 없음"), no15 = nowNone(N, N.r15, "지난 15분 비 없음");
  body.innerHTML = !l60.length && !l15.length ? `<div class="sw-none">${no60}</div>`
    : sec(`60분 강수량 · ${N.det ? "읍면동" : "지점"} 많은 순`, l60, Math.ceil(rows / 2), 1, no60)
      + sec("15분 강수량 ×4 · 시간당 환산", l15, Math.floor(rows / 2), 4, no15);
  rowEvents(body);
}
/* 특보 탭 — [그림 한파] 산청 · 하동 …. 등급은 그림 테두리와 이름 색(지도 범례의 주의보 · 경보)이라 '주의보' 낱말은 쓰지 않는다.
   판 크기는 다른 탭과 같게 두고 안에서 줄인다: 여덟 단계(글자 px · 줄 사이 px · 한 문단으로 잇기 1, 줄 높이까지 좁히기 2) 중 다 들어가는 첫 단계, 그래도 넘치면 뒤를 '외 N건' */
const SW_AL = [[17, 9, 0], [15, 7, 0], [14, 4, 0], [13, 2, 0], [13, 0, 1], [12, 0, 1], [11, 0, 1], [11, 0, 2]];
function renderAlertSw() {
  const body = $("sw-b"), lg = $("sw-lg"), none = t => { body.innerHTML = `<div class="sw-none">${t}</div>`; };
  const at = alAt();
  putAt($("sw-bt"), at);
  if (!OV.has("alerts")) return none("기상특보 층이 꺼져 있다 — 레이어에서 켠다(A)");
  if (!ALERTS) return none("읽는 중…");
  if (ALERTS.err) return none(`불러오지 못했다 — ${ALERTS.err}`);
  const rows = alRows(), on = rows.filter(r => r.k === "on").length;
  lg.innerHTML = `<span class="cap">${ALERTS.calc ? "산출 특보" : "발효"} ${on}종${rows.length > on ? ` · 예비 ${rows.length - on}` : ""}</span>`;
  if (!rows.length) return none(ALERTS.calc ? "호우 기준을 넘은 시군 없음" : alNone(ALERTS.base));
  body.classList.toggle("oldv", at.old);
  // 이름 밑 개수(27-01-01) — 어디가 두 줄을 넘으면 몇 시군 · 몇 개소인지 세지 않아도 보이게. 구역이 안 나뉘어 둘이 같으면 시군만
  const cnt = ([s, z]) => [[s, "시군"], [z === s ? 0 : z, "개소"]].filter(x => x[0]).map(([n, u]) => `<span>${n}<sup>${u}</sup></span>`).join("");
  const one = r => `<div class="r"><div class="swc"><span class="c ${r.lv}">${WX.badge(r.name, r.lv)}${r.k === "pre" ? "예비 " : ""}${r.k === "later" ? r.name : r.name.replace(/(중대경보|주의보|경보)$/, "")}</span><span class="swn" title="시군 · 특보구역 수">${cnt(r.n)}</span></div>`
    + `<p>${r.where}${r.when ? ` <small>${r.when}</small>` : ""}</p></div> `;
  const put = ([f, g, flow], n = rows.length) => {
    body.innerHTML = `<div class="swa${["", " flow", " flow tt"][flow]}" style="--f:${f}px;--g:${g}px">` + rows.slice(0, n).map(one).join("")
      + (n < rows.length ? `<span class="more">외 ${rows.length - n}건 — 왼쪽 특보 줄에</span>` : "") + "</div>";
    return body.offsetHeight <= $("sw-bx").clientHeight + 1;
  };
  if (SW_AL.some(s => put(s))) {
    for (const r of body.querySelectorAll(".swa:not(.flow) .r")) {
      const p = r.querySelector("p"), c = r.querySelector(".swn");
      if (p.offsetHeight < parseFloat(getComputedStyle(p).lineHeight) * 1.6) continue;
      r.classList.add("m2");
      // 그림 + 이름 폭을 넘지 않게 — 왼쪽으로 넘친 것은 scrollWidth 에 안 잡혀서 글자 자리로 잰다
      const w = c.getBoundingClientRect().width, need = c.lastElementChild.getBoundingClientRect().right - c.firstElementChild.getBoundingClientRect().left;
      if (need > w) c.style.fontSize = (0.98 * w / need).toFixed(3) + "em";
    }
    return;
  }
  for (let n = rows.length - 1; n > 0 && !put(SW_AL.at(-1), n); n--);
}
const swCtxOff = () => { $("sw-ctx").classList.remove("open"); $("sw-ctx").hidden = true; $("sw").classList.remove("ctx"); };
const swMode = () => (SW_MODES.includes(SET.sea_w) ? SET.sea_w : "fc");
const swOn = () => swMode() !== "off";
/* ── 위젯의 칸 — 자리와 크기 ──
   치수는 '안 px'(화면 배율 k 와 위젯 배율 s 를 뺀 값)로 셈한다 — CSS 의 --k 자리에 k·s 를 넣으면 글자 · 줄 · 메뉴가 같이 커진다(swSet).
   ⚠️ 칸은 늘 위 끝에 붙는다: 내용이 짧든 길든 같은 높이에서 시작해 아래로 찬다. 예전에는 아래쪽에 놓으면 아래 끝에 붙여서,
   특보 두 줄이 빈 바다를 두고 맨 밑에 몰렸다(12-26).
   SWPOS = 사람이 놓은 것 { x: 왼쪽/판 너비, t: 위 끝/판 높이, tall, w · h: 너비 · 내용 높이(안 px), s: 배율 } — 이 브라우저에 기억(gn-map-sw).
   w · h · s 는 손대야 생긴다. 옛 값 b(아래 끝에서/판 높이)는 열 줄이 다 찬 칸의 아래 끝으로 읽는다. 없으면 스스로 빈자리를 찾는다(swAuto) */
const SW_FULL = 324, SW_WIDE = 400, SW_REACH = 320, SW_MIN = { w: 240, h: 114, s: 0.7 }, SW_SMAX = 2.4;   // 열 줄 · 넓은 꼴이 되는 너비 · 저절로 넓히는 끝 · 손으로 줄이는 끝
const swBase = tall => (tall ? 262 : 430);
let SWPOS = null, SW_G = { tall: true, w: 262, h: SW_FULL, s: 1 };
const swK = () => (V?.k || 1) * SW_G.s;
try { const p = JSON.parse(localStorage.getItem("gn-map-sw") || "null"); if (p && isFinite(p.x) && (isFinite(p.t) || isFinite(p.b))) SWPOS = p; } catch {}
const swKeep = () => { try { SWPOS ? localStorage.setItem("gn-map-sw", JSON.stringify(SWPOS)) : localStorage.removeItem("gn-map-sw"); } catch {} };
function setSw(m) {
  SET.sea_w = m;
  saveSetting({ sea_w: m });
  if (swRotOn()) swRotate(true);                       // 돌리는 중이면 고른 탭부터 다시(탭 · W · 설정 모두)
  drawAlerts(); renderSw();
}
function renderSw() {
  const box = $("sw");
  box.hidden = !swOn() || !V;
  if (swRotOn() !== !!SW_ROT.t) swRotate();
  if (box.hidden) { if (SW_AT) { SW_AT = ""; SW_OB = null; marksLate(); } return; }
  const was = SW_SHOWN, m = SW_SHOWN = swView();
  box.classList.toggle("txt", swTxt());
  for (const b of box.querySelectorAll(".sw-tabs button")) b.classList.toggle("on", b.dataset.m === m);
  box.querySelector(".sw-rot").classList.toggle("on", swRotOn());
  const g = swGeom();                                    // 칸부터 — 줄 수 · 칩 칸 수 · 타일 지도가 크기를 따른다. 모든 탭이 같은 크기
  if (g) swSet(g);
  const body = $("sw-b"), bt = $("sw-bt"), n = Math.max(2, Math.floor((SW_G.h - 23) / 30));
  $("sw-lg").innerHTML = ""; body.classList.remove("oldv"); bt.classList.remove("oldt");      // 묵은 자료 표시는 탭마다 다시
  if (body.matches(":hover")) { highlight(null); link(null); hot(null); }     // 올려 둔 줄이 새 줄로 바뀐다 — 지도와 잇던 선이 남지 않게
  if (m === "alert") renderAlertSw();
  else if (m === "avg") renderAvgSw();                  // 지도 자료라 오른쪽 패널이 꺼져 있어도 나온다
  else if (!tlOn || SET.panel === "timeline" || !CARDS) {
    bt.textContent = "—";
    body.innerHTML = `<div class="sw-none">${tlOn && SET.panel !== "timeline" ? "읽는 중…" : "오른쪽 패널을 카드로 켜면 나온다(L · 설정 › 오른쪽 패널)"}</div>`;
  } else if (CARDS.err) { bt.textContent = "—"; body.innerHTML = `<div class="sw-none">불러오지 못했다 — ${CARDS.err}</div>`; }
  else if (m === "fc" && CASE) { bt.textContent = "—"; body.innerHTML = `<div class="sw-none">사례에는 초단기 예측이 없다 — 오른쪽 '호우 기준'을 본다</div>`; }
  else if (m === "fc") renderFc(SW_T, n, swFcRows());
  else renderNowSw(n);
  $("sw-lg").dataset.bt = bt.textContent;                 // 길쭉한 판은 시각을 범례 줄에(CSS)
  $("sw-c").innerHTML = body.querySelector(":scope > :is(.sw-none, .empty-note)") ? "" : swCap(m);
  if (was && was !== m) { body.classList.remove("swap"); void body.offsetWidth; body.classList.add("swap"); }   // 탭이 바뀌면 스며들게
  if (g) swPut(g);
}
/* 메뉴가 접혀 있을 때 목록 위 작은 제목 — 숫자만으로는 예측인지 지금인지 모른다. 특보는 그림이 말해 주니 없다 */
function swCap(m) {
  const F = CARDS?.fc, t = (b, s, old) => `<b>${b}</b><span${old ? ' class="oldt"' : ""}>${s}</span>`;
  if (m === "alert" && alAt().old) return t("특보", alAt().t, true);      // 묵었을 때만 — 접힌 판에는 시각이 없다
  if (m === "avg") return t("시군 평균", labelOf(kind)) + ($("sw-lg").querySelector(".gm")?.outerHTML || "");
  if (CASE) return "";                                    // 사례 — 1시간 · 3시간 두 칸이 제 머리를 단다
  return m === "fc" ? t(F?.title || "예측 상위", F?.mode === "day" ? "6시간씩" : F?.old ? F.bt : "앞으로 6시간", F?.old) : m === "now" ? t("지금 오는 비", CARDS?.now?.tm || "", CARDS?.now?.old) : "";
}
/* 메뉴가 접혔을 때 보이는 판의 위 끝 — 내용(작은 제목이 있으면 그것) 바로 위. 아래 끝은 늘 칸 그대로다(올렸을 때 끌 수 있는 크기가 보이게) */
function swFrame() {
  const box = $("sw"), bx = $("sw-bx"), cap = $("sw-c");
  cap.style.top = bx.offsetTop - cap.offsetHeight + "px";
  box.style.setProperty("--ft", Math.max(-1, bx.offsetTop - (cap.textContent ? cap.offsetHeight : 0) - 8 * swK()).toFixed(0) + "px");
}
/* 시군 평균 — 지금 지도 층(그 시각 · 그 구간)의 시군 면 평균(시군 안 격자 칸 평균, 결측 칸 뺌 — 지도 시군 통계 CURSTAT).
   지도를 따른다(누적이면 그 구간, 1시간이면 1시간, 화면 재생이면 그 화면). 색은 지도 범례 그대로.
   넓은 판은 경남 모양 타일 지도(6×4 — 대략 제자리, 오른쪽 아래 바다 자리에 경남 평균), 길쭉한 판은 많은 순 칩 */
const AVG_GEO = { 함양: [0, 0], 거창: [1, 0], 합천: [2, 0], 창녕: [3, 0], 밀양: [4, 0],
  산청: [0, 1], 진주: [1, 1], 의령: [2, 1], 함안: [3, 1], 김해: [4, 1], 양산: [5, 1],
  하동: [0, 2], 사천: [1, 2], 고성: [2, 2], 창원: [3, 2], 남해: [1, 3], 통영: [2, 3], 거제: [3, 3] };
const fmtAvg = v => (v == null ? "—" : v >= 100 ? String(Math.round(v)) : v.toFixed(1));
function renderAvgSw() {
  const body = $("sw-b"), { w, h } = SW_G, fac = factor();
  const rows = (CURSTAT?.rows || []).filter(r => r.kind === "gn");
  $("sw-bt").textContent = CUR?.tm ? `${CUR.tm.slice(8, 10)}:${CUR.tm.slice(10, 12)}` : "—";
  if (!rows.length) { body.innerHTML = `<div class="sw-none">${CUR ? "이 층은 시군 통계가 없다" : "지도 자료가 없다 — 지도 층을 바꿔 본다"}</div>`; return; }
  const steps = stepsOf(kind), hr = HOURLY.has(kind), v = r => (r.mean == null ? null : r.mean * fac);
  const col = x => (x != null && rampColor(x, steps, hr)) || "var(--line)";
  // 경남 평균 — 시군 평균을 (결측 뺀) 칸 수로 무게 = 경남 땅 칸 전체 평균
  let sum = 0, cnt = 0;
  for (const r of rows) if (r.mean != null) { const c = r.cells - (r.missing || 0); sum += v(r) * c; cnt += c; }
  const gm = cnt ? sum / cnt : null, wet = rows.filter(r => v(r) >= steps[0]).length;
  const top = Math.max(0, ...rows.map(r => v(r) || 0));
  const tip = r => `${r.sigun} 평균 ${fmtAvg(v(r))}㎜ · 최대 ${fmtAvg(r.max == null ? null : r.max * fac)}㎜${r.where?.emd ? ` (${r.where.emd})` : ""}`;
  const cls = r => (v(r) >= steps[0] ? "" : " dry") + (top > 0 && v(r) === top ? " top" : "");
  const tall = $("sw").classList.contains("tall");
  // 설명 줄은 다른 탭의 작은 범례 자리(sw-lg)에 — 세 탭이 같은 크기
  $("sw-lg").innerHTML = `<span class="cap" title="시군 안 격자 칸의 평균(결측 칸 뺌) — 지도와 같은 면 · 같은 색. 경남은 땅 칸 전체 평균">${labelOf(kind)}</span>`
    + (tall ? `<span class="gm">경남 <b>${fmtAvg(gm)}</b></span>` : "");
  if (tall) {
    const fit = Math.max(1, Math.floor((h + 4) / 27)), cols = Math.min(Math.floor((w - 16) / 72), Math.ceil(rows.length / fit));
    const list = rows.slice().sort((a, b) => (v(b) ?? -1) - (v(a) ?? -1)), nr = Math.ceil(list.length / cols);
    const ch = Math.max(20, Math.min(32, (h - (nr - 1) * 4) / nr));   // 칩을 판 높이에 맞춰 키운다(18곳뿐이라)
    body.innerHTML = `<div class="nwg avl" style="--cols:${cols};--nh:${ch.toFixed(1)}px">` + list.map(r =>
        `<div class="nw av-c${cls(r)}" data-s="${r.sigun}" style="--c:${col(v(r))}" title="${tip(r)}"><span class="nm">${r.sigun}</span><b>${fmtAvg(v(r))}</b></div>`).join("") + `</div>`;
  } else {
    const rh = (h - 3 * 5) / 4;               // 타일 한 줄 높이 — 낮으면 이름 · 값을 한 줄로
    body.innerHTML = `<div class="avm${rh < 50 ? " sm" : ""}" style="--rh:${rh.toFixed(1)}px">` + rows.map(r => {
      const [c, w] = AVG_GEO[r.sigun] || [5, 0];
      return `<div class="av${cls(r)}" data-s="${r.sigun}" style="--c:${col(v(r))};grid-column:${c + 1};grid-row:${w + 1}" title="${tip(r)}">`
        + `<span class="nm">${r.sigun}</span><b>${fmtAvg(v(r))}</b><small>최대 ${fmtAvg(r.max == null ? null : r.max * fac)}</small></div>`;
    }).join("") + `<div class="avs" style="--c:${col(gm)}"><span>경남 평균</span><b>${fmtAvg(gm)}<i>㎜</i></b><small>비 온 시군 ${wet}/${rows.length}</small></div></div>`;
  }
  rowEvents(body);
}
/* 빈자리 — 판을 8px 칸으로 나눠 경남 땅(이웃 부산 · 울산 · 바다는 빈자리로 친다)과 못 가는 곳(범례 · 재생 막대 · 제목 · 도구 · 오른쪽 패널)을 칠한다.
   ⚠️ 처음에는 지도 빈자리 오른쪽 아래에 붙였더니 1920×1080 에서 거제를 덮었다(10-24).
   평소에는 글자만 보이니 바닷가에 살짝(rim) 걸치는 것은 싸게 친다(사용자 12-26: 왼쪽 여백 없이 더 당겨라, 지도와 살짝 겹쳐도 된다). 시군 이름은 덮지 않는다.
   지도 틀 · 패널 · 범례가 그대로면 다시 재지 않는다 */
let SW_GRID = null, SW_AUTO = null;
function swGrid() {
  const C = 8, st = $("stage").getBoundingClientRect(), m = MT, k = V.k || 1;
  const at = id => { const el = $(id); if (!el || el.hidden || !el.offsetWidth) return null; const q = el.getBoundingClientRect(); return [q.left - st.left, q.top - st.top, q.right - st.left, q.bottom - st.top]; };
  const tide = OV.has("tide") ? (TID?.rows || []).filter(s => s.x != null) : [];
  const stops = ["legend", "play", "lefttop", "tools", "testrib"].map(at), al = at("ly-alerts");
  if (al) stops.push([al[0], al[1], al[2], V.H]);          // 특보 판은 특보가 늘면 아래로 길어진다 — 그 밑줄은 처음부터 비워 둔다
  if (snowOn() && (SNOW.stations || []).some(s => s.sd > 0 || snowV(s) > 0)) stops.push([0, 0, V.W, 84 * k]);      // 적설 목록이 앉는 맨 윗줄
  const key = [V.W, V.H, V.s.toFixed(3), V.ox | 0, V.oy | 0, m.sc.toFixed(3), m.tx | 0, m.ty | 0, tlOn, SET.panel, tide.length, ...stops.map(q => q && q.map(v => v >> 3))].join("|");
  if (SW_GRID?.key === key) return SW_GRID;
  const nx = Math.ceil(V.W / C), ny = Math.ceil(V.H / C), cv = document.createElement("canvas"); cv.width = nx; cv.height = ny;
  const ctx = cv.getContext("2d"), g = { s: V.s, ox: V.ox, oy: V.oy };
  const path = d3.geoPath(d3.geoTransform({ point(x, y) {
    this.stream.point(((g.ox + (x - V.X0) * g.s) * m.sc + m.tx) / C, ((g.oy + (V.Y1 - y) * g.s) * m.sc + m.ty) / C); } }), ctx);
  ctx.beginPath();
  for (const ft of FEAT) if (ft.properties.kind !== "nb") path(ft);
  ctx.fill();
  const px = ctx.getImageData(0, 0, nx, ny).data, land = new Uint8Array(nx * ny), cost = new Float64Array(nx * ny), stop = new Float64Array(nx * ny);
  for (let i = 0; i < nx * ny; i++) cost[i] = land[i] = px[i * 4 + 3] > 60 ? 1 : 0;
  const rim = Math.round(3 * k);                           // 바닷가에서 24px 까지
  for (let d = 0, q = land; d < rim; d++) {                // 한 겹씩 깎으며 — 깎인 칸은 싸게
    const z = q.slice();
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
      const p = j * nx + i;
      if (q[p] && (!q[p - 1] || !q[p + 1] || !q[p - nx] || !q[p + nx])) { z[p] = 0; cost[p] = 0.2; }
    }
    q = z;
  }
  const fill = (a, v, x0, y0, x1, y1) => {
    for (let j = Math.max(0, Math.floor(y0 / C)); j < Math.min(ny, Math.ceil(y1 / C)); j++) for (let i = Math.max(0, Math.floor(x0 / C)); i < Math.min(nx, Math.ceil(x1 / C)); i++) a[j * nx + i] = v;
  };
  const put = (b, v, q) => fill(cost, v, b.x0 * m.sc + m.tx - q, b.y0 * m.sc + m.ty - q, b.x1 * m.sc + m.tx + q, b.y1 * m.sc + m.ty + q);
  for (const s of tide) { const b = tdBox(s, true), c = (b.x0 + b.x1) / 2; put({ ...b, x0: c - 1, x1: c + 1 }, 9, 8); }    // 조위 상자는 옆으로 비킬 수 있다 — 가운데(관측소)만 피한다
  for (const b of NAMEBOX) put(b, 3, 12 * k);              // 글자 뒤 바탕이 번지는 만큼 더
  for (const q of stops) if (q) fill(stop, 1, q[0] - 6, q[1] - 6, q[2] + 6, q[3] + 6);
  if (tlOn) fill(stop, 1, V.W - tlWidth() - 6, 0, V.W, V.H);  // 오른쪽 패널(카드 · 타임라인)
  const acc = a => {                                       // 누적 합 — 칸 크기 창을 미끄러뜨린다
    const S = new Float64Array((nx + 1) * (ny + 1));
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++)
      S[(j + 1) * (nx + 1) + i + 1] = a[j * nx + i] + S[j * (nx + 1) + i + 1] + S[(j + 1) * (nx + 1) + i] - S[j * (nx + 1) + i];
    return (i0, j0, i1, j1) => S[j1 * (nx + 1) + i1] - S[j0 * (nx + 1) + i1] - S[j1 * (nx + 1) + i0] + S[j0 * (nx + 1) + i0];
  };
  return (SW_GRID = { key, C, nx, ny, rim, land, name: cost, landSum: acc(cost), stopSum: acc(stop) });
}
/* 너비 w · 내용 높이 h 인 칸이 땅을 가장 적게 덮는 자리 — 못 가는 곳은 칸 전체로, 땅은 글자가 놓이는 곳(내용과 그 위 작은 제목)만으로 셈한다. 같으면 지도 위쪽 오른편에 가까운 쪽 */
function swFit(G, w, h, e, pad) {
  const { C, nx, ny } = G, A = mapArea(), D = Math.hypot(V.W, V.H), H = e.top + h + e.foot;
  const cw = Math.ceil(w / C), ch = Math.ceil(H / C), a = Math.floor(pad / C), t = Math.floor((e.top - 20 * (V.k || 1)) / C), b = Math.min(ch, Math.ceil((e.top + h) / C));
  const free = 4 + 0.2 * G.rim * (b - t);                  // 작은 섬 몇 칸 · 한쪽이 바닷가에 rim 만큼 걸치는 것까지는 없는 셈
  let best = null;
  for (let j = 1; j + ch <= ny - 1; j++) for (let i = 1; i + cw <= nx - 1; i++) {
    const sum = G.landSum(i + a, j + t, i + cw - a, j + b), over = Math.max(0, sum - free) + 1e4 * G.stopSum(i, j, i + cw, j + ch);
    const score = over + 0.02 * sum + Math.hypot(i * C + w / 2 - A.x1, j * C + H / 2 - A.y0) / D;
    if (!best || score < best.score) best = { x: i * C, y: j * C, over, score };
  }
  return best;
}
/* 내용 칸의 왼쪽 끝을 얼마나 더 당길 수 있나(px, max 까지) — 어느 줄에서도 땅에 40px 넘게 걸치지 않고, 시군 이름 · 범례 · 단추에 닿지 않을 만큼 */
function swReach(x0, x1, y0, y1, max) {
  const G = swGrid(), { C, nx, ny } = G, j0 = Math.max(0, Math.floor(y0 / C)), j1 = Math.min(ny, Math.ceil(y1 / C)), i1 = Math.min(nx, Math.ceil(x1 / C)), lim = 5 * (V.k || 1);
  let got = 0;
  for (let r = C; r <= max; r += C) {
    const i0 = Math.floor((x0 - r) / C);
    if (i0 < 1 || G.stopSum(i0, j0, i1, j1)) break;
    let ok = true;
    for (let j = j0; j < j1 && ok; j++) { let n = 0; for (let i = i0; i < i1; i++) { const p = j * nx + i; if (G.name[p] === 3) n = 99; n += G.land[p]; } ok = n <= lim; }
    if (!ok) break;
    got = r;
  }
  return got;
}
const swRight = () => (tlOn ? V.W - tlWidth() : V.W) - 8;     // 오른쪽 패널 밑으로 들어가지 않게
/* 칸이 내려갈 수 있는 끝 — 재생 막대가 밑에 걸리면 그 위까지(막대를 가리지 않게), 아니면 판 아래 끝. y = 적어도 이만큼은 내려가야 한다 */
function swLow(x0, x1, y) {
  const p = $("play"), st = $("stage").getBoundingClientRect();
  if (!p.hidden && p.offsetWidth) { const q = p.getBoundingClientRect(), t = q.top - st.top - 8; if (t >= y && q.left - st.left - 8 < x1 && q.right - st.left + 8 > x0) return t; }
  return V.H - 8;
}
/* 꼴 · 크기를 입히고, 내용 칸 위(접힌 메뉴)와 밑(여백)의 높이를 돌려준다 */
function swSet(g) {
  const box = $("sw"), bx = $("sw-bx"), K = (V.k || 1) * g.s;
  SW_G = g;
  box.classList.toggle("tall", g.tall);
  if (g.s === 1) box.style.removeProperty("--k"); else box.style.setProperty("--k", K.toFixed(4));
  box.style.width = `${(g.w * K).toFixed(1)}px`; bx.style.height = `${(g.h * K).toFixed(1)}px`;
  return { top: bx.offsetTop + 1, foot: box.offsetHeight - bx.offsetTop - bx.offsetHeight - 1 };
}
/* 사람이 놓은 칸 — 아래가 모자라면 내용 높이를 줄인다(위 끝은 그대로). 크기를 손댄 적이 없고 오른쪽 끝에 붙여 뒀으면 왼쪽으로 넓힌다 */
function swUser() {
  const P = SWPOS, s = Math.max(SW_MIN.s, Math.min(SW_SMAX, +P.s || 1)), K = (V.k || 1) * s, xr = swRight();
  let w = Math.min(Math.max(SW_MIN.w, +P.w || swBase(P.tall)), (xr - 8) / K), h = Math.max(SW_MIN.h, +P.h || SW_FULL);
  const tall = w < SW_WIDE, e = swSet({ tall, w, h, s });
  let x = Math.max(8, Math.min(xr - w * K, P.x * V.W)), y = Math.max(8, isFinite(P.t) ? P.t * V.H : V.H * (1 - P.b) - e.top - SW_FULL * K - e.foot);
  const low = swLow(x, x + w * K, y + e.top + SW_MIN.h * K + e.foot) - e.foot;
  y = Math.max(8, Math.min(y, low - e.top - SW_MIN.h * K));
  h = Math.max(SW_MIN.h, Math.min(h, (low - y - e.top) / K));
  if (!P.w && tall && FEAT && xr - x - w * K < 24) { const r = swReach(x + 11 * K, x + (w - 11) * K, y + e.top, y + e.top + h * K, Math.min((SW_REACH - w) * K, x - 8)); x -= r; w += r / K; }
  return { tall, w, h, s, x, y };
}
/* 스스로 찾은 칸 — 넓은 꼴(430)과 세로로 길쭉한 꼴(262)을 10 · 8 · 6 · 5 · 4 줄 높이로 재 보고: 땅을 덜 덮는 것 → 줄이 많은 것 → 길쭉한 것(빈자리가 위아래로 길다는 말).
   판이 작아(윈도 배율 125 · 150%) 땅을 덮거나 여섯 줄이 안 들어가면 글자를 0.9 · 0.8 배로 줄여 본다 — 덮은 것이 8칸(22px 네모) 안쪽이면 안 덮은 셈 */
function swAuto() {
  const k = V.k || 1, G = swGrid(), forms = s => [true, false].map(tall => ({ tall, s, w: swBase(tall), e: swSet({ tall, w: swBase(tall), h: SW_FULL, s }) })), full = forms(1);
  const key = [G.key, ...full.map(f => `${f.e.top},${f.e.foot}`)].join("|");
  if (SW_AUTO?.key === key) return SW_AUTO;
  let best = null;
  for (const s of [1, 0.9, 0.8]) {
    let b = null;
    for (const { tall, w, e } of s === 1 ? full : forms(s)) for (const n of [10, 8, 6, 5, 4]) {
      const h = n * 30 + 24, f = swFit(G, w * k * s, h * k * s, e, 11 * k * s);
      if (f && (!b || f.over < b.over || (f.over === b.over && (n > b.n || (n === b.n && tall && !b.tall))))) b = { key, tall, n, w, h, s, e, ...f };
    }
    if (b && (!best || b.over < best.over - 8 || (b.over < 8 && b.n > best.n))) best = b;
    if (best && best.over < 8 && best.n >= 6) break;
  }
  if (best?.tall) {
    const { x, y, w, h, e } = best, K = k * best.s, r = swReach(x + 11 * K, x + (w - 11) * K, y + e.top, y + e.top + h * K, Math.min((SW_REACH - w) * K, x - 8));
    best.x -= r; best.w += r / K;
  }
  return (SW_AUTO = best);
}
/* 지금 칸. 잴 수 없으면 null — 판 크기 0(숨은 창으로 열림, 잡히면 relayout 이 다시 부른다) · 시군 확대 중(감춰져 있다, 경남 전체로 돌아오면 잰다) */
const swGeom = () => (!V?.W || !V.H || !FEAT || CAM || ZA ? null : SWPOS ? swUser() : swAuto());
function swPut(g) {
  const box = $("sw"), bx = $("sw-bx"), x = Math.round(g.x), y = Math.round(g.y);
  box.querySelector(".sw-sh").textContent = g.tall ? "⇔" : "⇕";
  box.style.left = x + "px"; box.style.top = y + "px";
  swFrame();
  // 지도 글자 · 그림이 비킬 곳 — 내용이 가장 길 때의 칸과 그 위 작은 제목(탭이 돌아도 그대로)
  SW_OB = [x, y + bx.offsetTop - 20 * swK(), x + box.offsetWidth, y + box.offsetHeight].map(Math.round);
  const at = SW_OB.join() + swTxt();
  if (at !== SW_AT) { SW_AT = at; marksLate(); }
}
/* 지도 틀 · 패널 · 재생 막대가 바뀌었다 — 크기가 달라지면 내용도 다시 그린다 */
function placeSw() {
  if ($("sw").hidden || $("sw").classList.contains("drag")) return;
  const o = SW_G, g = swGeom();
  if (!g) return;
  swSet(g);
  if (g.tall !== o.tall || g.s !== o.s || Math.abs(g.w - o.w) > 0.5 || Math.abs(g.h - o.h) > 0.5) renderSw(); else swPut(g);
}
{
  const box = $("sw"), hd = box.querySelector(".sw-h");
  box.querySelector(".sw-tabs").onclick = ev => {
    const b = ev.target.closest("[data-m]");
    if (!b) return;
    SW_PICK = b.dataset.m === "fc";                       // 예측을 직접 눌렀으면 비 예측이 없어도 예측을 보인다
    if (b.dataset.m !== swMode()) setSw(b.dataset.m);
    else { if (swRotOn()) swRotate(true); renderSw(); }  // 같은 탭이어도 돌리는 중이면 그 탭부터 다시
  };
  box.querySelector(".sw-rot").onclick = () => setSwOpt("sea_rot", swRotOn() ? 0 : 20);
  // 오른쪽 클릭 — 모양 · 돌리기 간격 · 예측 상위 시군당 곳 수. 열려 있는 동안 메뉴를 접지 않는다(.ctx)
  box.addEventListener("contextmenu", ev => {
    ev.preventDefault(); ev.stopPropagation();
    const pop = $("sw-ctx"), rot = +SET.sea_rot || 0, per = +SET.sea_per === 2 ? 2 : 1;
    pop.innerHTML = `<div class="g">모양</div>`
      + [["text", "글자만 — 마우스를 올리면 판"], ["box", "판 — 테두리 · 바탕이 늘 보인다"]].map(([v, l]) => `<button data-look="${v}" class="${swTxt() === (v === "text") ? "on" : ""}">${l}</button>`).join("")
      + `<div class="sep"></div><div class="g">돌리기 — 예측 상위 → 지금 오는 비 → 시군 평균 → 특보(있을 때)</div>`
      + [[0, "끔 — 고른 탭 그대로"], [10, "10초"], [15, "15초"], [20, "20초"], [30, "30초"], [60, "1분"]].map(([v, l]) => `<button data-rot="${v}" class="${rot === v ? "on" : ""}">${l}</button>`).join("")
      + `<div class="sep"></div><div class="g">예측 상위</div>`
      + [[1, "시군당 1곳"], [2, "시군당 2곳 — 읍면동 둘"]].map(([v, l]) => `<button data-per="${v}" class="${per === v ? "on" : ""}">${l}</button>`).join("")
      + `<div class="sep"></div><div class="g">자리 · 크기</div><button data-auto="1" class="${SWPOS ? "" : "on"}">저절로 — 빈자리를 스스로 찾는다</button>`;
    const rc = $("stage").getBoundingClientRect(), k = V?.k || 1;
    pop.hidden = false; box.classList.add("ctx");
    const pw = pop.offsetWidth * k, ph = pop.offsetHeight * k;
    pop.style.left = Math.max(4, Math.min(ev.clientX - rc.left, rc.width - pw - 8)) / k + "px";
    pop.style.top = Math.max(4, Math.min(ev.clientY - rc.top - ph / 2, rc.height - ph - 8)) / k + "px";
    void pop.offsetWidth; pop.classList.add("open");
    for (const b of pop.querySelectorAll("button")) b.onclick = e => {
      e.stopPropagation(); swCtxOff();
      if (b.dataset.auto) auto();
      else if (b.dataset.look) setSwOpt("sea_look", b.dataset.look);
      else if (b.dataset.rot != null) setSwOpt("sea_rot", +b.dataset.rot); else setSwOpt("sea_per", +b.dataset.per);
    };
  });
  document.addEventListener("pointerdown", ev => { if (!$("sw-ctx").hidden && !ev.target.closest?.("#sw-ctx")) swCtxOff(); });
  box.querySelector(".sw-x").onclick = () => setSw("off");
  const auto = () => { SWPOS = SW_AUTO = null; swKeep(); renderSw(); };
  /* 끌기 — 손을 따라 그 자리 · 그 크기로 다시 그리고(내용이 바로 따라 바뀐다), 놓으면 기억한다. 3px 안쪽은 누른 것으로 친다.
     to(dx, dy, 처음) → 새 SWPOS. 처음 = { ...칸, L · T · W · H: 처음 자리와 크기(px), K } */
  const grab = (el, cls, to) => el.addEventListener("pointerdown", ev => {
    if (ev.button !== 0 || ev.target.closest("button, [data-s]")) return;     // 단추 · 시군 줄(누르면 그 시군)
    ev.preventDefault(); el.setPointerCapture(ev.pointerId); box.classList.add("ctx", cls);
    const x0 = ev.clientX, y0 = ev.clientY, was = SWPOS, o = { ...SW_G, L: box.offsetLeft, T: box.offsetTop, W: box.offsetWidth, H: box.offsetHeight, K: swK(), h0: was?.h, foot: box.offsetHeight - $("sw-bx").offsetHeight };
    let last = null, raf = 0;
    const run = () => { raf = 0; SWPOS = to(last.clientX - x0, last.clientY - y0, o); renderSw(); };
    const mv = e => { if (!last && Math.hypot(e.clientX - x0, e.clientY - y0) < 3) return; last = e; raf = raf || requestAnimationFrame(run); };
    const up = () => {
      el.removeEventListener("pointermove", mv); el.removeEventListener("lostpointercapture", up);
      cancelAnimationFrame(raf); if (last) run();
      box.classList.remove("ctx", cls);
      if (last) { SWPOS = { ...SWPOS, x: box.offsetLeft / V.W, t: box.offsetTop / V.H }; swKeep(); }     // 판 밖으로 끌었으면 멈춘 자리로
    };
    el.addEventListener("pointermove", mv); el.addEventListener("lostpointercapture", up);      // 뗌 · 취소 · 떼는 것을 놓침(창 밖) 모두 이것으로 온다 — 위젯이 마우스에 붙어 다니지 않게
  });
  const pos = (o, x, y, w, h, s = o.s) => ({ x: x / V.W, t: y / V.H, tall: w < SW_WIDE, w: Math.round(w), ...(h ? { h: Math.round(h) } : {}), ...(s !== 1 ? { s: +s.toFixed(3) } : {}) });
  // 자리만 — 메뉴 줄 · 범례 줄 · 글 · 판의 빈 곳 어디를 잡아도. 줄 수는 자리에 맞춰 다시 찬다(높이를 정해 두지 않았으면)
  for (const el of [hd, $("sw-lg"), $("sw-b"), box.querySelector(".sw-f")]) grab(el, "drag", (dx, dy, o) => pos(o, o.L + dx, o.T + dy, o.w, o.h0));
  /* 크기 — 옆 · 아래 변은 너비 · 높이만, 두 모서리는 글자까지 통째로 */
  const room = o => (swLow(o.L, o.L + o.W, o.T + o.foot + SW_MIN.h * o.K) - o.T - o.foot + 1) / o.K;
  const edge = {
    l: (dx, dy, o) => { const w = Math.max(SW_MIN.w, Math.min((o.L + o.W - 8) / o.K, o.w - dx / o.K)); return pos(o, o.L + o.W - w * o.K, o.T, w, o.h0); },
    r: (dx, dy, o) => pos(o, o.L, o.T, Math.max(SW_MIN.w, Math.min((swRight() - o.L) / o.K, o.w + dx / o.K)), o.h0),
    b: (dx, dy, o) => pos(o, o.L, o.T, o.w, Math.max(SW_MIN.h, Math.min(room(o), o.h + dy / o.K))),
  };
  const corner = left => (dx, dy, o) => {
    const wide = (left ? o.L + o.W - 8 : swRight() - o.L) / o.W, tall = (swLow(o.L, o.L + o.W, o.T + o.foot + SW_MIN.h * o.K) - o.T) / o.H;
    const r = ((o.W + (left ? -dx : dx)) * o.W + (o.H + dy) * o.H) / (o.W * o.W + o.H * o.H), s = Math.max(SW_MIN.s, Math.min(SW_SMAX, o.s * Math.min(r, wide, tall)));
    return pos(o, left ? o.L + o.W * (1 - s / o.s) : o.L, o.T, o.w, o.h, s);
  };
  edge.bl = corner(true); edge.br = corner(false);
  for (const z of box.querySelectorAll(".sw-rz")) grab(z, "size", edge[z.dataset.e]);
  // 꼴 바꾸기 — 오른쪽 끝에 붙어 있으면 그 끝을 두고 왼쪽으로 넓어진다
  box.querySelector(".sw-sh").onclick = () => {
    const K = swK(), w = SW_G.tall ? swBase(false) : SW_REACH, R = box.offsetLeft + box.offsetWidth, x = swRight() - R < 24 ? R - w * K : box.offsetLeft;
    SWPOS = { ...pos(SW_G, x, box.offsetTop, w, SWPOS?.h) }; swKeep(); renderSw();
  };
  hd.addEventListener("dblclick", ev => { if (!ev.target.closest("button")) auto(); });
}

const alLand = () => (ALERTS?.land || []).filter(g => !selOn() || (g.regs || []).some(r => isSel(r[0])));
const alSea = () => (selOn() ? [] : ALERTS?.sea || []);      // 바다 특보는 시군에 붙지 않는다
/* 특보 한 벌 — 발효 중(센 것부터) → 예비 → 발효 예정. 왼쪽 특보 줄과 바다 위젯이 같이 쓴다.
   { k: on · pre · later, lv, name, tg: 바다 · 예정, where: 어디(HTML, 관제순 · 세부구역은 윗첨자), when: 발효 예상, sigs: 시군들, n: [시군 수, 특보구역 수] }.
   예비 · 예정은 이름과 발효 시각이 같은 것끼리 한 줄 — ⚠️ 구역마다 한 줄이면 한파주의보 예정이 열 줄 넘게 늘어섰다(10-27) */
/* [시군 수, 특보구역 수] — 나뉜 군은 구역마다 하나(산청 전체 = 3), 바다는 해역마다 하나 */
function alCount(land, sea) {
  const z = new Set(land.flatMap(([s, sub]) => (!SUBZ[s] ? [s] : SUBZ[s].includes(sub) ? [s + sub] : SUBZ[s].map(x => s + x))));
  return [new Set(land.map(r => r[0])).size, z.size + new Set(sea).size];
}
function alRows() {
  const cut = (list, n) => list.slice(0, n).join(" · ") + (list.length > n ? ` 외 ${list.length - n}` : "");
  const row = (k, lv, name, tg, land, sea, when = "") => ({ k, lv, name, tg, when, where: [regsHtml(land), cut([...new Set(sea)], 4)].filter(Boolean).join(" · "),
    sigs: ORDER_GN().filter(s => land.some(r => r[0] === s)).join(","), n: alCount(land, sea) });
  const out = [...alLand().map(g => row("on", g.lv, g.name, "", g.regs || [], [])), ...alSea().map(g => row("on", g.lv, g.name, "바다", [], (g.regions || []).map(seaShort)))]
    .sort((a, b) => LVRANK[b.lv] - LVRANK[a.lv]);
  const by = (kind, f) => {
    const m = {};
    for (const p of ALERTS.pending.filter(x => x.kind === kind)) placeOf(p, m[`${p.name}|${p[f] || ""}`] ||= { land: [], sea: [] });
    return Object.entries(m).map(([k, a]) => [...k.split("|"), a]);
  };
  // 예비특보(태풍 · 호우 …) — 머리 밑 체크(서버 설정 al_pre, 화면 모두 같이)로 숨길 수 있다
  if (SET.al_pre !== false) for (const [name, when, a] of by("pre", "when")) out.push(row("pre", "pre", name, "", a.land, a.sea, when));
  const today = String(NOWD().getDate()).padStart(2, "0");
  for (const [name, ef, a] of by("later", "tmef")) {
    const hm = `${ef.slice(8, 10)}:${ef.slice(10, 12)}`;
    out.push(row("later", "pre", name, "예정", a.land, a.sea, ef.length >= 12 ? `${ef.slice(6, 8) === today ? "" : `${+ef.slice(6, 8)}일 `}${hm} 발효` : ""));
  }
  return out;
}
/* 지도 범례 맨 밑(결측 · 비 없음 줄이 있던 자리, 12-26) — 지도에 있는 것만 한 줄씩 세로로(27-01-01, 범례가 넓어지지 않게): 테두리(등급) · 구름(지금 눈). 종류 그림은 왼쪽 특보 줄과 위젯이 이름과 함께 보여 준다 */
function markKeys() {
  const al = OV.has("alerts") && ALERTS && !ALERTS.err ? new Set(ALERTS.land.map(g => g.lv)) : new Set(), sn = new Set(FEAT ? ORDER_GN().map(s => snowFall(s)) : []);
  const row = (tip, svg, t, at = "") => `<div title="${tip}"${at}>${svg}${t}</div>`;
  return (al.size ? ["watch", "warn", ...(al.has("severe") ? ["severe"] : [])].map(l => row("이름 옆 그림의 테두리와 시군 둘레 선 = 특보 등급. 그림 = 특보 종류", WX.ring(l), LVNAME[l])).join("") : "")
    + (sn.has("snow") || sn.has("mix") ? [["지금눈", "눈"], ["지금눈비", "비/눈"]].map(([k, t]) => row(`테두리 없는 구름 = 지금 내리는 눈 · 비/눈(동네예보 실황). 색은 비와 같은 강수량 색. 오른쪽 클릭 — 지도의 눈 그림을 ${SNOW_ICON ? "숨긴다" : "다시 보인다"}`, WX.badge(k), t + (SNOW_ICON ? "" : "<small>숨김</small>"), ` data-sni${SNOW_ICON ? "" : ' class="off"'}`)).join("") : "");
}
/* 특보를 확인한 시각 — 1분마다 묻는다. 30분 넘게 못 물었으면 '12.26. 17:18 · 26시간 전'(산출 · 테스트는 따지지 않는다) */
const alAt = () => (ALERTS?.calc ? { old: false, t: ALERTS.base ? String(ALERTS.base).slice(11, 16) : "—" } : dataAt(ALERTS?.base));
/* 특보가 하나도 없을 때의 말 — 못 받은 것과 가른다 */
function alNone(base) {
  const d = dataAt(base);
  return !base && !test ? "특보 자료 없음 — 아직 못 받았다" : d.old ? `${d.at}까지는 발효 중인 특보 없음 — 그 뒤는 못 받았다` : "발효 중인 특보 없음";
}
function renderAlertLegend() {
  const box = $("ly-alerts");
  if (!OV.has("alerts")) { box.hidden = true; return; }
  box.hidden = !alShown();
  if (box.hidden) { renderLyIcons(); return; }
  if (!ALERTS) { box.innerHTML = `<div class="hd2"><b>기상특보</b><span>읽는 중…</span></div>`; return; }
  if (ALERTS.err) { box.innerHTML = `<div class="hd2"><b>기상특보</b></div><div class="al-none">불러오지 못했다 — ${ALERTS.err}</div>`; renderLyIcons(); return; }
  // 얇은 세로 줄 — 한 특보가 두 줄: 그림 · 이름(등급 색) / 어디(작게)
  const preOn = SET.al_pre !== false, nPre = new Set(ALERTS.pending.filter(x => x.kind === "pre").map(p => `${p.name}|${p.when}`)).size;
  const rows = alRows().filter(r => !selOn() || r.sigs.split(",").some(isSel)).map(r => `<div class="al${r.lv === "pre" ? " pre" : ""}"${r.sigs ? ` data-s="${r.sigs}"` : ""}>`
    + `<b style="color:var(--at-${r.lv})">${WX.badge(r.name, r.lv)}<span>${r.name}${r.k === "pre" ? " 예비특보" : ""}${r.tg ? ` <span class="tg">${r.tg}</span>` : ""}</span></b>`
    + `<span class="where">${r.when ? `<i>${r.when}</i><br>` : ""}${r.where}</span></div>`);
  const at = alAt(), bt = at.t;
  box.classList.toggle("old", at.old);
  const nKind = alLand().length + alSea().length;
  // 평소엔 아이콘만(지도 북서쪽 함양·거창을 가리지 않게). 아이콘이나 머리를 누르면 닫힌다
  TIPS.set("al-now", (ALERTS.calc
      ? `<b>산출 특보</b> — 실제 발표가 아니다. 격자 3시간 · 12시간 합에 호우 기준(주의보 60 · 110 / 경보 90 · 180㎜)을
         적용해 계산했다. 특보 이력 API 가 이 키로 막혀(403) 그때 발표 내역을 담지 못했다.`
      : `<b>기상특보</b> — 기상청 발효 중 특보(1분마다 다시 읽는다, 조회 ${bt}). 예비특보(태풍 · 호우 …)와 발효 예정은 지도에 긋지 않고
         여기에만 — 발효 예상 날짜 · 시간대와 함께.`)
    + `<br>지도 왼쪽 빈자리에 얇게 세로로 — 펼쳐 두면 지도가 그 오른쪽으로 비켜 선다. 특보 아이콘(또는 이 머리)을 누르면 접힌다.`);
  box.innerHTML = `<div class="hd2" id="al-hd" title="끌어서 옮기기(이 화면에 기억, 두 번 누르면 제자리) · ✕ 접기 — 지도가 다시 넓어진다"><b>기상특보${ALERTS.calc ? " · 산출" : ""}</b><i class="inf" data-tip="al-now">i</i>${ALERTS.calc ? "" : '<button type="button" id="al-snd"></button><button type="button" id="al-mov" class="als"></button>'}<i class="fd" title="접기">✕</i></div>`
    + `<div class="hd3">` + (at.old ? `<span class="oldt">조회 ${at.at}<br>${at.ago}${nKind ? ` · ${nKind}종` : ""}</span>`
      : `<span>${nKind ? `${nKind}종 · ` : ""}${test ? "테스트 · " : ""}${ALERTS.calc ? "" : "조회 "}${bt}</span>`)
    + (ALERTS.calc ? "" : `<label class="alp" title="예비특보(태풍 · 호우 …) 보이기 — 끄면 발효 중 · 발효 예정만(화면 모두 같이)"><input type="checkbox" id="al-pre"${preOn ? " checked" : ""}>예비${nPre ? ` ${nPre}` : ""}</label>`) + `</div>`
    + (rows.length ? rows.join("") : `<div class="al-none">${ALERTS.calc ? "호우 기준을 넘은 시군 없음" : alNone(ALERTS.base)}</div>`);
  $("al-hd").querySelector(".fd").onclick = ev => { ev.stopPropagation(); setAlOpen(false); };
  if ($("al-snd")) { beepIcon(); $("al-snd").onclick = ev => { if (ev.detail) ev.currentTarget.blur(); setPing(null, PING_SND ? 0 : 2); if (PING_SND) alertBeep(); }; }
  if ($("al-mov")) { moveIcon(); $("al-mov").onclick = ev => { if (ev.detail) ev.currentTarget.blur(); setWxMove(!WX.moving()); }; }
  if ($("al-pre")) $("al-pre").onchange = ev => { SET.al_pre = ev.target.checked; saveSetting({ al_pre: SET.al_pre }); renderAlertLegend(); swAlertsNew(); };
  for (const r of box.querySelectorAll(".al[data-s]")) {
    const first = r.dataset.s.split(",")[0];
    r.onmouseenter = () => highlight(first);
    r.onmouseleave = () => highlight(null);
  }
  renderLyIcons();
}

/* ── 관측소(점) — 격자와 **같은 시각**의 실측. 레이어 '관측소'(S) ─────────────────
   ⚠️ 격자(면)는 관측소 사이를 메운 분석값이라 관측소 자리에서도 값이 다르다(봉우리가 깎인다).
      점의 속을 지도와 같은 색 단계로 칠해 둘레 칸과 견주게 한다. 값 글자는 빈자리에만 단다.
   ⚠️ 값이 없는 것을 셋으로 가른다: 0(속 빈 마름모) · 기상청 결측(×) · 그 시각 값을 못 받음(점선).
   위치는 data/geo/stations.json(tools/build_stations.py) — 화면은 기상청을 부르지 않는다. */
let SITES = null, SITEBY = new Map();
let STN = null, STN_SEQ = 0, STN_R = 6, LABELBOX = [];
// 고른 시군 — 오른쪽 패널이 그 시군 읍면동·지점으로 바뀐다. Ctrl(⌘)+클릭으로 더해 비교한다.
// 예전 3곳까지 — 넷 이상 비교하고 싶다는 말에 경남 전부(18)로 풀었다(10-24). 이름이 길어지면 '함양·거창 외 3'
let SELS = [];
const SEL_MAX = 18;
const selOn = () => SELS.length > 0;
const selHas = s => !selOn() || SELS.includes(s);           // 고른 시군이 없으면 다 — 왼쪽 아이콘 · 목록이 함께 걸러진다
const isSel = s => SELS.includes(s);
const selQ = () => SELS.join(",");                // API 에 넘길 때
const selName = () => SELS.length > 3 ? `${SELS.slice(0, 2).join("·")} 외 ${SELS.length - 2}` : SELS.join("·");   // 화면에 적을 때
const multi = () => SELS.length > 1;
let ACC_BASIS = "aws";                   // 누적 카드 기준: aws(관측소 다우지점) | grid(격자 누적 최대 칸)
const STNC = new Map();
const isFcst = k => k === "vsrt" || k.startsWith("shrt");
async function stnFetch(key, tm) {
  const p = new URLSearchParams({ layer: key });
  if (tm) p.set("tm", tm);
  if (test) p.set("test", "1");
  if (CASE) p.set("case", CASE);
  accParams(p, key);
  const ck = p.toString();
  if (STNC.has(ck)) return STNC.get(ck);
  let j;
  try { j = await getJson(`/api/grid/stations?${p}`); }
  catch (e) { return { err: e.message, layer: key }; }
  // 아직 못 받은 시각(none)은 기억하지 않는다 — 수집기가 곧 채운다
  if (j.status !== "none") {
    if (STNC.size > 400) STNC.delete(STNC.keys().next().value);
    STNC.set(ck, j);
  }
  return j;
}
function loadStations() {
  if (!OV.has("stations")) { STN = null; drawStations(); renderStnLegend(); return; }
  const key = layerKey(), tm = isFcst(kind) ? null : CUR?.tm;
  const my = ++STN_SEQ;
  const done = j => { if (my !== STN_SEQ) return; STN = j; drawStations(); renderStnLegend(); };
  const p = new URLSearchParams({ layer: key });
  if (tm) p.set("tm", tm);
  if (test) p.set("test", "1");
  if (CASE) p.set("case", CASE);
  const hit = STNC.get(p.toString());
  if (hit) done(hit);                    // 기억해 둔 시각은 같은 틱에 — 재생할 때 격자와 함께 넘어간다
  else stnFetch(key, tm).then(done);
}
/* 지금 그리는 격자와 같은 층·시각의 관측소 값인가 — 아니면 그리지 않는다(어긋난 시각을 나란히 두지 않는다) */
function stnFresh() {
  return !!STN && !STN.err && STN.layer === layerKey() && (STN.status === "forecast" || STN.tm === CUR?.tm);
}
function drawStations() {
  drawRiver();                           // 하천 · 댐 · 보도 같은 때에 다시 그린다(크기 · 시군 선택 · 확대가 바뀔 때)
  const g = $("stns");
  if (!g) return;
  if (!OV.has("stations") || !V || !V.s || !stnFresh()) { g.innerHTML = ""; drawEmdNames(LABELBOX); return; }
  const steps = stepsOf(kind), css = colsOf(kind), fac = factor(), fc = STN.status === "forecast";
  const r = STN_R = Math.max(4.5, Math.min(12, V.u * 1.05));
  const fs = Math.max(11, Math.min(26, V.u * 3.1));
  const val = s => s.v * fac;
  const has = s => !fc && (s.q === "ok" || s.q === "part");
  const dia0 = (x, y, rr) => `M${x.toFixed(1)},${(y - rr).toFixed(1)}L${(x + rr).toFixed(1)},${y.toFixed(1)}L${x.toFixed(1)},${(y + rr).toFixed(1)}L${(x - rr).toFixed(1)},${y.toFixed(1)}Z`;
  /* 기상청 AWS ◇ · 경남 AWS ○(조금 작게 — 216곳이라 붐빈다). 색 단계는 같다 */
  const circ = (x, y, rr) => `M${(x - rr).toFixed(1)},${y.toFixed(1)}a${rr.toFixed(1)},${rr.toFixed(1)} 0 1,0 ${(2 * rr).toFixed(1)},0a${rr.toFixed(1)},${rr.toFixed(1)} 0 1,0 ${(-2 * rr).toFixed(1)},0Z`;
  let dia = dia0;
  const marks = [], boxes = [];
  for (const s of STN.rows) {
    if (gnHide() && !test && s.org === "gn") continue;     // 내부망 밖 · 카드에서 기상청AWS 를 고름
    dia = s.org === "gn" ? (x, y, rr) => circ(x, y, rr * 0.72) : dia0;
    const x = V.toX(s.x), y = V.toY(s.y), dim = selOn() && !isSel(s.sigun) ? " dim" : "";
    boxes.push({ x0: x - r, x1: x + r, y0: y - r, y1: y + r });
    if (has(s)) {
      const k = stepIdx(val(s), steps);
      marks.push(k ? `<g class="st${dim}"><path d="${dia(x, y, r)}" style="fill:${css[k - 1]}"/></g>`
                   : `<g class="st z${dim}"><path d="${dia(x, y, r * 0.8)}"/></g>`);
    } else if (!fc && s.q === "off") {                     // 비활성화 — 계산에서 뺐다
      const q = r * 0.55;
      marks.push(`<g class="st off${dim}"><path d="${dia(x, y, r * 0.8)}"/>
        <line x1="${(x - q).toFixed(1)}" y1="${(y + q).toFixed(1)}" x2="${(x + q).toFixed(1)}" y2="${(y - q).toFixed(1)}"/></g>`);
    } else if (!fc && s.q === "missing") {
      const q = r * 0.42;
      marks.push(`<g class="st miss${dim}"><path d="${dia(x, y, r * 0.8)}"/>
        <line x1="${(x - q).toFixed(1)}" y1="${(y - q).toFixed(1)}" x2="${(x + q).toFixed(1)}" y2="${(y + q).toFixed(1)}"/>
        <line x1="${(x - q).toFixed(1)}" y1="${(y + q).toFixed(1)}" x2="${(x + q).toFixed(1)}" y2="${(y - q).toFixed(1)}"/></g>`);
    } else marks.push(`<g class="st none${dim}"><path d="${dia(x, y, r * 0.75)}"/></g>`);
  }
  // 값 글자 — 레이어 '지점 강수량 글자'(V)를 켰을 때만. 점만으로도 색 단계는 읽힌다(붐비지 않게 기본은 끔).
  // 센 곳부터, 시군명·특보 딱지·격자 최대 라벨·다른 점·앞 글자와 겹치지 않는 자리에만.
  // 상위 셋은 지점 이름도 단다. 시군을 골랐으면 그 시군 지점만, 이름까지.
  const wet = !OV.has("stnval") ? [] : STN.rows.filter(s => has(s) && val(s) >= steps[0] && (!selOn() || isSel(s.sigun))).sort((a, b) => b.v - a.v);
  const named = new Set(wet.slice(0, 3).map(s => s.stn));
  const placed = LABELBOX.concat(boxes), out = [];
  const hit = b => placed.some(p => b.x0 < p.x1 && b.x1 > p.x0 && b.y0 < p.y1 && b.y1 > p.y0);
  const inside = b => b.x0 >= 4 && b.y0 >= 4 && b.x1 <= V.W - 4 && b.y1 <= V.H - 4;
  const pill = kmaOn();                  // 기상청 색(알록달록) 면 위에서는 글자에 바탕 상자 — 색 칸과 글자가 섞여 보이지 않게
  for (const s of wet) {
    const t = val(s).toFixed(1);         // 숫자만 — 빠진 시각이 있으면 툴팁에(몇 시간 빠졌나)
    const nm = selOn() || named.has(s.stn) ? s.name : "";
    const w = t.length * fs * 0.6 + (nm ? nm.length * fs * 0.98 + fs * 0.3 : 0) + 4, h = fs * 1.2;
    const ax = V.toX(s.x), ay = V.toY(s.y), gap = r + 3;
    let best = null;
    for (const [dx, dy] of [[gap, -h / 2], [-gap - w, -h / 2], [-w / 2, -gap - h], [-w / 2, gap]]) {
      const b = { x0: ax + dx, y0: ay + dy, x1: ax + dx + w, y1: ay + dy + h };
      if (inside(b) && !hit(b)) { best = b; break; }
    }
    if (!best) continue;                 // 자리가 없으면 글자는 뺀다 — 점(색)은 남는다. 마우스를 올리면 값이 나온다
    placed.push(best);
    if (pill) out.push(`<rect class="pill" x="${(best.x0 - 1).toFixed(1)}" y="${best.y0.toFixed(1)}" width="${(best.x1 - best.x0 + 1).toFixed(1)}"
      height="${h.toFixed(1)}" rx="${(h * 0.25).toFixed(1)}"/>`);
    out.push(`<text x="${(best.x0 + 2).toFixed(1)}" y="${(best.y0 + h / 2).toFixed(1)}"
      style="font-size:${fs.toFixed(1)}px;stroke-width:${(fs * 0.2).toFixed(1)}px">${t}${nm ? `<tspan class="n" dx="${(fs * 0.3).toFixed(1)}">${nm}</tspan>` : ""}</text>`);
  }
  g.innerHTML = marks.join("") + `<g class="st">${out.join("")}</g>`;
  drawEmdNames(placed);
}
function renderStnLegend() {
  const box = $("ly-stn");
  if (!OV.has("stations")) { box.hidden = true; return; }
  box.hidden = LY_OPEN !== "stations";
  if (box.hidden) return;
  const d = (fill, stroke, extra = "", dash = "") =>
    `<svg viewBox="-8 -8 16 16"><path d="M0,-6L6,0L0,6L-6,0Z" style="fill:${fill};stroke:${stroke};stroke-width:1.5"${dash ? ` stroke-dasharray="${dash}"` : ""}/>${extra}</svg>`;
  const x = `<path d="M-2.6,-2.6L2.6,2.6M-2.6,2.6L2.6,-2.6" style="stroke:var(--ink-2);stroke-width:1.6;stroke-linecap:round"/>`;
  const gnHid = gnHide() && !test, ngn = gnHid ? 0 : (STN?.rows || []).filter(s => s.org === "gn").length;
  const n = (gnHid ? STN?.rows?.filter(s => s.org !== "gn").length : STN?.rows?.length) || SITES?.stations?.length || 0;
  const o = (fill, stroke) => `<svg viewBox="-8 -8 16 16"><circle r="4.6" style="fill:${fill};stroke:${stroke};stroke-width:1.5"/></svg>`;
  const keys = `<div class="keys2"><span>${d("var(--rain-4)", "var(--ink)")}기상청</span>${ngn ? `<span>${o("var(--rain-4)", "var(--ink)")}경남</span>` : ""}
    <span>${d("var(--land)", "var(--ink-2)")}0</span><span>${d("none", "var(--ink-3)", x)}결측</span>
    <span>${d("none", "var(--ink-3)", "", "2 2")}값 없음</span></div>`;
  // 범례에는 견본 한 줄과 '못 받음' 같은 경고만 — 출처 · 설명 · 위치 없는 지점은 ⓘ 에
  let nt = "", src = "";
  if (!STN || (!STN.err && !stnFresh())) nt = `<div class="nt">읽는 중…</div>`;
  else if (STN.err) nt = `<div class="nt w">불러오지 못했다 — ${STN.err}</div>`;
  else if (STN.status === "forecast") nt = `<div class="nt">예측 화면 — 자리만</div>`;
  else if (STN.status === "none") nt = `<div class="nt w">${hm(STN.tm)} 값을 아직 못 받았다</div>`;
  else {
    const ok = STN.rows.filter(s => s.q === "ok" || s.q === "part").length;
    const np = STN.rows.filter(s => s.q === "part").length;
    src = `${STN.src} · ${ok}곳 값 있음${np ? ` · ${np}곳은 일부 시각이 빠진 합(실제는 이보다 클 수 있다 — 점에 올리면 몇 시간)` : ""}.<br>`;
  }
  if (bjLoading()) nt += `<div class="nt">경남 AWS(스방) 받는 중${bjCount()} — 점선은 아직 못 받은 곳</div>`;
  else if (bjFailed()) nt += `<div class="nt w">경남 AWS(스방)를 못 받았다 — ${escH(BJ.err || "까닭 모름")}</div>`;
  const un = (STN?.unsited || SITES?.missing || []).map(m => `${m.name}(${m.stn})`).join(" · ");
  TIPS.set("stn-now", src
    + `면(격자)은 관측소 사이를 메운 분석값이라 관측소 자리에서도 다르다 — 점에 마우스를 올리면 실측 · 그 칸 격자 · 차이.
       값이 없을 때: ◇ 0 · × 기상청 결측 · 점선 = 그 시각 값을 못 받음(수집기가 격자와 같은 시각으로 받는다).`
    + (un ? `<br>위치 없음: ${un} — 어느 API 에도 값이 없는 지점.` : "")
    + `<br>◇ 기상청 AWS · ○ 경남 AWS(경남 AWS 목록 위치). 경남 AWS 값은 스방(내부망)에서 오는 시간 강우량이라
       누적 · AWS 누적 층에서만 — 15분 · 60분 · 실황 층에서는 자리만(점선).`);
  box.innerHTML = `<div class="hd2" title="눌러서 닫기"><b>관측소</b><span class="k">AWS ${n}곳${ngn ? ` (경남 ${ngn})` : ""}</span><i class="inf" data-tip="stn-now">i</i>`
    + `<span>${STN && !STN.err && STN.tm && STN.status !== "forecast" ? (CASE ? `${md(STN.tm)} ` : "") + hm(STN.tm) : ""}</span></div>`
    + keys + nt;
  box.querySelector(".hd2").onclick = ev => { if (!ev.target.closest(".inf")) setLyOpen(null); };
}
/* 마우스 아래 관측소(지도 좌표 mx,my 에서 가장 가까운 점, 점 크기의 1.5배 안) */
function stationAt(mx, my) {
  if (!OV.has("stations") || !stnFresh() || !V) return null;
  const lim = Math.max(9, STN_R * 1.5);
  let best = null, bd = lim * lim;
  for (const s of STN.rows) {
    const dx = V.toX(s.x) - mx, dy = V.toY(s.y) - my, dd = dx * dx + dy * dy;
    if (dd < bd) { bd = dd; best = s; }
  }
  return best;
}
function stationTip(s) {
  const fac = factor(), gv = valueAt(s.x, s.y), site = SITEBY.get(s.stn);
  const has = s.q === "ok" || s.q === "part";
  const gap = STN.status !== "forecast" && s.q === "part" ? ` · ${s.miss ? `${s.miss}시간` : "일부 시각"} 빠진 합(실제는 이보다 클 수 있다)` : "";
  const obs = STN.status === "forecast" ? "예측 화면" : has ? `${(s.v * fac).toFixed(1)}㎜`
    : s.q === "off" ? `비활성 — 계산에서 뺐다${s.v != null ? `(값 ${(s.v * fac).toFixed(1)}㎜)` : ""} · 오른쪽 클릭으로 다시 켜기`
    : s.q === "missing" ? "결측" : "값 없음";
  const grid = gv === undefined ? "—" : gv === MISSING ? "결측" : `${(gv / 10 * fac).toFixed(1)}㎜`;
  const diff = has && gv !== undefined && gv !== MISSING ? gv / 10 * fac - s.v * fac : null;
  const who = s.org === "gn" ? `경남 AWS · ${s.sigun}${s.place ? ` · ${s.place}` : ""}` : `기상청 AWS ${s.stn} · ${s.sigun} ${site?.emd || ""}`;
  return `<b>${s.name} ${obs}</b>${gap} · ${who}`
    + `<div class="d">그 칸 ${kind === "aws" || kind === "aws60" ? "AWS 면" : "격자"} ${grid}${diff != null ? ` (면 − 관측 ${diff >= 0 ? "+" : ""}${diff.toFixed(1)})` : ""} · 해발 ${Math.round(s.ht || 0)}m${s.addr ? ` · ${s.addr}` : ""}${STN.src ? ` · ${STN.src}` : ""}</div>`;
}

