"use strict";
/* ── 지난 기간 조회 — 시작 · 끝(날짜 + 시)을 골라 그 기간 지점별 강수 합계 ──────────────────────
   /api/rain?src=bangjae&hours=H&end=YYYYMMDDHH — 기상청 56개소는 서버(gisang.day, 30일 남짓 보관),
   스방 265개소는 이 PC(행망)가 모은 것. 이 PC 에 없는 지난 날은 스방에서 그때 하루씩 받아 온다(filling — 몇 초마다 다시 묻는다).
   스방이 안 닿는 곳(집 · 서버 화면)은 기상청 56개소만. 한 번에 8일(192시간)까지 */
const PAST_DAYS = 30, PAST_MAX_H = 192;
const PAST = { from: null, to: null, rows: null, info: "", tries: 0, timer: null, sig: "" };

const pastYmdh = t => `${ymd(t)}${String(t.getHours()).padStart(2, "0")}`;
function pastPick(id, sel) {
  const t = NOWD();
  const days = [...Array(PAST_DAYS + 1).keys()].map(i => {
    const d = new Date(t.getFullYear(), t.getMonth(), t.getDate() - i);
    return [ymd(d), `${["오늘", "어제", "그제"][i] || `${i}일 전`} ${d.getMonth() + 1}.${d.getDate()}.(${WD[d.getDay()]})`];
  });
  return `<select id="${id}-d">${days.map(([k, l]) => `<option value="${k}"${k === ymd(sel) ? " selected" : ""}>${l}</option>`).join("")}</select>`
    + `<select id="${id}-h">${[...Array(24).keys()].map(h => `<option value="${h}"${h === sel.getHours() ? " selected" : ""}>${h}시</option>`).join("")}</select>`;
}
const pastRead = id => { const d = $(`${id}-d`).value; return new Date(+d.slice(0, 4), +d.slice(4, 6) - 1, +d.slice(6, 8), +$(`${id}-h`).value); };
const pastFmt = t => `${t.getMonth() + 1}.${t.getDate()}.(${WD[t.getDay()]}) ${t.getHours()}시`;

function openPast() {
  const t = NOWD();
  PAST.to ||= new Date(t.getFullYear(), t.getMonth(), t.getDate(), 0);
  PAST.from ||= new Date(PAST.to - 24 * 3600e3);
  let box = $("past");
  if (!box) { box = document.createElement("div"); box.id = "past"; document.body.appendChild(box); }
  box.innerHTML = `<div class="box" role="dialog" aria-label="지난 기간 조회">
    <div class="top"><b>지난 기간 강수 조회</b><span class="sp"></span><button id="past-x" title="닫기 (Esc)">✕</button></div>
    <div class="row">${pastPick("past-f", PAST.from)}<span>부터</span>${pastPick("past-t", PAST.to)}<span>까지</span>
      <button id="past-go" class="go" type="button">조회</button></div>
    <div class="note">기상청 56개소는 기상 서버(30일 남짓 보관), 경남 AWS(스방)는 이 PC 가 모은 것 — 없는 날은 스방에서 그때 받아 옵니다(하루 몇 초).
      한 번에 ${PAST_MAX_H / 24}일까지. 시각은 '그 시까지 한 시간' 칸 기준(예: 0시부터 = 0~1시 칸부터).</div>
    <div class="row"><span id="past-info" class="note"></span><span class="sp"></span><select id="past-sig"></select></div>
    <div class="tbl" id="past-tbl"></div></div>`;
  box.hidden = false;
  $("past-x").onclick = closePast;
  box.onclick = ev => { if (ev.target === box) closePast(); };
  $("past-go").onclick = () => {
    PAST.from = pastRead("past-f"); PAST.to = pastRead("past-t");
    PAST.tries = 0; pastLoad();
  };
  $("past-sig").onchange = () => { PAST.sig = $("past-sig").value; pastPaint(); };
  pastPaint();
}
function closePast() {
  clearTimeout(PAST.timer);
  const b = $("past"); if (b) b.hidden = true;
}
addEventListener("keydown", ev => {
  const b = $("past");
  if (ev.key === "Escape" && b && !b.hidden) { closePast(); ev.stopPropagation(); }
}, true);

async function pastLoad() {
  clearTimeout(PAST.timer);
  const t = NOWD(), now = new Date(t.getFullYear(), t.getMonth(), t.getDate(), t.getHours());
  let to = PAST.to > now ? now : PAST.to;
  const H = Math.round((to - PAST.from) / 3600e3);
  if (H < 1) { PAST.rows = null; PAST.info = "끝이 시작보다 늦어야 합니다"; return pastPaint(); }
  if (H > PAST_MAX_H) { PAST.rows = null; PAST.info = `한 번에 ${PAST_MAX_H / 24}일(${PAST_MAX_H}시간)까지입니다 — 지금 ${H}시간`; return pastPaint(); }
  // 정시 칸 = 그 시 끝. from 시부터 to 시까지 → 마지막 칸 = to 정시, 칸 H 개
  const q = `hours=${H}&end=${pastYmdh(to)}${+to === +now ? "&tail=0" : ""}`;
  PAST.info = "불러오는 중…"; pastPaint();
  try {
    let j = await getJson(`/api/rain?${q}&src=bangjae`), fell = false;
    if (!(j.rows || []).length) { j = await getJson(`/api/rain?${q}&src=kma`); fell = true; }
    PAST.rows = j.rows || [];
    const nb = PAST.rows.filter(r => r.org !== "kma").length, nk = PAST.rows.length - nb;
    PAST.info = `${pastFmt(PAST.from)} ~ ${pastFmt(to)} · ${H}시간 · ${fell || !nb ? `기상청 ${nk}곳` : `경남 AWS ${nb}곳 + 기상청 ${nk}곳`}`
      + (j.missing ? ` · 빈 시각 ${j.missing}` : "")
      + (j.filling ? ` · 스방에서 지난 날 받는 중…` : "");
    if (j.filling && PAST.tries++ < 30) PAST.timer = setTimeout(pastLoad, 6000);
  } catch (e) { PAST.rows = null; PAST.info = `불러오지 못했습니다 — ${e.message}`; }
  pastPaint();
}

function pastPaint() {
  if (!$("past-info")) return;
  $("past-info").textContent = PAST.info || "기간을 고르고 [조회]";
  const rows = PAST.rows || [];
  const sigs = ORDER_GN().filter(s => rows.some(r => r.sigun === s));
  $("past-sig").innerHTML = `<option value="">경남 전체</option>` + sigs.map(s => `<option${s === PAST.sig ? " selected" : ""}>${escH(s)}</option>`).join("");
  if (PAST.sig && !sigs.includes(PAST.sig)) PAST.sig = "";
  const list = rows.filter(r => !PAST.sig || r.sigun === PAST.sig)
    .slice().sort((a, b) => ((b.bad < b.d.length) - (a.bad < a.d.length)) || (b.sum - a.sum));
  if (!list.length) { $("past-tbl").innerHTML = ""; return; }
  $("past-tbl").innerHTML = `<table><thead><tr><th>#</th><th>시군</th><th>지점</th><th>관리</th><th class="n">합계(mm)</th><th class="n">최대 1시간</th><th class="n">빈 칸</th></tr></thead><tbody>`
    + list.map((r, i) => {
      const dead = r.bad >= r.d.length, mx = Math.max(...r.d.filter(v => typeof v === "number"), -1);
      return `<tr class="${dead ? "dead" : ""}"><td>${i + 1}</td><td>${escH(r.sigun)}</td><td>${escH(r.name)}</td><td>${r.org === "kma" ? "기상청" : "경남"}</td>`
        + `<td class="n"><b>${dead ? "—" : r.sum.toFixed(1)}</b></td><td class="n">${mx < 0 ? "—" : mx.toFixed(1)}</td><td class="n">${r.bad || ""}</td></tr>`;
    }).join("") + `</tbody></table>`;
}
