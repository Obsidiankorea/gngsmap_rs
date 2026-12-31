"use strict";
/* ── 특보 팝업 ─────────────────────────────────────────────────────────
   특보가 새로 나거나 오르거나 풀리면 화면 가운데에 '산청 동남부 · 강풍주의보 발효'와 작은 경남 지도(그 구역만 칠한다)를 띄우고 몇 초 뒤 저절로 닫는다.
   특보가 이미 많으면 지도에 하나 더 생겨도 어디인지 못 알아본다(사용자 27-01-01 산청 동남부). 바뀐 것은 특보 소리와 같은 잣대(05 alertDiff) — 예비특보는 뺀다.
   마우스를 올리면 멈추고, 누르거나 Esc 면 바로 닫힌다. 시간은 설정 › 화면 › 특보 알림. 이 화면(브라우저)에만 기억 */
let ALPOP = 10;                                                // 초 — 0 끔 · -1 누를 때까지
try { ALPOP = Number(localStorage.getItem("gn-al-pop") ?? 10); if (![0, -1, 5, 10, 20].includes(ALPOP)) ALPOP = 10; } catch {}
function setAlpop(v) {
  if (v && !ALPOP && !PING_SND && !OV.has("alerts")) ALERT_ALL = null;       // 끈 동안은 안 봤다 — 옛것과 견주지 않는다
  ALPOP = v;
  try { localStorage.setItem("gn-al-pop", v); } catch {}
}
/* 구역 모양 — 세부구역은 읍면을 합쳐서(아직 못 받았으면 군 전체) */
const ZGEO = new Map();
function zoneGeom(sig, subs) {
  const fine = subs.length && ETOPO && SUBZ[sig], k = sig + (fine ? subs.join() : "");
  if (!ZGEO.has(k)) {
    const nm = fine ? subs.flatMap(s => SUBZ_EMD[sig][s] || []) : null;
    ZGEO.set(k, nm ? topojson.merge(ETOPO, ETOPO.objects.emd.geometries.filter(e => e.properties.sigun === sig && nm.includes(e.properties.name))) : FEAT.find(f => f.properties.sigun === sig)?.geometry);
  }
  return ZGEO.get(k);
}
/* 작은 지도 — 칸 좌표 그대로(한 칸 500m). 반 칸보다 잔 굴곡과 작은 섬은 버린다 */
function miniPath(g) {
  const polys = !g ? [] : g.type === "Polygon" ? [g.coordinates] : g.coordinates, big = polys.filter(p => ringSize(p[0]) >= 10);
  return (big.length ? big : polys).map(p => {
    let was = "";
    const q = p[0].map(([x, y]) => `${Math.round(x * 2) / 2},${Math.round(-y * 2) / 2}`).filter(c => c !== was && (was = c));
    return "M" + q.join("L") + "Z";
  }).join("");
}
let MINI = null;
function miniMap(groups) {
  const gn = FEAT.filter(f => f.properties.kind !== "nb");
  if (!MINI) {
    const xy = gn.flatMap(f => (f.geometry.type === "Polygon" ? [f.geometry.coordinates] : f.geometry.coordinates).flatMap(p => p[0])), xs = xy.map(p => p[0]), ys = xy.map(p => -p[1]);
    const m = a => a.reduce((x, y) => Math.min(x, y)), M = a => a.reduce((x, y) => Math.max(x, y)), x0 = m(xs) - 6, y0 = m(ys) - 6;
    MINI = { vb: [x0, y0, M(xs) + 6 - x0, M(ys) + 6 - y0].map(v => v.toFixed(1)).join(" "), d: gn.map(f => miniPath(f.geometry)).join("") };
  }
  // 같은 종류로 이미 발효 중이던 곳은 옅게 — 새 구역이 그 사이 어디인지
  const kinds = new Set(groups.map(g => WX.kind(g.n))), old = Object.entries(ALPOP_NOW?.bySig || {}).map(([s, l]) => { const h = l.filter(a => kinds.has(WX.kind(a.name))); return h.length ? miniPath(zoneGeom(s, h.some(a => !SUBZ[s]?.includes(a.sub)) ? [] : h.map(a => a.sub))) : ""; }).join("");
  const hit = groups.flatMap(g => g.sigs.map(([s, subs]) => {
    const geo = zoneGeom(s, subs), rings = geo ? (geo.type === "Polygon" ? [geo.coordinates] : geo.coordinates).map(p => p[0]) : [], big = rings.reduce((a, b) => (!a || ringSize(b) > ringSize(a) ? b : a), null);
    if (!big) return "";
    const [cx, cy] = midIn(big.map(([x, y]) => [x, -y]));
    return `<g class="${g.up ? g.lv : "off"}"><path class="z" d="${miniPath(geo)}"/><circle class="p" cx="${cx.toFixed(1)}" cy="${cy.toFixed(1)}" r="13"/></g>`;
  })).join("");
  return hit ? `<svg class="ap-m" viewBox="${MINI.vb}" aria-hidden="true"><path class="l" d="${MINI.d}"/><path class="o" d="${old}"/>${hit}</svg>` : "";
}
let ALPOP_A = null, ALPOP_NOW = null, ALPOP_WAIT = null;
/* up · down — alertDiff 의 것, a — 지금 특보(parseAlerts). demo 면 설정이 꺼져 있어도 띄운다 */
async function alertPop(up, down, a, demo = false) {
  if (!demo && !ALPOP) return;
  if (document.hidden && !demo) { ALPOP_WAIT = [up, down, a]; return; }       // 안 보는 동안 떴다 사라지지 않게 — 돌아오면 띄운다
  const groups = alertGroups(up, down), box = $("alpop");
  if (!groups.length) return;
  if (!ETOPO && groups.some(g => g.sigs.some(s => s[1].length))) await Promise.race([ensureEmd(), new Promise(r => setTimeout(r, 2500))]);
  ALPOP_NOW = a;
  const top = groups.find(g => g.up) || groups[0], many = groups.length > 1 || top.sigs.length + top.seas.length > 3, at = String(a?.base || "").replace(/\D/g, "");
  const lv = groups.filter(g => g.up).reduce((x, g) => (LVRANK[g.lv] > (LVRANK[x] || 0) ? g.lv : x), "") || "off";
  const place = g => g.all ? "경남 전역" : [...g.sigs.map(([s, subs]) => `<span>${s}${subs.length ? ` ${subs.join("·")}부` : ""}</span>`), ...g.seas.map(s => `<span>${escH(s)}</span>`)].join("<i>·</i>");
  const emd = g => g.sigs.length === 1 && !g.seas.length && g.sigs[0][1].length ? g.sigs[0][1].flatMap(s => SUBZ_EMD[g.sigs[0][0]][s] || []).join(" · ") : "";
  box.className = `${lv}${many ? " many" : ""}`;
  box.innerHTML = `${miniMap(groups)}<div class="ap-t"><div class="ap-h">${groups.some(g => g.up) ? "새 특보" : "특보 해제"}${demo ? " · 미리 보기" : at.length >= 12 ? ` · ${md(at)} ${hm(at)}` : ""}</div>`
    + groups.slice(0, 5).map(g => `<div class="ap-i ${g.up ? g.lv : "off"}">${WX.badge(g.n, g.up && !/예정/.test(g.how) ? g.lv : "pre")}<div><b>${place(g)}</b><em>${escH(g.n)}${g.how.startsWith("로 ") ? "" : " "}<u>${g.how}</u></em>${emd(g) ? `<small>${emd(g)}</small>` : ""}</div></div>`).join("")
    + (groups.length > 5 ? `<div class="ap-h">외 ${groups.length - 5}건 — 왼쪽 특보 줄에서</div>` : "") + `</div><i class="ap-b"></i>`;
  box.hidden = false;
  void box.offsetWidth; box.classList.add("on");
  ALPOP_A?.cancel();
  const sec = demo && ALPOP <= 0 ? 10 : ALPOP;
  ALPOP_A = null;
  box.querySelector(".ap-b").hidden = sec < 0;
  if (sec > 0) {
    ALPOP_A = box.querySelector(".ap-b").animate([{ transform: "scaleX(1)" }, { transform: "scaleX(0)" }], { duration: sec * 1000, fill: "forwards" });
    ALPOP_A.onfinish = alertPopClose;
    if (box.matches(":hover")) ALPOP_A.pause();
  }
}
function alertPopClose() {
  const box = $("alpop");
  if (box.hidden) return;
  if (ALPOP_A) { ALPOP_A.onfinish = null; ALPOP_A.cancel(); ALPOP_A = null; }
  box.classList.remove("on");
  setTimeout(() => { if (!box.classList.contains("on")) box.hidden = true; }, 260);
}
$("alpop").onclick = alertPopClose;
$("alpop").onpointerenter = () => ALPOP_A?.pause();
$("alpop").onpointerleave = () => ALPOP_A?.play();
document.addEventListener("keydown", ev => { if (ev.key === "Escape" && !$("alpop").hidden) { ev.stopImmediatePropagation(); alertPopClose(); } }, true);
document.addEventListener("visibilitychange", () => { if (!document.hidden && ALPOP_WAIT) { const w = ALPOP_WAIT; ALPOP_WAIT = null; alertPop(...w); } });
const popDemo = () => alertPop([{ r: "산청동남부", n: "강풍주의보", v: 1, how: "발효" }], [], ALERTS && !ALERTS.err ? ALERTS : null, true);
