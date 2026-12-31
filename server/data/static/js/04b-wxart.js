"use strict";
/* ── 특보 · 지금 날씨 그림 ─────────────────────────────────────────────
   지도의 시군 이름 옆 · 특보 줄 · 바다 위젯 · 범례 · 휴대폰(m.html)이 같은 그림을 쓴다. 색 · 움직임은 css/wx.css.
   **테두리가 있으면 특보**(주의보 노랑 동그라미 · 경보 빨강 육각 · 중대경보 보라 육각 · 아직 발효 전이면 회색 점선), **없으면 지금 날씨**다.
   바탕은 투명하다 — 노란 바탕에 검은 그림은 눈에 거슬린다고 뺐다(사용자 12-26). 대신 두 겹으로 그린다: 어두운 윤곽(cas) 위에 색 그림.
   그래서 비 색이 어떤 색이든(기상청 색 · 밝은 테마) 모양이 남는다. 그림은 48칸, 테두리까지 60칸이다. */
const WX = (() => {
  const ln = (d, c, w, cls = "") => `<path class="ln ${cls}" style="--w:${w}" stroke="${c}" d="${d}"/>`;
  /* 초승달 꼴 그늘 — 둥근 것의 오른쪽 아래를 어둡게 */
  const shade = (cx, cy, r) => {
    const p = a => `${(cx + r * Math.cos(a * Math.PI / 180)).toFixed(2)} ${(cy + r * Math.sin(a * Math.PI / 180)).toFixed(2)}`, R = (r * 1.55).toFixed(2);
    return `M${p(-15)}A${r} ${r} 0 0 1 ${p(165)}A${R} ${R} 0 0 0 ${p(-15)}z`;
  };
  const drop = (x, y) => `<path transform="translate(${x} ${y})" d="M0-6.5C2.7-2.3 4.2-.2 4.2 2.3a4.2 4.2 0 0 1-8.4 0C-4.2-.2-2.7-2.3 0-6.5z" fill="#3ea6ff"/>`;
  const cloud = (a, b) => `<circle cx="17" cy="18" r="8.3" fill="${a}"/><circle cx="26.5" cy="14.5" r="10" fill="${a}"/><circle cx="35" cy="19.5" r="7.3" fill="${a}"/>`
    + `<rect x="8" y="17" width="34.5" height="10" rx="5" fill="${a}"/>`
    + `<path class="nc" d="M8.2 20.8C10.5 23 13 23.5 16 23.5h19c3.3 0 5.7-1 7.3-3.2A6.8 6.8 0 0 1 36 27H13.5a5.5 5.5 0 0 1-5.3-6.2z" fill="${b}"/>`;
  /* 구름 밑으로 내리는 것 — n1 · n2 · n3 이 어긋나게 떨어진다 */
  const flake = (x, y, c) => `<g transform="translate(${x} ${y}) scale(1.35)"><g class="${c}">${ln("M0-4.2V4.2M-3.7-2.1L3.7 2.1M3.7-2.1L-3.7 2.1", "#fff", 2.4)}</g></g>`;
  const fall = (x, y, c) => `<g transform="translate(${x} ${y})"><g class="${c}"><path d="M0-7C3-2.5 4.5-.3 4.5 2.5a4.5 4.5 0 0 1-9 0C-4.5-.3-3-2.5 0-7z" fill="#45aaff"/></g></g>`;
  const ART = {
    대설: `<g class="wx-wob">${ln("M14.5 31 6.5 26M33.5 31l8-5", "#b9824c", 2.8)}<circle cx="24" cy="34" r="10.8" fill="#fff"/><path class="nc" d="${shade(24, 34, 10.8)}" fill="#a9d2f2"/>`
      + `<circle cx="24" cy="18.5" r="8.6" fill="#fff"/><path class="nc" d="${shade(24, 18.5, 8.6)}" fill="#bfe0f7"/><rect x="18" y="2.5" width="12" height="9" rx="1.8" fill="#34496b"/>`
      + `<rect class="nc" x="18" y="7.3" width="12" height="3" fill="#ff5148"/>${ln("M14.5 11.8h19", "#34496b", 3.2)}<circle class="nc" cx="20.7" cy="17" r="1.5" fill="#152033"/>`
      + `<circle class="nc" cx="27.3" cy="17" r="1.5" fill="#152033"/><path d="M23.5 19.3l8 1.7-8 1.7z" fill="#ff8a1f"/>${ln("M17.5 26c4 2.3 9 2.3 13 0M29 27l2.3 7", "#ff5148", 4)}</g>`,
    한파: `<g class="wx-shiver"><path d="M11 10.5a6.2 6.2 0 0 1 12.4 0V26.4a10.2 10.2 0 1 1-12.4 0z" fill="#f3faff"/><circle class="nc" cx="17.2" cy="34.5" r="6.9" fill="#1f86ff"/>`
      + `<rect class="nc wx-merc" x="14.7" y="19" width="5" height="14" rx="2.5" fill="#1f86ff"/><circle class="nc" cx="14.8" cy="32.3" r="1.8" fill="#9fd0ff"/></g>`
      + `<g class="wx-spin6">${ln("M34 7.5v18M26.2 12l15.6 9M41.8 12l-15.6 9", "#86e6ff", 3.9)}</g>`,
    폭염: `<g class="wx-spin">${ln("M24 3.5v5M24 39.5v5M3.5 24h5M39.5 24h5M9.5 9.5l3.5 3.5M35 35l3.5 3.5M38.5 9.5L35 13M13 35l-3.5 3.5", "#ff7a1a", 5.4)}</g>`
      + `<circle class="wx-beat" cx="24" cy="24" r="11.5" fill="#ffa51f"/><path class="nc wx-beat" d="${shade(24, 24, 11.5)}" fill="#ff7a1a"/><circle class="nc wx-beat" cx="20.5" cy="20" r="3.3" fill="#ffe08a"/>`,
    호우: `<g>${cloud("#eef5fc", "#9db8d4")}</g><g class="wx-drop">${drop(14.5, 36.5)}${drop(25, 39.5)}${drop(35.5, 36.5)}</g>`,
    강풍: `<g class="wx-gust">${ln("M6 17h20.5a6 6 0 1 0-6-6M3 26.5h33a6.7 6.7 0 1 1-6.7 6.7M9 36h12", "#e4f7ff", 4.6)}</g>`
      + `<g class="wx-leaf"><path d="M32 20.5C31 12 36 6 45.5 5.5 46 15 41 20.8 32 20.5z" fill="#5fd86a"/>${ln("M34.5 18 41 10.5", "#1f7a35", 1.8, "nc")}</g>`,
    태풍: `<g class="wx-spinl"><path d="M24 8.5c9 0 15.5 6.7 15.5 15.5 0 10.5-8 18.5-20.5 20.5 4.5-2.7 7-5 8-7.3-1 .2-2 .3-3 .3C15 37.5 8.5 32.8 8.5 24 8.5 13.5 16.5 5.5 29 3.5c-4.5 2.7-7 5-8 7.3 1-.2 2-.3 3-.3z" fill="#9a78ff"/>`
      + `<circle class="nc" cx="24" cy="24" r="10" fill="#d9ccff"/><circle class="nc" cx="24" cy="24" r="4.8" fill="#1b1442"/></g>`,
    폭풍해일: `<g class="wx-wave"><path d="M4 43C5 23 14 7.5 29.5 7.5c8 0 13.5 4.5 15 11-4-3.3-9.5-3.5-12.3-.4-3.2 3.5-1.5 8.7 2.8 10 3 .9 6.2.4 9-1V43z" fill="#1c9cf0"/>`
      + `${ln("M10.5 25C14 15.5 21 10 29.5 10c5.5 0 9.7 2.3 12.2 6", "#f2fbff", 4.6, "nc")}<circle class="nc" cx="42.5" cy="18.5" r="2.8" fill="#f2fbff"/><circle class="nc" cx="38" cy="16.5" r="2.6" fill="#f2fbff"/>`
      + `<path class="nc" d="M4 36.5c3.5 0 3.5 2.7 7 2.7s3.5-2.7 6.7-2.7 3.5 2.7 6.7 2.7 3.5-2.7 6.7-2.7 3.5 2.7 6.7 2.7 3.5-2 6.2-2.5V43H4z" fill="#0d5fae"/></g>`,
    풍랑: `<g class="wx-rock"><path d="M9 28h31l-5.5 9h-20z" fill="#ff5d4e"/><path d="M23.5 4.5V25H10z" fill="#fff"/><path d="M27 9v16h11.5z" fill="#cfe4f7"/></g>`
      + `<path class="wx-wave" d="M2.5 36c3.6 0 3.6 3.2 7.2 3.2s3.6-3.2 7.2-3.2 3.6 3.2 7.2 3.2 3.6-3.2 7.2-3.2 3.6 3.2 7.2 3.2 3.6-3.2 7-3.2V45h-43z" fill="#2a9bf0"/>`,
    건조: `<g class="wx-flick"><path d="M25.5 3c1.3 8.7 13 12.8 13 26a14.5 14.5 0 0 1-29 0c0-6.8 3.6-10.3 5.2-16 3.6 2 5.5 5.7 5.9 8.8C24.5 17.5 26.6 10.5 25.5 3z" fill="#ff6420"/>`
      + `<path class="nc" d="M25 22.5c1 4.3 6.8 6 6.8 12.3a7.8 7.8 0 0 1-15.6 0c0-3.8 2.2-5.8 3.2-8.5 1.7 1.1 2.3 2.7 2.5 4.3 1.9-2.1 3.3-4.8 3.1-8.1z" fill="#ffd84a"/></g>`,
    황사: `<g>${cloud("#e9c07c", "#b98a48")}</g><g class="wx-gust">${ln("M7 33.5h15M29.5 33.5h.1M36.5 33.5h5M11.5 41h.1M18.5 41h17", "#f0cd8f", 4.4)}</g>`,
    안개: `<g>${cloud("#dfe7ef", "#a6b4c4")}</g><g class="wx-gust">${ln("M7 33.5h26M39 33.5h2M12 41h3M21 41h20", "#c8d4e1", 4.4)}</g>`,
    열대야: `<g class="wx-beat"><path d="M28 4.5A16.5 16.5 0 1 0 43.5 27.5 13.5 13.5 0 0 1 28 4.5z" fill="#ffd36b"/></g><g class="wx-gust">${ln("M31 40c2-2 4-2 6 0s4 2 6 0M31 33c2-2 4-2 6 0s4 2 6 0", "#ff7a1a", 3.6)}</g>`,
    기타: `<g class="wx-beat"><path d="M24 5.5 44 41H4z" fill="#ffb020" stroke="#ffb020" stroke-width="3" stroke-linejoin="round"/>${ln("M24 18v11M24 35.5h.1", "#1b1400", 4.6, "nc")}</g>`,
    지금눈: flake(12, 36, "n1") + flake(25, 40, "n2") + flake(38, 36, "n3") + `<g>${cloud("#f4f9ff", "#a9c6e4")}</g>`,
    지금눈비: flake(12, 36, "n1") + fall(25, 40, "n2") + flake(38, 36, "n3") + `<g>${cloud("#dfe9f4", "#8fabc9")}</g>`,
  };
  /* 특보 이름 → 그림 이름('강풍주의보' → 강풍, '해일경보' → 폭풍해일). 모르는 특보는 느낌표 */
  const kind = n => (ART[n] ? n : Object.keys(ART).find(k => String(n).startsWith(k)) || (/해일/.test(n) ? "폭풍해일" : "기타"));
  const HEX = "M30 4L53.38 17.5V44.5L30 58L6.62 44.5V17.5Z";
  function frame(lv) {
    const w = lv === "watch" || lv === "pre" ? 3.4 : 4.6, hex = lv === "warn" || lv === "severe";
    const s = (c, sw) => hex ? `<path class="${c}" d="${HEX}" stroke-width="${sw}"/>` : `<circle class="${c}" cx="30" cy="31" r="25" stroke-width="${sw}"/>`;
    return s("rc", w + 4.5) + s(`rg ${lv}`, w);
  }
  let N = 0;                                                  // 물결이 테두리 밖으로 안 나가게 자르는 틀의 번호
  /* n 특보 이름 또는 그림 이름 · lv 등급(watch · warn · severe · pre, 비우면 테두리 없음) · at 붙일 속성(자리 · 크기) */
  function badge(n, lv = "", at = "") {
    const k = kind(n), sc = lv ? .88 : 1.12, cut = lv && (k === "폭풍해일" || k === "풍랑") ? `wxc${++N}` : "";
    return `<svg class="wx" viewBox="0 0 60 60" aria-hidden="true"${at}>${cut ? `<clipPath id="${cut}"><circle cx="30" cy="31" r="23.5"/></clipPath>` : ""}`
      + `<g${cut ? ` clip-path="url(#${cut})"` : ""}><g transform="translate(${(30 - 24 * sc).toFixed(2)} ${(31 - 25.5 * sc).toFixed(2)}) scale(${sc})">`
      + `<g class="cas">${ART[k]}</g><g>${ART[k]}</g></g></g>${lv ? frame(lv) : ""}</svg>`;
  }
  const ring = lv => `<svg class="wx" viewBox="0 0 60 60" aria-hidden="true">${frame(lv)}</svg>`;    // 범례 — 테두리만
  /* 그림을 움직일지 — 특보가 많으면 정신사납다(사용자 27-01-01). 끄면 특보 그림 · 눈 구름 · 테두리를 타는 '전역'이 모두 그 자리에 선다. 새 특보가 한 번 튀어나오는 것은 남긴다.
     이 브라우저에만 기억. 켜고 끄기는 특보 줄 제목 옆 · 그림 오른쪽 클릭 · 설정 › 특보 알림(05 setWxMove) */
  let move = true;
  try { move = localStorage.getItem("gn-wx-move") !== "off"; } catch {}
  const still = () => document.documentElement.classList.toggle("wxstill", !move);
  still();
  function moving(on) {
    if (on == null) return move;
    move = !!on;
    try { move ? localStorage.removeItem("gn-wx-move") : localStorage.setItem("gn-wx-move", "off"); } catch {}
    still();
    return move;
  }
  /* 5초마다 한 번 움직인다 — ids 안의 그림만. 화면이 가려져 있거나 '움직임 줄이기'를 켠 PC 는 쉰다. 왼쪽 시군부터 물결처럼(--d) */
  function pulse(...ids) {
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    setInterval(() => {
      if (document.hidden || !move) return;
      const on = ids.map(id => document.getElementById(id)).filter(e => e?.querySelector(".wx"));
      for (const e of on) e.classList.add("wxgo");
      if (on.length) setTimeout(() => on.forEach(e => e.classList.remove("wxgo")), 2300);
    }, 5000);
  }
  return { badge, ring, kind, pulse, moving };
})();
