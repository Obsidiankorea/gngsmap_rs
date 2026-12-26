"use strict";
/* ── 눈 · 적설 — 기상청 적설관측(경남 55곳 남짓, /api/snow · 10분마다 수집) ──
   레이어 '눈 · 적설': 강수량은 비든 눈이든 같은 색 · 같은 눈금(눈은 녹은 물 ㎜라 기준이 같다)이다. 지금 눈이 오는 시군은 이름 옆에 눈 내리는 구름(비/눈이면 눈송이 + 빗방울, 05 drawMarks),
   눈이 오는 땅(동네예보 실황 강수형태)에는 옅은 점무늬를 얹는다. ⚠️ 예전에는 눈은 노랑 면 · 비/눈은 청록 면에 자기 눈금을 따로 뒀다 — 같은 양인데 색도 자도 달랐고, 노랑이 주의보와 겹쳤다(12-26 뺌) ·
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
const snowTxt = v => (v >= 10 ? v.toFixed(0) : v.toFixed(1)).replace(/\.0$/, "");
const SNOW_ST = [0.5, 1, 3, 5, 10, 20, 30];                       // 적설 시군 테두리 색 — cm(대설 기준 5 · 20 · 산지 30 을 끊는다)
const SNOW_COL = ["#F5EEFC", "#E2CFF7", "#CDA9F0", "#B57FE6", "#9A55D6", "#7C33BC", "#5A1A94"];   // 보라 — 비 파랑과 갈리게
const snowCol = v => { let c = null; SNOW_ST.forEach((t, i) => { if (v >= t) c = SNOW_COL[i]; }); return c; };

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
const snowPaintRow = () => `<div class="ly-it sub ly-snp${OV.has("snow") ? "" : " off"}"><span></span><b>점무늬</b><span class="seg">${[["grid", "격자", "기상청 강수형태 5km 칸 그대로"], ["emd", "읍면동 전체", "읍면동마다 대표 칸 하나로 통째로"]]
  .map(([v, l, t]) => `<button type="button" data-snp="${v}" aria-pressed="${SNOW_PAINT === v}" title="${t}"${OV.has("snow") ? "" : " disabled"}>${l}</button>`).join("")}</span></div>`;
/* 500m 칸마다 0 없음 · 1 = 눈 · 2 = 비/눈 — 5km 칸 값(ptg)으로. 경남 땅만. 눈 층이 꺼졌거나 눈이 없으면 null */
let PTYM = null;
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
  if (SNOW.active && !SNOW_OFF && !OV.has("snow")) OV.add("snow");   // 눈 · 대설특보 — 저절로 켠다(설정에는 남기지 않는다)
  renderLayers(); drawSnow(); buildLegend(); glLate(); modeIcon(); drawLabels();
  if (CARDS && !CARDS.err) renderCards();
}
setInterval(loadSnow, 300e3);

function drawSnow() {
  const g = $("wsnow");
  if (!g) return;
  if (!snowOn() || !V || !V.s) { SNBOX = []; g.innerHTML = $("wsnc").innerHTML = ""; drawMarks(); drawSnowMsg(); if (SNOW_ROT_T) { clearInterval(SNOW_ROT_T); SNOW_ROT_T = null; SNOW_CI = 0; } return; }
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
  const fallArea = [...dots].map(([key, d]) => { const [k, dm] = key.split("|"); return `<path class="sna${dm}" fill="url(#snp-${k})" d="${d}"/>`; }).join("");
  const tile = (id, x) => `<pattern id="snp-${id}" width="26" height="26" patternUnits="userSpaceOnUse" patternTransform="scale(${Math.max(0.8, V.u / 3.74).toFixed(3)})">${x}</pattern>`;
  // 쌓인 눈 — 시군 안쪽으로만 두른다(제 모양으로 잘라 이웃 시군 색과 겹치지 않게). 면을 덮지 않아 비 색이 그대로 보인다
  const bw = Math.max(4, Math.min(9, V.u * 0.75));
  let defs = !fallArea ? "" : tile("snow", `<circle cx="5" cy="6" r="1.5"/><circle cx="18" cy="13" r="1.2"/><circle cx="8" cy="20" r="1.2"/>`)
    + tile("mix", `<circle cx="6" cy="7" r="1.4"/><path d="M20 12l-2.5 7"/>`);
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
    const f = Math.max(10, FSN * 0.46), txt = `${+c.h}시~ ${c.k === "snow" ? "눈" : "비/눈"}`, w = txt.length * f * 0.66 + f * 1.3, h = f * 1.55;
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
  g.innerHTML = (defs ? `<defs>${defs}</defs>` : "") + fallArea + areas;
  $("wsnc").innerHTML = chips + marks;                    // 딱지는 관측점 · 최대 라벨 위 층(#labels 다음)에 — 점 · 마름모가 글자를 가리지 않게
  snowList(); snowHl(SNOW_HL); drawMarks(); drawSnowMsg();
}
/* 범례 옆 — 적설을 켰으면 시군 테두리 깊이 색 · 적설 표(많이 쌓인 곳부터, 산지는 ▲) · 관측 시각 */
function snowLegend() {
  if (!snowOnly()) return "";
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
/* 줄 이름 뒤 · 범례의 작은 구름 — 지금 눈 · 비/눈 */
const snowDot = k => `<i class="sfd" title="지금 ${k === "snow" ? "눈" : "비/눈"}">${WX.badge(k === "snow" ? "지금눈" : "지금눈비")}</i>`;
/* 강수 누적 줄의 적설 칩 — 그 시군에 쌓인 눈(cm, 산지 뺀 최대). 비만 오는 시군은 없다 */
function snowChip(sig) {
  const s = snowOn() && SNOW.siguns?.[sig];
  return s && s.sd > 0 ? `<em class="snc" title="${escH(`${sig} 적설 ${snowTxt(s.sd)}cm(${s.stn})${s.d3 > 0 ? ` · 3시간 동안 ${snowTxt(s.d3)}cm 쌓임` : ""}${s.d24 > 0 ? ` · 24시간 ${snowTxt(s.d24)}cm` : ""}`)}">❄${snowTxt(s.sd)}</em>` : "";
}

/* ── 쌓인 눈 목록(지도 위쪽 가로 줄) · 눌러서 가운데 전체 표 ──
   목록 칸 = 시군 / 지점 / 적설(cm) / 3시간 증가 — 세로 3줄이라 한 줄에 많이 들어간다. 쌓인 눈 많은 순. 스크롤 막대는 숨기고 휠 · 끌기로 민다. */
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
  for (const g of $("wsnc")?.querySelectorAll(".snp:not(.z)") || []) {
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
