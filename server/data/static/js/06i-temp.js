"use strict";
/* ── 기온 층(E) — 호우 화면에서 시군 기온을 가늠하게 ─────────────────────────────
   지도: 시군명을 그 시군 평균 기온 색으로, 이름 아래에 막대(그 시군 최저 ~ 최고 지점, 흰 금 = 평균)와 평균 기온(사용자 27-01-01 시안 B). 최저 · 최고 숫자는 왼쪽 목록에 다 있어 옵션(양옆 작은 글자).
   왼쪽: 마우스가 3초 쉬면 아이콘 자리에 시군별 목록(평균 · 최저 · 최고)과 온도 범례. 차례는 관제순 · 평균 오름 · 내림. 움직이면 사라지고 아이콘이 나온다.
   자료는 /api/temp(기상청 AWS 정시, 48시간). 내부망 PC 에서는 스방 시군 현재기온(src "bangjae") — 시군마다 한 값이라 '평균' 자리가 그 시각 기온, 막대는 그날 0시부터의 최저 ~ 최고.
   스방 기온이 비면 기상청 값이 오고, 내부망이면 어느 자료인지 목록 머리에 적는다. 재생하면 그 시각 것으로. 막대의 자는 열여덟 시군이 같다(그 시각 가장 낮은 값 ~ 가장 높은 값).
   폭염 · 겨울 화면의 기온은 06c · 06g. 고르는 곳은 레이어 메뉴, 이 화면(브라우저)에만 기억 */
/* TP_NAME 0 그대로 · 1 평균 · 2 최저 · 평균 · 최고 / TP_SORT gn 관제순 · up 낮은 것부터 · down 높은 것부터(안 골랐으면 추운 철 up, 더운 철 down) */
let TP = null, TP_NAME = 1, TP_LIST = true, TP_SORT = "";
try { TP_NAME = +(localStorage.getItem("gn-temp-name") ?? 1); TP_LIST = localStorage.getItem("gn-temp-list") !== "0"; TP_SORT = localStorage.getItem("gn-temp-sort") || ""; } catch {}
const tpBj = () => TP?.src === "bangjae", tpAv = () => (tpBj() ? "지금" : "평균");
const tpSrc = () => (tpBj() ? ["스방", "스방 시군 현재기온 — 최저 · 최고는 오늘 0시부터"] : BJ?.on ? ["기상청", "스방 기온이 비어 있어 기상청 AWS 값입니다 — 최저 · 최고는 그 시군에서 가장 낮은 · 높은 지점"] : ["", ""]);
const tpOn = () => !HEAT && !CASE && OV.has("temp");
/* 온도 → 색. 글자에 쓰므로 밝기가 비슷하다. 영하 보라 · 파랑, 0도 언저리 청록, 더우면 주황 · 빨강 — 날마다 같은 자 */
const TP_RAMP = [[-13, "#D58BFF"], [-9, "#A98BFF"], [-6, "#7C93FF"], [-4, "#4FA6FF"], [-2.5, "#37C6FF"], [-1, "#3FE0D2"], [1, "#66E39A"], [6, "#A6E37A"], [13, "#DDE07A"], [20, "#FFC66B"], [27, "#FF9A5C"], [31, "#FF7350"], [34, "#FF4F62"], [37, "#F0489A"]]
  .map(([t, c]) => [t, [1, 3, 5].map(i => parseInt(c.slice(i, i + 2), 16))]);
function tpCol(v) {
  const i = TP_RAMP.findIndex(r => v <= r[0]), [t1, b] = TP_RAMP[i < 0 ? TP_RAMP.length - 1 : i], [t0, a] = TP_RAMP[Math.max(0, i < 0 ? TP_RAMP.length - 1 : i - 1)], f = t1 > t0 ? Math.max(0, (v - t0) / (t1 - t0)) : 0;
  return wdMix(`rgb(${a.map((x, j) => Math.round(x + (b[j] - x) * f)).join(" ")})`);
}
const tpTxt = v => v.toFixed(1).replace(/^-(?=0\.0$)/, "").replace("-", "−");
async function loadTemp() {
  let j;
  try { j = await getJson("/api/temp"); } catch (e) { j = { err: e.message, tms: [], rows: [] }; }
  if (j.err && TP?.tms?.length) return;                     // 한 번 못 받았으면 앞의 것 — 묵으면 tpNow 가 가른다
  TP = { ...j, at: j.tms.map(t => tOf(t.replace(/\D/g, ""))) };
}
/* 지도가 보는 시각의 값 — { tm, old, rows: [[시군, [최저, 평균, 최고, 최저 지점, 최고 지점, 지점 수]]…], lo, hi }. 지금 · 예측을 보면 가장 새 정시. 없으면 null */
function tpNow() {
  if (!tpOn() || !TP?.tms?.length) return null;
  const h = headT(), live = h == null || !FLOW || h >= FLOW.tn, i = live ? TP.tms.length - 1 : TP.at.filter(t => t <= h).length - 1;
  if (i < 0) return null;
  const rows = TP.rows.map(r => [r.sigun, r.v[i]]).filter(r => r[1]);
  if (!rows.length) return null;
  const lo = Math.floor(Math.min(...rows.map(r => r[1][0]))), hi = Math.ceil(Math.max(...rows.map(r => r[1][2])));
  return { i, at: live ? dataAt(TP.tms[i], 130) : { old: false, t: hm(TP.tms[i].replace(/\D/g, "")) }, rows, lo, hi: Math.max(hi, lo + 5) };
}
const tpPx = () => $("tempg")?.ownerSVGElement?.getScreenCTM()?.a || 1;      // 지도 1 = 화면 몇 px
const tpFs = () => Math.min(FSN * 0.8, Math.max(9.5 / tpPx(), FSN * 0.46));    // 평균 숫자 — 작은 화면에서도 읽히게
const tpX = (N, v) => (v - N.lo) / (N.hi - N.lo);
/* 숫자 셋의 자리 — 평균을 가운데 두고 최저는 왼쪽, 최고는 오른쪽으로 물려서 서로 겹치지 않는다. 지점이 하나거나 값이 다 같으면 평균만.
   { fs, f2: 글자 크기, a: 평균 반폭, h: 전체 반폭, l · r: 최저 · 최고 글자(없으면 "") } */
function tpNum([lo, av, hi], one) {
  const fs = tpFs(), f2 = Math.min(fs, Math.max(8.4 / tpPx(), fs * 0.8)), wd = (t, f) => t.length * f * 0.6, two = TP_NAME === 2 && !one && hi > lo, l = two ? tpTxt(lo) : "", r = two ? tpTxt(hi) : "";
  const a = wd(tpTxt(av), fs) / 2 + fs * 0.32;
  return { fs, f2, a, l, r, h: a + Math.max(wd(l, f2), wd(r, f2)) };
}
/* 시군마다 { p, r: 값, n: 숫자 자리 } — 옆 시군 숫자와 닿으면(작은 화면) 둘 다 평균만 */
function tpNums(N) {
  const l = N.rows.map(([s, r]) => ({ p: FEAT.find(t => t.properties.sigun === s)?.properties, r, n: tpNum(r) })).filter(e => e.p), one = new Set();
  l.forEach((a, i) => l.slice(i + 1).forEach(b => {
    if (Math.abs(V.toY(a.p.ly) - V.toY(b.p.ly)) < a.n.fs * 1.2 && Math.abs(V.toX(a.p.lx) - V.toX(b.p.lx)) < a.n.h + b.n.h + a.n.fs * 0.3) one.add(a).add(b);
  }));
  for (const e of one) e.n = tpNum(e.r, true);
  return l;
}
/* 시군명 아래 그림이 차지하는 자리 — 강수 값 · 특보 그림이 비킨다(06c tempBoxes) */
const tpBoxes = () => !TP_NAME || !tpNow() ? [] : tpNums(tpNow()).map(({ p, n }) => {
  const x = V.toX(p.lx), y = V.toY(p.ly), f = FSN, h = Math.max(f * 1.4, n.h); return { x0: x - h, x1: x + h, y0: y + f * 0.6, y1: y + f * 0.9 + tpFs() * 1.15 }; });
/* 지도 — 시군명 색을 칠하고, 이름 아래 막대 · 평균의 SVG 를 돌려준다(#tempg). 묵은 자료는 지금 기온처럼 보이지 않게 색을 안 입힌다 */
function tpMap() {
  const N = tpNow(), on = N && TP_NAME && !N.at.old, by = Object.fromEntries(on ? N.rows : []);
  for (const t of $("names")?.querySelectorAll(".nm") || []) { const r = by[t.dataset.s]; t.style.fill = r ? tpCol(r[1]) : ""; }
  if (!on) return "";
  const F = FSN, W = F * 2.7, h = Math.max(3, F * 0.15), defs = [];
  const out = tpNums(N).map(({ p, n: N3 }) => {
    const [lo, av, hi] = by[p.sigun], x0 = V.toX(p.lx) - W / 2, y = V.toY(p.ly) + F * 0.72, a = x0 + tpX(N, lo) * W, w = Math.max(h, (tpX(N, hi) - tpX(N, lo)) * W), n = v => v.toFixed(1), cx = x0 + W / 2, ty = y + h + N3.fs * 1.02;
    const tx = (x, an, f, v, t) => !t ? "" : `<text x="${n(x)}" y="${n(ty)}" style="text-anchor:${an};font-size:${n(f)}px;stroke-width:${n(f * 0.24)}px;fill:${tpCol(v)}">${t}</text>`;
    defs.push(`<linearGradient id="tp-${p.sigun}"><stop offset="0" style="stop-color:${tpCol(lo)}"/><stop offset="1" style="stop-color:${tpCol(hi)}"/></linearGradient>`);
    return `<g class="tpb"><rect class="k" x="${n(x0 - 1.5)}" y="${n(y - 1.5)}" width="${n(W + 3)}" height="${n(h + 3)}" rx="${n(h / 2 + 1.5)}"/><rect class="t" x="${n(x0)}" y="${n(y)}" width="${n(W)}" height="${n(h)}" rx="${n(h / 2)}"/>`
      + `<rect x="${n(Math.min(a, x0 + W - h))}" y="${n(y)}" width="${n(w)}" height="${n(h)}" rx="${n(h / 2)}" fill="url(#tp-${p.sigun})"/><rect class="m" x="${n(x0 + tpX(N, av) * W - 1.6)}" y="${n(y - h * 0.6)}" width="3.2" height="${n(h * 2.2)}" rx="1.2"/>`
      + tx(cx - N3.a, "end", N3.f2, lo, N3.l) + tx(cx, "middle", N3.fs, av, tpTxt(av)) + tx(cx + N3.a, "start", N3.f2, hi, N3.r) + "</g>";
  });
  return `<defs>${defs.join("")}</defs>${out.join("")}`;
}
/* 온도 막대 · 숫자 위인가 — 오른쪽 클릭하면 그 시군 기온 현황(11-misc). mx · my 는 지도 좌표 */
function tpBarAt(mx, my) {
  const N = tpNow();
  if (!N || !TP_NAME || N.at.old) return null;
  const W = FSN * 1.35 + 4;
  return tpNums(N).find(({ p, n }) => { const x = V.toX(p.lx), y = V.toY(p.ly); return Math.abs(mx - x) <= Math.max(W, n.h) && my >= y + FSN * 0.5 && my <= y + FSN * 0.95 + n.fs * 1.2; })?.p.sigun || null;
}
/* 기온 현황 팝업 — 기상청 AWS 지점마다 오늘 0시부터(정시 값)와 단기예보 예상 최저 · 최고. 이미 지난 오늘 것은 적지 않는다(사용자 27-01-01) */
async function tempPop(ev, sg) {
  const pop = $("stn-pop"), rc = $("stage").getBoundingClientRect(), at = { clientX: ev.clientX, clientY: ev.clientY };
  let j, err = "";
  try { j = await getJson("/api/temp/stations"); } catch (e) { err = e.message; }
  const l = (j?.stations?.[sg] || []).slice().sort((a, b) => a.avg - b.avg), N = tpNow(), bj = tpBj() && N?.rows.find(r => r[0] === sg)?.[1];
  const t = v => (v == null ? "–" : `<span style="color:${tpCol(v)}">${tpTxt(v)}</span>`), when = h => (h ? `<small>${h.slice(0, 2)}시</small>` : "");
  const now = new Date(Date.now() + 324e5).toISOString().replace(/\D/g, ""), today = now.slice(0, 8);
  const fc = (j?.fc?.[sg] || []).filter(f => f.at > now.slice(0, 10)), iss = fc.map(f => f.tmfc).sort().at(-1);
  const old = j?.tm ? dataAt(j.tm, 130) : null;
  pop.innerHTML = `<div class="tpp"><div class="g">${escH(sg)} 기온${old ? ` <small class="${old.old ? "oldt" : ""}">${old.t} 관측 · ℃</small>` : ""}</div>`
    + (bj ? `<p class="bj"><b>스방 시군</b> 지금 ${t(bj[1])} · 최저 ${t(bj[0])} ${when(bj[3])} · 최고 ${t(bj[2])} ${when(bj[4])}</p>` : "")
    + (l.length ? `<table><tr><th>기상청 AWS</th><th>지금</th><th>평균</th><th>최저</th><th>최고</th></tr>${l.map(s => `<tr><td>${escH(s.name)}</td><td>${t(s.now)}</td><td>${t(s.avg)}</td><td>${t(s.lo)}${when(s.lo_at)}</td><td>${t(s.hi)}${when(s.hi_at)}</td></tr>`).join("")}</table>`
      : `<p>${err ? "자료를 받지 못했다 — " + escH(err) : "오늘 관측이 아직 없다"}</p>`)
    + (fc.length ? `<div class="g">예상 <small>단기예보 ${+iss.slice(6, 8)}일 ${iss.slice(8)}시 발표</small></div>${fc.map(f => `<p>${f.at.slice(0, 8) === today ? "오늘" : "내일"} ${f.k === "lo" ? "최저" : "최고"} <b>${t(f.v)}</b> <small>${f.lo < f.hi ? `곳에 따라 ${tpTxt(f.lo)} ~ ${tpTxt(f.hi)}` : ""}</small></p>`).join("")}`
      : err ? "" : `<p><small>예상 최저 · 최고는 아직 받지 못했다</small></p>`)
    + `<p class="nt">평균 · 최저 · 최고는 오늘 0시부터 정시 값</p></div>`;
  popAt(pop, at, rc);
  void pop.offsetWidth; pop.classList.add("open");
}
/* 재생 · 시각 옮기기 — 시각(정시)이 바뀔 때만 다시 그린다 */
let TP_I = null;
function tpHead() {
  const i = tpNow()?.i ?? null;
  if (i === TP_I) return;
  TP_I = i;
  if (tpOn()) { drawHeat(); tpList(); }
}

/* ── 왼쪽 시군별 목록 ── */
const tpSort = N => TP_SORT || (!N || N.rows.reduce((s, r) => s + r[1][1], 0) / N.rows.length < 18 ? "up" : "down");
const tpListOn = () => TP_LIST && !!tpNow();
function tpList() {
  const box = $("tplist"), N = tpListOn() ? tpNow() : null;
  if (!N) { box.innerHTML = ""; tpIdle(false); return; }
  const sort = tpSort(N), od = ORDER_GN(), all = N.rows.slice().sort((a, b) => (sort === "gn" ? 0 : (a[1][1] - b[1][1]) * (sort === "up" ? 1 : -1)) || od.indexOf(a[0]) - od.indexOf(b[0]));
  // 범례 위까지 — 낮은 화면은 줄을 좁히고, 그래도 모자라면 들어가는 만큼만
  const k = V?.k || 1, room = ($("legend").getBoundingClientRect().top - $("ly-btn").getBoundingClientRect().top) / k - 14 - 50, RH = Math.max(12.5, Math.min(17, room / all.length));
  const rows = all.slice(0, Math.max(3, Math.min(all.length, Math.floor(room / RH + 0.01)))), c = v => `style="color:${tpCol(v)}"`, pc = v => (tpX(N, v) * 100).toFixed(1);
  box.style.setProperty("--rh", RH.toFixed(1) + "px");
  box.classList.toggle("oldv", N.at.old);
  // 가장 낮은 최저 둘 · 가장 높은 최고 둘은 굵게(사용자 27-01-01) — 같은 값이면 같이
  const lo2 = N.rows.map(r => r[1][0]).sort((a, b) => a - b)[1], hi2 = N.rows.map(r => r[1][2]).sort((a, b) => b - a)[1];
  const steps = [N.lo, Math.round((N.lo + N.hi) / 2), N.hi];
  box.innerHTML = `<div class="r c"><span class="${N.at.old ? "oldt" : ""}">${N.at.t}</span><span>${tpAv()}</span><span>최저</span><span class="src" title="${tpSrc()[1]}">${tpSrc()[0]}</span><span>최고</span></div>`
    + rows.map(([s, [lo, av, hi]]) => `<div class="r"><b ${c(av)}>${s}</b><em ${c(av)}>${tpTxt(av)}</em><i${lo <= lo2 ? ' class="w"' : ""} ${c(lo)}>${tpTxt(lo)}</i><div class="t"><u style="left:${pc(lo)}%;width:${Math.max(5, pc(hi) - pc(lo)).toFixed(1)}%;background:linear-gradient(90deg,${tpCol(lo)},${tpCol(hi)})"></u><s style="left:${pc(av)}%"></s></div><i class="x${hi >= hi2 ? " w" : ""}" ${c(hi)}>${tpTxt(hi)}</i></div>`).join("")
    + (rows.length < all.length ? `<div class="h"><small>외 ${all.length - rows.length}곳</small></div>` : "")
    + `<div class="g"><div style="background:linear-gradient(90deg,${Array.from({ length: 9 }, (_, i) => tpCol(N.lo + (N.hi - N.lo) * i / 8)).join(",")})"></div><p>${steps.map((v, i) => `<span>${(Number.isInteger(v) ? String(v) : v.toFixed(1)).replace("-", "−")}${i === 2 ? "℃" : ""}</span>`).join("")}</p></div>`;
  box.style.top = $("ly-btn").offsetTop + "px";
  if (!TP_IDLE_T) tpWake();
}
let TP_IDLE = false, TP_IDLE_T = null, TP_XY = "";
function tpIdle(on) {
  on = !!on && tpListOn();
  if (on === TP_IDLE) return;
  TP_IDLE = on;
  document.body.classList.toggle("tp-idle", on);
  if (!on) document.body.classList.remove("tp-noal", "tp-nosm");
  fitAlCol(); placeSnowMsg();                               // 특보 줄 · '지금 볼 것'은 목록 밑으로, 자리가 없으면 쉬는 동안만 감춘다
}
function tpWake(ev) {
  if (ev?.type === "pointermove") { const at = ev.clientX + "," + ev.clientY; if (at === TP_XY) return; TP_XY = at; }   // 밑의 것이 바뀌면 크롬이 제자리 움직임을 보낸다
  tpIdle(false);
  clearTimeout(TP_IDLE_T); TP_IDLE_T = null;
  if (!tpListOn()) return;
  TP_IDLE_T = setTimeout(function chk() {
    const busy = $("lefttop")?.matches(":hover") || [...$("layers").querySelectorAll(".ly-pop")].some(p => p.id !== "ly-alerts" && !p.hidden);
    if (busy) { TP_IDLE_T = setTimeout(chk, 1000); return; }
    tpIdle(true);
  }, 3000);
}
for (const ev of ["pointermove", "pointerdown", "keydown"]) document.addEventListener(ev, tpWake, { passive: true });
/* 레이어 메뉴 '기온' 밑의 줄 — 시군명 · 왼쪽 목록 · 목록 차례 */
const tempRow = () => !OV.has("temp") ? "" : [
  ["시군명", "name", String(TP_NAME), [["1", tpAv(), `색 · 막대 · ${tpAv()} 기온`], ["2", "최저·최고", `막대 밑에 최저 · ${tpAv()} · 최고`], ["0", "끔", "시군명을 그대로"]]],
  ["왼쪽 목록", "list", TP_LIST ? "1" : "0", [["1", "보기", "마우스가 3초 쉬면 아이콘 자리에"], ["0", "숨김", "목록을 띄우지 않는다"]]],
  ...(TP_LIST ? [["목록 차례", "sort", tpSort(tpNow()), [["gn", "관제순", "시군 관제순"], ["up", "오름", `${tpAv()} 기온 낮은 것부터`], ["down", "내림", `${tpAv()} 기온 높은 것부터`]]]] : []),
].map(([t, k, on, l]) => `<div class="ly-it ly-snp"><span></span><b>${t}</b><span class="seg">${l.map(([v, n, tip]) => `<button type="button" data-tp="${k}" data-v="${v}" title="${tip}" class="${v === on ? "on" : ""}" aria-pressed="${v === on}">${n}</button>`).join("")}</span></div>`).join("");
function setTemp(k, v) {
  if (k === "name") TP_NAME = +v; else if (k === "list") TP_LIST = v === "1"; else TP_SORT = v;
  try { localStorage.setItem("gn-temp-" + k, v); } catch {}
  renderLayers(); drawHeat(); tpList(); marksLate();
}
