"use strict";
/* ── 상황판단(X) — 별도 창(map.html?sj). 듀얼 모니터면 한쪽은 지도, 한쪽은 이 창 — 시군 선택은 두 창이 서로 맞춘다(BroadcastChannel).
   가운데: 할 일 상자 — 읍면동 · 유형으로 묶어(지오코딩 전이라 같은 묶음은 % 가 같다) '결정 필요 → 곧 넘음 → 결정함 → 지켜볼 곳' 순서.
   오른쪽: 고른 지구 상세 — 조건마다 지금/필요, 두 강수 기준, 담당 전화 · 문자, 결정(판단 기록에만 남긴다).
   왼쪽: 지금 할 일(규칙 보고) · 위키 매뉴얼 · 물어보기 · 판단 기록 탭.
   연락처는 /api/contacts(잠금 뒤) — AI 물어보기에는 넘기지 않는다. */
const SJ_SOLO = new URLSearchParams(location.search).has("sj");
const SJ = { open: false, sg: "all", k: 1, addH: 0, add24: 0, basis: "grid", cut: { on: true, pct: 70 }, d: null, log: [], st: null,
  ct: null, q: [], llm: null, rep: null, seq: 0, sel: new URLSearchParams(location.search).get("r"), tab: "단계판", more: false, ai: false, wopen: false, msgs: [] };
SJ.min = 50;                                             // 불러올 범위 — 지금 · 예보로 이 % 까지 오를 수 있는 지구만(0 = 전부). 경남 전체를 다 모으면 수십 초
try { Object.assign(SJ.cut, JSON.parse(localStorage.getItem("gn-sj-cut") || "{}")); SJ.basis = localStorage.getItem("gn-sj-basis") || "grid"; SJ.min = +(localStorage.getItem("gn-sj-min") ?? 50) || 0; } catch {}
SJ.dpop = (() => { try { return localStorage.getItem("gn-sj-dpop") === "1"; } catch { return false; } })();   // 지구 상세 — 오른쪽 고정 / 가운데 팝업
SJ.pane = { l: true, r: true };                          // 왼쪽(매뉴얼) · 오른쪽(상세) 패널 — [ · ] 키
try { Object.assign(SJ.pane, JSON.parse(localStorage.getItem("gn-sj-pane") || "{}")); } catch {}
function sjPane(k, on = !SJ.pane[k]) {
  SJ.pane[k] = on;
  try { localStorage.setItem("gn-sj-pane", JSON.stringify(SJ.pane)); } catch {}
  $("sj").classList.toggle("nol", !SJ.pane.l); $("sj").classList.toggle("nor", !SJ.pane.r);
  document.querySelectorAll("#sj [data-pane]").forEach(b => b.classList.toggle("on", SJ.pane[b.dataset.pane]));
}
const SJ_STG = ["통제", "사전대피", "긴급대피"];
const SJ_ACT = { 통제: "통제 지시", 사전대피: "사전대피 권고", 긴급대피: "대피명령 요청" };
const SJ_BN = { grid: "기상청 격자", aws: "AWS" };
const SJ_BC = "BroadcastChannel" in window ? new BroadcastChannel("gn-sel") : null;
let SJ_REMOTE = false;                                   // 다른 창에서 온 선택 — 되돌려 보내지 않는다
const sjLv = p => (p >= 100 ? 100 : p >= 90 ? 90 : p >= 80 ? 80 : p >= 70 ? 70 : p >= 50 ? 50 : 0);
const sjPin = () => { try { return localStorage.getItem("gn-ct-pin") || ""; } catch { return ""; } };
const sjDash = s => !s || /^[–-]$/.test(String(s).trim());
const sjName = d => (!sjDash(d.name) && !/[구군시]$/.test(d.name) ? d.name : !sjDash(d.ri) ? d.ri : d.jibun ? `${d.emd} ${d.jibun}` : d.emd || "이름 없음");   // 창원은 지구명 칸이 구 이름 · 빈 칸(–)이면 리로
const sjAddr = d => [d.emd, sjName(d) === d.ri || sjDash(d.ri) ? "" : d.ri, sjName(d).endsWith(d.jibun) ? "" : d.jibun].filter(Boolean).join(" ");
const sjB = r => r.b[SJ.basis] || r.b.grid;
const sjEtaTxt = c => (c.met ? "넘음" : c.unk ? "모름" : c.eta ? `${c.eta}시` : "—");
/* 열기 — 지도 창에서는 새 창으로(막히면 이 창 안에), 상황판단 창에서는 늘 열려 있다 */
function sjToggle(on = !SJ.open) {
  if (!SJ_SOLO && on) {
    const w = window.open(`/map.html?sj=1${SELS[0] ? `&sig=${encodeURIComponent(SELS[0])}` : ""}`, "gn-judge", "popup=1,width=1680,height=1000");
    if (w) { w.focus(); return; }
  }
  if (SJ_SOLO && !on) return;
  SJ.open = on;
  $("sj").hidden = !on;
  document.body.classList.toggle("sj-on", on);
  if (!on) return;
  SJ.sg = SELS[0] || SJ.sg || "all";
  sjLoad();
}
/* keep — "auto"(5분마다 저절로) · "re"([다시 계산]): 받지 못해도 앞 판정을 남기고 머리에 까닭을 적는다.
   저절로 받을 때는 목록을 흐리게 하지 않는다(읽는 사람에게는 5분마다 깜빡이는 셈이다) — 받는 중인지는 SJ.run 으로 안다 */
async function sjLoad(onlyData, keep) {
  SJ.tried = Date.now();
  const auto = keep === "auto", end = () => { SJ.run = false; $("sj").classList.remove("busy"); };
  SJ.run = true;
  const my = ++SJ.seq, sg = SJ.sg, qs = new URLSearchParams({ sigun: sg, k: SJ.k, add_h: SJ.addH, add_24: SJ.add24, series: 1, sb: SJ.basis, min: SJ.min, ...(SJ.sel ? { r: SJ.sel } : {}), ...(SJ.fresh ? { fresh: 1 } : {}) });
  SJ.fresh = false;                                      // 서버는 2분 남짓 같은 계산을 준다 — [다시 계산] 만 건너뛴다   // r — 걸러져도 고른 지구는 받는다
  if (!onlyData) {   // 처음 모을 때는 수십 초 걸린다 — 멈춘 것처럼 보이지 않게 움직이는 줄 · 지난 초 · 자리 잡은 뼈대
    $("sj-c").innerHTML = `<div class="sj-ld" role="status"><div class="ldbar"><i></i></div><b>${sg === "all" ? "경남 전체 18개 시군" : escH(sg)} 지구 판정을 모으는 중${SJ.min ? ` — ${SJ.min}% 까지 오를 수 있는 곳만` : ""}</b>
      <small>강수 격자 · 지구별 대피 기준 · 판단 기록을 맞춰 본다 — 처음에는 수십 초 걸릴 수 있다 · <span class="sec">0</span>초째</small>${'<div class="sk"></div>'.repeat(6)}</div>`;
    const t0 = Date.now(), tick = setInterval(() => { const e = $("sj-c").querySelector(".sj-ld .sec"); if (e) e.textContent = Math.round((Date.now() - t0) / 1000); else clearInterval(tick); }, 1000);
  }
  if (!auto) $("sj").classList.add("busy");
  try {
    const one = sg === "all" ? "" : `?sigun=${encodeURIComponent(sg)}`;
    const [d, lg, ct, rp] = await Promise.all([getJson(`/api/judge?${qs}`), getJson(`/api/ai/decisions${one}`),
      onlyData ? null : fetch(`/api/contacts?sigun=${encodeURIComponent(sg)}`, { headers: { "x-pin": sjPin() }, cache: "no-store" }),
      onlyData && !auto ? null : getJson(`/api/ai/report${one}`).catch(() => null)]);
    if (my !== SJ.seq) return;
    if (!onlyData || !SJ.lg) SJ.lg = await getJson("/api/ai/landslide-guide").catch(() => SJ.lg || null);   // 산사태 단계별 할 일(위키)
    SJ.geo = await getJson("/api/geocode").catch(() => null);
    if (ct) SJ.ct = await ctAnswer(ct);              // 잠금 번호 401 과 로그인 401 을 가른다(01-core)
    if (!SJ.ct?.pin && !SJ.ct?.err) await sjRpList();
    if (my !== SJ.seq) return;
    if (auto && sjHold()) { end(); SJ.tried = 0; return; }   // 받는 사이 글을 적거나 막대를 잡았다 — 그리기 바로 앞에서 본다. 다음 시계(30초)에 다시
    Object.assign(SJ, { d, log: lg.rows, bad: "" });
    if (rp) Object.assign(SJ, { q: rp.questions || [], llm: rp.llm ?? null, rep: rp });
  } catch (e) {
    if (my !== SJ.seq) return;
    end();
    SJ.bad = `${new Date().toTimeString().slice(0, 5)} 새 판정을 받지 못함(${e.message})`;
    SJ.off = e.off;                                      // 다시 물어도 같다 — 1분이 아니라 평소 간격(5분)으로만 본다
    if (keep && SJ.d) return sjAgo();
    SJ.full ||= !onlyData;
    $("sj-c").innerHTML = `<div class="sj-ld">못 모았다 — ${escH(e.message)}<small>${e.off ? "나스가 돌아오면 다시 보인다" : "1분 뒤 다시 받는다"}</small></div>`;
    return;
  }
  if (!onlyData) SJ.full = false;
  end();
  if (!SJ.d.rows.some(r => r.id === SJ.sel)) SJ.sel = null;
  if (auto) sjSame(); else sjRender();
}
/* 자동 갱신 — 창이 보이는 동안 5분마다 다시 받고(07e 와 같은 꼴, 만약에 값 그대로) 'N분 전' 은 30초마다 다시 적는다. 못 받았으면 1분마다.
   글 칸에 커서가 있거나 적던 글이 남았을 때 · 위키 고치는 중 · 회신 문자 창 · 재생 중 · 마우스(손가락)를 누른 동안(막대 끌기 · 긁기)에는 미룬다 — 그동안에도 'N분 전' 은 흐른다.
   긁어 둔 글도 지키되 판정이 묵으면(10분) 놓고 받는다 — 긁어 둔 채 자리를 비울 수 있다 */
const SJ_AUTO_MS = 5 * 60000, SJ_OLD_MIN = 10;
let SJ_DOWN = false;
$("sj").addEventListener("pointerdown", () => { SJ_DOWN = true; }, true);
for (const t of ["pointerup", "pointercancel"]) addEventListener(t, () => { SJ_DOWN = false; }, true);
addEventListener("pointermove", ev => { if (SJ_DOWN && !ev.buttons) SJ_DOWN = false; }, true);   // 스크롤 막대 · 창 밖에서 뗀 것은 pointerup 이 오지 않는다
const sjPicked = () => { const s = getSelection(); return !!s && !s.isCollapsed && $("sj").contains(s.anchorNode); };
const sjHold = () => !!(SJ_DOWN || SJ_RP.rid || SJP.play || $("sj").querySelector(".wed") || (SJ.d && !sjOld() && sjPicked())
  || document.activeElement?.closest?.("#sj textarea, #sj select, #sj input:not([type=range]):not([type=checkbox])")
  || [...$("sj").querySelectorAll("#sj-note input, #sj-ask input, .sj-pin input")].some(i => i.value));
const sjAgoTxt = () => `${Math.max(0, Math.round((Date.now() - new Date(SJ.d.computed_at)) / 60000))}분 전 계산${SJ.bad ? ` · ${SJ.bad} — 앞 판정` : ""}`;
const sjOld = () => !!SJ.bad || Date.now() - new Date(SJ.d.computed_at) > SJ_OLD_MIN * 60000;
function sjAgo() {                                        // 머리의 'N분 전 계산' 만 다시 적는다
  const e = $("sj-top").querySelector(".ago");
  if (!e || !SJ.d?.computed_at) return;
  e.textContent = sjAgoTxt();
  e.classList.toggle("old", sjOld());
}
function sjClock() {
  if (!SJ.open || document.hidden) return;
  sjAgo();
  if (SJ.run || Date.now() - SJ.tried < (SJ.bad && !SJ.off ? 60000 : SJ_AUTO_MS) || sjHold()) return;
  return SJ.full ? sjLoad() : sjLoad(true, "auto");         // 처음 모으기를 못 했으면 연락처까지 처음부터
}
/* 같은 화면을 새 값으로 다시 그릴 때 — 스크롤 · 상세에 펼쳐 둔 칸 · 글쇠 초점은 그대로. 왼쪽 판(매뉴얼 · 기록)은 늦게 채워져 다 그린 뒤에 되돌린다 */
function sjSame() {
  const box = ["sj-top", "sj-c", "sj-d"].find(i => $(i)?.contains(document.activeElement));
  const keys = () => (box ? [...$(box).querySelectorAll("button, summary, input, select, textarea, a[href], [tabindex]")] : []), ks = keys(), at = ks.indexOf(document.activeElement);
  const q = () => [...$("sj-d").querySelectorAll("details")], op = q().map(d => d.open), ys = ["sj-c", "sj-d", "sj-msgs"].map(i => [i, $(i)?.scrollTop || 0]);
  const bd = () => $("sj-l").querySelector(".mbd"), by = bd()?.scrollTop || 0, tab = SJ.tab;
  sjRender();
  SJ.tabP?.then(() => { if (by && SJ.tab === tab && bd()) bd().scrollTop = by; });
  const now = q();
  if (now.length === op.length) now.forEach((d, i) => { d.open = op[i]; });
  const nk = keys();
  if (at >= 0 && nk.length === ks.length) nk[at].focus({ preventScroll: true });
  for (const [i, y] of ys) if ($(i)) $(i).scrollTop = y;
}
setInterval(sjClock, 30000);
document.addEventListener("visibilitychange", sjClock);
/* 받지 못한 자료 — 특보 글(늦었으면 '확인 못 함(마지막 12.26. 17:18 — 없음)', 서버 alertage 와 같은 글) · 머리 아래 작은 줄(d.warn, AWS 기준이면 강수 빠짐은 관측소 것) */
const sjAlTxt = (o, names) => (!o?.alert_late ? names : o.alert_at ? `확인 못 함(마지막 ${o.alert_at} — ${names})` : "확인 못 함(받은 적 없음)");
const sjWarn = d => (SJ.basis === "aws" ? [...(d.warn || []).filter(x => !(d.warn_rain || []).includes(x)), ...(d.warn_aws || [])] : d.warn || []);
/* 현장 회신 현황 — 지구 → 마지막 요청의 단계 표(reply.rounds). 이름 · 번호가 들어 있어 잠금 번호 뒤(/api/reply/list), 판정 자료와 섞지 않는다 */
async function sjRpList() {
  try {
    const res = await fetch("/api/reply/list", { headers: { "x-pin": sjPin() }, cache: "no-store" });
    SJ.rp = res.ok ? Object.fromEntries((await res.json()).rows.filter(x => x.round?.ask).map(x => [x.rid, x])) : null;
  } catch { SJ.rp = null; }
}
/* 회신 한 줄 — 중요한 조치(완료 · 지원 필요 · 사진 · 대피 · 통제 같은 말, reply.tags)는 ★ 굵게 */
const sjEvLi = e => `<li class="${e.x ? "x" : ""}${e.imp ? " imp" : ""}">${e.imp ? "★ " : ""}${escH(`${e.t} · ${e.who ? e.who + " · " : ""}${e.label}${e.x ? " (취소됨)" : ""}${e.memo ? " — " + e.memo : ""}`)}${e.photo ? " 📷" : ""}</li>`;
const sjRpTag = rd => rd.warn ? "확인 없음" : { 요청: "요청함", 열람: "요청함", 확인: "확인", "조치 중": "조치 중", "조치 완료": "완료" }[rd.now] || rd.now;
/* 상세 담당 칸 아래 — 지금 단계 한 줄 + 펼치면 단계 표(현장 화면 r.html · 현황 reply.html 과 같은 목록을 그린다) */
function sjRpBox(r) {
  const x = SJ.rp?.[r.id], rd = x?.round;
  if (!rd) return "";
  const st = rd.steps.map(s => `<li class="${s.st}"><b>${escH(s.label)}</b><span>${s.st === "done" ? escH([s.t, s.who, s.plus ? `+${s.plus}분` : ""].filter(Boolean).join(" · "))
    : s.st === "skip" ? "건너뜀" : s.st === "next" ? "다음 단계" : ""}</span></li>`).join("");
  const ev = rd.ev.filter(e => e.k !== "view").map(sjEvLi).join("");
  return `<details class="rpx${rd.warn ? " w" : ""}"><summary><b>현장 회신</b> ${escH(rd.now)}${rd.side.length ? ` · ${escH(rd.side.join(" · "))}` : ""}`
    + `${rd.warn ? ` <em>⚠ ${escH(rd.warn.text)}</em>` : ""}<span class="mute">요청 ${escH(rd.ask.at.slice(11))}${rd.ask.info ? ` · ${escH(rd.ask.info)}` : ""}</span></summary>`
    + `<p class="mute">요청: ${escH(rd.ask.memo)}</p><ol class="tl">${st}</ol>${ev ? `<ol class="ev">${ev}</ol>` : ""}`
    + `<details class="rph" data-rph="${escH(r.id)}"><summary>이 지구 기록 전부 — 지난 요청까지</summary><div class="mute">펼치면 읽는다</div></details></details>`;
}
/* 이 지구 기록 전부 — 펼칠 때 받는다(/api/reply/history, 잠금 번호 뒤). 요청마다 한 묶음: 요청(누가 · 무엇을) → 단계 → 메모 · 사진 */
document.addEventListener("toggle", async ev => {
  const d = ev.target;
  if (!d.matches?.("details[data-rph]") || !d.open || d.dataset.got) return;
  const box = d.querySelector("div");
  try {
    const res = await fetch(`/api/reply/history?rid=${encodeURIComponent(d.dataset.rph)}`, { headers: { "x-pin": sjPin() }, cache: "no-store" });
    if (res.status === 404) { box.textContent = "아직 문자 내역이 없다 — 회신 링크 문자를 보내면 여기에 쌓인다"; return; }
    const j = await res.json();
    if (!res.ok) throw new Error(j.detail || res.status);
    d.dataset.got = "1";
    box.className = "rphl";
    const imp = j.rounds.flatMap(rd => rd.ev.filter(e => e.imp).reverse()).slice(0, 8);   // 새것부터
    box.innerHTML = (imp.length ? `<div class="imps"><h6>중요한 조치</h6><ol class="ev">${imp.map(e => `<li class="imp">${escH(`${e.at.slice(5)} · ${e.label}${e.memo ? " — " + e.memo : ""}`)}${e.photo ? " 📷" : ""}</li>`).join("")}</ol></div>` : "")
      + j.rounds.map(rd => `<section><h6>${rd.ask ? `${escH(rd.ask.at.slice(5))} 요청 · ${escH(rd.ask.by)}` : "요청 없이 남은 기록"} <span class="mute">→ ${escH(rd.now)}</span></h6>`
      + (rd.ask ? `<p class="mute">${escH(rd.ask.memo)}${rd.ask.info ? ` · ${escH(rd.ask.info)}` : ""}</p>` : "")
      + `<ol class="ev">${rd.ev.filter(e => e.k !== "view").map(sjEvLi).join("") || `<li class="mute">회신 없음</li>`}</ol></section>`).join("")
      || `<p class="mute">기록이 없다</p>`;
  } catch (e) { box.textContent = `읽지 못했다 — ${e.message}`; }
}, true);
/* 묶음 — 시군 · 읍면동 · 유형. 상태: 결정 필요(넘었는데 기록 없음) · 곧(3시간 안) · 결정함 · 지켜볼 곳 */
function sjGroups() {
  const by = new Map();
  for (const r of SJ.d?.rows || []) {
    if (!r.b[SJ.basis]) continue;
    const k = `${r.sigun}|${r.emd}|${r.fam}`;
    if (!by.has(k)) by.set(k, { k, sigun: r.sigun, emd: r.emd, fam: r.fam, rows: [] });
    by.get(k).rows.push(r);
  }
  const out = [];
  for (const g of by.values()) {
    // 지구마다 자리 비가 달라 % 도 다르다 — 묶음 머리는 단계마다 가장 많이 찬 지구 것, 칩은 많이 찬 순서
    g.rows.sort((a, b) => sjB(b).top - sjB(a).top);
    g.st = Object.fromEntries(SJ_STG.map(s => [s, g.rows.map(r => sjB(r).st[s]).filter(Boolean).sort((a, b) => b.pct - a.pct)[0]]).filter(([, v]) => v));
    const b = { st: g.st };
    g.top = Math.max(...g.rows.map(r => sjB(r).top));
    g.dec = SJ.log.filter(x => x.sigun === g.sigun && x.emd === g.emd && x.fam === g.fam);
    g.met = SJ_STG.some(s => b.st[s]?.met);
    g.soon = Math.min(99, ...SJ_STG.map(s => (!b.st[s] || b.st[s].met ? 99 : b.st[s].eta_h ?? 99)));
    g.sec = g.met && !g.dec.length ? 0 : g.dec.length ? 2 : g.soon <= 3 ? 1 : 3;
    if (g.sec < 3 || !SJ.cut.on || g.top >= SJ.cut.pct) out.push(g);
  }
  return out.sort((a, b) => a.sec - b.sec || b.top - a.top || a.soon - b.soon);
}
const SJ_SOIL = { met: "충족", check: "확인 필요", no: "미충족", unknown: "모름" };
const SJ_SEC = ["결정 필요 — 기준을 넘었는데 아직 기록이 없다", "곧 넘음 — 3시간 안", "결정함", "지켜볼 곳"];
function sjPct(c) { return c ? `<b class="pc t${sjLv(c.pct)}">${c.unk ? "모름" : `${c.pct}%`}</b>` : `<b class="pc">—</b>`; }
/* 지역 여건 꼬리표(app/terrain.py) — 눈여겨볼 것(lv w)만 n 개. 판정 % 와 별개 */
const sjTfChips = (t, n = 9) => (t?.flags || []).filter(f => f.lv === "w").slice(0, n).map(f => `<em class="tf" title="지역 여건 — 판정 % 와 별개">${escH(f.t)}</em>`).join("");
TIPS.set("sj-terrain", `<div class="doc">
<h3>지역 여건 — 값마다 어디서 왔나</h3>
<p class="lead">판정 %(강우 기준)는 이 값으로 바꾸지 않는다 — 함께 보는 여건이다. 경고 꼬리표는 목록에도, 참고는 상세에만 나온다.</p>
<h4>지형</h4>
<dl>
<dt>표고</dt><dd><ul>
  <li><b>원본</b> AWS 공개 지형 타일(Terrarium · SRTM 등, 확대 12 ≈ 30m 격자)</li>
  <li><b>계산</b> 지구 좌표(위키 지번 필지 중심 · 서버에서 고친 좌표)에서 보간 — <code>tools/build_dz_terrain.py</code></li>
  <li><b>꼬리표</b> 저지대 10m 이하 — 지도 '저지대' 레이어와 같은 문턱</li>
  <li class="note">위키에 수치는 없다(대피판단 기준은 '배수 불량 저지대'를 여건으로 볼 뿐) — <u>이 앱이 정한 값</u></li></ul></dd>
<dt>경사</dt><dd><ul>
  <li><b>원본</b> 국토지리정보원 연속수치지형도 <b>등고선</b>(1:5,000 · 5m 간격, 브이월드). 없으면 30m 표고(둘레 ±90m 7×7 점)</li>
  <li><b>계산</b> 등고선 점에 평면을 맞춘 기울기 — 지구 자리(반지름 50m) · <b>둘레 가장 가파른 곳</b>(40m 떨어진 8곳, 반지름 30m)</li>
  <li><b>꼬리표</b> 급경사 <b>30° 이상</b>(산사태 지구만) — 위키 [[산사태 유형과 발생 원인]] "30~35°에서 가장 많이, 20° 이하는 적다"</li>
  <li class="note">축대 · 옹벽 같은 인공 비탈(급경사지법: 높이 5m · 34°)은 등고선에도 없다 — 그런 곳은 붕괴위험지역 꼬리표가 근거. 자세히는 도움말 › 자료 출처</li></ul></dd>
<dt>붕괴위험</dt><dd><ul>
  <li><b>원본</b> 국토교통부 연속주제도 '급경사재해예방/붕괴위험지역'(브이월드, 경남 92곳, 2026-10) — 급경사지법으로 지정 · 고시된 구역</li>
  <li><b>꼬리표</b> 지구 자리가 안이면 경고 · 300m 안이면 참고(1km 밖은 안 적음)</li></ul></dd>
</dl>
<h4>물</h4>
<dl>
<dt>하천</dt><dd><ul>
  <li><b>원본</b> 국토지리정보원 하천중심선(국가 · 지방하천) + 실폭하천 면 테두리(브이월드)</li>
  <li><b>계산</b> 25m 간격 점 중 가장 가까운 곳, 높이 = 지구 표고 − 하천 점 표고(30m)</li>
  <li><b>꼬리표</b> 200m 안 · 높이 5m 안 — <u>이 앱이 정한 범위</u>. 하천 유형 지구(교량 · 둔치)는 참고로만</li></ul></dd>
<dt>개울</dt><dd><ul><li>같은 하천중심선의 소하천 등(세류는 뺌) 500m 안</li></ul></dd>
<dt>저수지</dt><dd><ul>
  <li><b>원본</b> 연속수치지형도 호수/저수지(1ha 이상)</li>
  <li><b>계산</b> 2km 안 가장 가까운 물가, 높이 = 물가 표고 − 지구 표고</li>
  <li><b>꼬리표</b> 300m 안 · 10m 이상 낮음 — <u>이 앱이 정한 범위</u></li></ul></dd>
<dt>해안</dt><dd><ul><li>30m 표고 0m 이하 땅까지(100m 간격, 3km 까지)</li></ul></dd>
</dl>
<h4>사람 · 기록</h4>
<dl>
<dt>건물</dt><dd><ul><li>국토교통부 GIS건물통합정보(브이월드, 경남 전체) 건물 중심점 수 — 100m · 300m 안</li></ul></dd>
<dt>침수흔적</dt><dd><ul>
  <li><b>원본</b> 행정안전부 침수흔적도(재난안전데이터공유플랫폼, 7일마다)</li>
  <li><b>꼬리표</b> 지구 자리가 안이면 경고 · 100m 안이면 참고</li></ul></dd>
</dl>
<h4>지금 값 (실시간)</h4>
<dl>
<dt>수위</dt><dd><ul>
  <li><b>원본</b> 홍수통제소 수위관측소(이 앱 '하천 · 댐', 10분) 중 기준 수위가 있는 곳</li>
  <li><b>고르기</b> ① <b>같은 하천</b> 20km 안(지구 2km 안 이름 있는 하천 = 관측소 300m 안 하천중심선 이름) ② 없으면 아무 하천 5km 안 — '다른 하천일 수 있음'</li>
  <li><b>꼬리표</b> 관심 수위 이상</li></ul></dd>
<dt>위험저수지</dt><dd><ul>
  <li><b>원본</b> 재난안전데이터공유플랫폼 위험저수지 계측기 경보(30분)</li>
  <li><b>고르기</b> 3km 안, 그 자리 표고(125m 격자)가 지구보다 5m 이상 높은 것</li>
  <li><b>꼬리표</b> 발령 중(해제 없이 72시간 넘으면 기록만) — 위키 [[저수지 재난 시군 사전대피와 주민대피 준비 (진주시 매뉴얼)]] '하류부 · 저지대 거주자'</li></ul></dd>
</dl>
</div>`);
/* 상세 — 지역 여건 칸. 숫자는 지구 자리 기준(지형 30m · 하천 · 저수지 국토지리정보원 · 건물 국토교통부 · 침수흔적 행정안전부) */
function sjTerrain(r) {
  const t = r.terrain;
  if (!t) return `<div class="dsec"><h5>지역 여건</h5>${sjLsGradeRow(r) ? `<div class="tt">${sjLsGradeRow(r)}</div>` : ""}<p class="mute">${r.pos ? "이 지구는 지형 표를 만든 뒤 좌표가 생겼다 — tools/build_dz_terrain.py 를 다시 돌린다" : "지구 좌표가 없어 지형을 못 본다"}</p></div>`;
  const row = (k, v) => v ? `<div class="tr"><span>${k}</span><b>${v}</b></div>` : "";
  const rv = t.rv, lk = t.lk;
  return `<div class="dsec"><h5>지역 여건 <i class="inf" data-tip="sj-terrain" aria-label="값마다 출처">i</i><span class="mute">판정 % 와 별개, 함께 본다</span></h5>
    ${t.flags?.length ? `<div class="tfs">${t.flags.map(f => `<em class="tf${f.lv === "w" ? "" : " i"}">${escH(f.t)}</em>`).join("")}</div>` : ""}
    <div class="tt">${sjLsGradeRow(r)}${row("표고", t.el != null ? `${t.el.toFixed(0)}m${t.el <= 10 ? " · 저지대" : ""}` : "")}
      ${row("경사", t.sl50 != null ? `등고선 — 둘레 가장 가파른 곳 ${t.sl50}° · 지구 자리 ${t.sl5}° <span class="mute">(30m 표고로는 ${t.sl}°)</span>` : t.sl != null ? `둘레 100m 가장 가파른 곳 ${t.sl}° · 지구 자리 ${t.sl0}°` : "")}
      ${row("붕괴위험", t.cz ? `${t.cz.d === 0 ? "지구 자리가 붕괴위험지역 안" : `붕괴위험지역까지 ${t.cz.d}m`}${t.cz.n ? ` — ${escH(t.cz.n)}` : ""}${t.cz.dt ? ` · 고시 ${escH(t.cz.dt.replace(/(\d{4})(\d\d)(\d\d)/, "$1.$2.$3"))}` : ""}` : "")}
      ${row("하천", rv ? `${escH(rv.n || (rv.g === 1 ? "국가하천" : "지방하천"))} ${rv.d}m · 지구가 ${rv.dh >= 0 ? `${rv.dh.toFixed(0)}m 높음` : `${(-rv.dh).toFixed(0)}m 낮음`}` : "")}
      ${row("개울", t.st != null ? `소하천 · 개울 ${t.st}m` : "")}
      ${row("저수지", lk ? `${escH(lk.n || "이름 없음")} ${lk.d}m · ${lk.dh >= 0 ? `물가가 ${lk.dh.toFixed(0)}m 높음` : `물가가 ${(-lk.dh).toFixed(0)}m 낮음`}` : "")}
      ${row("해안", t.cs != null ? `바다(표고 0m)까지 ${t.cs}m` : "")}
      ${row("건물", t.b300 != null ? `100m 안 ${t.b100}동 · 300m 안 ${t.b300}동` : "")}
      ${row("취약지역", t.sv ? `가장 가까운 산사태취약지역(${escH(t.sv.ty)}) ${t.sv.d}m · 300m 안 ${t.sv.n}곳 <span class="mute">경상남도 지정현황 2026-05</span>` : "")}
      ${row("지난 호우", t.hx ? [t.hx.e ? `<b>이 지구가 아니라 ${escH(r.emd)} 전체</b>의 이력 — 최근 10년 호우 ${t.hx.e.ev}회에서 공공시설 복구 ${t.hx.e.n}건(주로 ${escH(t.hx.e.ty.join(" · "))}, 최근 ${escH(t.hx.e.last)}). 이 읍면동에 피해가 잦았다는 뜻이고, 이 지구에서 났다는 뜻은 아니다 <span class="mute">시설 이름에 읍면동이 적힌 것만 세어 실제보다 적다</span>` : "",
        t.hx.s ? `${escH(r.sigun)} 전체: 호우 ${t.hx.s.ev}회 · 복구액 ${t.hx.s.eok.toLocaleString()}억 · 산사태 복구 ${t.hx.s.slide}건(읍면동을 아는 줄 ${t.hx.s.known}%)` : ""].filter(Boolean).join("<br>") + ` <span class="mute">경남도 복구계획 ${escH(t.hx.span)}</span>` : "")}
      ${row("노후 건물", t.bk ? `300m 안 건축물대장이 붙은 ${t.bk}동 가운데 — 사용승인 30년 넘은 목 · 벽돌 · 블록 · 조적 · 석 구조 ${t.bo || 0}동 · 지하층 있는 건물 ${t.bb || 0}동 (대장 없는 옛집은 못 센다)` : "")}
      ${row("수위", t.wl ? `${escH(t.wl.n)}${t.wl.rn ? `(${escH(t.wl.rn)})` : ""}${t.wl.same ? "" : " · 다른 하천일 수 있음"} ${t.wl.d >= 1000 ? `${(t.wl.d / 1000).toFixed(1)}km` : `${t.wl.d}m`} · 지금 ${escH(t.wl.stn)}${t.wl.v != null ? ` ${t.wl.v.toFixed(2)}m` : ""}${t.wl.gap != null ? ` · ${escH(t.wl.nx)}까지 ${t.wl.gap}m` : ""}${t.wl.stale ? " · ⚠ 오래된 값" : ""}` : "")}
      ${row("위험저수지", t.rs ? `${escH(t.rs.n)} — 지구보다 ${t.rs.dh}m 높은 곳 ${t.rs.d}m · ${escH(t.rs.lvn)} ${t.rs.on ? "발령 중" : "해제"}(${escH(t.rs.at)})` : "")}
      ${row("침수흔적", t.fl ? `${t.fl.in ? "지구 자리가 흔적 안" : "100m 안에 흔적"} — ${escH(String(t.fl.yr || ""))} ${escH(t.fl.nm || "")}` : "")}</div>
    <p class="mute">값마다 출처 · 계산 · 문턱 근거는 ⓘ — 지형 표 ${escH(SJ.d?.terrain_built || "")}</p></div>`;
}
/* 산사태 단계 — 판정 줄의 landslide(서버 situation/landslide.rs): 시군의 산림청 예측정보 · 발령(forest), 산사태 지구의 경남 통제 · 대피 단계(ladder),
   도 위기경보 참고 추정(머리 SJ.d.landslide). '해야 할 일'은 /api/ai/landslide-guide — 위키 글에서만 옮긴 것(없으면 빈 목록 → '위키에 해당 단계 조치가 없다').
   색은 특보 색(--lv-watch · --t80 · --lv-warn) — 파란 강수 눈금과 섞이지 않게 */
const SJ_LSV = { 주의보: 1, 예비경보: 2, 경보: 3, 통제: 1, 사전대피: 2, 긴급대피: 3, 관심: "p", 주의: 1, 경계: 2, 심각: 3 };
const sjLsLad = r => r.landslide?.ladder?.[SJ.basis] || r.landslide?.ladder?.grid;
function sjLsChip(r) {
  const ls = r.landslide;
  if (!ls) return "";
  const f = ls.forest?.stage, l = sjLsLad(r)?.stage;
  const parts = [f && f !== "없음" ? `산림청 ${f}` : "", l && l !== "해당 없음" ? l : ""].filter(Boolean);
  if (!parts.length) return "";
  const v = Math.max(SJ_LSV[f] || 0, SJ_LSV[l] || 0);
  return `<em class="lsc v${v}" title="산사태 단계 — 시군의 산림청 예측정보 · 발령 / 이 지구의 통제·대피 단계. 지구를 고르면 단계에서 해야 할 일">⛰ ${escH(parts.join(" · "))}</em>`;
}
const sjLsSrc = p => `<p class="lsrc">출처: 위키 <span class="wk">${escH(p)}</span></p>`;
const sjLsList = xs => (xs?.length ? `<ul class="lsl">${xs.map(x => `<li>${escH(x)}</li>`).join("")}</ul>` : `<p class="mute">위키에 해당 단계 조치가 없다</p>`);
const sjLsAt = x => (!x?.at ? "" : x.late ? ` <span class="mute">(마지막 ${escH(String(x.at).replace("T", " ").slice(5, 16))} — ${escH(x.last || "모름")})</span>`
  : ` <span class="mute">${escH(String(x.at).replace("T", " ").slice(0, 16))}</span>`);
const sjLsBox = (title, stage, sub, body) => `<details class="lsx v${SJ_LSV[stage] || 0}"><summary><span>${title}</span> <b class="lsb v${SJ_LSV[stage] || 0}">${escH(stage)}</b>${sub}`
  + ` <em>${escH(stage)} 단계에서 해야 할 일</em></summary><div class="lsd">${body}</div></details>`;
const sjLsLine = (title, txt) => `<div class="lsx"><div class="lsn"><span>${title}</span> ${txt}</div></div>`;
function sjLandslide(r) {
  const ls = r.landslide;
  if (!ls) return "";
  const G = SJ.lg, al = SJ.d?.landslide, fs = ls.forest || {}, lad = sjLsLad(r);
  const nog = G ? "" : `<p class="mute">단계별 할 일을 받지 못했다(/api/ai/landslide-guide)</p>`;
  const find = (sec, st) => (G?.[sec]?.stages || []).find(x => x.stage === st);
  let out = "";
  // (a) 산림청 — 시군 단위 예측정보 · 발령
  const fsub = ` <span class="mute">${escH(r.sigun)} · 예측정보 ${escH(fs.pred?.stage ?? "모름")}${sjLsAt(fs.pred)} · 발령 ${escH(fs.issued?.stage ?? "모름")}${sjLsAt(fs.issued)}</span>`;
  if (fs.stage == null && (fs.pred?.late || fs.issued?.late)) out += sjLsLine("산림청", `<b class="lsb v0">모름</b>${fsub} <span class="mute">— 호우 · 태풍 특보 때만 받는다</span>`);
  else if (fs.stage == null) out += sjLsLine("산림청", `<span class="mute">예측정보 · 발령을 받지 못했다(호우 · 태풍 특보 때 받는다)</span>`);
  else if (fs.stage === "없음") out += sjLsLine("산림청", `<b class="lsb v0">없음</b>${fsub}`);
  else {
    const mean = find("forest", fs.stage), res = find("resident", fs.stage), ph = G?.phrases?.sections || [];
    out += sjLsBox("산림청", fs.stage, fsub, nog + (mean ? `<p>${escH(mean.meaning)}</p>${sjLsSrc(G.forest.page)}` : "")
      + `<h6>주민 행동요령</h6>${sjLsList(res?.actions)}${G ? sjLsSrc(G.resident.page) : ""}`
      + (ph.length ? `<details class="lsph"><summary>주민 안내 문안 — ${escH(G.phrases.page)}</summary>${ph.map(s => `<h6>${escH(s.heading)}</h6>${sjLsList(s.items)}`).join("")}${sjLsSrc(G.phrases.page)}</details>` : ""));
  }
  // (b) 경남 통제 · 대피 — 산사태 유형 지구만
  if (!lad) out += sjLsLine("통제·대피", `<span class="mute">산사태 유형 지구가 아니다 — 이 지구 단계는 아래 판정</span>`);
  else if (lad.stage === "해당 없음") out += sjLsLine("통제·대피", `<b class="lsb v0">해당 없음</b> <span class="mute">${lad.near ? `가장 가까운 단계 ${escH(lad.near.stage)} ${lad.near.pct}%` : "기준 미충족"}</span>`);
  else {
    const ev = find("evac", lad.stage);
    out += sjLsBox("통제·대피", lad.stage, ` <span class="mute">${SJ_BN[SJ.basis]} · 충족: ${escH(lad.rule || "")}</span>`, nog
      + `<h6>실행 절차</h6>${sjLsList(G?.evac?.procedure)}<h6>${escH(lad.stage)} 기준 (산사태 열)</h6>${sjLsList(ev?.criteria)}${G ? sjLsSrc(G.evac.page) : ""}`);
  }
  // (c) 도 위기경보 — 참고 추정
  const cnt = al ? ` <span class="mute">주의보 이상 ${al.watch.length} · 경보 ${al.warn.length} / ${al.total}개 시군</span>` : "";
  const ref = `<p class="mute">참고 추정 — 예측정보 비율(위키 ${escH(al?.page || "")})로 센 것이라 산림청이 발령한 위기경보와 다를 수 있다</p>`;
  if (!al || !al.known) out += sjLsLine("위기경보(추정)", `<span class="mute">예측정보를 받지 못해 셀 수 없다</span>`);
  else if (!al.wiki) out += sjLsLine("위기경보(추정)", `<span class="mute">위키 표에서 비율 기준을 읽지 못했다</span>${cnt}`);
  else if (!al.level) out += sjLsLine("위기경보(추정)", `<b class="lsb v0">비율 기준 미달</b>${cnt}`);
  else {
    const a = find("alert", al.level);
    out += sjLsBox("위기경보(추정)", al.level, ` <span class="mute">${escH(al.by || "")}</span>${cnt}`, nog + ref
      + (a?.note ? `<p class="mute">${escH(a.note)}</p>` : "") + `<h6>조치기준</h6>${sjLsList(a?.actions)}${G ? sjLsSrc(G.alert.page) : ""}`);
  }
  return `<div class="dsec lsw"><h5>산사태 단계 <span class="mute">눌러 펼치면 그 단계에서 해야 할 일(위키)</span></h5>${out}</div>`;
}
function sjGroup(g) {
  const sel = g.rows.some(r => r.id === SJ.sel), all = SJ.sg === "all";
  const subs = g.rows.slice(0, sel ? 99 : 4).map(r => {
    const b = sjB(r), p0 = SJ.ct?.people?.[r.id]?.[0];
    return `<button class="sb${r.id === SJ.sel ? " on" : ""}" data-r="${escH(r.id)}"><b>${escH(sjName(r))}</b><span>${escH(sjAddr(r).replace(`${r.emd} `, ""))}</span>`
      + `<em><i class="t${sjLv(b.top)}" title="${r.where === "지구" ? "이 지구 자리 비로 판정" : "읍면동 기준"}">${b.top}%${r.where === "지구" ? "" : "*"}</i> ${b.site != null || b.site_unk ? `지구 기준 <i class="t${sjLv(b.site ?? 0)}">${b.site_unk ? (b.site >= 100 ? "앞서 받은 발령" : "발령 모름") : b.site_slide ? (b.site >= 100 ? "발령 중" : "발령 없음") : `${b.site}%`}</i>` : ""}</em>`
      + (r.soil ? `<em class="soil s-${r.soil.st}" title="지구 기준의 토양함수 ${r.soil.need}% — 산림청 예측정보(시군)로">토양 ${SJ_SOIL[r.soil.st]}</em>` : "")
      + sjLsChip(r) + sjTfChips(r.terrain, 2)
      + (SJ.rp?.[r.id] ? `<em class="rpst${SJ.rp[r.id].round.warn ? " w" : ""}" title="현장 회신 — ${escH(SJ.rp[r.id].round.now)}">${escH(sjRpTag(SJ.rp[r.id].round))}</em>` : "")
      + `<small>${p0 ? escH((p0.who || "").replace(/담당부서\s*/g, "")) : ""}</small></button>`;
  }).join("") + (!sel && g.rows.length > 4 ? `<button class="sb mr" data-r="${escH(g.rows[4].id)}">외 ${g.rows.length - 4}곳</button>` : "");
  const done = g.dec.length ? `<span class="dn">✔ ${escH(g.dec[0].act)} ${g.dec[0].at.slice(11, 16)}</span>` : "";
  return `<div class="gp l${sjLv(g.top)}${sel ? " on" : ""}"><button class="gh" data-r="${escH(g.rows[0].id)}">
      <span class="gn">${all ? `<i>${escH(g.sigun)}</i>` : ""}${escH(g.emd)} <em>${escH(g.fam)}</em></span>
      ${SJ_STG.map(s => sjPct(g.st[s])).join("")}<span class="et">${g.met ? "넘음" : g.soon < 99 ? `${g.soon}시간 뒤` : "—"}</span>
      <span class="gc">${g.rows.length}곳${done}</span></button><div class="sbs">${subs}</div></div>`;
}
/* 조건 막대 — 지금/필요. '그리고'로 묶인 조건은 가장 덜 찬 것이 그 기준의 % */
const sjParts = ps => ps.map(p => `<div class="pt"><span>${escH(p.label || "")}</span><i><u class="b${sjLv(p.pct ?? 0)}" style="width:${Math.min(100, p.pct ?? 0)}%"></u></i>
  <b>${p.now == null ? "모름" : `${p.now}`}<small>/${p.need}${escH(p.unit || "")}</small></b><em class="t${sjLv(p.pct ?? 0)}">${p.pct == null ? "" : `${p.pct}%`}</em></div>`).join("");
function sjDetail() {
  const r = (SJ.d?.rows || []).find(x => x.id === SJ.sel);
  if (!r) return sjTimeline();                           // 지구를 안 골랐으면 단계 시간표(07d)
  const b = sjB(r), o = r.b[SJ.basis === "grid" ? "aws" : "grid"], recs = SJ.log.filter(x => x.sigun === r.sigun && x.emd === r.emd && x.fam === r.fam);
  const stg = SJ_STG.map(s => {
    const c = b.st[s];
    if (!c) return "";
    return `<div class="sx"><div class="sxh"><b>${s}</b>${sjPct(c)}<span>${sjEtaTxt(c) === "넘음" ? "기준 넘음" : c.eta ? `${c.eta}시 도달 예상` : c.unk ? "자료 없음" : r.fc6h == null ? "예보를 받지 못해 언제 넘을지 모름" : r.later ? "내일 24시까지 넘지 않음" : `앞으로 ${SJ.d.fc_n || 6}시간 안에는 넘지 않음`}</span></div>
      <div class="rl">${escH(c.rule)}${c.partial ? " · 모르는 조건은 빼고 계산" : ""}</div>${sjParts(c.parts || [])}</div>`;
  }).join("");
  const ppl = SJ.ct?.people?.[r.id] || [];
  const msg = encodeURIComponent(`${r.sigun} ${r.emd} ${sjName(r)} ${r.fam} 강우 기준 근접 — 통제 · 사전대피 여부 판단 바랍니다. (경남 재난안전상황실)`);
  const who = SJ.ct?.pin ? `<form class="sj-pin"><input type="password" inputmode="numeric" autocomplete="off" placeholder="연락처 잠금 번호"><button>열기</button></form>`
    : SJ.ct?.err ? `<p class="mute">${escH(SJ.ct.err)}</p>` : SJ.ct?.on === false ? `<p class="mute">연락처 파일이 없다</p>`
    : ppl.map((p, n) => `<div class="ps"><span>${escH((p.who || "").replace(/담당부서\s*/g, "") || `담당${n + 1}`)}</span>${p.tel ? `<a class="tel" href="tel:${escH(p.tel.replace(/[^0-9-]/g, ""))}" data-ct="${n + 1}|전화">📞 ${escH(p.tel)}</a>` : `<em class="mute">번호 없음</em>`}`
      + (/^01/.test(p.tel || "") ? `<a class="sms" href="sms:${escH(p.tel.replace(/[^0-9]/g, ""))}?body=${msg}" data-ct="${n + 1}|문자">✉ 문자</a>` : "") + `</div>`).join("") || `<p class="mute">이 지구 담당자가 표에 없다</p>`;
  const rpl = SJ.ct?.pin || SJ.ct?.err ? "" : `<button class="rpl" data-rpl title="이 지구 회신 링크를 담당자에게 문자로 — 받는 사람 · 글 · 휴대폰 화면을 먼저 본다(보내기 전에는 기록이 남지 않는다)">✉ 회신 링크 문자</button>`;
  const acts = [...SJ_STG.map(s => [SJ_ACT[s], s]), ["보류", ""]].map(([a, s]) => {
    const on = recs.find(x => x.act === a && (x.note || "").includes(sjName(r)));
    return `<button class="ac${on ? " on" : ""}" data-act="${a}" data-s="${s}">${on ? "✔ " : ""}${a}</button>`;
  }).join("");
  const sl = r.slide && (r.slide.fcst || r.slide.pred);
  return `<div class="dbar"><button class="bk" data-unsel>← 단계 시간표</button><button class="dpm" data-dpop aria-pressed="${SJ.dpop}" title="${SJ.dpop ? "오른쪽에 고정해 보기" : "가운데 큰 창(팝업)으로 보기"} — 고른 것을 기억한다" aria-label="상세 보기 바꾸기 — 오른쪽 고정 · 팝업">${SJ.dpop ? "◨" : "⧉"}</button>`
    + `<button class="dx" data-unsel title="닫기 (Esc)" aria-label="상세 닫기">✕</button></div><div class="dt"><div class="dh"><b>${escH(sjName(r))}</b><span>${escH(r.sigun)} ${escH(sjAddr(r))}</span><span>${escH(r.kind || r.fam)}${r.shelter && r.shelter !== "–" ? ` · 대피 ${escH(r.shelter)}` : ""}</span>
      ${sl ? `<span class="slb">산사태${escH((r.slide.fcst || r.slide.pred).kind)} ${r.slide.fcst ? "예보" : "예측"} ${r.slide.late ? "앞서 받은 발령 — 지금은 확인 못 함" : "발령 중"}</span>` : ""}</div>
    <div class="dsec"><h5>위치</h5>${sjMapHtml(r)}${r.pos ? `<p>${r.pos[0].toFixed(5)}, ${r.pos[1].toFixed(5)} <span class="mute">— 지번 필지 중심</span></p>` : ""}
      <p class="mute">${r.where === "지구" ? "판정 비 = 이 지구 자리(둘레 1.5km 가장 많이 온 칸) · 예보는 읍면동"
        : `${r.pos ? "지구 자리 비를 아직 못 받아" : SJ.geo?.state === "받는 중" ? `지구 위치 받는 중(${SJ.geo.done}/${SJ.geo.total}) —` : "지구 위치가 없어"} 읍면동에서 가장 많이 온 칸으로 판정`}</p></div>
    ${sjLandslide(r)}
    ${sjTerrain(r)}
    <div class="dsec"><h5>결정 — 판단 기록에 남는다</h5><div class="acs">${acts}</div></div>
    <div class="dsec"><h5>담당</h5>${who}${rpl}${sjRpBox(r)}</div>
    <div class="dsec"><h5>판정 · ${SJ_BN[SJ.basis]} 기준 <span class="mute">(조건이 '그리고'면 가장 덜 찬 것이 그 기준의 %)</span></h5>${stg}
      ${o ? `<p class="mute">${SJ_BN[SJ.basis === "grid" ? "aws" : "grid"]} 기준이면 ${SJ_STG.map(s => o.st[s] ? `${s} ${o.st[s].pct}%` : "").filter(Boolean).join(" · ")}</p>` : ""}</div>
    ${r.rule ? `<div class="dsec"><h5>지구 기준 (원문) ${b.site != null ? sjPct({ pct: b.site }) : b.site_unk ? sjPct({ unk: true, pct: 0 }) : ""}</h5><div class="rl">${escH(r.rule)}</div>
      ${b.series?.site?.length ? `<p><b>${escH(siteText(b.series.site, SJ.d?.regions?.[r.fam]).replace("이 지구 자체 기준: ", "숫자로: "))}</b></p>` : ""}
      ${b.site_slide ? `<p class="mute">산사태 예보 발령이 기준 — ${b.site_unk ? (b.site >= 100 ? "앞서 받은 발령, 지금은 확인 못 함" : "발령 여부를 받지 못함(호우 · 태풍 특보 때만 받는다)") : b.site >= 100 ? "발령 중" : "발령 없음"}</p>` : sjParts(b.site_parts || [])}
      ${r.soil ? `<div class="soilx s-${r.soil.st}"><b>토양함수 ${r.soil.need}% — ${SJ_SOIL[r.soil.st]}</b><span>${r.soil.now ? `산림청 예측정보(${escH(r.sigun)} 시군 단위): 지수 ${escH(r.soil.now)}` : "산림청 예측정보를 받지 못함(호우 · 태풍 특보 때만 받는다)"}</span>
        ${r.soil.st === "check" ? `<span>80~100% 사이라 이 숫자로는 못 가린다 — 산사태정보시스템에서 이 읍면동 지수 확인</span>` : ""}</div>` : ""}
      <p class="mute">원문 조건 중 가장 많이 찬 것을 % 로 — 토양함수는 산림청 예측정보(주의보 80% · 경보 100%)로 명백한 것만</p></div>` : ""}
    <div class="dsec"><h5>강수 (누적 · 시간당)</h5>${["grid", "aws"].map(k => r.b[k] ? `<div class="rn${k === SJ.basis ? " on" : ""}"><span>${SJ_BN[k]}</span><b>${r.b[k].rain["24h"] ?? "—"}㎜ · ${r.b[k].rain["1h"] ?? "—"}㎜/h</b><em>3시간 ${r.b[k].rain["3h"] ?? "—"}㎜</em></div>` : "").join("")}
      ${r.fc6h != null ? `<div class="rn"><span>앞으로</span><b>${SJ.d.fc_n || 6}시간 ${r.fc6h}㎜</b><em>${r.later ? `그 뒤 오늘 ${r.later.today} · 내일 ${r.later.tomorrow}㎜` : ""}</em></div>`
        : SJ.d.fc_n === 0 ? `<div class="rn"><span>앞으로</span><em>초단기예보를 받지 못함</em></div>` : ""}</div>
    ${recs.length ? `<div class="dsec"><h5>이 묶음 기록</h5>${recs.slice(0, 6).map(x => `<div class="lg"><time>${x.at.slice(11, 16)}</time><b>${escH(x.act)}</b> ${escH(x.stage || "")} ${escH(x.note || "")}<i data-del="${x.id}">✕</i></div>`).join("")}</div>` : ""}</div>`;
}
/* 왼쪽 탭 — 지금 할 일(규칙 보고) · 위키 문서(문서 서식) · 물어보기 · 판단 기록 */
const SJ_PG = {};
const sjTabs = () => ["단계판", "지금 할 일", "위기경보와 비상단계", "통제·대피 기준", "시군 상황관리반 행동매뉴얼",
  ...(SJ.sg === "거제" ? ["거제시 단계별 업무"] : SJ.sg === "통영" ? ["통영시 단계별 업무"] : []), "판단 기록"];   // 물어보기는 떠 있는 AI 창(07d)
/* 왼쪽 탭 아이콘 — 한 줄에 다 들어가게. 고른 탭만 이름까지, 마우스를 대면 전체 이름 */
const SJ_TI = {
  단계판: '<rect x="1.5" y="2" width="3.5" height="12" rx="1"/><rect x="6.25" y="2" width="3.5" height="8" rx="1"/><rect x="11" y="2" width="3.5" height="5" rx="1"/>',
  "지금 할 일": '<path d="M2 4l1.3 1.3L5.6 3M2 8.5l1.3 1.3 2.3-2.3M2 13l1.3 1.3 2.3-2.3M8 4.2h6M8 8.7h6M8 13.2h6"/>',
  "위기경보와 비상단계": '<path d="M8 1.8L15 14H1z"/><path d="M8 6.2v3.6M8 11.6v.4"/>',
  "통제·대피 기준": '<path d="M6 2h7v12H6M9 8H1.5M4 5.5L1.5 8 4 10.5"/>',
  "시군 상황관리반 행동매뉴얼": '<circle cx="5.5" cy="5" r="2.2"/><circle cx="11" cy="5.6" r="1.8"/><path d="M1.5 13.5c0-2.4 1.8-4 4-4s4 1.6 4 4M10 9.6c2.4-.4 4.5 1 4.5 3.9"/>',
  "판단 기록": '<circle cx="8" cy="8" r="6.2"/><path d="M8 4.5V8l2.5 1.6"/>',
  book: '<path d="M2 2.5h4.5A1.5 1.5 0 018 4v10a1.5 1.5 0 00-1.5-1.5H2zM14 2.5H9.5A1.5 1.5 0 008 4v10a1.5 1.5 0 011.5-1.5H14z"/>',
};
const SJ_TN = { "위기경보와 비상단계": "비상단계", "통제·대피 기준": "통제·대피", "시군 상황관리반 행동매뉴얼": "상황관리반", "거제시 단계별 업무": "거제 매뉴얼", "통영시 단계별 업무": "통영 매뉴얼" };
const sjIn = s => escH(s).replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/g, '<span class="wk">$2</span>').replace(/\[\[([^\]]+)\]\]/g, '<span class="wk">$1</span>')
  .replace(/\*\*(.+?)\*\*/g, "<b>$1</b>").replace(/`([^`]+)`/g, "<code>$1</code>").replace(/&lt;br\s*\/?(&gt;|>)/g, "<br>");
function sjMd(md) {
  const L = String(md || "").split(/\r?\n/), out = [];
  for (let i = 0; i < L.length; i++) {
    const l = L[i];
    if (/^\s*\|/.test(l)) {                                 // 표 — 둘째 줄(---)은 건너뛴다
      const rows = [];
      while (i < L.length && /^\s*\|/.test(L[i])) rows.push(L[i++].trim().replace(/^\||\|$/g, "").split("|").map(c => c.trim()));
      i--;
      const body = rows.filter((r, n) => !(n === 1 && r.every(c => /^:?-{2,}:?$/.test(c))));
      out.push(`<table><thead><tr>${body[0].map(c => `<th>${sjIn(c)}</th>`).join("")}</tr></thead><tbody>${body.slice(1).map(r => `<tr>${r.map(c => `<td>${sjIn(c)}</td>`).join("")}</tr>`).join("")}</tbody></table>`);
      continue;
    }
    const co = /^>\s*\[!(\w+)\]\s*(.*)$/.exec(l);
    if (co || /^>\s?/.test(l)) {                             // 콜아웃 · 인용 — 이어진 '>' 줄을 한 덩어리로
      const box = [];
      if (co) i++;
      while (i < L.length && /^>\s?/.test(L[i])) box.push(L[i++].replace(/^>\s?/, ""));
      i--;
      out.push(`<div class="co ${co ? escH(co[1].toLowerCase()) : "q"}">${co && co[2] ? `<b class="ct">${sjIn(co[2])}</b>` : ""}${sjMd(box.join("\n"))}</div>`);
      continue;
    }
    const h = /^(#{1,4})\s+(.*)$/.exec(l), li = /^(\s*)([-*]|\d+[.)])\s+(.*)$/.exec(l);
    if (h) out.push(`<h${Math.min(6, h[1].length + 2)}>${sjIn(h[2])}</h${Math.min(6, h[1].length + 2)}>`);
    else if (li) out.push(`<div class="li${li[1].length ? " sub" : ""}"><i>${/\d/.test(li[2]) ? escH(li[2]) : "·"}</i><span>${sjIn(li[3])}</span></div>`);
    else if (l.trim() && !/^\s*(-{3,}|\*{3,})\s*$/.test(l)) out.push(`<p>${sjIn(l)}</p>`);
  }
  return out.join("");
}
async function sjTab(name) {
  SJ.tab = name;
  const box = $("sj-l");
  box.querySelectorAll("[data-tab]").forEach(b => b.classList.toggle("on", b.dataset.tab === name));
  const bd = box.querySelector(".mbd");
  if (name === "단계판") { bd.innerHTML = sjBoard(); return; }
  if (name === "지금 할 일") {
    const r = SJ.rep;
    bd.innerHTML = r ? `${r.flash ? `<div class="co warning"><b class="ct">속보</b><p>${sjIn(r.flash.text)}</p></div>` : ""}` + (r.sections || []).map(s => `<h4>${sjIn(s.h)}</h4>`
      + s.items.map(x => `<div class="li"><i>·</i><span>${sjIn(x)}</span></div>`).join("")).join("") : `<p class="mute">보고를 만드는 중…</p>`;
    return;
  }
  if (name === "판단 기록") {
    // 지난 호우(사건 묶음) — 고르면 그 호우의 단계 이력과 판단 기록을 시각 순으로 한 줄에
    const hm = t => (t || "").slice(5, 16).replace("T", " "), evs = (await getJson("/api/events").catch(() => ({ rows: [] }))).rows;
    const pick = `<select id="sj-ev" aria-label="호우 고르기"><option value="">지금 — 판단 기록</option>` + evs.map(e => `<option value="${e.id}"${String(SJ.ev) === String(e.id) ? " selected" : ""}>`
      + `${hm(e.start)} ~ ${e.end ? hm(e.end) : "진행 중"} · ${escH(e.alerts.join(" · ") || "특보 없음")} · 단계 ${e.log} · 결정 ${e.decisions}</option>`).join("") + `</select>`
      + `<p class="mute">한 줄에 시각 순으로 — 단계 · ✍ 판단 · 📨 현장 요청 · 회신(📝 메모 · 📷 사진은 지구 상세 '이 지구 기록 전부'에서)</p>`;
    if (SJ.ev && evs.some(e => String(e.id) === String(SJ.ev))) {
      const d = await getJson(`/api/events/${SJ.ev}`);
      bd.innerHTML = pick + (d.rows.map(x => x.kind === "field"
        ? `<div class="lg fd"><time>${hm(x.at)}</time>📨 <b>현장 ${escH(x.step)}</b> ${escH(x.sigun)} ${escH(x.name)}${x.memo ? " 📝" : ""}${x.photo ? " 📷" : ""}</div>`
        : x.kind === "stage"
        ? `<div class="lg ev"><time>${hm(x.at)}</time>${STG_EMO[x.stage] || ""} <b>${escH(x.stage || "")} ${x.st === "met" ? "충족" : "근접"}</b> ${escH(x.sigun)} ${escH(x.emd || "")} ${escH(x.fam || "")}${x.pct != null ? ` ${x.pct}%` : ""} <span class="mute">${escH(x.rule || "")}</span></div>`
        : `<div class="lg dc"><time>${hm(x.at)}</time>✍ <b>${escH(x.act)}</b> ${escH(x.sigun)} ${escH(x.emd || "")} ${escH(x.fam || "")} ${escH(x.stage || "")}${x.pct != null ? ` ${x.pct}%` : ""}${x.note ? ` — ${escH(x.note)}` : ""}</div>`).join("")
        || `<p class="mute">이 호우에는 단계가 바뀐 기록도 결정도 없다</p>`);
      return;
    }
    bd.innerHTML = pick + (SJ.log.map(x => `<div class="lg"><time>${x.at.slice(5, 16).replace("T", " ")}</time><b>${escH(x.act)}</b> ${escH(x.sigun)} ${escH(x.emd || "")} ${escH(x.fam || "")} ${escH(x.stage || "")}${x.pct != null ? ` ${x.pct}%` : ""}${x.note ? ` — ${escH(x.note)}` : ""}<i data-del="${x.id}">✕</i></div>`).join("")
      || `<p class="mute">아직 없다 — 지구를 골라 오른쪽에서 결정하면 시각 · 도달률과 함께 남는다(서버 공유)</p>`) + `<form id="sj-note"><input maxlength="300" placeholder="메모 남기기"><button>남기기</button></form>`;
    return;
  }
  bd.innerHTML = `<p class="mute">읽는 중…</p>`;
  try { SJ_PG[name] ||= await getJson(`/api/wiki/page?name=${encodeURIComponent(name)}`); }
  catch (e) { bd.innerHTML = `<p class="mute">못 읽었다 — ${escH(e.message)}</p>`; return; }
  if (SJ.tab !== name) return;
  bd.innerHTML = `<div class="src">${escH(SJ_PG[name].src || "")}${SJ_PG[name].date ? ` · 기준일 ${escH(SJ_PG[name].date)}` : ""}`
    + ` <button class="g wed-go" title="이 위키 글 고치기 — 관리자는 바로 반영, 다른 계정은 관리자 검토 뒤">고치기</button></div>${sjMd(SJ_PG[name].text)}`;
  bd.querySelector(".wed-go")?.addEventListener("click", () => sjWikiEdit(name, bd));
}
/* 위키 [고치기] — 글 통째(머리말 포함)를 고쳐 요청으로 보낸다(app/wikiedit.py). 관리자는 1분 안에 깃에 반영, 다른 계정은 검토 뒤 */
async function sjWikiEdit(name, bd) {
  let s, me;
  try { [s, me] = await Promise.all([getJson(`/api/wiki/src?name=${encodeURIComponent(name)}`), getJson("/api/auth/me").catch(() => ({}))]); }
  catch (e) { return toast(`글을 못 읽었다 — ${e.message}`); }
  const adm = me.user?.role === "admin";
  bd.innerHTML = `<div class="wed"><div class="src">${escH(s.path)} — ${adm ? "관리자: 저장하면 1분 안에 위키에 반영된다(깃 커밋)" : "저장하면 고치기 요청 — 관리자가 검토한 뒤 반영된다"}</div>
    <textarea aria-label="위키 글 고치기" spellcheck="false"></textarea>
    <div class="wed-b"><button class="g" data-w="save">${adm ? "저장 · 반영" : "요청 보내기"}</button><button class="g" data-w="x">취소</button><span role="status"></span></div></div>`;
  const ta = bd.querySelector("textarea"), st = bd.querySelector("[role=status]"), back = () => { delete SJ_PG[name]; if (SJ.tab === name) sjTab(name); };
  ta.value = s.text;
  ta.focus();
  bd.querySelector("[data-w=x]").addEventListener("click", back);
  bd.querySelector("[data-w=save]").addEventListener("click", async ev => {
    const btn = ev.currentTarget;
    btn.disabled = true; st.textContent = "보내는 중…";
    try {
      const r = await fetch("/api/wiki/note", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, base: s.sha, text: ta.value }) });
      const j = await r.json().catch(() => ({}));
      if (r.status === 409) {                          // 그 사이 다른 곳에서 고쳤다 — 지금 글을 보여 주고 다시 고치게
        s = j.cur; st.textContent = "그 사이 다른 곳에서 고쳤다 — 내 고침은 아래 칸에 남겨 뒀다. 지금 글과 맞춰 다시 저장";
        if (!bd.querySelector(".wed-cur")) ta.insertAdjacentHTML("beforebegin", `<details class="wed-cur" open><summary>지금 위키 글</summary><pre></pre></details>`);
        bd.querySelector(".wed-cur pre").textContent = s.text;
        btn.disabled = false; return;
      }
      if (!r.ok) throw new Error(j.detail || r.status);
      if (j.same) { toast("바뀐 것이 없다"); return back(); }
      if (!j.auto) { toast("고치기 요청을 보냈다 — 관리자가 검토한 뒤 반영된다"); return back(); }
      st.textContent = "보냈다 — 위키에 반영되기를 기다리는 중(1분 안)…";
      const want = ta.value.replace(/\r\n/g, "\n");
      for (let i = 0; i < 30; i++) {                   // claude-dev 의 wiki-queue auto 가 원본에 쓰고 커밋한다(1분마다)
        await new Promise(f => setTimeout(f, 6000));
        const c = await getJson(`/api/wiki/src?name=${encodeURIComponent(name)}`).catch(() => null);
        if (c && c.text === want) { toast("위키에 반영했다 — 깃 커밋 · GitHub 까지"); return back(); }
      }
      st.textContent = "3분이 지나도 반영되지 않았다 — 요청은 남아 있다. claude-dev 의 wiki-queue 를 확인";
      btn.disabled = false;
    } catch (e) { st.textContent = `보내지 못했다 — ${e.message}`; btn.disabled = false; }
  });
}
function sjRender() {
  const d = SJ.d;
  if (!d) return;
  const all = SJ.sg === "all", h = d.head, gs = sjGroups(), n100 = gs.filter(g => g.met).length;
  const RVN = ["정상", "관심", "주의보", "경보", "심각"];
  const wn = sjWarn(d), rl = h?.river?.late;               // 하천 — 묵은 값이면 잰 시각을 붙이고, 기준 아래였으면 '모름'
  const hud = [["특보", all ? "" : sjAlTxt(d, (h?.alerts || []).join(" · ") || "없음")], ["넘은 묶음", `${n100}`],
    ...(h?.river ? [[h.river.name.replace(/^[가-힣]+[시군]\(|\)$/g, ""), rl && !(h.river.stage > 0) ? `모름(${rl} 값 ${(+h.river.v).toFixed(2)}m)`
      : `${(+h.river.v).toFixed(2)}m ${rl ? `${rl} ` : ""}${RVN[h.river.stage] || ""}`]] : []),
    ...(h ? [[`앞으로 ${d.fc_n || 6}시간`, h.fc6h == null ? "예보 받지 못함" : `${h.fc6h}㎜`],
      ["오늘 · 내일 더", h.later ? `${h.later.today} · ${h.later.tomorrow}㎜` : "예보 받지 못함"]] : []),
    ...(d.landslide?.level ? [["산사태 위기경보(참고 추정)", d.landslide.level]] : [])].filter(x => x[1])
    .map(([k, v]) => `<div><em>${escH(k)}</em><b>${escH(String(v))}</b></div>`).join("");
  $("sj-top").innerHTML = `<h2><select id="sj-sg" aria-label="시군">${["all", ...ORDER_GN()].map(s => `<option value="${s}"${s === SJ.sg ? " selected" : ""}>${s === "all" ? "경남 전체" : s}</option>`).join("")}</select></h2>
    <div class="ttl">상황판단<br><span>${d.tm ? `${+d.tm.slice(4, 6)}.${+d.tm.slice(6, 8)}. ${d.tm.slice(8, 10)}:${d.tm.slice(10, 12)} 실황` : ""}${d.computed_at ? ` · <span class="ago${sjOld() ? " old" : ""}" title="서버가 판정을 센 시각 — 5분마다 저절로 다시 받는다(글을 적는 동안은 미룬다). 서버는 2분 남짓 같은 계산을 준다">${escH(sjAgoTxt())}</span> <button class="g" id="sj-re" title="캐시를 건너뛰고 지금 다시 센다(경남 전체는 수 초~수십 초)">다시 계산</button>` : ""}</span></div>
    <div class="hud">${hud}</div>
    <span class="seg">${["grid", "aws"].map(k => `<button data-bs="${k}" class="${SJ.basis === k ? "on" : ""}">${SJ_BN[k]}</button>`).join("")}</span>
    <label class="cut" title="불러올 범위 — 지금 또는 예보(초단기 포함)로 이 % 까지 오를 수 있는 지구만 서버에서 모은다(빠르다)">불러오기<select id="sj-min" aria-label="불러올 범위">${[0, 30, 50, 70, 90].map(v => `<option value="${v}"${v === SJ.min ? " selected" : ""}>${v ? `${v}% 이상만` : "전부"}</option>`).join("")}</select></label>
    <label class="cut"><input type="checkbox" id="sj-cut"${SJ.cut.on ? " checked" : ""}><input type="number" id="sj-cutp" min="10" max="100" step="5" value="${SJ.cut.pct}">% 이상</label>
    <div class="wif"><b>만약에</b><span class="wt">${[SJ.addH && `매시간 +${SJ.addH}㎜`, SJ.add24 && `24시간 +${SJ.add24}㎜`].filter(Boolean).join(" · ")}</span>
      <input type="range" id="sj-k" min="50" max="300" step="10" value="${Math.round(SJ.k * 100)}" title="초단기 · 단기예보 시우량 배수"><i>×${SJ.k.toFixed(1)}</i>
      <button class="cog" id="sj-cog" title="만약에 설정 — 매시간 · 24시간 더 오는 비" aria-label="만약에 설정">⚙</button>
      <div class="pop" id="sj-wpop"${SJ.wopen ? "" : " hidden"}><div class="kn"><span>매시간 더</span><input type="number" id="sj-addh" min="0" max="100" step="5" value="${SJ.addH}"><span>㎜ · 앞으로 24시간</span></div>
        <div class="kn"><span>24시간 안에 더</span><input type="number" id="sj-add24" min="0" max="500" step="10" value="${SJ.add24}"><span>㎜ · 고루 나눠</span></div>
        <div class="kn"><span></span><button id="sj-k0" class="g">처음대로</button><button id="sj-wok" class="g">닫기</button></div></div></div>
    <button class="aib${SJ.ai ? " on" : ""}" id="sj-aib" title="AI 묻기 — 떠 있는 창">AI 묻기</button>
    <span class="pn"><button data-pane="l" class="${SJ.pane.l ? "on" : ""}" title="왼쪽 패널(단계판 · 매뉴얼) 열기 · 닫기 — [" aria-label="왼쪽 패널 열기 · 닫기">◧</button><button data-pane="r" class="${SJ.pane.r ? "on" : ""}" title="오른쪽 패널(시간표 · 지구 상세) 열기 · 닫기 — ]" aria-label="오른쪽 패널 열기 · 닫기">◨</button></span>
    ${SJ_SOLO ? "" : `<button class="x" id="sj-x" aria-label="닫기 (Esc)">✕</button>`}
    ${wn.length || h?.river_miss ? `<p class="sj-wn" role="status">${escH([...wn, h?.river_miss && `수위를 받지 못함: ${h.river_miss}`].filter(Boolean).join(" · "))}</p>` : ""}`;
  sjPane("l", SJ.pane.l); sjPane("r", SJ.pane.r);
  let cur = -1, body = "";
  const shown = SJ.more ? gs : gs.filter((g, i) => g.sec < 3 || i < 60);
  for (const g of shown) {
    if (g.sec !== cur) { cur = g.sec; body += `<div class="sec s${cur}"><b>${SJ_SEC[cur]}</b><span>${gs.filter(x => x.sec === cur).length}</span></div>`; }
    body += sjGroup(g);
  }
  $("sj-c").innerHTML = `<div class="sjp" id="sj-plot">${sjPlotInner()}</div>${d.min && d.n_all > d.rows.length ? `<div class="sj-flt" role="status">전체 ${d.n_all}곳 중 ${d.rows.length}곳만 — 지금 · 예보(초단기 포함)로 ${d.min}% 까지 오를 수 있는 곳 <button id="sj-all">전부 보기</button></div>` : ""}<div class="lh"><span>읍면동 · 유형</span><span>통제</span><span>사전대피</span><span>긴급대피</span><span>도달</span><span>지구</span></div>`
    + (body || `<div class="sj-ld">${SJ.cut.on ? `${SJ.cut.pct}% 이상인 곳이 없다` : "지구가 없다"}</div>`)
    + (gs.length > shown.length ? `<button class="more" id="sj-more">나머지 ${gs.length - shown.length}묶음 더 보기</button>` : "")
    + `<p class="mute foot">좌표가 있는 지구는 그 자리 비, 없으면(*) 읍면동 최대 칸 · 예보는 읍면동 · 색: 50 · 70 · 80 · 90 · 100% 이상${SJ.basis === "aws" && d.aws_drop ? ` · 빠진 시간이 많은 관측소 ${d.aws_drop}곳은 뺌` : ""}</p>`;
  $("sj-d").innerHTML = sjDetail();
  sjDpop(); sjMapDraw();
  if (!$("sj-l").querySelector(".mtab")) $("sj-l").innerHTML = `<div class="mtab"></div><div class="mbd"></div>`;
  $("sj-l").querySelector(".mtab").innerHTML = sjTabs().map(n => `<button data-tab="${escH(n)}" data-tip="${escH(n)}" aria-label="${escH(n)}">`
    + `<svg viewBox="0 0 16 16" aria-hidden="true">${SJ_TI[n] || SJ_TI.book}</svg><span>${escH(SJ_TN[n] || n)}</span></button>`).join("");
  SJ.tabP = sjTab(sjTabs().includes(SJ.tab) ? SJ.tab : "단계판");
  if (SJ.ai) sjAiDraw();
}
function sjMin(v) { SJ.min = v; try { localStorage.setItem("gn-sj-min", v); } catch {} sjLoad(); }
/* 상세 팝업 — 같은 #sj-d 를 가운데 큰 창으로(css #sj.dpop). 지구를 골랐을 때만. 뒤판(#sj-bd)은 회신 문자 미리보기와 함께 쓴다 */
function sjDpop() {
  const on = SJ.dpop && (SJ.d?.rows || []).some(x => x.id === SJ.sel), was = $("sj").classList.contains("dpop");
  $("sj").classList.toggle("dpop", on);
  $("sj-d").setAttribute("role", on ? "dialog" : "complementary");
  if (on) $("sj-d").setAttribute("aria-modal", "true"); else $("sj-d").removeAttribute("aria-modal");
  sjBd();
  if (on && !was) { $("sj-d").tabIndex = -1; $("sj-d").focus(); }
}
function sjBd() {
  let bd = $("sj-bd");
  if (!bd) { bd = document.createElement("div"); bd.id = "sj-bd"; bd.className = "sj-bd"; $("sj").append(bd); }
  bd.hidden = !$("sj").classList.contains("dpop");
}
/* Esc — 회신 문자 미리보기 → 상세 팝업 순서로 닫는다(11-misc 의 Esc 가 먼저 부른다). 닫았으면 true */
function sjEsc() {
  if (SJ_RP.rid) { sjRp(null); return true; }
  if ($("sj").classList.contains("dpop")) { SJ.sel = null; sjRender(); return true; }
  return false;
}
/* 회신 링크 문자 — 미리보기는 기록 없이(preview), [문자 앱 열기] · [복사] 를 누를 때 요청을 남긴다. 글 · 링크는 reply.html 과 같은 /api/reply/ask
   링크 바깥 주소는 reply.html 에 넣은 것(localStorage reply-base — 같은 출처라 함께 쓴다). 이름 · 번호는 잠금 번호 뒤, AI 로 넘기지 않는다.
   한 벌을 두 창에서 — 상황판단(지구 상세의 단추)과 지도(고정한 지구 카드의 문자 단추, 06e). 상자 · 뒤판은 body 에 붙는다(#sj 가 숨은 지도 창에서도).
   sjRp(rid, ctx) — ctx {name, fam, st 단계별 판정, basis 기준 이름, tel 미리 고를 받는 사람, back 닫으면 돌아갈 단추, after 요청을 남긴 뒤} */
const SJ_RP = { rid: null, note: "", j: null, done: false, pi: 0, tab: "sms", info: "", name: "", tel: "", mtel: "", back: null, after: null };   // pi "m" = 직접 넣은 번호(mtel)
/* 요청 한 줄 기본값 — 그 지구에서 지금 넘은 가장 높은 단계 · 유형으로. 결정 단추(SJ_ACT)와 같은 말. % 는 문자에 넣지 않고 기록(info)에만 */
const SJ_RQ = { 산사태: "위험 구간 출입을 통제", 하천: "하천변 · 둔치 출입을 통제", 지하공간: "지하차도 · 지하공간 출입을 통제", "침수·해안": "침수 우려 도로 · 해안 출입을 통제" };
function sjRpNote(fam, st, basis) {                         // st = 판정 줄 b.st({통제: {pct, met}, …}) — 두 창이 같은 모양을 넘긴다
  st = st || {};
  const s = [...SJ_STG].reverse().find(k => st[k]?.met);
  const top = SJ_STG.map(k => [k, st[k]]).filter(([, c]) => c).sort((x, y) => y[1].pct - x[1].pct)[0];
  SJ_RP.info = top ? `${top[0]} ${top[1].pct}% · ${fam} · ${basis}` : "";
  return s === "긴급대피" ? "즉시 대피 조치하고 알려 주세요" : s === "사전대피" ? "주민 사전대피를 안내하고 알려 주세요"
    : s === "통제" ? `${SJ_RQ[fam] || "현장 출입을 통제"}하고 알려 주세요` : "지금 현장 조치 여부를 알려 주세요";
}
const sjRpCtx = rid => {                                      // 상황판단 창 — 고른 지구 줄에서
  const r = (SJ.d?.rows || []).find(x => x.id === rid);
  return { name: r ? sjName(r) : rid, fam: r?.fam, st: r && sjB(r).st, basis: SJ_BN[SJ.basis], after: async () => { await sjRpList(); sjRender(); } };
};
const sjRpBase = () => { try { return localStorage.getItem("reply-base") || ""; } catch { return ""; } };
async function sjRpAsk(commit) {
  const res = await fetch("/api/reply/ask", { method: "POST", headers: { "content-type": "application/json", "x-pin": sjPin() },
    body: JSON.stringify({ rids: [SJ_RP.rid], note: SJ_RP.note, base: sjRpBase(), preview: !commit, single: true, info: SJ_RP.info }) });
  const j = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(j.detail || res.status);
  return j;
}
async function sjRp(rid, ctx) {
  let box = $("sj-rp"), bd = $("rp-bd");
  if (!box) {
    bd = document.createElement("div"); bd.id = "rp-bd"; bd.className = "rp-bd"; bd.hidden = true;
    bd.addEventListener("click", () => sjRp(null));          // 바깥 누름 — 미리보기만 닫는다(뒤의 상세 · 지도 카드는 그대로)
    box = document.createElement("div"); box.id = "sj-rp"; box.className = "sj-rp"; box.tabIndex = -1; box.hidden = true;
    box.setAttribute("role", "dialog"); box.setAttribute("aria-modal", "true"); box.setAttribute("aria-label", "회신 링크 문자 미리보기");
    box.addEventListener("click", sjRpClick); box.addEventListener("change", sjRpChange); box.addEventListener("input", sjRpInput);
    document.body.append(bd, box);
  }
  if (rid === null) {                                         // 닫기 — 연 단추로 포커스를 돌려준다
    const back = SJ_RP.back;
    Object.assign(SJ_RP, { rid: null, j: null, back: null, after: null });
    box.hidden = bd.hidden = true;
    if (back?.isConnected) back.focus();
    return;
  }
  if (rid !== undefined) {
    const c = ctx || sjRpCtx(rid);
    Object.assign(SJ_RP, { rid, j: null, done: false, pi: 0, mtel: "", tab: "sms", name: c.name || rid, tel: c.tel || "", back: c.back || document.activeElement, after: c.after || null,
      note: sjRpNote(c.fam, c.st, c.basis || "") });
  }
  if (!SJ_RP.rid) return;
  box.hidden = bd.hidden = false;
  const head = `<header><b>회신 링크 문자 — ${escH(SJ_RP.name)}</b><span class="mute">${SJ_RP.done ? "요청을 남겼다" : "미리보기 — 아직 기록이 남지 않았다"}</span><button class="dx" data-rpx aria-label="미리보기 닫기 (Esc)">✕</button></header>`;
  if (!SJ_RP.j) {
    box.innerHTML = `${head}<p class="mute">문자 글을 만드는 중…</p>`;
    if (rid !== undefined) box.focus();
    try { SJ_RP.j = await sjRpAsk(false); } catch (e) { box.innerHTML = `${head}<p class="mute">문자 글을 만들지 못했다 — ${escH(e.message)}</p>`; return; }
    const dg = t => String(t || "").replace(/\D/g, ""), at = SJ_RP.tel && SJ_RP.j.people.findIndex(p => dg(p.tel) === dg(SJ_RP.tel));
    if (at > 0) SJ_RP.pi = at;                                // 지도 카드에서 누른 사람을 받는 사람으로 미리 고른다
    if (!SJ_RP.j.people.length) SJ_RP.pi = "m";               // 표에 번호가 없으면 직접 넣기부터
  }
  const j = SJ_RP.j, ln = j.links[0], base = sjRpBase();
  if (!ln) { box.innerHTML = `${head}<p class="mute">이 지구는 회신 링크를 만들 수 없다(위키 · 연락처 표에 지역ID 가 없다)</p>`; return; }
  const hm = new Date().toTimeString().slice(0, 5);
  box.innerHTML = `${head}<div class="rpb"><div class="rpt">
    <label class="rpn">요청 한 줄<input id="sj-rpn" maxlength="200" value="${escH(SJ_RP.note)}"></label>
    <h5>받는 사람 <span class="mute">번호마다 문자 하나 — 사람이 직접 보낸다 · 고른 사람의 문자가 오른쪽에</span></h5>
    ${j.people.map((p, i) => `<div class="rp1"><label><input type="radio" name="sj-rpp" value="${i}"${i === SJ_RP.pi ? " checked" : ""}>${escH(p.who || "담당")}</label><b>${escH(p.tel)}</b><a class="btn" data-rpgo="${i}">문자 앱 열기</a><button data-rpcp="${i}">문자 글 복사</button></div>`).join("")
      || `<p class="mute">휴대폰 번호를 아는 담당자가 없다 — 아래에 번호를 넣거나 링크를 복사해 전한다 <button data-rpcp="-1">링크 복사</button></p>`}
    <div class="rp1 rpman"><label><input type="radio" name="sj-rpp" value="m"${SJ_RP.pi === "m" ? " checked" : ""}>직접 입력</label><input id="sj-rptel" type="tel" inputmode="tel" autocomplete="off" maxlength="13" placeholder="010-0000-0000" value="${escH(SJ_RP.mtel)}" aria-label="받는 사람 휴대폰 번호 직접 입력"><a class="btn" data-rpgo="m">문자 앱 열기</a><button data-rpcp="m">문자 글 복사</button></div>
    <p class="mute rpmh">표의 번호가 틀렸거나 다른 사람에게 보낼 때 — 번호는 저장하지 않는다(문자 앱에만 넘긴다)</p>
    <h5>보낼 문자 글</h5><pre class="rps"></pre>
    <h5>링크 주소</h5><p class="rpu">${escH(ln.url)}</p>
    ${base ? "" : `<p class="rpw">밖에서 열리는 주소가 아직 없다 — 지금 이 주소(${escH(location.origin)})로 만들어 같은 망 밖 휴대폰에서는 안 열린다. <a href="/reply.html" target="_blank" rel="noopener">현장 회신 화면</a>에서 주소를 넣는다</p>`}
    <p class="mute">${j.demo ? "시연 — [문자 앱 열기] · [복사] 는 되지만 요청 기록은 남기지 않는다" : SJ_RP.done ? "✔ 요청을 남겼다 — 현장 회신 현황(reply.html)에서 회신을 본다" : "[문자 앱 열기] · [복사] 를 누르면 그때 요청 기록이 남는다(지구 진행 기록 · 현황)"}</p></div>
    <div class="rpm"><div class="rptab" role="tablist" aria-label="담당자 휴대폰 화면"><button role="tab" data-rptab="sms">문자 도착</button><button role="tab" data-rptab="page">링크를 열면</button></div>
      <div class="rpph"><div class="rpsms" role="tabpanel" aria-label="문자가 도착한 모습"><div class="rpfrom"><i aria-hidden="true">상</i><b>보낸 사람</b><span>상황실 — 보내는 분의 휴대폰 번호</span></div>
        <time>오늘 ${hm}</time><p class="rpbub"></p></div>
      <iframe src="${escH(new URL(ln.url).pathname)}?pv=1" title="링크를 열면 — 담당자 휴대폰 화면" tabindex="-1" inert></iframe></div></div></div>`;
  sjRpText(); sjRpTab(SJ_RP.tab);
  box.querySelector("iframe").addEventListener("load", sjRpPost);
}
/* 휴대폰 틀(r.html?pv=1, 같은 출처)에 지금 쓰는 요청 한 줄을 보낸다 — 틀을 다시 부르지 않고 '상황실 요청' 카드만 바뀐다 */
function sjRpPost() {
  $("sj-rp")?.querySelector("iframe")?.contentWindow?.postMessage({ type: "gn-rp-note", note: SJ_RP.note }, location.origin);
}
/* 요청 한 줄 · 고른 사람이 바뀌면 글만 고친다(입력 칸 포커스를 지키려고 다시 그리지 않는다). 글은 서버가 만든 것 그대로 */
const sjRpSms = p => (p ? p.sms : SJ_RP.j.links[0].sms || SJ_RP.j.links[0].url);    // 글은 서버(reply.sms_one)가 만든 것 그대로 — 직접 넣은 번호는 받는 사람 자리 없는 글
const sjRpTel = () => { const d = SJ_RP.mtel.replace(/\D/g, ""); return /^01\d{8,9}$/.test(d) ? d : ""; };   // 직접 넣은 번호 — 휴대폰만
let SJ_RPT = 0;
function sjRpNoteIn(v) {                                  // 요청 한 줄 — 칠 때마다 잠깐 뒤 미리보기(기록 없음)를 다시 받아 글만 바꾼다
  Object.assign(SJ_RP, { note: v.trim().slice(0, 200) || "지금 현장 조치 여부를 알려 주세요", done: false });
  sjRpPost();
  clearTimeout(SJ_RPT);
  SJ_RPT = setTimeout(async () => {
    const want = SJ_RP.note;
    try { const j = await sjRpAsk(false); if (want === SJ_RP.note && SJ_RP.rid) { SJ_RP.j = j; sjRpText(); } } catch {}
  }, 300);
}
function sjRpText() {
  const box = $("sj-rp"), ps = SJ_RP.j.people, txt = sjRpSms(SJ_RP.pi === "m" ? null : ps[SJ_RP.pi] || ps[0]);
  box.querySelector(".rps").textContent = txt;
  box.querySelector(".rpbub").innerHTML = escH(txt).replace(/https?:\/\/[^\s<]+/g, u => `<a href="#" data-rpopen>${u}</a>`);
  box.querySelectorAll("[data-rpgo]").forEach(a => {
    if (a.dataset.rpgo === "m") { const t = sjRpTel(); a.href = t ? `sms:${t}?&body=${encodeURIComponent(sjRpSms(null))}` : "#"; a.setAttribute("aria-disabled", String(!t)); return; }
    const p = ps[+a.dataset.rpgo]; a.href = `sms:${p.tel}?&body=${encodeURIComponent(sjRpSms(p))}`;
  });
}
function sjRpTab(t) {
  SJ_RP.tab = t;
  $("sj-rp").querySelector(".rpph").classList.toggle("pg", t === "page");
  $("sj-rp").querySelectorAll("[data-rptab]").forEach(b => b.setAttribute("aria-selected", b.dataset.rptab === t));
}
/* 미리보기에서 실제로 쓸 때 — 한 번만 요청을 남긴다(글을 바꾸면 다시). 시연은 남기지 않는다(서버도 막는다) */
function sjRpCommit() {
  if (SJ_RP.j.demo) return toast("시연에서는 요청 기록을 남기지 않는다 — 문자 앱 · 복사만");
  if (SJ_RP.done) return;
  SJ_RP.done = true;
  sjRpAsk(true).then(async () => { toast("요청을 남겼다 — 현장 회신 기록"); await SJ_RP.after?.(); }, e => { SJ_RP.done = false; toast(`요청을 남기지 못했다 — ${e.message}`); });
}
function sjRpClick(ev) {
  const t = ev.target;
  if (t.closest("[data-rpx]")) return sjRp(null);
  const rt = t.closest("[data-rptab], [data-rpopen]");
  if (rt) { ev.preventDefault(); return sjRpTab(rt.dataset.rptab || "page"); }   // 말풍선 속 링크 — 둘째 화면으로
  const rg = t.closest("[data-rpgo], [data-rpcp]");
  if (!rg) return;
  if (rg.dataset.rpgo === "m" && !sjRpTel()) {               // 번호가 아직 없거나 휴대폰 번호가 아니다
    ev.preventDefault();
    toast("받는 사람 휴대폰 번호를 010… 으로 넣어 주세요");
    return $("sj-rptel")?.focus();
  }
  if (rg.dataset.rpcp != null) {
    const p = rg.dataset.rpcp === "m" ? null : SJ_RP.j.people[+rg.dataset.rpcp];
    navigator.clipboard.writeText(p || rg.dataset.rpcp === "m" ? sjRpSms(p) : SJ_RP.j.links[0].url).then(() => { rg.textContent = "복사했다"; }, () => { rg.textContent = "복사하지 못했다"; });
  }
  sjRpCommit();                                             // 문자 앱 열기는 그대로 sms: 로 간다
}
function sjRpChange(ev) { if (ev.target.name === "sj-rpp") { SJ_RP.pi = ev.target.value === "m" ? "m" : +ev.target.value; sjRpText(); } }
function sjRpInput(ev) {
  if (ev.target.id === "sj-rpn") return sjRpNoteIn(ev.target.value);
  if (ev.target.id === "sj-rptel") {                         // 번호를 치면 그 줄을 받는 사람으로
    SJ_RP.mtel = ev.target.value;
    const r = $("sj-rp").querySelector('input[name="sj-rpp"][value="m"]');
    if (r && !r.checked) r.checked = true;
    SJ_RP.pi = "m";
    sjRpText();
  }
}
async function sjDecide(body) {
  try {
    const r = await fetch("/api/ai/decisions", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    const j = await r.json();
    if (!r.ok) throw new Error(j.detail || r.status);
    SJ.log = SJ.sg === "all" ? (await getJson("/api/ai/decisions")).rows : j.rows;
    sjRender();
    toast(`기록함 — ${body.act}${body.emd ? ` · ${body.emd}` : ""}`);
  } catch (e) { toast(`기록하지 못했다 — ${e.message}`); }
}
async function sjAsk(body, label) {
  const i = SJ.msgs.push(`<div class="msg me">${escH(label)}</div><div class="msg ai"><span class="mute">답을 찾는 중…${body.text ? " (AI — 로컬이면 1분쯤)" : ""}</span></div>`) - 1;
  SJ.ai = true; sjAiDraw(); $("sj-aib")?.classList.add("on");
  let a;
  try {
    const res = await fetch("/api/ai/ask", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ sigun: SJ.sg === "all" ? null : SJ.sg, ...body }) });
    a = await res.json();
    if (!res.ok) throw new Error(a.detail || res.status);
  } catch (e) { a = { sections: [{ h: "답", items: ["못 받았다 — " + e.message] }] }; }
  SJ.msgs[i] = `<div class="msg me">${escH(label)}</div><div class="msg ai">${a.text ? `<div class="mdt">${aiMd(a.text)}</div>` : aiSections(a.sections || [])}<div class="mute">${escH(a.source || "")}</div></div>`;
  if (SJ.ai) sjAiDraw();
}
function sjPick(sg, remote) {
  SJ.sg = sg; SJ.more = false; SJ.sel = null;
  if (!remote) { if (sg === "all") selectSig(null); else setSel([sg]); }   // 다른 창(지도)에도 간다 — setSel → sjSync
  sjLoad();
}
/* 두 창 맞추기 — 시군을 바꾸면 다른 창도 */
function sjSync(sel) { if (!SJ_REMOTE) SJ_BC?.postMessage({ sel }); }
if (SJ_BC) SJ_BC.onmessage = ev => {
  if (ev.data?.dzt != null) { if (!SJ_SOLO && typeof dzTime === "function") dzTime(ev.data.dzt, ev.data.lab); return; }
  const sel = ev.data?.sel;
  if (!Array.isArray(sel)) return;
  SJ_REMOTE = true;
  if (SJ_SOLO) { if ((sel[0] || "all") !== SJ.sg) sjPick(sel[0] || "all", true); }
  else if (sel.join() !== SELS.join()) setSel(sel);
  SJ_REMOTE = false;
};
$("sj").addEventListener("click", async ev => {
  const t = ev.target;
  if (t.closest("#sj-bd")) return sjEsc();               // 바깥 누름 — 상세 팝업을 닫는다
  if (t.closest("[data-rpl]")) return sjRp(SJ.sel);
  if (t.closest("[data-dpop]")) {
    SJ.dpop = !SJ.dpop;
    try { localStorage.setItem("gn-sj-dpop", SJ.dpop ? "1" : "0"); } catch {}
    $("sj-d").innerHTML = sjDetail(); sjDpop(); sjMapDraw();
    return $("sj-d").querySelector("[data-dpop]").focus();   // 키보드로 바꾼 뒤에도 같은 단추에
  }
  if (t.closest("#sj-x")) return sjToggle(false);
  const pn = t.closest("[data-pane]");
  if (pn) return sjPane(pn.dataset.pane);
  const bs = t.closest("[data-bs]");
  if (bs) { SJ.basis = bs.dataset.bs; try { localStorage.setItem("gn-sj-basis", SJ.basis); } catch {} return sjLoad(true); }   // 시간별 줄은 그 기준만 받는다
  const cr = t.closest("[data-sg]");
  if (cr) return sjPick(cr.dataset.sg);
  const rr = t.closest("[data-r]");
  if (rr) { SJ.sel = rr.dataset.r; return sjRender(); }
  const tb = t.closest("[data-tab]");
  if (tb) return sjTab(tb.dataset.tab);
  const ac = t.closest("[data-act]");
  if (ac) {
    const r = SJ.d.rows.find(x => x.id === SJ.sel), s = ac.dataset.s, c = s ? sjB(r).st[s] : null;
    const old = SJ.log.find(x => x.sigun === r.sigun && x.emd === r.emd && x.fam === r.fam && x.act === ac.dataset.act && (x.note || "").includes(sjName(r)));
    if (old) { await fetch(`/api/ai/decisions/${old.id}`, { method: "DELETE" }); SJ.log = SJ.log.filter(x => x.id !== old.id); toast(`지움 — ${old.act}`); return sjRender(); }
    return sjDecide({ sigun: r.sigun, emd: r.emd, fam: r.fam, stage: s || null, act: ac.dataset.act, pct: c?.pct ?? sjB(r).top, eta: c?.eta || null, note: `지구 ${sjName(r)}` });
  }
  const ct = t.closest("[data-ct]");
  if (ct) { const r = SJ.d.rows.find(x => x.id === SJ.sel), [who, how] = ct.dataset.ct.split("|"); sjDecide({ sigun: r.sigun, emd: r.emd, fam: r.fam, act: "메모", note: `연락(${how}) — 지구 ${sjName(r)} 담당${who}` }); return; }
  if (t.closest("#sj-more")) { SJ.more = true; return sjRender(); }
  if (t.closest("#sj-all")) return sjMin(0);
  if (t.closest("#sj-re")) { SJ.fresh = true; return sjLoad(true, "re"); }
  if (t.closest("#sj-cog") || t.closest("#sj-wok")) { SJ.wopen = t.closest("#sj-cog") ? !SJ.wopen : false; $("sj-wpop").hidden = !SJ.wopen; return; }
  if (t.closest("#sj-k0")) { Object.assign(SJ, { k: 1, addH: 0, add24: 0 }); return sjLoad(true); }
  const del = t.closest("[data-del]");
  if (del) { await fetch(`/api/ai/decisions/${del.dataset.del}`, { method: "DELETE" }); SJ.log = SJ.log.filter(x => String(x.id) !== del.dataset.del); return sjRender(); }
  const q = t.closest("[data-q]");
  if (q) sjAsk({ q: q.dataset.q }, q.textContent);
});
$("sj").addEventListener("submit", ev => {
  ev.preventDefault();
  const inp = ev.target.querySelector("input"), v = inp.value.trim();
  if (!v) return;
  inp.value = "";
  if (ev.target.classList.contains("sj-pin")) { try { localStorage.setItem("gn-ct-pin", v); } catch {} sjLoad(); return; }
  if (ev.target.id === "sj-note") sjDecide({ sigun: SJ.sg === "all" ? "경남" : SJ.sg, act: "메모", note: v });
  else sjAsk({ text: v }, v);
});
let SJ_KT = 0;
$("sj").addEventListener("change", ev => {
  if (ev.target.id === "sj-ev") { SJ.ev = ev.target.value; return sjTab("판단 기록"); }
  const id = ev.target.id;
  if (id === "sj-sg") return sjPick(ev.target.value);
  if (id === "sj-min") return sjMin(+ev.target.value);
  if (id === "sj-cut" || id === "sj-cutp") {
    SJ.cut = { on: $("sj-cut").checked, pct: Math.max(10, Math.min(100, +$("sj-cutp").value || 70)) };
    try { localStorage.setItem("gn-sj-cut", JSON.stringify(SJ.cut)); } catch {}
    return sjRender();
  }
  if (id === "sj-addh" || id === "sj-add24") {
    SJ.addH = Math.max(0, +$("sj-addh").value || 0); SJ.add24 = Math.max(0, +$("sj-add24").value || 0);
    sjLoad(true);
  }
});
$("sj").addEventListener("input", ev => {
  if (ev.target.id !== "sj-k") return;
  SJ.k = +ev.target.value / 100;
  ev.target.nextElementSibling.textContent = `×${SJ.k.toFixed(1)}`;
  clearTimeout(SJ_KT);
  SJ_KT = setTimeout(() => sjLoad(true), 450);
});
$("b-sj").onclick = () => sjToggle(true);
document.addEventListener("keydown", ev => {
  if ($("sj").hidden || ev.ctrlKey || ev.metaKey || ev.altKey || ev.target.closest?.("input, textarea, select")) return;
  if (ev.key === "[") { ev.preventDefault(); sjPane("l"); }
  if (ev.key === "]") { ev.preventDefault(); sjPane("r"); }
});
if (SJ_SOLO) { document.title = "상황판단 — 경남"; $("sj").hidden = false;   // 바로 덮는다 — 1.2초 동안 지도가 먼저 비치지 않게
  setTimeout(() => sjToggle(true), 1200); }
