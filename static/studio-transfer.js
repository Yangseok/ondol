/* 원고 가져오기 · 내보내기 (D-328).
   파일을 고르면 서버에 보내 나눈 결과를 받는다(저장하지 않는다). "가져오기"를 누르면 같은 파일을 다시 보내고,
   서버는 미리 본 파일과 같을 때만 넣는다. 파일의 글은 모두 글자로만 그린다(textContent). */
(() => {
  'use strict';
  const $ = (id) => document.getElementById(id);
  const panel = $('tr-p-in');
  if (!panel) return;
  const texts = {};
  document.querySelectorAll('#tr-text i').forEach((i) => { texts[i.dataset.k] = i.textContent; });
  const t = (k, vars = {}) => Object.entries(vars).reduce((s, [n, v]) => s.replaceAll('{' + n + '}', () => v), texts[k]);
  const fmt = (n) => Number(n).toLocaleString(document.documentElement.lang || 'ko');
  function h(tag, cls, ...kids) {
    const el = document.createElement(tag);
    if (cls) el.className = cls;
    el.append(...kids);
    return el;
  }
  const say = (s) => { $('tr-live').textContent = s; };

  // ── 탭 ──────────────────────────────────────────────────────────
  const tabs = [...document.querySelectorAll('.tr-tabs [role=tab]')];
  function show(tab, focus) {
    tabs.forEach((x) => {
      const on = x === tab;
      x.setAttribute('aria-selected', on);
      x.tabIndex = on ? 0 : -1;
      $(x.getAttribute('aria-controls')).hidden = !on;
    });
    if (focus) tab.focus();
    history.replaceState(null, '', tab.dataset.hash || location.pathname + location.search);
  }
  const byHash = () => tabs.find((x) => x.dataset.hash === location.hash);
  tabs.forEach((x, i) => {
    x.addEventListener('click', () => show(x));
    x.addEventListener('keydown', (e) => {
      const to = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key];
      if (to === undefined) return;
      e.preventDefault();
      show(tabs[(to + tabs.length) % tabs.length], true);
    });
  });
  if (byHash()) show(byHash());
  window.addEventListener('hashchange', () => show(byHash() || tabs[0]));

  // ── 가져오기 ────────────────────────────────────────────────────
  const MB = Number(panel.dataset.mb);
  const MAX = MB * 1024 * 1024;
  const input = $('tr-file'), drop = $('tr-drop'), view = $('tr-view'), ok = $('tr-ok');
  const rules = [...document.querySelectorAll('[name=tr-rule]')];
  let file = null, seen = null, turn = 0;

  /** 알림 — `kids` 가 없으면 지운다. */
  function note(box, kind, ...kids) {
    const el = h('div', 'tr-note' + (kind ? ' ' + kind : ''), ...kids);
    if (kind === 'bad') el.setAttribute('role', 'alert');
    box.replaceChildren(...(kids.length ? [el] : []));
  }
  const line = (title, body) => h('p', '', h('b', '', title), ' ' + body);
  function fail(code, vars = {}, ...more) {
    vars.mb = MB;
    const key = code === 'busy' && vars.n ? 'busy_at' : code;
    note($('tr-msg'), 'bad', line(t('e.' + code + '_title', vars), t('e.' + key, vars)), ...more);
    $('tr-msg').scrollIntoView({ block: 'nearest' });
  }

  /** 파일을 보낸다 → {status, body}. 끊겼으면 status 0. */
  async function send(path, rule, sha256) {
    const form = new FormData();
    form.set('rule', rule);
    if (sha256) form.set('sha256', sha256);
    form.set('file', file);
    try {
      const r = await fetch(panel.dataset.url + path + '?csrf_token=' + encodeURIComponent(panel.dataset.csrf), {
        method: 'POST', body: form, headers: { Accept: 'application/json', 'X-Requested-With': 'fetch' }, credentials: 'same-origin',
      });
      const body = await r.json().catch(() => ({ error: { 403: 'auth', 413: 'size' }[r.status] || 'net' }));
      return { status: r.status, body };
    } catch (_) {
      return { status: 0, body: { error: 'net' } };
    }
  }
  /** 고른 뒤 파일이 바뀌면 브라우저가 그 파일을 다시 읽지 못하기도 한다. */
  const readable = () => file.slice(0, 1).arrayBuffer().then(() => true, () => false);

  function pickAgain(focus) {
    turn++;
    file = seen = null;
    input.value = '';
    view.hidden = true;
    drop.hidden = false;
    if (focus) input.focus();
  }

  /** 받지 못한 까닭을 말한다. 파일이 문제면 고르는 자리로 돌아간다. */
  function refused(body) {
    const name = file.name;
    if (body.error === 'auth' || body.error === 'net') return fail(body.error);
    if (body.error === 'busy') return fail('busy', { n: body.no || '' });
    pickAgain(true);
    if (body.error === 'decode') {
      const sample = h('p', 'tr-moji', body.sample || '');
      sample.setAttribute('aria-hidden', 'true');
      return fail('decode', { name }, ...(body.sample ? [sample] : []));
    }
    if (body.error === 'many') return fail('many', { n: fmt(body.count) });
    if (body.error === 'long') return fail('long', { title: body.title });
    fail(texts['e.' + body.error] ? body.error : 'net');
  }

  async function pick(f) {
    note($('tr-msg'));
    if (!/\.(txt|md|markdown)$/i.test(f.name)) { pickAgain(true); return fail('ext', { name: f.name }); }
    if (f.size > MAX) { pickAgain(true); return fail('size'); }
    file = f;
    rules.forEach((r) => { r.checked = r.value === 'auto'; });
    await preview(true);
  }

  async function preview(focus) {
    const mine = ++turn;
    const rule = rules.find((r) => r.checked).value;
    seen = null;
    ok.disabled = true;
    say(t('reading'));
    drop.classList.add('busy');
    const { status, body } = await send('/preview', rule);
    drop.classList.remove('busy');
    if (mine !== turn) return; // 그 사이 다른 기준이나 파일을 골랐다.
    say('');
    if (status !== 200) {
      if (!status && !(await readable())) { pickAgain(true); return fail('changed', {}, h('p', '', t('e.changed_pick'))); }
      return refused(body);
    }
    seen = { sha256: body.sha256, rule };
    draw(body);
    if (focus) $('tr-count').focus({ preventScroll: true });
    else say($('tr-count').textContent);
  }

  function draw(p) {
    const n = fmt(p.total);
    drop.hidden = true;
    view.hidden = false;
    $('tr-name').textContent = file.name;
    $('tr-info').textContent = t('info', { enc: p.encoding, n: fmt(p.sections.reduce((a, s) => a + s.chars, 0)) });
    $('tr-count').replaceChildren(t('count', { n }), ...(p.left_out.length ? [] : [h('small', '', t('count_note'))]));
    // 공개 중이면 제목은 범위와 관계없이 독자에게 보인다 — 늘 알린다.
    const upto = p.public_upto;
    const range = upto === null ? '' : upto ? t('public_note', { n: fmt(upto) }) : t('public_zero');
    const names = t('public_names') + (p.file_chapter === null ? '' : ' ' + t('public_file', { name: p.file_chapter }));
    note($('tr-public'), '', ...(p.public ? [line(t(upto === null ? 'public_part' : 'public_title'), [range, names].filter(Boolean).join(' '))] : []));
    note($('tr-left'), '', ...(p.left_out.length ? [h('p', '', t('left_out', { lines: p.left_out.join(' / ') }))] : []));
    const rows = p.sections.map((s, i) => h('li', '',
      h('span', 'n', fmt(p.base + i + 1)), h('span', 'ttl', s.title), h('span', 'c', t('chars', { n: fmt(s.chars) })), h('span', 'tr-sub', s.head || t('no_body'))));
    $('tr-list').replaceChildren(...p.chapters.flatMap((c) => [h('li', 'ch', t('chapter_row', { title: c.title })), ...rows.splice(0, c.count)]));
    ok.textContent = t('go', { n });
    ok.disabled = false;
    $('tr-where').textContent = p.base ? t('after', { n: fmt(p.base) }) : t('first');
  }

  async function apply() {
    const mine = ++turn;
    const label = ok.textContent;
    note($('tr-msg'));
    ok.disabled = true;
    ok.textContent = t('going');
    say(t('going'));
    rules.forEach((r) => { r.disabled = true; });
    $('tr-re').disabled = true;
    const { status, body } = await send('', seen.rule, seen.sha256);
    rules.forEach((r) => { r.disabled = false; });
    $('tr-re').disabled = false;
    ok.textContent = label;
    ok.disabled = false;
    say('');
    if (mine !== turn) return;
    if (status === 200) return done(body);
    if (body.error === 'changed') {
      const again = h('button', 'tr-link', t('again'));
      again.type = 'button';
      again.onclick = () => { note($('tr-msg')); preview(true); };
      ok.disabled = true;
      fail('changed', {}, again);
      return again.focus();
    }
    if (!status && !(await readable())) { pickAgain(true); return fail('changed', {}, h('p', '', t('e.changed_pick'))); }
    // 답을 받지 못하면 들어갔는지 알 수 없다 — 또 누르면 두 번 들어갈 수 있다.
    if (!status || status >= 500) return fail('lost');
    refused(body);
  }

  function done(d) {
    view.hidden = true;
    $('tr-done').hidden = false;
    $('tr-done-h').textContent = t('done', { n: fmt(d.count) });
    const where = d.first === d.last ? t('done_one', { a: fmt(d.first) }) : t('done_range', { a: fmt(d.first), b: fmt(d.last) });
    const open = d.public_upto === null ? '' : ' ' + (d.public_upto ? t('done_public', { n: fmt(d.public_upto) }) : t('done_zero'));
    $('tr-done-p').textContent = where + open;
    $('tr-done-n').textContent = d.public ? t('done_names') : '';
    $('tr-done-pub').hidden = d.public_upto === null;
    $('tr-done-s').textContent = d.no_summary ? t('no_summary', { n: fmt(d.no_summary) }) : '';
    $('tr-done-h').focus();
  }

  input.addEventListener('change', () => { if (input.files[0]) pick(input.files[0]); });
  drop.addEventListener('dragover', () => drop.classList.add('over'));
  ['dragleave', 'drop'].forEach((e) => drop.addEventListener(e, () => drop.classList.remove('over')));
  rules.forEach((r) => r.addEventListener('change', () => { note($('tr-msg')); preview(false); }));
  $('tr-re').addEventListener('click', () => { note($('tr-msg')); pickAgain(true); });
  ok.addEventListener('click', apply);

  // ── 내보내기 ────────────────────────────────────────────────────
  const out = $('tr-p-out'), dl = $('tr-dl');
  const chosen = () => document.querySelector('[name=tr-fm]:checked');
  const label = () => { dl.textContent = chosen().dataset.label; };
  document.querySelectorAll('[name=tr-fm]').forEach((r) => r.addEventListener('change', label));
  label(); // 뒤로 가기로 돌아오면 브라우저가 고른 것을 되살린다.
  dl.addEventListener('click', async () => {
    const f = chosen();
    note($('tr-out-msg'));
    dl.disabled = true;
    dl.textContent = t('making');
    say(t('making'));
    let got = false;
    try {
      const r = await fetch(out.dataset.url + f.value, { credentials: 'same-origin' });
      // PDF 를 만들 수 없는 서버는 인쇄용 화면으로 보낸다.
      if (r.redirected && r.url.includes('/export/print')) { location.href = r.url; return; }
      const name = /filename\*=UTF-8''([^;]+)/.exec(r.headers.get('Content-Disposition') || '');
      if (r.ok && name) {
        const a = h('a');
        a.href = URL.createObjectURL(await r.blob());
        a.download = decodeURIComponent(name[1]);
        document.body.append(a);
        a.click();
        a.remove();
        setTimeout(() => URL.revokeObjectURL(a.href), 60000);
        got = true;
      }
    } catch (_) { /* 아래에서 말한다 */ }
    dl.disabled = false;
    label();
    dl.focus();
    if (got) note($('tr-out-msg'), '', h('p', '', t('got', { f: f.dataset.name })));
    else note($('tr-out-msg'), 'bad', line(t('e.export_title'), t('e.export')));
    say(got ? t('got', { f: f.dataset.name }) : '');
  });
})();
