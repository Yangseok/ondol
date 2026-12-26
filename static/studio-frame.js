/* 스튜디오의 틀 (D-335) — 메뉴 띠·회차 목록·도구를 접고 펴기, 휴대폰의 서랍. 모든 스튜디오 화면이 쓴다.
   접은 모양은 이 기기에 남는다. 집필 화면(data-fold="write")과 다른 화면("other")은 따로 기억한다.
   첫 그림의 모양은 templates/studio/rail.html 의 짧은 스크립트가 같은 저장 자리를 읽어 정한다. */
(function () {
  'use strict';
  const app = document.querySelector('.sw');
  if (!app) return;
  const $ = (q) => app.querySelector(q);
  const phone = matchMedia('(max-width:820px)'), narrow = matchMedia('(min-width:821px) and (max-width:1240px)');
  const KEY = 'ondol.studio.fold.' + app.dataset.fold;
  const btn = Object.fromEntries([...app.querySelectorAll('.sw-fold')].map((b) => [b.dataset.fold, b]));
  const rail = $('.sw-rail'), list = $('.sw-left'), side = $('.sw-side'), dock = $('.sw-dock');
  const burger = $('.sw-burger');

  // ── 접기 ────────────────────────────────────────────────────────
  let st = { menu: false, list: false, tools: false, prev: null };
  try { st = { ...st, ...JSON.parse(localStorage.getItem(KEY)) }; } catch (e) { /* 저장소가 막힌 브라우저 */ }
  const all = () => Boolean(btn.all) && st.menu && st.list && st.tools;
  /** 좁은 화면에서는 열린 도구 칸이 회차 목록의 자리를 쓴다. 사용자가 접은 것이 아니므로 저장하지 않는다. */
  const auto = () => Boolean(btn.tools) && narrow.matches && !st.tools && Boolean(side.dataset.open);

  const frame = window.studioFrame = {
    /** 가운데 폭이 바뀌는 일을 감싼다 — 집필 화면이 읽던 줄을 지키는 것으로 바꿔 끼운다. */
    around: (fn) => fn(),
    /** 열린 도구 칸을 닫는다 — 집필 화면이 채운다. */
    closePanel: () => {},
    /** 도구 칸이 열리거나 닫혔다. */
    sync: draw,
    /** 접혀 있으면 도구를 편다 — 단축키나 링크로 도구를 부를 때. */
    openTools() { if (st.tools) set({ tools: false }); },
  };

  function label(b, open) {
    if (!b) return;
    const name = open ? b.dataset.hide : b.dataset.show;
    b.setAttribute('aria-label', name);
    b.title = name;
    if (b !== btn.all) b.setAttribute('aria-expanded', open);
  }
  function draw() {
    const was = document.activeElement;
    for (const [k, on] of Object.entries({ menu: st.menu, list: st.list, tools: st.tools, auto: auto() })) app.classList.toggle('f-' + k, on);
    label(btn.menu, !st.menu);
    label(btn.list, !st.list && !auto());
    label(btn.tools, !st.tools);
    label(btn.all, !all());
    if (btn.all) {
      const tx = btn.all.querySelector('.fl');
      tx.dataset.name ||= tx.textContent;
      tx.textContent = all() ? tx.dataset.back : tx.dataset.name;
    }
    // 접힌 곳에 초점이 있었으면 그곳을 다시 펴는 단추로 옮긴다.
    if (!phone.matches) {
      for (const [box, b] of [[rail, btn.menu], [list, btn.list], [side, btn.tools], [dock, btn.tools]]) {
        if (box && b && box.contains(was) && !box.checkVisibility()) b.focus();
      }
    }
  }
  function set(change) {
    st = { ...st, ...change };
    frame.around(draw);
    try { localStorage.setItem(KEY, JSON.stringify(st)); } catch (e) { /* 저장소가 막힌 브라우저 */ }
  }
  function toggleAll() {
    if (all()) set({ menu: false, list: false, tools: false, ...st.prev, prev: null });
    else set({ menu: true, list: true, tools: true, prev: { menu: st.menu, list: st.list, tools: st.tools } });
  }
  const act = {
    menu: () => set({ menu: !st.menu }),
    list: () => {
      if (!auto()) { set({ list: !st.list }); return; }
      set({ list: false });
      frame.closePanel();
    },
    tools: () => set({ tools: !st.tools }),
    all: toggleAll,
  };
  for (const [k, b] of Object.entries(btn)) {
    b.onmousedown = (e) => e.preventDefault(); // 원고의 초점과 고른 글이 풀리지 않게
    b.onclick = act[k];
  }
  document.addEventListener('keydown', (e) => {
    if (!btn.all || e.isComposing || phone.matches) return;
    if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.code === 'Backslash') { e.preventDefault(); toggleAll(); }
  });
  narrow.addEventListener('change', () => frame.around(draw));

  // ── 휴대폰의 서랍 ───────────────────────────────────────────────
  const opened = () => app.classList.contains('nav-open');
  function drawer(open) {
    app.classList.toggle('nav-open', open);
    burger.setAttribute('aria-expanded', open);
    [$('.sw-top'), $('.sw-main'), side, dock].forEach((e) => { if (e) e.inert = open; });
    const at = list || rail;
    (open ? at.querySelector('[aria-current]') || at.querySelector('a') : burger).focus();
  }
  burger.onclick = () => drawer(true);
  $('.sw-scrim').onclick = () => drawer(false);
  // 서랍이 열려 있으면 Esc 는 서랍만 닫는다 — 화면마다의 Esc(비교·패널 닫기)보다 먼저 받는다.
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && opened()) { e.preventDefault(); e.stopImmediatePropagation(); drawer(false); }
  }, true);
  phone.addEventListener('change', () => { if (opened()) drawer(false); });
  addEventListener('pageshow', (e) => { if (e.persisted && opened()) drawer(false); });

  draw();
  $('#sw-eps [aria-current]')?.scrollIntoView({ block: 'center' });
})();
