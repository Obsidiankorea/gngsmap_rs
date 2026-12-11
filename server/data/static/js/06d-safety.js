"use strict";
/* ── 재난안전데이터공유플랫폼 — 레이어 셋: 산사태(J) · 위험저수지(K) · 침수흔적(N) ─────────────────────────
   서버가 받아 둔 것(/api/safety · /api/safety/flood)을 그린다. 셋은 따로 켜고 끈다(자료 한 번 받아 나눠 쓴다).
   산사태 — 예보(시장 · 군수 발령) · 예측(산림청)이 걸린 시군에 갈색 테두리 + 이름 위 딱지. 서버는 호우 · 태풍 특보 때(또는 '늘 받기')만 받는다.
   위험저수지 — 계측기 세모(발령 중이면 단계 색). 침수흔적 — 2002~ 과거 침수 구역 옅은 파랑 면. */
let SAF = null, SAF_FL = null, SAF_T = 0, SAF_HIT = [], SAF_V = null;   // SAF_V = 산사태취약지역(한 번만 받는다)
const SAF_IDS = ["slide", "reservoir", "flood"];
const SAF_C = ["var(--ink-3)", "var(--rv-1)", "var(--rv-2)", "var(--rv-3)", "var(--rv-4)", "var(--rv-4)"];   // 저수지 관심 · 주의 · 경계 · 심각 · 대피
const safAny = () => SAF_IDS.some(id => OV.has(id));
/* 산사태취약지역 마름모 — 우려지역 지구 패널에서 켜고 끈다(이 브라우저 기억). 산사태 레이어나 우려지역 지구 레이어가 켜져 있을 때 보인다 */
let SAF_VON = true;
try { SAF_VON = localStorage.getItem("gn-vuln") !== "0"; } catch {}
const vulnOn = () => SAF_VON && !CASE && (OV.has("slide") || OV.has("district"));
async function loadVuln() {
  if (!vulnOn() || SAF_V) return;
  try { SAF_V = (await getJson("/api/slide/vuln")).rows || []; } catch { SAF_V = []; }
  drawSafety(); districtLegend();
}
function safVuln() {                                     // 토석류 노랑 · 산사태 빨강. 고른 시군만(전체면 다) — 2,500곳이라 가려 그린다
  if (!vulnOn() || !SAF_V?.length || !V || !V.s) return "";
  const r = Math.max(2.2, Math.min(5, V.u * 0.55));
  let o = "";
  for (const s of SAF_V) {
    if (!selHas(s.sg)) continue;
    const [c, rr] = LCCF(s.p[1], s.p[0]), x = V.toX(c), y = V.toY(rr);
    o += `<path class="sfv${s.ty === "산사태" ? " s" : ""}" d="M${x.toFixed(1)},${(y - r).toFixed(1)}l${r.toFixed(1)},${r.toFixed(1)}l${(-r).toFixed(1)},${r.toFixed(1)}l${(-r).toFixed(1)},${(-r).toFixed(1)}Z"/>`;
    SAF_HIT.push({ x, y, rr: Math.max(r, 5), v: s });
  }
  return o;
}
/* 침수흔적 깊이 색(범례 토글, 이 브라우저 기억) — 침수심(m) 다섯 단계. 청색 강수 위라 하늘 → 노랑 → 주황 → 빨강 → 자주 */
let SAF_DEP = false;
try { SAF_DEP = localStorage.getItem("gn-flood-dep") === "1"; } catch {}
const FL_DEP = [[0.5, "#7FE3F0", "0.5m 미만"], [1, "#F5E663", "0.5~1m"], [2, "#F5A142", "1~2m"], [3, "#EF5B4C", "2~3m"], [99, "#D05BE6", "3m 이상"]];
const flDepExpr = () => ["case", ["<", ["get", "dep"], 0], "#9AA3B2",
  ["step", ["get", "dep"], FL_DEP[0][1], ...FL_DEP.slice(0, -1).flatMap(([v], k) => [v, FL_DEP[k + 1][1]])]];
/* ── 산림청 산사태정보시스템(/api/sansatai) — 레이어 '산사태'(J)에 같이 ─────────────────────────────
   강우반영 산사태위험도: 서버가 산림청 등급 격자를 우리 500m 칸 그림으로 바꿔 둔다 → 강수 격자처럼 GL 'slrisk' 층에 그대로 얹는다.
   보기: 등급을 낱낱이 고른다(1~5 칩, 여럿) — 기본 1~3등급(평시엔 거의 다 5등급이라 산지가 온통 파랗게 덮인다) · 전체(산림청 화면과 같게).
   이 브라우저 기억(gn-sst-g = "1,2,3"; 옛 gn-sst-max 3 → 1~3, 5 → 전체 로 옮긴다) */
let SST = null, SST_IMG = null, SST_KEY = "";
let SST_G = new Set([1, 2, 3]);
try {
  const g = localStorage.getItem("gn-sst-g"), m = +localStorage.getItem("gn-sst-max");
  if (g != null) SST_G = new Set(g.split(",").map(Number).filter(x => x >= 1 && x <= 5));
  else if (m >= 1 && m <= 5) SST_G = new Set([1, 2, 3, 4, 5].filter(x => x <= m));
} catch {}
const SST_C = ["", "#FF0000", "#FFC900", "#B6FF8E", "#30C2FF", "#0000FF"];
const sstQ = () => [...SST_G].sort().join(",");             // risk.png 의 g= · 그림 열쇠
function sstSetG(gs) {
  SST_G = new Set(gs);
  try { localStorage.setItem("gn-sst-g", sstQ()); localStorage.removeItem("gn-sst-max"); } catch {}
}
async function loadSansatai() {
  if (!OV.has("slide") || CASE) { SST_IMG = null; return; }
  try { SST = await getJson("/api/sansatai"); } catch (e) { SST = { fail: e.message }; }
  const anal = SST?.risk?.anal, q = sstQ();
  if (!anal || !q) { SST_IMG = null; return; }               // 하나도 안 골랐으면 그림 없음
  const key = `${anal}-g${q}`;
  if (SST_IMG && SST_IMG.dataset.key === key) return;
  const img = new Image();
  img.dataset.key = key;
  await new Promise(ok => { img.onload = ok; img.onerror = ok; img.src = `/api/sansatai/risk.png?anal=${anal}&g=${q}&res=100`; });
  SST_IMG = img.naturalWidth ? img : null;
}
/* 자료 기준시각 — 서버 시각 글('2026-12-07T18:12:00' · '2026-12-07 18:00', 한국 시각)을 이 브라우저 시각으로 읽어 몇 분 전인지.
   old(분)보다 오래면 stale(빨강) */
function sstAge(t, old) {
  const d = t ? new Date(String(t).replace(" ", "T")) : null;
  if (!d || isNaN(d)) return null;
  const m = Math.max(0, Math.round((Date.now() - d) / 60000));
  return { m, txt: m < 60 ? `${m}분 전` : m < 2880 ? `${Math.floor(m / 60)}시간 ${m % 60}분 전` : `${Math.floor(m / 1440)}일 전`, stale: m > old };
}
/* '받음 18:12 · 23분 전' — 서버가 그 자료를 마지막으로 받은 시각(SST.at[k]) */
function sstGot(k, old) {
  const t = SST?.at?.[k], a = sstAge(t, old);
  if (!a) return `<div class="nt ref">받은 시각 모름</div>`;
  return `<div class="nt ref${a.stale ? " w" : ""}" title="서버가 산림청에서 마지막으로 받은 시각">받음 ${escH(String(t).slice(5, 16).replace("T", " "))} · ${a.txt}${a.stale ? " — 오래됨" : ""}</div>`;
}
function sstDraw() {
  if (!GL_OK || !META?.grids?.hr) return;
  const on = OV.has("slide") && !CASE && SST_IMG;
  const key = on ? SST_IMG.dataset.key : "";
  if (key === SST_KEY) return;
  SST_KEY = key;
  if (!on) { glCanvas("slrisk"); return; }
  // 그림은 100m 칸(500m 칸 × 5) — 캔버스는 그림 크기, 네 모서리는 500m 격자 범위(hr bbox) 그대로
  const hb = META.grids.hr;
  glCanvas("slrisk", SST_IMG.naturalWidth, SST_IMG.naturalHeight, c => { c.imageSmoothingEnabled = false; c.drawImage(SST_IMG, 0, 0); },
    gridCorners({ grid: "hr", w: hb.w, h: hb.h }));
}
function sstBody() {
  const dot = c => `<i class="dt" style="background:${c}"></i>`;
  const row = (c, b, s, e) => `<div class="rr">${dot(c)}<b>${escH(b)}</b><span>${escH(s)}</span><em>${escH(e)}</em></div>`;
  if (!SST) return `<div class="sec">강우반영 산사태위험도 (산림청)</div><div class="nt">읽는 중…</div>`;
  if (SST.fail) return `<div class="sec">강우반영 산사태위험도 (산림청)</div><div class="nt w">불러오지 못했다 — ${escH(SST.fail)}</div>`;
  const r = SST.risk, LV = ["", "var(--lv-watch)", "var(--lv-warn)", "var(--lv-warn)"];
  let o = `<div class="sec">강우반영 산사태위험도 (산림청 · 매시)</div>`;
  if (!r) o += `<div class="nt w">${escH(SST.err?.risk || "아직 받지 않았다")}</div>`;
  else {
    const km = v => `${(+v).toLocaleString(undefined, { maximumFractionDigits: v < 10 ? 2 : 0 })}㎢`;
    const gs = [1, 2, 3, 4, 5].filter(g => SST_G.has(g)), q = sstQ();
    // 기준시각 — 분석 시각(산림청은 매시) · 서버가 받은 시각 · 분석 뒤 몇 분. 분석이 2시간 넘었거나 받기가 30분 넘게 멈췄으면 빨강
    const ra = sstAge(r.at, 120), ga = sstAge(SST.at?.risk, 30), stale = ra?.stale || ga?.stale;
    o += `<div class="sref${stale ? " w" : ""}" title="분석 = 산림청이 위험도를 센 시각(매시) · 받음 = 이 서버가 마지막으로 받은 시각">기준 분석 ${escH(r.at.slice(5, 16))}`
      + ` · 받음 ${SST.at?.risk ? escH(String(SST.at.risk).slice(11, 16)) : "모름"}${ra ? ` · ${ra.txt}` : ""}${stale ? " — 오래됨" : ""}</div>`;
    if (SST.err?.risk) o += `<div class="nt w">마지막 받기 실패 — ${escH(SST.err.risk)}</div>`;
    o += `<div class="sstg" role="group" aria-label="지도에 보일 등급(여럿 고름)">${[1, 2, 3, 4, 5].map(g =>
        `<label class="${SST_G.has(g) ? "on" : ""}"><input type="checkbox" data-sg="${g}"${SST_G.has(g) ? " checked" : ""}>${dot(SST_C[g])}${g}등급</label>`).join("")}</div>`
      + `<div class="seg sfm"><button data-sq="1,2,3" class="${q === "1,2,3" ? "on" : ""}">1~3등급</button><button data-sq="1,2,3,4,5" class="${q === "1,2,3,4,5" ? "on" : ""}">전체(산림청과 같게)</button></div>`;
    if (!gs.length) o += `<div class="nt w">고른 등급이 없다 — 지도에 위험도를 그리지 않는다</div>`;
    else {
      o += `<div class="nt">경남 ${gs.map(g => `${g}등급 ${r.gn ? km(r.gn[g - 1]) : "-"}`).join(" · ")} (100m 칸 면적)</div>`;
      // 시군별 고른 등급 면적 — 낮은(위험한) 등급 면적이 큰 순. 시군 표(r.sigun)가 없던 옛 자료는 1 · 2등급(top)만
      const rows = r.sigun ? Object.entries(r.sigun).filter(([n, v]) => n !== "경남" && selHas(n) && gs.some(g => v[g - 1] > 0))
          .sort(([, a], [, b]) => { for (const g of gs) if (a[g - 1] !== b[g - 1]) return b[g - 1] - a[g - 1]; return 0; })
          .map(([n, v]) => { const has = gs.filter(g => v[g - 1] > 0);
            return row(SST_C[has[0]], n, has.slice(0, 3).map(g => `${g}등급 ${km(v[g - 1])}`).join(" · ") + (has.length > 3 ? " …" : ""), ""); })
        : (r.top || []).filter(t => selHas(t.sigun)).map(t => row(SST_C[t.g1 ? 1 : 2], t.sigun, `1등급 ${km(t.g1)} · 2등급 ${km(t.g2)}`, ""));
      o += rows.length ? rows.slice(0, 6).join("") : `<div class="nt">${gs.join(" · ")}등급 걸린 시군 없음</div>`;
    }
  }
  o += `<div class="sec">예측 대비 발령 (산림청 시스템)</div>`;
  if (!SST.login) return o + `<div class="nt w">계정이 없다 — 설정 › 시스템 › API 키 › 산사태정보시스템 아이디 · 비밀번호</div>`;
  if (SST.err?.login) return o + `<div class="nt w">${escH(SST.err.login)}</div>`;
  const un = (SST.unissued || []).filter(s => selHas(s.sigun)), st = (SST.status || []).filter(s => selHas(s.sigun) && s.issued);
  o += un.length ? un.map(s => row(LV[s.lv], s.sigun, `예측 ${s.name} — 발령 없음`, `분석 ${String(s.anal || "").slice(5)}`)).join("")
    : `<div class="nt">예측이 걸리고 발령이 없는 시군 없음</div>`;
  o += st.map(s => row(LV[s.lv], s.sigun, `예측 ${s.name} · 발령 ${s.issued}`, String(s.issued_at || "").slice(5))).join("");
  o += sstGot("status", 30);
  const pr = (SST.pred || []).filter(p => selHas(p.sigun));
  const last = pr.reduce((m, p) => (p.anal > m ? p.anal : m), "");
  const now = pr.filter(p => p.anal === last);
  o += `<div class="sec">실황 · 예측 읍면동 (지난 6시간)</div>`
    + (now.length ? now.map(p => row(LV[p.lv], `${p.sigun} ${p.kind}`, p.name, p.emd.slice(0, 6).join(" · ") + (p.emd.length > 6 ? ` 외 ${p.emd.length - 6}` : ""))).join("")
      + `<div class="nt">분석 ${escH(last.slice(5))}시 기준</div>`
      : `<div class="nt">지난 6시간 걸린 곳 없음</div>`);
  o += sstGot("pred", 30);
  const mtn = (SST.mtn || []).filter(m => m.mm > 0 && selHas(m.sigun)).sort((a, b) => b.mm - a.mm).slice(0, 5);
  if (mtn.length) o += `<div class="sec">산악기상 시간 강우 (산림청 관측소)</div>` + mtn.map(m => row("var(--ink-3)", m.name, `${m.mm}mm`, m.at.slice(11))).join("") + sstGot("mtn", 30);
  // 산불지역 임시 권역(2-5 · 4-3 · 4-4) — 기준이 낮아 같은 비에 예측정보가 먼저 뜬다. 서버가 한 달에 한 번 확인한다
  const z = SST.zones;
  o += `<div class="sec">산불지역 임시 권역 (산림청 KLES · 월 1회 확인)</div>`;
  if (!z) o += `<div class="nt">${escH(SST.err?.zones || "아직 확인 전 — 계정이 있으면 한 달에 한 번 받는다")}</div>`;
  else {
    const fmt = v => Array.isArray(v) ? v.join("/") : (v ?? "-");
    const tz = Object.entries(z.temp || {});
    o += tz.length ? tz.map(([id, sg]) => { const d = z.zones?.[id] || {};
      return row("var(--lv-warn)", `${id} 권역`, `주의보 ${fmt(d.watch)} · 경보 ${fmt(d.warn)} (토양함수지수)`, sg.join(" · ")); }).join("")
      : `<div class="nt">경남에 임시 권역 없음</div>`;
    const ch = z.last_change;
    if (ch?.changes?.length) o += `<div class="nt w">${escH(String(ch.at || "").slice(0, 10))} 바뀜 — ${ch.changes.map(escH).join(" / ")}</div>`;
    const za = sstAge(z.checked, 60 * 24 * 40);   // 한 달에 한 번 — 40일 넘으면 빨강
    o += `<div class="nt ref${za?.stale ? " w" : ""}">확인 ${escH(String(z.checked || "").slice(0, 16).replace("T", " "))}${za ? ` · ${za.txt}` : ""}${z.intro ? ` · 「${escH(z.intro)}」` : ""}</div>`;
    if (SST.err?.zones) o += `<div class="nt w">마지막 확인 실패 — ${escH(SST.err.zones)}</div>`;
  }
  return o;
}
async function loadSafety() {
  clearTimeout(SAF_T);
  if (!safAny() || CASE) { SAF = null; SST_IMG = null; drawAlerts(); drawSafety(); renderSafetyLegend(); renderLyIcons(); loadVuln(); return; }
  try { SAF = await getJson("/api/safety"); } catch (e) { SAF = { fail: e.message }; }
  await loadSansatai();
  await loadVuln();
  if (OV.has("flood") && !SAF_FL && SAF?.flood) { try { SAF_FL = await getJson("/api/safety/flood"); } catch { SAF_FL = []; } }
  drawAlerts(); drawSafety(); renderSafetyLegend(); renderLyIcons();   // 산사태 딱지가 생기면 특보 딱지 크기 · 기온 자리가 바뀐다
  SAF_T = setTimeout(loadSafety, 5 * 60 * 1000);
}
/* 시군마다 지금 걸린 산사태 예보 · 예측 중 센 것 */
/* 예보(시장 · 군수 발령)와 예측(산림청)을 따로 — 예보는 이름 테두리, 예측은 이름 옆 산 그림 */
function safSlideOf(list) {
  const by = {};
  for (const r of list || []) if (r.on && (!by[r.sigun] || r.lv > by[r.sigun].lv)) by[r.sigun] = r;
  return by;
}
function safSlide() {
  const by = {};
  for (const [src, list] of [["예보", SAF?.fcst], ["예측", SAF?.pred]])
    for (const r of list || []) if (r.on && (!by[r.sigun] || r.lv > by[r.sigun].lv)) by[r.sigun] = { ...r, src };
  return by;
}
const safOn = () => (SAF?.res || []).filter(r => r.on && selHas(r.sigun));
/* 레이어 아이콘 숫자 — 산사태는 걸린 시군 수, 저수지는 발령 중 계측기 수 */
const safCount = id => (id === "slide" ? Object.keys(safSlide()).filter(selHas).length : id === "reservoir" ? safOn().length : 0);
function drawSafety() {
  const g = $("safg");
  if (!g) return;
  SAF_HIT = [];
  // 침수흔적 면은 GL 층 'flood'(01b) — 고리 첫째가 바깥, 나머지는 구멍
  const fl = safAny() && SAF && !SAF.fail && OV.has("flood") ? SAF_FL || null : null;
  glData("flood", fl, () => (fl || []).map((f, i) => glF(glPoly(f.r.map(ring => ring.map(p => LCCF(p[0], p[1])))), { i, dep: isFinite(parseFloat(f.dep)) ? parseFloat(f.dep) : -1 })));
  if (GL_OK) {
    GL.setPaintProperty("flood", "fill-color", SAF_DEP ? flDepExpr() : cssVal("var(--sf-flood)"));
    GL.setPaintProperty("flood", "fill-opacity", SAF_DEP ? 0.5 : 0.22);
    GL.setPaintProperty("flood-line", "line-color", SAF_DEP ? flDepExpr() : cssVal("var(--sf-flood)"));
  }
  sstDraw();
  if (!safAny() || !V || !V.s || !SAF || SAF.fail) { g.innerHTML = safVuln(); return; }
  const out = [], badges = [], pts = [];
  if (OV.has("slide")) {
    // 예보(발령) — 이름 테두리(시군 경계 갈색 테두리는 호우특보 경계와 헷갈려 뺐다, 11-08). 예측(산림청) — 이름 오른쪽 산 그림. 예전 '산사태주의보(예측)' 글 딱지는 특보 딱지와 겹쳐 뺐다(11-08)
    const fc = safSlideOf(SAF.fcst), pr = safSlideOf(SAF.pred);
    for (const sig of new Set([...Object.keys(fc), ...Object.keys(pr)])) {
      const ft = FEAT.find(f => f.properties.sigun === sig);
      if (!ft) continue;
      const cx = V.toX(ft.properties.lx), cy = V.toY(ft.properties.ly), hw = sig.length * FSN * 0.52 + 4, hh = FSN * 0.74;   // 이름 글자 테두리(halo)보다 바깥
      if (fc[sig]) {
        badges.push(`<rect class="sfn l${fc[sig].lv}" x="${(cx - hw).toFixed(1)}" y="${(cy - hh).toFixed(1)}" width="${(hw * 2).toFixed(1)}" height="${(hh * 2).toFixed(1)}" rx="4"><title>산사태${fc[sig].kind} 발령(시장 · 군수) ${fc[sig].at || ""}</title></rect>`);
      }
      if (pr[sig]) {
        const s = FSN * 0.95 / 24, x = cx + hw + (fc[sig] ? 5 : 1), y = cy - FSN * 0.5;
        badges.push(`<g class="sfm l${pr[sig].lv}" transform="translate(${x.toFixed(1)},${y.toFixed(1)}) scale(${s.toFixed(3)})"><title>산림청 산사태 예측 — ${pr[sig].kind} ${pr[sig].at || ""}</title>`
          + `<rect x="0" y="2" width="24" height="20" rx="4"/><path d="M3 19 9.5 8l3.5 6 2-3 6 8z"/></g>`);
      }
    }
  }
  if (OV.has("reservoir")) {
    const r0 = Math.max(4.5, Math.min(9, V.u));
    for (const s of (SAF.res || []).slice().sort((a, b) => a.on - b.on || a.lv - b.lv)) {
      const [c, rr] = LCCF(s.lon, s.lat), x = V.toX(c), y = V.toY(rr), r = s.on ? r0 : r0 * 0.7;
      const dim = selOn() && s.sigun && !isSel(s.sigun) ? " dim" : "";
      pts.push(`<path class="sfr${s.on ? " on" : ""}${dim}" d="M${x.toFixed(1)},${(y - r).toFixed(1)}L${(x + r * 0.9).toFixed(1)},${(y + r * 0.65).toFixed(1)}L${(x - r * 0.9).toFixed(1)},${(y + r * 0.65).toFixed(1)}Z"`
        + (s.on ? ` style="fill:${SAF_C[s.lv] || SAF_C[0]}"` : "") + "/>");
      SAF_HIT.push({ x, y, rr: Math.max(r, 7), s });
    }
  }
  g.innerHTML = out.join("") + safVuln() + pts.join("") + badges.join("");
  drawHeat();                                  // 기온은 이름 밑 딱지들 다음 줄(05 nameStack)
}
/* 마우스 — 저수지 계측기가 먼저, 아니면 침수흔적 면 */
function safetyAt(mx, my) {
  if (!V || !(OV.has("reservoir") || OV.has("flood") || OV.has("slide") || vulnOn())) return null;
  let best = null, bd = Infinity;
  for (const h of SAF_HIT) {
    const dd = (h.x - mx) ** 2 + (h.y - my) ** 2;
    if (dd <= (h.rr * 1.5) ** 2 && dd < bd) { bd = dd; best = h.v ? { vuln: h.v } : { res: h.s }; }
  }
  if (best) return best;
  const f = OV.has("flood") && GL_OK ? GL.queryRenderedFeatures([mx, my], { layers: ["flood"] })[0] : null;
  return f ? { flood: SAF_FL[f.properties.i] } : null;
}
/* 저수지 계측 글 → 단계 띠. 「(현수위) 201.35m, 관심: 207.3m 이하, 주의: 208.7m 이하, 경계: 209.8m 이하, 심각: 209.8m 초과 (한국농어촌공사: 경남 진주.산청지사)」
   관심 ≤A < 주의 ≤B < 경계 ≤C < 심각. 하천 수위 띠(.rvb)와 같은 꼴 — ▼ 가 지금 수위. 꼴이 다르면 null(글 그대로) */
function resParse(cn) {
  const t = String(cn || ""), num = k => { const m = t.match(new RegExp(k + "\\s*:\\s*(-?[\\d.]+)\\s*m")); return m ? +m[1] : null; };
  const vm = t.match(/\(현수위\)\s*(-?[\d.]+)\s*m/);
  const cuts = ["관심", "주의", "경계"].map(num);
  if (!vm || cuts.some(x => x == null || !isFinite(x))) return null;
  const who = (t.match(/\(([^()]*)\)\s*$/) || [])[1] || "";
  return { v: +vm[1], cuts, who: who.replace(/^한국농어촌공사\s*:\s*/, "농어촌공사 ") };
}
/* 계측 기록이 몇 시간 전인가 — 'YYYY-MM-DD HH:MM'(한국 시각). 못 읽으면 0 */
function resAgeH(at) {
  const m = String(at || "").match(/^(\d{4})-(\d\d)-(\d\d) (\d\d):(\d\d)/);
  if (!m) return 0;
  const t = Date.UTC(+m[1], m[2] - 1, +m[3], m[4] - 9, +m[5]);
  return Math.max(0, (Date.now() - t) / 36e5);
}
const resAgeTxt = h => h >= 48 ? `${Math.floor(h / 24)}일` : `${Math.floor(h)}시간`;
function resGauge(cn) {
  const r = resParse(cn);
  if (!r) return null;
  const [a, b, c] = r.cuts, v = r.v, span = Math.max(c - a, 0.5);
  const lo = Math.min(v, a - span), hi = Math.max(v, c + span * 0.35), pc = x => ((x - lo) / (hi - lo) * 100).toFixed(1);
  const st = v <= a ? 1 : v <= b ? 2 : v <= c ? 3 : 4, NM = ["", "관심", "주의", "경계", "심각"];
  const segs = [[lo, a, 1], [a, b, 2], [b, c, 3], [c, hi, 4]].map(([x, y, i]) => `<i style="flex:${Math.max(y - x, 0)};background:${SAF_C[i]}${i === 1 ? ";opacity:.45" : ""}"></i>`).join("");
  let last = -99;
  const labs = [a, b, c].filter(x => { const p = +pc(x), ok = p - last >= 9; if (ok) last = p; return ok; });
  const gap = st < 4 ? r.cuts[st - 1] - v : v - c;
  const nx = st === 4 ? `심각 수위를 ${gap.toFixed(2)} m 넘음` : gap < 0.005 ? `${NM[st + 1]} 수위에 닿음` : `${NM[st + 1]}까지 ${gap.toFixed(2)} m`;
  const band = (n, txt, i) => `<span><i class="dt" style="background:${SAF_C[i]}"></i>${n} ${txt}</span>`;
  return {
    who: r.who,
    html: `<div class="d"><b>현수위 ${v} m</b> · <b style="color:${SAF_C[st]}">${NM[st]} 구간</b> · ${nx}</div>`
      + `<div class="rvb"><u style="left:${pc(v)}%"></u><div class="b">${segs}</div>${labs.map(x => `<span style="left:${pc(x)}%">${x}</span>`).join("")}</div>`
      + `<div class="d rsk">${band("관심", `≤${a}`, 1)}${band("주의", `≤${b}`, 2)}${band("경계", `≤${c}`, 3)}${band("심각", `>${c}`, 4)}</div>`,
  };
}
function safetyTip(h) {
  if (h.vuln) {
    const v = h.vuln;
    return `<b>산사태취약지역 · ${escH(v.ty)}</b><div class="d">${escH(v.sg)} ${escH(v.emd)} ${escH(v.ri)} ${escH(v.jb)}${v.a ? ` · 지정면적 ${v.a.toLocaleString()}㎡` : ""}</div>`
      + (v.sh ? `<div class="d">지정대피소 ${escH(v.sh)}</div>` : "")
      + `<div class="d">「산림재난방지법」 제22조로 지정 · 고시(산림부서 소관) — 인명피해 우려지역 지구와는 다른 명단이고, 판정 % · 알림은 없다</div>`
      + `<div class="d">경상남도 지정현황 2026-05-01(공공데이터포털) — 자리는 지번을 좌표로 바꾼 것이라 필지 가운데쯤이다</div>`;
  }
  if (h.res) {
    const s = h.res, g = resGauge(s.cn), age = resAgeH(s.at), stale = age > 72;
    return `<div class="rstip${stale ? " stale" : ""}"><b>${escH(s.name)}</b> · ${s.on ? `<b style="color:${SAF_C[s.lv]}">${escH(s.lvn)} 발령 중</b>` : s.old ? `${escH(s.lvn)} 발령 기록 — 해제 없이 ${s.days}일 지남` : `${escH(s.lvn)} 해제`}`
      + (stale ? `<div class="old">⚠ 오래된 값 — ${resAgeTxt(age)} 전 기록(지금 수위가 아니다)</div>` : "")
      + (g ? `<div class="gz">${g.html}</div>` : s.cn ? `<div class="d">${escH(s.cn)}</div>` : "")
      + `<div class="d">${s.sigun || ""} · 위험저수지 계측기 · ${escH(s.at)} 기준${g?.who ? ` · ${escH(g.who)}` : ""}</div>`
      + `<div class="d">계측기 고장 등으로 잘못 잴 수 있다 — 해제 기록 없이 72시간 넘은 발령은 지금 발령으로 보지 않는다(산사태 예보와 같은 규칙)</div></div>`;
  }
  const f = h.flood, d = String(f.d || "").replace(/(\d{4})(\d\d)(\d\d)/g, "$1.$2.$3");
  return `<b>침수흔적 · ${escH(f.yr || "")}</b>${f.dep != null ? ` · 침수심 ${f.dep} m` : ""}<div class="d">${escH(f.nm || "")}</div>`
    + `<div class="d">${f.sigun || ""} · ${escH(d)}${f.cs ? ` · ${escH(f.cs)}` : ""}</div>`;
}
TIPS.set("slide-now", `재난안전데이터공유플랫폼(행정안전부) 자료 — 전국을 다 받아 경남만 남긴다(키마다 하루 1000건).<br>
  <b>산사태 예보</b>는 시장 · 군수가 낸 주의보 · 경보 기록 — 발령 뒤 해제가 없으면 '발령 중'(72시간까지). <b>예측</b>은 산림청 예측정보 — 분석 뒤 하루만 '지금'으로 본다(몇 시간 앞 예측인지는 받지 못한다).<br>
  서버는 <b>경남에 호우 · 태풍 특보가 있을 때만</b> 받는다(예보 10분 · 예측 30분). '늘 받기'를 누르면 특보가 없어도 받는다.<br>
  <b>강우반영 산사태위험도</b>(아래)는 산림청 산사태정보시스템이 매시 낸 등급 격자(원본 약 10m)를 100m 칸으로 옮긴 것 — 산림청 화면과 같은 5색으로 지도에 얹는다. 면적은 100m 칸 수 × 0.01㎢.
  <b>예측 대비 발령 · 읍면동</b>은 같은 시스템에 경상남도 계정으로 로그인해 받는다(10분마다).`);
TIPS.set("reservoir-now", `재해위험 저수지 계측기(수위계 · 경사계) 경보 — 재난안전데이터공유플랫폼, 30분마다.<br>
  마지막 기록이 발령이면 세모를 단계 색(관심 · 주의 · 경계 · 심각 · 대피)으로, 해제면 회색으로. 계측기 고장으로 잘못 잴 수 있고 해제를 못 받은 발령도 남아 있다 — 시각을 같이 본다.`);
TIPS.set("flood-now", `2002년부터 실제 침수된 구역(행정안전부 침수흔적도) — 옅은 파랑 면. 7일마다 받는다. 면에 마우스를 올리면 해 · 재해 이름 · 침수심 · 원인.`);
function renderSafetyLegend() {
  for (const id of SAF_IDS) safLegend(id);
}
function safLegend(id) {
  const box = $(`ly-${id}`);
  if (!box) return;
  if (!OV.has(id)) { box.hidden = true; return; }
  box.hidden = LY_OPEN !== id;
  if (box.hidden) return;
  const dot = c => `<i class="dt" style="background:${c}"></i>`, SL = ["var(--ink-3)", "var(--lv-watch)", "var(--lv-warn)"];
  const row = (c, b, s, e) => `<div class="rr">${dot(c)}<b>${escH(b)}</b><span>${escH(s)}</span><em>${escH(e)}</em></div>`;
  const KEY = { slide: ["fcst", "pred"], reservoir: ["res"], flood: ["flood"] }[id];
  const TITLE = { slide: "산사태 예보 · 예측", reservoir: "위험저수지 계측기", flood: "침수흔적" }[id];
  let body;
  if (!SAF) body = `<div class="nt">읽는 중…</div>`;
  else if (SAF.fail) body = `<div class="nt w">불러오지 못했다 — ${escH(SAF.fail)}</div>`;
  else if (SAF.demo && !KEY.some(k => SAF.keys?.[k])) body = `<div class="nt w">시연 서버는 이 자료를 받지 않는다(이 시연에 가상 장면이 없다).</div>`;
  else if (!KEY.some(k => SAF.keys?.[k])) body = `<div class="nt w">키가 없다 — 설정 › 시스템 › API 키 › 재난안전데이터 · ${TITLE}.</div>`;
  else {
    const errs = KEY.filter(k => SAF.err?.[k]).map(k => `<div class="nt w">${escH(SAF.err[k])}</div>`).join("");
    if (id === "slide") {
      const sl = SAF.slide || {};
      const fc = (SAF.fcst || []).filter(r => selHas(r.sigun)), fcOn = fc.filter(r => r.on);
      const fcPast = fc.filter(r => !r.on).sort((a, b) => b.at.localeCompare(a.at)).slice(0, 3);
      const pr = (SAF.pred || []).filter(r => selHas(r.sigun)), prOn = pr.filter(r => r.on);
      const got = SAF.at?.fcst ? `마지막으로 받은 때 ${SAF.at.fcst.slice(5, 16).replace("T", " ")}` : "아직 받지 않았다";
      body = `<div class="nt">${sl.why ? `<b>받는 중</b> — ${escH(sl.why)}` : `<b>안 받는 중</b> — 경남에 호우 · 태풍 특보가 없다`} · ${got}</div>`
        + `<div class="seg sfm"><button data-sm="auto" class="${sl.mode !== "on" ? "on" : ""}">특보 때만</button><button data-sm="on" class="${sl.mode === "on" ? "on" : ""}">늘 받기</button></div>`
        + errs
        + `<div class="sec">산사태 예보 (시장 · 군수 발령)</div>`
        + (fcOn.length ? fcOn.map(r => row(SL[r.lv], r.sigun, `산사태${r.kind}`, `발령 ${r.at.slice(5)}`)).join("") : `<div class="nt">발령 중 없음</div>`)
        + fcPast.map(r => row("var(--ink-3)", r.sigun, `${r.kind} ${r.stts}`, r.at.slice(0, 10))).join("")
        + `<div class="sec">산사태 예측 (산림청)</div>`
        + (prOn.length ? prOn.map(r => row(SL[r.lv], r.sigun, r.kind, `분석 ${r.at.slice(5)}`)).join("")
          : `<div class="nt">지금 걸린 곳 없음${pr[0] ? ` · 경남 마지막 분석 ${pr[0].at.slice(0, 10)}(${escH(pr[0].sigun)})` : ""}</div>`);
    } else if (id === "reservoir") {
      const res = (SAF.res || []).filter(r => selHas(r.sigun)), on = res.filter(r => r.on);
      body = errs + `<div class="nt">경남 계측기 ${res.length}곳 · 발령 중 ${on.length}${SAF.at?.res ? ` · ${SAF.at.res.slice(11, 16)} 받음` : ""}</div>`
        + `<div class="keys2">${["관심", "주의", "경계", "심각", "대피"].map((n, i) => `<span>${dot(SAF_C[i + 1])}${n}</span>`).join("")}<span>${dot(SAF_C[0])}해제</span></div>`
        + (on.length ? `<div class="sec">발령 중</div>` + on.slice(0, 10).map(s => row(SAF_C[s.lv], s.name, s.lvn, `${s.sigun || ""} ${s.at.slice(2, 10)}`)).join("") : `<div class="nt">발령 중 없음</div>`);
    } else {
      const fl = SAF_FL || [], yrs = fl.map(f => +f.yr).filter(Boolean);
      body = errs + `<div class="nt">${fl.length ? `${dot("var(--sf-flood)")}과거 침수 구역 ${fl.length}곳 · ${Math.min(...yrs)}~${Math.max(...yrs)}년${SAF.at?.flood ? ` · ${SAF.at.flood.slice(0, 10)} 받음` : ""}`
        : SAF.flood ? "읽는 중…" : "아직 받지 않았다(키를 넣으면 첫 수집에 몇 분)"}</div>`
        + (fl.length ? `<div class="seg sfm"><button data-fd="0" class="${SAF_DEP ? "" : "on"}">한 색</button><button data-fd="1" class="${SAF_DEP ? "on" : ""}">깊이 색</button></div>`
          + (SAF_DEP ? `<div class="keys2">${FL_DEP.map(([, c, n]) => `<span>${dot(c)}${n}</span>`).join("")}<span>${dot("#9AA3B2")}모름</span></div>`
            + `<div class="nt">침수심 = 그때 실제로 잠긴 깊이(침수흔적도). 같은 곳이 여러 해 겹치면 깊은 것이 위로 보이지 않을 수 있다.</div>` : "") : "");
    }
  }
  box.innerHTML = `<div class="hd2" title="눌러서 닫기"><b>${TITLE}</b><i class="inf" data-tip="${id}-now">i</i></div>` + body
    + (id === "slide" ? sstBody() : "");
  box.querySelector(".hd2").onclick = ev => { if (!ev.target.closest(".inf")) setLyOpen(null); };
  // 산림청 위험도 등급 — 칩(여럿) · 빠른 단추(1~3 · 전체). 고른 것으로 그림을 다시 받는다(그림 열쇠에 고른 등급)
  const sstGo = async gs => { sstSetG(gs); await loadSansatai(); drawSafety(); safLegend("slide"); };
  for (const c of box.querySelectorAll("[data-sg]")) c.onchange = () => {
    const g = +c.dataset.sg, gs = new Set(SST_G);
    if (c.checked) gs.add(g); else gs.delete(g);
    sstGo(gs);
  };
  for (const b of box.querySelectorAll("[data-sq]")) b.onclick = () => sstGo(b.dataset.sq.split(",").map(Number));
  for (const b of box.querySelectorAll("[data-fd]")) b.onclick = () => {
    SAF_DEP = b.dataset.fd === "1";
    try { localStorage.setItem("gn-flood-dep", SAF_DEP ? "1" : "0"); } catch {}
    drawSafety(); safLegend("flood");
  };
  for (const b of box.querySelectorAll("[data-sm]")) b.onclick = async () => {
    b.disabled = true;
    try {
      const r = await fetch("/api/settings/slide", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ mode: b.dataset.sm }) });
      const j = await r.json();
      if (!r.ok) throw new Error(j.detail || r.status);
      SAF = j;
    } catch (e) { SAF = { ...SAF, err: { ...(SAF?.err || {}), fcst: `바꾸지 못했다 — ${e.message}` } }; }
    drawSafety(); renderSafetyLegend(); renderLyIcons();
  };
}
