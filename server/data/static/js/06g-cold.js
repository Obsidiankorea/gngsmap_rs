"use strict";
/* ── 겨울 화면(❄️) ─────────────────────────────────────────────────────────
   제목 앞 아이콘을 눌러 고른다. 폭염 화면과 같은 틀(body.heat)에 body.cold 를 더해 카드만 바꾼다(06c).
   지도 층 넷 — 기온 · 체감 · 바람 · 건조(실효습도). 시군 값은 가장 나쁜 지점(app/cold.py).
   기온 층은 다르다(사용자 27-01-02 시안 A · 2안): 바탕은 기상청 500m 기온 분석(/api/grid/ta, 30분마다), 시군명 밑 막대 = 그 시군 최저 ~ 최고 지점(흰 금 = 평균), 지점마다 기온 숫자.
   오른쪽 표도 같은 자의 막대로, 시군을 누르면 지점이 펼쳐진다. 지점 값은 /api/temp/stations(기상청 AWS 정시). 분석이 없거나 묵으면 시군 평균 색으로 칠한다. */
/*   카드 — 시군마다 한파 · 강풍 · 건조 특보 기준에 얼마나 가까운가. 기준을 넘었다고 특보가 아니다(발표는 기상청). */
let CD = null, CD_L = "ta";
try { CD_L = localStorage.getItem("gn-map-cold-l") || "ta"; } catch {}
const CD_LV = { warn: ["경보 기준", 3], watch: ["주의보 기준", 2], near: ["가까움", 1] };
const CD_TEMP = ["#6A3FA0", "#4A4FB8", "#3070C4", "#4A95CF", "#76B2D8", "#A4CBE0", "#5E6B7A", "#6B6A4E"];
const CD_LY = {
  ta:   { t: "기온", u: "℃", k: r => r.ta, st: [-12, -9, -6, -3, 0, 3, 6], c: CD_TEMP, lo: true, f: v => `${v.toFixed(1)}°`, al: /한파/, mark: { [-12]: "한파 주의 아침 최저" } },
  feel: { t: "체감", u: "℃", k: r => r.feel, st: [-12, -9, -6, -3, 0, 3, 6], c: CD_TEMP, lo: true, f: v => `${v.toFixed(1)}°`, al: /한파/ },
  wind: { t: "바람", u: "m/s", k: r => r.wss ?? r.ws, st: [4, 7, 10, 14, 17, 20], c: ["#3A4A5E", "#4D6A6E", "#6E8F6A", "#B5A33A", "#E08A2C", "#E2401F", "#B0124A"],
          f: v => v.toFixed(1), al: /강풍/, mark: { 14: "강풍 주의 풍속", 20: "순간 20" } },
  dry:  { t: "건조", u: "%", k: r => r.he, st: [25, 35, 45, 55, 65], c: ["#B5462A", "#D9822B", "#D9B44A", "#8F9A5A", "#4F7A6E", "#3A4A5E"], lo: true,
          f: v => `${Math.round(v)}%`, al: /건조/, mark: { 35: "건조 주의", 25: "경보" } },
};
/* ── 기온 층 ── */
let CD_BG = "grid";                                       // 바탕 — grid 분포 · sig 시군마다 한 색(평균)
try { CD_BG = localStorage.getItem("gn-map-cold-bg") === "sig" ? "sig" : "grid"; } catch {}
let CD_ST = null, CD_GR = null, CD_X = new Set();        // 지점 기온 · 500m 분석 · 표에서 펼친 시군
async function loadCold() {
  const [c, s, g] = await Promise.allSettled([getJson("/api/cold"), getJson("/api/temp/stations"), fetchGrid("ta")]);
  CD = c.status === "fulfilled" ? c.value : { err: c.reason.message, rows: [] };
  CD_ST = s.status === "fulfilled" ? s.value : null;
  CD_GR = g.status === "fulfilled" ? g.value : null;
}
/* 지도에 깔 분석 — 세 시간 넘게 묵었으면 안 쓴다 */
const cdGrid = () => (CD_BG === "grid" && CD_GR && !dataAt(CD_GR.tm, 180).old ? CD_GR : null);
/* 지금 기온 — { rows: { 시군: [최저, 평균, 최고, 지점들(추운 것부터)] }, lo, hi }. 막대의 자는 열여덟 시군이 같다 */
function cdNow() {
  if (!CD_ST?.stations || CD_ST.tm !== CD?.tm) return null;
  if (CD_ST.N) return CD_ST.N;
  const rows = {};
  for (const [sg, l] of Object.entries(CD_ST.stations)) {
    const p = l.filter(s => s.now != null).sort((a, b) => a.now - b.now);
    if (p.length) rows[sg] = [p[0].now, p.reduce((a, s) => a + s.now, 0) / p.length, p.at(-1).now, p];
  }
  const v = Object.values(rows);
  if (!v.length) return null;
  const lo = Math.floor(Math.min(...v.map(r => r[0]))), hi = Math.max(lo + 5, Math.ceil(Math.max(...v.map(r => r[2]))));
  return (CD_ST.N = { rows, lo, hi });
}
const cdTa = () => (COLD && CD_L === "ta" ? cdNow() : null);
/* 온도 → 칠할 색 [r, g, b] — 글자 색(TP_RAMP)을 어둡게(밝은 테마는 옅게) */
function cdFill(v, light) {
  const n = TP_RAMP.length - 1, i = TP_RAMP.findIndex(r => v <= r[0]), [t1, b] = TP_RAMP[i < 0 ? n : i], [t0, a] = TP_RAMP[i < 0 ? n : Math.max(0, i - 1)], f = t1 > t0 ? Math.max(0, (v - t0) / (t1 - t0)) : 0;
  return a.map((x, j) => { const c = x + (b[j] - x) * f; return light ? c * 0.72 + 255 * 0.28 : c * 0.5; });
}
const cdLight = () => document.documentElement.dataset.theme === "light";
/* 분포 색면 — 500m 칸 그대로, 경남 땅만 */
let CD_IMG = "";
function cdPaint(on = true) {
  const g = on && cdTa() ? cdGrid() : null, key = g ? g.ck + g.tm + cdLight() : "";
  if (!GL_OK || CD_IMG === key) return;
  CD_IMG = key;
  if (!g) { glCanvas("tgrid"); return; }
  GNID ||= new Set(GEO.sigun.filter(s => s.kind === "gn").map(s => s.id));
  const im = new ImageData(g.w, g.h), light = cdLight(), memo = new Map();
  for (let r = 0; r < g.h; r++) for (let c = 0; c < g.w; c++) {
    const p = r * g.w + c, u = g.u[p];
    if (u === 65535 || !GNID.has(MSIG[p])) continue;
    let q = memo.get(u);
    if (!q) memo.set(u, (q = cdFill(u / 10 - 100, light)));      // 저장 값은 (℃ + 100) × 10
    const k = ((g.h - 1 - r) * g.w + c) * 4;
    im.data[k] = q[0]; im.data[k + 1] = q[1]; im.data[k + 2] = q[2]; im.data[k + 3] = 235;
  }
  glCanvas("tgrid", g.w, g.h, c => c.putImageData(im, 0, 0), gridCorners(g));
}
/* 시군명 오른쪽의 특보 글자 — 투명한 바탕에 테두리 색이 등급. 세로로 둘씩, 나뉜 군에서 일부 구역만이면 그 구역을 작게(강풍 북·서남) */
function cdTags() {
  if (!V || !COLD || !HT_AL?.bySig) return [];
  const F = FSN, fs = Math.max(8.5 / tpPx(), F * 0.44), h = fs * 1.42, out = [];
  for (const { properties: p } of FEAT) {
    const by = {};
    if (p.kind === "nb") continue;
    for (const a of HT_AL.bySig[p.sigun] || []) {
      const k = a.name.match(/한파|대설|강풍|건조|태풍/)?.[0];
      if (!k) continue;
      const t = (by[k] ||= { k, lv: a.lv, sub: new Set() });
      if ((LVRANK[a.lv] || 0) > (LVRANK[t.lv] || 0)) t.lv = a.lv;
      t.sub.add(a.sub || "");
    }
    const l = Object.values(by).sort((a, b) => (LVRANK[b.lv] || 0) - (LVRANK[a.lv] || 0)), z = SUBZ[p.sigun] || [];
    let x = V.toX(p.lx) + p.sigun.length * F * 0.52 + fs * 0.3;
    for (let i = 0; i < l.length; i += 2) {
      const col = l.slice(i, i + 2).map(t => {
        const sub = t.sub.has("") || !z.length || z.every(s => t.sub.has(s)) ? "" : [...t.sub].map(s => s.replace(/부$/, "")).join("·");
        return { ...t, subt: sub, w: fs * 2.5 + (sub ? sub.length * fs * 0.76 + fs * 0.2 : 0) };
      });
      col.forEach((t, j) => out.push({ ...t, sig: p.sigun, x, y: V.toY(p.ly) + (col.length > 1 ? (j - 0.5) * (h + fs * 0.18) - F * 0.24 : -F * 0.06), h, fs }));
      x += Math.max(...col.map(t => t.w)) + fs * 0.25;
    }
  }
  return out.map(t => ({ ...t, box: { x0: t.x - 1, x1: t.x + t.w + 1, y0: t.y - t.h / 2, y1: t.y + t.h / 2 } }));
}
const cdTagSvg = L => L.map(t => `<g class="cdtag ${t.lv}${selOn() && !isSel(t.sig) ? " dim" : ""}"><rect x="${t.x.toFixed(1)}" y="${(t.y - t.h / 2).toFixed(1)}" width="${t.w.toFixed(1)}" height="${t.h.toFixed(1)}" rx="${(t.h * 0.28).toFixed(1)}"/><text x="${(t.x + t.fs * 0.33).toFixed(1)}" y="${(t.y + t.fs * 0.36).toFixed(1)}" style="font-size:${t.fs.toFixed(1)}px;stroke-width:${(t.fs * 0.22).toFixed(1)}px">${t.k}${t.subt ? `<tspan dx="${(t.fs * 0.2).toFixed(1)}" style="font-size:${(t.fs * 0.82).toFixed(1)}px">${t.subt}</tspan>` : ""}</text></g>`).join("");
/* 시군명 밑 막대의 자리 — { p, v: 시군 값, x, y: 막대 가운데, W, h, fs, box } */
function cdBars(N = cdTa()) {
  if (!N || !V) return [];
  const F = FSN, W = F * 2.9, h = Math.max(4, F * 0.24), fs = Math.max(9 / tpPx(), F * 0.5), hw = Math.max(W / 2, fs * 2.9);
  return FEAT.filter(t => t.properties.kind !== "nb" && N.rows[t.properties.sigun]).map(({ properties: p }) => {
    const x = V.toX(p.lx), y = V.toY(p.ly) + F * 0.82;
    return { p, v: N.rows[p.sigun], x, y, W, h, fs, box: { x0: x - hw, x1: x + hw, y0: y - h, y1: y + h / 2 + fs * 1.3 } };
  });
}
const cdBoxes = () => [...cdBars(), ...cdTags()].map(b => b.box);
const cdBarAt = (mx, my) => cdBars().find(({ box: b }) => mx >= b.x0 && mx <= b.x1 && my >= b.y0 && my <= b.y1)?.p.sigun || null;
const cdX = (N, v) => Math.max(0, Math.min(1, (v - N.lo) / (N.hi - N.lo)));
/* 막대(흰 테두리 — 바탕색과 섞이지 않게) · 최저 최고 · 지점 숫자. 추운 지점부터 자리를 잡고, 자리가 없으면 점만 */
function cdMap(N, tags) {
  const n = v => v.toFixed(1), F = FSN, bars = cdBars(N), B = NAMEBOX.concat(bars.map(b => b.box), tags.map(b => b.box)), defs = [], out = [];
  const dim = s => (selOn() && !isSel(s) ? " dim" : ""), px = tpPx();
  for (const { p, v: [lo, av, hi], x, y, W, h, fs } of bars) {
    const x0 = x - W / 2, a = cdX(N, lo) * W, w = Math.max(h, (cdX(N, hi) - cdX(N, lo)) * W), ty = y + h / 2 + fs * 1.06, r = (d, c) => `<rect class="${c}" x="${n(x0 - d)}" y="${n(y - h / 2 - d)}" width="${n(W + d * 2)}" height="${n(h + d * 2)}" rx="${n(h / 2 + d)}"/>`;
    defs.push(`<linearGradient id="cdg-${p.sigun}"><stop offset="0" style="stop-color:${tpCol(lo)}"/><stop offset="1" style="stop-color:${tpCol(hi)}"/></linearGradient>`);
    const t = (x, an, v) => `<text class="b" x="${n(x)}" y="${n(ty)}" style="text-anchor:${an};font-size:${n(fs)}px;stroke-width:${n(fs * 0.26)}px">${tpTxt(v)}</text>`;
    out.push(`<g class="cdbar${dim(p.sigun)}">${r(3, "k")}${r(1.4, "e")}<rect x="${n(x0 + Math.min(a, W - w))}" y="${n(y - h / 2)}" width="${n(w)}" height="${n(h)}" rx="${n(h / 2)}" fill="url(#cdg-${p.sigun})"/><rect class="m" x="${n(x0 + cdX(N, av) * W - 1.2)}" y="${n(y - h / 2)}" width="2.4" height="${n(h)}"/>`
      + (hi > lo ? t(x - fs * 0.28, "end", lo) + t(x + fs * 0.28, "start", hi) : t(x, "middle", lo)) + "</g>");
  }
  const fs = Math.max(8.5 / px, F * 0.46), pts = Object.entries(N.rows).flatMap(([sg, r]) => r[3].map(s => ({ sg, v: s.now, at: SITEBY.get(s.stn) }))).filter(q => q.at).sort((a, b) => a.v - b.v);
  for (const q of pts) {
    const x = V.toX(q.at.x), y = V.toY(q.at.y), txt = tpTxt(q.v), w = txt.length * fs * 0.6;
    if (B.some(b => x > b.x0 && x < b.x1 && y > b.y0 && y < b.y1)) continue;         // 이름 · 막대 밑 — 표에서 본다
    const spot = [[0, -fs * 0.85], [0, fs * 0.95], [w / 2 + fs * 0.5, 0], [-w / 2 - fs * 0.5, 0]].map(([dx, dy]) => ({ x: x + dx, y: y + dy, b: { x0: x + dx - w / 2 - 2, x1: x + dx + w / 2 + 2, y0: y + dy - fs * 0.55, y1: y + dy + fs * 0.5 } })).find(c => !B.some(o => boxHit(c.b, o) > 0));
    out.push(`<circle class="cdp${dim(q.sg)}" cx="${n(x)}" cy="${n(y)}" r="${n(Math.max(1.6, F * 0.085))}"/>`);
    if (!spot) continue;
    B.push(spot.b);
    out.push(`<text class="b cdv${dim(q.sg)}" x="${n(spot.x)}" y="${n(spot.y + fs * 0.35)}" style="font-size:${n(fs)}px;stroke-width:${n(fs * 0.26)}px">${txt}</text>`);
  }
  return `<defs>${defs.join("")}</defs>${out.join("")}`;
}
/* 표의 기온 칸 — 최저 · 막대 · 최고. 지점 줄이면 막대 대신 점 하나 */
function cdCell(N, lo, av, hi, one) {
  const pc = v => (cdX(N, v) * 100).toFixed(1), num = v => `<b style="color:${tpCol(v)}">${tpTxt(v)}</b>`;
  return `<div class="cdc">${one ? "<b></b>" : num(lo)}<div class="t">${cdTicks(N).map(v => `<i class="${v === 0 ? "z" : ""}" style="left:${pc(v)}%"></i>`).join("")}${one
    ? `<s style="left:${pc(av)}%;background:${tpCol(av)}"></s>`
    : `<u style="left:min(${pc(lo)}%, 100% - 6px);width:max(6px, ${(pc(hi) - pc(lo)).toFixed(1)}%);background:linear-gradient(90deg,${tpCol(lo)},${tpCol(hi)})"></u><em style="left:${pc(av)}%"></em>`}</div>${num(hi)}</div>`;
}
const cdTicks = N => { const st = N.hi - N.lo > 8 ? 5 : 2, out = []; for (let v = Math.ceil(N.lo / st) * st; v <= N.hi; v += st) out.push(v); return out; };
const cdCol = (L, v) => L.c[L.st.filter(s => v >= s).length];
const cdAlerts = () => (HT_AL?.land || []).filter(g => /한파|강풍|건조|대설/.test(g.name));

function drawCold() {
  const t = $("tempg"), L = CD_LY[CD_L];
  const by = Object.fromEntries((CD?.rows || []).filter(r => L.k(r) != null).map(r => [r.sigun, r]));
  const gn = FEAT.filter(ft => ft.properties.kind !== "nb" && by[ft.properties.sigun]);
  const lvOf = {};
  for (const g of cdAlerts().filter(g => L.al.test(g.name)).sort((a, b) => HT_LV.indexOf(a.lv) - HT_LV.indexOf(b.lv)))
    for (const s of g.regs?.map(r => r[0]) ?? g.where) lvOf[s] = g.lv;
  const N = cdTa(), bare = N && GL_OK && cdGrid();
  cdPaint();
  // 기온 층 — 분석이 깔리면 시군 면은 비우고 특보 둘레만, 없으면 시군 평균 색
  const fill = gn.map(ft => { const s = ft.properties.sigun; return [ft, bare ? "rgba(0,0,0,0)" : N?.rows[s] ? `rgb(${cdFill(N.rows[s][1], cdLight()).map(Math.round).join(",")})` : cdCol(L, L.k(by[s])), lvOf[s] || ""]; });
  glData("heat", CD_L + fill.map(([ft, c, lv]) => ft.properties.sigun + c + lv).join(), () => fill.map(([ft, col, lv]) => glF(ft.geometry, { col, lv })));
  const tags = cdTags();
  t.innerHTML = cdTagSvg(tags) + (N ? cdMap(N, tags) : gn.map(ft => {
    const p = ft.properties, fs = FSN * .74, y = V.toY(p.ly) + FSN * .62 + fs * .62;
    return `<text class="b" x="${V.toX(p.lx).toFixed(1)}" y="${y.toFixed(1)}" style="font-size:${fs.toFixed(1)}px;stroke-width:${(fs * .2).toFixed(1)}px">${L.f(L.k(by[p.sigun]))}</text>`;
  }).join(""));
}

/* 한 칸 — 값과 그 값이 특보 기준에 걸리면 색 */
/* 평균 · 순간풍속 — 기준(server obs.rs levels 와 같은 값)에 걸린 숫자에만 색 */
const cdWlv = (v, t) => (v == null ? "" : ["warn", "watch", "near"].find((_, i) => v >= t[i]) || "");
const cdWind = r => `<span class="${cdWlv(r.ws, [21, 14, 10])}" title="평균 · 순간풍속 m/s — 노란색은 강풍주의보 기준(평균 14 · 순간 20)에 가까움">${r.ws == null ? "—" : r.ws.toFixed(1)}<em class="${cdWlv(r.wss, [26, 20, 15])}">${r.wss == null ? "" : `·${r.wss.toFixed(1)}`}</em></span>`;
const cdV = (v, f, lv) => `<span class="${lv || ""}">${v == null ? "—" : f(v)}</span>`;
function renderCold() {
  const D = CD, L = CD_LY[CD_L], k = V?.k || 1, rows = [...(D?.rows || [])];
  $("ht-mark").hidden = true;
  const at = dataAt(D?.tm, 90, " 관측");           // 묵었으면 날짜와 'N시간 전' + 값은 흐리게
  putAt($("ht-time"), { old: at.old, t: !D?.tm ? "관측 자료 없음" : cdTa() ? `${at.t} · AWS ${D.n}곳${cdGrid() ? ` · 바탕은 기상청 500m 분석 ${hm(CD_GR.tm)}` : " · 바탕은 시군 평균"}` : `${at.t} · AWS ${D.n}곳 · 시군마다 가장 나쁜 지점` });
  putAt($("cd-bt"), at);
  $("cd-b").classList.toggle("oldv", at.old);
  $("cd-ly").innerHTML = Object.entries(CD_LY).map(([key, l]) =>
    `<button type="button" data-cl="${key}" aria-pressed="${key === CD_L}" class="${key === CD_L ? "on" : ""}">${l.t}</button>`).join("")
    + (CD_L === "ta" ? `<button type="button" class="bg" data-bg="1" title="지도 바탕 — 기상청 500m 기온 분포 ↔ 시군마다 한 색(평균)">바탕 <b>${CD_BG === "grid" ? "분포" : "시군별"}</b></button>` : "");
  const body = $("cd-b");
  if (!rows.length) body.innerHTML = `<div class="ht-none"><b>관측 자료가 아직 없다</b><span>${D?.err ? escH(D.err) : "AWS 정시 수집이 돌면 시군별 기온 · 바람 · 습도가 여기 나온다."}</span></div>`;
  else {
    const score = r => Object.values(r.lv).reduce((a, lv) => a + (CD_LV[lv]?.[1] || 0), 0);
    const val = r => L.k(r) ?? (L.lo ? Infinity : -Infinity);
    const N = cdTa(), avg = r => N?.rows[r.sigun]?.[1] ?? 99;
    if (N) rows.sort((a, b) => avg(a) - avg(b));             // 기온 층은 평균이 추운 시군부터
    else rows.sort((a, b) => score(b) - score(a) || (L.lo ? val(a) - val(b) : val(b) - val(a)));
    const pick = (key, lo) => rows.filter(r => r[key] != null).sort((a, b) => (lo ? a[key] - b[key] : b[key] - a[key]))[0];
    const tmin = pick("ta", true), fl = pick("feel", true), gs = pick("wss") || pick("ws"), dr = pick("he", true);
    const kpi = [[tmin && `${tmin.ta.toFixed(1)}°`, `최저 기온${tmin ? ` · ${tmin.sigun}` : ""}`, tmin && tpCol(tmin.ta)],
                 [fl && `${fl.feel.toFixed(1)}°`, `최저 체감${fl ? ` · ${fl.sigun}` : ""}`, fl && tpCol(fl.feel)],
                 [gs && (gs.wss ?? gs.ws).toFixed(1), `${gs?.wss != null ? "최대 순간풍속" : "최대 풍속"}${gs ? ` · ${gs.sigun}` : ""}`, gs && cdCol(CD_LY.wind, gs.wss ?? gs.ws)],
                 [dr && `${Math.round(dr.he)}%`, dr ? `최저 실효습도 · ${dr.sigun}` : "실효습도 — 습도 모으는 중", dr && cdCol(CD_LY.dry, dr.he)]]
      .map(([v, l, c]) => `<div><b${c ? ` style="color:${c}"` : ""}>${v ?? "—"}</b><span>${l}</span></div>`).join("");
    const one = v => v.toFixed(1);
    body.innerHTML = `<div class="ht-kpi cd-kpi">${kpi}</div>` + (N ? cdTable(N, rows) :
      ""
      + `<div class="cdr h"><span>시군 · 지점</span><span>기온</span><span>체감</span><span>아침 최저</span><span>바람·순간 m/s</span><span>실효습도</span><span>특보 기준</span></div>`
      + rows.map(r => {
        const badge = Object.entries({ cold: "한파", wind: "강풍", dry: "건조" }).filter(([key]) => r.lv[key])
          .map(([key, n]) => `<i class="${r.lv[key]}" title="${n} ${CD_LV[r.lv[key]][0]}">${n}${r.lv[key] === "near" ? "↗" : ""}</i>`).join("");
        const tip = `${r.sigun} — 가장 추운 곳 ${r.stn}${r.ws_stn ? ` · 바람 센 곳 ${r.ws_stn}` : ""}${r.he_stn ? ` · 가장 마른 곳 ${r.he_stn}` : ""}`
          + (r.drop != null ? ` · 아침 최저가 전날보다 ${r.drop > 0 ? `${r.drop}℃ 내려감` : `${-r.drop}℃ 오름`}` : "");
        return `<div class="cdr det" data-s="${r.sigun}" title="${escH(tip)}">`
          + `<div class="nm2"><small>${r.sigun}</small>${escH(r.stn)}</div>`
          + cdV(r.ta, one) + cdV(r.feel, one) + cdV(r.tmin, one, r.lv.cold)
          + cdWind(r)
          + cdV(r.he, v => `${Math.round(v)}%`, r.lv.dry)
          + `<div class="cdb">${badge}</div></div>`;
      }).join(""))
      + (D.he_ready ? "" : `<div class="case-note">실효습도는 앞 4일 평균습도가 있어야 나온다 — 정시 습도를 모으는 중(지난 5일치를 차례로 메운다).</div>`);
    rowEvents(body);
    for (const r of body.querySelectorAll(".cdt[data-s]")) r.onclick = () => {
      const s = r.dataset.s; CD_X.has(s) ? CD_X.delete(s) : CD_X.add(s);
      const y = body.scrollTop; renderCold(); body.scrollTop = y;
    };
  }
  const al = cdAlerts();
  $("cd-ab").innerHTML = (al.length ? al.map(g => `<div class="ht-al ${g.lv}"><b>${escH(g.name)}</b><span>${g.where.map(escH).join(" · ")}</span></div>`).join("") + htAlTail()
      : htAlNone("한파 · 강풍 · 건조 · 대설특보"))
    + `<div class="ht-crit">한파주의보 아침 최저 −12℃ 이하 또는 전날보다 10℃ 넘게 내려 3℃ 이하 · 강풍주의보 풍속 14m/s 또는 순간 20m/s · 건조주의보 실효습도 35% 이하 2일 지속 예상</div>`;
  const N = cdTa();
  if (N) { $("ht-lg").innerHTML = cdLegend(N); return; }
  $("ht-lg").innerHTML = `<b>${L.t} ${L.u}</b>` + [...L.st].reverse().map(s => `<div><i style="background:${cdCol(L, s)}"></i>${s}${L.mark?.[s] ? `<em>${L.mark[s]}</em>` : ""}</div>`).join("")
    + `<div><i style="background:${L.c[0]}"></i>${L.st[0]} 미만</div>`;
}
$("cd-ly").onclick = ev => {
  if (ev.target.closest("[data-bg]")) {
    CD_BG = CD_BG === "grid" ? "sig" : "grid";
    try { localStorage.setItem("gn-map-cold-bg", CD_BG); } catch {}
    drawHeat(); renderCold();
    return;
  }
  const b = ev.target.closest("[data-cl]");
  if (!b) return;
  CD_L = b.dataset.cl;
  try { localStorage.setItem("gn-map-cold-l", CD_L); } catch {}
  drawCold(); renderCold();
};

/* 기온 층의 표 — 시군마다 막대, 누르면 지점이 추운 차례로 펼쳐진다 */
function cdTable(N, rows) {
  const t = v => (v == null ? "—" : `<b style="color:${tpCol(v)}">${tpTxt(v)}</b>`), pc = v => (cdX(N, v) * 100).toFixed(1);
  return `<div class="cdr cdt h"><span>시군 · 추운 곳</span><div class="cdc"><span>최저</span><div class="t ax">${cdTicks(N).map(v => `<span style="left:${pc(v)}%">${String(v).replace("-", "−")}</span>`).join("")}</div><span>최고</span></div><span>체감</span><span>아침</span><span>바람·순간 m/s</span><span>습도</span><span>특보 기준</span></div>`
    + rows.filter(r => N.rows[r.sigun]).map(r => {
      const [lo, av, hi, st] = N.rows[r.sigun], open = CD_X.has(r.sigun);
      const badge = Object.entries({ cold: "한파", wind: "강풍", dry: "건조" }).filter(([k]) => r.lv[k]).map(([k, n]) => `<i class="${r.lv[k]}" title="${n} ${CD_LV[r.lv[k]][0]}">${n}${r.lv[k] === "near" ? "↗" : ""}</i>`).join("");
      const tip = `${r.sigun} 평균 ${tpTxt(av)}℃ — 가장 추운 곳 ${st[0].name} ${tpTxt(lo)}℃ · 따뜻한 곳 ${st.at(-1).name} ${tpTxt(hi)}℃${r.drop != null ? ` · 아침 최저가 전날보다 ${Math.abs(r.drop)}℃ ${r.drop > 0 ? "내려감" : "오름"}` : ""} · 누르면 지점 ${st.length}곳`;
      return `<div class="cdr cdt det" data-s="${r.sigun}" title="${escH(tip)}"><div class="nm2" style="color:${tpCol(av)}"><span class="ar">${open ? "▾" : "▸"}</span>${r.sigun}<small>${escH(st[0].name)}</small></div>${cdCell(N, lo, av, hi)}<span>${t(r.feel)}</span><span>${t(r.tmin)}</span>`
        + cdWind(r) + `<span class="${r.lv.dry}">${r.he == null ? "—" : `${Math.round(r.he)}%`}</span><div class="cdb">${badge}</div></div>`
        + (open ? st.map(s => `<div class="cdr cdt sub"><div class="nm2">${escH(s.name)}</div>${cdCell(N, s.now, s.now, s.now, true)}<span class="day">오늘 ${tpTxt(s.lo)} ~ ${tpTxt(s.hi)}</span></div>`).join("") : "");
    }).join("");
}
/* 기온 범례 — 얇은 막대. 지도에 칠한 가장 낮은 ~ 높은 값까지 */
function cdLegend(N) {
  const g = cdGrid();
  let { lo, hi } = N;
  if (g) {
    if (!g.mm) { let a = 9999, b = 0; g.u.forEach((u, p) => { if (u !== 65535 && GNID?.has(MSIG[p])) { if (u < a) a = u; if (u > b) b = u; } }); g.mm = a <= b ? [a / 10 - 100, b / 10 - 100] : [lo, hi]; }
    lo = Math.min(lo, Math.floor(g.mm[0])); hi = Math.max(hi, Math.ceil(g.mm[1]));
  }
  const rgb = v => `rgb(${cdFill(v, cdLight()).map(x => Math.round(cdLight() ? x : x * 1.5)).join(",")})`;
  return `<b>기온 ℃</b><div class="cdl" style="background:linear-gradient(90deg,${Array.from({ length: 13 }, (_, i) => rgb(lo + (hi - lo) * i / 12)).join(",")})"></div><div class="cdn">${[0, 1, 2, 3].map(i => `<span>${String(Math.round(lo + (hi - lo) * i / 3)).replace("-", "−")}</span>`).join("")}</div>`;
}
