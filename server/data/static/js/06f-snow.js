"use strict";
/* ── 눈 · 적설 — 기상청 적설관측(경남 55곳 남짓, /api/snow · 10분마다 수집) ──
   레이어 '눈 · 적설': 강수량은 비든 눈이든 같은 색 · 같은 눈금(눈은 녹은 물 ㎜라 기준이 같다)이다. 지금 눈이 오는 시군은 이름 옆에 눈 내리는 구름(비/눈이면 눈송이 + 빗방울, 05 drawMarks),
   눈이 오는 땅(동네예보 실황 강수형태)에는 옅은 점무늬를 얹는다. ⚠️ 예전에는 눈은 노랑 면 · 비/눈은 청록 면에 자기 눈금을 따로 뒀다 — 같은 양인데 색도 자도 달랐고, 노랑이 주의보와 겹쳤다(12-26 뺌) ·
   적설계는 점 + "❄ 9.7cm" 딱지(산지는 ▲) · 지도 위쪽 목록(많은 순, 기온까지) · 누르면 가운데 전체 표. 숫자는 신적설(기본 오늘 0시부터) — 딱지를 오른쪽 클릭해 바꾼다(SNOW_KEY).
   눈이 관측되거나 대설특보가 나면 저절로 켠다(끄면 이 창에서는 그대로 끔).
   하위 '적설'(7 키): 시군 안쪽 테두리를 적설(같은 기준) 색으로 두른다 — 면은 비 · 눈 색 그대로라 둘이 같이 보인다(12-22, 전에는 비 색을 지우고 면을 덮었다). 지점은 0cm 까지 다 — 서부경남은 눈만 오는 날이 있어 시군을 확대해 볼 때.
   SNOW = { tm, active, alert: [시군], falling: [시군], pty: {시군: {snow, mix, rain: [읍면동]}}, stations: [{stn, name, sigun, lon, lat, ht, mt, sd, d3, d24, day, ta, ta_tm}], siguns: {시군: {sd, d3, d24, stn}} }
   ?snow=sample · 테스트(T)는 샘플(실제 관측 아님) */
const SNOW_SAMPLE = {
  tm: "샘플", sample: true, active: true, alert: ["거창"], falling: ["거창", "함양", "산청"],
  pty: { 거창: { snow: ["북상면", "위천면", "고제면", "주상면", "웅양면", "가북면", "거창읍", "마리면"], mix: ["남상면", "남하면", "신원면", "가조면"], rain: [] },
         함양: { snow: ["서상면", "서하면", "안의면"], mix: ["함양읍", "수동면"], rain: [] }, 산청: { snow: [], mix: ["시천면", "삼장면"], rain: ["단성면"] } },
  siguns: { 거창: { sd: 4.2, d3: 3.1, d24: 5.5, stn: "거창" }, 함양: { sd: 2.5, d3: 2.0, d24: 3.0, stn: "함양군" },
            산청: { sd: 1.0, d3: 0, d24: 1.0, stn: "산청" }, 합천: { sd: 0.5, d3: 0.5, d24: 0.5, stn: "합천" } },
  fc: { 합천: { k: "snow", h: "14", emd: ["가야면", "야로면"], n: 2 }, 산청: { k: "snow", h: "15", emd: ["시천면", "삼장면"], n: 2 } },
  changes: [{ tm: "샘플1040", sigun: "함양", from: "mix", to: "snow", emd: ["서상면", "서하면", "안의면"], n: 3 },
            { tm: "샘플1100", sigun: "산청", from: "rain", to: "mix", emd: ["시천면", "삼장면"], n: 2 }],
  stations: [
    { stn: "946", name: "북상", sigun: "거창", lon: 127.8183, lat: 35.7798, ht: 325, sd: 7.5, d3: 4.0, d24: 8.0, day: 7.0, ta: -4.4 },
    { stn: "284", name: "거창", sigun: "거창", lon: 127.9099, lat: 35.6674, ht: 228, sd: 4.2, d3: 3.1, d24: 5.5, day: 4.5, ta: -2.7 },
    { stn: "264", name: "함양군", sigun: "함양", lon: 127.7454, lat: 35.5114, ht: 152, sd: 2.5, d3: 2.0, d24: 3.0, day: 2.5, ta: -2.9 },
    { stn: "289", name: "산청", sigun: "산청", lon: 127.8791, lat: 35.4130, ht: 138, sd: 1.0, d3: 0, d24: 1.0, day: 0.5, ta: -1.4 },
    { stn: "285", name: "합천", sigun: "합천", lon: 128.1699, lat: 35.5650, ht: 33, sd: 0.5, d3: 0.5, d24: 0.5, day: 0.5, ta: -0.5 },
    { stn: "872", name: "지리산", sigun: "산청", lon: 127.7563, lat: 35.3191, ht: 865, mt: true, sd: 12.0, d3: 3.0, d24: 9.0, day: 7.5, ta: -8 },
    { stn: "192", name: "진주", sigun: "진주", lon: 128.0400, lat: 35.1638, ht: 30, sd: 0, d3: 0, d24: 0, day: 0, ta: 0.6 },
  ],
};
let SNOW = Q.get("snow") === "sample" || test ? SNOW_SAMPLE : null, SNOW_OFF = false, SNOW_AUTO = false;
let SNBOX = [];                                         // 적설 딱지 자리(drawSnow — 서로 비키게)
const snowOn = () => !!(SNOW && OV.has("snow") && !CASE);
const snowOnly = () => snowOn() && OV.has("snowonly");
const snowTxt = v => (v >= 10 ? v.toFixed(0) : v.toFixed(1)).replace(/\.0$/, "");
const SNOW_ST = [0.5, 1, 3, 5, 10, 20, 30];                       // 적설 시군 테두리 색 — cm(대설 기준 5 · 20 · 산지 30 을 끊는다)
const SNOW_COL = ["#F5EEFC", "#E2CFF7", "#CDA9F0", "#B57FE6", "#9A55D6", "#7C33BC", "#5A1A94"];   // 보라 — 비 파랑과 갈리게
const snowCol = v => { let c = null; SNOW_ST.forEach((t, i) => { if (v >= t) c = SNOW_COL[i]; }); return c; };

/* 적설 숫자를 무엇으로 볼지 — 지도 딱지 · 위쪽 목록 · 시군 테두리 · 강수 누적 줄의 cm 가 모두 이 하나를 쓴다(사용자 12-29 "누적적설은 애매하다, 신적설로").
   기본 오늘 = 0시부터 새로 쌓인 눈(강수 누적처럼 0시에 0 으로 돌아간다). "rot" = 지도 딱지만 4초마다 네 값을 차례로. 딱지 · 목록 오른쪽 클릭이나 설정에서 고르고 이 브라우저에 기억 */
const SNOW_KEYS = { day: ["오늘", "오늘 신적설", "0시부터 새로 쌓인 눈"], d24: ["24시간", "24시간 신적설", "지난 24시간 동안 새로 쌓인 눈"],
  d3: ["3시간", "3시간 신적설", "지난 3시간 동안 새로 쌓인 눈"], sd: ["누적", "누적적설", "지금 땅에 쌓여 있는 눈의 깊이"] };
let SNOW_KEY = "day", SNOW_ROT = false, SNOW_CI = 0, SNOW_ROT_T = null, SNMK = [];      // SNMK = 딱지 · 점 자리(지도 좌표) — 마우스가 어느 적설계 위인지
try { const v = localStorage.getItem("gn-snow-key"); if (Object.hasOwn(SNOW_KEYS, v)) SNOW_KEY = v; SNOW_ROT = localStorage.getItem("gn-snow-rot") === "1"; } catch {}
const snowV = s => s[SNOW_KEY], snowName = () => SNOW_KEYS[SNOW_KEY][1];
const snowSig = sg => (SNOW?.stations || []).filter(s => s.sigun === sg && !s.mt && snowV(s) > 0).sort((a, b) => snowV(b) - snowV(a))[0];   // 그 시군에서 가장 많은 곳(산지는 뺀다)
function setSnowShow(v) {
  if (v !== "rot") { SNOW_KEY = Object.hasOwn(SNOW_KEYS, v) ? v : "day"; try { localStorage.setItem("gn-snow-key", SNOW_KEY); } catch {} }
  snowRot(v === "rot");                                  // 하나를 고르면 번갈아 보기는 멈춘다
  buildLegend();
  if (CARDS && !CARDS.err) renderCards();
}
const snowMarkAt = (mx, my) => { const b = snowOn() && [...SNMK].reverse().find(b => mx >= b.x0 - 3 && mx <= b.x1 + 3 && my >= b.y0 - 3 && my <= b.y1 + 3); return b ? (SNOW.stations || []).find(s => s.stn === b.stn) : null; };
/* 적설계 오른쪽 클릭 — 그 지점의 네 값을 보이면서 무엇으로 볼지 고른다(사용자 12-29 "적설계 오른쪽 클릭이 가장 직관적"). s 가 없으면(목록 빈 곳) 뜻만. st = 같은 자리의 강수 관측소 */
function snowMenu(ev, s, st) {
  const pop = $("stn-pop"), f = v => v == null ? "결측" : v > 0 ? snowTxt(v) + "cm" : "0";
  pop.innerHTML = `<div class="g">${s ? `${escH(`${s.sigun} · ${s.name}`)} 적설계${s.mt ? ` ▲${Math.round(s.ht)}m` : ""}` : "적설 숫자"}</div><div class="note">지도와 위쪽 목록에 보일 값</div>`
    + Object.entries(SNOW_KEYS).map(([k, [, n, d]]) => `<button data-k="${k}" class="sk${!SNOW_ROT && k === SNOW_KEY ? " on" : ""}" title="${d}">${n}<small>${s ? f(s[k]) : ""}</small></button>`).join("")
    + `<button data-k="rot" class="sk${SNOW_ROT ? " on" : ""}" title="지도 딱지만 4초마다 오늘 · 24시간 · 3시간 · 누적 차례로">번갈아 보기<small>4초마다</small></button><div class="sep"></div>`
    + `<button data-a="tbl">전체 표</button><button data-a="why">ⓘ 뜻 · 기준</button>${st ? `<button data-a="stn">강수 관측소 ${escH(st.name)} 메뉴</button>` : ""}`;
  popAt(pop, ev, $("stage").getBoundingClientRect());
  void pop.offsetWidth; pop.classList.add("open");
  for (const b of pop.querySelectorAll("button")) b.onclick = e => {
    e.stopPropagation(); stnPop(null);
    if (b.dataset.k) setSnowShow(b.dataset.k);
    else if (b.dataset.a === "tbl") snowTable(s?.stn);
    else if (b.dataset.a === "why") snowInfo();
    else stnMenu(ev, st);
  };
}

/* 눈 오는 땅의 점무늬를 어디에 얹나 — "grid" 5km 격자(기상청 강수형태 칸 그대로, 기본) · "emd" 읍면동 전체(그 읍면동 대표 칸 하나로). 레이어 메뉴 '눈' 밑에서 고르고 이 브라우저에 기억.
   칸 값 SNOW.ptg(경남 상자 5km 칸마다 한 글자, 행 남→북: 0 없음 · 1 눈 · 2 비/눈 · 3 비)가 없는 옛 스냅숏 · 샘플은 읍면동 방식으로 물러선다 */
let SNOW_PAINT = "grid";
try { if (localStorage.getItem("gn-snow-paint") === "emd") SNOW_PAINT = "emd"; } catch {}
const snowGrid = () => SNOW_PAINT === "grid" && typeof SNOW?.ptg === "string" && SNOW.ptg.length === META?.grids?.dfs.w * META?.grids?.dfs.h;
function setSnowPaint(v) {
  SNOW_PAINT = v === "emd" ? "emd" : "grid";
  try { localStorage.setItem("gn-snow-paint", SNOW_PAINT); } catch {}
  renderLayers(); drawSnow();
}
/* 점무늬의 움직임(사용자 12-26) — still 멈춤(기본) · fall 천천히 내림 · none 무늬 없음(이름 옆 구름만). PC 마다 힘이 달라 이 브라우저에만 기억 */
let SNOW_MOVE = "still";
try { const v = localStorage.getItem("gn-snow-move"); if (v === "fall" || v === "none") SNOW_MOVE = v; } catch {}
const SNOW_MOVES = [["still", "멈춤", "점무늬를 그대로 둔다"], ["fall", "내림", "눈송이는 천천히, 비/눈의 빗줄기는 조금 빠르게 내린다"], ["none", "없음", "점무늬를 빼고 이름 옆 구름만 둔다"]];
function setSnowMove(v) {
  SNOW_MOVE = SNOW_MOVES.some(m => m[0] === v) ? v : "still";
  try { localStorage.setItem("gn-snow-move", SNOW_MOVE); } catch {}
  renderLayers(); drawSnow();
}
/* 이름 옆 눈 그림(움직이는 구름)을 보일지 — 열여덟 시군에 다 눈이 오면 움직이는 것이 너무 많다(사용자 12-28). 그림을 오른쪽 클릭하면 모두 숨는다.
   되돌리기: 범례의 눈 줄(숨겨도 흐리게 남는다) 오른쪽 클릭 · 지도 오른쪽 클릭 메뉴 · 레이어 메뉴 · 설정. 이 브라우저에만 기억 */
const SNOW_ICO = 1.2;                                   // 그림 크기 — 시군 이름 글자의 몇 배(1.8 은 너무 컸다, 사용자 12-28)
let SNOW_ICON = true, SNICON = [];                      // SNICON = 그림 자리(05 drawMarks — 지도 좌표)
try { SNOW_ICON = localStorage.getItem("gn-snow-icon") !== "off"; } catch {}
const SNOW_ICONS = [["on", "보이기", "지금 눈이 오는 시군 이름 옆에 눈 내리는 구름"], ["off", "숨기기", "구름을 모두 숨긴다 — 눈 오는 땅의 점무늬와 적설 숫자는 그대로"]];
function setSnowIcon(on) {
  SNOW_ICON = on;
  try { on ? localStorage.removeItem("gn-snow-icon") : localStorage.setItem("gn-snow-icon", "off"); } catch {}
  $("tip").hidden = true;
  renderLayers(); if (drawMarks()) drawLabels();
  toast(on ? "눈 그림을 다시 보인다" : "눈 그림을 숨겼다 — 범례의 눈이나 지도를 오른쪽 클릭하면 다시 보인다", on ? 2200 : 4500);
}
const snowIconAt = (mx, my) => SNICON.some(b => mx >= b.x0 - 5 && mx <= b.x1 + 5 && my >= b.y0 - 5 && my <= b.y1 + 5);   // 작은 그림이라 5씩 넉넉히
const snowPaintRow = () => { const on = OV.has("snow"), row = (name, key, now, opts) => `<div class="ly-it sub ly-snp${on ? "" : " off"}"><span></span><b>${name}</b><span class="seg">${opts
  .map(([v, l, t]) => `<button type="button" data-${key}="${v}" aria-pressed="${now === v}" title="${t}"${on ? "" : " disabled"}>${l}</button>`).join("")}</span></div>`;
  return row("이름 옆 그림", "sni", SNOW_ICON ? "on" : "off", SNOW_ICONS) + row("점무늬", "snp", SNOW_PAINT, [["grid", "격자", "기상청 강수형태 5km 칸 그대로"], ["emd", "읍면동 전체", "읍면동마다 대표 칸 하나로 통째로"]]) + row("움직임", "snm", SNOW_MOVE, SNOW_MOVES); };
/* ── 내리는 눈 · 비/눈 — 지도(#gl)와 글자(#over) 사이의 얇은 층(#fall) ──
   ⚠️ SVG 무늬를 움직이면 매 장 지도 글자까지 다시 칠한다. 여기서는 반복 무늬를 깐 판을 한 번만 그려 두고, 눈 오는 땅 모양 창(clip-path) 안에서
   미끄러뜨리기만 한다(CSS transform — 다시 칠하지 않는다). 모두 80ms 걸음으로 맞춰 1초에 12장 남짓이면 된다(css .fl).
   겹: 먼 눈(작고 느리게) · 가까운 눈(크고 조금 빠르게) / 비/눈은 먼 눈 + 빗줄기 */
const FALL_T = {                                        // w × h 한 칸, dx = 한 칸 내려가는 동안 옆으로 밀리는 만큼(칸 너비를 나누어 떨어지게) · 그림 = [x, y, 크기]
  far: { w: 78, h: 78, dx: -13, dots: [[7, 9, 1.2], [31, 4, 1], [56, 14, 1.3], [19, 30, 1.1], [44, 35, 1.2], [70, 41, 1], [8, 55, 1.2], [35, 61, 1.1], [60, 66, 1.2]] },
  near: { w: 96, h: 96, dx: -24, dots: [[20, 17, 1.9], [68, 40, 1.7], [38, 72, 2], [86, 84, 1.6]] },
  rain: { w: 78, h: 78, dx: -26, lines: [[18, 8, 9], [52, 27, 9], [30, 51, 9], [70, 62, 9]] },
};
function fallTile(id, sc, ink) {
  const { w, h, dx, dots = [], lines = [] } = FALL_T[id], n = Math.round(w / Math.abs(dx)), out = [];
  for (let r = 0; r < n; r++) {                         // 아래 칸일수록 옆으로 밀어 — 한 칸 내려가면 저와 똑같이 겹친다(이음매 없이)
    const at = (x, y, f) => { const X = ((x + r * dx) % w + w) % w, Y = y + r * h; for (const a of [-w, 0, w]) for (const b of [-n * h, 0, n * h]) if (X + a > -12 && X + a < w + 12 && Y + b > -12 && Y + b < n * h + 12) out.push(f(X + a, Y + b)); };
    for (const [x, y, q] of dots) at(x, y, (X, Y) => `<circle cx="${X}" cy="${Y}" r="${q}"/>`);
    for (const [x, y, q] of lines) at(x, y, (X, Y) => `<path d="M${X} ${Y}l${(q * dx / h).toFixed(2)} ${q}"/>`);
  }
  return { url: `url("data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${n * h}" fill="${ink}" stroke="none">${out.join("").replace(/<path /g, `<path fill="none" stroke="${ink}" stroke-width="1.6" stroke-linecap="round" `)}</svg>`)}")`,
    w: w * sc, h: n * h * sc, dx: dx * sc, dy: h * sc };
}
/* dots = "종류|dim" → 땅 모양(지도 좌표). null 이면 걷는다. 시각이 바뀌어 모양만 달라지면 창만 갈아 끼운다 — 내리던 것이 처음으로 튀지 않게 */
function drawFall(dots, sc) {
  const el = $("fall");
  if (!dots) { if (el.firstChild) el.innerHTML = ""; return; }
  const ink = getComputedStyle(document.documentElement).getPropertyValue("--sn-dot").trim(), look = `${ink}|${sc.toFixed(3)}`;
  if (drawFall.look !== look) { drawFall.look = look; drawFall.t = {}; for (const id in FALL_T) drawFall.t[id] = fallTile(id, sc, ink); el.innerHTML = ""; }
  for (const box of [...el.children]) if (!dots.has(box.dataset.k)) box.remove();
  for (const [key, d] of dots) {
    let box = [...el.children].find(b => b.dataset.k === key);
    if (!box) {
      const [k, dm] = key.split("|");
      box = document.createElement("div"); box.className = "fl" + dm; box.dataset.k = key;
      box.innerHTML = (k === "mix" ? ["far", "rain"] : ["far", "near"]).map(id => `<i class="${id}"></i>`).join("");
      el.append(box);
    }
    if (box.d === d) continue;
    box.d = d; box.style.clipPath = `path("${d}")`;
    // 판은 눈 오는 땅을 덮을 만큼만(지도 전체 크기로 두면 겹마다 화면 한 장씩 기억을 먹는다) + 한 바퀴 미끄러질 거리
    const m = document.createElementNS("http://www.w3.org/2000/svg", "path"); m.setAttribute("d", d); $("over").append(m);
    const q = m.getBBox(); m.remove();
    for (const p of box.children) {
      const t = drawFall.t[p.className], x = Math.floor(q.x / t.w) * t.w, y = Math.floor(q.y / t.h) * t.h;      // 무늬 한 장의 배수 자리에서 시작 — 모양이 바뀌어도 무늬는 제자리
      p.style.cssText = `left:${x.toFixed(2)}px;top:${(y - t.dy).toFixed(2)}px;width:${(q.x + q.width - x - t.dx).toFixed(2)}px;height:${(q.y + q.height - y + t.dy).toFixed(2)}px;`
        + `background-image:${t.url};background-size:${t.w.toFixed(2)}px ${t.h.toFixed(2)}px;--fx:${t.dx.toFixed(2)}px;--fy:${t.dy.toFixed(2)}px`;
    }
  }
}
/* 500m 칸마다 0 없음 · 1 = 눈 · 2 = 비/눈 — 5km 칸 값(ptg)으로. 경남 땅만. 눈 층이 꺼졌거나 눈이 없으면 null */
let PTYM = null;
/* 눈 예상이 시군 땅에서 차지하는 비율(%) — 예측 5km 칸(SNOW.fcg[시], 1 눈 · 2 비/눈 · 4 눈날림 · 5 빗방울눈날림)을 500m 칸에 씌워 센다. { 시군: {1: %, …} }, 자료가 없으면 null */
let FCSH = new Map(), FCSH_K = null;
function snowFcShare(h) {
  const g = SNOW?.fcg?.[h], db = META?.grids?.dfs;
  if (!g || !db || g.length !== db.w * db.h) return null;
  if (!(MEMD instanceof Uint16Array)) { if (!MEMD) loadEmd().then(() => drawSnow()); return null; }
  if (FCSH_K !== SNOW.fcg) { FCSH = new Map(); FCSH_K = SNOW.fcg; }
  if (FCSH.has(h)) return FCSH.get(h);
  const hb = META.grids.hr, [A, B, C] = META.grids.dfs_to_hr.col, [Dd, E, F] = META.grids.dfs_to_hr.row, det = A * E - B * Dd, n = {}, all = {};
  for (let r = 0; r < hb.h; r++) for (let c = 0; c < hb.w; c++) {
    const sg = EMDN.get(MEMD[r * hb.w + c])?.sigun;
    if (!sg) continue;
    all[sg] = (all[sg] || 0) + 1;
    const x = c + hb.i0 - C, y = r + hb.j0 - F, c5 = Math.round((E * x - B * y) / det) - db.i0, r5 = Math.round((A * y - Dd * x) / det) - db.j0, t = c5 >= 0 && c5 < db.w && r5 >= 0 && r5 < db.h ? +g[r5 * db.w + c5] : 0;
    if (t && t !== 3) { const o = n[sg] ||= {}; o[t] = (o[t] || 0) + 1; }
  }
  for (const [sg, o] of Object.entries(n)) for (const t in o) o[t] = o[t] / all[sg] * 100;
  FCSH.set(h, n);
  return n;
}
/* 시군 땅에서 차지하는 넓이 — %는 강수확률로 읽혀서 말로(사용자 27-01-01) */
const snowFcWide = v => (v < 10 ? "극소" : v < 50 ? "일부" : v < 90 ? "대부분" : "전지역");
/* 예상 딱지 — { t: '눈', wide: '일부→대부분', tip: '22시 눈날림 14%(일부) → 23시 눈 42% · 눈날림 18%(대부분)' }. 넓이는 시작하는 시각 → 3시간 안에 가장 넓은 시각, 눈 · 눈날림 · 비/눈을 더한 것.
   이름은 가장 넓은 시각에 넓은 쪽. 시각은 시작부터 몇 시간 뒤인지로 줄 세운다(자정을 넘는다) */
function snowFcLab(sg, c) {
  const base = c.k === "snow" ? "눈" : "비/눈", p = v => (v < 1 ? "1% 미만" : Math.round(v) + "%"), KS = [[1, "눈"], [4, "눈날림"], [2, "비/눈"], [5, "빗방울 · 눈날림"]];
  const hs = Object.keys(SNOW?.fcg || {}).map(h => ({ h, d: (+h - +c.h + 24) % 24, o: snowFcShare(h)?.[sg] })).filter(e => e.d < 12 && e.o).sort((a, b) => a.d - b.d);
  for (const e of hs) { e.sum = KS.reduce((s, [t]) => s + (e.o[t] || 0), 0); e.w = snowFcWide(e.sum); }
  if (!hs.length || hs[0].d) return { t: base, wide: "", tip: "" };
  const a = hs[0], m = hs.reduce((x, e) => (e.sum > x.sum ? e : x)), sn = (m.o[1] || 0) + (m.o[4] || 0), mx = (m.o[2] || 0) + (m.o[5] || 0);
  return { t: mx > sn ? "비/눈" : (m.o[4] || 0) > (m.o[1] || 0) ? "눈날림" : "눈", wide: (m.w !== a.w ? a.w + "→" : "") + m.w,
    tip: hs.map(e => `${+e.h}시 ${KS.filter(([t]) => e.o[t]).map(([t, n]) => `${n} ${p(e.o[t])}`).join(" · ")}(${e.w})`).join(" → ") };
}
function snowPtyMask() {
  if (!snowOn() || BV.on || !snowGrid() || !/[12]/.test(SNOW.ptg)) return null;
  if (!(MEMD instanceof Uint16Array)) { if (!MEMD) loadEmd().then(() => drawSnow()); return null; }
  const key = `${SNOW.tm}|${SNOW.ptg}`;
  if (PTYM?.key === key) return PTYM;
  const g = META.grids, hb = g.hr, db = g.dfs, m = new Uint8Array(hb.h * hb.w);
  const [A, B, C] = g.dfs_to_hr.col, [Dd, E, F] = g.dfs_to_hr.row, det = A * E - B * Dd;
  for (let r = 0; r < hb.h; r++) for (let c = 0; c < hb.w; c++) {
    if (!EMDN.has(MEMD[r * hb.w + c])) continue;
    // 500m 칸 → 그 칸이 든 5km 칸(dfs_to_hr 를 거꾸로)
    const x = c + hb.i0 - C, y = r + hb.j0 - F, c5 = Math.round((E * x - B * y) / det) - db.i0, r5 = Math.round((A * y - Dd * x) / det) - db.j0;
    const t = c5 >= 0 && c5 < db.w && r5 >= 0 && r5 < db.h ? +SNOW.ptg[r5 * db.w + c5] : 0;
    if (t < 3) m[r * hb.w + c] = t;
  }
  return (PTYM = { key, m });
}
/* 격자 방식의 눈 오는 땅 — 500m 칸 가림판을 종류마다 가로 줄 조각으로. 좌표는 지도 칸, 끝 값은 시군(흐리게 하려고).
   지도를 옮길 때마다 다시 훑지 않게 가림판에 붙여 둔다 */
function snowCellRuns(o) {
  if (o.runs) return o.runs;
  const { w, h, i0, j0 } = META.grids.hr, out = { 1: [], 2: [] }, sg = i => EMDN.get(MEMD[i])?.sigun || "";
  for (let r = 0; r < h; r++) for (let c = 0; c < w;) {
    const p = r * w + c, k = o.m[p];
    if (!k) { c++; continue; }
    const s = sg(p); let e = c + 1;
    while (e < w && o.m[r * w + e] === k && sg(r * w + e) === s) e++;
    out[k].push([i0 + c - 0.5, j0 + r - 0.5, i0 + e - 0.5, j0 + r + 0.5, s]); c = e;
  }
  return (o.runs = out);
}
async function loadSnow() {
  if (SNOW?.sample || CASE) return;
  try { SNOW = await getJson("/api/snow"); } catch { return; }
  if (SNOW.active && !SNOW_OFF && !OV.has("snow")) { OV.add("snow"); SNOW_AUTO = true; }   // 눈 · 대설특보 — 저절로 켠다(설정에는 남기지 않는다)
  renderLayers(); drawSnow(); buildLegend(); glLate(); modeIcon(); drawLabels();
  if (CARDS && !CARDS.err) renderCards();
}
setInterval(loadSnow, 300e3);

function drawSnow() {
  const g = $("wsnow");
  if (!g) return;
  if (!snowOn() || !V || !V.s) { drawFall(null); SNBOX = []; SNMK = []; g.innerHTML = $("wsnc").innerHTML = ""; snowList(); drawMarks(); drawSnowMsg(); if (SNOW_ROT_T) { clearInterval(SNOW_ROT_T); SNOW_ROT_T = null; SNOW_CI = 0; } return; }
  if (SNOW_ROT && !SNOW_ROT_T) SNOW_ROT_T = setInterval(snowRotTick, 4000);
  const only = snowOnly(), sc = V.u / 3.3, gap = Math.max(6, 7 * sc), dim = sg => selOn() && !isSel(sg) ? " dim" : "";
  // 지금 눈이 오는 땅 — 옅은 점무늬(비/눈은 점 + 빗금). 색은 강수량 색 그대로 비친다. 격자 방식이면 5km 칸 모양, 아니면 읍면동(경계를 받는 동안은 시군째)
  const pty = SNOW.pty || {};
  if (Object.keys(pty).length && !ETOPO && !drawSnow.w) drawSnow.w = ensureEmd().then(drawSnow);   // 한 번만 — 못 받으면 시군째로 남는다
  const cm = snowPtyMask(), px = v => v.toFixed(1);
  const groups = new Map();                              // "종류|dim" → 읍면동(또는 시군) 도형들
  const put = (k, sg, x) => { const key = `${k}|${dim(sg)}`; if (!groups.has(key)) groups.set(key, []); groups.get(key).push(x); };
  for (const [sg, v] of Object.entries(pty)) for (const k of ["snow", "mix"]) {
    if (!v[k]?.length) continue;
    if (ETOPO) for (const g of ETOPO.objects.emd.geometries) { if (g.properties.sigun === sg && v[k].includes(g.properties.name)) put(k, sg, g); }
    else if (!v.snow?.length || k === "snow") put(k, sg, sg);   // 읍면동 경계를 받기 전 — 시군째(한 종류만)
  }
  const dots = new Map();                                // "종류|dim" → 길
  if (cm) { for (const [t, k] of [[1, "snow"], [2, "mix"]]) for (const [x0, y0, x1, y1, sg] of snowCellRuns(cm)[t]) {
    const key = `${k}|${dim(sg)}`;
    dots.set(key, (dots.get(key) || "") + `M${px(V.toX(x0))},${px(V.toY(y0))}H${px(V.toX(x1))}V${px(V.toY(y1))}H${px(V.toX(x0))}Z`);
  } } else for (const [key, xs] of groups) dots.set(key, PATH(ETOPO ? topojson.merge(ETOPO, xs) : { type: "FeatureCollection", features: xs.map(sg => FEAT.find(f => f.properties.sigun === sg)).filter(Boolean) }));
  const psc = Math.max(0.8, V.u / 3.74);
  drawFall(SNOW_MOVE === "fall" && dots.size ? dots : null, psc);
  const fallArea = SNOW_MOVE !== "still" ? "" : [...dots].map(([key, d]) => { const [k, dm] = key.split("|"); return `<path class="sna${dm}" fill="url(#snp-${k})" d="${d}"/>`; }).join("");
  const tile = (id, x) => `<pattern id="snp-${id}" width="26" height="26" patternUnits="userSpaceOnUse" patternTransform="scale(${psc.toFixed(3)})">${x}</pattern>`;
  // 쌓인 눈 — 시군 안쪽으로만 두른다(제 모양으로 잘라 이웃 시군 색과 겹치지 않게). 면을 덮지 않아 비 색이 그대로 보인다
  const bw = Math.max(4, Math.min(9, V.u * 0.75));
  let defs = !fallArea ? "" : tile("snow", `<circle cx="5" cy="6" r="1.5"/><circle cx="18" cy="13" r="1.2"/><circle cx="8" cy="20" r="1.2"/>`)
    + tile("mix", `<circle cx="6" cy="7" r="1.4"/><path d="M20 12l-2.5 7"/>`);
  const areas = (only ? [...new Set((SNOW.stations || []).map(s => s.sigun))] : []).map((sg, i) => {
    const ft = FEAT.find(f => f.properties.sigun === sg), s = snowSig(sg), c = s && snowCol(snowV(s));
    if (!ft || !c) return "";
    const d = PATH(ft);
    defs += `<clipPath id="snclip${i}"><path d="${d}"/></clipPath>`;
    return `<g class="snf${dim(sg)}" clip-path="url(#snclip${i})"><path class="cs" d="${d}" style="stroke-width:${(bw * 2 + 3).toFixed(1)}px"/><path d="${d}" style="stroke:${c};stroke-width:${(bw * 2).toFixed(1)}px"/></g>`;
  }).join("");
  const r = Math.max(10, Math.min(16, V.u * 1.3)), fs = Math.max(12, Math.min(17, V.u * 2.0));
  // 딱지는 고른 값이 있는 곳에만. 새로 온 것은 없고 눈이 남아 있기만 한 곳은 빈 점(마우스를 올리면 누적적설) · 눈만 보기 · 시군을 골랐으면 0cm 지점도(어디서 재는지)
  const has = s => SNOW_ROT ? snowCyc().some(k => s[k] > 0) : snowV(s) > 0;
  const pick = s => has(s) || s.sd > 0 || (only && s.sd === 0 && (!selOn() || isSel(s.sigun)));
  SNMK = []; SNBOX = [];                                            // 이번에 놓은 칩 · 적설 딱지 자리(서로 비키게) — 많이 쌓인 곳이 나중에 놓여 위에 온다
  // 시군 이름 위 칩 — 앞으로 3시간 안에 눈 · 비/눈으로 바뀔 시군(초단기예측 강수형태 · 점선 = 아직 안 온 것). 사용자 12-20 시안
  const chips = Object.entries((!CASE && SNOW.fc) || {}).map(([sg, c]) => {
    const ft = FEAT.find(f => f.properties.sigun === sg);
    if (!ft) return "";
    const f = Math.max(10, FSN * 0.46), fl = snowFcLab(sg, c), txt = `${+c.h}시~ ${fl.t}${fl.wide ? " " + fl.wide : ""}`, w = [...txt].reduce((n, c) => n + (/[가-힣→]/.test(c) ? 0.95 : 0.55), 0) * f + f * 1.1, h = f * 1.55;
    const x = V.toX(ft.properties.lx), y = V.toY(ft.properties.ly) - FSN * 0.62 - h - 3;
    SNBOX.push({ x0: x - w / 2, x1: x + w / 2, y0: y, y1: y + h, sn: true });
    const at = (c.emd || []).join(" · ") + (c.n > (c.emd || []).length ? ` 등 ${c.n}곳` : "");
    return `<g class="snc2 ${c.k}${dim(sg)}"><title>${escH(`${sg} ${+c.h}시부터 ${fl.t} 예상(초단기예측 강수형태)${fl.tip ? ` — 시군 땅에서 차지하는 넓이 ${fl.tip}` : ""}${at ? ` — ${at}` : ""}`)}</title>
      <rect x="${(x - w / 2).toFixed(1)}" y="${y.toFixed(1)}" width="${w.toFixed(1)}" height="${h.toFixed(1)}" rx="${(h / 2).toFixed(1)}"/>
      <text x="${x.toFixed(1)}" y="${(y + h / 2).toFixed(1)}" style="font-size:${f.toFixed(1)}px">${escH(txt)}</text></g>`;
  }).join("");
  const marks = (SNOW.stations || []).filter(pick).sort((a, b) => (snowV(a) || 0) - (snowV(b) || 0) || (a.sd || 0) - (b.sd || 0)).map(s => {
    const [cx, cy] = LCCF(s.lon, s.lat), x = V.toX(cx), y = V.toY(cy), zero = !has(s), rr = zero ? r * 0.4 : r * 0.42;
    const lab = zero ? (selOn() && isSel(s.sigun) ? `${s.name} ${snowV(s) == null ? "–" : 0}` : "") : snowLab(s, 0);
    // 딱지가 시군 이름 · 그 밑 기온 줄 · 앞서 놓은 딱지와 겹치면 비킨다(사용자 12-20 함양 '❄ 2.5cm' 가 기온을 가렸다).
    // 차례: 점 위 → 점 아래 → 작게(0.75배) 위 → 작게 아래 → 한 칸씩 더 위로(이름 바로 곁 지점은 '14시~ 눈' 칩에 막힌다 — 합천) → 그래도 겹치면 처음 자리
    let lf = fs, w = 0, bh = 0, by = 0;
    if (lab) {
      const hit = t => [...NAMEBOX, ...SNBOX].some(n => x + w / 2 > n.x0 && x - w / 2 < n.x1 && t + bh > n.y0 && t < n.y1 + (n.sn ? 2 : FSN * 0.9));
      const tries = [[fs, 0], [fs, "dn"], [fs * 0.75, 0], [fs * 0.75, "dn"], [fs, 0.5], [fs, 1], [fs, 1.5], [fs, 2]];
      const put = ([f, d]) => { lf = f; w = lab.length * f * 0.6 + 10; bh = f * 1.35; by = d === "dn" ? y + rr + f * 0.2 : y - rr - f * (1.55 + d * 1.5); };
      if (!tries.some(t => (put(t), !hit(by)))) put(tries[0]);
      SNBOX.push({ x0: x - w / 2, x1: x + w / 2, y0: by, y1: by + bh, sn: true });
    }
    SNMK.push({ stn: s.stn, x0: x - rr, x1: x + rr, y0: y - rr, y1: y + rr });
    if (lab) SNMK.push({ stn: s.stn, lab: true, x0: x - w / 2, x1: x + w / 2, y0: by, y1: by + bh });
    return `<g class="snp${zero ? " z" : ""}${s.mt ? " mt" : ""}${dim(s.sigun)}" data-s="${escH(s.stn)}">
      <circle cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="${rr.toFixed(1)}"/>
      ${lab ? `<rect x="${(x - w / 2).toFixed(1)}" y="${by.toFixed(1)}" width="${w.toFixed(1)}" height="${bh.toFixed(1)}" rx="${(lf * 0.4).toFixed(1)}"/>
      <text x="${x.toFixed(1)}" y="${(by + lf * 1.0).toFixed(1)}" text-anchor="middle" style="font-size:${lf.toFixed(1)}px">${escH(zero ? lab : snowLab(s, SNOW_ROT ? SNOW_CI : 0))}</text>` : ""}
      <title>${escH(snowTip(s))}</title></g>`;
  }).join("");
  g.innerHTML = (defs ? `<defs>${defs}</defs>` : "") + fallArea + areas;
  $("wsnc").innerHTML = chips + marks;                    // 딱지는 관측점 · 최대 라벨 위 층(#labels 다음)에 — 점 · 마름모가 글자를 가리지 않게
  snowList(); snowHl(SNOW_HL); drawMarks(); drawSnowMsg();
}
/* 범례 옆 — 적설을 켰으면 시군 테두리 깊이 색 · 적설 표(많이 쌓인 곳부터, 산지는 ▲) · 관측 시각 */
function snowLegend() {
  if (!snowOnly()) return "";
  return `<div class="snlg"><div class="snsc">${SNOW_SC_CM()}<span>cm ${snowName()}(시군 테두리)</span></div></div>`;
}
const SNOW_SC_CM = () => SNOW_ST.map((t, i) => `<span><b style="background:${SNOW_COL[i]}"></b>${t}</span>`).join("");
/* 왼쪽 위 화면 단추(#mode) — 지금 오는 것(동네예보 실황 강수형태)을 한눈에.
   비만 · 아무것도 없음 🌧️ · 눈만 🌨️ · 비와 눈이 함께(또는 비/눈) 🌧️ 에 ❄ 배지. 폭염 화면은 ☀️ */
function snowNow() {
  const p = (!CASE && SNOW?.pty) || {}, sg = k => Object.keys(p).filter(s => p[s][k]?.length);
  const snow = [...new Set([...sg("snow"), ...sg("mix")])], rain = [...new Set([...sg("rain"), ...sg("mix")])];
  return { snow, rain, kind: snow.length && rain.length ? "both" : snow.length ? "snow" : "rain" };
}
/* 화면 그림 — 단추와 고르는 목록(06c modePop)이 같이 쓴다 */
const modeGl = (no, w = 36, k = snowNow().kind) => no === 3 ? WX.badge("강풍", "", ` width="${w}" height="${w}"`) : no === 2 ? "❄️" : no === 1 ? "☀️" : k === "snow" ? "🌨️" : k === "both" ? `🌧️<b class="mb" aria-hidden="true">❄</b>` : "🌧️";
function modeIcon() {
  const m = $("mode");
  if (!m) return;
  const n = HEAT ? null : snowNow(), k = n?.kind || "rain", no = modeNo();
  m.className = m.className.replace(/\bw-\w+/g, "").trim() + ` w-${HEAT ? MODES[no] : k}`;
  m.innerHTML = modeGl(no, 36, k);
  const what = !n || k === "rain" ? "" : k === "snow" ? ` · 지금 눈(${n.snow.join(" · ")})` : ` · 지금 비와 눈(눈 ${n.snow.join(" · ")})`;
  m.title = `${MODE_KO[no]} 화면${what} — 눌러서 화면 고르기 (M = 다음 화면)`;
  m.setAttribute("aria-label", m.title);
}
/* 지금 눈 · 비/눈 — 동네예보 실황 강수형태. emd 를 주면 그 읍면동만, 아니면 그 시군에 하나라도. 눈이 비/눈보다 앞선다 */
function snowFall(sig, emd) {
  const v = snowOn() && SNOW.pty?.[sig];
  if (!v) return "";
  const has = k => emd ? v[k]?.includes(emd) : v[k]?.length;
  return has("snow") ? "snow" : has("mix") ? "mix" : "";
}
/* 강수 누적 한 줄의 눈 — k: 지금 눈 · 비/눈(그 줄 자리의 읍면동), cm: 쌓인 눈 · at: 어디서 잰 값.
   격자 줄은 이름이 읍면동이다. 지점 줄은 자리(500m 칸)로 읍면동을 찾고, 읍면동 지도를 아직 못 받았으면 시군 줄만 시군째로.
   cm 은 지도 딱지와 같은 값(SNOW_KEY) — 같은 시군 같은 이름 적설계, 없으면 시군 줄만 시군 최대 */
function rowSnow(r, A) {
  if (!snowOn()) return { k: "", cm: 0 };
  let k = "";
  if (A.basis === "grid" && A.sel) k = snowFall(r.sig, r.stn);
  else {
    const id = r.pos && MEMD instanceof Uint16Array ? emdIdAt(r.pos.x, r.pos.y) : null, e = id && EMDN?.get(id);
    k = e ? snowFall(e.sigun, e.name) : A.sel ? "" : snowFall(r.sig);
  }
  const st = (SNOW.stations || []).find(s => s.sigun === r.sig && s.name === r.stn && snowV(s) > 0);
  const sg = !st && !A.sel && snowSig(r.sig);
  return st ? { k, cm: snowV(st), at: st.name } : sg ? { k, cm: snowV(sg), at: `${r.sig} 최대` } : { k, cm: 0 };
}
/* 줄 이름 뒤 · 범례의 작은 구름 — 지금 눈 · 비/눈 */
const snowDot = k => `<i class="sfd" title="지금 ${k === "snow" ? "눈" : "비/눈"}">${WX.badge(k === "snow" ? "지금눈" : "지금눈비")}</i>`;

/* ── 적설 목록(지도 위쪽) · 눌러서 가운데 전체 표 ──
   신적설과 누적적설을 늘 나란히(사용자 12-29 "누적 둘 다 표기") — 앞이 고른 값(SNOW_KEY, 기본 오늘 신적설), 뒤가 누적적설(누적을 골랐으면 오늘 신적설). 둘 중 하나라도 있는 곳을 고른 값이 많은 순으로.
   테두리 · 바탕 없이 글자만, 마우스를 올리면 판과 단추(전체 표 · 돌려 보기 · 모양 · ⓘ)가 나온다(사용자 12-26 — 전에는 테두리 친 칸이 늘어서 있었다).
   모양(서버 설정 snow_look) 둘: 눈 언덕(hill, 기본) — 쌓인 만큼 높은 언덕을 새 눈 · 전부터 있던 눈 두 층으로, 위 숫자 = 신적설, 아래 숫자 = 누적적설 · 1위 크게(big) — 낮은 두 줄. 3시간 안에 더 쌓인 곳에는 눈이 내린다.
   숫자 색 = 24시간 새로 쌓인 눈이 대설주의보(노랑) · 경보(빨강) 기준 이상, 작은 + = 3시간 새로 쌓인 눈, 파랑 · 주황 = 그 관측소의 같은 시각 기온(/api/snow 의 ta) */
let SNOW_HL = null;
/* 목록 · 표 위의 마우스는 뒤의 지도로 새지 않게(눌러서 시군이 골라지거나 지도가 끌리는 것을 막는다) */
const snowShield = el => { for (const t of ["pointerdown", "mousedown", "click", "dblclick", "wheel", "contextmenu", "touchstart"]) el.addEventListener(t, e => e.stopPropagation(), { passive: t !== "wheel" }); };
function snowHl(stn) {
  SNOW_HL = stn;
  const g = $("wsnc");
  if (g) g.querySelectorAll(".snp.hl").forEach(e => e.classList.remove("hl"));
  if (stn && g) g.querySelector(`.snp[data-s="${CSS.escape(stn)}"]`)?.classList.add("hl");
  document.querySelectorAll("#snowlist .sl.on").forEach(e => e.classList.remove("on"));
  if (stn) document.querySelector(`#snowlist .sl[data-s="${CSS.escape(stn)}"]`)?.classList.add("on");
}
const SN_ICO = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 2.5v19M3.8 7.25l16.4 9.5M20.2 7.25l-16.4 9.5M9.4 4.4 12 7l2.6-2.6M9.4 19.6 12 17l2.6 2.6M3.6 11l3.6-1-1-3.6M20.4 13l-3.6 1 1 3.6M20.4 11l-3.6-1 1-3.6M3.6 13l3.6 1-1 3.6"/></svg>';
let SNS = [];                                           // 신적설이나 누적적설이 있는 곳 — 고른 값이 많은 순
const snowK2 = () => SNOW_KEY === "sd" ? "day" : "sd";   // 목록에서 고른 값 옆에 같이 보이는 값
const snowTa = v => v == null ? "" : `<i class="t${v > 0 ? " p" : ""}">${v < 0 ? "−" : ""}${Math.abs(v).toFixed(1)}<em>℃</em></i>`;
/* 지점 이름 — 시군 이름이 들어 있으면 그대로(북창원 · 함양군 → 함양), 아니면 앞에 시군을 작게(고성 개천). fit = 들어갈 글자 폭(em) — 넘치면 시군을 뗀다 */
function snowNm(s, fit = 99) {
  const n = s.name === s.sigun + "군" || s.name === s.sigun + "시" ? s.sigun : s.name;
  const sg = n.includes(s.sigun) || s.sigun.length * 1.05 + 0.3 + (n.length + (s.mt ? 1 : 0)) * 1.25 > fit ? "" : `<small>${escH(s.sigun)}</small>`;
  return `${sg}${s.mt ? "▲" : ""}${escH(n)}`;
}
function snowTip(s) {
  const t = snowLv(s), nw = [["d3", "3시간"], ["d24", "24시간"], ["day", "오늘"]].filter(([k]) => s[k] > 0).map(([k, n]) => `${n} ${snowTxt(s[k])}cm`).join(" · ");
  return `${s.sigun} ${s.name}${s.mt ? `(산지 ${Math.round(s.ht)}m)` : ""} — 누적적설 ${s.sd == null ? "결측" : snowTxt(s.sd) + "cm"}` + (nw ? ` · 신적설 ${nw}` : "")
    + (t ? ` · 대설${t.name} 기준(${t.base}cm)${t.over ? "을 넘음" : `의 ${t.pct}%`}` : "") + (s.ta == null ? "" : ` · 기온 ${s.ta.toFixed(1)}℃${s.ta_tm ? `(${s.ta_tm.slice(11)})` : ""}`);
}
function setSnowLook(v) {
  SET.snow_look = v === "big" ? "big" : "hill"; saveSetting({ snow_look: SET.snow_look });
  snowList();
}
function snowList() {
  let box = $("snowlist");
  const all = snowOn() ? SNOW.stations || [] : [], by = v => (a, b) => (v(b) || 0) - (v(a) || 0) || (b.sd || 0) - (a.sd || 0) || (b.d3 || 0) - (a.d3 || 0) || (b.d24 || 0) - (a.d24 || 0);
  const K = SNOW_KEY, K2 = snowK2();
  SNS = all.filter(s => s[K] > 0 || s[K2] > 0).sort(by(snowV));
  if (!SNS.length) { if (box) box.hidden = true; placeSnowList(); return; }
  if (!box) {
    box = document.createElement("div"); box.id = "snowlist"; $("stage").appendChild(box); snowShield(box);
    new ResizeObserver(() => placeSnowList()).observe($("hud"));      // 제목 글이 길어지거나 짧아졌다
    box.addEventListener("click", ev => {
      const b = ev.target.closest("button");
      if (!b) return;
      if (ev.detail) b.blur();                                         // 마우스로 누른 것 — 초점이 남으면 표를 Esc 로 닫은 뒤에도 단추 줄이 펼쳐져 있다
      if (b.matches(".why")) snowInfo();                               // 적설 뜻 · 대설 기준 설명(이름이 .inf 면 도움말 풍선(08)이 가로채 안 열린다)
      else if (b.matches(".rot")) snowRot(!SNOW_ROT);                  // ⟳ — 지도 적설 딱지 돌려 보기
      else if (b.dataset.look) setSnowLook(b.dataset.look);
      else snowTable(b.dataset.s);                                     // 지점 · ❄ · [전체 표]
    });
    box.addEventListener("mouseover", ev => { const s = ev.target.closest(".sl")?.dataset.s ?? null; if (s !== SNOW_HL) snowHl(s); });   // 단추 줄로 내려가면 짚은 지점을 놓는다
    box.addEventListener("mouseleave", () => snowHl(null));
    box.addEventListener("pointerdown", () => stnPop(null));           // 목록 위 누름은 지도로 새지 않아(snowShield) 열린 메뉴를 여기서 닫는다
    box.addEventListener("contextmenu", ev => { ev.preventDefault(); const k = ev.target.closest(".sl")?.dataset.s; snowMenu(ev, (SNOW?.stations || []).find(s => s.stn === k)); });
  }
  const cnt = k => SNS.filter(s => s[k] > 0).length, hill = SET.snow_look !== "big", nk = snowNew(), nm = snowName(), tm = SNOW.sample ? "샘플" : /^\d{12}$/.test(SNOW.tm || "") ? `${SNOW.tm.slice(8, 10)}:${SNOW.tm.slice(10)}` : "";
  const lv = s => ({ w2: " watch", w3: " warn" })[snowLv(s)?.lv] || "", sh = k => k === "sd" ? "누적" : "신적설",
    num = (s, k) => `<b class="n${s[k] > 0 ? k === "sd" ? "" : lv(s) : " z"}">${s[k] == null ? "–" : snowTxt(s[k])}</b>`, plus = s => s.d3 > 0 && SNOW_KEY !== "d3" ? `<sup>+${snowTxt(s.d3)}</sup>` : "";
  const item = (s, cls, x) => `<button type="button" class="sl${cls}${s.d3 > 0 ? " up" : ""}" data-s="${escH(s.stn)}" title="${escH(snowTip(s))}">${x}</button>`;
  const ico = x => `<button type="button" class="ic" title="${escH(`${nm} ${cnt(K)}곳 · ${SNOW_KEYS[K2][1]} ${cnt(K2)}곳 · ${SNOW.sample ? "샘플 — 실제 관측이 아님" : tm + " 관측"} — 누르면 전체 표, 오른쪽 클릭하면 값 고르기`)}">${SN_ICO}${x}</button>`, a = SNS[0];
  const big = k => `<span class="c${k === K ? "" : " k2"}"><small>${SNOW_KEYS[k][1]}</small><span class="v">${a[k] == null ? '<b class="n z na">못 받음</b>' : num(a, k) + "<u>cm</u>"}${k === "sd" ? "" : plus(a)}</span></span>`;
  const html = (hill
    ? ico(`<span class="lg"><i class="q"></i>${SNOW_KEYS[nk][1]}</span><span class="lg"><i class="q o"></i>누적적설</span><small>${tm} · cm</small>`) + `<div class="dr"><svg aria-hidden="true"></svg>${SNS.slice(0, 10).map(s => item(s, "", `<span class="v">${num(s, nk)}${nk === "d3" ? "" : plus(s)}</span><span class="ac">${num(s, "sd")}</span><span class="nm">${snowNm(s, SNS.length > 1 ? 6.7 : 99)}</span>${snowTa(s.ta) || "<i>&nbsp;</i>"}`)).join("")}</div>`
    : ico(`<small>${tm}<br>${SNS.length}곳</small>`) + item(a, " top", `${big(K)}${big(K2)}<span class="nm">${snowNm(a)}${snowTa(a.ta)}</span>`)
      + (SNS.length > 1 ? `<div class="g">${SNS.slice(1, 9).map((s, i) => (i % 2 ? "" : `<span class="h"><i></i><i>${sh(K)}</i><i>${sh(K2)}</i><i></i></span>`)
        + item(s, "", `<span class="nm">${snowNm(s)}</span>${num(s, K)}<span class="k2">${num(s, K2)}</span>${snowTa(s.ta) || "<i></i>"}`)).join("")}</div>` : ""))
    + `<div class="mn"><button type="button" class="all">전체 표</button><button type="button" class="rot${SNOW_ROT ? " on" : ""}" title="지도의 적설 딱지를 4초마다 오늘 · 24시간 · 3시간 신적설 · 누적적설 차례로">⟳ <span>${SNOW_ROT ? "" : "번갈아 보기"}</span></button>
      <span class="lk" title="모양">${[["hill", "눈 언덕"], ["big", "1위 크게"]].map(([v, l]) => `<button type="button" data-look="${v}" aria-pressed="${hill === (v === "hill")}">${l}</button>`).join("")}</span><button type="button" class="why" title="누적적설 · 신적설의 뜻과 숫자 색(대설특보 기준)">ⓘ 뜻 · 기준</button></div>`;
  box.hidden = false;
  box.className = (hill ? "hill" : "big") + (box.matches(".lo") ? " lo" : "") + (SNS.some(s => s.d3 > 0) ? " up" : "") + (SNOW.sample ? " smp" : "");
  if (box.snWas !== html) { box.innerHTML = box.snWas = html; box.snN = 0; }    // 같으면 다시 쓰지 않는다 — 움직이던 눈과 마우스 올린 상태가 끊긴다
  snowRotLab();
  placeSnowList();
}
/* 눈 언덕 — 앞의 n 곳 밑에 깔리는 한 덩어리(사용자 12-29 "세로로 공간을 쓰고 눈 쌓인 모습도"). 전체 높이 = 누적적설, 그 위쪽 흰 층 = 그 가운데 새로 온 몫(신적설), 아래 푸른 층 = 전부터 있던 눈.
   높이는 깊이의 제곱근(0.5cm 도 보이고 30cm 도 넘치지 않게), 자는 앞의 열 곳 가운데 가장 깊은 곳(적어도 5cm). 낮은 화면에서는 언덕도 낮게(땅을 덜 덮는다). 두 층은 그 높이를 실제 cm 비율로 나눈다. 녹아서 신적설이 누적보다 많으면 다 새 눈 */
const snowNew = () => SNOW_KEY === "sd" ? "day" : SNOW_KEY;             // 언덕의 흰 층 — 고른 신적설(누적을 골랐으면 오늘)
const snowDeep = s => s.sd ?? s[snowNew()] ?? 0;
function snowUp(s) {
  const top = Math.max(5, ...SNS.slice(0, 10).map(snowDeep));
  return 4 + Math.max(27, Math.min(49, V.H / V.k * 0.0452)) * Math.sqrt(snowDeep(s) / top);
}
function snowDrift(box, n) {
  const key = `${n} ${Math.round(V.H / V.k)}`;
  if (box.snN === key) return;
  box.snN = key;
  const H = 80, S = SNS.slice(0, n), up = snowUp, nk = snowNew();
  const old = s => { const d = snowDeep(s); return d > 0 ? up(s) * Math.max(0, d - (s[nk] || 0)) / d : 0; };
  const line = f => {                                    // 지점 가운데(70 마다)를 지나는 부드러운 능선
    const P = [[-14, H], ...S.map((s, i) => [35 + i * 70, H - f(s)]), [n * 70 + 14, H]], y = v => Math.min(H, v).toFixed(1);
    let d = `M${P[0]}`;
    for (let i = 0; i < P.length - 1; i++) {
      const a = P[Math.max(0, i - 1)], b = P[i], c = P[i + 1], e = P[Math.min(P.length - 1, i + 2)];
      d += `C${(b[0] + (c[0] - a[0]) / 6).toFixed(1)},${y(b[1] + (c[1] - a[1]) / 6)} ${(c[0] - (e[0] - b[0]) / 6).toFixed(1)},${y(c[1] - (e[1] - b[1]) / 6)} ${c[0]},${c[1].toFixed(1)}`;
    }
    return d;
  }, d = line(up), v = box.querySelector(".dr svg");
  v.setAttribute("viewBox", `0 0 ${n * 70} ${H}`); v.style.width = n * 7 + "em";
  v.innerHTML = `<defs><linearGradient id="sn-old" x1="0" y1="0" x2="0" y2="1"><stop class="b" offset="0"/><stop class="b" offset=".55"/><stop class="c" offset="1"/></linearGradient><linearGradient id="sn-new" x1="0" y1="0" x2="0" y2="1"><stop class="a" offset="0"/><stop class="a" offset=".4"/><stop class="a2" offset="1"/></linearGradient><clipPath id="sn-hill"><path d="${d}Z"/></clipPath></defs>
    <path fill="url(#sn-new)" d="${d}Z"/><path class="un" clip-path="url(#sn-hill)" d="${line(old)}Z"/><path fill="url(#sn-old)" clip-path="url(#sn-hill)" d="${line(old)}Z"/><path class="e" d="${d}"/>`;
}
/* 목록의 자리와 곳 수 — 제목 · 경남 땅 · 시군 이름 · 바다 위젯 · 오른쪽 패널을 덮지 않으면서 가장 많이 보이는 자리(둘이 부딪치면 곳 수를 줄인다).
   맨 위 제목 옆이 첫째, 좁으면(작은 화면) 제목 줄 밑의 빈 곳. 맨 위에서 단추 줄(마우스를 움직이면 나온다)과 겹치면 단추가 나와 있는 동안 그 밑으로 비킨다(.lo, map.css).
   ⚠️ 화면 한가운데에 뒀더니 단추 · 제목 · 오른쪽 패널을 덮었고, 패널을 접으면 거창 이름을 가렸다(12-26).
   SNL = 목록이 쓰는 곳 [x0, y0, x1, y1](단추 줄 밑으로 비켜 내려간 자리까지) — 이름 옆 그림과 전역 특보가 비킨다(05 markBoxes).
   마우스를 올리면 나오는 단추 줄은 넣지 않는다 — 넣었더니 전역 특보가 테두리에서 밀려났다. 그때만 번진 바탕이 잠깐 덮는다 */
let SNL = null;
function placeSnowList() {
  const box = $("snowlist"), was = SNL?.join();
  SNL = null;
  if (box && !box.hidden && V?.W && V.H) {
    const C = 8, e = 10 * V.k, m = MT, st = $("stage").getBoundingClientRect(), tl = $("tools").getBoundingClientRect(), per = box.matches(".hill") ? 1 : 2;
    const end = tlOn ? V.W - tlWidth() : V.W, rg = document.createRange();
    const tx = tl.width ? end - (tlOn ? 4 : 18 * V.k) - tl.width - 1.6 * e : 1e9, lowY = tl.bottom - st.top + 1.2 * e;   // tx = 단추 줄 왼쪽(패널이 여닫히는 중이어도 끝난 자리)
    // 제목 묶음의 줄마다 글이 실제로 차지하는 곳(칸은 줄 끝까지 늘어나 있다)
    const hud = [...$("hud").children].filter(c => c.offsetWidth).map(c => { rg.selectNodeContents(c); const r = rg.getBoundingClientRect(); return { x0: r.left - st.left - 2.2 * e, x1: r.right - st.left + 2.2 * e, y0: r.top - st.top - 0.4 * e, y1: r.bottom - st.top + 0.6 * e }; });
    const cells = [...box.querySelectorAll(".g .sl, .dr .sl")], heads = box.querySelectorAll(".g .h");      // heads = 두 곳마다 위에 붙는 '신적설 · 누적'
    for (const c of [...cells, ...heads]) c.hidden = false;
    if (per === 1) cells.forEach((c, i) => { if (SNS[i]) c.style.setProperty("--h", (snowUp(SNS[i]) / 10).toFixed(2) + "em"); });      // 언덕 높이 — 목록 높이를 재기 전에
    const L = box.getBoundingClientRect().left, h = box.offsetHeight, wide = [box.querySelector(".top"), ...cells.filter((_, i) => i % per === 0)].map(c => c && c.getBoundingClientRect().right - L);
    const ys = [12, ...hud.map(r => Math.round(r.y1 + 0.8 * e)).filter(y => y > 12)], deep = Math.max(lowY, ...ys) + h + 12;
    const top = [];                                     // 8px 세로 줄마다 땅이 시작되는 높이
    for (let x = 0; x <= end; x += C) { let y = 0; while (y < deep && !gnLand((x - m.tx) / m.sc, (y - m.ty) / m.sc)) y += 6; top.push(y); }
    const over = y => { const s = [0]; top.forEach((t, i) => s.push(s[i] + Math.min(h, Math.max(0, y + h + 12 - t)) * C)); return (x, w) => s[Math.min(top.length, Math.ceil((x + w) / C))] - s[Math.floor(x / C)]; };   // 땅을 덮는 넓이
    const land = new Map([...ys, lowY].map(y => [y, over(y)]));
    const soft = NAMEBOX.map(q => ({ x0: q.x0 * m.sc + m.tx, x1: q.x1 * m.sc + m.tx, y0: q.y0 * m.sc + m.ty, y1: q.y1 * m.sc + m.ty }));
    if (SW_OB && !CAM) soft.push({ x0: SW_OB[0] - 2 * e, y0: SW_OB[1], x1: SW_OB[2] + 2 * e, y1: SW_OB[3] });
    const x0 = Math.max(0, ...hud.map(r => r.x1)), mid = (Math.min(x0, end) + end) / 2;
    let best = null;
    wide.forEach((w, n) => {                            // n = 보일 세로 줄 수(1위 크게는 두 곳씩, 눈 언덕은 한 곳씩)
      if (w == null) return;
      const c = Math.min(SNS.length, per === 1 ? n : 1 + 2 * n), gain = 1500 * Math.min(5, c) + 500 * Math.max(0, c - 5);     // 다섯 곳까지는 꼭 보이고 싶고, 그 뒤는 덤
      const last = Math.max(C, end - 2.4 * e - w);
      for (const y of ys) for (let x = C; x < last + C; x += C) {
        const X = Math.min(x, last), lo = y === 12 && X + w > tx, b = Y => ({ x0: X, x1: X + w, y0: Y, y1: Y + h });
        let v = Math.abs(X + w / 2 - mid) * 3 + (lo ? 300 : 0) + land.get(y)(X, w) + (lo ? 0.3 * land.get(lowY)(X, w) : 0);
        for (const q of hud) v += 60 * (boxHit(b(y), q) + (lo ? boxHit(b(lowY), q) : 0));
        for (const q of soft) v += 6 * (boxHit(b(y), q) + (lo ? boxHit(b(lowY), q) : 0));
        v = v / (e * e / 100) + (y === 12 ? 0 : 2500) - gain;
        if (!best || v < best.v) best = { v, x: X, y, w, n, lo };
      }
    });
    if (best) {
      cells.forEach((c, i) => { c.hidden = i >= best.n * per; }); heads.forEach((c, i) => { c.hidden = i >= best.n; });
      if (per === 1) snowDrift(box, best.n);
      // 단추 줄이 목록보다 넓으면(곳이 적을 때) 바탕을 왼쪽 ml · 오른쪽 mr 만큼 넓힌다 — 오른쪽 패널 쪽으로는 못 넘는다
      const q = box.querySelector(".mn").children, more = Math.max(0, q[q.length - 1].getBoundingClientRect().right - q[0].getBoundingClientRect().left - best.w);
      const x = Math.round(best.x), y = Math.round(best.lo ? lowY : best.y), mr = Math.round(Math.min(more / 2, Math.max(0, end - 2.2 * e - x - best.w))), ml = Math.round(more - mr);
      box.style.left = x + "px"; box.classList.toggle("lo", best.lo);
      for (const [k, v] of [["--y", best.y], ["--lo", y], ["--ml", ml], ["--mr", mr]]) box.style.setProperty(k, v + "px");
      SNL = [x - 1.2 * e, best.y === 12 ? 0 : best.y - 0.8 * e, x + best.w + 1.2 * e, y + h + 0.8 * e].map(Math.round);
    }
  }
  if (SNL?.join() !== was) marksLate();
}
/* 적설 딱지 번갈아 보기 — 바다 위젯처럼 몇 초마다 고른 값부터 네 값을 차례로 바꾼다(사용자 12-20). 돌리는 동안에는 무엇인지 이름을 붙인다.
   딱지 오른쪽 클릭 · 목록의 ⟳ 로 켜고 끈다(이 브라우저에 기억). 딱지 글만 바꾸고 자리(겹침 비키기)는 첫 글 기준 그대로 */
const snowCyc = () => [SNOW_KEY, ...["day", "d24", "d3", "sd"].filter(k => k !== SNOW_KEY)];
function snowLab(s, i) {
  const k = snowCyc()[i], v = s[k], n = SNOW_KEYS[k][0];
  if (!SNOW_ROT) return `${s.mt ? "▲" : "❄"} ${snowTxt(v)}cm`;
  return v == null ? `${n} –` : `${n} ${v > 0 ? snowTxt(v) + "cm" : "0"}`;        // – 는 못 받은 것(0 이 아니다)
}
function snowRotTick() {
  SNOW_CI = (SNOW_CI + 1) % snowCyc().length;
  const by = new Map((SNOW?.stations || []).map(s => [s.stn, s]));
  for (const g of $("wsnc")?.querySelectorAll(".snp:not(.z)") || []) {
    const s = by.get(g.dataset.s), t = g.querySelector("text"), r = g.querySelector("rect");
    if (!s || !t || !r) continue;
    t.textContent = snowLab(s, SNOW_CI);
    const f = parseFloat(t.style.fontSize) || 12, w = t.textContent.length * f * 0.6 + 10, cx = +r.getAttribute("x") + +r.getAttribute("width") / 2;
    r.setAttribute("x", (cx - w / 2).toFixed(1)); r.setAttribute("width", w.toFixed(1));
    const b = SNMK.find(b => b.lab && b.stn === s.stn);
    if (b) { b.x0 = cx - w / 2; b.x1 = cx + w / 2; }
  }
  snowRotLab();
}
function snowRotLab() { const m = $("snowlist")?.querySelector(".rot span"); if (m) m.textContent = SNOW_ROT ? SNOW_KEYS[snowCyc()[SNOW_CI]][0] : "번갈아 보기"; }
function snowRot(on) {
  if (on != null) { SNOW_ROT = on; try { localStorage.setItem("gn-snow-rot", on ? "1" : "0"); } catch {} }
  clearInterval(SNOW_ROT_T); SNOW_ROT_T = null; SNOW_CI = 0;
  if (SNOW_ROT && snowOn()) SNOW_ROT_T = setInterval(snowRotTick, 4000);
  drawSnow();
}
/* 대설특보 기준에 얼마나 왔나 — 24시간 새로 쌓인 눈 ÷ 주의보 5cm, 주의보를 넘으면 ÷ 경보 20cm(▲ 산지 30cm).
   기상청 대설 특보 기준(24시간 신적설 주의보 5cm · 경보 20cm, 산지 30cm). 특보는 '예상'으로 내므로 이 값은 관측 참고(사용자 12-20) */
const SN_WATCH = 5, SN_WARN = 20, SN_WARN_MT = 30;
function snowLv(s) {
  const d = s.d24 || 0, wn = s.mt ? SN_WARN_MT : SN_WARN;
  if (!(d > 0)) return null;
  if (d < SN_WATCH) return { lv: "w1", name: "주의보", base: SN_WATCH, d, pct: Math.round(d / SN_WATCH * 100) };
  return { lv: d < wn ? "w2" : "w3", name: "경보", base: wn, d, pct: Math.round(d / wn * 100), over: d >= wn };
}
function snowLvTag(s) {
  const t = snowLv(s);
  if (!t) return "";
  // 주의보를 넘으면 경보 쪽으로 센다 — 주의보 범위를 지났다는 뜻이라 흐리게 하지 않는다
  const lab = t.over ? "경보 기준 넘음" : `${s.mt && t.name === "경보" ? "▲" : ""}${t.name} ${t.pct}%`;
  return `<span class="th ${t.lv}${t.lv === "w1" && t.pct < 50 ? " lo" : ""}" title="${escH(`24시간 새로 쌓인 눈 ${snowTxt(t.d)}cm ÷ 대설${t.name} 기준 ${t.base}cm${s.mt ? "(산지)" : ""} — 관측 참고, 특보는 예상으로 낸다`)}">${lab}</span>`;
}
/* 적설 낱말의 뜻 — 목록의 [ⓘ 뜻 · 기준]과 전체 표의 ⓘ 가 같이 쓴다(사용자 12-28 "신적설 · 누적적설 차이가 뭐지") */
const snowDefs = () => `<dl class="sndf"><dt>누적적설</dt><dd>지금 땅에 <b>쌓여 있는 눈의 깊이</b>. 며칠 전에 온 눈까지 합친 값이고, 녹거나 다져지면 줄어듭니다. 그냥 '적설'이라고도 합니다.</dd>
    <dt>신적설</dt><dd>정해진 시간 동안 <b>새로 쌓인 눈</b>. 3시간 · 24시간은 지금부터 거꾸로 센 것이고, 오늘은 강수 누적처럼 0시부터입니다. 눈이 그친 뒤 녹으면 이 값도 줄 수 있습니다.</dd>
    <dt>예</dt><dd>10cm 쌓여 있던 곳에 오늘 3cm가 더 쌓이면 <b>누적적설 13cm · 신적설 3cm</b>.</dd>
    <dt>강수량</dt><dd>눈을 녹인 <b>물의 양(㎜)</b>이라 적설(cm)과는 다른 값입니다.</dd></dl>`;
/* [ⓘ 뜻 · 기준] — 적설 뜻 · 숫자 색 · % 셈법. 목록 아래에 펼친다. 바깥 · Esc 로 닫는다 */
function snowInfo(close) {
  let w = $("sninfo");
  if (close || (w && !w.hidden)) { if (w) w.hidden = true; return; }
  if (!w) {
    w = document.createElement("div"); w.id = "sninfo"; w.hidden = true; $("stage").appendChild(w); snowShield(w);
    document.addEventListener("pointerdown", ev => { if (!w.hidden && !ev.target.closest?.("#sninfo, #snowlist .why")) w.hidden = true; }, true);
    addEventListener("keydown", ev => { if (ev.key === "Escape" && !w.hidden) { w.hidden = true; ev.stopPropagation(); } }, true);
  }
  w.innerHTML = `<div class="it">누적적설과 신적설</div>${snowDefs()}
    <p>눈 언덕 그림의 높이는 <b>누적적설</b>입니다. <b>흰 층</b>은 그 가운데 새로 온 눈, <b>푸른 층</b>은 전부터 있던 눈입니다.</p>
    <p>지금 지도 숫자는 <b>${snowName()}</b>이고, 위쪽 목록에는 <b>${SNOW_KEYS[snowK2()][1]}</b>도 같이 나옵니다. 지도의 적설 딱지나 이 목록을 <b>오른쪽 클릭</b>하면 바꿀 수 있습니다.</p>
    <div class="it">숫자 색 — 대설특보 기준</div>
    <table><tr><th></th><th>24시간 신적설</th></tr><tr><td><b class="watch">노랑</b> 주의보</td><td>${SN_WATCH}cm 이상</td></tr>
    <tr><td><b class="warn">빨강</b> 경보</td><td>${SN_WARN}cm 이상 <small>(산지 ${SN_WARN_MT}cm 이상)</small></td></tr></table>
    <ul><li>숫자 색은 <b>24시간 신적설</b>이 그 기준을 넘었다는 뜻입니다. 색이 없으면 아직 안 넘은 곳입니다.</li>
    <li><b>전체 표의 %</b> = 24시간 신적설 ÷ 기준 — 예: 4.0cm ÷ 주의보 ${SN_WATCH}cm = 80%</li>
    <li>주의보 기준에 닿으면 경보 기준(${SN_WARN} · 산지 ${SN_WARN_MT}cm)으로 넘어가 셉니다.</li>
    <li>▲ 산지 지점(해발 ${MT_NOTE}m 이상)은 경보를 ${SN_WARN_MT}cm 로 셉니다. 공식 산지 구역과는 다를 수 있습니다.</li>
    <li>특보는 기상청이 <b>예상</b>으로 발표합니다. 여기 색과 %는 <b>관측값</b>이라 특보와 꼭 맞지는 않습니다 — 참고용.</li>
    <li>옆의 작은 숫자는 그 관측소의 기온 — <i class="t">파랑 영하</i> · <i class="t p">주황 영상</i>.</li></ul>
    <div class="src">기준: 기상청 기상특보 발표 기준(대설)</div>`;
  const b = $("snowlist"), st = $("stage").getBoundingClientRect(), r = b?.querySelector(".mn")?.getBoundingClientRect(), kk = V?.k || 1;
  w.hidden = false;
  // 무대는 배율(k)로 늘어나지 않는다(글자만 k 배) — 나누면 큰 화면에서 엉뚱한 데 뜬다
  const end = (tlOn ? V.W - tlWidth() : st.width) - 26 * kk;           // 번진 가장자리까지 오른쪽 패널에 닿지 않게
  if (r) { w.style.top = r.bottom - st.top + 16 * kk + "px"; w.style.left = Math.max(12, Math.min(end - w.offsetWidth, r.left + r.width / 2 - st.left - w.offsetWidth / 2)) + "px"; }
}
/* '지금 볼 것' — 하동 옆(왼쪽 아래 범례 위) 상자. 지도 자료에서 저절로 만든 중요한 문장을 아래로 쌓는다(새 것이 맨 아래).
   강수형태 바뀜(수집기 changes · 2시간) · 앞으로 바뀔 곳(fc) · 대설 기준 70% 이상 · 대설특보. 30분 지난 바뀜은 흐리게. 접으면 머리만(이 브라우저에 기억) */
const SN_KIND = { snow: "눈", mix: "비/눈", rain: "비", "": "없음" };
let SNMSG_SEEN = null, SNMSG_FOLD = false, SNMSG_HIDE = false;
try { SNMSG_FOLD = localStorage.getItem("gn-snmsg-fold") === "1"; SNMSG_HIDE = localStorage.getItem("gn-snmsg-hide") === "1"; } catch {}
/* 숨기기 · 나오기(사용자 12-20) — 숨기면 '💬 건수' 작은 단추만 남는다(눌러서 다시). 이 브라우저에 기억 */
function snowMsgHide(on) {
  SNMSG_HIDE = on;
  try { localStorage.setItem("gn-snmsg-hide", on ? "1" : "0"); } catch {}
  document.body.classList.remove("sm-idle");
  drawSnowMsg();
}
function snowMsgs() {
  const out = [], tmOf = t => /^\d{12}$/.test(t || "") ? t : null, now = Date.now();
  const age = t => { const m = tmOf(t); return m ? (now - new Date(`${m.slice(0, 4)}-${m.slice(4, 6)}-${m.slice(6, 8)}T${m.slice(8, 10)}:${m.slice(10, 12)}:00+09:00`)) / 6e4 : 0; };
  const hmOf = t => tmOf(t) ? hm(t) : /^샘플(\d\d)(\d\d)$/.test(t || "") ? t.replace(/^샘플(\d\d)(\d\d)$/, "$1:$2") : "";
  const at = c => (c.emd || []).length ? ` (${c.emd.join(" · ")}${c.n > c.emd.length ? ` 등 ${c.n}곳` : ""})` : "";
  for (const c of SNOW.changes || []) {
    const a = age(c.tm);
    if (!SNOW.sample && a > 120) continue;
    out.push({ k: `c|${c.tm}|${c.sigun}`, tm: c.tm, t: hmOf(c.tm), cls: c.to === "snow" ? "c-sn" : c.to === "mix" ? "c-mx" : "c-in", ic: "❄", old: a > 30,
      html: `<b>${escH(c.sigun)}</b> ${SN_KIND[c.from] || "없음"} → <b>${c.to ? SN_KIND[c.to] : "그침"}</b>${escH(at(c))}` });
  }
  for (const [sg, c] of Object.entries(SNOW.fc || {}))
    out.push({ k: `f|${sg}|${c.k}|${c.h}`, tm: SNOW.pty_tm || SNOW.tm, t: hmOf(SNOW.pty_tm || SNOW.tm), cls: c.k === "snow" ? "c-sn" : "c-mx", ic: "➜",
      html: `<b>${escH(sg)}</b> <b>${+c.h}시부터 ${snowFcLab(sg, c).t}</b> 예상${escH(at(c))}` });
  const best = new Map();                                // 시군마다 24시간 새 눈이 가장 많은 지점 — 주의보 70% 이상이거나 주의보를 넘은 곳
  for (const s of SNOW.stations || []) { const t = snowLv(s); if (t && (t.lv !== "w1" || t.pct >= 70) && !(best.get(s.sigun)?.t.d >= t.d)) best.set(s.sigun, { s, t }); }
  for (const [sg, { s, t }] of best)
    out.push({ k: `t|${sg}|${t.lv}|${t.pct}`, tm: SNOW.tm, t: hmOf(SNOW.tm), cls: t.lv === "w3" ? "c-w3" : t.lv === "w1" ? "c-w1" : "c-w2", ic: "▲",
      html: `<b>${escH(sg)}</b> ${t.lv === "w1" ? `대설<b>주의보 기준 ${t.pct}%</b>` : t.lv === "w2" ? `대설<b>주의보 기준 넘음</b> · 경보 ${t.pct}%` : `대설<b>경보 기준 넘음</b>`}`
        + ` — 24시간 ${snowTxt(t.d)}cm (${escH(s.name)}${s.mt ? " · 산지" : ""})` });
  for (const [sg, list] of Object.entries((!CASE && ALERTS?.bySig) || {}))
    for (const it of list) if (/대설/.test(it.name) && !out.some(m => m.k === `a|${sg}|${it.name}`))
      out.push({ k: `a|${sg}|${it.name}`, tm: ALERTS.base, t: hmOf(ALERTS.base), cls: "c-w3", ic: "●", html: `<b>${escH(sg)}</b> <b>${escH(it.name)}</b> 발효 중` });
  return out.sort((a, b) => String(a.tm || "").localeCompare(String(b.tm || "")));
}
function drawSnowMsg() {
  let box = $("snowmsg");
  // 꺼 둔다(사용자 12-20 '지도를 가리고 테마와도 안 맞는다 — 숨기자'). 주소에 ?snowmsg=1 일 때만 보인다
  const ms = snowOn() && Q.get("snowmsg") === "1" ? snowMsgs() : [];
  if (!ms.length) { if (box) box.hidden = true; document.body.classList.remove("sm-idle"); return; }
  if (!box) {
    box = document.createElement("div"); box.id = "snowmsg"; $("stage").appendChild(box); snowShield(box);
    box.addEventListener("click", ev => {
      if (ev.target.closest(".hide")) { snowMsgHide(true); return; }
      if (ev.target.closest(".show")) { snowMsgHide(false); return; }
      if (ev.target.closest(".x")) { SNMSG_FOLD = !SNMSG_FOLD; try { localStorage.setItem("gn-snmsg-fold", SNMSG_FOLD ? "1" : "0"); } catch {} drawSnowMsg(); }
    });
  }
  const seen = SNMSG_SEEN, max = innerHeight < 820 ? 3 : 6, shown = ms.slice(-max);
  SNMSG_SEEN = new Set(ms.map(m => m.k));
  box.hidden = false;
  box.classList.toggle("off", SNMSG_HIDE);
  if (SNMSG_HIDE) {
    const nw = seen ? ms.filter(m => !seen.has(m.k)).length : 0;
    box.innerHTML = `<button type="button" class="show${nw ? " nw" : ""}" title="'지금 볼 것' 펴기 — ${ms.length}건${nw ? ` · 새 것 ${nw}` : ""}">💬 <b>${ms.length}</b></button>`;
    placeSnowMsg();
    return;
  }
  box.classList.toggle("fold", SNMSG_FOLD);
  box.innerHTML = `<div class="hd"><b>지금 볼 것</b><span>${ms.length}건${SNOW.sample ? " · 샘플" : ""}</span><button type="button" class="x">${SNMSG_FOLD ? "펼치기 ▴" : "접기 ▾"}</button><button type="button" class="hide" title="숨기기 — 작은 💬 단추만 남는다(눌러서 다시)" aria-label="숨기기">✕</button></div>`
    + (SNMSG_FOLD ? "" : `<div class="ms">${shown.map(m => `<div class="m ${m.cls}${m.old ? " old" : ""}${seen && !seen.has(m.k) ? " new" : ""}"><span class="ic">${m.ic}</span><span class="t">${m.t}</span><span>${m.html}</span></div>`).join("")}</div>`);
  placeSnowMsg();
  smWake();
}
/* 자리 — 왼쪽 아이콘 줄 밑(지도 왼쪽 빈자리). 지도를 가렸다(사용자 12-20 '하동 옆은 지도를 가린다 — 두번째 자리에, 마우스 움직이면 아이콘').
   마우스가 3초 쉬면 왼쪽 아이콘이 숨고 상자가 그 자리(맨 위)로 올라간다. 움직이면 아이콘이 다시 뜨고 상자는 그 밑으로.
   특보 줄(#ly-alerts)이 아이콘 밑에 펼쳐져 있으면 그 밑. 밑 끝은 범례 위까지(넘치면 상자 안에서 밀린다) */
function placeSnowMsg() {
  const box = $("snowmsg"), st = $("stage");
  if (!box || box.hidden || !st) return;
  const k = V?.k || 1, sr = st.getBoundingClientRect(), al = $("ly-alerts");
  const alOn = al && !al.hidden && al.offsetHeight > 0 && !document.body.classList.contains("al-idle") && !document.body.classList.contains("tp-noal");
  const idle = document.body.classList.contains("sm-idle") && !alOn && !TP_IDLE;
  const parts = TP_IDLE ? [$("tplist"), ...(alOn ? [al] : [])] : idle ? [$("ly-btn")] : [...document.querySelectorAll("#layers > .ly-ic, #ly-act"), ...(alOn ? [al] : [])];
  const rs = parts.filter(e => e && e.offsetHeight).map(e => e.getBoundingClientRect());
  if (!rs.length) return;
  const left = Math.min(...rs.map(r => r.left)), y = idle ? Math.min(...rs.map(r => r.top)) : Math.max(...rs.map(r => r.bottom)) + 12;
  box.style.left = Math.max(8, (left - sr.left) / k) + "px";
  box.style.top = ((y - sr.top) / k) + "px";
  box.style.bottom = "auto";
  const lg = $("legend")?.getBoundingClientRect(), bt = lg && lg.height ? lg.top - 12 : sr.bottom - 16;
  box.style.maxHeight = Math.max(90, (bt - y) / k).toFixed(0) + "px";
  document.body.classList.toggle("tp-nosm", TP_IDLE && (bt - y) / k < 80);
}
let SM_IDLE_T = null;
function smWake() {
  if (document.body.classList.contains("sm-idle")) { document.body.classList.remove("sm-idle"); placeSnowMsg(); }
  clearTimeout(SM_IDLE_T);
  if ($("snowmsg")?.hidden !== false || SNMSG_HIDE) return;
  SM_IDLE_T = setTimeout(function chk() {
    const busy = $("lefttop")?.matches(":hover") || [...($("layers")?.querySelectorAll(".ly-pop") || [])].some(p => p.id !== "ly-alerts" && !p.hidden);
    if (busy) { SM_IDLE_T = setTimeout(chk, 1000); return; }
    if ($("snowmsg")?.hidden === false && !SNMSG_HIDE) { document.body.classList.add("sm-idle"); placeSnowMsg(); }
  }, 3000);
}
addEventListener("pointermove", () => smWake(), { passive: true });
addEventListener("resize", () => placeSnowMsg());
/* 가운데 전체 표 — 모든 지점(지도에 보이는 값이 많은 순, 그 칸을 파랗게) · 누적적설과 신적설(3시간 · 24시간 · 오늘)을 나란히, ⓘ 는 그 뜻. 바깥 · Esc 로 닫는다 */
function snowTable(pick) {
  let w = $("sntbl");
  if (!SNOW) return;
  if (!w) {
    w = document.createElement("div"); w.id = "sntbl"; w.hidden = true; $("stage").appendChild(w); snowShield(w);
    w.addEventListener("click", ev => {
      if (ev.target === w || ev.target.closest(".x")) { snowTable(false); return; }
      const b = ev.target.closest(".dfb");
      if (b) { const d = w.querySelector(".df"); d.hidden = !d.hidden; b.setAttribute("aria-expanded", String(!d.hidden)); }
    });
    addEventListener("keydown", ev => { if (ev.key === "Escape" && !w.hidden) { snowTable(false); ev.stopPropagation(); } }, true);
  }
  if (pick === false) { w.hidden = true; return; }
  const all = [...(SNOW.stations || [])].sort((a, b) => (snowV(b) || 0) - (snowV(a) || 0) || (b.sd || 0) - (a.sd || 0) || (b.d24 || 0) - (a.d24 || 0) || a.sigun.localeCompare(b.sigun, "ko") || a.name.localeCompare(b.name, "ko"));
  const tm = /^\d{12}$/.test(SNOW.tm || "") ? `${SNOW.tm.slice(4, 6)}.${SNOW.tm.slice(6, 8)} ${SNOW.tm.slice(8, 10)}:${SNOW.tm.slice(10)} 관측` : "";
  const cell = (v, plus) => v == null ? "결측" : v > 0 ? (plus ? "+" : "") + snowTxt(v) : "—", on = k => k === SNOW_KEY ? ' class="k"' : "";
  w.innerHTML = `<div class="pn" role="dialog" aria-label="적설 전체 표"><div class="hd"><b>적설 전체 표</b><span>${SNOW.sample ? "샘플 — 실제 관측이 아님" : escH(tm)} · 단위 cm</span>
      ${SNOW.alert?.length ? `<em>대설특보 ${escH(SNOW.alert.join(" · "))}</em>` : ""}<button type="button" class="dfb" aria-expanded="false" title="누적적설 · 신적설이 무엇인지">ⓘ 뜻</button><button type="button" class="x" aria-label="닫기">✕</button></div>
    <div class="df" hidden>${snowDefs()}<p><b>대설 기준 %</b> = 24시간 신적설 ÷ 특보 기준. 주의보 ${SN_WATCH}cm부터 세고, 넘으면 경보 ${SN_WARN}cm(▲ 산지 ${SN_WARN_MT}cm)로 셉니다.<br><b>—</b> 새로 쌓인 눈이 없음(0.5cm 미만 포함) · <b>결측</b> 자료를 못 받음</p></div>
    <div class="tb"><table><thead><tr><th rowspan="2">시군</th><th rowspan="2">지점</th><th rowspan="2">해발</th><th rowspan="2" class="sum${SNOW_KEY === "sd" ? " k" : ""}">누적적설<small>지금 깊이</small></th><th colspan="3" class="nw">신적설 <small>새로 쌓인 눈</small></th><th rowspan="2">기온</th><th rowspan="2">대설 기준</th></tr>
      <tr class="s2"><th${on("d3")}>3시간</th><th${on("d24")}>24시간</th><th${on("day")}>오늘</th></tr></thead><tbody>
    ${all.map(s => `<tr data-s="${escH(s.stn)}" class="${s.sd > 0 || snowV(s) > 0 ? "" : "z"}${(s.d24 || 0) >= 5 ? " ov" : ""}${pick === s.stn ? " sel" : ""}"><td>${escH(s.sigun)}</td><td>${s.mt ? "▲ " : ""}${escH(s.name)}</td><td>${s.ht != null ? Math.round(s.ht) + "m" : "—"}</td><td${on("sd")}>${s.sd == null ? "결측" : s.sd > 0 ? snowTxt(s.sd) : "0"}</td><td${on("d3")}>${cell(s.d3, 1)}</td><td${on("d24")}>${cell(s.d24)}</td><td${on("day")}>${cell(s.day)}</td><td>${snowTa(s.ta) || "—"}</td><td>${snowLvTag(s) || "—"}</td></tr>`).join("")}
    </tbody></table></div><div class="ft"><i>파란 칸</i> = 지금 지도에 보이는 값 · ▲ 산지(해발 ${MT_NOTE}m 이상) · 굵게 = 24시간 신적설 5cm 이상(대설주의보 기준)</div></div>`;
  w.hidden = false;
  w.querySelectorAll("tbody tr").forEach(tr => { tr.onmouseenter = () => snowHl(tr.dataset.s); });
  w.querySelector(".tb")?.querySelector("tr.sel")?.scrollIntoView({ block: "center" });
}
const MT_NOTE = 500;
