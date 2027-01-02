"use strict";
/* ── 폭염 화면 · 기온 표시 ─────────────────────────────────────────────────
   제목 앞 아이콘(🌧️ → ☀️ → ❄️ → 바람, M. 오른쪽 클릭 · Shift+M 은 거꾸로)으로 바꾼다. 같은 지도에 시군을 기온 색으로 칠하고 오른쪽 패널만 폭염 카드로.
   레이어 '기온'(E)은 호우 화면에서 시군 이름 밑에 기온만 곁들인다.
   기온은 /api/heat(AWS 정시 관측)만 실제 값. 체감온도 · 사흘 예보는 자료를 붙일 때까지 빈 칸으로 둔다 —
   틀을 미리 보도록 '예시' 단추로만 예시 값을 쓴다(화면에 예시임을 늘 적는다). */
let HEAT = false, COLD = false, GALE = false, HT = null,         // HEAT = 호우가 아닌 화면(폭염 · 겨울 · 강풍이 같은 틀), 그 가운데 COLD 겨울 · GALE 강풍
     HT_T = 0, HT_EX = false, HT_AL = null;
const HT_ST = [25, 28, 31, 33, 35, 37];
const HT_C = ["#3A4A5E", "#6B6A4E", "#A5823A", "#D69A2C", "#EE7A22", "#E2401F", "#D6154A"];
const HT_LO = 20, HT_HI = 40, HT_WATCH = 33, HT_WARN = 35;          // 33 · 35 = 폭염주의보 · 경보 일 최고 체감(2일 이상)
const htCol = v => HT_C[HT_ST.filter(s => v >= s).length];
const htX = v => Math.max(0, Math.min(1, (v - HT_LO) / (HT_HI - HT_LO))) * 100;
const HT_DAY = ["오늘", "내일", "모레"], HT_LV = ["watch", "warn", "severe"];
function htExample() {
  const v = { 밀양: 37.1, 창녕: 36.8, 합천: 36.2, 함안: 36, 의령: 35.9, 김해: 35.6, 진주: 35.4, 양산: 35.2, 산청: 34.9, 창원: 34.8,
              함양: 34.6, 거창: 34.1, 하동: 33.6, 고성: 33.1, 사천: 32.9, 남해: 32.2, 통영: 31.8, 거제: 31.5 };
  const rows = Object.entries(v).map(([s, ta], i) => ({ sigun: s, stn: s, ta, hi: ta + .3, dt: +(((i * 7) % 11 - 4) / 10).toFixed(1),
    d: Array.from({ length: 24 }, (_, h) => +(ta - 8.5 + 8.5 * Math.sin(Math.PI * Math.min(h, 23) / 30)).toFixed(1)) }));
  return { tm: "2026-08-01 15:00", n: 53, rows, ex: true,
    fc: [["밀양", 37, 38, 36], ["창녕", 37, 37, 35], ["합천", 36, 37, 35], ["함안", 36, 36, 34], ["의령", 36, 35, 34], ["김해", 35, 35, 33]] };
}
const htData = () => (HT_EX ? htExample() : HT);
const htAlerts = () => (HT_EX ? [{ name: "폭염경보", lv: "warn", where: ["밀양", "창녕", "합천", "함안"] }, { name: "폭염주의보", lv: "watch", where: ["진주", "의령", "김해", "양산"] }]
  : (HT_AL?.land || []).filter(g => /폭염/.test(g.name)));
/* 특보 칸이 비었을 때의 말 — '없음'은 제때 받은 때만. 아직 안 옴(null) · 못 받음({ err }) · 30분 넘게 묵음을 가른다(폭염 · 겨울 화면이 같이 쓴다) */
const htAlOld = () => {
  const k = String(HT_AL?.base || "").replace(/\D/g, "");
  if (HT_EX || test || CASE || k.length < 12) return "";
  const at = new Date(`${k.slice(0, 4)}-${k.slice(4, 6)}-${k.slice(6, 8)}T${k.slice(8, 10)}:${k.slice(10, 12)}:00+09:00`);
  return NOWD() - at > 30 * 60e3 ? `${md(k)} ${hm(k)}` : "";
};
function htAlNone(what) {
  const old = htAlOld();
  const t = HT_EX ? "" : !HT_AL ? "특보 확인 중" : HT_AL.err ? `특보를 못 받았다 — ${escH(HT_AL.err)}` : old ? `${old}까지는 발효 중인 ${what} 없음 — 그 뒤는 못 받았다` : "";
  return `<div class="ht-none s"><b>${t || `발효 중인 ${what} 없음`}</b></div>`;
}
const htAlTail = () => { const old = htAlOld(); return old ? `<div class="ht-crit">특보는 ${old}에 확인한 것 — 그 뒤는 못 받았다</div>` : ""; };
async function loadHeat() {
  clearTimeout(HT_T);
  if (!HEAT && !OV.has("temp")) { HT = null; drawHeat(); tpList(); marksLate(); return; }
  if (!HEAT) await loadTemp();                             // 호우 화면의 '기온' 층(06i)
  else if (GALE) await loadWind();
  else if (COLD) await loadCold();
  else { try { HT = await getJson("/api/heat"); } catch (e) { HT = { err: e.message, rows: [] }; } }
  if (HEAT) {
    try { const j = test ? testAlerts() : await getJson("/api/alerts"); HT_AL = parseAlerts(j); } catch (e) { HT_AL = { err: e.message }; }
  }
  drawHeat(); tpList(); marksLate(); renderHeat();
  clearTimeout(HT_T);                                      // 그사이 화면을 바꿔 두 번 불렸다 — 시계는 하나만
  HT_T = setTimeout(loadHeat, (GALE ? 2 : 5) * 60 * 1000);
}
/* 화면을 바꿀 때 한 번 — 폭염으로: 붉게 달아오르며 해가 돈다 · 호우로: 화면 가득 빗줄기 · 겨울로: 눈송이 · 강풍으로: 바람 줄기. 누를 때만(켤 때 · 저장 없이 맞출 때는 안 한다) */
function modeFx(kind) {
  const heat = kind === "heat";
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  $("modefx")?.remove();
  const fx = document.createElement("div");
  fx.id = "modefx";
  fx.className = heat ? "sun" : kind === "cold" ? "rain snow" : kind === "gale" ? "wind" : "rain";
  fx.innerHTML = kind === "gale"
    ? Array.from({ length: 46 }, () => `<i style="top:${(Math.random() * 100).toFixed(1)}%;width:${(160 + Math.random() * 340).toFixed(0)}px;animation-delay:${(Math.random() * .6).toFixed(2)}s;animation-duration:${(.5 + Math.random() * .5).toFixed(2)}s"></i>`).join("")
    : heat
    ? `<svg viewBox="-60 -60 120 120"><g class="ray">${Array.from({ length: 12 }, (_, i) => `<rect x="-3" y="-56" width="6" height="18" rx="3" transform="rotate(${i * 30})"/>`).join("")}</g><circle r="30"/></svg>`
    : Array.from({ length: 90 }, () => `<i style="left:${(Math.random() * 100).toFixed(1)}%;animation-delay:${(Math.random() * .7).toFixed(2)}s;animation-duration:${(.45 + Math.random() * .35).toFixed(2)}s;height:${(40 + Math.random() * 70).toFixed(0)}px"></i>`).join("");
  document.body.appendChild(fx);
  $("mode").classList.remove("spin"); void $("mode").offsetWidth; $("mode").classList.add("spin");
  setTimeout(() => fx.remove(), 1700);
}
/* 화면 넷 — 저장 값 gn-map-heat 는 이 차례의 번호. 이름은 아이콘 풍선(06f modeIcon)도 쓴다 */
const MODES = ["rain", "heat", "cold", "gale"], MODE_KO = ["호우", "폭염", "겨울", "강풍"];
const modeNo = () => (!HEAT ? 0 : GALE ? 3 : COLD ? 2 : 1);
function setMode(n, save = true) {
  if (save && modeNo() !== n) modeFx(MODES[n]);
  if (!$("mode-pop").hidden) modePop(false);                 // 목록을 연 채 M 을 눌렀다
  HEAT = n > 0; COLD = n === 2; GALE = n === 3;
  if (save) { try { localStorage.setItem("gn-map-heat", String(n)); } catch {} }
  for (const [c, on] of [["heat", HEAT], ["cold", COLD], ["gale", GALE]]) document.body.classList.toggle(c, on);
  $("ht-ttl").textContent = `${MODE_KO[n]} 상황`;
  modeIcon();                                              // 호우 화면 아이콘은 지금 눈 · 비에 따라(06f)
  if (CUR && V) draw();                                    // 비 격자를 감추거나 다시 깐다(01b glRain)
  loadHeat();
  if (!GALE) loadWind();                                   // 호우 화면의 '바람' 층 — 다른 화면이면 비운다
  renderHeat();
  if (!HEAT) drawHeat();
  if (V) placeSw();
}
/* 지도 — 폭염 화면이면 시군 면 + 큰 숫자, 호우 화면에서 '기온'을 켰으면 시군명 색과 막대(06i) */
/* 기온 글자 자리 — 이름 옆 그림 · 강수 값이 비킨다 */
function tempBoxes() {
  if (!HEAT) return tpBoxes();
  if (COLD) return cdBoxes();
  return !HT ? [] : FEAT.filter(t => t.properties.kind !== "nb").map(({ properties: p }) => {
    const x = V.toX(p.lx), y = V.toY(p.ly), f = FSN; return { x0: x - f * 0.85, x1: x + f * 0.85, y0: y + f * 0.6, y1: y + f * 1.25 }; });
}
function drawHeat() {
  const t = $("tempg");
  if (!t) return;
  const names = tpMap();                                   // 시군명 색 · 막대(다른 화면이면 색을 벗긴다)
  drawWind();
  if (GL_OK && !(COLD && CD_L === "ta")) cdPaint(false);
  if (GALE) return drawGale();
  if (COLD) return drawCold();
  const D = htData(), by = Object.fromEntries((D?.rows || []).map(r => [r.sigun, r]));
  const gn = FEAT.filter(ft => ft.properties.kind !== "nb" && by[ft.properties.sigun]);
  const lvOf = {};                                        // 시군 → 가장 높은 폭염특보(주의보 뒤에 경보가 덮는다)
  for (const g of [...htAlerts()].sort((a, b) => HT_LV.indexOf(a.lv) - HT_LV.indexOf(b.lv)))
    for (const s of g.regs?.map(r => r[0]) ?? g.where) lvOf[s] = g.lv;
  // 면 · 특보 둘레는 GL 층 'heat*'(01b) — 둘레는 면 위 층이라 옆 시군 면에 묻히지 않는다
  const fill = HEAT ? gn.map(ft => [ft, htCol(by[ft.properties.sigun].ta), lvOf[ft.properties.sigun] || ""]) : [];
  glData("heat", fill.map(([ft, c, lv]) => ft.properties.sigun + c + lv).join(), () => fill.map(([ft, col, lv]) => glF(ft.geometry, { col, lv })));
  t.innerHTML = !HEAT ? names : gn.map(ft => {
    const p = ft.properties, r = by[p.sigun], fs = FSN * .78, x = V.toX(p.lx), y = V.toY(p.ly) + FSN * .62 + fs * .62;
    return `<text class="b" x="${x.toFixed(1)}" y="${y.toFixed(1)}" style="font-size:${fs.toFixed(1)}px;stroke-width:${(fs * .2).toFixed(1)}px">${r.ta.toFixed(1)}°</text>`;
  }).join("");
}
function htSpark(d) {
  const pts = d.map((v, i) => (v == null ? null : [i / Math.max(1, d.length - 1) * 100, 24 - htX(v) * .24])).filter(Boolean);
  const y33 = 24 - htX(HT_WATCH) * .24;
  return `<svg viewBox="0 0 100 24" preserveAspectRatio="none" aria-hidden="true"><line class="w" x1="0" x2="100" y1="${y33}" y2="${y33}"/>`
    + `<polyline points="${pts.map(p => p.map(n => n.toFixed(1)).join(",")).join(" ")}"/></svg>`;
}
function renderHeat() {
  if (!HEAT) return;
  if (GALE) return renderGale();
  if (COLD) return renderCold();
  const D = htData(), rows = [...(D?.rows || [])].sort((a, b) => b.ta - a.ta), k = V?.k || 1;
  $("ht-mark").hidden = !HT_EX;
  $("ht-ex").classList.toggle("on", HT_EX); $("ht-ex").setAttribute("aria-pressed", HT_EX);
  // 묵었으면(90분) 날짜와 'N시간 전' + 값은 흐리게. 보기 자료(HT_EX)는 시각이 옛것인 게 정상이다
  const at = !D?.tm ? { old: false, t: "—" } : HT_EX ? { old: false, t: `${D.tm.slice(11, 16)} 관측` } : dataAt(D.tm, 90, " 관측");
  putAt($("ht-bt"), at);
  putAt($("ht-time"), { old: at.old, t: D?.tm ? `${at.t} · AWS ${D.n}곳${HT_EX ? "" : " · 기온 기준(체감온도 연결 전)"}` : "관측 기온 없음" });
  $("ht-b").classList.toggle("oldv", at.old);
  // 아래 두 카드를 먼저 채운다 — 그래야 지금 기온 카드에 남는 높이로 줄 수를 잰다
  $("ht-fb").innerHTML = !D?.fc ? `<div class="ht-none"><b>체감온도 예보 연결 전</b><span>단기예보 기온 · 습도를 받으면 시군별 사흘 최고 체감과 2일 지속 여부가 이 표에 나온다.</span></div>`
    : `<div class="ht-tb"><div class="h"><span></span>${HT_DAY.map(d => `<span>${d}</span>`).join("")}<span>2일 지속</span></div>`
      + D.fc.map(([s, ...d]) => {
        const two = c => d.slice(0, -1).some((v, i) => v >= c && d[i + 1] >= c);
        const lab = two(HT_WARN) ? ["경보선", "w"] : two(HT_WATCH) ? ["주의선", "a"] : ["—", ""];
        return `<div><b>${s}</b>${d.map(v => `<i style="background:${htCol(v)}">${v}</i>`).join("")}<em class="${lab[1]}">${lab[0]}</em></div>`;
      }).join("") + `</div>`;
  const al = htAlerts();
  $("ht-ab").innerHTML = (al.length ? al.map(g => `<div class="ht-al ${g.lv}"><b>${escH(g.name)}</b><span>${g.where.map(escH).join(" · ")}</span></div>`).join("") + htAlTail()
      : htAlNone("폭염특보"))
    + `<div class="ht-crit">주의보 일 최고 체감 33° · 경보 35° — 2일 이상 지속 예상</div>`;
  const body = $("ht-b");
  if (!rows.length) body.innerHTML = `<div class="ht-none"><b>기온 자료가 아직 없다</b><span>${D?.err ? escH(D.err) : "AWS 정시 수집이 돌면 시군별 기온이 여기 나온다."}</span></div>`;
  else {
    const top = rows[0], n33 = rows.filter(r => r.ta >= HT_WATCH).length, n35 = rows.filter(r => r.ta >= HT_WARN).length;
    const kpi = [[`${top.ta.toFixed(1)}°`, `최고 · ${top.sigun}`, top.ta >= HT_WATCH ? htCol(top.ta) : ""], [n35, "35° 이상 시군", n35 ? HT_C[5] : ""], [n33, "33° 이상 시군", n33 ? HT_C[4] : ""]]
      .map(([v, l, c]) => `<div><b${c ? ` style="color:${c}"` : ""}>${v}</b><span>${l}</span></div>`).join("");
    const room = body.clientHeight - 92 * k, rh = Math.max(24 * k, Math.min(38 * k, room / rows.length));
    const all = Math.floor(room / rh) >= rows.length, nr = all ? rows.length : Math.max(1, Math.floor((room - 22 * k) / rh));
    body.innerHTML = `<div class="ht-kpi">${kpi}</div>`
      + `<div class="ht-ax"><span></span><div><i class="l" style="left:${htX(HT_WATCH)}%">주의 33</i><i style="left:${htX(HT_WARN)}%">35 경보</i></div><span></span><span>24시간</span></div>`
      + rows.slice(0, nr).map((r, i) => `<div class="hr det" data-s="${r.sigun}" style="height:${rh.toFixed(1)}px" title="${r.sigun} ${escH(r.stn)} — 지금 ${r.ta.toFixed(1)}℃ · 오늘 최고 ${r.hi.toFixed(1)}℃">`
        + `<div class="nm2">${i < 3 ? `<span class="rk">${i + 1}</span>` : ""}<small>${r.sigun}</small>${escH(r.stn)}</div>`
        + `<div class="hb"><u style="width:${htX(r.ta).toFixed(1)}%;background:${htCol(r.ta)}"></u></div>`
        + `<b>${r.ta.toFixed(1)}<em class="${r.dt > 0 ? "up" : r.dt < 0 ? "dn" : ""}">${r.dt == null ? "" : `${r.dt > 0 ? "▲" : r.dt < 0 ? "▼" : "–"}${Math.abs(r.dt).toFixed(1)}`}</em></b>${htSpark(r.d)}</div>`).join("")
      + (nr < rows.length ? `<div class="case-note">외 ${rows.length - nr}곳 — 낮은 순이라 생략</div>` : "");
    rowEvents(body);
  }
  $("ht-lg").innerHTML = `<b>기온 ℃</b>` + [...HT_ST].reverse().map(s => `<div><i style="background:${htCol(s)}"></i>${s}${s === HT_WARN ? "<em>경보선</em>" : s === HT_WATCH ? "<em>주의선</em>" : ""}</div>`).join("")
    + `<div><i style="background:${HT_C[0]}"></i>25 미만</div>`;
}
const nextMode = (by = 1) => setMode((modeNo() + by + 4) % 4);      // 호우 → 폭염 → 겨울 → 강풍
/* 왼쪽 위 아이콘 — 누르면 화면 목록에서 고른다(전에는 누를 때마다 다음 화면 — 넷이 되니 돌려 찾기 번거롭다, 사용자 27-01-01). M 은 그대로 다음 화면 */
const MODE_SUB = ["강수 누적 · 예측", "기온 · 폭염특보", "한파 · 바람 · 건조", "순간 · 평균 풍속"];
let MP_KB = -1;
function modePop(open = $("mode-pop").hidden) {
  const m = $("mode-pop");
  $("mode").setAttribute("aria-expanded", String(open));
  if (!open) { m.classList.remove("open"); m.hidden = true; return; }
  lmenu(false); MP_KB = -1;
  m.innerHTML = MODE_KO.map((t, n) => `<button type="button" role="menuitemradio" data-m="${n}" class="${n === modeNo() ? "on" : ""}" aria-checked="${n === modeNo()}"><span class="mi" aria-hidden="true">${modeGl(n, 22)}</span><span>${t}<small>${MODE_SUB[n]}</small></span></button>`).join("");
  for (const b of m.querySelectorAll("button")) b.onclick = () => { const n = +b.dataset.m; modePop(false); if (n !== modeNo()) setMode(n); };
  m.hidden = false; void m.offsetWidth; m.classList.add("open");
}
/* 목록이 열렸으면 ↑↓ 로 고르고 Enter, Esc 로 닫는다(층 메뉴 lmenuKey 와 같다) */
function modeKey(ev) {
  if ($("mode-pop").hidden) return false;
  const its = [...$("mode-pop").querySelectorAll("button")];
  if (ev.key === "Escape") { modePop(false); return true; }
  if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
    MP_KB = ((MP_KB < 0 ? modeNo() : MP_KB) + (ev.key === "ArrowDown" ? 1 : its.length - 1)) % its.length;
    its.forEach((b, j) => b.classList.toggle("kb", j === MP_KB));
    ev.preventDefault(); return true;
  }
  if (ev.key === "Enter" && MP_KB >= 0) { its[MP_KB].click(); ev.preventDefault(); return true; }
  return false;
}
$("mode").onclick = () => modePop();
$("mode").oncontextmenu = ev => { ev.preventDefault(); ev.stopPropagation(); modePop(true); };
document.addEventListener("pointerdown", ev => { if (!$("mode-pop").hidden && !ev.target.closest?.("#mode-pop, #mode")) modePop(false); });
$("ht-ex").onclick = () => { HT_EX = !HT_EX; drawHeat(); renderHeat(); };
function heatBoot() {
  $("mode").hidden = !!CASE;
  let on = Q.get("heat") || "0";
  if (!Q.has("heat") && !CASE) { try { on = localStorage.getItem("gn-map-heat") || "0"; } catch {} }
  setMode(MODES[on] ? +on : 0, false);
}
