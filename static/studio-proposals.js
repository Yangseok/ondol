/* 설정 제안 카드 (D-325) — 제안 화면과 집필 화면 바이블 탭이 함께 쓴다.
   모델이 낸 글은 모두 글자로만 넣는다(textContent). 카드는 한 장씩만 넣거나 버린다 — 누르기 전에는 아무것도 바뀌지 않는다. */
(function () {
  'use strict';
  const root = document.getElementById('sp-root');
  if (!root) return;

  const $ = (q, r = document) => r.querySelector(q);
  const $$ = (q, r = document) => [...r.querySelectorAll(q)];
  const texts = Object.fromEntries($$('#sp-text i').map((i) => [i.dataset.k, i.textContent]));
  const t = (k, vars = {}) => Object.entries(vars).reduce((s, [n, v]) => s.replace('{' + n + '}', () => v), texts[k] || k);
  const fmt = (n) => Number(n).toLocaleString(document.documentElement.lang || 'ko');
  const token = $('meta[name=csrf-token]');
  const { base, node, ep } = root.dataset;
  const inPanel = root.dataset.mode === 'panel';
  const box = $('#sp-cards'), msg = $('#sp-msg'), live = $('#sp-live');
  const kindName = (k) => t('k.' + k);

  /** 태그 이름·속성·자식(글자는 텍스트 노드가 된다). */
  function h(tag, attrs, ...kids) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v === undefined || v === null || v === false) continue;
      if (k === 'onclick') el.onclick = v;
      else el.setAttribute(k, v === true ? '' : v);
    }
    el.append(...kids.flat(Infinity).filter((k) => k !== null && k !== undefined && k !== false));
    return el;
  }

  let cards = [], open = null, busy = false, loaded = false;
  const hasText = () => root.dataset.hasText === 'true';
  const lost = (c) => c.quote_state === 'missing';

  // ── 서버 ────────────────────────────────────────────────────────
  /** {status, body} — 연결이 끊겼으면 status 0. */
  async function send(path, fields, method = 'POST') {
    try {
      const r = await fetch(base + path, {
        method,
        headers: { Accept: 'application/json', 'X-Requested-With': 'fetch' },
        body: method === 'POST' ? new URLSearchParams({ csrf_token: token ? token.content : '', ...fields }) : undefined,
        credentials: 'same-origin',
      });
      let body = {};
      try { body = await r.json(); } catch (e) { body = { error: r.status === 403 ? 'auth' : 'net' }; }
      return { status: r.status, body };
    } catch (e) {
      return { status: 0, body: { error: 'net' } };
    }
  }

  // ── 알림 ────────────────────────────────────────────────────────
  const say = (s) => { live.textContent = ''; setTimeout(() => { live.textContent = s; }, 50); };
  let toastTimer = 0;
  function toast(s) {
    clearTimeout(toastTimer);
    $('.sw-toast')?.remove();
    const el = h('div', { class: 'sw-toast' }, h('span', null, s));
    (root.closest('.sw') || document.body).append(el);
    say(s);
    toastTimer = setTimeout(() => el.remove(), 4500);
  }
  function note(kind, ...kids) {
    msg.replaceChildren(...(kids.length ? [h('div', { class: 'sp-note' + (kind ? ' ' + kind : ''), role: kind === 'bad' ? 'alert' : null }, kids)] : []));
  }
  const errText = (code) => t('e.' + (texts['e.' + code] ? code : 'net'));

  // ── 원고의 근거 구절 (집필 화면) ────────────────────────────────
  const lit = typeof Highlight === 'function' && CSS.highlights;
  const squash = (c) => (/\s/.test(c) ? '' : '“”„‟「」『』＂'.includes(c) ? '"' : '‘’‚‛＇'.includes(c) ? "'" : c);
  /** 공백과 따옴표 모양을 따지지 않고 찾는다 — 서버의 판정과 같다. [시작, 끝) 또는 null. */
  function locate(text, quote) {
    const at = [];
    let flat = '';
    for (let i = 0; i < text.length; i++) { const c = squash(text[i]); if (c) { flat += c; at.push(i); } }
    const want = [...quote].map(squash).join('');
    const i = want ? flat.indexOf(want) : -1;
    return i < 0 ? null : [at[i], at[i + want.length - 1] + 1];
  }
  function mark(scroll) {
    if (!inPanel || !lit) return;
    const glass = $('#sw-mirror')?.firstChild, main = $('#sw-main');
    const c = showing() ? cards.find((x) => x.id === open) : null;
    const hit = glass && glass.nodeType === 3 && c && c.quote_state === 'found' ? locate(glass.data, c.quote) : null;
    if (!hit) { lit.delete('sw-quote'); return; }
    const r = document.createRange();
    r.setStart(glass, hit[0]);
    r.setEnd(glass, hit[1]);
    lit.set('sw-quote', new Highlight(r));
    if (scroll && main && !$('#sw-edit')?.hidden) {
      const top = r.getBoundingClientRect().top - main.getBoundingClientRect().top;
      main.scrollTop += top - Math.min(260, main.clientHeight / 3);
    }
  }

  // ── 그리기 ──────────────────────────────────────────────────────
  function evidence(c) {
    const quote = c.quote ? h('blockquote', { class: 'ev' + (c.quote_state === 'found' ? '' : ' no') }, c.quote) : null;
    const why = { none: 'ev_none', gone: 'ev_gone', missing: c.quote ? 'ev_missing' : 'ev_noquote' }[c.quote_state];
    const line = h('p', { class: 'evm' + (quote ? '' : ' solo') }, why ? t(why, { ep }) : t('ev', { ep }));
    if (!why && !inPanel) line.append(h('a', { class: 'sw-link', href: `${base}/node/${node}#proposal-${c.id}` }, t('see')));
    return [quote, line];
  }
  function card(c) {
    const stale = c.stale ? h('span', { class: 'sw-st', 'data-s': 'stale' }, t('stale')) : null;
    if (c.id !== open) {
      return h('li', { class: 'sp-pc' }, h('button', { type: 'button', class: 'row', 'aria-expanded': 'false', onclick: () => { open = c.id; draw(true); } },
        h('span', { class: 'kind' }, kindName(c.kind)), h('span', { class: 'ttl' }, c.title), stale));
    }
    const kind = kindName(c.kind);
    return h('li', { class: 'sp-pc on', 'aria-label': t('card_label', { kind }) },
      h('div', { class: 'hd' }, h('span', null, kind), stale, lost(c) ? h('span', { class: 'sw-st', 'data-s': 'needs_review' }, t('unverified')) : null),
      h('h2', { class: 'pt' }, c.title),
      c.fields.length ? h('dl', null, c.fields.map(([k, v]) => [h('dt', null, t('f.' + k)), h('dd', null, v)])) : null,
      evidence(c),
      h('div', { class: 'ac' },
        h('button', { type: 'button', class: 'btn' + (lost(c) ? '' : ' btn-primary'), 'data-add': c.id, disabled: busy, 'aria-label': t('add_label', { title: c.title, kind }), onclick: () => decide(c, 'accept') }, t('add', { kind })),
        h('button', { type: 'button', class: 'btn', 'data-drop': c.id, disabled: busy, 'aria-label': t('drop_label', { title: c.title }), onclick: () => decide(c, 'dismiss') }, t('drop')),
        c.err ? h('p', { class: 'err', role: 'alert' }, c.err) : null));
  }
  function runButton(key, primary) {
    return h('button', { type: 'button', class: 'btn' + (primary ? ' btn-primary' : ''), 'data-run': true, disabled: busy || !hasText(), onclick: run }, t(key, { ep }));
  }
  function emptyState() {
    if (!loaded) return h('p', { class: 'sp-busy', role: 'status' }, h('span', { class: 'sp-spin' }), t('loading'));
    const first = root.dataset.ran !== 'true';
    const est = h('p', { class: 'est', id: 'sp-est' });
    const el = h('div', { class: 'sp-none' }, h('b', null, t(first ? 'none_title' : 'done_title')),
      hasText() ? t(first ? 'none_body' : 'done_body') : t('e.empty'), h('br'), runButton(first ? 'run' : 'rerun', first), est);
    if (hasText()) estimate(est);
    return el;
  }
  let estimated = null;
  async function estimate(el) {
    if (!estimated) {
      const { body } = await send(`/node/${node}/extract`, { estimate: '1' });
      if (!body.estimate) return;
      estimated = body.estimate;
    }
    el.textContent = t('est', { calls: fmt(estimated.calls), low: fmt(estimated.in_low), high: fmt(estimated.in_high) });
  }
  function count() {
    const n = cards.length;
    $$('[data-sp-count]').forEach((e) => { e.textContent = n ? t(e.dataset.spCount, { n: fmt(n) }) : e.dataset.spZero ? t(e.dataset.spZero, { n: '0' }) : ''; });
    const badge = $(`#sw-eps a[data-id="${node}"] .s[data-sp-badge]`);
    if (badge) { badge.textContent = n ? t('badge', { n: fmt(n) }) : ''; badge.classList.toggle('has', n > 0); }
  }
  function draw(focus) {
    count();
    const h1 = $('#sp-h1');
    if (h1) {
      // 아직 뽑은 적이 없으면 회차 이름만 보인다.
      const found = cards.length > 0 || root.dataset.ran === 'true';
      h1.textContent = found ? h1.dataset.found : h1.dataset.plain;
      $('#sp-desc').hidden = !found;
    }
    if (busy === 'run') return;
    const main = cards.filter((c) => !lost(c)), quiet = cards.filter(lost);
    const kids = [];
    if (main.length) kids.push(h('ul', { class: 'sp-list' }, main.map(card)));
    else kids.push(emptyState());
    if (quiet.length) {
      kids.push(h('details', { class: 'sp-quiet', open: quiet.some((c) => c.id === open) }, h('summary', null, t('lost', { n: fmt(quiet.length) })), h('ul', null, quiet.map(card))));
    }
    box.replaceChildren(...kids);
    if (focus) {
      const f = $('[data-add]', box) || $('[data-run]', box);
      if (f) f.focus({ preventScroll: true });
      $('.sp-pc.on', box)?.scrollIntoView({ block: 'nearest' });
    }
    mark(!!focus);
  }

  // ── 동작 ────────────────────────────────────────────────────────
  /** focus: 누른 단추가 사라지는 길에서 부른다 — 초점이 문서 맨 위로 떨어지지 않게 다음 자리로 옮긴다. */
  async function load(keep, focus) {
    const { status, body } = await send(`/node/${node}/proposals`, null, 'GET');
    if (status !== 200 || !Array.isArray(body.cards)) {
      loaded = true;
      // 다시 시도를 누르면 그 단추가 사라진다 — 결과가 어느 쪽이든 초점을 옮긴다.
      const retry = h('button', { type: 'button', class: 'sw-link', onclick: () => { note(); load(keep, true); } }, t('retry'));
      note('bad', h('b', null, t('load_fail')), ' ', errText(body.error), retry);
      draw();
      if (focus) retry.focus();
      return false;
    }
    loaded = true;
    cards = body.cards;
    // "설정 뽑기"와 "다시 뽑기"는 카드가 있는지가 아니라 뽑은 적이 있는지로 가른다.
    if (typeof body.ran === 'boolean') root.dataset.ran = String(body.ran);
    if (!keep || !cards.some((c) => c.id === open)) open = (cards.find((c) => !lost(c)) || cards[0] || {}).id ?? null;
    draw(focus);
    return true;
  }
  /** 다음에 펼칠 카드 — 같은 묶음에서 바로 다음 것. */
  function after(c) {
    const i = cards.indexOf(c), same = cards.filter((x) => x !== c && lost(x) === lost(c));
    const next = cards.slice(i + 1).find((x) => lost(x) === lost(c)) || same[0] || cards.find((x) => x !== c);
    cards = cards.filter((x) => x !== c);
    open = next ? next.id : null;
  }
  async function decide(c, action) {
    if (busy) return;
    busy = true;
    $$('.ac .btn', box).forEach((b) => { b.disabled = true; });
    const { status, body } = await send(`/proposals/${encodeURIComponent(c.id)}/${action}`, {});
    busy = false;
    if (status === 200 && body.ok) {
      after(c);
      draw(true);
      if (action === 'accept') refreshBible();
      toast(action === 'accept' ? t('added', { title: c.title, kind: kindName(c.kind) }) : t('dropped'));
      return;
    }
    if (status === 409 && body.error === 'duplicate') {
      c.err = c.kind === 'relation' ? t('dup_rel') : t('dup', { kind: kindName(c.kind) });
      draw();
      $(`[data-drop="${CSS.escape(c.id)}"]`, box)?.focus();
      return;
    }
    if (status === 409 || status === 404) {
      // 다른 곳에서 이미 정한 카드다 — 서버의 지금 상태로 다시 그린다.
      toast(t('decided'));
      await load(true, true);
      return;
    }
    c.err = errText(body.error);
    draw();
    $(`[data-${action === 'accept' ? 'add' : 'drop'}="${CSS.escape(c.id)}"]`, box)?.focus();
  }
  /** 집필 화면의 바이블 보기를 서버가 그린 것으로 바꾼다 — 방금 넣은 항목이 보이게. 실패하면 그대로 둔다(새로 고치면 보인다). */
  async function refreshBible() {
    if (!inPanel) return;
    try {
      const r = await fetch(location.pathname, { headers: { Accept: 'text/html' }, credentials: 'same-origin' });
      if (!r.ok) return;
      const fresh = new DOMParser().parseFromString(await r.text(), 'text/html').getElementById('sp-bible');
      if (fresh) bible.replaceChildren(...[...fresh.childNodes].map((n) => document.importNode(n, true)));
    } catch (e) { /* 다음에 화면을 열면 보인다 */ }
  }
  async function run() {
    if (busy) return;
    busy = 'run';
    note();
    box.replaceChildren(h('p', { class: 'sp-busy', role: 'status' }, h('span', { class: 'sp-spin' }), t('busy', { ep })));
    say(t('busy', { ep }));
    const { status, body } = await send(`/node/${node}/extract`, {});
    busy = false;
    if (status !== 200 || body.error) {
      note('bad', h('b', null, t('fail_head')), ' ', errText(body.error), ' ', t('keep'));
      draw(true);
      return;
    }
    root.dataset.ran = 'true';
    estimated = null;
    const found = [body.added ? t('found', { n: fmt(body.added) }) : t('found_none')];
    if (body.dropped) found.push(' ', t('found_dropped', { n: fmt(body.dropped) }));
    const ok = await load(false, true);
    if (!ok) return;
    const notes = [h('div', { class: 'sp-note' }, found)];
    if (body.unread) notes.push(h('div', { class: 'sp-note warn' }, h('b', null, t('unread', { ep, n: fmt(body.unread) })), ' ', t('unread_note')));
    msg.replaceChildren(...notes);
    say(found.join(''));
    draw(true);
  }

  // ── 집필 화면: 바이블 보기 ↔ 제안 보기 ──────────────────────────
  const bible = $('#sp-bible'), view = $('#sp-view');
  function showing() { return !inPanel || (view && !view.hidden); }
  function show(what) {
    if (!inPanel) return;
    const on = what === 'cards';
    view.hidden = !on;
    bible.hidden = on;
    $$('[data-sp-show]', root).forEach((b) => b.setAttribute('aria-pressed', String((b.dataset.spShow === 'cards') === on)));
    if (on && !loaded) load().then(() => mark(true)); else mark(on);
  }
  if (inPanel) {
    $$('[data-sp-show]', root).forEach((b) => { b.onclick = () => show(b.dataset.spShow); });
    $('#sw-ta')?.addEventListener('input', () => requestAnimationFrame(() => mark(false)));
    const want = /^#proposal(?:s|-(c?\d+))$/.exec(location.hash);
    // 장수는 서버가 그려 둔 값으로 시작하고, 제안 보기를 열 때 카드를 받는다.
    if (want) {
      const tab = $('#sw-t-bible');
      // 탭은 집필 스크립트가 마지막에 연 것을 되살린 뒤에 누른다.
      setTimeout(async () => {
        if (tab && tab.getAttribute('aria-selected') !== 'true') tab.click();
        view.hidden = false; bible.hidden = true;
        $$('[data-sp-show]', root).forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.spShow === 'cards')));
        await load();
        if (want[1] && cards.some((c) => c.id === want[1])) open = want[1];
        draw(true);
      }, 0);
    }
  } else {
    const burger = $('#sp-burger'), app = root.closest('.sw');
    const drawer = (on) => {
      app.classList.toggle('nav-open', on);
      burger.setAttribute('aria-expanded', on);
      [$('.sw-main', app), $('.sw-top', app)].forEach((e) => { e.inert = on; });
      (on ? $('#sw-eps [aria-current]') || $('summary', $('#sw-left')) : burger).focus();
    };
    burger.onclick = () => drawer(true);
    $('#sw-scrim').onclick = () => drawer(false);
    document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && app.classList.contains('nav-open')) drawer(false); });
    $('#sw-eps [aria-current]')?.scrollIntoView({ block: 'center' });
    if (node) load();
  }
})();
