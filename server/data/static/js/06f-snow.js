"use strict";
/* ── 눈 · 적설 — 기상청 적설관측(경남 55곳 남짓, /api/snow · 10분마다 수집) ──
   레이어 '눈 · 적설': 강수량 파랑 면 위에 얹는다 — 지금 눈이 오는 읍면동(동네예보 실황 강수형태)은 노랑 면 · 비/눈은 청록 면(색은 범례 오른쪽 클릭으로 바꾼다, 이 브라우저에 기억) ·
   눈 쌓인 지점은 점 + "❄ 9.7cm" 배지(산지는 ▲) · 지도 위쪽 가로 목록(쌓인 눈 많은 순, 시군 / 지점 / cm / 3시간 증가) · 목록이나 머리를 누르면 가운데 전체 표.
   눈이 관측되거나 대설특보가 나면 저절로 켠다(끄면 이 창에서는 그대로 끔).
   하위 '적설'(7 키): 시군 안쪽 테두리를 쌓인 눈 깊이 색으로 두른다 — 면은 비 · 눈 색 그대로라 둘이 같이 보인다(12-22, 전에는 비 색을 지우고 면을 덮었다). 지점은 0cm 까지 다 — 서부경남은 눈만 오는 날이 있어 시군을 확대해 볼 때.
   SNOW = { tm, active, alert: [시군], falling: [시군], pty: {시군: {snow, mix, rain: [읍면동]}}, stations: [{stn, name, sigun, lon, lat, ht, mt, sd, d3, d24, day}], siguns: {시군: {sd, d3, d24, stn}} }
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
    { stn: "946", name: "북상", sigun: "거창", lon: 127.8183, lat: 35.7798, ht: 325, sd: 7.5, d3: 4.0, d24: 8.0 },
    { stn: "284", name: "거창", sigun: "거창", lon: 127.9099, lat: 35.6674, ht: 228, sd: 4.2, d3: 3.1, d24: 5.5 },
    { stn: "264", name: "함양군", sigun: "함양", lon: 127.7454, lat: 35.5114, ht: 152, sd: 2.5, d3: 2.0, d24: 3.0 },
    { stn: "289", name: "산청", sigun: "산청", lon: 127.8791, lat: 35.4130, ht: 138, sd: 1.0, d3: 0, d24: 1.0 },
    { stn: "285", name: "합천", sigun: "합천", lon: 128.1699, lat: 35.5650, ht: 33, sd: 0.5, d3: 0.5, d24: 0.5 },
    { stn: "872", name: "지리산", sigun: "산청", lon: 127.7563, lat: 35.3191, ht: 865, mt: true, sd: 12.0, d3: 3.0, d24: 9.0 },
    { stn: "192", name: "진주", sigun: "진주", lon: 128.0400, lat: 35.1638, ht: 30, sd: 0, d3: 0, d24: 0 },
  ],
};
let SNOW = Q.get("snow") === "sample" || test ? SNOW_SAMPLE : null, SNOW_OFF = false;
let SNBOX = [];                                         // 적설 딱지 자리(drawSnow — 서로 비키게)
const snowOn = () => !!(SNOW && OV.has("snow") && !CASE);
const snowOnly = () => snowOn() && OV.has("snowonly");
/* 눈 색 — 파랑 강수 면과 안 헷갈리게 눈은 초록, 비/눈은 청록이 기본. 범례 항목을 오른쪽 클릭해 바꾼다(이 브라우저에 기억) */
const SNOW_DEF = { snow: "#F2D23C", mix: "#14C9A8" };   // 눈 노랑 ~50° · 눈/비 청록 170° · 비 파랑 ~203°(12-10 — 자홍은 너무 튀었고, 초록은 청록과 붙어 보였다)
let SNOW_C = { ...SNOW_DEF };
try { Object.assign(SNOW_C, JSON.parse(localStorage.getItem("gn-snow-col") || "{}")); } catch {}
const snowCss = () => { const r = document.documentElement.style; r.setProperty("--sn-snow", SNOW_C.snow); r.setProperty("--sn-mix", SNOW_C.mix); };
snowCss();
const snowTxt = v => (v >= 10 ? v.toFixed(0) : v.toFixed(1)).replace(/\.0$/, "");
const SNOW_ST = [0.5, 1, 3, 5, 10, 20, 30];                       // 적설 시군 테두리 색 — cm(대설 기준 5 · 20 · 산지 30 을 끊는다)
const SNOW_COL = ["#F5EEFC", "#E2CFF7", "#CDA9F0", "#B57FE6", "#9A55D6", "#7C33BC", "#5A1A94"];   // 보라 — 비 파랑 · 눈 노랑 · 비/눈 청록과 갈리게
const snowCol = v => { let c = null; SNOW_ST.forEach((t, i) => { if (v >= t) c = SNOW_COL[i]; }); return c; };

/* 눈 색 단계 — 강수 면을 눈 오는 곳은 초록 단계, 눈/비는 보라 단계로(파랑 단계와 같은 눈금 · 같은 칸 수).
   ⚠️ 예전에는 그 읍면동을 단색으로 덮어 얼마나 오는지 안 보였다(12-10). 이제 색으로 종류, 짙기로 양을 함께 읽는다.
   칸마다 **지금 강수 색(테마 · 기상청 색)의 밝기**는 그대로 두고 색조만 바꾼다(HSL — 색조는 기준색, 채도는 기준색에서 너무 흐리거나 짙지 않게).
   어두운 테마는 적을수록 어둡고 밝은 테마는 적을수록 옅어서, 같은 양이면 파랑과 같은 밝기로 보인다.
   색조 간격(12-10): 눈 노랑 ~50° · 눈/비 청록 170° · 비 파랑 ~203° — 셋이 한눈에 갈리게. 적은 양도 색조가 보이게 채도를 남긴다 */
const mixHex = (a, b, p) => { const x = hexRgb(a), y = hexRgb(b); return "#" + x.map((v, i) => Math.round(v + (y[i] - v) * p).toString(16).padStart(2, "0")).join(""); };
function rgbHsl([r, g, b]) {
  r /= 255; g /= 255; b /= 255;
  const mx = Math.max(r, g, b), mn = Math.min(r, g, b), l = (mx + mn) / 2, d = mx - mn;
  if (!d) return [0, 0, l];
  const s = d / (1 - Math.abs(2 * l - 1));
  const h = mx === r ? ((g - b) / d + 6) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [h * 60, s, l];
}
function hslHex(h, s, l) {
  const c = (1 - Math.abs(2 * l - 1)) * s, x = c * (1 - Math.abs((h / 60) % 2 - 1)), m = l - c / 2;
  const [r, g, b] = h < 60 ? [c, x, 0] : h < 120 ? [x, c, 0] : h < 180 ? [0, c, x] : h < 240 ? [0, x, c] : h < 300 ? [x, 0, c] : [c, 0, x];
  return "#" + [r, g, b].map(v => Math.round((v + m) * 255).toString(16).padStart(2, "0")).join("");
}
/* 눈 · 눈/비 색 단계 — 자기 눈금(snowScales)의 칸 수만큼, 기준색 색조로 어둡게 → 밝게(밝은 테마는 반대). 칸끼리 밝기 차를 크게 둬 구분되게.
   ⚠️ 12-10 전에는 비 파랑의 밝기를 따라가 적은 양(4~9㎜)이 한두 칸에 몰려 거창 · 함양이 한 색처럼 보였다 */
function snowRamp(k, n) {
  const [h, s0] = rgbHsl(hexRgb(SNOW_C[k] || SNOW_DEF[k])), s = Math.max(0.6, Math.min(0.9, s0));
  const dark = rgbHsl(rgbOf("var(--land)"))[2] < 0.5;
  const [l0, l1] = dark ? [0.26, 0.82] : [0.86, 0.3];
  return Array.from({ length: n }, (_, i) => hslHex(h, s, l0 + (l1 - l0) * (n > 1 ? i / (n - 1) : 1)));
}
/* 눈 · 눈/비 자기 눈금 — 그 칸들의 최댓값(hi)이 끝 눈금 안에 드는 가장 작은 자(비 누적 자동 눈금과 같은 생각).
   그래서 4~9㎜ 눈도, 많이 오는 눈도 일곱 칸에 고루 퍼진다. 단위는 강수량(㎜, 녹은 물) — 쌓인 눈(cm)은 지점 배지 */
const SNOW_LADDER = [
  [0.1, 0.5, 1, 2, 3, 4, 5],
  [0.1, 1, 2, 4, 6, 8, 10],
  [0.1, 1, 3, 5, 10, 15, 20],
  [0.1, 2, 5, 10, 15, 20, 30],
  [0.1, 5, 10, 20, 30, 45, 60],
  [0.1, 10, 20, 40, 60, 90, 120],
  [0.1, 20, 50, 80, 120, 180, 250],
];
let SNOW_SC = {};                                         // { snow: {steps, cols, hi}, mix: … } — 지도에 그 종류가 있을 때만
function snowScales(gr, pm, fac) {
  const hi = [0, 0, 0], has = [false, false, false], { u } = gr, m = pm.m;
  for (let i = 0; i < u.length; i++) { const k = m[i]; if (k) { has[k] = true; const v = u[i]; if (v !== MISSING && v > hi[k]) hi[k] = v; } }
  const out = {};
  [["snow", 1], ["mix", 2]].forEach(([k, i]) => {
    if (!has[i]) return;
    const mm = hi[i] * fac / 10, steps = SNOW_LADDER.find(st => mm <= st.at(-1) * 1.1) || SNOW_LADDER.at(-1);
    out[k] = { steps, cols: snowRamp(k, steps.length), hi: mm };
  });
  const was = JSON.stringify(SNOW_SC);
  SNOW_SC = out;
  if (JSON.stringify(out) !== was) setTimeout(buildLegend, 0);   // 범례 세로 띠를 새 눈금으로
  return out;
}
/* 범례 — 비 띠 옆에 눈 · 눈/비 세로 띠(같은 높이 · 자기 눈금). 눈 층이 켜져 있고 지도에 그 종류가 있을 때만 */
let SNOW_LG_WAS = false;                                   // 직전 범례에 눈 띠가 있었나 — 새로 나올 때만 들어오는 움직임
function snowCols(bh) {
  if (!snowOn()) return "";
  return ["snow", "mix"].filter(k => SNOW_SC[k]).map(k => {
    const { steps, cols, hi } = SNOW_SC[k], ch = bh / steps.length;
    return `<div class="lcol sn${SNOW_LG_WAS ? "" : " enter"}" data-sk="${k}" title="${k === "snow" ? "눈" : "눈/비"} 오는 곳 강수량(㎜) — 자기 눈금(최대 ${hi.toFixed(1)}㎜에 맞춤) · 누르면 색 고르기">
      <div class="lh">${k === "snow" ? "눈" : "눈/비"}</div>
      <div class="rows in" style="--ch:${ch.toFixed(1)}px"><div class="band sn" style="height:${bh}px">${cols.map(c => `<i style="background:${c}"></i>`).join("")}</div>
      <div class="ticks">${steps.map((v, i) => `<span style="bottom:${(i * ch).toFixed(1)}px">${v}</span>`).join("")}</div></div></div>`;
  }).join("");
}
/* 범례를 다시 쓸 때 — 눈 띠가 사라지면 먼저 미끄러져 나간 뒤 바꾼다. 나머지는 곧바로 */
function lgSwap(lg, html, hasSnow) {
  const old = [...lg.querySelectorAll(".lcol.sn")];
  SNOW_LG_WAS = hasSnow;
  if (!hasSnow && old.length) {
    clearTimeout(lgSwap.t);
    old.forEach(e => e.classList.add("leave"));
    lg.querySelectorAll(".rows.in").forEach(e => e.classList.add("leaving"));
    return new Promise(res => { lgSwap.t = setTimeout(() => { lg.innerHTML = html; res(); }, 320); });
  }
  lg.innerHTML = html;
  return null;
}
/* 눈 · 비/눈을 칠하는 방식 — "grid" 5km 격자(기상청 강수형태 칸 그대로, 기본) · "emd" 읍면동 전체(그 읍면동 대표 칸 하나로). 레이어 메뉴 '눈' 밑에서 고르고 이 브라우저에 기억.
   칸 값 SNOW.ptg(경남 상자 5km 칸마다 한 글자, 행 남→북: 0 없음 · 1 눈 · 2 비/눈 · 3 비)가 없는 옛 스냅숏 · 샘플은 읍면동 방식으로 물러선다 */
let SNOW_PAINT = "grid";
try { if (localStorage.getItem("gn-snow-paint") === "emd") SNOW_PAINT = "emd"; } catch {}
const snowGrid = () => SNOW_PAINT === "grid" && typeof SNOW?.ptg === "string" && SNOW.ptg.length === META?.grids?.dfs.w * META?.grids?.dfs.h;
function setSnowPaint(v) {
  SNOW_PAINT = v === "emd" ? "emd" : "grid";
  try { localStorage.setItem("gn-snow-paint", SNOW_PAINT); } catch {}
  renderLayers(); snowRedraw(); drawSnow(); buildLegend();
}
const snowPaintRow = () => `<div class="ly-it sub ly-snp${OV.has("snow") ? "" : " off"}"><span></span><b>칠하기</b><span class="seg">${[["grid", "격자", "기상청 강수형태 5km 칸 그대로"], ["emd", "읍면동 전체", "읍면동마다 대표 칸 하나로 통째로"]]
  .map(([v, l, t]) => `<button type="button" data-snp="${v}" aria-pressed="${SNOW_PAINT === v}" title="${t}"${OV.has("snow") ? "" : " disabled"}>${l}</button>`).join("")}</span></div>`;
/* 격자 칸마다 0 = 비(파랑) · 1 = 눈 · 2 = 눈/비 — 5km 칸 값(ptg)이나 읍면동 칸 지도(MEMD)로. 경남 땅만. 눈 층이 꺼졌으면 null(파랑 그대로) */
const PTYM = new Map();
function snowPtyMask(grid, h, w) {
  if (!snowOn() || BV.on) return null;
  const pty = SNOW.pty || {}, byCell = snowGrid();
  if (byCell ? !/[12]/.test(SNOW.ptg) : !Object.values(pty).some(v => v.snow?.length || v.mix?.length)) return null;
  if (!(MEMD instanceof Uint16Array)) { if (!MEMD) loadEmd().then(() => { if (CUR && V?.s) draw(); drawSnow(); }); return null; }
  const key = `${grid}|${SNOW.tm}|${byCell ? SNOW.ptg : JSON.stringify(pty)}|${SNOW_C.snow}|${SNOW_C.mix}`;
  if (PTYM.has(key)) return PTYM.get(key);
  const typ = new Map();                                 // 읍면동 id → 1 눈 · 2 눈/비
  for (const [id, e] of EMDN) { const v = pty[e.sigun]; if (v?.snow?.includes(e.name)) typ.set(id, 1); else if (v?.mix?.includes(e.name)) typ.set(id, 2); }
  const g = META.grids, hb = g.hr, m = new Uint8Array(h * w), db = g.dfs;
  const [A, B, C] = g.dfs_to_hr.col, [Dd, E, F] = g.dfs_to_hr.row, det = A * E - B * Dd;
  const cell = (c5, r5) => { const t = c5 >= 0 && c5 < db.w && r5 >= 0 && r5 < db.h ? +SNOW.ptg[r5 * db.w + c5] : 0; return t < 3 ? t : 0; };
  // 500m 칸 → 그 칸이 든 5km 칸(dfs_to_hr 를 거꾸로)
  const hr5 = (cc, rr) => { const x = cc + hb.i0 - C, y = rr + hb.j0 - F; return cell(Math.round((E * x - B * y) / det) - db.i0, Math.round((A * y - Dd * x) / det) - db.j0); };
  const at = (cc, rr) => {
    if (cc < 0 || cc >= hb.w || rr < 0 || rr >= hb.h) return 0;
    const id = MEMD[rr * hb.w + cc];
    return byCell ? (EMDN.has(id) ? hr5(cc, rr) : 0) : typ.get(id) || 0;
  };
  if (grid === "hr") { for (let r = 0; r < h; r++) for (let c = 0; c < w; c++) m[r * w + c] = at(c, r); }
  else {                                                 // 5km 칸 — 가운데 500m 칸의 읍면동
    const land = byCell && landMask(grid, h, w);          // 격자 방식 — 땅에 걸친 칸은 가운데가 바다여도 칠한다
    for (let r = 0; r < h; r++) for (let c = 0; c < w; c++) {
      if (byCell && land[r * w + c]) { m[r * w + c] = cell(c, r); continue; }
      const x5 = db.i0 + c, y5 = db.j0 + r;
      m[r * w + c] = at(Math.round(A * x5 + B * y5 + C) - hb.i0, Math.round(Dd * x5 + E * y5 + F) - hb.j0);
    }
  }
  if (PTYM.size > 8) PTYM.clear();
  const o = { key, m };
  PTYM.set(key, o);
  return o;
}
/* 격자 방식의 칸 모양 — 500m 칸 가림판에서 종류마다 바깥 테두리(e)와 가로 줄 조각(f, 면을 채울 때). 좌표는 지도 칸, 끝 값은 시군(흐리게 하려고).
   지도를 옮길 때마다 다시 훑지 않게 가림판에 붙여 둔다 */
function snowCellShape(o) {
  if (o.shape) return o.shape;
  const { w, h, i0, j0 } = META.grids.hr, m = o.m, out = { 1: { e: [], f: [] }, 2: { e: [], f: [] } };
  const sg = i => EMDN.get(MEMD[i])?.sigun || "", at = (c, r) => c < 0 || c >= w || r < 0 || r >= h ? 0 : m[r * w + c];
  const X = c => i0 + c - 0.5, Y = r => j0 + r - 0.5;
  // 한 줄을 따라가며 on(i) 이 이어지고 종류 · 시군이 같은 동안 한 조각으로
  const runs = (n, idx, on, put) => {
    for (let i = 0; i < n;) {
      const p = idx(i), k = m[p];
      if (!k || !on(i)) { i++; continue; }
      const s = sg(p); let j = i + 1;
      while (j < n && m[idx(j)] === k && on(j) && sg(idx(j)) === s) j++;
      put(k, i, j, s); i = j;
    }
  };
  for (let r = 0; r < h; r++) {
    const ix = c => r * w + c;
    runs(w, ix, () => true, (k, a, b, s) => out[k].f.push([X(a), Y(r), X(b), Y(r + 1), s]));
    runs(w, ix, c => at(c, r - 1) !== m[ix(c)], (k, a, b, s) => out[k].e.push([X(a), Y(r), X(b), Y(r), s]));
    runs(w, ix, c => at(c, r + 1) !== m[ix(c)], (k, a, b, s) => out[k].e.push([X(a), Y(r + 1), X(b), Y(r + 1), s]));
  }
  for (let c = 0; c < w; c++) {
    const ix = r => r * w + c;
    runs(h, ix, r => at(c - 1, r) !== m[ix(r)], (k, a, b, s) => out[k].e.push([X(c), Y(a), X(c), Y(b), s]));
    runs(h, ix, r => at(c + 1, r) !== m[ix(r)], (k, a, b, s) => out[k].e.push([X(c + 1), Y(a), X(c + 1), Y(b), s]));
  }
  return (o.shape = out);
}
/* 눈 상태가 바뀌면 강수 면도 다시(칸 색이 달라진다) */
const snowRedraw = () => { if (CUR && V?.s) draw(); };

async function loadSnow() {
  if (SNOW?.sample || CASE) return;
  try { SNOW = await getJson("/api/snow"); } catch { return; }
  if (SNOW.active && !SNOW_OFF && !OV.has("snow")) OV.add("snow");   // 눈 · 대설특보 — 저절로 켠다(설정에는 남기지 않는다)
  renderLayers(); drawSnow(); buildLegend(); glLate(); modeIcon(); snowRedraw();
  if (CARDS && !CARDS.err) renderCards();
}
setInterval(loadSnow, 300e3);

function drawSnow() {
  const g = $("wsnow");
  if (!g) return;
  snowNames();
  if (!snowOn() || !V || !V.s) { g.innerHTML = ""; drawSnowMsg(); if (SNOW_ROT_T) { clearInterval(SNOW_ROT_T); SNOW_ROT_T = null; SNOW_CI = 0; } return; }
  if (SNOW_ROT && !SNOW_ROT_T) SNOW_ROT_T = setInterval(snowRotTick, 4000);
  const only = snowOnly(), sc = V.u / 3.3, gap = Math.max(6, 7 * sc), dim = sg => selOn() && !isSel(sg) ? " dim" : "";
  // 지금 눈이 오는 곳 — 읍면동 경계가 있으면 읍면동마다, 받는 동안은 시군째(눈이 하나라도 있으면 촘촘히)
  const pty = SNOW.pty || {};
  if (Object.keys(pty).length && !ETOPO && !drawSnow.w) drawSnow.w = ensureEmd().then(drawSnow);   // 한 번만 — 못 받으면 시군째로 남는다
  // 같은 종류(눈 · 눈/비)가 맞붙은 읍면동은 하나로 합쳐 바깥 테두리만 긋는다(topojson.merge — 맞닿은 경계선이 빠진다).
  // ⚠️ 예전에는 읍면동마다 따로 그어 눈 지역 안이 읍면동 경계로 잘게 갈렸다(12-10). 흐리게(dim) 할 시군은 따로 묶는다
  const ramp = MEMD instanceof Uint16Array && CUR ? " edge" : "";   // 칸이 초록 · 청록 단계로 칠해졌으면 테두리만
  const hb = META?.grids?.hr, cm = snowGrid() && hb ? snowPtyMask("hr", hb.h, hb.w) : null;   // 격자 방식 — 테두리도 칸 모양을 따른다
  const groups = new Map();                              // "종류|dim" → 읍면동(또는 시군) 도형들
  const put = (k, sg, x) => { const key = `${k}|${dim(sg)}`; if (!groups.has(key)) groups.set(key, []); groups.get(key).push(x); };
  for (const [sg, v] of Object.entries(pty)) for (const k of ["snow", "mix"]) {
    if (!v[k]?.length) continue;
    if (ETOPO) for (const g of ETOPO.objects.emd.geometries) { if (g.properties.sigun === sg && v[k].includes(g.properties.name)) put(k, sg, g); }
    else if (!v.snow?.length || k === "snow") put(k, sg, sg);   // 읍면동 경계를 받기 전 — 시군째(한 종류만)
  }
  const fallArea = cm ? [[1, "snow"], [2, "mix"]].flatMap(([t, k]) => {
    const by = {}, px = v => v.toFixed(1);
    for (const [x0, y0, x1, y1, sg] of snowCellShape(cm)[t][ramp ? "e" : "f"]) {
      const a = px(V.toX(x0)), b = px(V.toY(y0)), c = px(V.toX(x1)), d = px(V.toY(y1)), dm = dim(sg);
      by[dm] = (by[dm] || "") + (ramp ? `M${a},${b}L${c},${d}` : `M${a},${b}H${c}V${d}H${a}Z`);
    }
    return Object.entries(by).map(([dm, d]) => `<path class="sna ${k}${ramp}${dm}" d="${d}"/>`);
  }).join("") : [...groups].map(([key, xs]) => {
    const [k, dm] = key.split("|");
    const geo = ETOPO ? topojson.merge(ETOPO, xs) : { type: "FeatureCollection", features: xs.map(sg => FEAT.find(f => f.properties.sigun === sg)).filter(Boolean) };
    return `<path class="sna ${k}${ramp}${dm}" d="${PATH(geo)}"/>`;
  }).join("");
  // 쌓인 눈 — 시군 안쪽으로만 두른다(제 모양으로 잘라 이웃 시군 색과 겹치지 않게). 면을 덮지 않아 비 색이 그대로 보인다
  const bw = Math.max(4, Math.min(9, V.u * 0.75));
  let defs = "";
  const areas = Object.entries(only ? SNOW.siguns || {} : {}).map(([sg, s], i) => {
    const ft = FEAT.find(f => f.properties.sigun === sg), c = snowCol(s.sd || 0);
    if (!ft || !c) return "";
    const d = PATH(ft);
    defs += `<clipPath id="snclip${i}"><path d="${d}"/></clipPath>`;
    return `<g class="snf${dim(sg)}" clip-path="url(#snclip${i})"><path class="cs" d="${d}" style="stroke-width:${(bw * 2 + 3).toFixed(1)}px"/><path d="${d}" style="stroke:${c};stroke-width:${(bw * 2).toFixed(1)}px"/></g>`;
  }).join("");
  const r = Math.max(10, Math.min(16, V.u * 1.3)), fs = Math.max(12, Math.min(17, V.u * 2.0));
  // 눈만 보기 · 시군을 골랐으면 0cm 지점도(어디서 재는지) — 아니면 쌓인 곳만
  const pick = s => (s.sd > 0) || (only && s.sd === 0 && (!selOn() || isSel(s.sigun)));
  SNBOX = [];                                            // 이번에 놓은 칩 · 적설 딱지 자리(서로 비키게) — 많이 쌓인 곳이 나중에 놓여 위에 온다
  // 시군 이름 위 칩 — 앞으로 3시간 안에 눈 · 비/눈으로 바뀔 시군(초단기예측 강수형태 · 점선 = 아직 안 온 것). 사용자 12-20 시안
  const chips = Object.entries((!CASE && SNOW.fc) || {}).map(([sg, c]) => {
    const ft = FEAT.find(f => f.properties.sigun === sg);
    if (!ft) return "";
    const f = FSN * 0.46, txt = `${+c.h}시~ ${c.k === "snow" ? "눈" : "비/눈"}`, w = txt.length * f * 0.66 + f * 1.3, h = f * 1.55;
    const x = V.toX(ft.properties.lx), y = V.toY(ft.properties.ly) - FSN * 0.62 - h - 3;
    SNBOX.push({ x0: x - w / 2, x1: x + w / 2, y0: y, y1: y + h, sn: true });
    const at = (c.emd || []).join(" · ") + (c.n > (c.emd || []).length ? ` 등 ${c.n}곳` : "");
    return `<g class="snc2 ${c.k}${dim(sg)}"><title>${escH(`${sg} ${+c.h}시부터 ${c.k === "snow" ? "눈" : "비/눈"} 예상(초단기예측 강수형태)${at ? ` — ${at}` : ""}`)}</title>
      <rect x="${(x - w / 2).toFixed(1)}" y="${y.toFixed(1)}" width="${w.toFixed(1)}" height="${h.toFixed(1)}" rx="${(h / 2).toFixed(1)}"/>
      <text x="${x.toFixed(1)}" y="${(y + h / 2).toFixed(1)}" style="font-size:${f.toFixed(1)}px">${escH(txt)}</text></g>`;
  }).join("");
  const marks = (SNOW.stations || []).filter(pick).sort((a, b) => (a.sd || 0) - (b.sd || 0)).map(s => {
    const [cx, cy] = LCCF(s.lon, s.lat), x = V.toX(cx), y = V.toY(cy), zero = !(s.sd > 0), rr = zero ? r * 0.4 : r * 0.42;
    const lab = zero ? (selOn() && isSel(s.sigun) ? `${s.name} 0` : "") : snowLab(s, 0);
    // 딱지가 시군 이름 · 그 밑 기온 줄 · 앞서 놓은 딱지와 겹치면 비킨다(사용자 12-20 함양 '❄ 2.5cm' 가 기온을 가렸다).
    // 차례: 점 위 → 점 아래 → 작게(0.75배) 위 → 작게 아래 → 그래도 겹치면 처음 자리(어쩔 수 없음)
    let lf = fs, w = 0, bh = 0, by = 0;
    if (lab) {
      const hit = t => [...NAMEBOX, ...SNBOX].some(n => x + w / 2 > n.x0 && x - w / 2 < n.x1 && t + bh > n.y0 && t < n.y1 + (n.sn ? 2 : FSN * 0.9));
      const tries = [[fs, "up"], [fs, "dn"], [fs * 0.75, "up"], [fs * 0.75, "dn"]];
      const put = ([f, d]) => { lf = f; w = lab.length * f * 0.6 + 10; bh = f * 1.35; by = d === "up" ? y - rr - f * 1.55 : y + rr + f * 0.2; };
      if (!tries.some(t => (put(t), !hit(by)))) put(tries[0]);
      SNBOX.push({ x0: x - w / 2, x1: x + w / 2, y0: by, y1: by + bh, sn: true });
    }
    return `<g class="snp${zero ? " z" : ""}${s.mt ? " mt" : ""}${dim(s.sigun)}" data-s="${escH(s.stn)}">
      <circle cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="${rr.toFixed(1)}"/>
      ${lab ? `<rect x="${(x - w / 2).toFixed(1)}" y="${by.toFixed(1)}" width="${w.toFixed(1)}" height="${bh.toFixed(1)}" rx="${(lf * 0.4).toFixed(1)}"/>
      <text x="${x.toFixed(1)}" y="${(by + lf * 1.0).toFixed(1)}" text-anchor="middle" style="font-size:${lf.toFixed(1)}px">${escH(zero ? lab : snowLab(s, SNOW_ROT ? SNOW_CI : 0))}</text>` : ""}
      <title>${escH(`${s.name}(${s.sigun}${s.mt ? ` · 산지 ${Math.round(s.ht)}m` : ""}) 적설 ${s.sd == null ? "결측" : snowTxt(s.sd) + "cm"}`
        + (s.d3 > 0 ? ` · 3시간 동안 ${snowTxt(s.d3)}cm 쌓임` : "") + (s.d24 > 0 ? ` · 24시간 신적설 ${snowTxt(s.d24)}cm` : ""))}</title></g>`;
  }).join("");
  g.innerHTML = (defs ? `<defs>${defs}</defs>` : "") + fallArea + areas + chips + marks;
  snowList(); snowHl(SNOW_HL); drawSnowMsg();
}
/* 범례 옆 — 적설을 켰으면 시군 테두리 깊이 색 · 적설 표(많이 쌓인 곳부터, 산지는 ▲) · 관측 시각 */
function snowLegend() {
  if (!snowOnly()) return "";                             // 눈 · 눈/비 색은 비 띠 옆 세로 띠가 보여 준다(12-10)
  return `<div class="snlg"><div class="snsc">${SNOW_SC_CM()}<span>cm 쌓인 눈(시군 테두리)</span></div></div>`;
}
const SNOW_SC_CM = () => SNOW_ST.map((t, i) => `<span><b style="background:${SNOW_COL[i]}"></b>${t}</span>`).join("");
/* 왼쪽 위 화면 단추(#mode) — 지금 오는 것(동네예보 실황 강수형태)을 한눈에.
   비만 · 아무것도 없음 🌧️ · 눈만 🌨️ · 비와 눈이 함께(또는 비/눈) 🌧️ 에 ❄ 배지. 폭염 화면은 ☀️ */
function snowNow() {
  const p = (!CASE && SNOW?.pty) || {}, sg = k => Object.keys(p).filter(s => p[s][k]?.length);
  const snow = [...new Set([...sg("snow"), ...sg("mix")])], rain = [...new Set([...sg("rain"), ...sg("mix")])];
  return { snow, rain, kind: snow.length && rain.length ? "both" : snow.length ? "snow" : "rain" };
}
function modeIcon() {
  const m = $("mode");
  if (!m) return;
  const n = HEAT ? null : snowNow(), k = n?.kind || "rain";
  m.className = m.className.replace(/\bw-\w+/g, "").trim() + ` w-${HEAT ? (COLD ? "cold" : "heat") : k}`;
  m.innerHTML = HEAT ? (COLD ? "❄️" : "☀️") : k === "snow" ? "🌨️" : k === "both" ? `🌧️<b class="mb" aria-hidden="true">❄</b>` : "🌧️";
  const what = !n || k === "rain" ? "" : k === "snow" ? ` · 지금 눈(${n.snow.join(" · ")})` : ` · 지금 비와 눈(눈 ${n.snow.join(" · ")})`;
  const cur = !HEAT ? "호우" : COLD ? "겨울" : "폭염", nxt = !HEAT ? "폭염" : COLD ? "호우" : "겨울";
  m.title = `${cur} 화면${what} — 눌러서 ${nxt} 화면으로 (M)`;
  m.setAttribute("aria-label", m.title);
}
/* 지금 눈 · 비/눈 — 동네예보 실황 강수형태. emd 를 주면 그 읍면동만, 아니면 그 시군에 하나라도. 눈이 비/눈보다 앞선다 */
function snowFall(sig, emd) {
  const v = snowOn() && SNOW.pty?.[sig];
  if (!v) return "";
  const has = k => emd ? v[k]?.includes(emd) : v[k]?.length;
  return has("snow") ? "snow" : has("mix") ? "mix" : "";
}
/* 지도 위 시군 이름 — 지금 눈 오는 시군은 눈 색, 비/눈은 비/눈 색(사용자 12-19). 색은 CSS 변수라 범례에서 바꾸면 같이 바뀐다.
   특보 · 상황 이름 색(.nm.wa)이 있으면 그것이 앞선다 */
function snowNames() {
  for (const t of $("names")?.querySelectorAll(".nm") || []) {
    const k = snowFall(t.dataset.s);
    t.classList.toggle("sn-snow", k === "snow"); t.classList.toggle("sn-mix", k === "mix");
  }
}
/* 강수 누적 한 줄의 눈 — k: 지금 눈 · 비/눈(그 줄 자리의 읍면동), cm: 쌓인 눈 · at: 어디서 잰 값.
   격자 줄은 이름이 읍면동이다. 지점 줄은 자리(500m 칸)로 읍면동을 찾고, 읍면동 지도를 아직 못 받았으면 시군 줄만 시군째로.
   쌓인 눈은 같은 시군 같은 이름 적설계, 없으면 시군 줄만 시군 최대(예전 이름 옆 '❄3' 칩과 같은 값) */
function rowSnow(r, A) {
  if (!snowOn()) return { k: "", cm: 0 };
  let k = "";
  if (A.basis === "grid" && A.sel) k = snowFall(r.sig, r.stn);
  else {
    const id = r.pos && MEMD instanceof Uint16Array ? emdIdAt(r.pos.x, r.pos.y) : null, e = id && EMDN?.get(id);
    k = e ? snowFall(e.sigun, e.name) : A.sel ? "" : snowFall(r.sig);
  }
  const st = (SNOW.stations || []).find(s => s.sigun === r.sig && s.name === r.stn && s.sd > 0);
  const sg = !st && !A.sel && SNOW.siguns?.[r.sig];
  return st ? { k, cm: st.sd, at: st.name } : sg && sg.sd > 0 ? { k, cm: sg.sd, at: `${r.sig} 최대` } : { k, cm: 0 };
}
/* 강수 누적 줄의 적설 칩 — 그 시군에 쌓인 눈(cm, 산지 뺀 최대). 비만 오는 시군은 없다 */
function snowChip(sig) {
  const s = snowOn() && SNOW.siguns?.[sig];
  return s && s.sd > 0 ? `<em class="snc" title="${escH(`${sig} 적설 ${snowTxt(s.sd)}cm(${s.stn})${s.d3 > 0 ? ` · 3시간 동안 ${snowTxt(s.d3)}cm 쌓임` : ""}${s.d24 > 0 ? ` · 24시간 ${snowTxt(s.d24)}cm` : ""}`)}">❄${snowTxt(s.sd)}</em>` : "";
}

/* ── 쌓인 눈 목록(지도 위쪽 가로 줄) · 눌러서 가운데 전체 표 · 범례 색 고르기 ──
   목록 칸 = 시군 / 지점 / 적설(cm) / 3시간 증가 — 세로 3줄이라 한 줄에 많이 들어간다. 쌓인 눈 많은 순. 스크롤 막대는 숨기고 휠 · 끌기로 민다. */
let SNOW_HL = null;
/* 목록 · 표 위의 마우스는 뒤의 지도로 새지 않게(눌러서 시군이 골라지거나 지도가 끌리는 것을 막는다) */
const snowShield = el => { for (const t of ["pointerdown", "mousedown", "click", "dblclick", "wheel", "contextmenu", "touchstart"]) el.addEventListener(t, e => e.stopPropagation(), { passive: t !== "wheel" }); };
function snowHl(stn) {
  SNOW_HL = stn;
  const g = $("wsnow");
  if (g) g.querySelectorAll(".snp.hl").forEach(e => e.classList.remove("hl"));
  if (stn && g) g.querySelector(`.snp[data-s="${CSS.escape(stn)}"]`)?.classList.add("hl");
  document.querySelectorAll("#snowlist .sl.on").forEach(e => e.classList.remove("on"));
  if (stn) document.querySelector(`#snowlist .sl[data-s="${CSS.escape(stn)}"]`)?.classList.add("on");
}
function snowList() {
  let box = $("snowlist");
  const st = snowOn() ? (SNOW.stations || []).filter(s => s.sd > 0).sort((a, b) => b.sd - a.sd || (b.d3 || 0) - (a.d3 || 0)) : [];
  if (!st.length) { if (box) box.hidden = true; return; }
  if (!box) {
    box = document.createElement("div"); box.id = "snowlist"; $("stage").appendChild(box); snowShield(box);
    box.addEventListener("wheel", ev => { const r = box.querySelector(".lr"); if (r && Math.abs(ev.deltaY) > Math.abs(ev.deltaX)) { r.scrollLeft += ev.deltaY; ev.preventDefault(); } }, { passive: false });
    let dn = null;
    box.addEventListener("pointerdown", ev => { const r = ev.target.closest(".lr"); if (r) dn = { x: ev.clientX, l: r.scrollLeft, r, m: false }; });
    addEventListener("pointermove", ev => { if (dn) { const d = ev.clientX - dn.x; if (Math.abs(d) > 4) dn.m = true; dn.r.scrollLeft = dn.l - d; } });
    addEventListener("pointerup", () => { if (dn?.m) { const k = dn; box.dataset.drag = "1"; setTimeout(() => { delete box.dataset.drag; }, 0); dn = null; } else dn = null; });
    box.addEventListener("click", ev => {
      if (ev.target.closest(".inf")) { snowInfo(); return; }                 // ⓘ — 대설 기준 설명(목록 머리를 눌러 표가 열리지 않게 먼저)
      if (ev.target.closest(".rot")) { snowRot(!SNOW_ROT); return; }         // ⟳ — 지도 적설 딱지 돌려 보기
      const b = ev.target.closest(".sl"); if (b && !box.dataset.drag) snowTable(b.dataset.s); else if (ev.target.closest(".lh")) snowTable();
    });
    box.addEventListener("mouseover", ev => { const b = ev.target.closest(".sl"); if (b) snowHl(b.dataset.s); });
    box.addEventListener("mouseleave", () => snowHl(null));
  }
  const keep = box.querySelector(".lr")?.scrollLeft || 0;
  box.hidden = false;
  box.innerHTML = `<div class="lh" title="눌러서 전체 표 보기">❄ 쌓인 눈 <b>${st.length}</b>곳<small>${SNOW.sample ? "샘플" : /^\d{12}$/.test(SNOW.tm || "") ? `${SNOW.tm.slice(8, 10)}:${SNOW.tm.slice(10)} 관측` : ""} · 눌러서 전체 표</small><button type="button" class="rot${SNOW_ROT ? " on" : ""}" aria-pressed="${SNOW_ROT}" title="지도 적설 딱지를 4초마다 지금 쌓인 → 3시간 → 24시간 → 오늘(0시부터) 차례로 바꾼다">⟳<small>${SNOW_ROT ? SNOW_CYC[SNOW_CI][1] : "돌려 보기"}</small></button><button type="button" class="inf" title="대설특보 기준 — 카드 아래 %는 무엇인가" aria-label="대설 기준 설명">i</button></div>
    <div class="lr">${st.map(s => `<button type="button" class="sl${(s.d24 || 0) >= 5 ? " big" : ""}" data-s="${escH(s.stn)}"><small>${escH(s.sigun)}</small><b>${escH(s.name)}</b><i>${snowTxt(s.sd)}<u>cm</u></i><em>${s.d3 > 0 ? "+" + snowTxt(s.d3) : "&nbsp;"}</em>${snowLvTag(s)}</button>`).join("")}</div>`;
  box.querySelector(".lr").scrollLeft = keep;
}
/* 적설 딱지 돌려 보기 — 바다 위젯처럼 몇 초마다 지금 쌓인 → 3시간 → 24시간 → 오늘(0시부터 새로 쌓인 양) 차례로 바꾼다(사용자 12-20).
   쌓인 눈 목록 머리의 ⟳ 로 켜고 끈다(이 브라우저에 기억). 딱지 글만 바꾸고 자리(겹침 비키기)는 '지금 쌓인' 글 기준 그대로 */
const SNOW_CYC = [["sd", "지금 쌓인"], ["d3", "3시간"], ["d24", "24시간"], ["day", "오늘"]];
let SNOW_ROT = false, SNOW_CI = 0, SNOW_ROT_T = null;
try { SNOW_ROT = localStorage.getItem("gn-snow-rot") === "1"; } catch {}
function snowLab(s, i) {
  if (i === 0) return `${s.mt ? "▲" : "❄"} ${snowTxt(s.sd)}cm`;
  const [k, n] = SNOW_CYC[i], v = s[k];
  return `${n} ${v > 0 ? (k === "d3" ? "+" : "") + snowTxt(v) + "cm" : "0"}`;
}
function snowRotTick() {
  SNOW_CI = (SNOW_CI + 1) % SNOW_CYC.length;
  const by = new Map((SNOW?.stations || []).map(s => [s.stn, s]));
  for (const g of $("wsnow")?.querySelectorAll(".snp:not(.z)") || []) {
    const s = by.get(g.dataset.s), t = g.querySelector("text"), r = g.querySelector("rect");
    if (!s || !t || !r) continue;
    t.textContent = snowLab(s, SNOW_CI);
    const f = parseFloat(t.style.fontSize) || 12, w = t.textContent.length * f * 0.6 + 10, cx = +r.getAttribute("x") + +r.getAttribute("width") / 2;
    r.setAttribute("x", (cx - w / 2).toFixed(1)); r.setAttribute("width", w.toFixed(1));
  }
  const m = $("snowlist")?.querySelector(".rot small");
  if (m) m.textContent = SNOW_CYC[SNOW_CI][1];
}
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
/* ⓘ — 대설 기준 · % 셈법. 목록 아래에 펼친다. 바깥 · Esc 로 닫는다 */
function snowInfo(close) {
  let w = $("sninfo");
  if (close || (w && !w.hidden)) { if (w) w.hidden = true; return; }
  if (!w) {
    w = document.createElement("div"); w.id = "sninfo"; w.hidden = true; $("stage").appendChild(w); snowShield(w);
    document.addEventListener("pointerdown", ev => { if (!w.hidden && !ev.target.closest?.("#sninfo, #snowlist .inf")) w.hidden = true; }, true);
    addEventListener("keydown", ev => { if (ev.key === "Escape" && !w.hidden) { w.hidden = true; ev.stopPropagation(); } }, true);
  }
  w.innerHTML = `<div class="it">대설특보 기준 — 카드 아래 %는 무엇인가요</div>
    <table><tr><th></th><th>24시간 새로 쌓인 눈</th></tr><tr><td><span class="th w1">주의보</span></td><td>${SN_WATCH}cm 이상</td></tr>
    <tr><td><span class="th w2">경보</span></td><td>${SN_WARN}cm 이상 <small>(산지 ${SN_WARN_MT}cm 이상)</small></td></tr></table>
    <ul><li><b>% = 지금까지 24시간 동안 새로 쌓인 눈 ÷ 기준</b> — 예: 4.0cm ÷ 주의보 ${SN_WATCH}cm = 80%</li>
    <li>주의보 기준에 닿으면 경보 기준(${SN_WARN} · 산지 ${SN_WARN_MT}cm)으로 넘어가 셉니다.</li>
    <li>▲ 산지 지점(해발 ${MT_NOTE}m 이상)은 경보를 ${SN_WARN_MT}cm 로 셉니다. 공식 산지 구역과는 다를 수 있습니다.</li>
    <li>특보는 기상청이 <b>예상</b>으로 발표합니다. 이 %는 <b>관측값</b>이라 특보와 꼭 맞지는 않습니다 — 참고용.</li>
    <li>색: 50% 미만 흐리게 · 주의보 범위 노랑 · 경보 범위 주황 · 기준을 넘으면 빨강.</li></ul>
    <div class="src">기준: 기상청 기상특보 발표 기준(대설)</div>`;
  const b = $("snowlist"), st = $("stage").getBoundingClientRect(), r = b?.getBoundingClientRect(), kk = V?.k || 1;
  w.hidden = false;
  if (r) { w.style.top = (r.bottom - st.top + 8) / kk + "px"; w.style.left = Math.max(8, (r.left + r.width / 2 - st.left) / kk - w.offsetWidth / 2) + "px"; }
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
      html: `<b>${escH(sg)}</b> <b>${+c.h}시부터 ${c.k === "snow" ? "눈" : "비/눈"}</b> 예상${escH(at(c))}` });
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
  const alOn = al && !al.hidden && al.offsetHeight > 0 && !document.body.classList.contains("al-idle");
  const idle = document.body.classList.contains("sm-idle") && !alOn;
  const parts = idle ? [$("ly-btn")] : [...document.querySelectorAll("#layers > .ly-ic, #ly-act"), ...(alOn ? [al] : [])];
  const rs = parts.filter(e => e && e.offsetHeight).map(e => e.getBoundingClientRect());
  if (!rs.length) return;
  const left = Math.min(...rs.map(r => r.left)), y = idle ? Math.min(...rs.map(r => r.top)) : Math.max(...rs.map(r => r.bottom)) + 12;
  box.style.left = Math.max(8, (left - sr.left) / k) + "px";
  box.style.top = ((y - sr.top) / k) + "px";
  box.style.bottom = "auto";
  const lg = $("legend")?.getBoundingClientRect(), bt = lg && lg.height ? lg.top - 12 : sr.bottom - 16;
  box.style.maxHeight = Math.max(90, (bt - y) / k).toFixed(0) + "px";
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
/* 가운데 전체 표 — 모든 지점(쌓인 눈 많은 순, 0cm 는 뒤에). 바깥 · Esc 로 닫는다 */
function snowTable(pick) {
  let w = $("sntbl");
  if (!SNOW) return;
  if (!w) {
    w = document.createElement("div"); w.id = "sntbl"; w.hidden = true; $("stage").appendChild(w); snowShield(w);
    w.addEventListener("click", ev => { if (ev.target === w || ev.target.closest(".x")) snowTable(false); });
    addEventListener("keydown", ev => { if (ev.key === "Escape" && !w.hidden) { snowTable(false); ev.stopPropagation(); } }, true);
  }
  if (pick === false) { w.hidden = true; return; }
  const all = [...(SNOW.stations || [])].sort((a, b) => (b.sd || 0) - (a.sd || 0) || (b.d24 || 0) - (a.d24 || 0) || a.sigun.localeCompare(b.sigun, "ko") || a.name.localeCompare(b.name, "ko"));
  const tm = /^\d{12}$/.test(SNOW.tm || "") ? `${SNOW.tm.slice(4, 6)}.${SNOW.tm.slice(6, 8)} ${SNOW.tm.slice(8, 10)}:${SNOW.tm.slice(10)} 관측` : "";
  const cell = (v, plus) => v > 0 ? (plus ? "+" : "") + snowTxt(v) : "—";
  w.innerHTML = `<div class="pn" role="dialog" aria-label="적설 전체 표"><div class="hd"><b>적설 전체 표</b><span>${SNOW.sample ? "샘플 — 실제 관측이 아님" : escH(tm)} · 단위 cm</span>
      ${SNOW.alert?.length ? `<em>대설특보 ${escH(SNOW.alert.join(" · "))}</em>` : ""}<button type="button" class="x" aria-label="닫기">✕</button></div>
    <div class="tb"><table><thead><tr><th>시군</th><th>지점</th><th>해발</th><th>지금 쌓인</th><th>3시간</th><th>24시간</th><th>오늘</th></tr></thead><tbody>
    ${all.map(s => `<tr data-s="${escH(s.stn)}" class="${s.sd > 0 ? "" : "z"}${(s.d24 || 0) >= 5 ? " ov" : ""}${pick === s.stn ? " sel" : ""}"><td>${escH(s.sigun)}</td><td>${s.mt ? "▲ " : ""}${escH(s.name)}</td><td>${s.ht != null ? Math.round(s.ht) + "m" : "—"}</td><td>${s.sd == null ? "결측" : s.sd > 0 ? snowTxt(s.sd) : "0"}</td><td>${cell(s.d3, 1)}</td><td>${cell(s.d24)}</td><td>${cell(s.day)}</td></tr>`).join("")}
    </tbody></table></div><div class="ft">▲ 산지(해발 ${MT_NOTE}m 이상) · 굵게 = 24시간 5cm 이상(대설주의보 기준) · 3시간·24시간·오늘은 새로 쌓인 양</div></div>`;
  w.hidden = false;
  w.querySelectorAll("tbody tr").forEach(tr => { tr.onmouseenter = () => snowHl(tr.dataset.s); });
  w.querySelector(".tb")?.querySelector("tr.sel")?.scrollIntoView({ block: "center" });
}
const MT_NOTE = 500;
/* 범례 항목 오른쪽 클릭 — 눈 · 비/눈 색 고르기(이 브라우저에 기억) */
// 띠를 누르면 색 고르기(오른쪽 클릭과 같다)
document.addEventListener("click", ev => { const t = ev.target.closest?.("#legend .lcol.sn"); if (t) { ev.stopPropagation(); snowColPop(ev); } }, true);
function snowColPop(ev) {
  const k = ev.target.closest("[data-sk]")?.dataset.sk, pop = $("lg-pop");
  if (!k) return;
  const PRE = k === "snow" ? ["#F2D23C", "#3DDC62", "#3DDC84", "#E6E84A", "#FF9F43", "#FFFFFF", "#22D3EE"] : ["#14C9A8", "#14C2B8", "#D56BFF", "#FF7AB6", "#FFB84D", "#FFFFFF"];
  pop.innerHTML = `<div class="g">${k === "snow" ? "눈" : "비와 눈"} 색</div><div class="snpal">${PRE.map(c => `<button type="button" class="${SNOW_C[k].toUpperCase() === c ? "on" : ""}" data-c="${c}" style="background:${c}" aria-label="${c}"></button>`).join("")}
    <input type="color" value="${SNOW_C[k]}" aria-label="직접 고르기"></div><button type="button" class="rs" data-c="${SNOW_DEF[k]}">기본값으로</button>`;
  const rc = $("stage").getBoundingClientRect(), kk = V?.k || 1;
  pop.hidden = false;
  const pw = pop.offsetWidth * kk, ph = pop.offsetHeight * kk;
  pop.style.left = Math.max(4, Math.min(ev.clientX - rc.left + 8, rc.width - pw - 8)) / kk + "px";
  pop.style.top = Math.max(4, Math.min(ev.clientY - rc.top - ph / 2, rc.height - ph - 8)) / kk + "px";
  void pop.offsetWidth; pop.classList.add("open");
  const set = c => { SNOW_C[k] = c; try { localStorage.setItem("gn-snow-col", JSON.stringify(SNOW_C)); } catch {} snowCss(); snowRedraw(); buildLegend(); };
  pop.querySelectorAll("button[data-c]").forEach(b => b.onclick = e => { e.stopPropagation(); set(b.dataset.c); lgPop(null); });
  pop.querySelector("input[type=color]").oninput = e => set(e.target.value);
}
