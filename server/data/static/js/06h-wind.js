"use strict";
/* ── 바람 — 흐름 그림 · 강풍 화면(💨) · 호우 화면의 '바람' 층(0) ─────────────────────────────
   자료는 /api/wind(server/src/wind.rs) 하나 — 기상청 AWS 매분자료의 10분 평균 풍향 · 풍속과 순간최대(지금 · 1시간 · 오늘). 1분마다 다시 받는다.
   흐름: 관측소 사이를 거리로 이어(가까울수록 크게) 2km 칸의 바람을 만들고, 그 위로 가는 선을 흘린다(#wflow, 캔버스).
     선의 방향 · 빠르기 = 평균 바람. ⚠️ 관측소가 없는 곳은 짐작이다 — 관측소에서 10km 를 넘으면 흐려지고 20km 밖은 그리지 않는다.
   강풍 화면(body.heat.gale): 땅은 풍속 색, 관측소마다 값, 오른쪽 카드는 시군마다 가장 센 곳. 폭염 · 겨울 화면과 같은 틀(06c setMode).
   호우 화면의 층: 비 색 위에 흰 선(순간 20m/s 를 넘은 곳은 주황 · 26 은 빨강)과 범례 옆 작은 표 — 강풍특보가 걸린 시군마다 가장 센 곳. */
let WDBOX = [];                                            // 강풍 화면의 값 글자 자리 — 확대했을 때 읍면동 이름이 비켜 간다(02 drawEmdNames)
let WND = null, WD_T = 0, WD_M = "g60", WD_MOVE = true, WD_HIDE = false, WD_TBL = true;      // WD_HIDE — 지도에 바람 선을 안 그린다(표만 볼 때, 사용자 27-01-01). 강풍 화면은 그대로
try {
  WD_M = localStorage.getItem("gn-wind-m") || "g60"; WD_MOVE = localStorage.getItem("gn-wind-move") !== "off"; WD_TBL = localStorage.getItem("gn-wind-tbl") !== "off"; WD_HIDE = localStorage.getItem("gn-wind-hide") === "1";
} catch {}
/* 기준(주의보) 밑은 차분한 색으로 넓게 — 남색 → 남파랑 → 파랑 → 하늘 → 청록 → 초록 → 연두(노랑은 주의보 색과 헷갈려 뺐다). 기준부터 주황 · 빨강(사용자 27-01-01: 초록 한 가지로만 보인다) */
const WD_COL = ["#46538C", "#5470D2", "#4590EA", "#33B2D8", "#2CBF96", "#5FCB5E", "#A9DE5C", "#FF9D3A", "#FF4A3D"];
const WD_GUST = [0, 5, 8, 11, 13, 15, 17, 20, 26].map((v, i) => [v, WD_COL[i]]);
const WD_AVG = [0, 2, 4, 6, 8, 10, 12, 14, 21].map((v, i) => [v, WD_COL[i]]);
/* 강풍 화면에서 고르는 값 — lo · hi = 주의보 · 경보 기준(육상. 산지는 17/25 · 24/30) */
const WD_LY = {
  g60: { t: "순간 1시간", h: "순간풍속", k: r => r.g60, R: WD_GUST, lo: 20, hi: 26 },
  gd: { t: "순간 오늘", h: "오늘 최대 순간", k: r => r.gd, R: WD_GUST, lo: 20, hi: 26 },
  ws: { t: "평균", h: "평균풍속", k: r => r.ws, R: WD_AVG, lo: 14, hi: 21 },
};
if (!WD_LY[WD_M]) WD_M = "g60";
const wdMix = c => `color-mix(in oklab, ${c} var(--wmix, 100%), var(--ink))`;      // 밝은 테마에서는 옅은 색을 진하게(css/wind.css)
const wdCol = (R, v) => R.filter(r => v >= r[0]).at(-1)?.[1] || R[0][1];
const WD_DIR = ["북", "북북동", "북동", "동북동", "동", "동남동", "남동", "남남동", "남", "남남서", "남서", "서남서", "서", "서북서", "북서", "북북서"];
const windDir = d => (d == null ? "" : WD_DIR[Math.round(d / 22.5) % 16] + "풍");
/* 불어 가는 쪽을 가리키는 화살 — 풍향은 불어 오는 쪽이다 */
const windArw = (d, c) => `<svg class="wa" viewBox="-10 -10 20 20" aria-hidden="true">${d == null ? `<circle r="2.4" style="fill:${wdMix(c)}"/>` : `<path transform="rotate(${Math.round(d) + 90})" d="M-9-1.6H1.5V-6L9.5 0 1.5 6V1.6H-9z" style="fill:${wdMix(c)}"/>`}</svg>`;
const windLayer = () => !HEAT && !CASE && OV.has("wind");
/* 호우 화면의 오른쪽 패널 — 강수(0) · 바람 순위(1) · 강수 + 바람(2, 바람이 아래 예측 그림 자리에). 강수 누적 · 지금 바람 제목을 누를 때마다 다음 것, 오른쪽 클릭은 바로 고르기.
   이 화면(브라우저)에만 기억 — 벽면 화면은 벽면대로 */
const RAIL_KO = ["강수", "바람 순위", "강수 + 바람"], RAIL_SUB = ["누적 순위 · 아래는 예측", "시군마다 가장 센 곳 · 강풍특보", "아래 예측 자리에 바람"];
let RAIL = 0;
try { RAIL = Math.max(0, ["rain", "wind", "both"].indexOf(Q.get("rail") || localStorage.getItem("gn-rail"))); } catch {}
const windPanel = () => RAIL > 0 && !HEAT && !CASE && SET.panel !== "timeline";
function setRail(n) {
  RAIL = n;
  try { localStorage.setItem("gn-rail", ["rain", "wind", "both"][n]); } catch {}
  applyAccFull();                                          // 칸을 여닫고(11), 줄 수는 새 높이로 다시 센다
  if (CARDS && !CARDS.err) renderCards();
  loadWind(); renderWtbl();
}
const nextRail = () => setRail((RAIL + 1) % 3);
const railItems = () => `<div class="g">오른쪽 패널</div>` + RAIL_KO.map((t, i) => `<button data-r="${i}" class="${RAIL === i ? "on" : ""}">${t} <small>${RAIL_SUB[i]}</small></button>`).join("");
const windOn = () => !CASE && (GALE || windLayer() || windPanel());
const one1 = v => (v == null ? "—" : v.toFixed(1));

/* 관측 줄에 자리(칸 좌표) · 읍면을 붙인다. 자리를 모르는 지점은 뺀다 */
function windPts() {
  if (!WND?.rows) return [];
  return WND.pts ||= WND.rows.map(r => { const s = SITEBY?.get(r.stn); return s && { ...r, x: s.x, y: s.y, emd: s.emd, ht: s.ht }; }).filter(Boolean);
}
/* 테스트(합성) — 북서풍, 산지 · 바닷가가 세다 */
function windSample() {
  const t = new Date(), z = n => String(n).padStart(2, "0"), tm = `${t.getFullYear()}-${z(t.getMonth() + 1)}-${z(t.getDate())} ${z(t.getHours())}:${z(t.getMinutes())}`;
  return { tm, n: SITES?.stations.length || 0, rows: (SITES?.stations || []).map((s, i) => {
    const ws = +(4 + ((i * 7) % 9) * 0.9 + (s.ht > 500 ? 5 : 0) + (s.y < 900 ? 3 : 0)).toFixed(1), g = +(ws * 1.75).toFixed(1);
    return { stn: s.stn, name: s.name, sigun: s.sigun, ws, wd: (300 + (i * 13) % 40) % 360, g, g60: +(g * 1.15).toFixed(1), g60_tm: tm, gd: +(g * 1.3).toFixed(1), gd_tm: tm.slice(0, 11) + "03:20",
      d: Array.from({ length: 24 }, (_, h) => +(ws * (0.4 + h / 38)).toFixed(1)) };
  }) };
}
async function loadWind() {
  clearTimeout(WD_T);
  if (!windOn()) { WND = null; drawWind(); return; }
  try { WND = test ? windSample() : await getJson("/api/wind"); }
  catch (e) { WND = { ...(WND || { rows: [] }), err: e.message }; }            // 못 받으면 앞에 받은 것을 시각과 함께 그대로 둔다
  if (windPanel()) {                                       // 특보 칸 — 지도의 특보 층이 켜져 있으면 그것, 꺼져 있으면 따로 받는다
    if (OV.has("alerts") && ALERTS) HT_AL = ALERTS;
    else try { HT_AL = parseAlerts(test ? testAlerts() : await getJson("/api/alerts")); } catch (e) { HT_AL = { err: e.message }; }
  }
  renderGale();
  drawHeat();
  clearTimeout(WD_T);
  WD_T = setTimeout(loadWind, 60e3);
}

/* ── 강풍 · 태풍 특보가 걸린 자리 ── 지도의 특보 층이 켜져 있으면 그것(1분마다 새것), 아니면 화면이 따로 받은 것 */
const galeAl = () => (OV.has("alerts") && ALERTS && !ALERTS.err ? ALERTS : HEAT || windPanel() ? HT_AL : null);
const isGale = n => /^(강풍|태풍)/.test(n);
let GALE_BY = null;
function galeBy() {
  const A = galeAl();
  if (GALE_BY?.A !== A) GALE_BY = { A, by: Object.fromEntries(Object.entries(A?.bySig || {}).map(([s, l]) => [s, l.filter(a => isGale(a.name))]).filter(e => e[1].length)) };
  return GALE_BY.by;
}
/* 그 지점이 든 구역의 강풍 · 태풍 특보 등급(없으면 "") */
function galeLv(p) {
  const z = SUBZ[p.sigun], l = (galeBy()[p.sigun] || []).filter(a => !z?.includes(a.sub) || SUBZ_EMD[p.sigun][a.sub].includes(p.emd));
  return l.reduce((a, g) => ((LVRANK[g.lv] || 0) > (LVRANK[a] || 0) ? g.lv : a), "");
}

/* ── 2km 칸의 바람 ── 관측소 값을 거리의 네제곱으로 나눠 섞는다(가까운 곳이 거의 정한다). a = 믿을 만한 정도(관측소에서 멀면 0) */
const WF_S = 4;
let WF = null;
function windField() {
  const P = windPts().filter(p => p.ws != null && p.wd != null), key = WND?.tm + "|" + P.length + "|" + !!test;
  if (WF?.key === key) return WF;
  const x0 = Math.floor(GNB.x0 - 60), y0 = Math.floor(GNB.y0 - 60), w = Math.ceil((GNB.x1 - GNB.x0 + 120) / WF_S) + 1, h = Math.ceil((GNB.y1 - GNB.y0 + 120) / WF_S) + 1;
  const U = new Float32Array(w * h), Y = new Float32Array(w * h), A = new Float32Array(w * h);
  const uv = P.map(p => { const t = p.wd * Math.PI / 180; return [-p.ws * Math.sin(t), -p.ws * Math.cos(t)]; });
  for (let j = 0, k = 0; j < h; j++) for (let i = 0; i < w; i++, k++) {
    const gx = x0 + i * WF_S, gy = y0 + j * WF_S;
    let su = 0, sv = 0, sw = 0, near = 1e9;
    for (let n = 0; n < P.length; n++) {
      const d = (P[n].x - gx) ** 2 + (P[n].y - gy) ** 2, q = 1 / (d + 36) ** 2;
      su += q * uv[n][0]; sv += q * uv[n][1]; sw += q; if (d < near) near = d;
    }
    near = Math.sqrt(near);
    U[k] = sw ? su / sw : 0; Y[k] = sw ? sv / sw : 0; A[k] = Math.max(0, Math.min(1, (40 - near) / 20));
  }
  return WF = { key, x0, y0, w, h, U, V: Y, A, S: {} };
}
/* 값 하나(순간 · 평균 · 오늘)의 칸 — 색면과 풍선이 쓴다 */
function windScalar(m) {
  const F = windField();
  if (F.S[m]) return F.S[m];
  const P = windPts().filter(p => WD_LY[m].k(p) != null), o = new Float32Array(F.w * F.h);
  for (let j = 0, k = 0; j < F.h; j++) for (let i = 0; i < F.w; i++, k++) {
    const gx = F.x0 + i * WF_S, gy = F.y0 + j * WF_S;
    let s = 0, sw = 0;
    for (const p of P) { const q = 1 / ((p.x - gx) ** 2 + (p.y - gy) ** 2 + 6) ** 1.6; s += q * WD_LY[m].k(p); sw += q; }
    o[k] = sw ? s / sw : 0;
  }
  return F.S[m] = o;
}
function windAt(a, gx, gy) {
  const F = WF, x = (gx - F.x0) / WF_S, y = (gy - F.y0) / WF_S, i = Math.floor(x), j = Math.floor(y);
  if (i < 0 || j < 0 || i >= F.w - 1 || j >= F.h - 1) return 0;
  const p = x - i, q = y - j, k = j * F.w + i;
  return (a[k] * (1 - p) + a[k + 1] * p) * (1 - q) + (a[k + F.w] * (1 - p) + a[k + F.w + 1] * p) * q;
}

/* ── 흐르는 선 ── 알갱이마다 지나온 자리 L 개를 이어 그린다(앞 그림을 흐려 남기는 꼴은 옅은 자국이 안 지워진다).
   1초에 서른 번. 느린 PC 는 알갱이를 줄이고, 그래도 느리면 세운다. 창이 가려지면 브라우저가 멈춘다 */
const FL = { L: 18, key: "", raf: 0 };
const flowStill = () => !WD_MOVE || FL.slow || matchMedia("(prefers-reduced-motion: reduce)").matches;
const flowShown = () => (GALE || (windLayer() && !WD_HIDE)) && windPts().length > 3 && !BV.on;
function flowStop() {
  cancelAnimationFrame(FL.raf); FL.raf = 0; FL.key = "";
  const c = $("wflow");
  if (c && c.width) { c.width = 0; c.hidden = true; }
}
function drawFlow() {
  if (ZA) return;
  if (!V?.s || !flowShown()) return flowStop();
  const F = windField(), th = document.documentElement.dataset.theme || "dark", still = flowStill();
  const key = [F.key, V.s, V.ox, V.oy, V.W, V.H, GALE, th, still, MT.sc].join();
  if (FL.key === key && (FL.raf || still)) return;
  const same = FL.view === [V.s, V.ox, V.oy, V.W, V.H, GALE, th].join() && FL.P;      // 자료만 새로 왔다 — 흐르던 선은 그대로 두고 바람만 바꾼다
  FL.key = key; FL.view = [V.s, V.ox, V.oy, V.W, V.H, GALE, th].join();
  const c = $("wflow"), r = Math.min(1, 1920 / V.W);
  c.hidden = false;
  if (!same || !c.width) { c.width = Math.round(V.W * r); c.height = Math.round(V.H * r); }
  FL.c = c.getContext("2d"); FL.r = r;
  FL.z = Math.max(1, V.u / 3.74 * r);                                        // 선 굵기 · 빠르기의 자
  FL.G = windScalar("g60");
  // 알갱이가 다닐 네모 — 바람을 아는 땅과 화면이 겹친 곳(칸 좌표)
  const vx0 = -MT.tx / MT.sc, vx1 = (V.W - MT.tx) / MT.sc, vy0 = -MT.ty / MT.sc, vy1 = (V.H - MT.ty) / MT.sc;
  FL.b = [Math.max(F.x0, V.fromX(vx0)), Math.min(F.x0 + (F.w - 1) * WF_S, V.fromX(vx1)), Math.max(F.y0, V.fromY(vy1)), Math.min(F.y0 + (F.h - 1) * WF_S, V.fromY(vy0))];
  const area = Math.max(0, FL.b[1] - FL.b[0]) * Math.max(0, FL.b[3] - FL.b[2]) * V.s * V.s * r * r;
  const n = Math.round((GALE ? Math.max(120, Math.min(1400, area / 1000)) : Math.max(100, Math.min(850, area / 1700))) * (FL.cut || 1));      // 비 색 위에서는 성기게
  if (!same || FL.P.length !== n) FL.P = Array.from({ length: n }, () => flowSeed({}, true));
  const css = getComputedStyle(document.documentElement), v = k => css.getPropertyValue(k).trim();
  FL.col = GALE ? [v("--wf"), v("--wf"), v("--wf")] : [v("--wf"), v("--wf-watch"), v("--wf-warn")]; FL.k = v("--wf-k");
  cancelAnimationFrame(FL.raf); FL.raf = 0;
  if (still) { for (let i = 0; i < FL.L * 2; i++) flowStep(1 / 30); flowPaint(true); return; }
  FL.t = 0; FL.gap = 33; FL.n = 0;
  FL.raf = requestAnimationFrame(flowTick);
}
function flowSeed(p, any) {
  const [x0, x1, y0, y1] = FL.b;
  for (let i = 0; i < 12; i++) {
    p.x = x0 + Math.random() * (x1 - x0); p.y = y0 + Math.random() * (y1 - y0);
    if (Math.random() < windAt(WF.A, p.x, p.y)) break;
  }
  p.life = 2 + Math.random() * 3.5; p.age = any ? Math.random() * p.life : 0; p.q = []; p.f = 0;
  return p;
}
function flowStep(dt) {
  // 10m/s 가 1920 화면에서 1초에 62px — 시군을 확대하면 조금 더 빨리
  const k = 6.2 * (V.u / 3.74) * Math.sqrt(V.s / V.u) / V.s * dt;
  for (const p of FL.P) {
    p.age += dt;
    if (p.age > p.life) { if (p.q.length > 2) { p.q.splice(0, 2); continue; } flowSeed(p); continue; }      // 다 살았으면 꼬리부터 사라진다
    const u = windAt(WF.U, p.x, p.y), v = windAt(WF.V, p.x, p.y);
    p.x += u * k; p.y += v * k;
    if (p.x < FL.b[0] || p.x > FL.b[1] || p.y < FL.b[2] || p.y > FL.b[3] || windAt(WF.A, p.x, p.y) < 0.06) { p.age = p.life; continue; }
    if (p.f++ % 2 === 0) { p.q.push(V.toX(p.x) * FL.r, V.toY(p.y) * FL.r); if (p.q.length > FL.L * 2) p.q.splice(0, 2); }
    const g = windAt(FL.G, p.x, p.y), s = Math.hypot(u, v);
    p.c = g >= 26 ? 2 : g >= 20 ? 1 : 0; p.w = s < 2 ? 0 : s < 5 ? 1 : 2;
  }
}
function flowPaint(heads) {
  const c = FL.c, K = 4, wd = [0.9, 1.25, 1.7];
  c.clearRect(0, 0, c.canvas.width, c.canvas.height);
  c.lineCap = "round"; c.lineJoin = "round";
  // 꼬리 → 머리로 갈수록 진하게(네 토막). 어두운 밑줄은 머리 쪽 두 토막에만 — 밝은 비 색 위에서도 보이게
  const line = (co, w, j) => {
    c.beginPath();
    for (const p of FL.P) {
      if (p.c !== co || p.w !== w) continue;
      const n = p.q.length / 2;
      if (n < 3) continue;
      const a = Math.floor(n * j / K), b = Math.min(n - 1, Math.floor(n * (j + 1) / K));
      if (b <= a) continue;
      c.moveTo(p.q[a * 2], p.q[a * 2 + 1]);
      for (let i = a + 1; i <= b; i++) c.lineTo(p.q[i * 2], p.q[i * 2 + 1]);
    }
    c.stroke();
  };
  for (let co = 0; co < 3; co++) for (let w = 0; w < 3; w++) {
    if (!FL.P.some(p => p.c === co && p.w === w)) continue;
    const lw = wd[w] * FL.z * (co ? 1.25 : 1);
    c.strokeStyle = FL.k;
    for (let j = 2; j < K; j++) { c.globalAlpha = j === 2 ? 0.35 : 0.6; c.lineWidth = lw + 1.6 * FL.z; line(co, w, j); }
    c.strokeStyle = FL.col[co];
    for (let j = 0; j < K; j++) { c.globalAlpha = [0.1, 0.28, 0.55, 0.95][j] * [0.55, 0.8, 1][w]; c.lineWidth = lw; line(co, w, j); }
  }
  c.globalAlpha = 1;
  if (heads) for (const p of FL.P) {                          // 세워 둔 그림 — 어느 쪽으로 부는지 끝에 화살촉
    const n = p.q.length;
    if (n < 8) continue;
    const x = p.q[n - 2], y = p.q[n - 1], a = Math.atan2(y - p.q[n - 6], x - p.q[n - 5]), s = (2.6 + p.w) * FL.z;
    c.globalAlpha = [0.5, 0.8, 1][p.w]; c.fillStyle = FL.col[p.c]; c.beginPath();
    c.moveTo(x + Math.cos(a) * s, y + Math.sin(a) * s); c.lineTo(x + Math.cos(a + 2.4) * s, y + Math.sin(a + 2.4) * s); c.lineTo(x + Math.cos(a - 2.4) * s, y + Math.sin(a - 2.4) * s); c.fill();
  }
  c.globalAlpha = 1;
}
function flowTick(t) {
  FL.raf = requestAnimationFrame(flowTick);
  const gap = t - FL.t;
  if (FL.t && gap < 30) return;
  FL.t = t;
  if (ZA || document.body.classList.contains("sj-on")) return;                // 날아가는 중 · 상황판단 창이 지도를 덮었다
  flowStep(Math.min(0.066, FL.n ? gap / 1000 : 1 / 30)); flowPaint();
  // 느린 PC — 45장마다 본다. 한 장에 60ms 넘게 걸리면 알갱이를 줄이고, 다 줄여도 느리면 세워 둔다
  if (gap < 1000) FL.gap += (gap - FL.gap) * 0.06;
  if (++FL.n % 45 || FL.gap < 60) return;
  if ((FL.cut || 1) > 0.35) { FL.cut = (FL.cut || 1) * 0.7; FL.P.length = Math.max(80, Math.round(FL.P.length * 0.7)); FL.gap = 33; }
  else if (FL.gap > 110) { FL.slow = true; toast("이 PC 에서는 바람 흐름이 버거워 멈춘 그림으로 바꿨다"); FL.key = ""; drawFlow(); }
}
/* v — "1" 흐름 · "0" 멈춤 · "h" 숨김. 강풍 화면의 ❚❚ 은 숨김을 건드리지 않는다(keep) */
function setWindMove(v, keep) {
  if (v !== "h") WD_MOVE = v === "1";
  if (!keep) WD_HIDE = v === "h";
  FL.slow = false; FL.cut = 1;
  try { localStorage.setItem("gn-wind-move", WD_MOVE ? "on" : "off"); localStorage.setItem("gn-wind-hide", WD_HIDE ? "1" : "0"); } catch {}
  FL.key = ""; drawFlow(); renderWtbl(); if (GALE) renderGale(); renderLayers();
}
function setWindTbl(on) {
  WD_TBL = !!on;
  try { localStorage.setItem("gn-wind-tbl", on ? "on" : "off"); } catch {}
  renderWtbl(); renderLayers();
}
const windMoving = () => WD_MOVE && (GALE || !WD_HIDE);
const windMvBtn = () => { const t = windMoving() ? "바람 흐름 멈추기" : "바람 흐르게"; return `<button type="button" class="wmv" data-wmv title="${t}" aria-label="${t}">${windMoving() ? "❚❚" : "▶"}</button>`; };

/* ── 지도에 그린다 ── 흐름 · 강풍 화면의 색면 · 값 · 특보 둘레 · 호우 화면의 표. 부르는 곳이 많다(특보 · 층 · 확대) — 같은 그림이면 지나간다 */
function drawWind() {
  if (!V?.s || !FEAT || !GNB) return;
  if (!GALE) { const g = $("wgal"); if (g) g.innerHTML = ""; if (WD_IMG) { WD_IMG = ""; if (GL_OK) glCanvas("wind"); } }
  drawFlow();
  renderWtbl();
  if (windPanel() && OV.has("alerts") && ALERTS && HT_AL !== ALERTS) renderGale();      // 특보가 새로 왔다
}
let WD_IMG = "";
/* 색면 — 500m 칸, 경남 땅만. 기준(주의보) 밑은 이어지게, 기준부터는 딱 갈리게 */
function windPaint() {
  if (!GL_OK) return;
  const L = WD_LY[WD_M], P = windPts();
  if (!P.length) { WD_IMG = ""; glCanvas("wind"); return; }
  const F = windField(), key = F.key + WD_M;
  if (WD_IMG === key) return;
  WD_IMG = key;
  const S = windScalar(WD_M), g = META.grids.hr, i0 = Math.floor(GNB.x0) - 1, i1 = Math.ceil(GNB.x1) + 1, j0 = Math.floor(GNB.y0) - 1, j1 = Math.ceil(GNB.y1) + 1, w = i1 - i0 + 1, h = j1 - j0 + 1;
  GNID ||= new Set(GEO.sigun.filter(s => s.kind === "gn").map(s => s.id));
  const R = L.R.map(([v, c]) => [v, hexRgb(c)]), im = new ImageData(w, h), cut = R.findIndex(r => r[0] === L.lo);
  for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) {
    const c = i0 + i - g.i0, r = j1 - j - g.j0;
    if (c < 0 || r < 0 || c >= g.w || r >= g.h || !GNID.has(MSIG[r * g.w + c])) continue;
    const v = windAt(S, i0 + i, j1 - j);
    let n = 0;
    while (n < R.length - 1 && v >= R[n + 1][0]) n++;
    const p = R[n][1], q = n < cut - 1 ? R[n + 1][1] : p, t = n < cut - 1 ? (v - R[n][0]) / (R[n + 1][0] - R[n][0]) : 0, k = (j * w + i) * 4;
    for (let b = 0; b < 3; b++) im.data[k + b] = p[b] + (q[b] - p[b]) * t;
    im.data[k + 3] = Math.min(205, 70 + Math.max(0, v / L.lo - 0.3) * 190);
  }
  const at = (x, y) => gll(x, y);
  glCanvas("wind", w, h, c => c.putImageData(im, 0, 0), [at(i0 - 0.5, j1 + 0.5), at(i1 + 0.5, j1 + 0.5), at(i1 + 0.5, j0 - 0.5), at(i0 - 0.5, j0 - 0.5)]);
}
/* 강풍 화면의 지도 — 시군 기온 면은 비우고 색면 · 특보 둘레(구역까지) · 관측소 값 */
function drawGale() {
  const t = $("tempg"), g = $("wgal"), L = WD_LY[WD_M], f = FSN, P = windPts();
  glData("heat", "gale", () => []);
  windPaint();
  if (g) { const A = galeAl(); g.classList.toggle("old", !!htAlOld()); g.innerHTML = A && !A.err ? zoneSvg(alertZones(galeBy(), "gale"), "wgc") : ""; }
  const fs = Math.max(11, f * 0.6), r = Math.max(2, f * 0.1), B = NAMEBOX.slice(), out = [], best = {};
  const pts = P.filter(p => L.k(p) != null && !(selOn() && viewOut() === "hide" && !isSel(p.sigun))).map(p => ({ p, v: L.k(p), x: V.toX(p.x), y: V.toY(p.y) })).sort((a, b) => b.v - a.v);
  for (const q of pts) { best[q.p.sigun] ||= q; B.push({ x0: q.x - r, x1: q.x + r, y0: q.y - r, y1: q.y + r }); }
  const col = v => (v >= L.lo ? wdCol(L.R, v) : "");
  for (const q of pts) {
    const top = best[q.p.sigun] === q, s = top ? fs * 1.12 : fs * 0.86, txt = q.v.toFixed(1), w = txt.length * s * 0.6, h = s * 0.95, c = col(q.v), dim = selOn() && !isSel(q.p.sigun) ? " dim" : "";
    out.push(`<circle class="wd${dim}" cx="${q.x.toFixed(1)}" cy="${q.y.toFixed(1)}" r="${(top ? r * 1.35 : r).toFixed(1)}"${c ? ` style="fill:${c}"` : ""}/>`);
    let at = null;
    for (const [dx, dy] of [[r + 3 + w / 2, 0], [-r - 3 - w / 2, 0], [0, -r - 2 - h / 2], [0, r + 2 + h / 2]]) {
      const b = { x0: q.x + dx - w / 2, x1: q.x + dx + w / 2, y0: q.y + dy - h / 2, y1: q.y + dy + h / 2 }, v = B.reduce((n, o) => n + boxHit(b, o), 0);
      if (!at || v < at.v) at = { v, b, x: q.x + dx, y: q.y + dy };
    }
    if (at.v > (top ? w * h * 0.3 : 1)) continue;                                // 자리가 없으면 점만 — 마우스를 올리면 값이 나온다
    B.push(at.b);
    out.push(`<text class="b wv${top ? "" : " lo"}${dim}" x="${at.x.toFixed(1)}" y="${(at.y + s * 0.36).toFixed(1)}" style="font-size:${s.toFixed(1)}px;stroke-width:${(s * 0.24).toFixed(1)}px${c ? `;fill:${c}` : ""}">${txt}</text>`);
  }
  t.innerHTML = out.join("");
  WDBOX = B.slice(NAMEBOX.length);
  if (CAM) drawEmdNames(LABELBOX);
  $("ht-lg").classList.toggle("pl", !!CAM);                                      // 확대하면 범례 밑에 지도가 깔린다 — 바탕을 깐다
}

/* ── 풍선 ── 관측소 점 위면 그 지점 실측, 아니면 이어 그린 값(짐작) */
function windTip(mx, my, gx, gy) {
  const P = windPts();
  if (!P.length || !WF) return "";
  const r = Math.max(9, V.u * 2.2);
  let hit = null, bd = r * r;
  if (GALE) for (const p of P) { const d = (V.toX(p.x) - mx) ** 2 + (V.toY(p.y) - my) ** 2; if (d < bd) { bd = d; hit = p; } }
  if (hit) {
    const t = s => (s ? ` <small>${s.slice(11)}</small>` : "");
    return `<b>${escH(hit.sigun)} ${escH(hit.name)}</b>${hit.ht >= 400 ? ` · 산지 ${Math.round(hit.ht)}m` : ""}<div>평균 <b>${one1(hit.ws)}</b> m/s ${windDir(hit.wd)}${hit.g != null ? ` · 지금 순간 <b>${one1(hit.g)}</b>` : ""}</div>`
      + `<div>1시간 최대 순간 <b>${one1(hit.g60)}</b>${t(hit.g60_tm)} · 오늘 <b>${one1(hit.gd)}</b>${t(hit.gd_tm)}</div>`;
  }
  if (windAt(WF.A, gx, gy) < 0.3) return "";
  const u = windAt(WF.U, gx, gy), v = windAt(WF.V, gx, gy), d = (Math.atan2(-u, -v) * 180 / Math.PI + 360) % 360;
  return `바람 약 <b>${Math.hypot(u, v).toFixed(1)}</b> m/s ${windDir(d)} · 순간 <b>${windAt(windScalar("g60"), gx, gy).toFixed(1)}</b> <small>관측소 사이 추정</small>`;
}

/* ── 호우 화면의 작은 표 ── 범례 오른쪽 빈자리(하동 옆)에. 강풍 · 태풍 특보가 걸린 시군마다 그 구역에서 가장 센 지점 + 특보 밖에서 가장 센 한 곳.
   특보가 없으면 센 시군부터. 시군을 골랐으면 그 시군 지점. 줄 수는 지도(경남 땅)와 겹치지 않는 만큼 */
function wtblRows() {
  const P = windPts().filter(p => p.g60 != null || p.ws != null), key = p => p.g60 ?? p.ws, by = (a, b) => key(b) - key(a);
  const top = l => { const o = {}; for (const p of [...l].sort(by)) o[p.sigun] ||= p; return Object.values(o); };
  if (selOn()) return { t: "바람", rows: P.filter(p => isSel(p.sigun)).sort(by), out: null };
  const on = P.filter(p => galeLv(p));
  if (!on.length) return { t: "바람 센 곳", rows: top(P), out: null };
  return { t: Object.values(galeBy()).flat().some(a => /^태풍/.test(a.name)) ? "강풍 · 태풍특보" : "강풍특보", rows: top(on), out: P.filter(p => !galeLv(p)).sort(by)[0] || null };
}
/* 표 밑의 풍속 범례 — 칸마다 같은 너비, 숫자는 그 색이 시작하는 값(순간풍속). 20 · 26 은 주의보 · 경보 기준 */
const windKey = (R = WD_GUST, lo = 20, hi = 26) => `<div class="wk" title="${R === WD_AVG ? "평균풍속" : "순간풍속"} m/s — ${lo} 부터 강풍주의보 기준, ${hi} 부터 경보 기준"><div>${R.map(([, c]) => `<i style="background:${c}"></i>`).join("")}</div><p>${R.slice(1).map(([v, c], i) =>
  `<span style="left:${((i + 1) / R.length * 100).toFixed(2)}%"${v >= lo ? ` class="${v >= hi ? "warn" : "watch"}"` : ""}>${v}</span>`).join("")}<em>m/s</em></p></div>`;
let WT_WAS = "";
function renderWtbl() {
  const box = $("wtbl"), was = box.hidden;
  const slim = windPanel() && tlOn;                                              // 오른쪽 패널에 순위도 범례도 있다(renderGale) — 지도에는 두지 않는다(사용자 27-01-01)
  box.hidden = !windLayer() || !WD_TBL || !V?.s || !WND || BV.on || slim;
  if (box.hidden) { if (!was) { box.innerHTML = WT_WAS = ""; marksLate(); } return; }
  const k = V.k, st = $("stage").getBoundingClientRect(), lg = $("legend").getBoundingClientRect(), { t, rows, out } = wtblRows(), at = dataAt(WND.tm, 30);
  const RH = 25, HD = 24, KEY = 26, x0 = lg.width ? lg.right - st.left : 22 * k;
  let W = 214, x = x0 + 26 * k;
  const low = swLow(x, x + W * k, V.H * 0.5), bottom = low < V.H - 8 ? V.H - low + 4 : 22 * k;      // 재생 막대가 밑에 있으면 그 위로
  // 경남 땅 · 특보 줄과 겹치지 않는 줄 수 — 적어도 세 줄
  const al = $("ly-alerts"), ar = !al.hidden && al.offsetHeight ? al.getBoundingClientRect() : null;
  const land = n => {
    const top = V.H - bottom - (HD + RH * n + KEY + (n < want || want < rows.length ? 26 : 8)) * k;      // 줄을 줄이면 '외 N곳' 줄이 붙는다
    if (ar && x < ar.right - st.left && top < ar.bottom - st.top + 8) return true;
    for (let i = 0; i <= 20; i++) for (let y = 2; y <= HD + RH * n; y += 12) if (gnLand((x + (W + 8) * k * i / 20 - MT.tx) / MT.sc, (top + y * k - MT.ty) / MT.sc)) return true;
    return false;
  };
  const want = Math.min(10, rows.length + (out ? 1 : 0));
  let n = want;
  while (n > 3 && !CAM && land(n)) n--;
  if (n < want && !CAM) {                                                        // 화면이 작아 줄이 모자라면 범례에 붙이고 좁게 — 그래서 더 보이면 그렇게
    const was = [n, W, x];
    W = 190; x = x0 + 12 * k; n = want;
    while (n > 3 && land(n)) n--;
    if (n <= was[0]) [n, W, x] = was;
  }
  if (CAM) n = Math.min(n, 6);
  box.classList.toggle("pl", !!CAM || land(n));                                  // 지도 위에 얹힐 때만 바탕
  const list = rows.slice(0, out ? n - 1 : n), more = rows.length - list.length, mx = 30;
  const row = (p, o) => {
    const v = p.g60, c = wdCol(WD_GUST, v ?? 0), hot = v >= 20 ? ` style="color:var(${v >= 26 ? "--at-warn" : "--wf-watch"})"` : "";
    return `<div class="wr${o ? " o" : ""}" data-s="${p.sigun}" data-x="${p.x}" data-y="${p.y}" title="${escH(`${p.sigun} ${p.name}${o ? " — 강풍특보가 없는 곳에서 가장 세다" : ""} · 평균 ${one1(p.ws)} ${windDir(p.wd)} · 1시간 최대 순간 ${one1(v)}${p.g60_tm ? `(${p.g60_tm.slice(11)})` : ""} · 오늘 최대 ${one1(p.gd)}`)}">`
      + `${windArw(p.wd, c)}<small>${o ? "특보 밖 " : ""}${p.sigun}</small><b>${escH(p.name)}</b><span>${one1(p.ws)}</span><em${hot}>${one1(v)}</em>`
      + `<u><i style="width:${Math.min(100, (v ?? 0) / mx * 100).toFixed(1)}%;background:${wdMix(c)};opacity:.45"></i><i style="width:${Math.min(100, (p.ws ?? 0) / mx * 100).toFixed(1)}%;background:${wdMix(c)}"></i><s style="left:${(20 / mx * 100).toFixed(1)}%"></s></u></div>`;
  };
  const html = `<div class="wh"><b>${t}</b><span class="${at.old ? "oldt" : ""}">${at.t}</span>${windMvBtn()}<button type="button" class="wmv" data-wx title="바람 층 끄기 (0)" aria-label="바람 층 끄기">✕</button><i class="inf" data-tip="ov-wind" aria-label="설명">i</i><span class="r">평균</span><span class="r g">순간</span></div>`
    + (list.length ? list.map(p => row(p)).join("") + (out ? row(out, true) : "") + (more > 0 ? `<div class="wn">외 ${more}곳</div>` : "") + windKey() : `<div class="wn">${escH(WND.err || "바람 자료가 아직 없다")}</div>`);
  box.style.left = (x / k).toFixed(1) + "px"; box.style.bottom = (bottom / k).toFixed(1) + "px"; box.style.width = W + "px";
  box.classList.toggle("oldv", at.old);
  if (html === WT_WAS) return;
  box.innerHTML = WT_WAS = html;
  rowEvents(box);
  marksLate();
}
document.addEventListener("click", ev => {
  if (ev.target.closest?.("[data-wmv]")) setWindMove(windMoving() ? "0" : "1", !!GALE);
  else if (ev.target.closest?.("[data-wx]")) setOverlay("wind", false);
});
/* 레이어 메뉴 '바람 ▸' 의 두 줄 */
const windRow = () => !OV.has("wind") ? "" : [["움직임", "wdm", WD_HIDE ? "h" : WD_MOVE ? "1" : "0", [["1", "흐름", "바람 선이 흐른다"], ["0", "멈춤", "멈춘 그림 — 끝에 화살촉"], ["h", "숨김", "지도에 바람 선을 그리지 않는다 — 표만 볼 때(강풍 화면에서는 그대로 나온다)"]]],
  ["범례 옆 표", "wdt", WD_TBL ? "1" : "0", [["1", "보기", "바람 센 곳 표를 범례 옆에"], ["0", "숨김", "표를 띄우지 않는다"]]]].map(([t, a, now, l]) =>
  `<div class="ly-it ly-snp"><span></span><b>${t}</b><span class="seg">${l.map(([v, n, tip]) => `<button type="button" data-${a}="${v}" title="${tip}" class="${v === now ? "on" : ""}" aria-pressed="${v === now}">${n}</button>`).join("")}</span></div>`).join("");

/* ── 강풍 화면의 카드 ── */
function renderGale() {
  if (!GALE && !windPanel()) return;
  if (!GALE && OV.has("alerts") && ALERTS) HT_AL = ALERTS;
  // 시군을 골랐으면 그 시군 관측소를 다(강수 누적 카드와 같은 규칙)
  const L = WD_LY[WD_M], k = V?.k || 1, sel = selOn(), P = windPts().filter(p => !sel || isSel(p.sigun)), at = dataAt(WND?.tm, 30, " 관측");
  $("gw-h").title = GALE ? "" : `눌러서 ${RAIL_KO[(RAIL + 1) % 3]} 보기로 · 오른쪽 클릭 — 강수 · 바람 · 강수 + 바람 고르기`;
  $("gw-sub").textContent = sel ? `${selName()} 관측소 · m/s` : "시군마다 가장 센 곳 · m/s";
  if (GALE) $("ht-mark").hidden = true;
  if (GALE) putAt($("ht-time"), { old: at.old, t: WND?.tm ? `${at.t} · AWS ${WND.n}곳 · 흐르는 선은 10분 평균 바람` : WND?.err ? "관측 자료 없음" : "관측 자료 받는 중" });
  putAt($("gw-bt"), at);
  // 호우 화면의 패널 — 막대 색의 범례를 머리글 오른쪽에, 관측 시각은 그 아래 줄로
  $("gw-key").innerHTML = GALE ? "" : `<b>${L.R === WD_AVG ? "평균풍속" : "순간풍속"}</b>${windKey(L.R, L.lo, L.hi)}`;
  (GALE ? $("gw-key").parentNode : $("gw-r2")).append($("gw-bt"));
  $("gw-ly").innerHTML = Object.entries(WD_LY).map(([m, l]) => `<button type="button" data-gw="${m}" aria-pressed="${m === WD_M}" class="${m === WD_M ? "on" : ""}">${l.t}</button>`).join("");
  const body = $("gw-b");
  body.classList.toggle("oldv", at.old);
  // 특보를 먼저 — 그래야 위 카드에 남는 높이로 줄 수를 잰다
  const A = HT_AL, al = (A?.land || []).filter(g => isGale(g.name)), sea = (A?.sea || []).filter(g => /풍랑|태풍|해일/.test(g.name));
  $("ga-b").innerHTML = (al.length || sea.length ? al.map(g => `<div class="ht-al ${g.lv}"><b>${escH(g.name)}</b><span>${regsHtml(g.regs || [])}</span></div>`).join("")
      + sea.map(g => `<div class="ht-al ${g.lv}"><b>${escH(g.name)}</b><span>${(g.regions || []).map(r => escH(seaShort(r))).join(" · ")}</span></div>`).join("") + htAlTail() : htAlNone("강풍 · 풍랑 · 태풍특보"))
    + `<div class="ht-crit">강풍주의보 풍속 14m/s 또는 순간 20m/s 이상(산지 17 · 25) · 경보 21 또는 26 이상(산지 24 · 30)이 예상될 때 — 기준을 넘었다고 특보가 난 것은 아니다(발표는 기상청)</div>`;
  const best = {};
  for (const p of P) { const s = sel ? p.stn : p.sigun; if (L.k(p) != null && (!best[s] || L.k(p) > L.k(best[s]))) best[s] = p; }
  const rows = Object.values(best).sort((a, b) => L.k(b) - L.k(a));
  if (!rows.length) body.innerHTML = `<div class="ht-none"><b>${WND ? "바람 자료가 아직 없다" : "바람 자료 받는 중"}</b><span>${WND?.err ? escH(WND.err) : WND ? "매분 관측이 모이면 시군별 바람이 여기 나온다." : ""}</span></div>`;
  else {
    const max = f => P.filter(p => f(p) != null).sort((a, b) => f(b) - f(a))[0], a = max(p => p.g60), b = max(p => p.ws), c = max(p => p.gd), over = P.filter(p => p.g60 >= 20 || p.ws >= 14).length;
    const kpi = [[one1(a?.g60), a ? `1시간 최대 순간 · ${a.sigun} ${escH(a.name)}` : "1시간 최대 순간", a && wdCol(WD_GUST, a.g60)], [one1(b?.ws), b ? `최대 평균 · ${b.sigun} ${escH(b.name)}` : "최대 평균", b && wdCol(WD_AVG, b.ws)],
                 [one1(c?.gd), c ? `오늘 최대 순간 · ${c.sigun} ${escH(c.name)} ${c.gd_tm.slice(11)}` : "오늘 최대 순간", c && wdCol(WD_GUST, c.gd)], [over, "주의보 기준 넘은 곳", over ? wdCol(WD_GUST, 20) : ""]]
      .map(([v, l, cl]) => `<div><b${cl ? ` style="--c:${cl}" class="kc"` : ""}>${v}</b><span>${l}</span></div>`).join("");
    const kp = GALE || RAIL !== 2 || body.clientHeight > 330 * k;                // 강수와 반씩 쓰는 낮은 화면은 네 칸 요약을 빼고 줄을 더
    const room = body.clientHeight - (kp ? 104 : 26) * k, rh = Math.max(23 * k, Math.min(38 * k, room / rows.length));
    const all = Math.floor(room / rh) >= rows.length, nr = all ? rows.length : Math.max(1, Math.floor((room - 22 * k) / rh)), mx = L.R === WD_AVG ? 24 : 32;
    const cell = (v, lo, hi) => `<span class="${v >= hi ? "warn" : v >= lo ? "watch" : ""}">${one1(v)}</span>`;
    body.innerHTML = (kp ? `<div class="ht-kpi cd-kpi gw-kpi">${kpi}</div>` : "")
      + `<div class="gwr h"><span>시군 · 가장 센 곳</span><span class="ax"><i class="l" style="left:${L.lo / mx * 100}%">주의 ${L.lo}</i><i style="left:${L.hi / mx * 100}%">${L.hi} 경보</i></span><span>평균</span><span>지금</span><span>1시간</span><span>오늘 최대</span></div>`
      + rows.slice(0, nr).map(p => {
        const v = L.k(p), lv = galeLv(p);
        return `<div class="gwr${sel ? " det" : ""}" data-s="${p.sigun}" data-x="${p.x}" data-y="${p.y}" style="height:${rh.toFixed(1)}px" title="${escH(`${p.sigun} ${p.name} — ${windDir(p.wd)}${lv ? ` · 강풍 ${LVNAME[lv]} 구역` : ""}`)}">`
          + `<div class="nm2">${windArw(p.wd, wdCol(L.R, v))}<small>${sel && SELS.length === 1 ? escH(p.emd || p.sigun) : p.sigun}</small>${escH(p.name)}${lv ? `<i class="gz ${lv}"></i>` : ""}</div>`
          + `<div class="gb"><u style="width:${Math.min(100, v / mx * 100).toFixed(1)}%;background:${wdMix(wdCol(L.R, v))}"></u><s style="left:${L.lo / mx * 100}%"></s><s class="w" style="left:${L.hi / mx * 100}%"></s></div>`
          + cell(p.ws, 14, 21) + cell(p.g, 20, 26) + cell(p.g60, 20, 26) + `<span class="${p.gd >= 26 ? "warn" : p.gd >= 20 ? "watch" : ""}">${one1(p.gd)}<em>${p.gd_tm ? p.gd_tm.slice(11) : ""}</em></span></div>`;
      }).join("") + (nr < rows.length ? `<div class="case-note">외 ${rows.length - nr}곳 — 약한 순이라 생략</div>` : "");
    rowEvents(body);
  }
  if (!GALE) return;
  $("ht-lg").innerHTML = `<b>${L.h} m/s</b>` + [...L.R].reverse().map(([v, c]) => `<div><i style="background:${c}"></i>${v}${v === L.hi ? "<em>경보</em>" : v === L.lo ? "<em>주의보</em>" : ""}</div>`).join("")
    + `<div class="gl"><svg viewBox="0 0 34 12"><path d="M2 8C9 3 15 11 22 6S30 4 32 5"/></svg>평균 바람${windMvBtn()}</div>`
    + (Object.keys(galeBy()).length ? `<div class="gl"><svg viewBox="0 0 34 12"><path class="z" d="M2 6H32"/></svg>강풍특보</div>` : "");
}
$("gw-h").onclick = () => { if (!HEAT) nextRail(); };
/* 바람 카드 오른쪽 클릭 — 강수 누적 카드의 메뉴(11 accCtx)와 같은 자리 · 같은 고르기 */
function railPop(ev) {
  const pop = $("gw-ctx");
  if (!ev) { pop.classList.remove("open"); pop.hidden = true; return; }
  pop.innerHTML = railItems();
  const cb = $("c-gw").getBoundingClientRect(), k = V?.k || 1;
  pop.hidden = false;
  pop.style.left = Math.max(4, Math.min(ev.clientX - cb.left, cb.width - pop.offsetWidth * k - 4)) / k + "px";
  pop.style.top = Math.max(4, Math.min(ev.clientY - cb.top, cb.height - pop.offsetHeight * k - 4)) / k + "px";
  void pop.offsetWidth; pop.classList.add("open");
  for (const b of pop.querySelectorAll("button")) b.onclick = e => { e.stopPropagation(); railPop(null); setRail(+b.dataset.r); };
}
$("c-gw").addEventListener("contextmenu", ev => { if (HEAT || CASE) return; ev.preventDefault(); railPop(ev); });
document.addEventListener("pointerdown", ev => { if (!$("gw-ctx").hidden && !ev.target.closest?.("#gw-ctx")) railPop(null); });
/* 카드 높이가 바뀌면 줄 수를 다시 센다(창 크기 · 강수와 반씩) */
{
  let was = 0, t = null;
  new ResizeObserver(() => {
    const h = $("gw-b").clientHeight;
    if (!h || Math.abs(h - was) < 2) return;
    was = h; clearTimeout(t); t = setTimeout(renderGale, 80);
  }).observe($("gw-b"));
}
$("gw-ly").onclick = ev => {
  const b = ev.target.closest("[data-gw]");
  if (!b) return;
  WD_M = b.dataset.gw;
  try { localStorage.setItem("gn-wind-m", WD_M); } catch {}
  drawHeat(); renderGale();
};
