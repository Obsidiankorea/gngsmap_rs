"use strict";
/* ── 상황판단 상세 — 지구 위치 작은 지도(왼쪽 위 '위치' 칸) · 산사태 위험 등급(지역 여건) ─────────────────────────────
   그리는 평면은 큰 지도와 같은 500m 격자 평면(01b gll — 칸 → 메르카토르 세계 좌표). 그래서 지형 · 건물 조각(/terrain/t, 같은 평면의 z/x/y)과
   격자 그림(산사태 위험도 risk.png res=100, 지형 한 장 그림)이 큰 지도와 꼭 같은 자리에 얹힌다. 경위도 자료(지구 · 필지 · 취약지역)는 LCCF 로 칸으로.
   지구 = 필지 모양(/api/districts/shapes, 그 지구 id)이 있으면 범위로, 없으면 점. 레이어 단추는 이 브라우저 기억(gn-sjm-ly).
   등급 = /api/sansatai/at(서버가 받아 둔 산림청 강우반영 산사태위험도 원본 0.001°에서 그 자리 · 둘레 300m) — 1 등급이 가장 위험 */
const SJM_LY = [["relief", "지형"], ["bldg", "건물"], ["slrisk", "산사태위험도"], ["vuln", "취약지역"], ["emd", "읍면동 경계"]];
let SJM_ON = new Set(["relief", "slrisk", "emd"]);
try { const s = localStorage.getItem("gn-sjm-ly"); if (s != null) SJM_ON = new Set(s.split(",").filter(Boolean)); } catch {}
const SJM = { z: 14, id: null, off: [0, 0], img: new Map(), shp: null, vul: null, ter: null, mesh: null, grade: new Map(), raf: 0 };
const sjmW = (gx, gy) => [0.5 + (gx - GC[0]) * GE, 0.5 - (gy - GC[1]) * GE];   // 칸 → 세계 좌표(gll 과 같은 식)
function sjmImg(u) {                                     // 그림 기억 — 다 읽으면 다시 그린다(실패는 빈 그림으로 둔다)
  let im = SJM.img.get(u);
  if (!im) {
    im = new Image(); im.decoding = "async";
    im.onload = im.onerror = () => sjmQueue();
    im.src = u; SJM.img.set(u, im);
    if (SJM.img.size > 400) SJM.img.delete(SJM.img.keys().next().value);
  }
  return im.complete && im.naturalWidth ? im : null;
}
function sjmQueue() { if (!SJM.raf) SJM.raf = requestAnimationFrame(() => { SJM.raf = 0; sjmPaint(); }); }
/* 자료 — 처음 한 번씩(필지 모양 · 취약지역 · 지형 범위 · 읍면동 경계). 실패하면 그 층만 빈다 */
function sjmData() {
  if (!SJM.shp) SJM.shp = getJson("/api/districts/shapes").then(j => new Map((j.features || []).map(f => [f.properties.id, f.geometry]))).catch(() => new Map()).finally(sjmQueue);
  if (SJM_ON.has("vuln") && !SJM.vul) SJM.vul = getJson("/api/slide/vuln").then(j => j.rows || []).catch(() => []).finally(sjmQueue);
  if ((SJM_ON.has("relief") || SJM_ON.has("bldg")) && !SJM.ter) SJM.ter = getJson("terrain/terrain.json").catch(() => null).finally(sjmQueue);
  if (SJM_ON.has("emd") && !SJM.mesh && typeof ensureEmd === "function") SJM.mesh = ensureEmd().then(() => ETOPO && topojson.mesh(ETOPO, ETOPO.objects.emd, (a, b) => a !== b)).catch(() => null).finally(sjmQueue);
}
/* 상세를 새로 그린 뒤 부른다(07b sjRender · 상세 바꾸기) — 지구가 바뀌면 가운데 · 줌을 되돌린다 */
function sjMapDraw() {
  const box = $("sj-d")?.querySelector(".sjm");
  if (box) {
    if (SJM.id !== box.dataset.id) { SJM.id = box.dataset.id; SJM.off = [0, 0]; }
    sjmData(); sjmBind(box); sjmPaint();
  }
  sjLsGradeFill();
}
const SJM_V = {};                                        // 마지막으로 읽은 자료(Promise → 값)
function sjmVal(k) { const p = SJM[k]; if (p && !SJM_V[k + "p"]) { SJM_V[k + "p"] = p; p.then(v => { SJM_V[k] = v; }); } return SJM_V[k]; }
function sjmPaint() {
  const box = $("sj-d")?.querySelector(".sjm"), cv = box?.querySelector("canvas");
  if (!cv) return;
  const r = (SJ.d?.rows || []).find(x => x.id === box.dataset.id);
  if (!r?.pos) return;
  const dpr = devicePixelRatio || 1, W = cv.clientWidth, H = cv.clientHeight;
  if (!W || !H) return;
  if (cv.width !== Math.round(W * dpr)) { cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr); }
  const c = cv.getContext("2d");
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  const css = n => getComputedStyle(document.documentElement).getPropertyValue(n).trim();
  c.fillStyle = css("--land") || "#131B26"; c.fillRect(0, 0, W, H);
  const [gx, gy] = LCCF(+r.pos[1], +r.pos[0]), Z = SJM.z, sc = 256 * 2 ** Z;
  const [cx, cy] = sjmW(gx, gy), x0 = cx - (W / 2 + SJM.off[0]) / sc, y0 = cy - (H / 2 + SJM.off[1]) / sc;
  const P = (wx, wy) => [(wx - x0) * sc, (wy - y0) * sc];
  const PG = (ggx, ggy) => P(...sjmW(ggx, ggy));
  // 칸 범위 그림 한 장(왼 위 칸 · 오른 아래 칸 가장자리) — 보이는 부분만 잘라 그린다
  const sheet = (im, gxa, gya, gxb, gyb, smooth, alpha = 1) => {
    if (!im) return;
    const [ax, ay] = PG(gxa, gya), [bx, by] = PG(gxb, gyb), kx = im.naturalWidth / (bx - ax), ky = im.naturalHeight / (by - ay);
    const sx = Math.max(0, -ax * kx), sy = Math.max(0, -ay * ky), ex = Math.min(im.naturalWidth, (W - ax) * kx), ey = Math.min(im.naturalHeight, (H - ay) * ky);
    if (ex <= sx || ey <= sy) return;
    c.imageSmoothingEnabled = smooth; c.globalAlpha = alpha;
    c.drawImage(im, sx, sy, ex - sx, ey - sy, ax + sx / kx, ay + sy / ky, (ex - sx) / kx, (ey - sy) / ky);
    c.globalAlpha = 1; c.imageSmoothingEnabled = true;
  };
  // 지형 · 건물 — 한 장 그림(125m) 위에 조각(z11~13, 없으면 투명)
  const ter = sjmVal("ter");
  for (const id of ["relief", "bldg"]) {
    if (!SJM_ON.has(id)) continue;
    const al = id === "bldg" ? 0.7 : 1;                    // 건물 밀도는 지형이 비치게
    if (ter?.bbox) { const b = ter.bbox; sheet(sjmImg(`terrain/${id}.png?v=${ter.built || ""}`), b.i0 - 0.5, b.j1 + 0.5, b.i1 + 0.5, b.j0 - 0.5, true, al); }
    const tz = Math.max(11, Math.min(13, Math.floor(Z))), n = 2 ** tz, ts = sc / n;
    for (let ty = Math.floor(y0 * n); ty < Math.ceil((y0 + H / sc) * n); ty++)
      for (let tx = Math.floor(x0 * n); tx < Math.ceil((x0 + W / sc) * n); tx++) {
        const im = sjmImg(`/terrain/t/${id}/${tz}/${tx}/${ty}.png`);
        if (im) { const [px, py] = P(tx / n, ty / n); c.globalAlpha = al; c.drawImage(im, px, py, ts, ts); c.globalAlpha = 1; }
      }
  }
  // 산사태위험도 — 서버 100m 칸 그림(500m 격자 × 5, 1~5 등급 모두). 큰 지도 레이어와 같은 그림
  const hb = META?.grids?.hr;
  if (SJM_ON.has("slrisk") && hb) sheet(sjmImg("/api/sansatai/risk.png?g=1,2,3,4,5&res=100"), hb.i0 - 0.5, hb.j0 + hb.h - 0.5, hb.i0 + hb.w - 0.5, hb.j0 - 0.5, false, 0.55);
  // 읍면동 경계
  const mesh = sjmVal("mesh");
  if (SJM_ON.has("emd") && mesh) {
    c.beginPath();
    for (const ln of mesh.coordinates) ln.forEach((p, i) => { const [px, py] = PG(p[0], p[1]); i ? c.lineTo(px, py) : c.moveTo(px, py); });
    c.strokeStyle = "rgba(255,255,255,.55)"; c.lineWidth = 1; c.setLineDash([4, 3]); c.stroke(); c.setLineDash([]);
  }
  // 산사태취약지역 — 큰 지도와 같은 마름모(산사태 빨강 · 토석류 노랑)
  const vul = sjmVal("vul");
  if (SJM_ON.has("vuln") && vul) for (const v of vul) {
    const [px, py] = PG(...LCCF(v.p[1], v.p[0]));
    if (px < -8 || py < -8 || px > W + 8 || py > H + 8) continue;
    c.save(); c.translate(px, py); c.rotate(Math.PI / 4);
    c.fillStyle = v.ty === "토석류" ? "#FFE14D" : "#FF3B30"; c.strokeStyle = "#0B0F17"; c.lineWidth = 1;
    c.fillRect(-4, -4, 8, 8); c.strokeRect(-4, -4, 8, 8); c.restore();
  }
  // 지구 — 필지 모양이 있으면 범위(채움 + 굵은 테두리), 늘 자리 점
  const shp = sjmVal("shp")?.get(r.id);
  if (shp) {
    c.beginPath();
    for (const poly of shp.type === "MultiPolygon" ? shp.coordinates : [shp.coordinates])
      for (const ring of poly) ring.forEach((p, i) => { const [px, py] = PG(...LCCF(p[0], p[1])); i ? c.lineTo(px, py) : c.moveTo(px, py); });
    c.fillStyle = "rgba(255,64,200,.28)"; c.fill("evenodd");
    c.strokeStyle = "#0B0F17"; c.lineWidth = 4; c.stroke(); c.strokeStyle = "#FF40C8"; c.lineWidth = 2; c.stroke();
  }
  const [px, py] = PG(gx, gy);
  c.beginPath(); c.arc(px, py, 6, 0, 2 * Math.PI); c.fillStyle = "#FF40C8"; c.fill(); c.lineWidth = 2.5; c.strokeStyle = "#fff"; c.stroke();
  // 축척 — 칸 하나(GE) = 500m 이므로 1m = sc · GE / 500 픽셀
  const m1 = sc * GE / 500, bar = [100, 200, 500, 1000, 2000].find(m => m * m1 >= 50) || 2000;
  c.fillStyle = "rgba(0,0,0,.55)"; c.fillRect(6, H - 20, bar * m1 + 34, 14);
  c.fillStyle = "#fff"; c.fillRect(10, H - 14, bar * m1, 2); c.font = "10px sans-serif"; c.fillText(bar >= 1000 ? `${bar / 1000}km` : `${bar}m`, bar * m1 + 13, H - 9);
  box.querySelector(".sjm-n").textContent = shp ? "필지 범위" : r.approx ? "자리(근사)" : "자리(점)";
}
/* 단추 · 끌기 · 바퀴 — 상자마다 한 번 */
function sjmBind(box) {
  if (box.dataset.b) return;
  box.dataset.b = "1";
  box.addEventListener("click", ev => {
    const ly = ev.target.closest("[data-sjly]")?.dataset.sjly, z = ev.target.closest("[data-sjz]")?.dataset.sjz;
    if (ly) {
      SJM_ON.has(ly) ? SJM_ON.delete(ly) : SJM_ON.add(ly);
      try { localStorage.setItem("gn-sjm-ly", [...SJM_ON].join(",")); } catch {}
      ev.target.closest("button").classList.toggle("on", SJM_ON.has(ly));
      ev.target.closest("button").setAttribute("aria-pressed", SJM_ON.has(ly));
      sjmData(); sjmPaint();
    } else if (z) {
      if (z === "0") SJM.off = [0, 0];
      else { const k = z === "+" ? 2 : 0.5, nz = Math.max(11, Math.min(17, SJM.z + Math.log2(k))); SJM.off = SJM.off.map(v => v * 2 ** (nz - SJM.z)); SJM.z = nz; }
      sjmPaint();
    }
  });
  const cv = box.querySelector("canvas");
  let drag = null;
  cv.addEventListener("pointerdown", ev => { drag = [ev.clientX, ev.clientY]; cv.setPointerCapture(ev.pointerId); });
  cv.addEventListener("pointermove", ev => {
    if (!drag) return;
    SJM.off[0] += ev.clientX - drag[0]; SJM.off[1] += ev.clientY - drag[1]; drag = [ev.clientX, ev.clientY]; sjmQueue();
  });
  cv.addEventListener("pointerup", () => { drag = null; });
  cv.addEventListener("wheel", ev => {
    ev.preventDefault();
    const nz = Math.max(11, Math.min(17, SJM.z + (ev.deltaY < 0 ? 0.5 : -0.5)));
    SJM.off = SJM.off.map(v => v * 2 ** (nz - SJM.z)); SJM.z = nz; sjmQueue();
  }, { passive: false });
}
/* 상세 '위치' 칸 — 작은 지도 + 레이어 단추 + 다음지도(카카오맵) 확인 */
function sjMapHtml(r) {
  if (!r.pos) return `<p class="mute">지구 좌표가 없어 지도에 못 찍는다</p>`;
  const nm = sjName(r), u = `https://map.kakao.com/link/map/${encodeURIComponent(nm.replace(/[,/]/g, " "))},${(+r.pos[0]).toFixed(5)},${(+r.pos[1]).toFixed(5)}`;
  return `<div class="sjm" data-id="${escH(r.id)}"><canvas aria-label="${escH(nm)} 자리 지도 — 끌어서 옮기고 바퀴로 확대"></canvas>
    <div class="sjm-z"><button data-sjz="+" aria-label="확대">+</button><button data-sjz="-" aria-label="축소">−</button><button data-sjz="0" title="지구로 되돌리기" aria-label="지구로 되돌리기">◎</button></div>
    <span class="sjm-n"></span></div>
    <div class="sjm-ly">${SJM_LY.map(([k, t]) => `<button data-sjly="${k}" class="${SJM_ON.has(k) ? "on" : ""}" aria-pressed="${SJM_ON.has(k)}">${t}</button>`).join("")}
    <a class="sjm-kk" href="${u}" target="_blank" rel="noopener" title="카카오맵(다음지도)에서 이 자리 — 새 창">다음지도로 확인 ↗</a></div>`;
}
/* ── 산사태 위험 등급(지역 여건) — 산사태 유형 지구만. 지구마다 10분 기억 ── */
const sjIsSlide = r => r.fam === "산사태" || /산사태|토석류|급경사/.test(r.kind || "");
const SJ_LSG = ["산림 아님", "1등급", "2등급", "3등급", "4등급", "5등급"];
function sjLsGradeRow(r) {
  if (!sjIsSlide(r) || !r.pos) return "";
  return `<div class="tr"><span>산사태 등급</span><b class="sjlg" data-sjlg="${escH(r.id)}"><span class="mute">받는 중…</span></b></div>`;
}
async function sjLsGradeFill() {
  const el = $("sj-d")?.querySelector("[data-sjlg]");
  if (!el) return;
  const id = el.dataset.sjlg, r = (SJ.d?.rows || []).find(x => x.id === id);
  if (!r?.pos) return;
  let g = SJM.grade.get(id);
  if (!g || Date.now() - g.at > 600e3) {
    if (!g?.p) {
      const p = fetch(`/api/sansatai/at?lat=${(+r.pos[0]).toFixed(6)}&lon=${(+r.pos[1]).toFixed(6)}&r=300`, { cache: "no-cache" })
        .then(async res => ({ at: Date.now(), ...(res.ok ? { v: await res.json() } : { err: (await res.json().catch(() => ({}))).detail || `${res.status}` }) }))
        .catch(e => ({ at: Date.now(), err: e.message }));
      SJM.grade.set(id, { ...(g || {}), p });
      g = await p; SJM.grade.set(id, g);
    } else g = await g.p;
  }
  const now = $("sj-d")?.querySelector(`[data-sjlg="${CSS.escape(id)}"]`);
  if (now) now.innerHTML = sjLsGradeTxt(g);
}
function sjLsGradeTxt(g) {
  if (g.err) return `<span class="mute">등급을 못 받았다 — ${escH(g.err)}</span>`;
  const v = g.v, chip = k => `<em class="lsg" style="--c:${SST_C[k] || "#6b7686"}">${SJ_LSG[k]}</em>`;
  const t = v.anal ? `${+v.anal.slice(4, 6)}.${+v.anal.slice(6, 8)}. ${v.anal.slice(8, 10)}시` : "";
  const tot = v.n.slice(1).reduce((a, b) => a + b, 0);
  const near = tot ? [1, 2, 3, 4, 5].filter(k => v.n[k]).map(k => `${k}등급 ${Math.round(v.n[k] / (tot + v.n[0]) * 100)}%`).join(" · ") : "둘레에 산림 등급이 없다";
  return `${v.at ? `지구 자리 ${chip(v.at)}` : `지구 자리는 ${chip(0)}`}${v.worst && v.worst !== v.at ? ` · 둘레 ${v.r}m 안 가장 높은 ${chip(v.worst)}` : ""}`
    + `<br><span class="mute">둘레 ${v.r}m: ${near} — 산림청 강우반영 산사태위험도${t ? ` ${t} 분석` : ""} · 1등급이 가장 위험</span>`;
}
