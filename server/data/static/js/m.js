"use strict";
/* 모바일 화면(m.html) — 종합 화면과 같은 /api 를 쓴다. 서버 코드 없음.
   위: 격자 지도(누적 · 60분 · 15분 — 확대 · 이동 · 누르면 그 칸 값), 아래: 칸(順은 ⚙ 화면 구성에서)
   - chart: 시군 기간 누적(관제순/많은 순, 최근 1시간 · 예측 6시간 빗금). 시군을 누르면 양상 꺾은선 + 다우지점별 값, 다시 누르면 닫힘
   - now: 시군별 60분 · 15분 강수(격자 시군 최대)를 한 줄에 — 맨 왼쪽 시군, 값 막대 + 최근 양상 작은 꺾은선
   - alert: 기상특보
   지난 때: 누적 차트는 /api/rain?end= , 지도 누적은 60분 격자를 시간마다 받아 더한다(서버 누적 층은 늘 '지금까지'라서). */
const $ = id => document.getElementById(id);
const esc = s => String(s ?? "").replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const p2 = n => String(n).padStart(2, "0");
const ymdh = d => `${d.getFullYear()}${p2(d.getMonth() + 1)}${p2(d.getDate())}${p2(d.getHours())}`;
const ymdhm = d => ymdh(d) + p2(d.getMinutes());
const tmDate = s => new Date(+s.slice(0, 4), +s.slice(4, 6) - 1, +s.slice(6, 8), +s.slice(8, 10), +(s.slice(10, 12) || 0));
const hm = d => `${p2(d.getHours())}:${p2(d.getMinutes())}`;
const md = d => `${d.getMonth() + 1}.${d.getDate()}.`;
const f1 = v => v == null ? "—" : (+v).toFixed(1);
const HOUR = 3600e3;

async function getJson(u) {
  const r = await fetch(u, { cache: "no-cache" }).catch(() => { throw new Error("서버에 닿지 않습니다"); });
  if (r.status === 401 || r.redirected && /login\.html/.test(r.url)) { toLogin(); throw new Error("로그인이 필요합니다"); }
  if (!r.ok) throw new Error((await r.json().catch(() => ({}))).detail || `HTTP ${r.status}`);
  return r.json();
}
const toLogin = () => location.replace("/login.html?next=" + encodeURIComponent("/m.html"));
function toast(t, ms = 2600) { const e = $("toast"); e.textContent = t; e.style.display = "block"; clearTimeout(toast.t); toast.t = setTimeout(() => { e.style.display = "none"; }, ms); }

/* ── 설정(이 휴대폰에만) ── */
const PARTS = { chart: "시군 기간 누적 · 오늘/내일 올 비(옆으로 밀기)", now: "시군별 60분 · 15분 강수량", alert: "기상특보" };
const DEF = { order: ["chart", "now", "alert"], on: { chart: true, now: true, alert: true }, mh: 32, sort: "관제순", fc: true, h1: true, mode: "h60", H: 12, al: true, pal: "mono", nb: "grid", cv: "emd", alv: "split", alpre: false };
let S = (() => { try { const s = JSON.parse(localStorage.getItem("gn-m") || "{}"); return { ...DEF, ...s, on: { ...DEF.on, ...(s.on || {}) } }; } catch { return { ...DEF }; } })();
// 예전 설정(60분 · 15분 칸이 따로) — 처음 나온 자리를 합친 칸으로, 둘 중 하나라도 켜져 있었으면 켠다
if ((S.order || []).some(k => k === "h60" || k === "m15") && !S.order.includes("now")) {
  S.order = S.order.map(k => k === "h60" || k === "m15" ? "now" : k);
  S.on.now = S.on.h60 !== false || S.on.m15 !== false;
}
S.order = [...new Set([...(S.order || []).filter(k => PARTS[k]), ...DEF.order])];
if (!["acc", "h60", "m15", "al"].includes(S.mode)) S.mode = "acc";          // 옛 층 이름이면 누적으로(특보 층은 2026-12-17 다시 — 넷째 줄)
const save = () => { try { localStorage.setItem("gn-m", JSON.stringify(S)); } catch {} };
try { localStorage.removeItem("gn-desktop"); document.cookie = "gn_desktop=; path=/; max-age=0; SameSite=Lax"; } catch {}          // 모바일 주소로 왔다 = 모바일로 보겠다

/* 기간 — 실황: 지난 H시간(정시 + 지금 칸). 지난 때: from ~ to(정시) */
const P = { past: false, H: S.H, from: null, to: null };
// '오늘 0시부터'는 지금 시각까지의 시간 수
const span = () => P.past ? Math.max(1, Math.round((P.to - P.from) / HOUR)) : P.H === "today" ? Math.max(1, new Date().getHours() + 1) : P.H;

/* ── 지도 틀 ── */
let META, TOPO, GEO, MSIG, HB, PATHS = null, LABELS = [];
const SIGID = new Map();          // 칸 시군 번호 → 이름
const ORDER = () => GEO.sigun.filter(s => s.kind === "gn").map(s => s.name);

/* 색 — 7 단계(0.1㎜ 밑은 칠하지 않는다) */
// 색 — 단색(PC 청색 램프와 같다, 기본) ↔ 여러 색. **지도 범례를 누르면** 바뀐다(이 휴대폰에만 S.pal).
// 여러 색에는 노랑 · 빨강 · 보라가 있어 특보 색(주의보 노랑 · 경보 빨강 · 중대 보라)과 겹친다 — 그래서 기본은 단색(PC 와 같은 까닭)
const PALS = { mono: ["#172230", "#1A3148", "#1C496E", "#216799", "#2C8DC9", "#5EC3EE", "#CBEDFB"],
  multi: ["#9AD0FF", "#3F8CFF", "#1FBF6A", "#F1C40F", "#F39C12", "#E74C3C", "#B03AD6"] };
let COLS = PALS[S.pal] || PALS.mono;
const STEPS = { h60: [0.1, 1, 5, 10, 20, 30, 50], m15: [0.1, 0.5, 2, 5, 8, 12, 18] };
const LADDER = [[0.1, 1, 2, 4, 7, 10, 15], [0.1, 2, 5, 10, 15, 20, 30], [0.1, 5, 10, 20, 30, 45, 60], [0.1, 10, 20, 40, 60, 90, 120],
  [0.1, 20, 50, 80, 120, 180, 250], [1, 30, 80, 150, 250, 350, 500], [1, 50, 150, 300, 450, 600, 800]];
const colIx = (v, st) => { let k = -1; for (let i = 0; i < st.length; i++) if (v >= st[i]) k = i; return k; };
const colOf = (v, st) => { const k = colIx(v, st); return k < 0 ? null : COLS[k]; };
// 막대 위 글자 — 단색의 밝은 칸(6 · 7단계)에는 짙은 글자
const inkOn = (v, st) => S.pal === "mono" && colIx(v, st) >= 5 ? "#0b1a28" : "";
/* 특보 — PC 지도와 같은 뜻: **선 · 테두리 색 = 등급**(주의보 노랑 점선 · 경보 빨강 · 중대경보 보라 · 발효 전 회색 점선), **그림 = 종류**(js/04b-wxart.js, 색 · 움직임은 css/wx.css).
   ⚠️ 예전에는 색이 종류(태풍 · 호우 노랑, 강풍 초록 …)라 태풍 때 지도가 노란 띠로 덮여 이름을 못 읽었고, PC 와 뜻도 달랐다 */
const LVC = { watch: "#FFD22E", warn: "#FF3B30", severe: "#C05CFF", pre: "#8FA0C4" }, LVR = { severe: 3, warn: 2, watch: 1, pre: 0 }, LVN = { watch: "주의보", warn: "경보", severe: "중대경보", pre: "발효 전" };
// 시군 → [{ t 종류, lv, part 일부 구역만 }](센 것 먼저). 바다 특보 · 지난 때는 뺀다
const alertSig = () => alPaint(alModel(), "*");

/* ── 자료 ── */
// ?sig=창원 — 그 시군을 펼친 채로 연다(링크로 보내기)
const D = { day: {}, ti: 0, mapk: null, selc: null, eacc: null, enow: null, swp: 0, rain: null, rainErr: "", fc: null, grid: null, gridErr: "", now: {}, trend: {}, alerts: null, snow: null, open: new URLSearchParams(location.search).get("sig"), stn: null, tm: null };

async function loadRain() {
  const H = span(), q = P.past ? `hours=${H}&end=${ymdh(P.to)}` : `hours=${H}`;
  try {
    let j = await getJson(`/api/rain?${q}&src=bangjae`), fell = false;
    if (!(j.rows || []).length) { j = await getJson(`/api/rain?${q}&src=kma`); fell = true; }
    j.fell = fell; D.rain = j; D.rainErr = "";
  } catch (e) { D.rain = null; D.rainErr = e.message; }
  if (!P.past) { try { D.fc = await getJson("/api/forecast?hours=6"); } catch { D.fc = null; } } else D.fc = null;
}

/* 격자 한 장 — Uint16(0.1㎜), 행은 남→북 */
async function fetchGrid(key, params) {
  const r = await fetch(`/api/grid/${key}?${new URLSearchParams(params)}`, { cache: "no-cache" });
  if (r.status === 401) { toLogin(); throw new Error("로그인이 필요합니다"); }
  if (!r.ok) throw new Error((await r.json().catch(() => ({}))).detail || `HTTP ${r.status}`);
  const buf = await r.arrayBuffer(), [h, w] = (r.headers.get("X-Grid-Shape") || "0,0").split(",").map(Number);
  const g = { u: new Uint16Array(buf), h, w, grid: r.headers.get("X-Grid"), tm: r.headers.get("X-Grid-Tm") };
  if (g.u.length !== h * w) throw new Error("격자 크기가 맞지 않습니다");
  return g;
}
async function loadGrid() {
  const H = span();
  D.gridErr = "";
  if (S.mode === "al") { D.grid = null; OFF = null; return; }          // 특보만 — 비 격자는 받지 않는다
  // 순위 칸을 좌우로 밀었으면 그 때의 층 — 오늘 더 올 비 · 내일 올 비(5km → 500m 칸) · 초단기 +1~6시간(vsrtN)
  if (D.mapk) { try { const g = await fetchGrid(D.mapk, {}); D.grid = g.grid === "dfs" ? dfsToHr(g) : g; } catch (e) { D.grid = null; D.gridErr = e.message; } OFF = null; return; }
  try {
    if (S.mode === "acc" && !P.past) {
      D.grid = await fetchGrid("acc", { hours: H, since: "hours" });
    } else if (S.mode === "acc") {
      // 지난 때 누적 — 60분 격자를 정시마다 받아 더한다(사흘 안, 48시간까지)
      if (H > 48) throw new Error("지난 때 누적 지도는 48시간까지입니다 — 차트는 그대로 봅니다");
      const tms = Array.from({ length: H }, (_, i) => ymdh(new Date(+P.to - i * HOUR)) + "00");
      const gs = [];
      for (let i = 0; i < tms.length; i += 6) gs.push(...await Promise.allSettled(tms.slice(i, i + 6).map(t => fetchGrid("obs60", { tm: t }))));
      const ok = gs.filter(x => x.status === "fulfilled").map(x => x.value);
      if (!ok.length) throw new Error("그 기간 60분 격자가 없습니다(격자는 사흘만 둡니다)");
      const { h, w } = ok[0], u = new Uint16Array(h * w);
      for (let i = 0; i < u.length; i++) {
        let s = 0, any = false;
        for (const g of ok) { const v = g.u[i]; if (v !== 65535) { s += v; any = true; } }
        u[i] = any ? Math.min(65534, s) : 65535;
      }
      D.grid = { u, h, w, grid: ok[0].grid, tm: tms[0], miss: H - ok.length };
    } else {
      const key = S.mode === "m15" ? "obs15" : "obs60";
      D.grid = await fetchGrid(key, P.past ? { tm: ymdh(P.to) + "00" } : {});
    }
  } catch (e) { D.grid = null; D.gridErr = e.message; }
  OFF = null;
}
/* 시군별 60분 · 15분 — 지금(또는 지난 때 끝) + 양상(60분: 6시간, 15분: 2시간) */
async function loadNow(kind) {
  const layer = kind === "h60" ? "obs60" : "obs15";
  try {
    const j = await getJson(`/api/grid/sigun?layer=${layer}${P.past ? `&tm=${ymdh(P.to)}00` : ""}`);
    D.now[kind] = j;
    D.trend[kind] = null;
    loadTrend(kind, j.tm);
  } catch (e) { D.now[kind] = { err: e.message }; }
}
async function loadTrend(kind, tm) {
  if (!tm || !/^\d{12}$/.test(tm)) return;
  const step = kind === "h60" ? 60 : 15, n = 7, t0 = tmDate(tm);
  const tms = Array.from({ length: n - 1 }, (_, i) => ymdhm(new Date(+t0 - (n - 1 - i) * step * 60e3)));
  const layer = kind === "h60" ? "obs60" : "obs15";
  const got = await Promise.allSettled(tms.map(t => getJson(`/api/grid/sigun?layer=${layer}&tm=${t}`)));
  const by = {};
  got.forEach((g, i) => { for (const r of (g.status === "fulfilled" ? g.value.rows : []) || []) (by[r.sigun] ||= Array(n).fill(null))[i] = r.max; });
  for (const r of D.now[kind]?.rows || []) (by[r.sigun] ||= Array(n).fill(null))[n - 1] = r.max;
  D.trend[kind] = by;
  paintPart("now");
}
/* 특보 시각은 기상청이 발표한 때가 아니라 서버가 확인한 때(1분마다). 30분 넘게 못 물었으면 몇 시간 전 것인지 붙이고, 없다고 단정하지 않는다 */
const mdhm = s => `${+s.slice(5, 7)}.${+s.slice(8, 10)}. ${esc(s.slice(11, 16))}`;
const ago = (s, lim = 30) => { const m = s ? (Date.now() - tmDate(s.replace(/\D/g, ""))) / 6e4 : 0; return m <= lim ? "" : ` · ${m < 90 ? `${Math.round(m)}분` : m < 2880 ? `${Math.round(m / 60)}시간` : `${Math.round(m / 1440)}일`} 전`; };
const alNone = t => { const b = D.alerts?.base; return !b ? "특보 자료가 없습니다 — 아직 못 받았습니다" : ago(b) ? `${mdhm(b)}까지는 특보가 없었습니다 — 그 뒤는 못 받았습니다` : t; };
const alState = () => { const a = D.alerts; return P.past || !a ? "특보 없음" : a.err ? "특보 모름" : !a.base || ago(a.base) ? "특보 확인 못 함" : "특보 없음"; };
async function loadAlerts() { try { const j = await getJson("/api/alerts"); D.alerts = { ...(j.data || {}), base: j.base_time || "" }; } catch (e) { D.alerts = { err: e.message }; } }
// 지금 눈 — PC 지도와 같은 /api/snow 의 시군별 강수형태(동네예보 실황). 눈이 비/눈보다 앞선다(js/06f-snow.js snowFall 과 같은 규칙). 예보 칸 · 지난 때 지도에는 없다
async function loadSnow() { try { D.snow = await getJson("/api/snow"); } catch { D.snow = null; } }
const snowOf = s => { const v = !P.past && !D.mapk && D.snow?.pty?.[s]; return !v ? "" : v.snow?.length ? "지금눈" : v.mix?.length ? "지금눈비" : ""; };
// 오늘 더 올 비 · 내일 올 비 — PC 대시보드 위 카드와 같은 /api/grid/emdday(단기 5km, 읍면동마다 그날 합 + 매시 값)
async function loadDay(k) { try { D.day[k] = await getJson(`/api/grid/emdday?layer=${k}`); } catch (e) { D.day[k] = { err: e.message }; } }

async function loadAll() {
  $("tm").textContent = "불러오는 중…";
  const jobs = [loadRain(), loadGrid()];
  jobs.push(loadNow("h60"), loadNow("m15"));
  if (!P.past) jobs.push(loadAlerts(), loadSnow());
  if (!P.past) jobs.push(loadDay("shrt_today"), loadDay("shrt_tomorrow"));
  await Promise.all(jobs);
  D.tm = new Date();
  paint();
}

/* ── 그리기: 머리 · 칩 ── */
function paintHead() {
  const r = D.rain;
  // 지도 위에 떠 있으므로 짧게 — 칩 둘(때 · 기간) + 아래 한 줄(시각 · 받은 때 · 자료)
  const src = !r ? "자료 —" : r.fell ? "기상청 AWS" : r.src === "bangjae" ? "경남+기상청 AWS" : "기상청 AWS";
  const when = P.past ? `${md(P.from)} ${p2(P.from.getHours())}시 ~ ${md(P.to)} ${p2(P.to.getHours())}시`
    : `${r?.minute_tm || r?.base_hour || hm(D.tm || new Date())} 실황${D.tm ? ` · ${hm(D.tm)} 받음` : ""}`;
  $("tm").textContent = `${when} · ${src}${r ? ` ${r.count}곳` : ""}`;
  // 테두리 없는 작은 글자 — 기간만(실황 · 특보 칩은 뺐다. 특보 테두리 켬/끔은 ⚙)
  $("chips").innerHTML = P.past ? `<button class="chip past" data-c="period">🕘 ${span()}시간</button><button class="chip" data-c="live">실황 ↺</button>`
    : `<button class="chip" data-c="period">${P.H === "today" ? "오늘 0시부터" : `지난 ${P.H}시간`} ▾</button>`;
}

/* ── 지도 ── */
let V = null, OFF = null;               // 보기(칸 → 화면) · 칠한 그림
function mapHtml() {
  // 한 화면 고정 — 층 탭은 없다(아래 순위 칸을 위아래로 민다). 왼쪽 위 = 지금 보는 것(제목 · 때 · 층 이름 — 눌러도 바뀐다),
  // 왼쪽 아래 = 지금 자리 표시(m-pos), 오른쪽 아래 = 읍면동 ⇄ · 작은 세로 범례(거제 옆 바다), 왼쪽 위 = ‹ 전체
  return `<div class="map" id="map" style="height:${mapH()}px"><canvas id="cv"></canvas><div class="wxl" id="m-wx"></div>
    <button class="fit" data-z="fit" id="m-fit" hidden>‹ 전체</button>
    <div class="bl"><div class="pos" id="m-pos"></div></div>
    <div class="br"><div class="bb"><button class="alt cv" data-cv="1" id="m-cv" hidden></button></div><div class="lg v" id="m-lg"></div><div class="lg v" id="m-alg" hidden></div></div>
    <div class="alv" id="alv" hidden></div>
    <div class="tip" id="m-tip" hidden></div><div class="msg" id="m-msg" hidden></div></div>`;
}
function stepsNow() {
  if (S.mode !== "acc" && !(D.mapk || "").startsWith("shrt")) return STEPS[S.mode] || STEPS.h60;   // 초단기 예측(vsrt)은 60분 눈금
  let hi = 0;
  const g = D.grid;
  if (g) for (let i = 0; i < g.u.length; i++) { const v = g.u[i]; if (v !== 65535 && MSIG[i] && v > hi) hi = v; }
  hi /= 10;
  return LADDER.find(l => hi <= l[6] * 1.25) || LADDER[6];
}
function offscreen() {
  const g = D.grid;
  if (!g || g.grid !== "hr" || g.w !== HB.w || g.h !== HB.h) return null;
  if (OFF) return OFF;
  const st = stepsNow(), rgb = COLS.map(c => [parseInt(c.slice(1, 3), 16), parseInt(c.slice(3, 5), 16), parseInt(c.slice(5, 7), 16)]);
  const th = st.map(x => x * 10 - 1e-6);
  const c = document.createElement("canvas"); c.width = g.w; c.height = g.h;
  const cx = c.getContext("2d"), id = cx.createImageData(g.w, g.h), px = id.data;
  for (let r = 0; r < g.h; r++) for (let col = 0; col < g.w; col++) {
    const i = r * g.w + col, v = g.u[i];
    if (v === 65535 || v < th[0]) continue;
    let k = 0; while (k + 1 < th.length && v >= th[k + 1]) k++;
    const o = ((g.h - 1 - r) * g.w + col) * 4;
    px[o] = rgb[k][0]; px[o + 1] = rgb[k][1]; px[o + 2] = rgb[k][2]; px[o + 3] = MSIG[i] ? 235 : 90;   // 바다는 옅게
  }
  cx.putImageData(id, 0, 0);
  OFF = { c, st };
  return OFF;
}
function buildGeo() {
  // 시군 경계 — topojson 좌표 = 500m 격자 칸 번호(열, 행 남→북). 그림 칸 = (열 - i0 + .5, h - .5 - (행 - j0))
  const fs = topojson.feature(TOPO, TOPO.objects.sigun).features;
  const X = x => x - HB.i0 + 0.5, Y = y => HB.h - 0.5 - (y - HB.j0);
  PATHS = new Path2D();
  for (const f of fs) {
    const polys = f.geometry.type === "Polygon" ? [f.geometry.coordinates] : f.geometry.coordinates;
    const p = f.properties || {}, gn = p.kind === "gn";
    // 경남 시군 — 누르면 그 시군으로 확대(테두리 · 둘레 상자)
    const one = gn ? { path: new Path2D(), x0: 1e9, x1: -1e9, y0: 1e9, y1: -1e9 } : null;
    for (const poly of polys) for (const ring of poly) ring.forEach(([x, y], i) => {
      const px = X(x), py = Y(y);
      if (i) PATHS.lineTo(px, py); else PATHS.moveTo(px, py);
      if (!one) return;
      if (i) one.path.lineTo(px, py); else one.path.moveTo(px, py);
      one.x0 = Math.min(one.x0, px); one.x1 = Math.max(one.x1, px); one.y0 = Math.min(one.y0, py); one.y1 = Math.max(one.y1, py);
    });
    // 특보 지도용 — 섬 뺀 땅(고리 넓이 30㎢ 넘는 것과 그 시군에서 가장 큰 것만. 남해 창선도는 남고 통영 한산도 · 욕지도는 빠진다)
    if (one) {
      const ar = r => { let a = 0; for (let i = 0; i < r.length; i++) { const [p1, q1] = r[i], [p2, q2] = r[(i + 1) % r.length]; a += p1 * q2 - p2 * q1; } return Math.abs(a / 2); };
      const as = polys.map(pl => ar(pl[0])), big = Math.max(...as);
      one.land = new Path2D(); one.lx0 = 1e9; one.lx1 = -1e9; one.ly0 = 1e9; one.ly1 = -1e9;
      polys.forEach((pl, k) => { if (as[k] < 120 && as[k] < big) return;          // 칸 하나 = 0.25㎢ → 120칸 = 30㎢
        for (const ring of pl) ring.forEach(([x, y], i) => { const px = X(x), py = Y(y);
          if (i) one.land.lineTo(px, py); else one.land.moveTo(px, py);
          one.lx0 = Math.min(one.lx0, px); one.lx1 = Math.max(one.lx1, px); one.ly0 = Math.min(one.ly0, py); one.ly1 = Math.max(one.ly1, py); }); });
      SIGB.set(p.sigun, one);
    }
    if (gn && p.lx != null) LABELS.push({ n: p.sigun, x: X(p.lx), y: Y(p.ly) });
  }
}
/* 읍면동 — 시군을 누르면 그 시군 읍면동 경계와 읍면동마다 이름 · 값. 값은 **지금 지도 격자**(누적 · 60분 · 15분, 지난 때도)에서
   그 읍면동 칸의 가장 큰 값 — 칸마다 읍면동 번호(mask_emd.u16, PC 와 같은 것)로 휴대폰이 바로 센다(서버 따로 안 부름).
   「읍면동 ⇄ 500m」 단추(S.cv)로 칸마다 값(500m)으로도. 경계 · 칸 지도는 처음 시군을 누를 때 한 번 받는다 */
let MEMD = null, EMDF = null, EMDN = null, EMDP = null, EMV = null;
function ensureEmd() {
  if (!EMDP) EMDP = Promise.all([
    fetch("/api/grid/geo/mask_emd.u16.gz").then(r => r.ok ? r.arrayBuffer() : Promise.reject(new Error(`HTTP ${r.status}`))),
    getJson("/api/grid/geo/emd.topo.json"),
  ]).then(([b, t]) => {
    MEMD = new Uint16Array(b); EMDF = new Map(); EMDN = new Map();
    const X = x => x - HB.i0 + 0.5, Y = y => HB.h - 0.5 - (y - HB.j0);       // 시군 경계와 같은 좌표(격자 칸 번호)
    for (const f of topojson.feature(t, t.objects.emd).features) {
      const p = f.properties || {}, path = new Path2D();
      const polys = f.geometry.type === "Polygon" ? [f.geometry.coordinates] : f.geometry.coordinates;
      for (const poly of polys) for (const ring of poly) ring.forEach(([x, y], i) => i ? path.lineTo(X(x), Y(y)) : path.moveTo(X(x), Y(y)));
      if (!EMDF.has(p.sigun)) EMDF.set(p.sigun, []);
      EMDF.get(p.sigun).push({ id: p.id, name: p.name, x: X(p.lx), y: Y(p.ly), path });
      EMDN.set(p.id, p.name);
    }
  }).catch(() => { EMDP = null; });
  return EMDP;
}
const emdOf = s => (s && EMDF?.get(s)) || null;
// 그 시군 읍면동마다 가장 큰 값(㎜) — 격자 · 시군이 같으면 다시 세지 않는다
function emdVals(sig) {
  const g = D.grid; if (!g || !MEMD || g.u.length !== MEMD.length) return null;
  if (EMV && EMV.g === g && EMV.sig === sig) return EMV.m;
  const ids = new Set((emdOf(sig) || []).map(e => e.id)), m = new Map();
  for (let i = 0; i < g.u.length; i++) {
    const id = MEMD[i]; if (!ids.has(id)) continue;
    const v = g.u[i]; if (v !== 65535 && v > (m.get(id) ?? -1)) m.set(id, v);
  }
  for (const [k, v] of m) m.set(k, v / 10);
  EMV = { g, sig, m };
  return m;
}
function emdAt(px, py) {
  if (!MEMD || !V || !HB) return "";
  const c = Math.floor((px - V.ox) / V.s), ry = Math.floor((py - V.oy) / V.s);
  if (c < 0 || ry < 0 || c >= HB.w || ry >= HB.h) return "";
  return EMDN.get(MEMD[(HB.h - 1 - ry) * HB.w + c]) || "";
}
// 위에 떠 있는 머리줄 높이(지도를 그만큼 길게, 그 밑으로 맞춘다)
// 처음 잰 값(띠로 바뀐 뒤 다시 재면 지도 높이가 흔들린다)
const TOPH = () => TOPH.v ||= document.querySelector("#app .top")?.offsetHeight || 64;
const SIGB = new Map();                 // 시군 이름 → { path, x0..y1 }(그림 칸 좌표)
// 칸 상자 [x0, x1] × [y0, y1] 을 화면 안(위 top · 아래 bot 띠 빼고)에 꽉 차게 — 보기 값만 돌려준다
function boxView(x0, x1, y0, y1, W, H, top, bot, side) {
  const s = Math.min((W - 2 * side) / (x1 - x0), (H - top - bot) / (y1 - y0));
  return { s, ox: side + (W - 2 * side - (x1 - x0) * s) / 2 - x0 * s, oy: top + (H - top - bot - (y1 - y0) * s) / 2 - y0 * s };
}
// 경남 땅(18 시군)을 둘러싼 칸 상자 — 지도 높이도 이것으로(빈 바다 없이 꽉)
function landBox() {
  if (SIGB.size) {
    let x0 = 1e9, x1 = -1e9, y0 = 1e9, y1 = -1e9;
    for (const b of SIGB.values()) { x0 = Math.min(x0, b.x0); x1 = Math.max(x1, b.x1); y0 = Math.min(y0, b.y0); y1 = Math.max(y1, b.y1); }
    // 아래 잔섬(남해 · 통영 · 거제 남쪽 바다)은 잘라도 된다 — 땅 높이의 7%
    if (x1 > x0 && y1 > y0) return { x0, x1, y0, y1: y1 - (y1 - y0) * 0.07 };
  }
  return { x0: 20, x1: HB.w - 10, y0: 20, y1: HB.h - 30 };
}
const MAPTOP = 4;                        // 제목 · 기간 · ⚙ · ☰ 는 오른쪽 위(밀양 · 양산 위 빈 자리)에 떠 있어 지도는 맨 위부터
// 지도 높이 = 폭에 맞춘 땅 높이 + 맨 위 줄. 순위 칸(18줄)이 적어도 15px 씩은 남게
function mapH() {
  const W = Math.min(innerWidth, document.documentElement.clientWidth || innerWidth) - 16 - 2, b = HB ? landBox() : { x0: 0, x1: 390, y0: 0, y1: 330 };
  const h = Math.round(MAPTOP + (b.y1 - b.y0) * W / (b.x1 - b.x0) + 4);
  return Math.max(200, Math.min(h, innerHeight - 18 * 15 - 30));
}
function fitView() {
  const m = $("map"); if (!m) return;
  const W = m.clientWidth, H = m.clientHeight, b = landBox();
  const v = boxView(b.x0, b.x1, b.y0, b.y1, W, H, MAPTOP, 2, 0);
  V = { ...v, s0: v.s, W, H, sel: null };
}
// 시군을 누르면 그 시군이 화면에 차게 — 0.3초 동안 옮겨 간다
function zoomSig(n) {
  const b = SIGB.get(n); if (!b || !V) return;
  const to = boxView(b.x0, b.x1, b.y0, b.y1, V.W, V.H, MAPTOP + 14, 30, 18);
  to.s = Math.max(V.s0, Math.min(V.s0 * 40, to.s));
  const from = { s: V.s, ox: V.ox, oy: V.oy }, t0 = performance.now();
  V.sel = n; const v = V;
  ensureEmd().then(() => { drawMap(); renderDeck(); });                // 읍면동 경계 · 칸 지도 — 처음 한 번
  cancelAnimationFrame(zoomSig.raf);
  const step = () => {
    const k = Math.min(1, Math.max(0, (performance.now() - t0) / 300)), e = 1 - (1 - k) ** 3;
    if (V !== v) return;                    // 그새 보기를 새로 맞췄다(창 크기 · 전체)
    for (const p of ["s", "ox", "oy"]) v[p] = from[p] + (to[p] - from[p]) * e;
    drawMap();
    if (k < 1) zoomSig.raf = requestAnimationFrame(step);
  };
  zoomSig.raf = requestAnimationFrame(step);
}
/* 특보 둘레 — 등급이 같은 이웃 시군을 합쳐 바깥 선만 긋는다. 전체 지도에서는 톱니를 편 길(soft), 확대하면 진짜 경계(raw). 섬은 30㎢(120칸) 넘는 것만 */
const ZONES = new Map();                // 시군 묶음 → { raw, soft }(Path2D, 칸 좌표)
function zoneOf(sigs) {
  const key = [...sigs].sort().join();
  if (ZONES.has(key)) return ZONES.get(key);
  const ar = r => Math.abs(r.reduce((s, p, i) => { const q = r[(i + 1) % r.length]; return s + p[0] * q[1] - q[0] * p[1]; }, 0)) / 2;
  const all = topojson.merge(TOPO, TOPO.objects.sigun.geometries.filter(g => g.properties.kind === "gn" && sigs.has(g.properties.sigun))).coordinates;
  const big = all.filter(p => ar(p[0]) >= 120), z = { raw: new Path2D(), soft: new Path2D() };
  const draw = (path, q) => { q.forEach(([x, y], i) => i ? path.lineTo(x, y) : path.moveTo(x, y)); path.closePath(); };
  for (const ring of (big.length ? big : all).flat()) {
    const r = ring.map(([x, y]) => [x - HB.i0 + 0.5, HB.h - 0.5 - (y - HB.j0)]);
    draw(z.raw, r);
    let q = [], at = 0;                                 // 두 칸(1km)마다 다시 찍고 다섯 점 평균을 세 번
    for (let i = 0; i < r.length - 1; i++) {
      const [ax, ay] = r[i], [bx, by] = r[i + 1], L = Math.hypot(bx - ax, by - ay);
      if (!L) continue;
      for (; at <= L; at += 2) q.push([ax + (bx - ax) * at / L, ay + (by - ay) * at / L]);
      at -= L;
    }
    const n = q.length;
    for (let k = 0; n > 8 && k < 3; k++) q = q.map((_, i) => {
      let x = 0, y = 0;
      for (let j = -2; j <= 2; j++) { const c = q[(i + j + n) % n]; x += c[0]; y += c[1]; }
      return [x / 5, y / 5];
    });
    draw(z.soft, q);
  }
  ZONES.set(key, z);
  return z;
}
// AL(시군 → 특보들)의 가장 센 등급끼리 합쳐 긋는다 — 선은 그 땅 안쪽에만, 어두운 띠를 깔아 어떤 비 색에서도 보이게. s 는 칸 → 화면 배율
function strokeZones(x, s, AL, soft, k = 1) {
  for (const lv of ["pre", "watch", "warn", "severe"]) {
    const set = new Set([...AL].filter(([n, l]) => l[0].lv === lv && SIGB.has(n)).map(([n]) => n));
    if (!set.size) continue;
    const z = zoneOf(set), p = soft ? z.soft : z.raw;
    const st = (c, w, a, dash = []) => { x.globalAlpha = a; x.strokeStyle = c; x.lineWidth = w * 2 * k / s; x.setLineDash(dash.map(d => d * k / s)); x.stroke(p); };
    x.save(); x.clip(p, "evenodd"); x.lineJoin = "round";
    if (lv !== "pre") { st(LVC[lv], 8, .13); st(LVC[lv], 5, .18); }
    st("#070C14", 3.3, .85);
    st(LVC[lv], lv === "watch" || lv === "pre" ? 1.9 : 2.5, 1, lv === "watch" ? [7, 4] : lv === "pre" ? [3, 3] : []);
    x.restore();
  }
}
/* 이름 옆 그림 — 테두리가 있으면 특보, 없으면 지금 내리는 눈(PC 지도 05 drawMarks 와 같은 뜻). 캔버스 위 얇은 층(host)에 놓는다.
   names [{ n, x, y, hw 이름 반 폭, al, snow }] · B 피할 상자 · s 그림 크기 · list { at: "l" | "r", rows: [[윗줄, 특보]] } 이름까지 적는 묶음(전역 특보 · 고른 시군의 특보).
   자리는 오른쪽 · 왼쪽 · 아래 · 위 가운데 덜 겹치는 곳. 그림이 그대로면 자리만 옮긴다 — 끌고 벌리는 동안 다시 만들면 움직임이 끊긴다 */
function placeWx(host, W, H, names, B, s, list) {
  const hit = (a, b) => Math.max(0, Math.min(a.x1, b.x1) - Math.max(a.x0, b.x0)) * Math.max(0, Math.min(a.y1, b.y1) - Math.max(a.y0, b.y0));
  const spot = (n, w, pref) => {
    const c = { r: [n.x + n.hw + 1, n.y - s / 2], l: [n.x - n.hw - 1 - w, n.y - s / 2], b: [n.x - w / 2, n.y + 6.5], t: [n.x - w / 2, n.y - 6.5 - s] };
    let best = null;
    [...pref].forEach((k, i) => {
      const [x, y] = c[k], b = { x0: x, x1: x + w, y0: y, y1: y + s };
      const v = B.reduce((m, q) => m + hit(b, q), i * 6) + (x < 1 || y < 1 || x + w > W - 1 || y + s > H - 1 ? 300 : 0);
      if (!best || v < best.v) best = { v, b };
    });
    B.push(best.b);
    return best.b;
  };
  const out = [], late = n => (Math.max(0, Math.min(1, n.x / W)) * 0.55).toFixed(2);
  for (const n of names) if (n.al.length) out.push([n, spot(n, s * n.al.length, "rlbt"), n.al.map(a => WX.badge(a.t, a.lv)).join("")]);
  for (const n of names) if (n.snow) out.push([n, spot(n, s, "ltbr"), WX.badge(n.snow)]);
  const key = JSON.stringify([s, list, out.map(([n]) => [n.n, n.al, n.snow])]);
  if (host.wxWas !== key) {
    host.wxWas = key; host.style.setProperty("--s", `${s}px`);
    host.innerHTML = out.map(([n, , h]) => `<span style="--d:${late(n)}s">${h}</span>`).join("")
      + (list?.rows.length ? `<div class="wxw ${list.at}">${list.rows.map(([t, a]) => `<div style="--c:${LVC[a.lv]}">${WX.badge(a.t, a.lv)}<b>${t ? `<small>${esc(t)}</small>` : ""}<em>${esc(a.t + LVN[a.lv])}</em></b></div>`).join("")}</div>` : "");
  }
  out.forEach(([, b], i) => { host.children[i].style.transform = `translate(${b.x0.toFixed(1)}px,${b.y0.toFixed(1)}px)`; });
}
// 열여덟 시군 모두(군 전체로) 든 특보 — 시군마다 그리지 않고 하나로 적는다
const wholeOf = AL => (AL.get(LABELS[0]?.n) || []).filter(a => a.lv !== "pre" && [...SIGB.keys()].every(s => (AL.get(s) || []).some(b => b.t === a.t && b.lv === a.lv && !b.part)));
// host 위에 떠 있는 것(머리줄 · 범례 · 자리 표시)의 상자 — 그림이 비켜 앉게
function floatBoxes(host) {
  const o = host.getBoundingClientRect();
  return [...document.querySelectorAll("#m-ttl>*, #chips, .top .ic, #m-fit, #m-cv, #m-lg, #m-alg, #m-pos, .alv .aph, .alv .key")].map(e => e.getBoundingClientRect()).filter(r => r.width)
    .map(r => ({ x0: r.left - o.left - 2, x1: r.right - o.left + 2, y0: r.top - o.top - 1, y1: r.bottom - o.top + 1 })).filter(b => b.x1 > 0 && b.y1 > 0 && b.x0 < o.width && b.y0 < o.height);
}
function drawMap() {
  const cv = $("cv"), m = $("map");
  if (!cv || !HB) return;
  m.classList.toggle("alm", S.mode === "al");
  if (S.mode === "al") return drawAlv();
  $("alv").hidden = true;
  if (m.style.height !== `${mapH()}px`) m.style.height = `${mapH()}px`;   // 특보 칸에서 돌아오면 지도 높이 되돌림
  const dpr = devicePixelRatio || 1, W = m.clientWidth, H = m.clientHeight;
  if (!V || V.W !== W || V.H !== H) fitView();
  cv.width = W * dpr; cv.height = H * dpr;
  const x = cv.getContext("2d");
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  x.fillStyle = "#0a121b"; x.fillRect(0, 0, W, H);
  x.setTransform(dpr * V.s, 0, 0, dpr * V.s, dpr * V.ox, dpr * V.oy);
  const o = offscreen();
  if (o) { x.imageSmoothingEnabled = false; x.drawImage(o.c, 0, 0); }
  const AL = S.al ? alertSig() : new Map();
  if (PATHS) { x.strokeStyle = "rgba(220,235,250,.55)"; x.lineWidth = 1.1 / V.s; x.stroke(PATHS); }
  strokeZones(x, V.s, AL, V.s < V.s0 * 1.8);
  const sb = V.sel && SIGB.get(V.sel);              // 누른 시군 — 굵게
  if (sb) { x.strokeStyle = "#000c"; x.lineWidth = 5 / V.s; x.stroke(sb.path); x.strokeStyle = "#fff"; x.lineWidth = 2.2 / V.s; x.stroke(sb.path); }
  // 고른 시군 읍면동 경계(가늘게)
  const ef = emdOf(V.sel);
  if (ef) { x.strokeStyle = "rgba(220,235,250,.4)"; x.lineWidth = 0.8 / V.s; for (const e of ef) x.stroke(e.path); }
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  // 칸 값 — 칸이 22px 넘게 크면
  const g = D.grid;
  if (g && o && V.s >= (ef ? 18 : 22) && !(ef && S.cv !== "grid")) {   // 시군을 골랐으면 읍면동 값이 대신(500m 칸 ⇄ 이면 칸 값)
    x.font = `${Math.min(13, Math.max(8, V.s * 0.42))}px sans-serif`; x.textAlign = "center"; x.textBaseline = "middle";
    const c0 = Math.max(0, Math.floor(-V.ox / V.s)), c1 = Math.min(g.w - 1, Math.ceil((W - V.ox) / V.s));
    const r0 = Math.max(0, Math.floor(-V.oy / V.s)), r1 = Math.min(g.h - 1, Math.ceil((H - V.oy) / V.s));
    for (let ry = r0; ry <= r1; ry++) for (let c = c0; c <= c1; c++) {
      const v = g.u[(g.h - 1 - ry) * g.w + c];
      if (v === 65535 || v < 1) continue;
      x.fillStyle = "#fff"; x.strokeStyle = "#000a"; x.lineWidth = 2.5;
      const t = (v / 10).toFixed(1), px = V.ox + (c + 0.5) * V.s, py = V.oy + (ry + 0.5) * V.s;
      x.strokeText(t, px, py); x.fillText(t, px, py);
    }
  }
  // 시군 이름. hud = 고른 시군의 특보 묶음 자리(왼쪽 위) — 그 밑에는 글자를 안 쓴다
  const names = [], nl = (AL.get(V.sel) || []).length, hud = nl ? { x: 56, y: 50 + nl * 13, w: 100, h: nl * 26 } : null;
  x.font = "600 11px sans-serif"; x.textAlign = "center"; x.textBaseline = "middle";
  for (const l of LABELS) {
    const px = V.ox + l.x * V.s, py = V.oy + l.y * V.s;
    if (px < -20 || py < -10 || px > W + 20 || py > H + 10) continue;
    if (ef && S.cv !== "grid" && l.n === V.sel) continue;           // 고른 시군은 읍면동 이름이 대신
    if (hud && Math.abs(hud.x - px) * 2 < hud.w + 22 && Math.abs(hud.y - py) * 2 < hud.h + 12) continue;
    x.lineWidth = 3; x.strokeStyle = "#0a121bcc"; x.strokeText(l.n, px, py); x.fillStyle = "#e3ecf6"; x.fillText(l.n, px, py);
    names.push({ n: l.n, x: px, y: py, hw: l.n.length * 5.5, al: AL.get(l.n) || [], snow: snowOf(l.n) });
  }
  // 고른 시군 읍면동 — 이름 · 값(큰 값부터, 겹치면 뺀다). 왼쪽 위 특보 묶음 밑도 비운다
  if (ef && S.cv !== "grid") {
    const ev = emdVals(V.sel), box = hud ? [hud] : [];
    const items = ef.map(e => ({ e, v: ev?.get(e.id) })).sort((a, b) => (b.v ?? -1) - (a.v ?? -1));
    x.textAlign = "center"; x.textBaseline = "middle"; x.lineWidth = 3; x.strokeStyle = "#0a121bcc";
    for (const { e, v } of items) {
      const px = V.ox + e.x * V.s, py = V.oy + e.y * V.s;
      if (px < 8 || py < 8 || px > W - 8 || py > H - 8) continue;
      const vt = v == null ? "" : f1(v), w = 11 * Math.max(e.name.length, vt.length * 0.6) + 6, h = vt ? 28 : 14;
      if (box.some(b => Math.abs(b.x - px) * 2 < b.w + w && Math.abs(b.y - py) * 2 < b.h + h)) continue;
      box.push({ x: px, y: py, w, h });
      x.font = "500 10px sans-serif"; x.strokeText(e.name, px, vt ? py - 7 : py); x.fillStyle = "#cfe3f5"; x.fillText(e.name, px, vt ? py - 7 : py);
      if (vt) { x.font = "700 12px sans-serif"; x.strokeText(vt, px, py + 7); x.fillStyle = "#fff"; x.fillText(vt, px, py + 7); }
    }
  }
  // 제목 · 범례 · 알림
  const M = { acc: P.past ? `${span()}시간 누적(60분 격자 합)` : `${P.H === "today" ? "오늘 0시부터" : `${span()}시간`} 누적`, h60: "60분 강수량", m15: "15분 강수량", al: "특보" };
  const gt = g?.tm && /^\d{12}$/.test(g.tm) ? ` · ${hm(tmDate(g.tm))}` : "";
  // 제목은 범례 앞에 짧게(층 이름은 아래 탭에 있다) — 오른쪽 아래 묶음을 두 줄로
  const ttl = D.mapk ? mapkName(D.mapk) : `${S.mode === "acc" ? M.acc : M[S.mode].replace(" 강수량", "")}${gt}${g?.miss ? ` · 빈 시각 ${g.miss}` : ""}`;
  const st = o?.st || stepsNow();
  const fb = $("m-fit"); if (fb) fb.hidden = V.s <= V.s0 * 1.02 && !V.sel;
  selChanged();                                     // 시군을 고르거나 풀면 아래 칸도 그 시군 읍면동 ⇄ 시군
  const cb = $("m-cv"); if (cb) { cb.hidden = !ef; cb.textContent = S.cv === "grid" ? "500m 칸 ⇄" : "읍면동 ⇄"; }
  const msg = $("m-msg");
  // 작은 세로 범례(큰 값이 위) — 제목은 오른쪽 위 머리줄(m-ttl), 누르면 단색 ⇄ 여러 색
  void ttl;
  $("m-lg").innerHTML = st.map((v, i) => `<span><i style="background:${COLS[i]}"></i>${v}</span>`).reverse().join("") + `<span class="u">㎜ <em title="누르면 단색 ⇄ 여러 색">⇄</em></span>`;
  // 특보 · 눈 범례는 따로 — 지도에 있는 그림만. 비 범례 위
  const one = V.sel ? [] : wholeOf(AL), alg = $("m-alg"), key = wxKey(AL, one, new Set(LABELS.map(l => snowOf(l.n))));
  alg.hidden = !key; if (alg.wxWas !== key) alg.innerHTML = alg.wxWas = key;
  // 이름 옆 그림 — 떠 있는 것들을 다 채운 뒤에(비켜 앉는다). 고른 시군은 왼쪽 위에 특보 이름까지
  const host = $("m-wx"), sel = V.sel ? AL.get(V.sel) || [] : [];
  for (const n of names) n.al = n.n === V.sel ? [] : n.al.filter(a => !one.some(b => b.t === a.t));
  const fb2 = floatBoxes(host), far = V.s > V.s0 * 1.02;             // 확대했을 때 떠 있는 것에 이름이 가린 이웃 시군은 그림도 뺀다
  const seen = !far ? names : names.filter(n => !fb2.some(b => n.x + n.hw > b.x0 && n.x - n.hw < b.x1 && n.y + 6 > b.y0 && n.y - 6 < b.y1));
  placeWx(host, W, H, seen, fb2.concat(names.map(n => ({ x0: n.x - n.hw, x1: n.x + n.hw, y0: n.y - 6, y1: n.y + 6 }))), 17,
    { at: V.sel ? "l" : "r", rows: V.sel ? sel.map(a => ["", a]) : one.map(a => ["경남 전역", a]) });
  msg.hidden = !!o;
  if (!o) msg.textContent = D.gridErr ? `지도를 못 받았습니다 — ${D.gridErr}` : g ? "이 격자 모양은 아직 그리지 않습니다" : "불러오는 중…";
}
// 범례 — 지도에 있는 특보 종류 · 등급 · 눈만 한 줄씩(one 은 이름을 크게 적어 뺀다)
function wxKey(AL, one, sn = new Set()) {
  const all = [...AL.values()].flat(), tys = [...new Set(all.map(a => a.t))].filter(t => !one.some(a => a.t === t)).sort((a, b) => alOrd(a) - alOrd(b));
  const lvs = [...new Set(all.map(a => a.lv))].sort((a, b) => LVR[a] - LVR[b]);
  return tys.map(t => `<span>${WX.badge(t)}${esc(t)}</span>`).join("") + lvs.map(lv => `<span class="u">${WX.ring(lv)}${LVN[lv]}</span>`).join("")
    + (sn.has("지금눈") || sn.has("지금눈비") ? [["지금눈", "지금 눈"], ["지금눈비", "비/눈"]].filter(([k]) => sn.has(k)).map(([k, t]) => `<span>${WX.badge(k)}${t}</span>`).join("") : "");
}
function cellAt(px, py) {
  const g = D.grid; if (!g || !V) return null;
  const c = Math.floor((px - V.ox) / V.s), ry = Math.floor((py - V.oy) / V.s);
  if (c < 0 || ry < 0 || c >= g.w || ry >= g.h) return null;
  const i = (g.h - 1 - ry) * g.w + c;
  return { v: g.u[i], sig: SIGID.get(MSIG[i]) };
}
function sigAt(px, py) {
  if (!HB || !V || !MSIG) return null;
  const c = Math.floor((px - V.ox) / V.s), ry = Math.floor((py - V.oy) / V.s);
  if (c < 0 || ry < 0 || c >= HB.w || ry >= HB.h) return null;
  return SIGID.get(MSIG[(HB.h - 1 - ry) * HB.w + c]) || null;
}
function zoomAt(f, px, py) {
  const s = Math.max(V.s0, Math.min(V.s0 * 40, V.s * f)), k = s / V.s;
  if (s <= V.s0 * 1.001 && f < 1) { cancelAnimationFrame(zoomSig.raf); fitView(); return drawMap(); }   // 전체로 돌아오면 고정 자리로
  V.ox = px - (px - V.ox) * k; V.oy = py - (py - V.oy) * k; V.s = s;
  drawMap();
}
function bindMap() {
  const m = $("map"); if (!m) return;
  const pts = new Map(); let moved = 0, pinch = null, last = null;
  m.onclick = e => {
    const z = e.target.dataset.z, mm = e.target.dataset.mm;
    // 특보를 아직 안 받았으면(특보 칸을 꺼 두었으면) 그때 받는다
    const needAl = () => { if (!D.alerts && !P.past) loadAlerts().then(drawMap); };
    if (mm) return setView(mm, 0);                        // 층 탭 — 순위 칸을 위아래로 민 것과 같다
    const ps = e.target.closest("[data-pos]")?.dataset.pos;   // 3×3 지금 자리 — 누르면 그 자리로
    if (ps) { const [pl, pi] = ps.split(","), o = LAYERS.indexOf(S.mode), n = LAYERS.indexOf(pl);
      return setView(pl, +pi, n > o ? "up" : n < o ? "down" : +pi > D.ti ? "left" : "right"); }
    // 범례 — 단색 ⇄ 여러 색(지도 · 시군별 60분 · 15분 막대 같이)
    if (e.target.closest("#m-lg") && S.mode !== "al") {
      S.pal = S.pal === "mono" ? "multi" : "mono"; COLS = PALS[S.pal]; save(); OFF = null;
      drawMap(); return renderDeck();
    }
    if (e.target.dataset.al) {
      S.al = !S.al; save(); e.target.classList.toggle("on", S.al); e.target.setAttribute("aria-pressed", S.al);
      if (S.al) needAl();
      return drawMap();
    }
    // 읍면동 ⇄ 500m 칸 값
    if (e.target.dataset.cv) { S.cv = S.cv === "grid" ? "emd" : "grid"; save(); return drawMap(); }
    if (z === "fit") { cancelAnimationFrame(zoomSig.raf); fitView(); drawMap(); $("m-tip").hidden = true; }
  };
  m.addEventListener("wheel", e => { e.preventDefault(); if (S.mode === "al") return; const r = m.getBoundingClientRect(); zoomAt(e.deltaY < 0 ? 1.25 : 0.8, e.clientX - r.left, e.clientY - r.top); }, { passive: false });
  let alP = null;                                          // 특보 층 — 지도는 끌지 않고 밀기만(좌우 = 하나씩 보기의 다음 특보, 아래로 = 15분 층)
  m.addEventListener("pointerdown", e => {
    if (e.target.closest("button, #m-lg")) return;
    if (S.mode === "al") { alP = [e.clientX, e.clientY, e.target.closest("[data-ap]")?.dataset.ap]; return; }
    m.setPointerCapture(e.pointerId); pts.set(e.pointerId, [e.clientX, e.clientY]); moved = 0;
    if (pts.size === 2) { const [a, b] = [...pts.values()]; pinch = { d: Math.hypot(a[0] - b[0], a[1] - b[1]) }; }
    last = [e.clientX, e.clientY];
  });
  m.addEventListener("pointermove", e => {
    if (!pts.has(e.pointerId)) return;
    const r = m.getBoundingClientRect();
    pts.set(e.pointerId, [e.clientX, e.clientY]);
    if (pts.size === 2 && pinch) {
      const [a, b] = [...pts.values()], d = Math.hypot(a[0] - b[0], a[1] - b[1]);
      zoomAt(d / pinch.d, (a[0] + b[0]) / 2 - r.left, (a[1] + b[1]) / 2 - r.top); pinch.d = d; moved = 99; return;
    }
    if (pts.size === 1 && last) {
      const dx = e.clientX - last[0], dy = e.clientY - last[1];
      moved += Math.abs(dx) + Math.abs(dy); last = [e.clientX, e.clientY];
      if (moved > 6 && V.s > V.s0 * 1.02) {              // 전체 지도는 고정 — 확대했을 때만 끌어 옮긴다
        V.ox += dx; V.oy += dy; drawMap(); $("m-tip").hidden = true; }
    }
  });
  const up = e => {
    if (!pts.has(e.pointerId)) return;
    pts.delete(e.pointerId);
    if (pts.size < 2) pinch = null;
    if (!pts.size && moved <= 6 && e.type === "pointerup") {
      const r = m.getBoundingClientRect(), px = e.clientX - r.left, py = e.clientY - r.top, c = cellAt(px, py), tip = $("m-tip");
      // 다른 시군을 누르면 먼저 그 시군으로 확대(값은 한 번 더 누르면). 격자가 없어도 시군 칸(MSIG)으로 안다
      const sg = sigAt(px, py);
      if (sg && sg !== V.sel && SIGB.has(sg)) { tip.hidden = true; zoomSig(sg); return; }
      // 그 시군 특보도 같이(켜 두었거나 특보만 볼 때)
      const al = (S.al || S.mode === "al") && sg ? alertSig().get(sg) : null;
      const alT = al ? al.map(it => `<span class="tl" style="color:${LVC[it.lv]}">${WX.badge(it.t, it.lv)}${esc(it.t + LVN[it.lv])}${it.part ? "(일부)" : ""}</span>`).join("") : "";
      const val = c && c.v !== 65535 && S.mode !== "al" ? `${(c.v / 10).toFixed(1)}㎜` : "";
      if (!val && !alT) { tip.hidden = true; return; }
      const en = emdAt(px, py);
      tip.innerHTML = `${sg || c?.sig ? `<b>${esc(sg || c.sig)}</b> ${en ? `${esc(en)} ` : ""}` : ""}${val}${val && alT ? "<br>" : ""}${alT}`;
      tip.style.left = px + "px"; tip.style.top = py + "px"; tip.hidden = false;
    }
  };
  m.addEventListener("pointerup", up); m.addEventListener("pointercancel", up);
  m.addEventListener("pointercancel", () => { alP = null; });
  m.addEventListener("pointerup", e => {
    if (S.mode !== "al" || !alP) return;
    const [x0, y0, ap] = alP, dx = e.clientX - x0, dy = e.clientY - y0; alP = null;
    if (Math.max(Math.abs(dx), Math.abs(dy)) < 35) {     // 나눠 본 칸을 누르면 그 특보 하나씩 보기로
      if (ap != null && S.alv === "split" && alPanels().length > 1) { S.alv = "one"; D.alI = +ap; save(); drawMap(); renderDeck(); }
      return;
    }
    if (Math.abs(dy) > Math.abs(dx)) return layerStep(dy < 0 ? 1 : -1);   // 위아래 — 다른 층(끝에서 돈다)
    if (S.alv === "one") alStep(dx < 0 ? 1 : -1);
  });
}

/* ── 칸: 시군 기간 누적 차트 ── */
const live = r => r.bad < r.d.length;
/* 그 지점에 빠진 시각 수 — 빈 칸으로 센다. 정시 자료는 몇 분 늦게 오므로 정시 뒤 30분까지 빈 마지막 칸은 '아직'이고, 매분 칸이 이어 주면 그 정시도 빠진 것이 아니다.
   st(그 시군 지점들) — 다른 지점에 그 시각 비가 있었거나 아무 지점도 값이 없을 때만 센다. 맑은 날의 빈 칸은 적지 않는다(PC 03-cards.js obsGap · gapWet 과 같다) */
function missOf(r, st) {
  const H = D.rain?.hours || r.d.length, on = r.d.length > H && r.d.at(-1) != null;
  const wet = i => { const v = st.map(x => x.d[i]).filter(x => x != null); return !v.length || v.some(x => +x > 0); };
  return r.d.slice(0, H - 1).filter((v, i) => v == null && wet(i)).length + (r.d[H - 1] == null && !on && (P.past || new Date().getMinutes() >= 30 || r.d[H - 2] == null) && wet(H - 1) ? 1 : 0);
}
const missTag = x => x.dead ? `<small class="ms">결측</small>` : x.miss ? `<small class="ms">${x.miss}시간 빠짐</small>` : "";   // 막대 오른쪽 끝에 작게
function sigRows() {
  const r = D.rain; if (!r) return [];
  const by = {};
  for (const s of r.rows) (by[s.sigun] ||= []).push(s);
  const FC = Object.fromEntries((D.fc?.sigun || []).map(s => [s.sigun, s]));
  const fcSum = d => (d || []).slice(0, 6).reduce((a, v) => a + (+v || 0), 0);
  let rows = ORDER().filter(s => by[s]).map((s, i) => {
    const ms = r => missOf(r, by[s]), st = by[s].slice().sort((a, b) => (live(b) - live(a)) || (b.sum - a.sum) || ms(a) - ms(b))[0];   // 합이 같으면 덜 빠진 곳
    const lastv = st.d.length ? +st.d[st.d.length - 1] || 0 : 0;
    const h1 = Math.min(st.sum || 0, !P.past && st.m60 != null ? +st.m60 : lastv);
    return { n: s, i, st, sum: +st.sum || 0, h1, dead: !live(st), miss: live(st) ? ms(st) : 0, fc: P.past ? 0 : fcSum(FC[s]?.d), fcd: (FC[s]?.d || []).slice(0, 6) };
  });
  if (S.sort === "많은 순") rows = rows.sort((a, b) => b.sum - a.sum || a.i - b.i);
  return rows;
}
/* 5km(단기 dfs) 격자 → 500m 칸 — grids.json dfs_to_hr(500m 칸 = a·5km 열 + b·5km 행 + c)를 거꾸로 풀어 칸마다 그 5km 칸 값 */
function dfsToHr(g) {
  const T = GEO.dfs_to_hr, db = GEO.dfs.bbox, u = new Uint16Array(HB.w * HB.h).fill(65535);
  const [a, b, c] = T.col, [d, e, f] = T.row, det = a * e - b * d;
  for (let r = 0; r < HB.h; r++) for (let col = 0; col < HB.w; col++) {
    const X = HB.i0 + col - c, Y = HB.j0 + r - f;
    const dx = Math.round((e * X - b * Y) / det) - db.i0, dy = Math.round((-d * X + a * Y) / det) - db.j0;
    if (dx >= 0 && dy >= 0 && dx < g.w && dy < g.h) u[r * HB.w + col] = g.u[dy * g.w + dx];
  }
  return { u, h: HB.h, w: HB.w, grid: "hr", tm: g.tm };
}
// 아래 카드를 밀면 지도도 — 누적 장이면 원래 층(S.mode), 오늘 · 내일 장이면 그날 예보 합
function swpMap(i) {
  const k = SWP()[i], mk = k && k !== "chart" ? k : null;
  if (mk === D.mapk) return;
  D.mapk = mk; D.grid = null; OFF = null; EMV = null;
  drawMap(); loadGrid().then(drawMap);
}
/* 시군을 고르면(지도에서 누름) 아래 칸도 그 시군 읍면동 — 누적은 /api/grid/acctable(PC 와 같다), 60분 · 15분은 /api/grid/emd,
   오늘 · 내일은 이미 받은 emdday 의 그 시군 줄. ‹ 전체 로 돌아가면 시군 줄로 */
function selChanged() {
  const s = V?.sel || null;
  if (s === D.selc) return;
  D.selc = s; renderDeck();                         // 순위 칸이 그 시군 읍면동 ⇄ 시군
}
function paintDays() { for (const k of Object.keys(DAYS)) { const e = $("p-" + k); if (e) e.outerHTML = dayHtml(k); } }
async function loadEmdAcc(s) {
  try { D.eacc = { sig: s, j: await getJson(`/api/grid/acctable?hours=${Math.min(48, span())}&sigun=${encodeURIComponent(s)}`) }; }
  catch (e) { D.eacc = { sig: s, err: e.message }; }
}
async function loadEmdNow(s) {
  const q = l => getJson(`/api/grid/emd?sigun=${encodeURIComponent(s)}&layer=${l}`);
  try { const [a, b] = await Promise.all([q("obs60"), q("obs15")]); D.enow = { sig: s, h60: a.rows || [], m15: b.rows || [] }; }
  catch (e) { D.enow = { sig: s, err: e.message }; }
}
// 그 시군 읍면동 누적(칸 최대) + 예측 6시간(읍면동 예측이 있으면 — PC 예보 막대 꼴)
function emdAccHtml(s) {
  const H = `<div class="card" id="p-chart"><h3>${esc(s)} 읍면동 누적`, e = D.eacc;
  if (!e || e.sig !== s) return `${H}</h3><p class="hint">불러오는 중…</p></div>`;
  if (e.err) return `${H}</h3><p class="err">${esc(e.err)}</p></div>`;
  const FE = Object.fromEntries((D.fc?.emd_sigun || D.fc?.emd || []).filter(x => x.sigun === s).map(x => [x.emd, x]));
  const fcOn = S.fc, rows = (e.j.rows || []).map((r, ri) => ({ n: r.name, sum: +r.sum || 0, fc: fcOn ? (FE[r.name]?.d || []).slice(0, 6).reduce((a, v) => a + (+v || 0), 0) : 0, ri }))
    .sort((a, b) => b.sum - a.sum);
  const mx = Math.max(1, ...rows.map(r => r.sum + r.fc));
  return `${H} <small>지난 ${span()}시간 · 500m 격자 읍면동 칸 최대${fcOn ? " + 예측 6시간" : ""} · 「‹ 전체」면 시군</small></h3>
  ${rows.map((x, i) => `<div class="hb e"><span>${esc(x.n)}</span><div class="bar"><i style="width:${x.sum / mx * 100}%;background:var(--acc)"></i>${x.fc > 0 ? `<i class="fb" style="width:${x.fc / mx * 100}%;--sw:${(i % 6) * 420}ms"></i>` : ""}</div>
    <span class="v">${f1(x.sum)}${x.fc >= 0.1 ? ` <small>+${f1(x.fc)}</small>` : ""}</span></div>`).join("") || '<p class="hint">읍면동 자료가 없습니다</p>'}
  ${e.j.test ? '<p class="hint">합성 자료(시험)</p>' : ""}</div>`;
}
// 그 시군 읍면동 60분 · 15분(500m 격자 칸 최대)
function nowEmd(s) {
  const H = `<div class="card" id="p-now"><h3>${esc(s)} 읍면동 60분 · 15분`, e = D.enow;
  if (!e || e.sig !== s) return `${H}</h3><p class="hint">불러오는 중…</p></div>`;
  if (e.err) return `${H}</h3><p class="err">${esc(e.err)}</p></div>`;
  const by = new Map();
  for (const [k, l] of [["h60", e.h60], ["m15", e.m15]]) for (const r of l) { const o = by.get(r.name) || { lab: r.name }; o[k] = r.max == null ? null : +r.max; by.set(r.name, o); }
  const rows = [...by.values()].sort((x, y) => (y.h60 ?? -1) - (x.h60 ?? -1) || (y.m15 ?? -1) - (x.m15 ?? -1));
  const mx = { h60: Math.max(5, ...rows.map(r => r.h60 || 0)), m15: Math.max(2, ...rows.map(r => r.m15 || 0)) };
  const cell = (r, k) => r[k] == null ? `<div class="nc ns"><span class="hint">—</span></div>` : `<div class="nc ns">${nowBar(r[k], k, mx)}<small></small></div>`;
  return `${H} <small>500m 격자 읍면동 칸 최대 · 60분 많은 순 · 「‹ 전체」면 시군</small></h3>
  <div class="nr nh wide"><span></span><span>60분</span><span>15분</span></div>
  ${rows.map(r => `<div class="nr wide"><span>${esc(r.lab)}</span>${cell(r, "h60")}${cell(r, "m15")}</div>`).join("")}</div>`;
}
function chartHtml() {
  if (V?.sel && !P.past) return emdAccHtml(V.sel);       // 시군을 골랐으면 그 시군 읍면동 누적
  const r = D.rain;
  if (!r) return `<div class="card"><h3>시군 기간 누적</h3><p class="err">${esc(D.rainErr || "불러오는 중…")}</p></div>`;
  const rows = sigRows(), fcOn = S.fc && !P.past;
  const mx = Math.max(1, ...rows.map(x => x.sum + (fcOn ? x.fc : 0)));
  const tgl = (k, on, t) => `<button data-t="${k}" class="${on ? "on" : ""}">${t}</button>`;
  return `<div class="card" id="p-chart"><h3>시군 기간 누적 <small>${esc(P.past ? `${md(P.from)} ${p2(P.from.getHours())}시 ~ ${md(P.to)} ${p2(P.to.getHours())}시` : `지난 ${span()}시간`)} · 다우지점(시군 최대)${fcOn ? " + 예측 6시간" : ""}</small></h3>
  <div class="tg">${tgl("sort", S.sort === "관제순", "관제순")}${tgl("sortm", S.sort === "많은 순", "많은 순")}${P.past ? "" : tgl("fc", S.fc, "예측 보이기")}${tgl("h1", S.h1, "최근 1시간 빗금")}</div>
  ${rows.map((x, ri) => {
    const a = S.h1 ? x.sum - x.h1 : x.sum;
    return `<div class="hb${D.open === x.n ? " op" : ""}" data-sg="${esc(x.n)}"><span>${esc(x.n)}</span><div class="bar">
      <i style="width:${a / mx * 100}%;background:var(--acc)"></i>${S.h1 && x.h1 > 0 ? `<i class="hatch" style="width:${x.h1 / mx * 100}%;background-color:#5EC3EE"></i>` : ""}${fcOn && x.fc > 0 ? `<i class="fb" style="width:${x.fc / mx * 100}%;--sw:${(ri % 6) * 420}ms"></i>` : ""}</div>
      <span class="v">${x.dead ? "—" : f1(x.sum)}${fcOn && x.fc >= 0.1 ? ` <small>+${f1(x.fc)}</small>` : ""}</span></div>${D.open === x.n ? detailHtml(x) : ""}`;
  }).join("")}
  <div class="lgd"><span><i style="background:var(--acc)"></i>실측</span>${S.h1 ? `<span><i class="hatch" style="background-color:#5EC3EE"></i>최근 1시간</span>` : ""}${fcOn ? `<span><i class="fb"></i>예측 6시간</span>` : ""}<span>㎜ · 시군을 누르면 양상 · 다우지점</span></div>
  ${r.missing ? `<p class="hint">빈 시각 ${r.missing}개</p>` : ""}</div>`;
}
function detailHtml(x) {
  const all = D.rain.rows.filter(s => s.sigun === x.n).sort((a, b) => (live(b) - live(a)) || (b.sum - a.sum));
  const cur = all.find(s => s.stn === D.stn) || x.st;
  const d = cur.d.map(v => +v || 0), labels = D.rain.labels || [];
  const cum = []; d.reduce((a, v, i) => (cum[i] = a + v), 0);
  const fcOn = !P.past && S.fc, F = []; let f = cum.at(-1) || 0;
  if (fcOn) for (const v of x.fcd) { f += +v || 0; F.push(f); }
  const allv = [...cum, ...F], mx = Math.max(1, ...allv) * 1.12, W = 340, Hh = 120, n = allv.length;
  const X = i => 10 + i * (W - 20) / Math.max(1, n - 1), Y = v => Hh - 14 - v / mx * (Hh - 30);
  const bm = Math.max(0.1, ...d), bw = Math.max(1.5, (W - 20) / Math.max(1, n) * 0.6);
  const path = (arr, k0) => arr.map((v, i) => `${i ? "L" : "M"}${X(i + k0).toFixed(1)},${Y(v).toFixed(1)}`).join("");
  const nowI = cum.length - 1;
  const tick = [0, Math.floor(nowI / 2), nowI].filter((v, i, a) => a.indexOf(v) === i);
  const smx = Math.max(0.1, ...all.map(s => +s.sum || 0));
  // 온 비 = 꽉 찬 면, 올 비(시군 예측) = 점선 테두리 + 옅은 면 + 천천히 지나가는 빛(PC 예보 막대와 같은 뜻)
  const base = Hh - 14, fcLine = F.length ? path([cum.at(-1) || 0, ...F], nowI) : "";
  const fx0 = X(nowI).toFixed(1), fx1 = X(n - 1).toFixed(1);
  const obsArea = `${path(cum, 0)}L${X(nowI).toFixed(1)},${base}L${X(0).toFixed(1)},${base}Z`;
  const fcArea = F.length ? `${fcLine}L${fx1},${base}L${fx0},${base}Z` : "";
  return `<div class="det"><div class="hint">${esc(cur.name)} — 누적(꽉 찬 면 = 온 비)${fcOn ? " · 점선 면 = 앞으로 올 비(시군 예측)" : ""} · 막대 = 1시간 강수</div>
  <svg viewBox="0 0 ${W} ${Hh}"><defs>
    <linearGradient id="m-fcg" x1="0" x2="1" y1="0" y2="0"><stop offset="0" stop-color="#5EC3EE" stop-opacity="0"/><stop offset=".5" stop-color="#5EC3EE" stop-opacity=".5"/><stop offset="1" stop-color="#5EC3EE" stop-opacity="0"/></linearGradient>
    ${F.length ? `<clipPath id="m-fcc"><path d="${fcArea}"/></clipPath>` : ""}</defs>
   <line x1="10" x2="${W - 10}" y1="${base}" y2="${base}" stroke="#263445"/>
   <path d="${obsArea}" fill="#2FA3DC" fill-opacity=".55"/>
   ${d.map((v, i) => v > 0 ? `<rect x="${(X(i) - bw / 2).toFixed(1)}" y="${(base - v / bm * 34).toFixed(1)}" width="${bw.toFixed(1)}" height="${(v / bm * 34).toFixed(1)}" fill="#9ad0ff55"/>` : "").join("")}
   <path d="${path(cum, 0)}" fill="none" stroke="#4da3ff" stroke-width="2"/>
   ${F.length ? `<path d="${fcArea}" fill="#5EC3EE" fill-opacity=".14" stroke="#5EC3EE" stroke-width="1.2" stroke-dasharray="4 3"/>
   <g clip-path="url(#m-fcc)"><rect class="fcsw" x="${fx0}" y="0" width="${(fx1 - fx0).toFixed(1)}" height="${Hh}" fill="url(#m-fcg)" style="--fw:${(fx1 - fx0).toFixed(1)}px"/></g>
   <text x="${W - 10}" y="${Y(F.at(-1)) - 4}" font-size="9" fill="#5EC3EE" text-anchor="end">${f1(F.at(-1))}</text>` : ""}
   <line x1="${X(nowI)}" x2="${X(nowI)}" y1="6" y2="${Hh - 14}" stroke="#8aa0b4" stroke-dasharray="2 2"/>
   <text x="${X(nowI) - 3}" y="${Y(cum.at(-1) || 0) - 5}" font-size="9.5" fill="#9ad0ff" text-anchor="end">${f1(cum.at(-1))}</text>
   ${tick.map(i => `<text x="${X(i)}" y="${Hh - 2}" font-size="9" fill="#8aa0b4" text-anchor="${i === 0 ? "start" : i === nowI ? "end" : "middle"}">${esc(labels[i] ?? "")}</text>`).join("")}</svg>
  <div class="hint" style="margin:6px 0 3px">${esc(x.n)} 다우지점별 누적(㎜) · 누르면 그 지점 꺾은선</div>
  ${all.map(s => `<div class="st${s.stn === cur.stn ? " on" : ""}" data-stn="${esc(s.stn)}"><span>${esc(s.name)}${s.org === "gn" ? "" : "<small class=hint> 기상청</small>"}</span><div class="bar"><i style="width:${(+s.sum || 0) / smx * 100}%"></i></div><span class="v">${live(s) ? f1(s.sum) : "—"}</span></div>`).join("")}</div>`;
}

/* ── 칸: 시군별 60분 · 15분 ── */
// 기준(⇄ 단추를 누를 때마다 차례로, 이 휴대폰에만 S.nb) — 격자 시군 최대(500m, 양상 꺾은선) · 시군별 다우지점 · 시군 대표지점 ·
// 시군 상관없이 다우지점. 지점 기준은 기상청 매분자료(/api/minute?n=all — 경남 기상청 지점, 15분 · 60분이 다 있는 것은 이것뿐)
const NB = { grid: "격자 시군 최대", sig: "시군별 다우지점", rep: "시군 대표지점", all: "다우지점 · 시군 상관없이" };
const NBN = { grid: "sig", sig: "rep", rep: "all", all: "grid" };
const nbNow = () => P.past || !NB[S.nb] ? "grid" : S.nb;    // 매분자료는 지금 것만 — 지난 때는 격자
async function loadMinute() { try { D.mn = await getJson("/api/minute?n=all"); } catch (e) { D.mn = { err: e.message }; } }
const nbBtn = nb => P.past ? "" : `<button class="nbt" data-nb="1" title="누를 때마다 기준이 바뀝니다">${NB[nb]} ⇄</button>`;
const nowBar = (v, k, mx) => {
  const c = colOf(v, STEPS[k]) || "#2a3b4f", ink = inkOn(v, STEPS[k]);
  return `<div class="bar"><i style="width:${v / mx[k] * 100}%;background:${c}"></i><b${ink ? ` style="color:${ink};text-shadow:none"` : ""}>${f1(v)}</b></div>`;
};
// 한 줄 = 시군 | 60분(값 막대 + 6시간 양상) | 15분(값 막대 + 1시간 30분 양상). 60분 많은 순(같으면 15분)
function nowHtml() {
  const nb = nbNow();
  if (nb !== "grid") return nowStn(nb);
  if (V?.sel && !P.past) return nowEmd(V.sel);           // 시군을 골랐으면 그 시군 읍면동
  const H = `<h3>시군별 60분 · 15분 강수량`;
  const a = D.now.h60, b = D.now.m15;
  if (!a && !b) return `<div class="card" id="p-now">${H} ${nbBtn(nb)}</h3><p class="hint">불러오는 중…</p></div>`;
  const gn = new Set(ORDER()), val = {};
  for (const [k, j] of [["h60", a], ["m15", b]]) for (const r of (j && !j.err && j.rows) || []) if (gn.has(r.sigun)) (val[r.sigun] ||= {})[k] = +r.max || 0;
  const rows = ORDER().filter(s => val[s]).map((s, i) => ({ n: s, i, h60: val[s].h60, m15: val[s].m15 }))
    .sort((x, y) => (y.h60 ?? -1) - (x.h60 ?? -1) || (y.m15 ?? -1) - (x.m15 ?? -1) || x.i - y.i);
  const mx = { h60: Math.max(5, ...rows.map(r => r.h60 || 0)), m15: Math.max(2, ...rows.map(r => r.m15 || 0)) };
  const sp = tr => {
    if (!tr) return '<span class="hint">…</span>';
    const v = tr.map(x => x == null ? null : +x), m = Math.max(0.5, ...v.filter(x => x != null));
    const pts = v.map((x, i) => x == null ? null : `${(2 + i * 10).toFixed(0)},${(16 - x / m * 13).toFixed(1)}`).filter(Boolean);
    return `<svg viewBox="0 0 64 18" preserveAspectRatio="none"><polyline points="${pts.join(" ")}" fill="none" stroke="#9ad0ff" stroke-width="1.4" vector-effect="non-scaling-stroke"/>${v.at(-1) != null ? `<circle cx="62" cy="${(16 - v.at(-1) / m * 13).toFixed(1)}" r="2" fill="#fff"/>` : ""}</svg>`;
  };
  const cell = (r, k) => {
    const j = D.now[k];
    if (!j) return `<div class="nc"><span class="hint">…</span></div>`;
    if (j.err || r[k] == null) return `<div class="nc"><span class="hint">—</span></div>`;
    return `<div class="nc">${nowBar(r[k], k, mx)}${sp(D.trend[k]?.[r.n])}</div>`;
  };
  const tm = j => j?.tm && /^\d{12}$/.test(j.tm) ? hm(tmDate(j.tm)) : "";
  const err = [a, b].filter(j => j?.err).map(j => `<p class="err">${esc(j.err)}</p>`).join("");
  return `<div class="card" id="p-now">${H} ${nbBtn(nb)}<small>${tm(a) || tm(b)} · 500m 격자에서 시군마다 가장 큰 값 · 60분 많은 순</small></h3>${err}
  <div class="nr nh"><span></span><span>60분 <small>· 6시간 양상</small></span><span>15분 <small>· 1시간 30분</small></span></div>
  ${rows.map(r => `<div class="nr"><span>${esc(r.n)}</span>${cell(r, "h60")}${cell(r, "m15")}</div>`).join("")}
  <div class="lgd"><span>㎜ · 막대 색 = 지도 「60분」 · 「15분」 탭과 같은 단계</span></div></div>`;
}
// 지점 기준 — 시군별 다우지점(60분 · 15분 따로 가장 많은 지점) · 시군 대표지점 · 시군 상관없이 많은 순 18곳
function nowStn(nb) {
  const H = `<h3>시군별 60분 · 15분 강수량 ${nbBtn(nb)}`, j = D.mn;
  if (!j) return `<div class="card" id="p-now">${H}</h3><p class="hint">불러오는 중…</p></div>`;
  if (j.err) return `<div class="card" id="p-now">${H}</h3><p class="err">${esc(j.err)}</p></div>`;
  const gn = new Set(ORDER()), by = new Map();
  for (const [k, l] of [["h60", j.r60], ["m15", j.r15]]) for (const r of l || []) {
    const o = by.get(r.stn) || { stn: r.stn, name: r.name, sigun: r.sigun, rep: !!r.rep };
    o[k] = +r.mm || 0; by.set(r.stn, o);
  }
  const st = [...by.values()].filter(o => gn.has(o.sigun));
  const hi = k => (p, q) => ((q[k] ?? -1) > (p[k] ?? -1) ? q : p);
  let rows;
  const sel = V?.sel;                                // 시군을 골랐으면 그 시군 지점 전부
  if (sel) rows = st.filter(o => o.sigun === sel).map(o => ({ lab: o.name, h60: o.h60, m15: o.m15 }));
  else if (nb === "all") rows = st.map(o => ({ lab: o.name, sub: o.sigun, h60: o.h60, m15: o.m15 }));
  else rows = ORDER().map((s, i) => {
    const l = st.filter(o => o.sigun === s); if (!l.length) return null;
    if (nb === "rep") { const o = l.find(x => x.rep); return o ? { lab: s, i, h60: o.h60, m15: o.m15, n60: o.name, n15: o.name } : { lab: s, i, none: true }; }
    const a = l.reduce(hi("h60")), b = l.reduce(hi("m15"));
    return { lab: s, i, h60: a.h60, m15: b.m15, n60: a.name, n15: b.name };
  }).filter(Boolean);
  rows.sort((x, y) => (y.h60 ?? -1) - (x.h60 ?? -1) || (y.m15 ?? -1) - (x.m15 ?? -1) || (x.i ?? 0) - (y.i ?? 0));
  if (nb === "all") rows = rows.slice(0, 18);
  const mx = { h60: Math.max(5, ...rows.map(r => r.h60 || 0)), m15: Math.max(2, ...rows.map(r => r.m15 || 0)) };
  const cell = (r, k, nm) => r.none || r[k] == null ? `<div class="nc ns"><span class="hint">—</span></div>`
    : `<div class="nc ns">${nowBar(r[k], k, mx)}<small>${esc(nm || "")}</small></div>`;
  const what = sel ? `${sel} 지점 전부` : { sig: "시군마다 가장 많이 온 지점(60분 · 15분 따로)", rep: "시군 대표지점", all: "경남 지점 많은 순 18곳" }[nb];
  return `<div class="card" id="p-now">${H}<small>${j.at && ago(j.at) ? `<span class="err">${mdhm(j.at)}${ago(j.at)}</span>` : esc(j.tm || "")} · 기상청 매분자료 · ${what} · 60분 많은 순</small></h3>
  <div class="nr nh${nb === "all" ? " wide" : ""}"><span></span><span>60분</span><span>15분</span></div>
  ${rows.map(r => `<div class="nr${nb === "all" ? " wide" : ""}"><span>${esc(r.lab)}${r.sub ? ` <small>${esc(r.sub)}</small>` : ""}</span>${cell(r, "h60", r.n60)}${cell(r, "m15", r.n15)}</div>`).join("")}
  <div class="lgd"><span>㎜ · ${nb === "all" ? "지점 이름 옆 = 시군" : "막대 옆 = 그 지점"}</span>${nb === "rep" ? "<span>대표지점이 매분자료에 없으면 —</span>" : ""}</div></div>`;
}
function alertHtml() {
  if (P.past) return "";
  const a = D.alerts;
  if (!a) return `<div class="card" id="p-alert"><h3>기상특보</h3><p class="hint">불러오는 중…</p></div>`;
  if (a.err) return `<div class="card" id="p-alert"><h3>기상특보</h3><p class="err">${esc(a.err)}</p></div>`;
  const gs = a.groups || [];
  return `<div class="card" id="p-alert"><h3>기상특보 <small>${gs.length ? `${gs.length}건` : "없음"}</small></h3>
  ${gs.map(g => `<div class="al"><b>${esc(g.name)}</b><span>${esc(((g.sea ? g.regions : g.siguns?.length ? g.siguns : g.regions) || []).join(" · ") || "—")}</span></div>`).join("") || `<p class="hint">${alNone("경남에 내려진 특보가 없습니다")}</p>`}
  ${(a.pending || []).length ? `<p class="hint">예비특보 ${a.pending.length}건</p>` : ""}</div>`;
}
/* ── 칸: 누적 · 오늘 더 올 비 · 내일 올 비 — 옆으로 쌓아 두고 좌우로 밀어 넘긴다(PC 대시보드 위 카드처럼) ── */
const DAYS = { shrt_today: "오늘 더 올 비", shrt_tomorrow: "내일 올 비" };
function dayHtml(k) {
  const j = D.day[k], T = DAYS[k], H = `<div class="card" id="p-${k}"><h3>${T}`;
  if (!j) return `${H}</h3><p class="hint">불러오는 중…</p></div>`;
  if (j.err) return `${H}</h3><p class="err">${esc(j.err)}</p></div>`;
  // 시군마다 합이 가장 큰 읍면동(지도 라벨과 같은 값) — 많은 순
  const best = {};
  for (const r of j.rows || []) if (!best[r.sig] || (r.sum ?? 0) > (best[r.sig].sum ?? 0)) best[r.sig] = r;
  const rows = V?.sel ? (j.rows || []).filter(r => r.sig === V.sel).sort((a, b) => (b.sum ?? 0) - (a.sum ?? 0)) : ORDER().filter(s => best[s]).map(s => best[s]).sort((a, b) => (b.sum ?? 0) - (a.sum ?? 0));
  const mx = Math.max(1, ...rows.map(r => r.sum ?? 0));
  const t0 = j.times?.[0], dd = j.day ? `${+j.day.slice(4, 6)}.${+j.day.slice(6, 8)}.` : "";
  const span = t0 ? `${dd} ${p2(+t0.slice(8, 10) - 1)}~24시 합` : dd;
  const bt = j.test ? "합성" : j.tmfc ? `${+j.tmfc.slice(8, 10)}시 발표` : "";
  const sp = h => {
    const v = (h || []).map(x => +x || 0); if (!v.length) return "";
    const m = Math.max(0.5, ...v), w = 56, k2 = (w - 4) / Math.max(1, v.length - 1);
    const pts = v.map((x, i) => `${(2 + i * k2).toFixed(1)},${(16 - x / m * 13).toFixed(1)}`).join(" ");
    return `<svg viewBox="0 0 ${w} 18"><polygon points="2,17 ${pts} ${w - 2},17" fill="#5EC3EE22"/><polyline points="${pts}" fill="none" stroke="#5EC3EE" stroke-width="1.3" stroke-dasharray="3 2"/></svg>`;
  };
  return `${H} <small>${esc(span)}${bt ? ` · ${esc(bt)}` : ""} · ${V?.sel ? `${esc(V.sel)} 읍면동` : "시군 최대 읍면동"}</small></h3>
  ${rows.length ? rows.map((r, i) => `<div class="dr"><span>${V?.sel ? "" : `<small>${esc(r.sig)}</small> `}${esc(r.name)}</span><div class="bar"><i class="fb" style="width:${Math.max(2, (r.sum ?? 0) / mx * 100)}%;--sw:${(i % 6) * 420}ms"></i><b>~${Math.round(r.sum ?? 0)}</b></div>${sp(r.h)}</div>`).join("")
    : `<p class="hint">예보된 비가 없습니다</p>`}
  <div class="lgd"><span><i class="fb"></i>그날 예보 합(단기 매시 합 · 읍면동 최대, ㎜)</span><span>선 = 매시 값</span><span>이미 내린 비가 아니라 예보</span></div></div>`;
}
const SWP = () => P.past ? ["chart"] : ["chart", "shrt_today", "shrt_tomorrow"];
const SWT = { chart: "기간 누적", shrt_today: "오늘 더 올 비", shrt_tomorrow: "내일 올 비" };
function stackHtml() {
  const ks = SWP();
  if (ks.length < 2) return chartHtml();
  // 탭 줄 없이 — 다음 장 끝이 살짝 보이고, 오른쪽 위 작은 점이 몇째 장인지
  return `<div class="swb"><div class="swd" id="swd" aria-hidden="true">${ks.map((k, i) => `<i class="${i === D.swp ? "on" : ""}" title="${SWT[k]}"></i>`).join("")}</div>
  <div class="swp" id="p-swp">${ks.map(k => `<div class="pg">${k === "chart" ? chartHtml() : dayHtml(k)}</div>`).join("")}</div></div>`;
}
// 밀어 넘긴 자리 — 점 표시 · 높이는 보는 장에 맞춘다(짧은 장 밑이 비지 않게) · 다시 그려도 그 장에 머문다
function bindSwp() {
  const sw = $("p-swp"); if (!sw) return;
  const pgs = [...sw.querySelectorAll(".pg")], pw = () => (pgs[0]?.offsetWidth || sw.clientWidth) + 8;
  const fit = () => { const p = pgs[D.swp]; if (p) sw.style.height = p.offsetHeight + "px"; };
  D.swp = Math.min(D.swp, pgs.length - 1);
  sw.scrollLeft = D.swp * pw(); fit();
  sw.addEventListener("scroll", () => {
    const i = Math.round(sw.scrollLeft / pw());
    if (i === D.swp) return;
    D.swp = i; fit(); swpMap(i);
    document.querySelectorAll("#swd i").forEach((b, j) => b.classList.toggle("on", j === i));
  }, { passive: true });
  // 안에서 다시 그리면(시군 펼침 · 정렬) 높이도 다시
  const ro = new ResizeObserver(fit); pgs.forEach(p => ro.observe(p));
}
const PART_HTML = { chart: stackHtml, now: nowHtml, alert: alertHtml };
// 칸 하나만 다시 — 누적은 쌓은 카드 안의 그 장만(묶음째 넣으면 탭 · 장이 겹겹이 늘었다)
function paintPart(k) { const e = $("p-" + k); if (e && S.on[k]) e.outerHTML = k === "chart" ? chartHtml() : PART_HTML[k](); }

/* ── 한 화면 고정 — 위 지도, 아래 18개 시군 순위(페이지는 스크롤하지 않는다).
   3×3 — 위아래로 밀면 층(누적 → 60분 → 15분, 늘 '지금' 칸으로), 좌우로 밀면 때(지금 → 오늘 더 올 비 → 내일 올 비).
   어느 층에서도 좌우가 된다 — 오늘 · 내일 칸은 층과 무관하게 단기 예보 하루 합. 지금 자리는 지도 왼쪽 아래(m-pos).
   지도도 같이 바뀐다(D.mapk). 특보는 층이 아니라 지도 테두리(⚙ 에서 켬/끔). 시군을 누르면(지도 · 순위) 그 시군 읍면동 순위 —
   값은 지금 지도 격자의 읍면동 칸 최대(emdVals). 지난 때는 '지금'만 ── */
const LAYERS = ["al", "acc", "h60", "m15"];          // 위에서 아래 — 지금 자리 표시도 이 차례(특보는 오늘 칸 위), 위아래 밀기는 끝에서 돈다
const LNAME = { acc: "누적", h60: "60분", m15: "15분", al: "특보" };
const TIMES = () => P.past || S.mode === "al" ? ["now"] : ["now", "shrt_today", "shrt_tomorrow"];   // 특보 층은 지금만
const TSHORT = { shrt_today: ["오", "오늘 더"], shrt_tomorrow: ["내", "내일"] }, LSHORT = { acc: "누", h60: "60", m15: "15", al: "특" };
function mapkOf() { const t = TIMES()[D.ti] ?? "now"; return t === "now" ? null : t; }
const mapkName = k => !k ? "" : k.startsWith("vsrt") ? `60분 예측 +${k.slice(4)}시간` : DAYS[k];
// 위아래로 민 것 — 다음 · 앞 층, 끝에서 반대 끝으로(좌우 때와 같다)
function layerStep(d) { const n = LAYERS.length; setView(LAYERS[(LAYERS.indexOf(S.mode) + d + n) % n], 0, d > 0 ? "up" : "down"); }
function setView(l, ti, dir) {
  S.mode = l; ti = Math.max(0, Math.min(TIMES().length - 1, ti));
  D.ti = ti; save();
  D.mapk = mapkOf(); D.grid = null; OFF = null; EMV = null;
  document.querySelectorAll("#map [data-mm]").forEach(b => b.classList.toggle("on", b.dataset.mm === l));
  paintHead();                                       // 위 칩 줄의 ⚠ 특보(특보 층이면 감춘다)
  if ((l === "al" || S.al) && !D.alerts && !P.past) loadAlerts().then(() => { drawMap(); renderDeck(); });
  drawMap(); renderDeck(dir);
  loadGrid().then(() => { drawMap(); renderDeck(); });
}
// 순위 줄 — { n, v, fc, al }
function deckRows() {
  const l = S.mode, t = TIMES(l)[D.ti] ?? "now", sel = V?.sel, gn = new Set(ORDER());
  if (sel && l !== "al") {
    const ev = emdVals(sel), ef = emdOf(sel);
    if (!ef || !ev) return { rows: [], wait: true };
    return { rows: ef.map(e => ({ n: e.name, v: ev.get(e.id) ?? null })), fb: t !== "now", emd: true };
  }
  if (l === "al") { const AL = alertSig(); return { rows: ORDER().map(s => ({ n: s, al: AL.get(s) || [] })), al: true }; }
  if (t === "now" && l === "acc") return { rows: sigRows().map(x => ({ n: x.n, v: x.dead ? null : x.sum, fc: S.fc && !P.past ? x.fc : 0, ms: missTag(x) })), wait: !D.rain };
  if (t !== "now") {
    const j = D.day[t], best = {};
    for (const r of (j && !j.err && j.rows) || []) if (!best[r.sig] || (r.sum ?? 0) > (best[r.sig].sum ?? 0)) best[r.sig] = r;
    return { rows: ORDER().filter(s => best[s]).map(s => ({ n: s, v: best[s].sum ?? 0, sub: best[s].name })), fb: true, wait: !j };
  }
  const j = D.now[l];
  return { rows: ((j && !j.err && j.rows) || []).filter(r => gn.has(r.sigun)).map(r => ({ n: r.sigun, v: +r.max || 0 })), wait: !j };
}
function deckSub() {
  const l = S.mode, t = TIMES(l)[D.ti] ?? "now";
  if (l === "al") return D.alerts?.base ? `${D.alerts.base} · 바다 특보 빼고` : "";
  if (l === "acc" && t === "now") return P.past ? `${md(P.from)} ${p2(P.from.getHours())}시 ~ ${md(P.to)} ${p2(P.to.getHours())}시` : `다우지점${S.fc ? " + 예측 6h" : ""}`;
  if (t !== "now") { const j = D.day[t]; return j?.day ? `${+j.day.slice(4, 6)}.${+j.day.slice(6, 8)}. 하루 합 · 단기 5km` : "단기 5km"; }
  const j = D.now[l]; return j?.tm && /^\d{12}$/.test(j.tm) ? `${hm(tmDate(j.tm))} · 500m 최대` : "500m 최대";
}
/* 지금 보는 자료가 묵었으면 그 때와 'N시간 전' — 60 · 15분은 90분, 오늘 · 내일 예보는 발표 뒤 다섯 시간(세 시간마다 나온다). 아니면 "" */
function deckOld() {
  const l = S.mode, t = TIMES(l)[D.ti] ?? "now", day = t !== "now", s = day ? D.day[t]?.tmfc : l === "acc" ? "" : D.now[l]?.tm;
  if (P.past || l === "al" || !/^\d{10,12}$/.test(s || "")) return "";
  const k = s.padEnd(12, "0"), d = tmDate(k), a = ago(k, day ? 300 : 90);
  return a && `${md(d)} ${hm(d)}${day ? " 발표" : ""}${a}`;
}
function deckHtml() { return `<div class="deck" id="deck"><div class="dk" id="dk"></div><div class="dp" id="dp" hidden></div></div>`; }
// 시군 펼침 — 순위 줄 시군 이름 옆 ▾ 를 누르면 순위 칸 위에 그 시군 누적 양상(꺾은선 · 예측 면) + 다우지점별 누적.
// 줄을 누르면 지도 확대(그대로), 밀면 층 · 때(그대로) — 겹치지 않게 펼침은 작은 단추로만. 펼침 안은 위아래로 스크롤
function renderDp() {
  const dp = $("dp"); if (!dp) return;
  const x = D.open && D.rain ? sigRows().find(r => r.n === D.open) : null;
  document.querySelectorAll("#dk [data-op]").forEach(b => b.classList.toggle("on", b.dataset.op === D.open));
  if (!x) { dp.hidden = true; dp.innerHTML = ""; return; }
  dp.hidden = false;
  dp.innerHTML = `<div class="dph"><span>${esc(x.n)} 다우지점 · ${f1(x.sum)}㎜</span><button data-dpx="1" aria-label="닫기">✕ 닫기</button></div>${detailHtml(x)}`;
}   // 높이 = 지도 밑 남은 자리 전부(CSS flex)
function renderDeck(dir) {
  const dk = $("dk"); if (!dk) return;
  if (S.mode === "al") return renderAlDeck(dir);
  const l = S.mode, ts = TIMES(), t = ts[D.ti] ?? "now", sel = V?.sel;
  const name = t !== "now" ? DAYS[t] : LNAME[l];
  const r = deckRows();
  let rows = r.rows;
  if (!r.al) rows = rows.slice().sort((a, b) => ((b.v ?? -1) + (b.fc || 0)) - ((a.v ?? -1) + (a.fc || 0)));
  else rows = rows.slice().sort((a, b) => (b.al[0] ? LVR[b.al[0].lv] * 10 + b.al.length : 0) - (a.al[0] ? LVR[a.al[0].lv] * 10 + a.al.length : 0));
  const more = rows.length > 18 ? rows.length - 18 : 0; rows = rows.slice(0, 18);
  const mx = Math.max(l === "m15" ? 2 : 5, ...rows.map(x => (x.v || 0) + (x.fc || 0)));
  // 막대 색 — 단색이면 60 · 15분 '지금'만 칸 색(누적 · 하루 합은 한 색), 여러 색이면 모든 막대가 지도 범례 눈금(stepsNow)대로
  const st = S.pal === "multi" ? stepsNow() : l === "acc" || t !== "now" ? null : STEPS[l];
  // 시군 줄(읍면동 · 특보 줄 말고)이면 이름 옆 ▾ — 그 시군 다우지점 · 양상 펼침
  const canOp = !r.emd && !r.al && !!D.rain;
  const nm = x => `<span class="nm"><b>${esc(x.n)}${x.sub ? ` <small>${esc(x.sub)}</small>` : ""}</b>${canOp ? `<button class="op${D.open === x.n ? " on" : ""}" data-op="${esc(x.n)}" aria-label="${esc(x.n)} 다우지점 펼치기">▾</button>` : ""}</span>`;
  const row = (x, i) => {
    if (r.al) return `<div class="rr" data-rs="${esc(x.n)}"><span>${esc(x.n)}</span><span class="alc">${x.al.map(it => `<em style="--c:${LVC[it.lv]}">${esc(it.t + LVN[it.lv])}</em>`).join("") || '<small class="hint">—</small>'}</span></div>`;
    if (x.v == null) return `<div class="rr" data-rs="${esc(x.n)}">${nm(x)}<div class="bar">${x.ms || ""}</div><span class="v hint">—</span></div>`;
    const w = x.v / mx * 100, c = st ? colOf(x.v, st) || "#2a3b4f" : "var(--acc)";
    const fbc = v => st && S.pal === "multi" ? `;--fb:${colOf(v, st) || "#2a3b4f"}` : "";   // 예측 · 하루 합 점선도 그 값의 칸 색
    const bar = r.fb ? `<i class="fb" style="width:${Math.max(1.5, w)}%;--sw:${(i % 6) * 420}ms${fbc(x.v)}"></i>`
      : `<i style="width:${w}%;background:${c}"></i>${x.fc > 0 ? `<i class="fb" style="width:${x.fc / mx * 100}%;--sw:${(i % 6) * 420}ms${fbc(x.v + x.fc)}"></i>` : ""}`;
    return `<div class="rr" data-rs="${esc(x.n)}">${nm(x)}<div class="bar">${bar}${x.ms || ""}</div><span class="v">${r.fb ? "~" : ""}${f1(x.v)}${x.fc >= 0.1 ? `<small>+${f1(x.fc)}</small>` : ""}</span></div>`;
  };
  // 순위 칸은 줄만(설명 없이 — 18줄이 한 화면에). 지금 보는 것은 오른쪽 위 머리줄(m-ttl): 제목 · 때 · 점(때), 층 이름(누르면 그 층)
  const rcv = t === "now" && D.tm && !P.past ? ` · ${hm(D.tm)}` : "";
  const mt = $("m-ttl"), old = deckOld();
  if (mt) mt.innerHTML = `<b>${sel ? `${esc(sel)} ` : ""}${esc(name)}</b>
    <small${old ? ' style="color:#ff9b8f"' : ""}>${old ? `${esc(old)} · ` : ""}${esc(sel ? `읍면동 최대${more ? ` · 큰 순 18곳` : ""}` : old && t === "now" ? "500m 최대" : deckSub())}${old ? "" : rcv}</small>`;
  // 지금 자리 — 왼쪽 세 칸 = 층의 '지금'(누 · 60 · 15), 그 오른쪽 길쭉한 두 칸 = 오늘 더 · 내일(층과 무관한 하루 합이라 하나씩).
  // 지금 자리만 커지며 이름, 나머지는 작게 첫 글자. 눌러도 간다
  paintPos();
  dk.innerHTML = `<div class="dl${dir ? ` in-${dir}` : ""}">${rows.length ? rows.map(row).join("") : `<p class="hint">${r.wait ? "불러오는 중…" : "자료가 없습니다"}</p>`}</div>`;
  if (D.open && !canOp) D.open = null;                 // 읍면동 · 특보 줄로 바뀌면 펼침 닫음
  renderDp();
}
function paintPos() {
  const pos = $("m-pos"), l = S.mode, ts = TIMES();
  if (pos) pos.innerHTML = LAYERS.map((x, r) => {
    const on = x === l && D.ti === 0, ga = x === "al" ? "1/2" : `${r + 1}/1`;   // 특보는 둘째 열 맨 위(오늘 칸 위), 층 셋은 첫째 열
    return `<button data-pos="${x},0" class="${on ? "on" : ""}" style="grid-area:${ga}" aria-label="${LNAME[x]} 지금">${on ? LNAME[x] : LSHORT[x]}</button>`;
  }).join("") + ["shrt_today", "shrt_tomorrow"].map((c, k) => {
    const i = k + 1, on = D.ti === i, off = i >= ts.length;
    return `<button data-pos="${l === "al" ? "acc" : l},${i}" class="tall${on ? " on" : ""}" style="grid-area:2/${i + 1}/5"${off && l !== "al" ? " disabled" : ""} aria-label="${TSHORT[c][1]}">${on ? TSHORT[c][1].replace(" ", "") : TSHORT[c][0]}</button>`;
  }).join("");
}
/* ── 특보 층(넷째 줄) — 위 지도는 등급마다 색(경보 빨강 · 주의보 노랑 점선), 아래는 특보별 세부(시군 나열과 다른 꼴).
   보기 셋(S.alv): 나눠(split) = 특보 종류 수만큼 칸(1 · 2 · 3 · 4 …, 2열), 겹쳐(over) = 한 장에 다(칠 · 둘레 = 그 시군의 가장 센 등급, 종류는 이름 옆 그림),
   하나씩(one) = 한 장에 한 종류 — 지도를 좌우로 밀면 다음 특보(끝에서 돈다). 예비특보는 옵션(S.alpre) — 겹쳐 보기에서는 회색 점선 테두리 그림으로 같이, 나머지는 칸 하나 더.
   바다 특보(풍랑 등)는 지도 밑 글자 줄. 섬은 그리지 않는다(SIGB.land — 30㎢ 넘는 땅만) ── */
const ALO = ["태풍", "호우", "폭풍해일", "대설", "폭염", "열대야", "한파", "강풍", "건조", "황사"], alOrd = t => (ALO.indexOf(t) + 99) % 99;
// 세부구역이 있는 시군(collect/src/alerts.rs SUBZONES) — 세부구역이 다 걸리면 시군 전체
const ALSUB = { 합천: 3, 산청: 3, 함양: 2, 거창: 2, 하동: 2 };
const alType = n => String(n || "").replace(/(중대경보|경보|주의보|예비특보|예비)$/, "") || String(n || "");
let ALM = null;                          // 같은 자료면 다시 만들지 않는다(지도를 끄는 동안 그릴 때마다 부른다)
// D.alerts → { types: Map(종류 → [{lv, tm, sig: Map(시군 → [세부구역…] | [])}]), sea: [그룹], pre: [{t, name, when, sig: Map}] }
function alModel() {
  const a = D.alerts, M = { types: new Map(), sea: [], pre: [] };
  if (!a || a.err || P.past) return M;
  if (ALM?.a === a && ALM.n === SIGB.size) return ALM.M;
  const sigOf = reg => { for (const s of SIGB.keys()) if (String(reg).startsWith(s)) return s; return null; };
  const add = (m, reg) => { const s = sigOf(reg); if (!s) return; const sub = String(reg).slice(s.length).replace(/^[시군]/, "");
    const l = m.get(s); if (!sub) m.set(s, []); else if (!l) m.set(s, [sub]); else if (l.length && !l.includes(sub)) l.push(sub); };
  for (const g of a.groups || []) {
    if (g.sea) { M.sea.push(g); continue; }
    const sig = new Map(); for (const r of (g.regions?.length ? g.regions : g.siguns) || []) add(sig, r);
    if (!sig.size) continue;
    const t = alType(g.name), L = M.types.get(t) || [];
    L.push({ lv: LVR[g.lv] ? g.lv : "watch", tm: g.tmfc || "", sig }); M.types.set(t, L);
  }
  for (const L of M.types.values()) L.sort((p, q) => LVR[q.lv] - LVR[p.lv]);
  for (const L of M.types.values()) for (const it of L) for (const [s, sub] of it.sig) if (sub.length && sub.length >= (ALSUB[s] || 99)) it.sig.set(s, []);
  M.types = new Map([...M.types].sort((p, q) => alOrd(p[0]) - alOrd(q[0])));
  // 예비특보 · 발효 예정 — 같은 이름 · 때끼리 묶는다(바다는 뺀다)
  const pk = new Map();
  for (const p of a.pending || []) {
    if (p.sea) continue;
    const later = p.kind === "later", t = alType(p.name);
    const when = later ? (/^\d{12}$/.test(p.tmef || "") ? `${+p.tmef.slice(6, 8)}일 ${p.tmef.slice(8, 10)}:${p.tmef.slice(10, 12)} 발효` : "발효 예정") : (p.when || "");
    const name = later ? p.name : `${p.name}${/특보$/.test(p.name) ? "" : " 예비특보"}`, k = `${name}|${when}`;
    const o = pk.get(k) || { t, name, when, sig: new Map() }; add(o.sig, p.sigun || p.reg || ""); pk.set(k, o);
  }
  M.pre = [...pk.values()].filter(o => o.sig.size);
  ALM = { a, n: SIGB.size, M };
  return M;
}
// 칸 목록 — { k: 종류 | "*"(겹쳐) | "pre" | "none" }
function alPanels(M = alModel()) {
  const ts = [...M.types.keys()];
  const pre = S.alpre && M.pre.length, over = S.alv === "over";
  const ps = over ? (ts.length || pre ? [{ k: "*" }] : []) : ts.map(k => ({ k }));
  if (pre && !over) ps.push({ k: "pre" });
  return ps.length ? ps : [{ k: "none" }];
}
function alBox() {
  let x0 = 1e9, x1 = -1e9, y0 = 1e9, y1 = -1e9;
  for (const b of SIGB.values()) if (b.land) { x0 = Math.min(x0, b.lx0); x1 = Math.max(x1, b.lx1); y0 = Math.min(y0, b.ly0); y1 = Math.max(y1, b.ly1); }
  return x1 > x0 ? { x0, x1, y0, y1 } : landBox();
}
// 시군 → 그 칸의 특보들 [{ t 종류, lv, part 일부 구역만 }](센 것 먼저, 같은 종류는 센 것 하나). pre 면 예비특보도(lv "pre")
function alPaint(M, k, pre = false) {
  const m = new Map(), put = (s, it) => { const l = m.get(s) || []; if (!l.some(o => o.t === it.t)) l.push(it); m.set(s, l); };
  if (k !== "pre") for (const [t, L] of M.types) if (k === "*" || k === t) for (const it of L) for (const [s, sub] of it.sig) put(s, { t, lv: it.lv, part: sub.length > 0 });
  if (k === "pre" || pre) for (const p of M.pre) for (const [s, sub] of p.sig) put(s, { t: p.t, lv: "pre", part: sub.length > 0 });
  for (const l of m.values()) l.sort((p, q) => LVR[q.lv] - LVR[p.lv] || alOrd(p.t) - alOrd(q.t));
  return m;
}
const ALF = { severe: .42, warn: .36, watch: .17, pre: .12 };          // 칠 짙기 — 이름이 읽히게 옅게(노란 바탕은 눈에 거슬린다)
function drawAlPanel(ap, W, H, M, k, top) {
  const cv = ap.querySelector("canvas"), dpr = devicePixelRatio || 1; cv.width = W * dpr; cv.height = H * dpr; cv.style.width = `${W}px`; cv.style.height = `${H}px`;
  const b = alBox(), v = boxView(b.x0, b.x1, b.y0, b.y1, W, H, top, 3, 3), x = cv.getContext("2d");
  x.setTransform(dpr * v.s, 0, 0, dpr * v.s, dpr * v.ox, dpr * v.oy);
  const P2 = alPaint(M, k, k === "*" && S.alpre);
  for (const [n, sb] of SIGB) {
    if (!sb.land) continue;
    x.fillStyle = "#1b2634"; x.fill(sb.land);
    const p = P2.get(n)?.[0]; if (!p) continue;
    x.globalAlpha = ALF[p.lv] * (p.part ? .5 : 1); x.fillStyle = LVC[p.lv]; x.fill(sb.land); x.globalAlpha = 1;
  }
  x.strokeStyle = "#5b6d82"; x.lineWidth = .8 / v.s; for (const sb of SIGB.values()) if (sb.land) x.stroke(sb.land);
  strokeZones(x, v.s, P2, true, W < 250 ? .75 : 1);
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  const fs = W < 250 ? 8.5 : 10.5;
  const names = [], one = k === "*" ? wholeOf(P2) : [];
  x.font = `600 ${fs}px system-ui, sans-serif`; x.textAlign = "center"; x.textBaseline = "middle"; x.lineJoin = "round";
  for (const L of LABELS) { const px = L.x * v.s + v.ox, py = L.y * v.s + v.oy;
    if (py > H - 4) continue;
    x.lineWidth = 3; x.strokeStyle = "#0d1520cc"; x.strokeText(L.n, px, py); x.fillStyle = P2.has(L.n) ? "#fff" : "#9fb2c6"; x.fillText(L.n, px, py);
    names.push({ n: L.n, x: px, y: py, hw: L.n.length * fs / 2, al: (P2.get(L.n) || []).filter(a => !one.some(o => o.t === a.t)), snow: "" }); }
  if (k !== "*") return;                                 // 한 종류 칸은 머리에 그림이 있다 — 이름 옆 그림은 겹쳐 보기만
  const host = ap.querySelector(".wxl");
  placeWx(host, W, H, names, floatBoxes(host).concat(names.map(n => ({ x0: n.x - n.hw, x1: n.x + n.hw, y0: n.y - 6, y1: n.y + 6 }))), 17, { at: "r", rows: one.map(a => ["경남 전역", a]) });
}
function alHead(M, p, big) {                                   // 짧게(오른쪽 위 제목과 안 겹치게). 몇째인지는 아래 점(adots)으로
  if (p.k === "none") return `<b>${alState()}</b>`;
  if (p.k === "pre") return `<b>${WX.ring("pre")}예비특보</b><span class="lvk">${[...new Set(M.pre.map(o => o.t))].map(t => `<span>${WX.badge(t)}${esc(t)}</span>`).join("")}</span>`;
  if (big) return `<b>${WX.badge(p.k)}${esc(p.k)}</b>`;   // 한 장이면 등급은 바로 밑 목록에 있다
  return `<b>${WX.badge(p.k)}${esc(p.k)}</b><span class="lvk">${(M.types.get(p.k) || []).map(it => `<span>${WX.ring(it.lv)}${LVN[it.lv]}</span>`).join("")}</span>`;
}
function drawAlv(dir) {
  const m = $("map"), box = $("alv"); if (!m || !box) return;
  const M = alModel(), all = alPanels(M), one = S.alv === "one";
  D.alI = ((D.alI || 0) % all.length + all.length) % all.length;
  const ps = one ? [all[D.alI]] : all, n = ps.length;
  const W = m.clientWidth, b = alBox(), asp = (b.y1 - b.y0) / (b.x1 - b.x0), maxH = innerHeight - 18 * 15 - 30;
  const T = 40;                                          // 맨 위 머리줄(제목 · 기간 · ⚙ · ☰)이 떠 있는 자리
  let cols = 1, w = W, h;
  if (n === 1) h = Math.min(maxH, Math.round(MAPTOP + W * asp + 6));
  else { cols = 2; w = Math.floor((W - 3) / 2); h = Math.round(w * asp) + 20; }
  const rows = Math.ceil(n / cols), info = n === 3;      // 셋이면 넷째 칸에 범례
  m.style.height = `${n === 1 ? h : T + rows * h + (rows - 1) * 3}px`;
  box.hidden = false;
  box.style.cssText = `padding-top:${n === 1 ? 0 : T}px;grid-template-columns:repeat(${cols},${w}px);grid-auto-rows:${h}px`;
  box.innerHTML = ps.map((p, i) => `<div class="ap${dir ? ` in-${dir}` : ""}" data-ap="${one ? D.alI : i}"><canvas></canvas>${p.k === "*" ? `<div class="wxl"></div><div class="lg v key">${wxKey(alPaint(M, "*", S.alpre), wholeOf(alPaint(M, "*")))}</div>` : `<div class="aph${n === 1 ? " big" : ""}">${alHead(M, p, n === 1)}</div>`}`
    + (p.k === "none" ? `<p class="anone"><span>${D.alerts ? D.alerts.err ? `특보를 못 받았습니다 — ${esc(D.alerts.err)}` : P.past ? "지난 기간은 특보를 보여 주지 않습니다" : alNone("지금 경남 육상 특보가 없습니다") : "불러오는 중…"}</span></p>` : "")
    + (one && all.length > 1 ? `<div class="adots">${all.map((_, j) => `<i${j === D.alI ? ' class="on"' : ""}></i>`).join("")}</div>` : "") + `</div>`).join("")
    + (info ? `<div class="ap ainf"><span>${WX.ring("warn")} 빨강 = 경보</span><span>${WX.ring("watch")} 노랑 점선 = 주의보</span><span>옅게 = 시군 일부(○○남부)</span><span>칸을 누르면 그 특보 하나씩</span></div>` : "");
  box.querySelectorAll(".ap[data-ap]").forEach((ap, i) => drawAlPanel(ap, w, h, M, ps[i].k, n === 1 ? MAPTOP + 22 : 18));
}
function alStep(d) {
  const n = alPanels().length; if (n < 2) return;
  D.alI = ((D.alI || 0) + d + n) % n;
  drawAlv(d > 0 ? "left" : "right"); renderDeck();
}
// 아래 칸 — 보기 단추 · 바다 특보 글자 줄 · 특보별 세부(종류 → 경보 · 주의보 → 시군, 일부 구역은 작게)
function renderAlDeck(dir) {
  const dk = $("dk"), M = alModel(), all = alPanels(M), one = S.alv === "one", cur = one ? all[D.alI % all.length]?.k : null;
  const mt = $("m-ttl"), bt = D.alerts?.base || "", ag = P.past ? "" : ago(bt);
  if (mt) mt.innerHTML = `<b>기상특보</b><small${ag ? ' style="color:#ff9b8f"' : ""}>${bt ? `${mdhm(bt)} 확인${ag}` : "기상청 특보"}</small>`;
  paintPos();
  const seg = [["split", "나눠"], ["over", "겹쳐"], ["one", "하나씩"]].map(([k, t]) => `<button data-alv="${k}" class="${S.alv === k ? "on" : ""}">${t}</button>`).join("");
  const sig = m => m.size === SIGB.size && [...m.values()].every(sub => !sub.length) ? "경남 전역" : [...m].map(([s, sub]) => `${esc(s)}${sub.length ? `<sup>${esc(sub.join("·"))}</sup>` : ""}`).join(" · ");
  const sea = M.sea.map(g => `<div class="asea">${WX.badge(g.name, g.lv)}<b style="color:${LVC[g.lv] || "#dbe5ef"}">${esc(g.name)}</b><span class="r">${esc((g.regions || []).join(" · "))}</span><span class="t">${esc(g.tmfc || "")}</span></div>`).join("");
  const cards = [...M.types].filter(([t]) => !one || cur === t || cur === "*").map(([t, L]) => `<div class="acd"><div class="ah">${WX.badge(t, L[0].lv)}<b>${esc(t)}</b><small>${new Set(L.flatMap(it => [...it.sig.keys()])).size}개 시군</small></div>`
    + L.map(it => `<div class="al1" style="--c:${LVC[it.lv]}"><div class="alh"><b>${LVN[it.lv]}</b><small>${it.tm ? `발표 ${esc(it.tm)}` : ""}</small></div><div class="als">${sig(it.sig)}</div></div>`).join("") + `</div>`).join("");
  const pre = M.pre.length && (!one || cur === "pre" || !S.alpre) ? `<div class="apre"><b>예비특보</b>${M.pre.map(o => `<div>${WX.badge(o.t, "pre")}<span>${esc(o.name)} <small>${esc(o.when)}</small> — ${sig(o.sig)}</span></div>`).join("")}</div>` : "";
  const none = !M.types.size && !M.sea.length && !M.pre.length ? `<p class="hint">${D.alerts ? D.alerts.err ? "특보를 못 받았습니다" : P.past ? "지난 기간은 특보를 보여 주지 않습니다" : alNone("지금 경남에 특보가 없습니다") : "불러오는 중…"}</p>` : "";
  dk.innerHTML = `<div class="dl alk${dir ? ` in-${dir}` : ""}"><div class="alb"><span class="sg">${seg}</span>`
    + `<button data-alpre class="pre${S.alpre ? " on" : ""}" aria-pressed="${S.alpre}">${S.alpre ? "☑" : "☐"} 예비특보${M.pre.length ? ` ${M.pre.length}` : ""}</button></div>${sea}${cards}${pre}${none}</div>`;
  const l = dk.firstChild; l.classList.toggle("scr", l.scrollHeight > l.clientHeight + 2);
  D.open = null; renderDp();
}
function bindDeck() {
  const d = $("deck"); if (!d) return;
  let p0 = null, swiped = false;
  d.addEventListener("pointerdown", e => { p0 = e.target.closest("#dp, [data-op], .alk.scr") ? null : [e.clientX, e.clientY]; swiped = false; });   // 넘치는 특보 목록은 스크롤(층은 지도를 밀어서)   // 펼침 안 · ▾ 는 밀기 아님
  d.addEventListener("pointercancel", () => { p0 = null; });
  d.addEventListener("pointerup", e => {
    if (!p0) return;
    const dx = e.clientX - p0[0], dy = e.clientY - p0[1]; p0 = null;
    if (Math.max(Math.abs(dx), Math.abs(dy)) < 35) return;
    swiped = true;
    if (Math.abs(dy) > Math.abs(dx)) {
      layerStep(dy < 0 ? 1 : -1);
    } else {
      const n = TIMES().length;                          // 좌우는 돈다 — 왼쪽 끝에서 한 번 더 밀면 오른쪽 끝으로
      if (n > 1) setView(S.mode, (D.ti + (dx < 0 ? 1 : -1) + n) % n, dx < 0 ? "left" : "right");
    }
  });
  d.addEventListener("click", e => {
    if (swiped) { swiped = false; return; }
    const av = e.target.closest("[data-alv]")?.dataset.alv;   // 특보 보기 — 나눠 · 겹쳐 · 하나씩
    if (av) { S.alv = av; D.alI = 0; save(); drawMap(); return renderDeck(); }
    if (e.target.closest("[data-alpre]")) { S.alpre = !S.alpre; D.alI = 0; save(); drawMap(); return renderDeck(); }
    const op = e.target.closest("[data-op]")?.dataset.op;
    if (op) { D.open = D.open === op ? null : op; D.stn = null; return renderDp(); }
    if (e.target.closest("[data-dpx]")) { D.open = null; return renderDp(); }
    const stn = e.target.closest("#dp [data-stn]")?.dataset.stn;
    if (stn) { e.stopPropagation(); D.stn = stn; return renderDp(); }
    if (e.target.closest("#dp")) return;
    const r = e.target.closest("[data-rs]");
    if (r && !V?.sel && SIGB.has(r.dataset.rs)) zoomSig(r.dataset.rs);
  });
}
// PC 로 볼 때 — 방향 글쇠도
addEventListener("keydown", e => {
  if (e.target.closest?.("input, select, textarea") || document.querySelector(".page.on, .sheet.on")) return;
  const k = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] }[e.key]; if (!k) return;
  e.preventDefault();
  if (k[0]) layerStep(k[0]);
  else if (S.mode === "al") { if (S.alv === "one") alStep(k[1]); }
  else { const n = TIMES().length; if (n > 1) setView(S.mode, (D.ti + k[1] + n) % n, k[1] > 0 ? "left" : "right"); }
});
function paint() {
  paintHead();
  const sy = $("scroll").scrollTop;
  $("body").innerHTML = mapHtml() + deckHtml();          // 한 화면 — 지도 + 순위 칸
  // 2분마다 새로 받아도 보던 자리(확대 · 고른 시군)는 그대로 — 지도 크기가 같을 때만
  const keep = V; V = null; bindMap();
  const m = $("map");
  if (keep && m && keep.W === m.clientWidth && keep.H === m.clientHeight) V = keep;
  drawMap();
  bindDeck(); renderDeck();
  $("scroll").scrollTop = sy;
}

/* 차트 누름 — 시군 펼침 · 지점 고르기 · 토글 */
$("body").addEventListener("click", e => {
  // 시군별 60분 · 15분 기준 ⇄
  if (e.target.closest("[data-nb]")) {
    S.nb = NBN[nbNow()]; save();
    if (nbNow() !== "grid" && !D.mn) loadMinute().then(() => paintPart("now"));
    return paintPart("now");
  }
  const t = e.target.closest("[data-t]");
  if (t) {
    const k = t.dataset.t;
    if (k === "sort") S.sort = "관제순"; else if (k === "sortm") S.sort = "많은 순"; else S[k] = !S[k];
    save(); return paintPart("chart");
  }
  const st = e.target.closest("[data-stn]");
  if (st) { D.stn = st.dataset.stn; return paintPart("chart"); }
  const sg = e.target.closest("[data-sg]");
  if (sg) { D.open = D.open === sg.dataset.sg ? null : sg.dataset.sg; D.stn = null; paintPart("chart"); }
});
$("chips").addEventListener("click", e => {
  const c = e.target.closest("[data-c]")?.dataset.c;
  if (c === "period") periodSheet();
  if (c === "live") { P.past = false; loadAll(); }
  // ⚠ 특보 — 비 층 위 시군 테두리 켬/끔
  if (c === "al") { S.al = !S.al; save(); paintHead(); if (S.al && !D.alerts && !P.past) loadAlerts().then(drawMap); drawMap(); }
});

/* ── 시트 · 서랍 · 보고서 페이지 ── */
const sheet = $("sheet"), dim = $("dim"), drawer = $("drawer");
function openSheet(html) { sheet.innerHTML = `<button class="x" data-x>닫기 ✕</button>` + html; sheet.classList.add("on"); dim.classList.add("on"); }
function closeAll() { sheet.classList.remove("on"); drawer.classList.remove("on"); dim.classList.remove("on"); }
dim.onclick = closeAll;
sheet.addEventListener("click", e => { if (e.target.closest("[data-x]")) closeAll(); });

function periodSheet() {
  const now = new Date(), to = P.to || new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours());
  const from = P.from || new Date(+to - 12 * HOUR);
  const loc = d => `${d.getFullYear()}-${p2(d.getMonth() + 1)}-${p2(d.getDate())}T${p2(d.getHours())}:00`;
  let past = P.past;
  const draw = () => openSheet(`<h3>날짜 · 기간</h3>
    <div class="seg"><button data-pm="0" class="${past ? "" : "on"}">실황</button><button data-pm="1" class="${past ? "on" : ""}">지난 때</button></div>
    ${past ? `<div class="row2"><div><label>시작</label><input type="datetime-local" step="3600" id="pf" value="${loc(from)}"></div><div><label>끝</label><input type="datetime-local" step="3600" id="pt" value="${loc(to)}"></div></div>
      <div class="seg" style="margin-top:8px">${[6, 12, 24, 48].map(h => `<button data-ph="${h}">끝에서 ${h}시간</button>`).join("")}</div>
      <p class="hint">정시 단위 · 한 번에 192시간(8일)까지 · 지도 누적은 48시간까지(60분 격자 합, 사흘 안)</p>`
      : `<label>기간</label><div class="seg">${[1, 3, 6, 12, 24, 48].map(h => `<button data-h="${h}" class="${P.H === h ? "on" : ""}">${h}시간</button>`).join("")}<button data-h="today" class="${P.H === "today" ? "on" : ""}">오늘 0시부터</button></div>`}
    <button class="btn" id="p-ok">보기</button>`);
  draw();
  sheet.onclick = e => {
    if (e.target.closest("[data-x]")) return closeAll();
    const pm = e.target.closest("[data-pm]"); if (pm) { past = pm.dataset.pm === "1"; return draw(); }
    const h = e.target.closest("[data-h]"); if (h) { sheet.querySelectorAll("[data-h]").forEach(b => b.classList.toggle("on", b === h)); sheet.dataset.h = h.dataset.h; return; }
    const ph = e.target.closest("[data-ph]"); if (ph) { const t = new Date($("pt").value); $("pf").value = loc(new Date(+t - ph.dataset.ph * HOUR)); return; }
    if (e.target.id === "p-ok") {
      if (past) {
        const f = new Date($("pf").value), t = new Date($("pt").value);
        f.setMinutes(0, 0, 0); t.setMinutes(0, 0, 0);
        const H = Math.round((t - f) / HOUR);
        if (!(H >= 1)) return toast("끝이 시작보다 늦어야 합니다");
        if (H > 192) return toast("한 번에 192시간(8일)까지입니다");
        if (t > now) return toast("끝이 지금보다 늦습니다 — 실황을 고르세요");
        Object.assign(P, { past: true, from: f, to: t });
      } else {
        const hv = sheet.dataset.h || P.H;
        P.past = false; P.H = hv === "today" ? "today" : +hv;
        S.H = P.H; save();
      }
      delete sheet.dataset.h; closeAll(); loadAll();
    }
  };
}

function setSheet() {
  const seg = (k, opts) => `<div class="seg">${opts.map(([v, t]) => `<button data-${k}="${v}" class="${String(S[k]) === String(v) ? "on" : ""}">${t}</button>`).join("")}</div>`;
  const draw = () => openSheet(`<h3>화면 구성</h3>
    <label>지도 색(범례를 눌러도 바뀐다)</label>${seg("pal", [["mono", "단색"], ["multi", "여러 색"]])}
    <label>누적에 예측 6시간</label>${seg("fc", [[true, "보이기"], [false, "감추기"]])}
    <label>특보 그림 · 테두리(비 지도 위에)</label>${seg("al", [[true, "켬"], [false, "끔"]])}
    <p class="hint">이름 옆 그림에 테두리가 있으면 특보(노랑 = 주의보 · 빨강 = 경보), 없으면 지금 내리는 눈입니다.</p>
    <p class="hint">아래 순위 칸을 위아래로 밀면 층(누적 · 60분 · 15분 · 특보), 좌우로 밀면 때(오늘 · 내일 · 앞으로 몇 시간)가 바뀝니다. 이 휴대폰에만 저장됩니다.</p>
    <button class="btn" data-x>닫기</button>`);
  draw();
  sheet.onclick = e => {
    if (e.target.closest("[data-x]")) { closeAll(); drawMap(); return renderDeck(); }
    const d = e.target.dataset;
    if (d.pal) { S.pal = d.pal; COLS = PALS[S.pal]; OFF = null; }
    else if (d.fc) S.fc = d.fc === "true";
    else if (d.al) { S.al = d.al === "true"; paintHead(); }
    else return;
    save(); draw(); drawMap(); renderDeck();
  };
}
$("b-set").onclick = setSheet;
// 내려서 지도가 위로 지나가면 떠 있던 머리줄을 띠로(칩 · 단추가 칸 글자를 가리지 않게)
$("scroll").addEventListener("scroll", () => {
  const m = $("map"), on = !!m && $("scroll").scrollTop > m.offsetHeight - TOPH() - 20;
  $("app").classList.toggle("scrolled", on);
}, { passive: true });
$("b-menu").onclick = () => { drawer.classList.add("on"); dim.classList.add("on"); recentDraw(); };
drawer.addEventListener("click", e => {
  const g = e.target.closest("[data-go]")?.dataset.go, rid = e.target.closest("[data-rid]")?.dataset.rid;
  if (rid) { closeAll(); openRepPage(); return repDet(rid); }
  if (!g) return;
  closeAll();
  if (g === "rep") openRepPage();
  else if (g === "period") periodSheet();
  else if (g === "set") setSheet();
  else if (g === "reload") loadAll();
  else if (g === "pc") location.href = "/?desktop=1";
});
// 왼쪽 끝에서 오른쪽으로 밀면 서랍, 서랍을 왼쪽으로 밀면 닫힘
{
  let sx = null;
  $("edge").addEventListener("touchstart", e => { sx = e.touches[0].clientX; }, { passive: true });
  $("edge").addEventListener("touchmove", e => { if (sx != null && e.touches[0].clientX - sx > 40) { sx = null; $("b-menu").onclick(); } }, { passive: true });
  let dx = null;
  drawer.addEventListener("touchstart", e => { dx = e.touches[0].clientX; }, { passive: true });
  drawer.addEventListener("touchmove", e => { if (dx != null && dx - e.touches[0].clientX > 50) { dx = null; closeAll(); } }, { passive: true });
}

/* 보고서 페이지 — 찾기 · 즐겨찾기 · 묶음. 누르면 기준 일시 → 바로 만들기(한글 받기) 또는 보고서 앱 */
const REP = { d: null, err: "" };
const lsArr = k => { try { return JSON.parse(localStorage.getItem(k) || "[]"); } catch { return []; } };
const lsSet = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch {} };
async function loadRep() {
  try { REP.d = await getJson("/api/reports"); REP.err = ""; } catch (e) { REP.err = e.message; }
  $("rep-n").textContent = REP.d ? `${REP.d.reports.length}종` : "";
}
function openRepPage() {
  $("rpage").classList.add("on");
  if (!REP.d) loadRep().then(repList); else repList();
}
$("r-back").onclick = () => $("rpage").classList.remove("on");
$("r-q").oninput = repList;
const repName = r => r.name || r.id;
function repList() {
  const el = $("r-list");
  if (!REP.d) { el.innerHTML = `<p class="err">${esc(REP.err || "불러오는 중…")}</p>`; return; }
  const q = $("r-q").value.trim(), fav = lsArr("gn-m-fav");
  const list = REP.d.reports.filter(r => !q || repName(r).includes(q) || (r.desc || "").includes(q));
  const groups = [...(REP.d.groups || [])];
  for (const r of list) { const g = r.group || r.home || "기타"; if (!groups.includes(g)) groups.push(g); }
  const card = r => `<div class="rcd" data-r="${esc(r.id)}"><span>${esc(repName(r))}</span><button class="star${fav.includes(r.id) ? " on" : ""}" data-star="${esc(r.id)}" aria-label="즐겨찾기">★</button><i>›</i></div>`;
  const favs = list.filter(r => fav.includes(r.id));
  el.innerHTML = (favs.length ? `<div class="grp">★ 즐겨찾기</div><div class="rg">${favs.map(card).join("")}</div>` : "")
    + groups.map(g => { const a = list.filter(r => (r.group || r.home || "기타") === g); return a.length ? `<div class="grp">${esc(g)}</div><div class="rg">${a.map(card).join("")}</div>` : ""; }).join("")
    || `<p class="hint">「${esc(q)}」 보고서가 없습니다</p>`;
}
$("r-list").addEventListener("click", e => {
  const s = e.target.closest("[data-star]");
  if (s) { const id = s.dataset.star, f = lsArr("gn-m-fav"); lsSet("gn-m-fav", f.includes(id) ? f.filter(x => x !== id) : [...f, id]); return repList(); }
  const c = e.target.closest("[data-r]"); if (c) repDet(c.dataset.r);
});
function recentDraw() {
  const rc = lsArr("gn-m-recent").slice(0, 3), by = new Map((REP.d?.reports || []).map(r => [r.id, r]));
  $("rep-recent").innerHTML = rc.filter(id => by.has(id)).map(id => `<a class="rc" data-rid="${esc(id)}">최근 · ${esc(repName(by.get(id)))}</a>`).join("");
}
/* 보고서 페이지 — 위 작은 견본(옆으로 넘김, 누르면 크게) · 기준 일시 · 옵션(접힘, PC 지도 화면과 같은 기억 'gn-rep') · 아래 [만들기 → 받기] */
const repPref = () => { try { return JSON.parse(localStorage.getItem("gn-rep") || "{}"); } catch { return {}; } };
const repVals = r => ({ ...Object.fromEntries((r.opts || []).map(o => [o.key, o.default])), ...(repPref().opts?.[r.id] || {}) });
const repDt = v => (v && String(v).length >= 12 ? `${v.slice(0, 4)}-${v.slice(4, 6)}-${v.slice(6, 8)}T${v.slice(8, 10)}:${v.slice(10, 12)}` : "");
const nowDt = () => { const n = new Date(); return `${n.getFullYear()}-${p2(n.getMonth() + 1)}-${p2(n.getDate())}T${hm(n)}`; };
function mField(o, v) {
  const k = o.kind, key = esc(o.key), lab = esc(o.label || o.key);
  if (k === "bool") return `<label class="ck"><input type="checkbox" data-k="${key}"${v ? " checked" : ""}> ${lab}</label>`;
  if (k === "multi") return `<fieldset><legend>${lab}</legend>${(o.values || []).map(([x, t]) => `<label><input type="checkbox" data-k="${key}" value="${esc(x)}"${(v || []).includes(x) ? " checked" : ""}> ${esc(t)}</label>`).join("")}</fieldset>`;
  const inp = k === "choice" ? `<select data-k="${key}">${(o.values || []).map(([x, t]) => `<option value="${esc(x)}"${x === v ? " selected" : ""}>${esc(t)}</option>`).join("")}</select>`
    : k === "int" ? `<input data-k="${key}" type="number" inputmode="numeric" min="${o.min}" max="${o.max}" step="1" value="${esc(String(v ?? ""))}">`
    : k === "datetime" ? `<input data-k="${key}" type="datetime-local" value="${esc(repDt(v) || (o.key === "tm" ? nowDt() : ""))}">`
    : `<input data-k="${key}" type="text" maxlength="${o.max || 60}" value="${esc(v ?? "")}">`;
  return `<label>${lab}${k === "int" ? ` <span class="hint">${o.min}~${o.max}</span>` : ""}</label>${inp}`;
}
function mRead(r) {
  const box = $("rd-body"), out = {};
  for (const o of r.opts || []) {
    const q = `[data-k="${CSS.escape(o.key)}"]`;
    if (o.kind === "multi") { out[o.key] = [...box.querySelectorAll(q + ":checked")].map(x => x.value); if (!out[o.key].length) throw new Error(`${o.label} — 하나 이상 골라 주세요`); continue; }
    const el = box.querySelector(q); if (!el) continue;
    if (o.kind === "bool") out[o.key] = el.checked;
    else if (o.kind === "int") { const n = Number(el.value); if (!Number.isInteger(n) || n < o.min || n > o.max) throw new Error(`${o.label} — ${o.min}~${o.max} 사이로`); out[o.key] = n; }
    else if (o.kind === "datetime") out[o.key] = el.value.replace(/\D/g, "").slice(0, 12);
    else out[o.key] = el.value.trim();
  }
  return out;
}
let RDID = null;
function repDet(id) {
  const r = REP.d?.reports.find(x => x.id === id); if (!r) return;
  RDID = id;
  lsSet("gn-m-recent", [id, ...lsArr("gn-m-recent").filter(x => x !== id)].slice(0, 5));
  const sp = r.spl, quick = !r.compose && !r.brief && !r.broken, v = repVals(r), opts = r.opts || [];
  const big = u => `<a href="${u}" target="_blank" rel="noopener"><img src="${u}" alt="" loading="lazy"></a>`;
  const pics = sp?.pages ? Array.from({ length: Math.min(sp.pages, 6) }, (_, i) => big(`/api/reports/sample/${encodeURIComponent(id)}/${i + 1}.png`))
    : sp && /^(png|gif|jpg)$/.test(sp.ext) ? [big(`/api/reports/sample/${encodeURIComponent(id)}`)]
    : r.thumb ? [big(`/img/reports/${encodeURIComponent(id)}.png`)] : [];
  const top = opts.filter(o => o.kind === "datetime"), rest = opts.filter(o => o.kind !== "datetime");
  $("rd-t").textContent = repName(r);
  $("rd-body").innerHTML = `<div class="rpv">${pics.join("") || `<div class="none">견본 그림이 없습니다</div>`}</div>
    <p class="hint">${pics.length ? `견본${sp?.case ? ` — ${esc(sp.case)}` : ""} · 누르면 크게` : ""}</p>
    ${r.desc ? `<p style="font-size:13.5px;margin:6px 0 0;color:var(--sub)">${esc(r.desc)}</p>` : ""}
    ${quick ? top.map(o => mField(o, v[o.key])).join("")
      + (rest.length ? `<details><summary>옵션 ${rest.length}개 <span class="hint">— 안 열면 지난번(또는 기본) 값</span></summary>${rest.map(o => mField(o, v[o.key])).join("")}</details>` : "")
      : `<p class="hint" style="margin-top:12px;font-size:13px">${r.broken ? "지금 만들 수 없는 보고서입니다." : "작성 내용(문구 고르기 등)이 필요한 보고서라 PC 보고서 앱에서 만듭니다."}</p>`}`;
  $("rd-foot").innerHTML = quick ? `<button class="btn" id="rd-run">만들기 → 한글 받기</button><p class="hint" id="rd-st">보통 1분 안팎 · 받은 파일은 휴대폰 '다운로드'에</p>`
    : `<button class="btn sub" id="rd-app">보고서 앱에서 열기</button>`;
  $("rdet").classList.add("on");
}
$("rd-back").onclick = () => $("rdet").classList.remove("on");
$("rd-foot").addEventListener("click", async e => {
  if (e.target.id === "rd-app") { location.href = "/rep/ui/index.html"; return; }
  if (e.target.id !== "rd-run") return;
  const id = RDID, r = REP.d?.reports.find(x => x.id === id); if (!r) return;
  const b = e.target, st = $("rd-st"), t0 = Date.now();
  let vals; try { vals = mRead(r); } catch (er) { st.textContent = er.message; st.style.color = "var(--warn)"; return; }
  st.style.color = "";
  try { const p = repPref(); localStorage.setItem("gn-rep", JSON.stringify({ ...p, opts: { ...(p.opts || {}), [id]: vals } })); } catch {}
  const same = (a, c) => JSON.stringify(a ?? "") === JSON.stringify(c ?? "");
  const opts = Object.fromEntries((r.opts || []).filter(o => o.key === "tm" ? vals.tm : !same(vals[o.key], o.default)).map(o => [o.key, vals[o.key]]));
  b.disabled = true;
  const tick = setInterval(() => { b.textContent = `만드는 중… ${Math.round((Date.now() - t0) / 1000)}초`; }, 1000);
  try {
    const res = await fetch("/api/reports/run", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id, opts, tg: false, dl: true }) });
    if (!res.ok) throw new Error((await res.json().catch(() => ({}))).detail || `오류 ${res.status}`);
    const blob = await res.blob(), cd = res.headers.get("Content-Disposition") || "";
    const m = /filename\*=UTF-8''([^;]+)/i.exec(cd) || /filename="?([^";]+)"?/i.exec(cd);
    const name = m ? decodeURIComponent(m[1]) : `${id}.hwp`, a = document.createElement("a");
    a.href = URL.createObjectURL(blob); a.download = name; document.body.append(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 60000);
    st.textContent = `받았습니다 — ${name}`;
  } catch (err) { st.textContent = `만들지 못했습니다 — ${err.message}`; st.style.color = "var(--warn)"; }
  clearInterval(tick); b.disabled = false; b.textContent = "만들기 → 한글 받기";
});

/* ── 시작 ── */
async function boot() {
  try {
    [META, TOPO, GEO] = await Promise.all([getJson("/api/grid/meta"), getJson("/api/grid/geo/gyeongnam.topo.json"), getJson("/api/grid/geo/grids.json")]);
    MSIG = new Uint8Array(await (await fetch("/api/grid/geo/mask_sigun.u8.gz")).arrayBuffer());
  } catch (e) { $("body").innerHTML = `<div class="card"><p class="err">시작하지 못했습니다 — ${esc(e.message)}</p><p><a href="/login.html?next=%2Fm.html" style="color:var(--acc)">로그인</a></p></div>`; return; }
  HB = GEO.hr.bbox;
  for (const s of GEO.sigun) SIGID.set(s.id, s.name);
  buildGeo();
  paint();
  loadAll();
  // ?rep — 보고서 목록으로, ?rep=<id> — 그 보고서 페이지로 바로
  const rq = new URLSearchParams(location.search).get("rep");
  loadRep().then(() => { if (rq !== null) { openRepPage(); if (rq) repDet(rq); } });
  // 실황이면 2분마다(화면이 보일 때만)
  setInterval(() => { if (!P.past && !document.hidden && !sheet.classList.contains("on")) loadAll(); }, 120e3);
  WX.pulse("m-wx", "alv", "dk");                       // 특보 그림은 5초마다 한 번 움직인다(PC 와 같다)
  addEventListener("resize", () => { V = null; drawMap(); });
}
boot();
