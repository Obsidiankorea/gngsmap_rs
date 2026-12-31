"use strict";
/* ── 설정(Ctrl+,) — 서버에 둔다(어느 PC 에서 열어도 같게) ─────────────────── */
/* 설정을 탭으로 — 머리글(h4)마다 한 탭. 길어서 화면 밖으로 잘리던 것을 나눈다. 고른 탭은 기억한다 */
let PF_TAB = 0;
function prefTabs() {
  const box = $("prefs").querySelector(".box"), top = box.querySelector(".top");
  const panes = [];
  let cur = null;
  // 머리글 열 개를 네 탭으로 — 탭이 많아 글자가 꺾이던 것을 묶는다(머리글은 탭 안의 소제목으로 남는다)
  const GROUP = { "재생": "화면", "오른쪽 패널": "화면", "화면": "화면", "특보 알림": "화면", "자료 받는 곳": "자료", "관측소": "자료", "API 절약": "자료",
                  "AI 답변": "AI", "AI 알림": "AI", "AI 위키": "AI", "연락처 잠금": "AI", "API 키": "시스템", "PC 판": "시스템", "업데이트": "시스템", "데모": "시스템" };
  for (const el of [...box.children]) {
    if (el === top) continue;
    if (el.tagName === "H4") {
      const g = GROUP[el.textContent] || el.textContent;
      cur = panes.find(x => x[0] === g)?.[1];
      if (!cur) { cur = document.createElement("div"); cur.className = "pane"; panes.push([g, cur]); }
      cur.appendChild(el);
      continue;
    }
    if (cur) cur.appendChild(el);
  }
  if (PF_TAB >= panes.length) PF_TAB = 0;
  const bar = document.createElement("div");
  bar.className = "tabs";
  bar.innerHTML = panes.map(([t], i) => `<button data-tab="${i}" class="${i === PF_TAB ? "on" : ""}">${t}</button>`).join("");
  const body = document.createElement("div");
  body.className = "panes";
  panes.forEach(([, el], i) => { el.hidden = i !== PF_TAB; body.appendChild(el); });
  top.after(bar, body);
  bar.onclick = ev => {
    const b = ev.target.closest("[data-tab]");
    if (!b) return;
    PF_TAB = +b.dataset.tab;
    bar.querySelectorAll("button").forEach((x, i) => x.classList.toggle("on", i === PF_TAB));
    panes.forEach(([, el], i) => { el.hidden = i !== PF_TAB; });
    if (panes[PF_TAB][1].querySelector("#pf-upd")) loadUpd(true);   // 탭을 열 때마다 GitHub 를 다시 본다(종합 화면과 같다)
  };
  // 업데이트 탭에서 다시 열면 — 처음이면 확인, 아니면 기억해 둔 것을 그대로(설정을 바꿀 때마다 GitHub 를 부르지 않게)
  if (panes[PF_TAB]?.[1].querySelector("#pf-upd") && !UPD.pc && !UPD.loading) loadUpd(true);
}
function openPrefs() {
  if (QCFG_AHEAD === null && !openPrefs.busy) {          // 이미지 길이는 수집 설정 — 처음 열 때 읽어 다시 그린다
    openPrefs.busy = true;
    loadQcfg().then(() => { openPrefs.busy = false; if (QCFG_AHEAD !== null && !$("prefs").hidden) openPrefs(); });
  }
  stopPlay();
  // 고를 것이 4개 이상이면 한 칸짜리 드롭다운 — 가로 칸을 덜 차지한다
  const seg = (key, opts) => opts.length >= 4
    ? `<select class="seg-sel" data-k="${key}">${opts.map(([v, l]) =>
      `<option value="${v}"${String(SET[key]) === String(v) ? " selected" : ""}>${l}</option>`).join("")}</select>`
    : `<span class="seg">${opts.map(([v, l]) =>
      `<button data-k="${key}" data-v="${v}" class="${String(SET[key]) === String(v) ? "on" : ""}">${l}</button>`).join("")}</span>`;
  const th = document.documentElement.dataset.theme;
  $("prefs").innerHTML = `<div class="box" role="dialog" aria-label="설정">
    <div class="top"><b>설정 — 경남 지도</b><span class="sp"></span><button id="pf-x" title="닫기 (Esc)">✕</button></div>
    ${acctPrefsHtml()}
    <h4>재생</h4>
    <div class="grid2">
    <div class="row"><span class="k">실측 간격</span>${seg("flow_step", [[10, "10분"], [20, "20분"], [30, "30분"], [60, "1시간"]])}</div>
    <div class="row wide"><span class="k"></span><span class="note">예측(초단기)은 1시간 간격뿐이다 — 10분 대상시각을 주면 가까운 정시 격자가 온다.
      자료가 AWS 면 실측도 정시마다(경남 AWS 가 정시 자료다) — 이 간격은 격자에만 걸린다.</span></div>
    <div class="row"><span class="k">지난 시간</span>${seg("flow_hours", [[1, "1시간"], [3, "3시간"], [6, "6시간"], [12, "12시간"]])}</div>
    <div class="row"><span class="k">AWS 실시간</span>${seg("aws_live", [[false, "끔 — 정시마다"], [true, "감시 — 1분마다"]])}</div>
    <div class="row wide"><span class="k"></span><span class="note">감시를 켜면 AWS 누적 · 1시간이 마지막 정시 뒤 매분자료까지 1분마다 따라간다(1시간은
      그 분의 직전 60분, 기상청 AWS). 켠 동안만 매분자료를 1분마다 받는다. 층 메뉴 실측 머리의 '실시간' · R 키와 같다.</span></div>
    <div class="row"><span class="k">지도 빠르기</span>${seg("play_ms", [[3000, "아주 느리게"], [2000, "느리게"], [1200, "보통"], [600, "빠르게"], [400, "아주 빠르게"]])}</div>
    <div class="row"><span class="k">초단기예측 이미지</span>${seg("qpf_ms", [[1500, "아주 느리게"], [1000, "느리게"], [600, "보통"], [400, "빠르게"], [250, "아주 빠르게"]])}</div>
    <div class="row"><span class="k">이미지 길이</span><select class="seg-sel" id="pf-ahead">${[180, 240, 300, 360].map(v =>
      `<option value="${v}"${QCFG_AHEAD === v ? " selected" : ""}>${v / 60}시간</option>`).join("")}</select></div>
    <div class="row wide"><span class="k"></span><span class="note">한 장 머무는 시간 — 지도 3 · 2 · 1.2 · 0.6 · 0.4초, 초단기예측 이미지(오른쪽 아래, Q) 1.5 · 1 · 0.6 · 0.4 · 0.25초.
      지도를 재생하는 동안은 이미지가 지도와 같은 시각으로 가므로 지도 빠르기를 따른다.
      이미지 길이는 수집 설정(종합 화면 '최대 선행시간'과 같다) — 다음 발표분부터 그만큼 받는다(6시간이면 3시간의 두 배를 부른다).</span></div>
    </div>
    <h4>오른쪽 패널</h4>
    <div class="grid2">
    <div class="row"><span class="k">표시</span>${seg("tl_on", [[true, "켬"], [false, "끔"]])}</div>
    <div class="row"><span class="k">방식</span>${seg("panel", [["cards", "카드 — 종합 화면 판"], ["timeline", "타임라인 — 시군 선"]])}</div>
    <div class="row"><span class="k">누적 구간</span><select class="seg-sel" id="pf-rng">${RNG_OPTS.map((o, i) =>
      `<option value="${i}"${rngOn(o) ? " selected" : ""}>${o[2].replace("지난 ", "")}</option>`).join("")}</select></div>
    <div class="row wide"><span class="k">날짜 지정</span><span class="dp">${datePick("pf-date")}<button type="button" data-a="date">부터</button></span>
      ${SET.acc_from === "date" ? `<span class="note">지금 ${accSpan().label}</span>` : ""}</div>
    <div class="row wide"><span class="k"></span><span class="note">AWS · 격자 누적을 그날 그 시각부터 — 오늘부터 ${ACC_DATE_DAYS}일 앞까지(예: 어제 18시부터 지금까지).
      지도 누적 층 · 강수 누적 카드가 같이 바뀐다. 격자는 빠진 정각을 10분마다 4장씩 메운다(그동안 합은 하한).</span></div>
    <div class="row"><span class="k">타임라인 값</span>${seg("tl_stat", [["max", "시군 최대"], ["mean", "시군 평균"]])}</div>
    </div>
    <h4>화면</h4>
    <div class="row"><span class="k">테마</span><span class="seg">
      <button data-th="dark" class="${th === "dark" ? "on" : ""}">어둡게</button>
      <button data-th="gray" class="${th === "gray" ? "on" : ""}">회색</button>
      <button data-th="light" class="${th === "light" ? "on" : ""}">밝게</button></span></div>
    <div class="row"><span class="k">예비특보</span>${seg("al_pre", [[true, "보이기"], [false, "숨기기"]])}<span class="note">왼쪽 특보 줄 — 머리 밑 '예비' 체크와 같다</span></div>
    <div class="row"><span class="k">바다 격자</span>${seg("sea_grid", [["full", "그대로"], ["dim", "흐리게"], ["off", "끔"]])}</div>
    <div class="row"><span class="k"></span><span class="note">경남 · 부산 · 울산 땅 밖(바다 · 그 너머) 칸을 옅게 — 땅 · 바다가 갈리게. 흐리게는 다가오는 비 띠가 보일 만큼(35%).</span></div>
    <div class="row"><span class="k">적설 숫자</span><span class="seg">${[...Object.entries(SNOW_KEYS).map(([k, [l, n, d]]) => [k, l, `${n} — ${d}`]), ["rot", "번갈아", "지도 딱지만 4초마다 네 값을 차례로"]].map(([v, l, t]) => `<button data-snk="${v}" class="${v === (SNOW_ROT ? "rot" : SNOW_KEY) ? "on" : ""}" title="${t}">${l}</button>`).join("")}</span></div>
    <div class="grid2">
    <div class="row"><span class="k">적설 목록</span>${seg("snow_look", [["hill", "눈 언덕"], ["big", "1위 크게"]])}</div>
    <div class="row"><span class="k">이름 옆 눈 그림</span><span class="seg">${SNOW_ICONS.map(([v, l, t]) => `<button data-sni="${v}" class="${SNOW_ICON === (v === "on") ? "on" : ""}" title="${t}">${l}</button>`).join("")}</span></div>
    <div class="row"><span class="k">눈 점무늬</span><span class="seg">${SNOW_MOVES.map(([v, l, t]) => `<button data-snm="${v}" class="${SNOW_MOVE === v ? "on" : ""}" title="${t}">${l}</button>`).join("")}</span></div>
    <div class="row"><span class="k">바다 위젯</span>${seg("sea_w", [["off", "끔"], ["fc", "예측 상위"], ["now", "지금 오는 비"], ["avg", "시군 평균"], ["alert", "특보"]])}</div>
    <div class="row"><span class="k">위젯 모양</span>${seg("sea_look", [["text", "글자만"], ["box", "판"]])}</div>
    <div class="row"><span class="k">위젯 돌리기</span>${seg("sea_rot", [[0, "끔"], [10, "10초"], [15, "15초"], [20, "20초"], [30, "30초"], [60, "1분"]])}</div>
    <div class="row"><span class="k">위젯 예측</span>${seg("sea_per", [[1, "시군당 1곳"], [2, "시군당 2곳"]])}</div>
    </div>
    <div class="row"><span class="k"></span><span class="note">적설 숫자 — 지도 딱지와 위쪽 목록의 cm(목록에는 누적도 함께). 오늘은 0시부터 새로 쌓인 눈. 적설 딱지를 오른쪽 클릭해도 바뀐다. 눈 점무늬 — 눈 · 비/눈이 오는 땅의 점 · 빗금. 내림은 천천히 내리게, 없음은 이름 옆 구름만. 이 화면에만 기억한다(레이어 메뉴 눈 밑 '움직임'과 같다).
      바다 위젯(W) — 평소에는 내용만 보이고, 마우스를 올리면 위에서 메뉴(탭 · 돌리기 · 꼴 · 닫기)가 내려온다. 모양이 글자만이면 테두리 · 바탕도 그때만 보인다.
      경남 땅을 가장 적게 덮는 빈자리를 스스로 찾는다(좁고 길면 세로로 길쭉하게). 빈 곳을 끌면 옮겨지고, 옆 · 아래 변을 끌면 너비 · 줄 수가, 아래 모서리를 끌면 글자까지 커지고 작아진다. 이 화면에 기억한다(메뉴를 두 번 누르면 다시 자동), ⇔ · ⇕ 로 꼴을 바꾼다.
      예측 상위 · 지금 오는 비는 오른쪽 패널(카드)과 같은 자료, 특보는 왼쪽 특보 줄과 같은 자료(이름 색이 등급).
      시군 평균은 지금 지도 층의 시군 면 평균(지도를 따른다). 돌리기는 탭을 그 간격으로 차례로(특보는 있을 때만, 화면 재생과 따로) · 시군당 2곳은 한 시군의 비 많은 읍면동 둘(위젯 위 오른쪽 클릭으로도).</span></div>
    <div class="row"><span class="k">지도 위치</span><span class="seg"><button data-cam="edit">고치기 (C)</button><button data-cam="reset"${ucOn() ? "" : " disabled"}>처음대로</button></span>
      <span class="note">${ucOn() ? `${Math.round(UC.z * 100)}% · 옮김` : "경남 전체가 꼭 차게(기본)"}</span></div>
    <div class="row"><span class="k">화면 재생</span><span class="seg"><button data-show="open">재생목록…</button><button data-show="play">${SHOW.on ? "끝" : "재생 ▶"}</button></span>
      <span class="note">여러 화면을 차례로(화면보호기처럼) — P · 오른쪽 위 화면 단추. 목록 ${showLists().length}개</span></div>
    <div class="row"><span class="k">지도 색</span><span class="seg">${["blue", "kma", "rich"].map(p => `<button data-pal="${p}" class="${PAL === p ? "on" : ""}">${PAL_NAME[p]}</button>`).join("")}</span></div>
    <div class="row"><span class="k"></span><span class="note">범례 색 띠를 눌러도 차례로 바뀐다. 다양한 색조 — 기상청 QPF 범례 색을 다 써 한 색에 서너 색조, 누적은 스무 칸 남짓 · 끝 눈금이 자료를 바짝 따른다.</span></div>
    <div class="row"><span class="k">누적 눈금</span>${seg("acc_scale", [[0, "자동"], ...Object.keys(ACC_FIXED).map(v => [v, v + "㎜"])])}</div>
    <div class="row"><span class="k"></span><span class="note">AWS · 격자 누적 범례 — 자동은 자료 크기에 맞춰 자를 바꾼다. 고정하면 시각끼리 · 화면끼리 같은 자로 견준다. 범례를 오른쪽 클릭해도 고른다.</span></div>
    <div class="row"><span class="k">시군 누르면</span>${seg("sel_zoom", [[true, "확대 — 읍면동 경계·이름"], [false, "테두리만"]])}</div>
    <div class="row"><span class="k">오른쪽 위 도구</span><span class="seg">${[["show", "항상"], ["auto", "마우스를 움직이면"], ["hide", "숨김"]]
      .map(([v, l]) => `<button data-tools="${v}" class="${TOOLS === v ? "on" : ""}">${l}</button>`).join("")}</span></div>
    <div class="row"><span class="k"></span><span class="note">패널 · 도움말 · 설정 — 숨겨도 제목 메뉴 아래와 단축키(L · ? · Ctrl+,)로 연다.</span></div>
    <h4>특보 알림</h4>
    <div class="row"><span class="k">새 특보 핑</span><span class="seg">${[["4", "네 번"], ["1", "한 번"], ["off", "끔"]]
      .map(([v, l]) => `<button data-ping="${v}" class="${PING_ANIM === v ? "on" : ""}">${l}</button>`).join("")}</span>
      <span class="seg"><button data-pdemo="1">미리 보기 ▶</button></span></div>
    <div class="row"><span class="k">특보 팝업</span><span class="seg">${[[0, "끔"], [5, "5초"], [10, "10초"], [20, "20초"], [-1, "누를 때까지"]]
      .map(([v, l]) => `<button data-alpop="${v}" class="${ALPOP === v ? "on" : ""}">${l}</button>`).join("")}</span>
      <span class="seg"><button data-alpopd="1">미리 보기 ▶</button></span></div>
    <div class="row"><span class="k">특보 소리</span><span class="seg">${["끔", "작게", "보통", "크게"]
      .map((l, v) => `<button data-psnd="${v}" class="${PING_SND === v ? "on" : ""}">${l}</button>`).join("")}</span>
      <span class="seg"><button data-pson="on"${PING_SND ? "" : " disabled"}>새 특보 ▶</button><button data-pson="off"${PING_SND ? "" : " disabled"}>해제 ▶</button></span></div>
    <div class="row"><span class="k">음성 안내</span><span class="seg">${[["0", "끔"], ["1", "신호음 뒤에 말로"]]
      .map(([v, l]) => `<button data-psay="${v}" class="${PING_SAY === (v === "1") ? "on" : ""}">${l}</button>`).join("")}</span>
      <span class="note" id="pf-voice">${sayNote()}</span></div>
    <div class="row"><span class="k">특보 그림</span><span class="seg">${[["1", "움직임"], ["0", "멈춤"]]
      .map(([v, l]) => `<button data-wxmv="${v}" class="${WX.moving() === (v === "1") ? "on" : ""}">${l}</button>`).join("")}</span></div>
    <div class="row"><span class="k">특보 줄 자리</span><span class="seg">${[["below", "아이콘 밑"], ["rail", "아이콘 자리 — 마우스를 움직이면 아이콘"]]
      .map(([v, l]) => `<button data-alrail="${v}" class="${AL_RAIL === v ? "on" : ""}">${l}</button>`).join("")}</span></div>
    <div class="row"><span class="k"></span><span class="note">팝업 — 특보가 새로 나거나 오르거나 풀리면 화면 가운데에 어디 · 무엇인지 작은 지도와 함께 띄우고 저절로 닫는다. 마우스를 올리면 멈추고, 누르면 바로 닫힌다(예비특보는 뺀다).
      <br>핑 — 새로 뜨거나 격상된 시군(세부구역이면 그 구역) 특보만, 그 둘레가 좁혀 들어오며 깜박인다(주의보 노랑 · 경보 빨강 · 중대경보 보라). 고르면 미리 보기가 돈다(설정창이 잠깐 비켜 준다).
      <br>소리 — 새로 나거나 오르면 '삐비빅'(경보는 두 번), 풀리거나 내리면 낮은 '띠로링'. 바다와 발효 예정까지, 예비특보에는 울리지 않는다. 왼쪽 특보 줄 제목 옆 스피커로도 켜고 끈다.
      음성 안내는 그 뒤에 '강풍주의보 발효. 합천 남부, 산청 북부.'처럼 읽는다 — 이 PC 에 깔린 한국어 음성을 먼저 쓰므로 내부망에서도 난다.
      회사 PC 앱의 대시보드 창은 바로 나고, 인터넷 브라우저는 화면을 한 번 눌러야 난다(막혀 있으면 스피커가 노랗다).
      <br>아이콘 자리 — 마우스가 3초 쉬면 왼쪽 아이콘이 숨고 특보 줄이 그 자리로 올라간다.
      <br>특보 그림 — 멈추면 시군 이름 옆 그림이 가만히 있다. 특보 줄 제목 옆 ❚❚ 단추나 그림 오른쪽 클릭으로도.
      모두 이 화면(브라우저)마다 기억한다.</span></div>
    <h4>자료 받는 곳</h4>
    <div class="row"><span class="note"><b>이 PC 에서 수집</b> = 이 PC 가 기상청을 직접 부른다 · <b>서버에서 받기</b> = 서버가 받아 둔 것을 본다(이 PC 수집 멈춤, 스방 없음)
      · <b>서버 + 이 PC 스방</b> = 행망 PC 용 — 기상청 자료는 서버에서 읽고(호출 절약), 스방(내부망)만 이 PC 가 수집한다. 이 PC 에서 서버로는 아무것도 보내지 않는다.
      서버 로그인은 API 키의 <b>GN_SERVER_KEY</b>(서버 기계 열쇠, 읽기 전용). 업데이트 · 저장공간은 언제나 이 PC 것.</span></div>
    <div class="row"><span class="k">받는 곳</span><span class="seg" id="pf-og">${[["local", "이 PC 에서 수집"], ["server", "서버에서 받기"], ["mix", "서버 + 이 PC 스방"]].map(([m, t]) => `<button type="button" data-og="${m}">${t}</button>`).join("")}</span></div>
    <div class="row"><span class="k">서버 주소</span><input id="pf-og-url" style="flex:1;min-width:0;font:inherit" spellcheck="false" placeholder="https://gisang.day"><button id="pf-og-test" type="button">연결 확인</button></div>
    <div class="row"><span class="note" id="pf-og-st">읽는 중…</span></div>
    <h4>관측소</h4>
    <div class="row"><span class="k">경남 AWS(내부망)</span><span class="note">${SET.gn_off ? "안 씀 — 내부망 밖이라 기상청 AWS 만" : "쓰는 중"}. 내부망 PC 는 늘 쓰고, 밖(집 · 서버)에서는 늘 안 쓴다. 기상청만 견주어 보려면 강수 누적 카드의 <b>경남AWS ⇄</b>(그 화면만).</span></div>
    <div class="row"><span class="k">비활성 AWS</span><span class="note">${offList().length ? `${offList().length}곳 — 면(AWS 누적 · 1시간) · 강수 누적 카드 · 지금 오는 비(종합 화면도)에서 뺐다.` : "없음."}
      지도에서 관측소(S)를 켜고 점을 오른쪽 클릭 → 비활성화. 주변과 동떨어진 값(고장 · 막힘)을 빼고 둘레 관측소로 면을 다시 메운다.</span></div>
    ${offList().map(x => `<div class="row"><span class="k">${x.sigun}</span><span class="offnm">${x.name}<small>${x.org === "gn" ? "경남 AWS" : `기상청 ${x.id}`}</small></span>
      <button class="pf-on" data-id="${x.id}">다시 켜기</button></div>`).join("")}
    ${offList().length > 1 ? `<div class="row"><span class="k"></span><button class="pf-on" data-id="*">모두 다시 켜기</button></div>` : ""}
    <h4>API 절약</h4>
    <div class="row"><span class="note">기상청을 부르는 간격을 늘려 호출량을 줄인다. 켜면 <b>수집 주기가 n분보다 짧은 자료</b>(특보 · 매분자료 · 초단기예측 이미지 등 1분짜리)를 n분마다로 늦추고,
      이미 n분보다 긴 자료(10분짜리 등)는 그대로 둔다. 화면 갱신 주기와는 다르다 — 이건 실제로 부르는 횟수다. 이 서버에만 적용(서버와 PC 가 따로 부른다).</span></div>
    <div class="row"><span class="k">절약 모드</span><span class="seg"><button id="pf-sv-off" type="button">끔</button><button id="pf-sv-on" type="button">켬</button></span></div>
    <div class="row"><span class="k">조회 간격</span><span class="seg" id="pf-sv-min">${[1, 3, 5, 10, 15, 30].map(m => `<button type="button" data-m="${m}">${m}분</button>`).join("")}</span>
      <input id="pf-sv-n" type="number" min="1" max="60" style="width:64px;font:inherit" title="직접 입력(1~60분)"><span class="note">분</span><button id="pf-sv-go" type="button">적용</button></div>
    <div class="row"><span class="k">특보도</span><span class="seg"><button id="pf-sv-al0" type="button">그대로 1분</button><button id="pf-sv-al1" type="button">같이 늦춤</button></span></div>
    <div class="row"><span class="k"></span><span class="note">특보는 발표 리듬이 없고 늦으면 안 되므로 기본은 늦추지 않는다.</span></div>
    <div class="row"><span class="note" id="pf-sv-st">읽는 중…</span></div>
    <h4>API 키</h4>
    <div class="row"><span class="note" id="pf-keys-how">값은 다시 보여 주지 않고 끝 네 글자만 보인다.</span></div>
    <div id="pf-keys"><div class="row"><span class="note">읽는 중…</span></div></div>
    <h4>PC 판</h4>
    <div class="row"><span class="note">기상재난관리 PC 앱(보고서 만들기 · 지도) 설치 파일 — 기상 서버(NAS)가 GitHub 릴리즈를 받아 둔 것이라 행망에서도 받는다.
      설치판은 켤 때마다 새 판을 스스로 받는다. 설치 없이 쓰려면 묶음(zip)을 풀어 쓴다.</span></div>
    <div id="pf-pc">${pcDlHtml()}</div>
    <h4>업데이트</h4>
    <div class="row"><span class="note">종합 화면 설정 › 업데이트와 같다 — 지도 창만 띄워 둔 화면에서도 여기서 받는다. 배포처는 GitHub 하나.
      이 PC 는 <b>지금 받기</b>(git pull — 이 PC 에서 손댄 파일이 있으면 받지 않는다), 서버(언레이드)는 <b>서버 갱신</b>(1분 안에 서버가 다시 빌드해 띄운다).
      자동으로 받지 않는다 — 누를 때만.</span></div>
    <div class="upd" id="pf-upd">${updHtml()}</div>
    <h4>AI 답변</h4>
    <div class="row"><span class="note">AI 상황판단(I)의 <b>자유 질문 · 다시 판단</b>을 누가 답할지. 예상 질문 단추는 어느 쪽이든 규칙으로 바로 답한다.
      <b>로컬</b> = 이 서버(PC)의 llama-server(Vulkan · Qwen3 8B) — 인터넷 · 키 없이, 질문당 30~40초. 꺼져 있으면 고를 때 · 물을 때 알아서 켠다. <b>Claude</b> = Claude Code 로그인(수십 초).
      <b>기타</b> = OpenAI 호환 주소(서버 환경변수 GN_AI_URL · GN_AI_KEY). <b>자동</b> = 서버 환경변수(GN_AI)대로.</span></div>
    <div class="row"><span class="k">답하는 쪽</span><span class="seg" id="pf-llm">${[["auto", "자동"], ["off", "끔"], ["claude-api", "Claude API"], ["claude-cli", "Claude"], ["local", "로컬"], ["openai", "기타"]].map(([m, t]) => `<button type="button" data-m="${m}">${t}</button>`).join("")}</span></div>
    <div class="row" id="pf-llm-loc"><span class="k">로컬 주소</span><input id="pf-llm-url" style="flex:1;min-width:0;font:inherit" spellcheck="false"><input id="pf-llm-model" style="width:120px;font:inherit" spellcheck="false" placeholder="모델(비워도 됨)"><button id="pf-llm-save" type="button">저장</button></div>
    <div class="row"><span class="note" id="pf-llm-st">읽는 중…</span></div>
    <h4>AI 알림</h4>
    <div class="row"><span class="note">AI 팝업을 열지 않아도, 위키 기준(통제 · 사전대피 · 긴급대피)에 <b>가까워지거나(70%↑) 넘으면</b> 텔레그램으로 알린다 — 새로 생기거나 한 단계 오른 것만, 5분마다 본다.
      <b>켜는 서버는 한 곳만</b>(PC 와 서버를 둘 다 켜면 같은 알림이 두 번 간다). 기본은 끔.</span></div>
    <div class="row"><span class="k">알림</span><span class="seg"><button id="pf-al-off" type="button">끔</button><button id="pf-al-on" type="button">켬</button></span><button id="pf-al-test" type="button">시험 발송</button></div>
    <div class="row"><span class="note" id="pf-al-st">읽는 중…</span></div>
    <h4>연락처 잠금</h4>
    <div class="row"><span class="note">상황판단 모드(X)의 📞 담당자 연락처를 이 번호를 아는 화면에서만 연다. 연락처는 AI 물어보기 · 위키에 넘기지 않는다.
      대시보드에 로그인이 없으니 <b>연락처 파일을 둔 서버는 꼭 잠근다</b>(숫자 4자리 이상, 서버에는 해시만). 바꾸려면 지금 번호가 필요하다.</span></div>
    <div class="row"><input id="pf-pin-old" type="password" inputmode="numeric" autocomplete="off" placeholder="지금 번호(처음이면 비움)" style="flex:1;min-width:0;font:inherit"><input id="pf-pin-new" type="password" inputmode="numeric" autocomplete="off" placeholder="새 번호(비우면 잠금 풂)" style="flex:1;min-width:0;font:inherit"><button id="pf-pin-save" type="button">저장</button></div>
    <div class="row"><span class="note" id="pf-pin-st">읽는 중…</span></div>
    <h4>AI 위키</h4>
    <div class="row"><span class="note">AI 상황판단(I)이 기준 · 우려지역 · 책자 쪽수를 읽는 재난업무 LLM 위키(옵시디언) 폴더. <b>이 서버(PC)</b> 안의 경로다 —
      폴더에 <code>tools/lookup.py</code> 와 문서(.md)가 있어야 한다. 비우고 저장하면 환경변수(GN_WIKI) · 기본으로 돌아간다.</span></div>
    <div class="row"><input id="pf-wiki" style="flex:1;min-width:0;font:inherit" spellcheck="false" placeholder="예: C:\Users\...\재난   또는   /mnt/user/appdata/.../재난"><button id="pf-wiki-save" type="button">저장</button></div>
    <div class="row"><span class="note" id="pf-wiki-st">읽는 중…</span></div>
    <h4>데모</h4>
    <div class="demo-list" id="pf-demo"><div class="al-none">읽는 중…</div></div>
    <div class="keys"><kbd>1</kbd>~<kbd>6</kbd> 층 · <kbd>7</kbd> 적설(시군 테두리) · <kbd>Space</kbd> 재생 · <kbd>←</kbd><kbd>→</kbd> 한 장씩 · <kbd>L</kbd> 패널 · <kbd>A</kbd> 특보 · <kbd>S</kbd> 관측소 · <kbd>V</kbd> 지점 값 · <kbd>B</kbd> 누적 기준 · <kbd>F</kbd> 누적 예상 · <kbd>H</kbd> 최근 1시간 · <kbd>G</kbd> 위 카드 가득 · <kbd>R</kbd> 실시간 감시 · <kbd>Q</kbd> 초단기예측 이미지 · <kbd>W</kbd> 바다 위젯 · <kbd>C</kbd> 지도 위치 · <kbd>P</kbd> 화면 재생 · <kbd>T</kbd> 테스트 · <kbd>?</kbd> 도움말 · <kbd>Ctrl</kbd>+<kbd>,</kbd> 설정</div>
  </div>`;
  prefTabs();
  acctPrefsBind();
  loadWiki();
  loadLlm();
  loadPin();
  loadKeys();
  loadAlert();
  loadSaver();
  loadOrigin();
  loadPcDl();
  $("prefs").hidden = false;
  $("pf-x").onclick = closePrefs;
  const pickSet = (k, v) => {
    // v 는 문자열(단추 data-v · 드롭다운 value)
    v = (k === "tl_on" || k === "sel_zoom" || k === "aws_live" || k === "al_pre") ? v === "true" : (k === "tl_stat" || k === "panel" || k === "sea_w" || k === "sea_grid" || k === "sea_look" || k === "snow_look") ? v : +v;
    if (k === "aws_live") { setLive(v).then(openPrefs); return; }
    if (k === "acc_scale") { setAccScale(v); openPrefs(); return; }
    if (k === "sea_w") { setSw(v); openPrefs(); return; }
    if (k === "sea_rot" || k === "sea_per" || k === "sea_look") { setSwOpt(k, v); openPrefs(); return; }
    if (k === "snow_look") { setSnowLook(v); openPrefs(); return; }
    SET[k] = v;
    saveSetting({ [k]: v });
    if (k === "tl_on") setTL(v, false);
    if (k === "panel") { CARDS = null; applyTL(true); }
    if (k === "acc_hours") loadCards();
    if (k === "flow_step" || k === "flow_hours") loadFlow();
    if (k === "play_ms" && playing) startPlay();          // 재생 중이면 새 빠르기로 곧바로
    if (k === "qpf_ms" && QPF.play) qpfStart();
    if (k === "tl_stat") buildTL();
    if (k === "sel_zoom") { if (zoomOn()) ensureEmd(); camGo(true); }
    if (k === "sea_grid") draw();
    if (k === "al_pre") renderAlertLegend();
    openPrefs();
  };
  for (const b of $("prefs").querySelectorAll("button[data-k]")) b.onclick = () => pickSet(b.dataset.k, b.dataset.v);
  for (const s of $("prefs").querySelectorAll("select.seg-sel")) s.onchange = () => pickSet(s.dataset.k, s.value);
  for (const b of $("prefs").querySelectorAll("button[data-show]")) b.onclick = () => {
    closePrefs();
    if (b.dataset.show === "open") openShowDlg(SHOW.on ? SHOW.name : undefined); else SHOW.on ? stopShow() : showQuick();
  };
  for (const b of $("prefs").querySelectorAll("button[data-pal]")) b.onclick = async () => { await setPal(b.dataset.pal); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("button[data-cam]")) b.onclick = () => {
    if (b.dataset.cam === "reset") { camReset(); openPrefs(); return; }
    closePrefs(); camEdit(true);
  };
  for (const b of $("prefs").querySelectorAll("button[data-th]")) b.onclick = () => { setTheme(b.dataset.th); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("button[data-sni]")) b.onclick = () => { setSnowIcon(b.dataset.sni === "on"); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("button[data-snk]")) b.onclick = () => { setSnowShow(b.dataset.snk); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("button[data-snm]")) b.onclick = () => { setSnowMove(b.dataset.snm); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("button[data-tools]")) b.onclick = () => { setTools(b.dataset.tools); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("button[data-ping]")) b.onclick = () => { setPing(b.dataset.ping, null); openPrefs(); pingDemo(); };
  for (const b of $("prefs").querySelectorAll("button[data-psnd]")) b.onclick = () => { setPing(null, +b.dataset.psnd); openPrefs(); if (PING_SND) alertBeep(1, 0, null, SAY_DEMO); };
  for (const b of $("prefs").querySelectorAll("button[data-pson]")) b.onclick = () => (b.dataset.pson === "on" ? alertBeep(1, 0, null, SAY_DEMO) : alertBeep(0, 1, null, SAY_OFF));
  for (const b of $("prefs").querySelectorAll("button[data-psay]")) b.onclick = () => { setPing(null, null, b.dataset.psay === "1"); openPrefs(); if (PING_SAY) alertBeep(1, 0, null, SAY_DEMO); };
  for (const b of $("prefs").querySelectorAll("button[data-wxmv]")) b.onclick = () => { setWxMove(b.dataset.wxmv === "1"); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("button[data-alpop]")) b.onclick = () => { setAlpop(+b.dataset.alpop); openPrefs(); if (ALPOP) popDemo(); };
  for (const b of $("prefs").querySelectorAll("button[data-alpopd]")) b.onclick = () => popDemo();
  for (const b of $("prefs").querySelectorAll("button[data-pdemo]")) b.onclick = () => pingDemo();
  for (const b of $("prefs").querySelectorAll("button[data-alrail]")) b.onclick = () => { setAlRail(b.dataset.alrail); openPrefs(); };
  for (const b of $("prefs").querySelectorAll("#pf-rng")) b.onchange = () => { const [f, h] = RNG_OPTS[+b.value]; setRange(f, h); openPrefs(); };
  // 초단기예측 이미지 길이 — 수집 설정(서버 qpf.ahead). 다음 발표분부터 그만큼 받는다
  for (const b of $("prefs").querySelectorAll("button.pf-on")) b.onclick = async () => {
    await putOff(b.dataset.id === "*" ? [] : offList().filter(x => x.id !== b.dataset.id));
    openPrefs();
  };
  for (const b of $("prefs").querySelectorAll("#pf-ahead")) b.onchange = async () => {
    const v = +b.value;
    try {
      const r = await fetch("/api/settings/qpf", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ahead: v }) });
      if (r.ok) QCFG_AHEAD = (await r.json()).qpf.ahead;
    } catch {}
    openPrefs();
  };
  $("prefs").querySelector('.dp button[data-a="date"]').onclick = () => { setRange("date", null, datePicked("pf-date")); openPrefs(); };
  fillDemo($("pf-demo"));
}
/* 오른쪽 위 도구 — 이 화면(브라우저)마다 기억. 기본은 '마우스를 움직이면'(벽면 화면이 깔끔하게) */
let TOOLS = "auto", TOOLS_T = null;
try { TOOLS = localStorage.getItem("gn-map-tools") || "auto"; } catch {}
function setTools(v) {
  TOOLS = v;
  try { localStorage.setItem("gn-map-tools", v); } catch {}
  document.body.classList.toggle("tools-hide", v === "hide");
  document.body.classList.toggle("tools-auto", v === "auto");
  if (V) placeSnowList();
}
setTools(TOOLS);
function toolsWake() {                    // 잠깐(2.5초) 보였다가 다시 숨는다
  if (TOOLS !== "auto") return;
  document.body.classList.add("moving");
  clearTimeout(TOOLS_T);
  // 단추 밑으로 비킨 쌓인 눈 목록을 보고 있으면 그대로 둔다(손 밑에서 올라가 버리지 않게)
  TOOLS_T = setTimeout(function off() { if ($("snowlist")?.matches(".lo:hover")) TOOLS_T = setTimeout(off, 1000); else document.body.classList.remove("moving"); }, 2500);
}
document.addEventListener("pointermove", toolsWake);
toolsWake();                               // 처음 뜰 때 한 번 보여 준다 — 거기 있다는 걸 알게
function closePrefs() { $("prefs").hidden = true; }
$("prefs").addEventListener("click", ev => { if (ev.target.id === "prefs") closePrefs(); });

/* ── 업데이트 — 종합 화면 설정 › 업데이트와 같은 API(app/update.py · app/serverupdate.py) ──
   이 PC: /api/update(git fetch) → /api/update/pull(--ff-only) → 화면만이면 새로고침, 파이썬이면 /api/update/restart(run.bat 이 다시 띄운다).
   서버(언레이드 도커): /api/server-update 에 부탁만 한다(state/update/request) — 1분마다 도는 예약 작업이 deploy.sh 로 갱신.
   ⚠️ 확인 실패를 '최신'으로 읽지 않는다 — 인터넷이 막힌 PC 에서 '최신이다'라고 적으면 거짓말이 된다.
   ⚠️ 설정창은 무엇을 누를 때마다 통째로 다시 그린다(openPrefs) — 그래서 상태를 UPD 에 두고 updHtml 이 거기서 그린다 */
const UPD = { srv: null, pc: null, loading: false, msg: "", smsg: "", wait: null };
const escH = t => String(t ?? "").replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));   // 속성값에도 쓴다
function updHtml() {
  const row = (k, v) => `<div class="row"><span class="k">${k}</span><span class="uv">${v}</span></div>`;
  let h = "";
  const s = UPD.srv;
  if (s?.available) {
    const busy = s.deploying || s.requested, L = s.last;
    h += `<div class="usub">서버(언레이드)</div>`
      + row("지금 판", `<code>${escH(s.version || s.running || "—")}</code>`)
      + row("GitHub", s.remote ? `<code>${escH(s.remote)}</code> <span class="hint">${escH(s.checked_at || "")} 확인</span>` : `<span class="warnx">확인 못 함</span>`)
      + (s.behind ? row("새 판", `<b>${s.behind}개</b> 밀려 있다<div class="hint">${(s.commits || []).map(c =>
          `<div>· <code>${escH(c.h)}</code> ${escH(c.at)} ${escH(c.s)}</div>`).join("")}</div>`)
        : s.remote ? row("상태", "최신이다") : "")
      + (s.updater_stale ? row("주의", `<span class="warnx">갱신 장치가 ${Math.round(s.updater_age_s / 60)}분째 조용하다</span>
          <div class="hint">언레이드 예약 작업이 안 돈다 — <code>bash …/deploy/unraid/updater.sh --install</code></div>`) : "")
      + (busy ? row("진행", `<b>${s.deploying ? "갱신 중… (1~2분, 화면이 잠깐 끊긴다)" : "부탁함 — 1분 안에 시작한다"}</b>`) : "")
      + (L ? row("마지막 갱신", `${L.ok ? "" : `<span class="warnx">실패</span> `}${escH(L.done || L.at)} → <code>${escH(L.version)}</code>
          <details><summary class="hint">기록</summary><pre class="hint">${escH(L.log)}</pre></details>`) : "")
      + row("", `<button class="ubtn" data-upd="srv-check"${busy ? " disabled" : ""}>다시 확인</button><button class="ubtn pri" data-upd="srv-go"${
          busy || s.updater_stale ? " disabled" : ""}>서버 갱신</button><span class="hint">${escH(UPD.smsg || "GitHub 최신 판으로 다시 빌드해 띄운다")}</span>`);
  }
  const u = UPD.pc;
  if (!u) return h + row("", `<span class="note">${UPD.loading ? "확인하는 중…" : "—"}</span>`);
  if (u.fail) return h + row("이 PC", `<span class="warnx">확인하지 못했다</span> <span class="hint">${escH(u.fail)}</span>`);
  // 서버(도커)는 git 저장소가 아니다 — 서버 갱신 칸이 대신한다. 그때는 이 PC 칸을 비운다
  if (!u.available) return h + (s?.available ? "" : row("", `<span class="note">${escH(u.reason || "업데이트를 쓸 수 없다")}</span>`));
  const hd = u.here || {};
  h += (s?.available ? `<div class="usub">이 PC</div>` : "")
    + row("지금 버전", `<code>${escH(hd.sha || "—")}</code> <span class="hint">${escH(hd.at || "")}</span><div class="hint">${escH(hd.subject || "")}</div>`)
    + (u.error ? row("확인", `<span class="warnx">확인 실패</span><div class="hint">${escH(u.error)}</div>`)
      : u.behind ? row("새 버전", `<b>${u.behind}개</b> 밀려 있다<div class="hint">${(u.incoming || []).map(l => `<div>· ${escH(l)}</div>`).join("")}</div>`)
      : row("상태", `최신이다 <span class="hint">${escH(u.checked_at || "")} 확인</span>`))
    + (u.dirty ? row("주의", `<span class="warnx">이 PC 에서 고친 파일이 있다</span><div class="hint">${(u.dirty_files || []).map(f => `<div>· ${escH(f)}</div>`).join("")}
        새 버전이 <b>같은 파일</b>을 건드리면 받기가 실패한다. 고친 것을 되돌리거나 그대로 두고 쓴다.</div>`) : "")
    + (u.ahead ? row("", `<span class="hint">이 PC 에만 있는 커밋이 ${u.ahead}개 있다</span>`) : "")
    + row("", `<button class="ubtn" data-upd="pc-check"${UPD.loading ? " disabled" : ""}>다시 확인</button><button class="ubtn pri" data-upd="pc-pull"${
        u.behind && !u.error && !UPD.loading ? "" : " disabled"}>지금 받기</button><span class="hint">${UPD.msg}</span>`);
  return h;
}
const updPaint = () => { const b = $("pf-upd"); if (b) b.innerHTML = updHtml(); };
async function loadSrvUpd() {
  try { UPD.srv = await getJson("/api/server-update"); } catch { UPD.srv = null; }
  updPaint();
}
async function loadUpd(check) {
  UPD.loading = true; UPD.msg = ""; updPaint();
  await loadSrvUpd();
  try { UPD.pc = await getJson(`/api/update?check=${!!check}`); } catch (e) { UPD.pc = { fail: e.message }; }
  UPD.loading = false; updPaint();
}
async function askServer(action) {
  const r = await fetch("/api/server-update", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ action }) });
  if (!r.ok) throw new Error((await r.json().catch(() => ({}))).detail || r.status);
  return r.json();
}
async function updAct(a) {
  if (a === "pc-check") return loadUpd(true);
  if (a === "srv-check") {
    try { await askServer("check"); UPD.smsg = "부탁함 — 1분 안에 GitHub 를 본다"; } catch (e) { UPD.smsg = e.message; }
    updPaint(); setTimeout(loadSrvUpd, 65000);
    return;
  }
  if (a === "srv-go") {
    const s = UPD.srv || {};
    if (!confirm((s.behind ? `새 판 ${s.behind}개로 서버를 갱신합니다.` : "새 판이 없습니다. 그래도 서버를 다시 빌드해 띄울까요?")
                 + "\n\n1~2분 동안 서버 화면이 끊깁니다.")) return;
    try { await askServer("deploy"); } catch (e) { UPD.smsg = "부탁하지 못했다: " + e.message; updPaint(); return; }
    const from = s.version || s.running, t0 = Date.now();
    UPD.smsg = "부탁함 — 1분 안에 시작한다";
    await loadSrvUpd();
    clearInterval(UPD.wait);
    // 끝날 때까지 본다 — 도는 동안 서버가 내려가 응답이 끊긴다. 다시 살아나 판이 바뀌면(또는 마지막 갱신이 새로 적히면) 끝
    UPD.wait = setInterval(async () => {
      let j = null;
      try { j = await getJson("/api/server-update"); } catch {}
      UPD.smsg = j ? (j.deploying ? "갱신 중…" : j.requested ? "곧 시작…" : "") : `다시 띄우는 중… ${Math.round((Date.now() - t0) / 1000)}초`;
      if (j) UPD.srv = j;
      if (j && !j.deploying && !j.requested && j.last && (j.version !== from || Date.parse(j.last.done) > t0 - 60000)) {
        clearInterval(UPD.wait); UPD.smsg = "";
        updPaint();
        if (j.last.ok && confirm(`서버를 ${j.version} 으로 갱신했습니다. 화면을 새로고침할까요?`)) location.reload();
        return;
      }
      if (Date.now() - t0 > 6 * 60000) { clearInterval(UPD.wait); UPD.smsg = "6분이 지나도 끝나지 않았다 — 서버를 확인하세요"; }
      updPaint();
    }, 4000);
    return;
  }
  if (a !== "pc-pull") return;
  UPD.loading = true; UPD.msg = "받는 중…"; updPaint();
  let r;
  try { r = await fetch("/api/update/pull", { method: "POST" }).then(x => x.json()); }
  catch (e) { UPD.loading = false; UPD.msg = "받지 못했다: " + escH(e.message); updPaint(); return; }
  UPD.loading = false;
  if (!r.ok) { UPD.msg = `<span class="warnx">${escH(r.error || "받지 못했다")}</span>`; updPaint(); return; }
  try { UPD.pc = await getJson("/api/update?check=false"); } catch {}
  if (!r.changed.length) { UPD.msg = escH(r.note || "이미 최신이다"); updPaint(); return; }
  UPD.msg = `${r.changed.length}개 파일을 받았다`;
  // 새 의존성은 받는 자리에서 서버가 깔았다. 실패했으면 숨기지 않는다 — 다시 띄워도 그 기능만 실패로 남는다
  let depNote = "";
  if (r.deps?.ok) UPD.msg += " · 새 구성요소 설치함";
  else if (r.deps) {
    depNote = "\n\n⚠️ 새 구성요소를 깔지 못했다: " + (r.deps.error || "") + "\n   다시 띄워도 그 기능만 실패로 남는다. run.bat 창을 닫고 새로 띄우면 다시 깐다.";
    UPD.msg += ` · <span class="warnx">새 구성요소 설치 실패</span>`;
  }
  updPaint();
  // 화면만 바뀌었으면 새로고침, 파이썬이 바뀌었으면 서버를 다시 띄운다. ⚠️ 스크립트로 띄우지 않았으면 다시 안 살아난다 — 먼저 묻는다
  if (!r.restart) { if (confirm("화면이 바뀌었습니다. 새로고침할까요?")) location.reload(); return; }
  if (!confirm("서버 코드가 바뀌었습니다. 지금 서버를 다시 띄울까요?\n\n(run.bat / run.command 로 띄운 경우에만 자동으로 다시 살아납니다.\n"
               + " 직접 실행 중이라면 손으로 다시 띄우세요.)" + depNote)) return;
  UPD.msg = "다시 띄우는 중…"; updPaint();
  try { await fetch("/api/update/restart", { method: "POST" }); } catch {}
  for (let i = 0; i < 40; i++) {          // 다시 뜰 때까지 기다렸다가 새로고침한다
    await new Promise(ok => setTimeout(ok, 1000));
    try { await fetch("/api/status", { cache: "no-store" }); location.reload(); return; } catch {}
  }
  UPD.msg = `<span class="warnx">다시 뜨지 않았다 — 창을 확인하세요</span>`; updPaint();
}
/* ── 자료 받는 곳(설정) — 이 PC / 서버 / 서버 + 이 PC 스방. 종합 화면 설정 › 자료와 같은 /api/origin(이 PC 에 둔다) ── */
let ORIGIN = null;
const OG_NAME = { local: "이 PC 에서 수집", server: "서버에서 받기", mix: "서버 + 이 PC 스방" };
function originPaint(msg) {
  const st = $("pf-og-st");
  if (!st || !ORIGIN) return;
  document.querySelectorAll("#pf-og button").forEach(b => b.classList.toggle("on", b.dataset.og === ORIGIN.mode));
  const u = $("pf-og-url"); if (u && document.activeElement !== u) u.value = ORIGIN.url || "";
  st.innerHTML = msg || `지금: <b>${OG_NAME[ORIGIN.mode] || ORIGIN.mode}</b>` + (ORIGIN.mode === "local" ? (ORIGIN.collecting ? " · 이 PC 가 수집 중" : "")
    : ORIGIN.mode === "mix" ? ` · 기상청 자료는 ${escH(ORIGIN.url)}, 스방은 이 PC` : ` · ${escH(ORIGIN.url)} — 이 PC 수집 멈춤`);
}
async function loadOrigin() {
  try { ORIGIN = await getJson("/api/origin"); originPaint(); }
  catch (e) { const st = $("pf-og-st"); if (st) st.innerHTML = `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`; }
}
async function originTest() {
  const url = $("pf-og-url").value.trim();
  originPaint("확인 중…");
  try {
    const r = await fetch("/api/origin/test", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ url }) });
    const j = await r.json();
    const ok = r.ok && j.ok;
    originPaint(ok ? `됨 — 서버 수집 ${j.collect_ok.length}/${j.n} 정상` : `<span class="warnx">안 됨 — ${escH(j.error || j.detail || r.status)}</span>`);
    return ok;
  } catch (e) { originPaint(`<span class="warnx">안 됨 — ${escH(e.message)}</span>`); return false; }
}
async function originSet(mode) {
  const url = $("pf-og-url").value.trim();
  if (mode !== "local" && !(await originTest())) return;       // 연결되지 않는 서버로 바꾸면 화면이 텅 빈다
  try {
    const r = await fetch("/api/origin", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ mode, url }) });
    const j = await r.json();
    if (!r.ok) throw new Error(j.detail || r.status);
    location.reload();                                           // 자료가 통째로 다른 곳에서 오므로 다시 읽는다
  } catch (e) { originPaint(`<span class="warnx">저장 못 함 — ${escH(e.message)}</span>`); }
}
$("prefs").addEventListener("click", ev => {
  const t = ev.target;
  if (t.id === "pf-og-test") originTest();
  else if (t.closest?.("#pf-og") && t.dataset.og && ORIGIN && t.dataset.og !== ORIGIN.mode) originSet(t.dataset.og);
});
/* ── API 절약 모드(설정) — 기상청 호출 간격 ── */
let SAVER = null;
const SV_NAME = { alerts: "특보", rain: "강수", minute: "매분", forecast: "예보", qpf: "예측", bangjae: "스방", short: "단기", grid: "격자", odam: "실황", tide: "조위" };
function saverPaint(msg) {
  const st = $("pf-sv-st");
  if (!st || !SAVER) return;
  $("pf-sv-on")?.classList.toggle("on", !!SAVER.on);
  $("pf-sv-off")?.classList.toggle("on", !SAVER.on);
  $("pf-sv-al1")?.classList.toggle("on", !!SAVER.alerts);
  $("pf-sv-al0")?.classList.toggle("on", !SAVER.alerts);
  document.querySelectorAll("#pf-sv-min button").forEach(b => b.classList.toggle("on", +b.dataset.m === SAVER.min));
  const n = $("pf-sv-n"); if (n && document.activeElement !== n) n.value = SAVER.min;
  const f = s => s % 60 ? s + "초" : s / 60 + "분";
  const list = Object.entries(SAVER.intervals || {}).map(([k, v]) => `${SV_NAME[k] || k} ${f(v)}${SAVER.on && v !== SAVER.base[k] ? "↑" : ""}`).join(" · ");
  st.innerHTML = msg || `${SAVER.on ? `<b>켜 둠 — ${SAVER.min}분 이상</b>` : "꺼 둠 — 기본 주기"} · 지금 도는 주기: ${list}`;
}
async function loadSaver() {
  try { SAVER = await getJson("/api/settings/saver"); saverPaint(); }
  catch (e) { const st = $("pf-sv-st"); if (st) st.innerHTML = `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`; }
}
async function saverPut(body) {
  try {
    const r = await fetch("/api/settings/saver", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    const j = await r.json();
    if (!r.ok) throw new Error(j.detail || r.status);
    SAVER = j; saverPaint();
  } catch (e) { saverPaint(`<span class="warnx">${escH(e.message)}</span>`); }
}
$("prefs").addEventListener("click", ev => {
  const t = ev.target, id = t.id;
  if (id === "pf-sv-on") saverPut({ on: true });
  else if (id === "pf-sv-off") saverPut({ on: false });
  else if (id === "pf-sv-al1") saverPut({ alerts: true });
  else if (id === "pf-sv-al0") saverPut({ alerts: false });
  else if (id === "pf-sv-go") { const v = +$("pf-sv-n").value; if (v >= 1 && v <= 60) saverPut({ min: Math.round(v) }); else saverPaint(`<span class="warnx">1~60 분으로 쓴다</span>`); }
  else if (t.closest?.("#pf-sv-min") && t.dataset.m) saverPut({ min: +t.dataset.m });
});
/* ── AI 기준 근접 알림(설정) ── */
let ALERT = null;
function alertPaint(msg) {
  const st = $("pf-al-st");
  if (!st || !ALERT) return;
  $("pf-al-on")?.classList.toggle("on", !!ALERT.on);
  $("pf-al-off")?.classList.toggle("on", !ALERT.on);
  const l = ALERT.last || {};
  st.innerHTML = msg || [ALERT.ready ? "" : `<span class="warnx">텔레그램 키가 없다 — 설정 › 시스템 › API 키의 텔레그램 봇 토큰 · 채팅 번호</span>`,
    ALERT.on ? `<b>켜 둠</b>${l.at ? ` — 마지막 확인 ${l.at} · 본 것 ${l.seen}건 · 보낸 것 ${l.sent}건` : " — 아직 한 번도 안 돌았다(5분 안에)"}` : "꺼 둠",
    l.err ? `<span class="warnx">마지막 오류: ${escH(l.err)}</span>` : ""].filter(Boolean).join(" · ");
}
async function loadAlert() {
  try { ALERT = await getJson("/api/settings/ai-alert"); alertPaint(); }
  catch (e) { const st = $("pf-al-st"); if (st) st.innerHTML = `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`; }
}
$("prefs").addEventListener("click", async ev => {
  const id = ev.target.id;
  if (id !== "pf-al-on" && id !== "pf-al-off" && id !== "pf-al-test") return;
  const st = $("pf-al-st");
  try {
    if (id === "pf-al-test") {
      st.textContent = "보내는 중…";
      const r = await fetch("/api/ai/alert-test", { method: "POST" });
      const j = await r.json();
      if (!r.ok) throw new Error(j.detail || r.status);
      alertPaint("시험 알림을 보냈다 — 텔레그램을 확인한다");
      return;
    }
    const r = await fetch("/api/settings/ai-alert", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ on: id === "pf-al-on" }) });
    const j = await r.json();
    if (!r.ok) throw new Error(j.detail || r.status);
    ALERT = j; alertPaint();
  } catch (e) { alertPaint(`<span class="warnx">${escH(e.message)}</span>`); }
});
/* ── AI 답변(설정) — 자유 질문을 누가 답할지 ── */
const LLM_NAME = { "claude-api": "Claude API", "claude-cli": "Claude", local: "로컬", openai: "기타(OpenAI 호환)" };
function llmPaint(j, msg) {
  const st = $("pf-llm-st");
  if (!st) return;
  if (j) {
    document.querySelectorAll("#pf-llm button").forEach(b => b.classList.toggle("on", b.dataset.m === j.mode));
    $("pf-llm-loc").style.display = j.mode === "local" ? "" : "none";
    $("pf-llm-url").placeholder = j.local_url;
    if (document.activeElement !== $("pf-llm-url")) $("pf-llm-url").value = j.url || "";
    if (document.activeElement !== $("pf-llm-model")) $("pf-llm-model").value = j.model || "";
  }
  st.innerHTML = msg || [j.now ? `지금 답하는 쪽: <b>${LLM_NAME[j.now] || j.now}</b>` : "<b>꺼짐</b> — 예상 질문만",
    j.mode === "auto" && `환경변수 ${j.env ? LLM_NAME[j.env] : "없음"}`,
    j.mode === "local" && (j.up ? `서버 켜져 있음${j.models?.length ? ` · ${escH(j.models.join(", "))}` : ""}`
      : j.starting ? "서버 켜는 중 — 모델을 올리는 데 10~20초"
      : `<span class="warnx">서버가 꺼져 있다(${escH(j.url || j.local_url)})${j.start_err ? ` — ${escH(j.start_err)}` : ""}</span> <button id="pf-llm-start" type="button">켜기</button>`),
    j.mode === "openai" && j.env !== "openai" && `<span class="warnx">GN_AI_URL 이 없으면 답하지 못한다</span>`].filter(Boolean).join(" · ");
}
async function loadLlm() {
  try { llmPaint(await getJson("/api/settings/ai-llm")); }
  catch (e) { llmPaint(null, `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`); }
}
async function llmPut(body) {
  try {
    const r = await fetch("/api/settings/ai-llm", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    const j = await r.json();
    if (!r.ok) throw new Error(j.detail || r.status);
    llmPaint(j);
    if (j.starting) llmWait(15);
    if (AIW.open) aiLoad();
  } catch (e) { llmPaint(null, `<span class="warnx">저장하지 않았다 — ${escH(e.message)}</span>`); }
}
/* 켜는 중이면 2초마다 다시 본다(30초까지) */
async function llmWait(n) {
  await new Promise(r => setTimeout(r, 2000));
  try {
    const j = await getJson("/api/settings/ai-llm");
    if (!j.up && n > 1) { llmPaint({ ...j, starting: true }); return llmWait(n - 1); }
    llmPaint(j);
  } catch (e) { llmPaint(null, `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`); }
}
async function llmStart() {
  try {
    const r = await fetch("/api/settings/ai-llm/start", { method: "POST" });
    const j = await r.json();
    if (!r.ok) throw new Error(j.detail || r.status);
    llmPaint(j);
    if (j.starting) llmWait(15);
  } catch (e) { llmPaint(null, `<span class="warnx">켜지 못했다 — ${escH(e.message)}</span>`); }
}
$("prefs").addEventListener("click", ev => {
  const t = ev.target, v = () => ({ url: $("pf-llm-url").value, model: $("pf-llm-model").value });
  if (t.closest?.("#pf-llm") && t.dataset.m) llmPut({ mode: t.dataset.m, ...v() });
  else if (t.id === "pf-llm-save") llmPut({ mode: "local", ...v() });
  else if (t.id === "pf-llm-start") llmStart();
});
/* ── 연락처 잠금(설정) ── */
function pinPaint(j, msg) {
  const st = $("pf-pin-st");
  if (st) st.innerHTML = msg || `${j.locked ? "<b>잠금</b>" : '<span class="warnx">잠금 없음</span>'} · 연락처 파일 ${j.file ? "있음" : "없음"}${!j.locked && j.file ? ' — <span class="warnx">누구나 열 수 있다</span>' : ""}`;
}
async function loadPin() {
  try { pinPaint(await getJson("/api/settings/contacts-pin")); } catch (e) { pinPaint(null, `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`); }
}
$("prefs").addEventListener("click", async ev => {
  if (ev.target.id !== "pf-pin-save") return;
  const old = $("pf-pin-old").value, nw = $("pf-pin-new").value;
  try {
    const r = await fetch("/api/settings/contacts-pin", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ old, new: nw }) });
    const j = await r.json();
    if (!r.ok) throw new Error(j.detail || r.status);
    try { nw ? localStorage.setItem("gn-ct-pin", nw) : localStorage.removeItem("gn-ct-pin"); } catch {}
    $("pf-pin-old").value = $("pf-pin-new").value = "";
    pinPaint(j);
  } catch (e) { pinPaint(null, `<span class="warnx">바꾸지 않았다 — ${escH(e.message)}</span>`); }
});
/* ── AI 위키 폴더(설정) ── */
function wikiPaint(w, msg) {
  const st = $("pf-wiki-st");
  if (!st) return;
  st.innerHTML = msg || (w.ok ? `<b>쓰는 중</b> — ${escH(w.path)} · 문서 ${w.md}개 · 우려지역 CSV ${w.csv ? "있음" : "없음"} · 판정값 CSV ${w.rules ? "있음" : '<span class="warnx">없음 — 기본값으로 판정</span>'} · 출처 ${w.source}`
    : `<span class="warnx">못 쓴다</span> — ${escH(w.path)} (${!w.dir ? "폴더가 없다" : !w.lookup ? "tools/lookup.py 가 없다" : "문서가 없다"}) · 출처 ${w.source}`);
}
async function loadWiki() {
  try {
    const w = await getJson("/api/settings/ai-wiki");
    if ($("pf-wiki")) { $("pf-wiki").value = w.source === "설정" ? w.path : ""; $("pf-wiki").placeholder = `비우면 ${w.source === "설정" ? "기본" : w.source}`; }
    wikiPaint(w);
  } catch (e) { wikiPaint(null, `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`); }
}
$("prefs").addEventListener("click", async ev => {
  if (ev.target.id !== "pf-wiki-save") return;
  const b = ev.target;
  b.disabled = true;
  try {
    const res = await fetch("/api/settings/ai-wiki", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ path: $("pf-wiki").value }) });
    const j = await res.json();
    if (!res.ok) throw new Error(j.detail || res.status);
    wikiPaint(j);
    if (AIW.open) aiLoad();
  } catch (e) { wikiPaint(null, `<span class="warnx">저장하지 않았다 — ${escH(e.message)}</span>`); }
  b.disabled = false;
});
/* API 키 — 값은 받아 오지 않고 설정 여부 · 끝 네 글자만. 두 가지다(server/src/keys.rs):
   운영 서버(나스, j.win) = 여기서 넣은 값이 배포 설정을 이기고, 저장하면 서버가 스스로 다시 켜진다 · PC 자체 수집 = 그 PC 의 키 파일에 쓰고 다시 켤 때 반영 */
let KEYS_WORK = false;   // 저장 · 다시 켜기를 기다리는 동안 — 단추를 잠근다
const keysHow = j => j.win
  ? `나스의 키 폴더(<code>gn-monitor-rs/keys</code>)에 저장하고, 서버가 스스로 다시 켜져(10초쯤) 새 값을 쓴다. 여기서 넣은 값이 배포 설정(<code>final.env</code>)을 이긴다.
      [지우기]는 여기서 넣은 값을 없애 배포 설정 값으로 돌아간다. 값은 다시 보여 주지 않고 끝 네 글자만 보인다.`
  : `이 서버의 키 파일에 저장하고, 서버를 다시 켤 때부터 쓴다. 배포 설정에 있는 키는 그 값이 이긴다. 값은 다시 보여 주지 않고 끝 네 글자만 보인다.`;
/* 줄 아래 한 줄 — 만료 · 상태 · 발급처 · 정리 문서(docs/api/*.md 맨 위 칸에서 읽어 온 것) */
function keyInfo(k, win) {
  const d = k.dday, ex = k.expire
    ? (d == null ? escH(k.expire) : `<span${d <= 30 ? ' class="warnx"' : ""}>만료 ${escH(k.expire)} (${d >= 0 ? `D-${d}` : `${-d}일 지남`})</span>`)
    : '<span class="warnx">만료일 미기재</span>';
  return [k.host && `<b>${escH(k.host)}</b> 주소`, win && k.set && (k.screen ? "여기서 넣은 값" : "배포 설정 값"), ex, k.state && escH(k.state), k.acct && `계정 ${escH(k.acct)}`,
    /^https:\/\//.test(k.site) && `<a href="${escH(k.site)}" target="_blank" rel="noopener">발급처 ↗</a>`,
    `<a href="/api/keydoc/${escH(k.doc)}" target="_blank" rel="noopener">정리 문서 ↗</a>`].filter(Boolean).join(" · ");
}
const keysMsg = msg => `<div class="row" id="pf-keys-msg"${msg ? "" : " hidden"}><span class="k" style="width:190px"></span><span class="note" role="status">${msg}</span></div>`;
/* msg 는 누른 키(name) 바로 아래, 없으면 맨 아래 */
function keysPaint(j, msg = "", name = "") {
  const box = $("pf-keys"), how = $("pf-keys-how");
  if (!box) return;
  const say = keysMsg(msg);
  if (how && j) how.innerHTML = keysHow(j) + (j.trouble ? ` <span class="warnx">${escH(j.trouble)}</span>` : "");
  box.innerHTML = (j?.keys || []).map(k => `<div class="row" data-key="${k.name}"><span class="k" style="width:190px" title="${escH(k.use)}">${escH(k.label)}</span>
      <span class="note" style="width:84px">${k.set ? `설정됨${k.tail ? ` ···${escH(k.tail)}` : ""}` : "없음"}</span>
      <input type="password" autocomplete="off" spellcheck="false" placeholder="새 값" style="flex:1;min-width:0;font:inherit"${j.demo ? " disabled" : ""}>
      <button type="button" data-ks="save"${j.demo ? " disabled" : ""}>저장</button>${k.set || k.note ? `<button type="button" data-ks="del"${j.demo ? " disabled" : ""}>지우기</button>` : ""}</div>
      <div class="row"><span class="k" style="width:190px"></span><span class="note">${keyInfo(k, j.win)}${k.note ? ` · <span class="warnx">${escH(k.note)}</span>` : ""}</span></div>${k.name === name ? say : ""}`).join("")
    + ((j?.keys || []).some(k => k.name === name) ? "" : say);
  if (KEYS_WORK) keysLock(true);
}
function keysLock(on) {
  KEYS_WORK = on;
  document.querySelectorAll("#pf-keys button, #pf-keys input").forEach(b => { b.disabled = on; });
}
function keysSay(msg) {
  const m = $("pf-keys-msg");
  if (m) { m.hidden = !msg; m.lastElementChild.innerHTML = msg; }
}
/* 서버가 다시 켜질 때까지 본다 — 켠 표지(boot)가 바뀌면 다시 켜진 것이다. 보고서를 만들고 있으면 그것이 끝난 뒤라 1분을 세지 않는다 */
async function keysWait(was, name, del, tail, more) {
  let t0 = Date.now();
  const end = t0 + 40 * 60e3;
  while (Date.now() < end) {
    await new Promise(ok => setTimeout(ok, 1500));
    const j = await fetch("/api/keys", { cache: "no-store" }).then(r => r.ok ? r.json() : null).catch(() => null);
    if (j && j.boot !== was) {
      const k = j.keys.find(x => x.name === name) || {}, now = k.tail ? ` — 끝 네 글자 ···${escH(k.tail)}` : "";
      keysLock(false);
      keysPaint(j, del ? (k.screen ? `<span class="warnx">지웠는데 아직 쓰이고 있다</span>` : k.set ? `지웠다 — 이제 배포 설정 값을 쓴다${now}` : "지웠다 — 이제 이 키는 없다")
        : k.screen && k.tail === tail ? `적용됐다${now}${k.host ? ` · ${escH(k.host)} 주소` : ""}.${more}`
        : `<span class="warnx">저장했지만 쓰이지 않는다${k.note ? "" : now}</span>`, name);
      return;
    }
    if (j?.waiting) { t0 = Date.now(); keysSay(`${del ? "지웠다" : "저장했다"} — 만들고 있는 보고서가 끝나면 서버를 다시 켠다. 그때까지는 앞의 값을 쓴다`); }
    else if (Date.now() - t0 > 60e3) keysSay(`<span class="warnx">${j ? "1분이 지나도 서버가 다시 켜지지 않아 아직 앞의 값을 쓴다" : "1분이 지나도 서버가 다시 뜨지 않는다"}</span>
      — 까닭은 나스에서 <code>docker logs --tail 50 gn-monitor-rs</code>. 새 값 때문이면 서버가 스스로 배포 설정 값으로 돌아온다. 계속 보고 있다…`);
  }
  keysLock(false);
}
async function loadKeys() {
  try {
    const j = await getJson("/api/keys");
    keysPaint(j, j.restarting ? "바꾼 키로 서버를 다시 켜려고 기다리는 중이다…" : "");
  } catch (e) { keysPaint(null, `<span class="warnx">못 읽었다 — ${escH(e.message)}</span>`); }
}
$("prefs").addEventListener("click", async ev => {
  const b = ev.target.closest?.("button[data-ks]");
  if (!b) return;
  const row = b.closest("[data-key]"), name = row.dataset.key, del = b.dataset.ks === "del";
  const value = del ? "" : row.querySelector("input").value.trim();
  if (KEYS_WORK) return;
  if (!del && !value) { keysPaint(await getJson("/api/keys").catch(() => null), "새 값을 넣고 저장한다(지우려면 '지우기').", name); return; }
  keysLock(true);
  // 누른 줄 아래에 진행을 적는다(목록은 그대로 두고)
  $("pf-keys-msg")?.remove();
  row.nextElementSibling.insertAdjacentHTML("afterend", keysMsg(""));
  keysSay(name === "ORG_API_KEY" && !del ? "기상청에 이 키를 물어보는 중이다(10초쯤)…" : del ? "지우는 중이다…" : "저장하는 중이다…");
  try {
    const res = await fetch("/api/keys", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, value }) })
      .catch(() => { throw new Error("서버에 닿지 않는다"); });
    // 서버 자료를 받아 보는 PC 화면은 읽기만 넘긴다(origin.rs) — 그 PC 의 키 파일을 대신 바꾸지 않는다
    if (res.status === 405) throw new Error("이 PC 화면에서는 바꾸지 못한다. 나스 화면(gisang.day)에서 바꾼다");
    const j = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(j.detail || res.status);
    const more = j.msg ? ` ${escH(j.msg)}.` : "";
    if (j.win && (j.restart || j.restarting)) {
      row.querySelector("input").value = "";
      keysSay(`${del ? "지웠다" : "저장했다"} — 서버를 다시 켜는 중(10초쯤)…${more}`);
      await keysWait(j.boot, name, del, j.tail, more);
      return;
    }
    keysLock(false);
    const note = j.keys.find(k => k.name === name)?.note;   // 저장했지만 쓰지 않는 까닭(짝이 없음 …)
    keysPaint(j, j.win ? (del ? "지웠다 — 쓰던 값은 그대로다." : note ? escH(note) : "저장했다 — 이미 쓰고 있는 값이다.") + (note ? "" : more)
      : del ? "지웠다 — 서버를 다시 켤 때부터 빠진다." : "저장했다 — 서버를 다시 켤 때부터 쓰인다.", name);
  } catch (e) {
    keysLock(false);
    keysSay(`<span class="warnx">${del ? "지우지" : "저장하지"} 않았다 — ${escH(e.message)}</span>`);
  }
});
$("prefs").addEventListener("click", ev => { const b = ev.target.closest?.("button[data-upd]"); if (b && !b.disabled) updAct(b.dataset.upd); });


/* ── PC 판 내려받기 — gisang.day /rep/release/… = 보고서 서버 배포 거울(jaenan_rs server/src/release.rs). github.com 은 막힐 때 다른 길 ── */
const PC_DL = { ver: "", at: "", fail: "" };
const PC_GH = "https://github.com/Obsidiankorea/jaenan-report-release/releases/latest";
function pcDlHtml() {
  const a = (n, t, pri) => `<a class="ubtn${pri ? " pri" : ""}" href="/rep/release/app/${n}" download="${n}">${t}</a>`;
  const ver = PC_DL.ver ? `<code>${escH(PC_DL.ver)}</code> <span class="hint">${escH(PC_DL.at)} 받아 둠</span>`
    : `<span class="hint">${PC_DL.fail ? escH(PC_DL.fail) : "읽는 중…"}</span>`;
  return `<div class="row"><span class="k">지금 판</span><span class="uv">${ver}</span></div>
    <div class="row"><span class="k">윈도</span>${a("JaenanGisang-win-Setup.exe", "설치 파일 (.exe)", 1)}${a("JaenanGisang-win-Portable.zip", "설치 없이 (.zip)")}</div>
    <div class="row"><span class="k">맥</span>${a("JaenanGisang-osx-Setup.pkg", "설치 파일 (.pkg)", 1)}${a("JaenanGisang-osx-Portable.zip", "설치 없이 (.zip)")}</div>
    <div class="row"><span class="k"></span><span class="note">안 받아지면 <a href="${PC_GH}" target="_blank" rel="noopener">GitHub 릴리즈</a>에서 받는다. 맥에서 처음 열 때 «확인되지 않은 개발자»가 뜨면 오른쪽 누름 › 열기.</span></div>`;
}
async function loadPcDl() {
  try {
    const j = await getJson("/rep/release/status.json");
    PC_DL.ver = j.app || ""; PC_DL.at = j.at || ""; PC_DL.fail = PC_DL.ver ? "" : "아직 받아 둔 판이 없다";
  } catch (e) { PC_DL.ver = ""; PC_DL.fail = `기상 서버에 물어보지 못했다 — ${e.message}`; }
  const b = $("pf-pc"); if (b) b.innerHTML = pcDlHtml();
}
