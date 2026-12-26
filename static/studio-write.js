// 한 화면 집필 (D-322) — templates/studio/node.html 전용.
//
// 화면의 글은 textarea 하나가 갖고, 서버에는 세 가지로 보낸다.
//   임시 저장(draft) — 입력이 멈추면 저절로. 본문·버전은 바뀌지 않는다.
//   확정(edit)       — 작가가 누르거나, 승인·AI 처럼 본문을 다루는 동작 직전에.
//   충돌             — 내가 본 판이 아니면(409) 자동 저장을 멈추고 두 글을 나란히 보인다.
// 서버와 원고의 글자는 textContent 로만 넣는다 — innerHTML 은 이 파일의 상수에만 쓴다.
(function () {
  'use strict';
  const app = document.getElementById('sw-app');
  if (!app) return;

  const $ = (q, r = document) => r.querySelector(q);
  const $$ = (q, r = document) => [...r.querySelectorAll(q)];
  const id = (x) => document.getElementById('sw-' + x);
  const texts = Object.fromEntries($$('#sw-text i').map((i) => [i.dataset.k, i.textContent]));
  const t = (k, vars = {}) => Object.entries(vars).reduce((s, [n, v]) => s.replace('{' + n + '}', () => v), texts[k] || k);
  const lang = document.documentElement.lang || 'ko';
  const fmt = (n) => n.toLocaleString(lang);
  const chars = (s) => Array.from(s).length;
  const same = (a, b) => a.trim() === b.trim();
  const token = $('meta[name=csrf-token]');

  /** 태그 이름·속성·자식(글자는 텍스트 노드가 된다). */
  function h(tag, attrs, ...kids) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v === undefined || v === null || v === false) continue;
      if (k === 'onclick' || k === 'onchange') el[k] = v;
      else el.setAttribute(k, v === true ? '' : v);
    }
    el.append(...kids.flat().filter((k) => k !== null && k !== undefined && k !== false));
    return el;
  }

  const form = id('form'), ta = id('ta'), mirror = id('mirror'), main = id('main'), stage = id('stage');
  const float = id('float'), goon = id('goon'), side = id('side'), keep = id('keep');
  const phone = matchMedia('(max-width:820px)'), frame = window.studioFrame;

  // ── 상태 ────────────────────────────────────────────────────────
  const num = (v) => Number(v || 0);
  // 서버가 보낸 글. 느린 회선에서는 이 스크립트보다 먼저 쓸 수 있어 화면의 글(ta.value)과 다를 수 있다.
  // (폼이 autocomplete="off" 라 브라우저가 옛 글을 되살려 둔 것은 아니다.)
  const served = ta.defaultValue;
  /**
   * 서로 독립인 사실만 둔다. 화면에 보일 상태와 버튼(mode), 다음 저장(plan)은 여기서 계산만 한다 — 하나를 바꾸려고
   * 다른 하나를 덮는 일이 없게.
   *   base·draft  서버에 되돌려 보낼 판
   *   sent·body   서버가 받은 마지막 글 · 확정된 본문
   *   unsure      sent 뒤에 보낸 글의 답을 잃었다 — 그것이 서버에 있을 수 있어, sent 와 같은 글도 다시 보낸다
   *   last        비우기 직전에 화면에 있던 글 — 되살릴 때 쓴다. 저장과 상관없이 화면만 따른다(noteText)
   *   keep        되살린 횟수. 되살릴 때 서버에 있던 초안을 덮기 전에 버전에 남겨야 한다 — 남겼다는 답을 받으면 0
   *   early       되살리기 전에 보낸 저장의 답을 모른다 — 서버의 초안이 그것일 수 있어, 다음 답 하나로는 남겼다고 보지 않는다
   *   lost        이 글을 쓰며 보냈지만 답을 못 받은 것 — 서버에 있으면 다른 곳의 글이 아니라 내 글이다. 늦게 닿을
   *               수도 있어 다음 저장이 되어도 지우지 않는다. 오래 끊기면 수백 번 다시 보내므로 글 대신 지문을 둔다
   *   fail·halt   마지막 저장이 실패한 까닭(코드) · 다시 보내도 같은 답이라 멈췄다
   *   back        보내는 사이 다시 이어졌다(또는 다시 로그인하고 돌아왔다)
   *   conflict    고르지 않은 충돌이 있다
   *   sending·leaving  보내는 중 · 떠나는 중
   *
   * 규칙 하나 — 화면의 글과 서버의 초안은, 서버가 본문·초안·버전 어딘가에 갖고 있다고 답한 뒤에만 바꾸거나 떠난다.
   * 화면의 글은 replaceText 만, 서버의 초안은 save·drop·put·confirmBody 만 바꾸고, 떠나는 길은 leave 를 지난다.
   */
  const S = {
    base: num(form.elements.base_version.value),
    draft: num(app.dataset.draft),
    sent: served,
    unsure: false,
    body: id('body') ? id('body').value : served,
    at: new Date(app.dataset.saved),
    last: served,
    keep: 0,
    early: false,
    lost: new Set(),
    fail: '',
    halt: false,
    back: false,
    conflict: false,
    sending: false,
    leaving: false,
  };
  const blank = () => !ta.value.trim();
  /** 글의 53비트 지문(cyrb53). 앞뒤 빈칸은 뺀다. */
  function digest(s) {
    let a = 0xdeadbeef, b = 0x41c6ce57;
    for (const c of s.trim()) {
      a = Math.imul(a ^ c.codePointAt(0), 2654435761);
      b = Math.imul(b ^ c.codePointAt(0), 1597334677);
    }
    a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909);
    b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909);
    return 4294967296 * (2097151 & b) + (a >>> 0);
  }
  const dirty = () => S.unsure || ta.value !== S.sent;
  /** 본문이 있는 절의 글을 다 지웠다 — 빈 글은 저장하지 않는다. */
  const erased = () => blank() && !!S.body.trim();
  let sel = { s: 0, e: 0 }, fresh = null, stageNow = null, timer = 0, limit = 0, retries = 0, composing = null, writing = 0, onScreen = served, erasedAt = 0;

  // ── 시각·글자 수 ────────────────────────────────────────────────
  const clock = (opt) => new Intl.DateTimeFormat('en-CA', { timeZone: app.dataset.tz, hourCycle: 'h23', ...opt });
  const ymd = clock({ year: 'numeric', month: '2-digit', day: '2-digit' });
  const hm = clock({ hour: '2-digit', minute: '2-digit' });
  function when(d, word) {
    const day = ymd.format(d);
    if (day !== ymd.format(new Date())) return day.slice(5) + ' ' + hm.format(d);
    return word ? t('today', { t: hm.format(d) }) : hm.format(d);
  }
  const stampTimes = () => $$('time', id('vers')).forEach((e) => { e.textContent = when(new Date(e.dateTime), true); });

  function counts() {
    const v = ta.value, all = chars(v), target = num(app.dataset.target);
    id('all').textContent = fmt(all);
    id('nosp').textContent = t('nosp', { n: fmt(chars(v.replace(/\s/gu, ''))) });
    id('nosp').hidden = false;
    if (!target) return;
    const p = Math.round((all / target) * 100), goal = id('goal');
    id('rest').textContent = all < target ? t('rest', { n: fmt(target - all) }) : t('reached');
    id('rest').hidden = false;
    goal.setAttribute('aria-valuenow', Math.min(p, 100));
    goal.setAttribute('aria-valuetext', t('goal_text', { n: fmt(all), p }));
    goal.firstElementChild.style.width = Math.min(p, 100) + '%';
  }

  // ── 알림 ────────────────────────────────────────────────────────
  const say = (msg) => { id('live').textContent = ''; setTimeout(() => { id('live').textContent = msg; }, 50); };
  let toastTimer = 0;
  function closeToast() { clearTimeout(toastTimer); $('.sw-toast')?.remove(); }
  function toast(msg, act) {
    closeToast();
    const el = h('div', { class: 'sw-toast' }, h('span', null, msg));
    if (act) el.append(h('button', { type: 'button', onclick: () => { closeToast(); act.fn(); } }, act.label));
    app.append(el);
    say(act ? msg + ' ' + act.label : msg);
    if (!act || !act.sticky) toastTimer = setTimeout(closeToast, act ? 9000 : 4500);
  }

  const mode = () => (S.conflict ? 'conflict' : erased() ? 'empty' : S.sending ? 'saving' : dirty() ? (S.fail ? 'fail' : 'dirty')
    : blank() ? 'blank' : same(ta.value, S.body) ? 'ok' : 'draft');
  const why = () => ({ net: t('fail_note'), empty: t('empty_hint') }[S.fail] || texts['e.' + S.fail] || t('fail_note'));
  /** 저장 상태 — 색과 모양과 글자를 함께 바꾼다. */
  function render() {
    const el = id('save'), act = $('button', el), kind = mode(), was = el.dataset.s;
    el.dataset.s = kind;
    $('.lbl', el).textContent = {
      ok: t('saved', { t: when(S.at) }), draft: t('saved_draft', { t: when(S.at) }), blank: t('blank'), dirty: t('dirty'),
      saving: t('saving'), fail: t('save_fail'), conflict: t('stopped'), empty: t('empty'),
    }[kind];
    const label = { fail: t('retry'), conflict: t('do_compare'), empty: t('restore'), draft: phone.matches && t('confirm') }[kind];
    act.hidden = !label;
    act.textContent = label || '';
    id('un').hidden = same(ta.value, S.body) || kind === 'empty' || kind === 'conflict';
    if (id('after')) id('after').hidden = id('un').hidden;
    // 실패한 까닭은 저장될 때까지 둔다 — 다시 보낼 때마다 지웠다 띄우면 화면도 낭독도 되풀이된다.
    const note = kind === 'empty' ? t('empty_hint') : S.fail && dirty() ? why() : '';
    id('fail').textContent = note;
    id('fail').hidden = !note;
    if (kind === 'empty' && was !== kind) say(t('empty') + '. ' + note);
  }

  // ── 서버 ────────────────────────────────────────────────────────
  /** 언제나 객체를 준다 — 답을 못 읽었으면 `{error:'net'}`. */
  async function post(path, fields, signal, again) {
    const keep = S.keep;
    writing++;
    try {
      const r = await fetch(app.dataset.url + path, {
        method: 'POST',
        // Accept 가 없으면 4xx 본문이 HTML 에러 화면으로 바뀐다.
        headers: { 'Content-Type': 'application/x-www-form-urlencoded', 'Accept': 'application/json', 'X-Requested-With': 'fetch' },
        body: new URLSearchParams({ csrf_token: token.content, ...fields }),
        signal: signal || AbortSignal.timeout(30000),
      });
      const data = await r.json().catch(() => null);
      if (data) return r.ok || data.error ? data : { error: 'net' };
      // 핸들러에 닿기 전의 거절은 JSON 이 아니다 — 413 은 크기, 403 은 토큰(로그인이 끊겼거나 바뀌었다).
      if (r.status === 413) return { error: 'too_big' };
      if (r.status !== 403) return { error: 'net' };
      if (again) return { error: 'net' }; // 로그인은 살아 있다 — 그사이 토큰이 또 바뀌었다
      if (!(await renew())) return { error: 'auth' };
      if (S.keep !== keep) return { error: 'net' }; // 그사이 되살렸다 — 덮이는 초안을 남기도록 처음부터 다시 보낸다
      return await post(path, fields, signal, true);
    } catch (e) {
      return { error: 'net' };
    } finally {
      writing--;
    }
  }
  /** 이 회차를 다시 읽어 새 토큰을 받는다. 읽을 수 없으면(로그인 화면이 오면) 거짓. */
  async function renew() {
    const { doc } = await latest();
    if (!doc) return false;
    token.content = doc.querySelector('meta[name=csrf-token]').content;
    $$('input[name=csrf_token]').forEach((e) => { e.value = token.content; });
    return true;
  }

  /** 지금 서버에 있는 이 회차의 화면. 답은 왔는데 이 화면이 아니면 빈 객체. */
  async function latest() {
    const r = await fetch(app.dataset.url, { signal: AbortSignal.timeout(30000) });
    const doc = new DOMParser().parseFromString(await r.text(), 'text/html');
    const a = doc.getElementById('sw-app');
    if (r.status >= 500) throw new Error('no answer');
    if (!r.ok || !a) return {};
    const content = doc.getElementById('sw-ta').value;
    const draft = a.dataset.draft ? { version: num(a.dataset.draft), base: num(a.dataset.draftBase), content } : null;
    return { doc, version: num(a.dataset.version), draft, body: draft ? doc.getElementById('sw-body').value : content };
  }

  /** 상태·알림·버전 기록을 서버가 그린 것으로 갈아 끼운다. 원고는 건드리지 않는다. */
  function swap(doc) {
    for (const x of ['meta', 'notes', 'vers', 'eps', 'clear', 'n']) {
      const now = id(x), next = doc.getElementById('sw-' + x);
      if (now && next) { const y = now.scrollTop; now.replaceWith(document.adoptNode(next)); id(x).scrollTop = y; }
    }
    form.dataset.hiddenAfterEdit = doc.getElementById('sw-form').dataset.hiddenAfterEdit;
    app.dataset.status = doc.getElementById('sw-app').dataset.status;
    const approve = $('form[action$="/approve"]', id('acts'));
    const next = doc.querySelector('#sw-acts form[action$="/approve"]');
    if (approve && !next) approve.remove();
    if (!approve && next) id('acts').append(document.adoptNode(next));
    stampTimes();
  }
  async function refresh() { try { const { doc } = await latest(); if (doc) swap(doc); } catch (e) { /* 다음 동작이나 새로고침이 다시 그린다 */ } }

  // ── 저장 ────────────────────────────────────────────────────────
  // 쓰기는 한 번에 하나 — 앞의 답이 준 판으로 다음 것을 보낸다. 끝날 때마다 다음 저장을 다시 계산한다.
  // 떠나는 중에는 새로 시작하지 않고 거짓을 준다 — 줄에 남은 되돌리기나 확정이 떠난 뒤에 서버에서 실행된다.
  let chain = Promise.resolve();
  function serial(fn) {
    const run = chain.then(() => { S.back = false; return !S.leaving && fn(); }).finally(() => { S.sending = false; plan(); });
    chain = run.catch(() => {});
    return run;
  }
  /** 한글 조합 중인 글자는 아직 글이 아니다 — 끝날 때까지 기다린다. */
  const composed = () => (composing ? composing.promise : undefined);

  function unplan() {
    clearTimeout(timer);
    clearTimeout(limit);
    timer = limit = 0;
  }
  /**
   * 저장할 글이 있으면 다음 저장을 잡아 둔다. 글이나 사실이 바뀔 때마다 부른다(`typed` 는 방금 쳤을 때).
   * 입력이 멈추고 1초 뒤에 보낸다. 멈추지 않아도, 거듭 실패해도 20초를 넘기지 않는다 — 그때는 조합 중이라도
   * 보낸다(값만 읽는다).
   */
  function plan(typed) {
    if (!dirty()) { S.fail = ''; S.halt = false; retries = 0; }
    render();
    if (!dirty() || erased() || S.conflict || S.halt) { unplan(); return; }
    if (typed || !timer) {
      clearTimeout(timer);
      timer = composing ? 0 : setTimeout(() => { timer = 0; flush(); }, typed || !S.fail ? 1000 : Math.min(3000 * 2 ** (retries - 1), 20000));
    }
    limit ||= setTimeout(() => { limit = 0; hurry(); }, 20000);
  }
  /** 화면의 글을 임시 저장한다. 서버가 그 글을 갖고 있으면 참. `force` 는 충돌로 멈춘 뒤에도 보내 다시 확인한다. */
  async function flush(force) {
    await composed();
    return serial(() => (!S.conflict || force) && save(force));
  }
  const hurry = () => serial(() => !S.conflict && save());

  // 아래 save·drop·meet·put 은 serial 안에서만 부른다.
  async function save(force) {
    const text = ta.value, empty = blank();
    if (!force && !dirty()) return true;
    if (empty && S.conflict) return meet(text);
    if (erased()) return false;
    unplan();
    S.sending = true;
    render();
    // 확정된 글로 돌아왔으면 초안이 필요 없다 — 남겨 두면 다음 판이 나왔을 때 헛된 충돌이 된다.
    const back = empty || (text === S.body && !force), keep = S.keep;
    const r = !back ? await post('/draft', { content: text, base_version: S.base, draft_version: S.draft, ...(keep && { keep_replaced: 'draft' }) })
      : !S.draft ? { ok: true } : empty || keep ? await drop() : await post('/draft/discard', { draft_version: S.draft });
    // 초안 번호 0 은 "보낸 글이 이미 확정돼 있다" — 다른 곳이나 답을 잃은 확정이 앞서 갔으니 판을 다시 읽는다.
    if (r.error === 'conflict' || (r.ok && !back && !r.draft_version)) return meet(text);
    if (!r.ok) { failed(r.error, text); return false; }
    if ((S.draft || !back) && !S.early) S.keep = 0;
    stored({ draft: r.draft_version || 0, sent: text });
    return !dirty();
  }
  /** 서버가 글을 받았다 — 받은 글과 판을 적고, 실패와 충돌은 끝난 것으로 한다. */
  function stored(facts) {
    Object.assign(S, { at: new Date(), unsure: false, early: false, fail: '', halt: false, conflict: false }, facts);
    retries = 0;
  }
  /** 서버가 받았다는 답이 없다. `text` 는 보낸 글 — 답만 잃었을 수 있다. */
  function failed(code, text) {
    const again = S.fail === code;
    S.fail = code;
    // 로그인은 다시 들어와야, 긴 글은 줄여야 저장된다 — 기다려도 같은 답이다. 보내는 사이 돌아왔으면 다시 보낸다.
    S.halt = !S.back && ['auth', 'form', 'not_found', 'too_big', 'empty'].includes(code);
    retries++;
    if (code === 'net' && text !== undefined) S.unsure = true;
    if (code === 'net' && text?.trim()) S.lost.add(digest(text));
    // 까닭은 원고 맨 위에 적힌다 — 기다려서 풀리지 않는 것은 아래에서 쓰는 사람도 보게 띄운다.
    if (!again && dirty()) (code === 'net' ? say : toast)(t('save_fail') + '. ' + why());
  }

  /** 서버의 초안을 버린다. 되찾을 수 있게 먼저 버전에 남긴다. */
  async function drop() {
    // 앞 저장의 답을 잃었으면 첫 답은 "이미 있다"일 수 있다 — 남기지 않았으니 그 판을 두고 한 번 더 보낸다.
    for (let left = S.unsure ? 2 : 1; left; left--) {
      const r = await post('/draft', { content: S.sent, base_version: S.base, draft_version: S.draft, keep_replaced: S.keep ? 'draft' : '1' });
      if (r.error === 'net') S.lost.add(digest(S.sent));
      if (!r.draft_version) return r;
      S.draft = r.draft_version; // 같은 글이다
    }
    return post('/draft/discard', { draft_version: S.draft });
  }

  /**
   * 본문으로 확정한다. 결과는 `ok`, 글이 없으면 `blank`, 확정하는 사이 더 썼으면 `typed`, 아니면 오류 코드.
   * `text` 를 주면(AI 적용) 확정에 성공했을 때만 화면의 글을 그것으로 바꾼다. `seen` 은 그 글을 만들 때의 화면이다 —
   * 차례를 기다리는 사이 달라졌으면 아무것도 보내지 않고 `changed` 를 준다.
   */
  async function confirmBody({ text: given, seen, origin = '', noImpact = keep.checked } = {}) {
    await composed();
    return serial(async () => {
      if (S.conflict && !(await save(true))) return 'conflict';
      // 확정은 초안을 지운다 — 되살릴 때 있던 초안이면 먼저 버전에 남긴다.
      if (S.keep && !blank() && (S.draft || S.unsure) && (given ?? ta.value) !== S.sent) {
        for (let left = 2; S.keep && left && !S.conflict && (left > 1 || !S.fail); left--) await save(true);
        if (S.keep) return S.conflict ? 'conflict' : S.fail || (given === undefined ? 'typed' : 'changed');
      }
      if (given !== undefined && ta.value !== seen) return 'changed';
      const shown = ta.value, text = given ?? shown, known = !dirty();
      if (!text.trim()) return erased() ? 'empty' : (await save()) ? 'blank' : 'net';
      const changed = !same(text, S.body), hidden = num(form.dataset.hiddenAfterEdit);
      if (changed || S.draft) {
        if (changed && !noImpact && hidden && !confirm(t('hidden_confirm', { n: hidden }))) return 'cancel';
        unplan();
        S.sending = true;
        render();
        const r = await post('/edit', { content: text, base_version: S.base, draft_version: S.draft, origin, ...(noImpact && { no_downstream_impact: 'on' }) });
        if (!r.ok) {
          // AI 적용은 화면의 글이 그대로라 고를 것이 없다 — 부른 쪽이 새 글을 불러오게 한다.
          if (r.error === 'conflict' && given === undefined) await meet(text);
          else if (r.error === 'busy') toast(t('node_busy'));
          else if (r.error !== 'conflict') failed(r.error, text);
          return r.error;
        }
        stored({ base: r.content_version, body: text, draft: 0, sent: text });
        keep.checked = false;
      } else S.sent = text;
      if (given !== undefined && known) replaceText(shown, text);
      if (changed) await refresh();
      return dirty() ? 'typed' : 'ok';
    });
  }

  /**
   * 화면의 글이 바뀔 때마다 불러 되살릴 글(S.last)을 맞춘다. 지우개를 누르고 있으면 한 글자만 남은 순간을 지나
   * 비므로, 1초 안에 잇따라 지운 것은 한 번에 지운 것으로 보고 지우기 시작할 때의 글을 둔다.
   */
  function noteText(erasing) {
    const now = Date.now(), going = erasing && now - erasedAt < 1000;
    if (onScreen.trim() && !going) S.last = onScreen;
    if (!erasing && !blank()) S.last = ta.value;
    erasedAt = erasing ? now : 0;
    onScreen = ta.value;
  }

  /** 화면의 글을 바꾸는 하나뿐인 길. `seen` 은 서버가 갖고 있는 글 — 화면이 그것과 다르면 바꾸지 않는다. */
  function replaceText(seen, text, mark) {
    if (ta.value !== seen) return false;
    ta.value = text;
    noteText(false);
    fresh = mark || null;
    sel = mark ? { s: mark.e, e: mark.e } : { s: 0, e: 0 };
    ta.setSelectionRange(sel.s, sel.e);
    paint();
    counts();
    picked();
    render();
    return true;
  }

  /** 서버의 글로 화면을 바꾼다. 화면이나 서버의 초안에 잃을 글이 있으면 충돌 화면에서 고르게 한다. */
  function load() {
    closeStage();
    return serial(async () => {
      const shown = ta.value;
      let now;
      try { now = await latest(); } catch (e) { now = {}; }
      if (!now.doc) { toast(t('request_fail')); return; }
      const d = now.draft, text = d ? d.content : now.body;
      if (![S.body, now.body, d?.content].includes(shown) && !blank()) { await save(true); return; }
      if (ta.value !== shown) { await save(true); return; }
      stored({ base: d ? d.base : now.version, body: now.body, draft: d ? d.version : 0, sent: text });
      replaceText(shown, text);
      swap(now.doc);
      // 옛 판 위의 초안이다 — 새로 연 것과 같이 본문과 견준다.
      if (d && d.base !== now.version) { await save(true); return; }
      toast(t('loaded'));
    });
  }

  // ── 원고 칠하기·고르기 ──────────────────────────────────────────
  // 거울층은 textarea 와 같은 글을 글자 하나로 갖는다 — 태그로 쪼개면 줄이 다르게 꺾인다.
  const glass = new Text(), lit = typeof Highlight === 'function' && CSS.highlights;
  mirror.append(glass);
  const span = (s, e) => { const r = document.createRange(); r.setStart(glass, s); r.setEnd(glass, e); return r; };
  function paint() {
    const v = ta.value + '\n', r = fresh || sel;
    if (glass.data !== v) glass.data = v;
    ta.style.height = mirror.offsetHeight + 'px';
    if (lit) {
      lit.set('sw-sel', new Highlight(...(fresh ? [] : [span(r.s, r.e)])));
      lit.set('sw-fresh', new Highlight(...(fresh ? [span(r.s, r.e)] : [])));
    }
    const has = sel.e > sel.s, top = (i) => span(i, i + 1).getBoundingClientRect().top - mirror.getBoundingClientRect().top;
    float.hidden = !has || !!stageNow;
    if (has && !phone.matches) float.style.top = Math.max(-20, top(sel.s) - 40) + 'px';
    goon.hidden = has;
    goon.style.top = top(sel.e) - 7 + 'px';
  }
  function reveal(i) {
    const r = span(i, i + 1).getBoundingClientRect(), box = main.getBoundingClientRect();
    main.scrollTop += r.top - box.top - main.clientHeight / 2;
  }
  /** 가운데 폭이 바뀌는 일(접기, 도구 칸 열고 닫기) 앞뒤로 맨 윗줄에 있던 글자를 그 자리에 둔다. */
  function keepLine(change) {
    const edge = main.getBoundingClientRect().top;
    if (stageNow || mirror.getBoundingClientRect().top >= edge) { change(); if (!stageNow) paint(); return; }
    const y = (i) => span(i, i + 1).getBoundingClientRect().bottom;
    let lo = 0, hi = glass.data.length - 1;
    while (lo < hi) { const mid = (lo + hi) >> 1; if (y(mid) > edge) hi = mid; else lo = mid + 1; }
    const before = y(lo);
    change();
    paint();
    main.scrollTop += y(lo) - before;
  }
  frame.around = keepLine;
  function picked() {
    const text = ta.value.slice(sel.s, sel.e), n = chars(text);
    $$('.sw-sel-n').forEach((e) => { e.textContent = fmt(n); });
    id('pick').textContent = text;
    id('pick-on').hidden = !n;
    id('pick-off').hidden = !!n;
    $$('.tool[data-tool]').forEach((b) => { b.disabled = !n; });
  }

  ta.addEventListener('compositionstart', () => {
    clearTimeout(timer); // 20초 한도는 그대로 간다
    timer = 0;
    let done;
    composing = { promise: new Promise((r) => { done = r; }) };
    composing.done = done;
  });
  const composeEnd = () => { if (composing) { composing.done(); composing = null; edited(); } };
  ta.addEventListener('compositionend', composeEnd);
  ta.addEventListener('blur', composeEnd);
  function edited() {
    // 글이 달라졌으니 글 때문에 거절된 것은 다시 보내 본다.
    if (['too_big', 'empty'].includes(S.fail)) S.halt = false;
    plan(true);
  }
  ta.addEventListener('input', (e) => {
    noteText(/^delete/.test(e.inputType));
    fresh = null;
    sel = { s: ta.selectionStart, e: ta.selectionEnd };
    paint();
    counts();
    picked();
    edited();
  });
  /** 브라우저는 선택이 바뀐 것을 조금 늦게 알린다 — 고르자마자 누른 단축키는 직접 읽는다. */
  function readSel() {
    if (document.activeElement !== ta || stageNow) return;
    const now = { s: ta.selectionStart, e: ta.selectionEnd };
    if (now.s === sel.s && now.e === sel.e) return;
    fresh = null;
    sel = now;
    paint();
    picked();
  }
  document.addEventListener('selectionchange', readSel);
  /** 원고로 돌아가 그 자리를 다시 고른다. */
  function backTo(s, e) {
    [s, e] = [s, e].map((i) => Math.min(i, ta.value.length)); // 그사이 더 짧은 글을 불러왔을 수 있다
    ta.focus({ preventScroll: true });
    ta.setSelectionRange(s, e);
    sel = { s, e };
    paint();
    picked();
    reveal(s);
  }

  // ── 낱말 차이 ───────────────────────────────────────────────────
  /** 가장 긴 공통 부분 수열 → [부호, 조각]. 표가 너무 커지면 null. */
  function lcs(a, b) {
    let head = 0, tail = 0;
    while (head < a.length && head < b.length && a[head] === b[head]) head++;
    while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
    const x = a.slice(head, a.length - tail), y = b.slice(head, b.length - tail), w = y.length + 1;
    if (x.length * y.length > 4e6) return null;
    const len = new Uint16Array((x.length + 1) * w);
    for (let i = x.length - 1; i >= 0; i--) for (let j = y.length - 1; j >= 0; j--)
      len[i * w + j] = x[i] === y[j] ? len[(i + 1) * w + j + 1] + 1 : Math.max(len[(i + 1) * w + j], len[i * w + j + 1]);
    const out = a.slice(0, head).map((s) => ['=', s]);
    let i = 0, j = 0;
    while (i < x.length || j < y.length) {
      if (i < x.length && j < y.length && x[i] === y[j]) { out.push(['=', x[i++]]); j++; }
      else if (i < x.length && (j >= y.length || len[(i + 1) * w + j] >= len[i * w + j + 1])) out.push(['-', x[i++]]);
      else out.push(['+', y[j++]]);
    }
    return out.concat(a.slice(a.length - tail).map((s) => ['=', s]));
  }
  const tokens = (s) => s.match(/\s+|\S+/g) || [];
  /** 바뀐 낱말 사이의 빈칸은 묶고, 바깥 빈칸은 칠하지 않는다. */
  function runs(ops) {
    const out = [];
    let del = '', add = '', gap = '';
    const flushRun = () => { if (del || add) out.push({ del, add }); if (gap) out.push({ eq: gap }); del = add = gap = ''; };
    for (const [op, x] of ops) {
      if (op === '=' && (del || add) && !gap && /^[ \t]+$/.test(x)) { gap = x; continue; }
      if (op === '=') { flushRun(); out.push({ eq: x }); continue; }
      if (gap) { if (del) del += gap; if (add) add += gap; if (!del && op === '-') out.push({ eq: '' }); gap = ''; }
      if (op === '-') del += x; else add += x;
    }
    flushRun();
    return out;
  }
  function marked(tag, s) {
    const m = s.match(/^(\s*)([\s\S]*?)(\s*)$/);
    return m[2] ? [m[1], h(tag, null, m[2]), m[3]] : [s];
  }
  /** 두 글을 따로 — 왼쪽엔 빠진 말, 오른쪽엔 새 말을 칠한다. */
  function twoSides(a, b) {
    const ops = lcs(tokens(a), tokens(b));
    if (!ops) return [[a], [b]];
    const left = runs(ops.filter((o) => o[0] !== '+')), right = runs(ops.filter((o) => o[0] !== '-'));
    return [left.flatMap((r) => (r.eq !== undefined ? [r.eq] : marked('del', r.del))), right.flatMap((r) => (r.eq !== undefined ? [r.eq] : marked('ins', r.add)))];
  }
  /** 한 단으로 — 빠진 말 다음에 새 말. */
  function inline(a, b) {
    if (a === null) return [h('ins', null, b)];
    if (b === null) return [h('del', null, a)];
    const ops = lcs(tokens(a), tokens(b));
    if (!ops) return [h('del', null, a), '\n', h('ins', null, b)];
    return runs(ops).flatMap((r) => {
      if (r.eq !== undefined) return [r.eq];
      const del = r.del.trimEnd(), add = r.add.trimEnd();
      const tail = (r.add || r.del).slice((add || del).length);
      return [...(del ? marked('del', del) : []), del && add ? ' ' : '', ...(add ? marked('ins', add) : []), tail];
    });
  }
  /** 문단 부호 열 → 같은 문단은 {same}, 바뀐 곳은 앞에서부터 짝지은 {a, b}(없으면 null). */
  function pairUp(ops) {
    const rows = [];
    for (let i = 0; i < ops.length;) {
      if (ops[i][0] === '=') { rows.push({ same: ops[i++][1] }); continue; }
      const a = [], b = [];
      for (; i < ops.length && ops[i][0] !== '='; i++) (ops[i][0] === '-' ? a : b).push(ops[i][1]);
      for (let k = 0; k < Math.max(a.length, b.length); k++) rows.push({ a: a[k] ?? null, b: b[k] ?? null });
    }
    return rows;
  }

  // ── 원고 자리에 펴는 화면(AI 비교·버전 비교·충돌) ────────────────
  let scrollBack = 0;
  function openStage(next) {
    closeToast();
    if (!stageNow) scrollBack = main.scrollTop;
    stageNow = next;
    app.classList.add('cmp-on');
    if (phone.matches || next.kind === 'conflict') setPanel(null, true);
    id('edit').hidden = true;
    stage.hidden = false;
  }
  function closeStage() {
    if (!stageNow) return;
    stageNow.abort?.abort();
    stageNow = null;
    app.classList.remove('cmp-on');
    stage.hidden = true;
    stage.replaceChildren();
    id('edit').hidden = false;
    main.scrollTop = scrollBack;
    paint();
  }
  function dismiss() {
    const c = stageNow;
    if (!c) return;
    closeStage();
    if (c.kind === 'ai') backTo(c.s, c.e);
    else if (c.kind === 'conflict') $('button', id('save')).focus();
    else ($(`.sw-cmp[data-rev="${c.rev}"]`) || ta).focus();
  }
  const srTitle = () => h('h1', { class: 'sw-sr' }, $('.sw-head h1').textContent);

  // ── AI 제안 ─────────────────────────────────────────────────────
  const TONES = ['tone_cool', 'tone_calm', 'tone_light'];
  let tone = TONES[0];
  /** 서로게이트 쌍의 가운데서 자르지 않는다. */
  const lastPart = (s, n) => s.slice(-n).replace(/^[\udc00-\udfff]/, '');
  const firstPart = (s, n) => s.slice(0, n).replace(/[\ud800-\udbff]$/, '');

  async function openAi(tool) {
    if (stageNow) return;
    if (S.conflict) { flush(true); return; }
    await composed();
    if (tool !== 'continue' && sel.e === sel.s) return;
    const s = tool === 'continue' ? sel.e : sel.s;
    const c = { kind: 'ai', tool, s, e: sel.e, a: ta.value.slice(s, sel.e), step: 'estimate', noImpact: keep.checked };
    openStage(c);
    drawAi();
    const el = id('cmp');
    main.scrollTop = Math.max(0, el.offsetTop - (phone.matches ? 40 : 150));
    el.focus({ preventScroll: true });
    estimate(c);
  }
  function asking(c) {
    const v = ta.value;
    return {
      mode: c.tool, selection: c.a, before: lastPart(v.slice(0, c.s), 1200), after: firstPart(v.slice(c.e), 1200),
      directive: c.tool === 'continue' ? id('dir').value : c.tool === 'tone' ? t(tone) : '', base_version: S.base,
    };
  }
  const aiError = (c, code) => {
    Object.assign(c, { step: 'error', error: code === 'net' ? t('request_fail') : texts['e.' + code] || t('request_fail'), stale: code === 'conflict' });
    drawAi();
    id('cmp').focus({ preventScroll: true });
  };
  async function estimate(c) {
    c.step = 'estimate';
    drawAi();
    const r = await post('/assist', { ...asking(c), estimate: '1' });
    if (stageNow !== c) return;
    if (!r.estimate) return aiError(c, r.error);
    Object.assign(c, { step: 'ready', est: r.estimate, omitted: r.omitted });
    drawAi();
    id('go').focus({ preventScroll: true });
    say($('.est', stage).textContent);
  }
  /** 지금 글을 확정한 다음 부른다 — 제안이 어느 판의 글에서 나왔는지 분명해야 넣을 수 있다. */
  async function generate(c) {
    c.step = 'run';
    c.abort = new AbortController();
    drawAi();
    id('cmp').focus({ preventScroll: true });
    if (!same(ta.value, S.body) || S.draft) {
      const code = await confirmBody({ noImpact: c.noImpact });
      if (stageNow !== c) return;
      if (code === 'cancel') { c.step = 'ready'; drawAi(); id('go').focus({ preventScroll: true }); return; }
      if (code !== 'ok') return aiError(c, code);
    }
    c.base = S.base;
    const r = await post('/assist', asking(c), c.abort.signal);
    if (stageNow !== c) return;
    if (!r.text) return aiError(c, r.error);
    Object.assign(c, { step: 'done', text: r.text, omitted: r.omitted });
    drawAi();
    id('ok').focus({ preventScroll: true });
    say(t(c.tool === 'continue' ? 'continued' : 'result') + ' ' + fmt(chars(r.text.trim())) + t('chars'));
  }
  async function applyAi(c) {
    const old = ta.value;
    if (c.step !== 'done') return;
    if (S.base !== c.base || old.slice(c.s, c.e) !== c.a) return aiChanged(c);
    // 문단 첫머리에 이어 쓴 글을 넣으면 뒤 문단과 붙는다.
    const gap = c.tool === 'continue' && /\n$/.test(old.slice(0, c.s)) && /^[^\n]/.test(old.slice(c.e)) ? '\n\n' : '';
    c.step = 'apply';
    drawAi();
    // 거절될 글은 보내지 않는다 — 서버는 거절한 글을 버전에 남긴다.
    const now = await latest().catch(() => ({}));
    if (stageNow !== c) return;
    if (now.doc && now.version !== c.base) return aiChanged(c);
    const prev = $('[data-current]', id('vers'))?.dataset.rev;
    const code = await confirmBody({ text: old.slice(0, c.s) + c.text + gap + old.slice(c.e), seen: old, origin: 'ai', noImpact: c.noImpact });
    // 닫고 새로 쓴 글이 있다 — 그 글을 두고, 넣은 결과는 버전에서 찾게 한다.
    if (code === 'typed') { toast(t('applied_aside')); return; }
    if (code === 'ok') {
      const at = { s: c.s, e: c.s + c.text.length };
      if (stageNow === c) closeStage();
      replaceText(ta.value, ta.value, at);
      reveal(at.s);
      ta.focus({ preventScroll: true });
      toast(t('applied', { m: t('m.' + c.tool) }), prev && { label: t('undo'), fn: () => revert(prev) });
      return;
    }
    if (stageNow !== c) return;
    if (code === 'conflict' || code === 'changed') return aiChanged(c);
    c.step = 'done';
    c.warn = code === 'cancel' ? null : texts['e.' + code] || t('request_fail');
    drawAi();
    id('ok').focus({ preventScroll: true });
  }
  function aiChanged(c) {
    Object.assign(c, { step: 'done', stale: true, warn: t('changed') });
    drawAi();
    id('cmp').focus({ preventScroll: true });
    say(c.warn);
  }

  function omittedLine(o) {
    const parts = o ? [['om_canon', o.canon], ['om_summaries', o.summaries], ['om_stale', o.stale_summaries], ['om_relations', o.relations], ['om_events', o.events]].filter((x) => x[1]).map(([k, n]) => t(k, { n: fmt(n) })) : [];
    return parts.length ? h('p', { class: 'muted est' }, t('omitted', { x: parts.join(', ') })) : null;
  }
  function drawAi() {
    const c = stageNow, v = ta.value, cont = c.tool === 'continue', name = t('m.' + c.tool), busy = ['estimate', 'run', 'apply'].includes(c.step);
    const wait = (msg) => h('p', { class: 'wait' }, h('span', { class: 'sw-spin' }), msg);
    const before = cont ? v.slice(0, c.s).trimEnd().split('\n\n').slice(-2).join('\n\n') : c.a;
    const [left, right] = c.text && !cont ? twoSides(c.a, c.text) : [[before], [c.text || '']];
    let out;
    if (c.text) out = [h('div', { class: 'tx' }, right), c.warn && h('p', { class: 'err' }, c.warn), omittedLine(c.omitted)];
    else if (c.step === 'estimate') out = wait(t('estimating'));
    else if (c.step === 'run') out = [wait(t('running')), h('p', { class: 'muted est' }, t('cost_note'))];
    else if (c.step === 'error') out = h('p', { class: 'err' }, c.error);
    else out = [
      h('div', { class: 'est' }, h('p', null, t('est_in', { a: fmt(c.est.in_low), b: fmt(c.est.in_high) })), c.est.out_high && h('p', null, t('est_out', { n: fmt(c.est.out_high) })),
        h('p', null, t('est_calls', { n: c.est.calls })), h('p', { class: 'muted' }, t('est_note')),
        !same(v, S.body) && h('p', null, t('will_confirm')), c.est.may_exceed_output && h('p', { class: 'err' }, t('may_exceed'))),
      omittedLine(c.omitted),
    ];
    const count = (s) => h('small', null, fmt(chars(s)) + t('chars'));
    const main1 = c.text
      ? h('button', { type: 'button', class: 'btn btn-primary', id: 'sw-ok', disabled: busy || c.stale, onclick: () => applyAi(c) }, t('apply'))
      : h('button', { type: 'button', class: 'btn btn-primary', id: 'sw-go', disabled: c.step !== 'ready', onclick: () => generate(c) }, t('run'));
    const foot = h('div', { class: 'sw-cf' }, h('span', { class: 'nm', 'aria-hidden': 'true' }, name), main1,
      h('button', { type: 'button', class: 'btn', onclick: dismiss }, t(c.text ? 'discard' : 'close')),
      c.stale && h('button', { type: 'button', class: 'btn', onclick: load }, t('load')),
      (c.text || c.step === 'error') && !c.stale && h('button', { type: 'button', class: 'btn', disabled: busy, onclick: () => { Object.assign(c, { text: '', warn: null }); c.est ? generate(c) : estimate(c); } }, t('again')),
      h('label', { class: 'sw-keep' }, h('input', { type: 'checkbox', id: 'sw-keep-ai', disabled: busy, onchange: (e) => { c.noImpact = e.target.checked; } }), t('keep')),
      c.tool === 'tone' && h('fieldset', { class: 'sw-tones', disabled: busy }, h('legend', { class: 'sw-sr' }, t('tone_label')),
        TONES.map((k) => h('label', null, h('input', { type: 'radio', name: 'sw-tone', value: k, checked: k === tone, onchange: () => { tone = k; if (c.text) { c.text = ''; estimate(c); } } }), h('span', null, t(k))))));
    $('#sw-keep-ai', foot).checked = c.noImpact;
    const y = main.scrollTop;
    stage.replaceChildren(srTitle(), h('div', { class: 'sw-reading' }, v.slice(0, c.s).trimEnd()),
      h('section', { class: 'sw-card', id: 'sw-cmp', tabindex: '-1', 'aria-label': name, 'aria-busy': busy ? 'true' : 'false' }, h('h2', { class: 'sw-sr' }, name),
        h('div', { class: 'sw-cols' }, h('div', { class: 'col' }, h('h3', null, t(cont ? 'before_caret' : 'original'), ' ', !cont && count(c.a.trim())), h('div', { class: 'tx' }, left)),
          h('div', { class: 'col' }, h('h3', null, t(cont ? 'continued' : 'result'), ' ', c.text && count(c.text.trim())), out)), foot),
      h('div', { class: 'sw-reading after' }, v.slice(c.e).trimStart()));
    main.scrollTop = y;
  }

  // ── 버전 비교·되돌리기 ──────────────────────────────────────────
  async function openVersion(rev) {
    if (stageNow) closeStage();
    if (S.conflict) { flush(true); return; }
    if (!(await flush())) { if (!S.conflict) blocked(); return; }
    let d;
    try {
      const r = await fetch(`${app.dataset.url}/revision/${rev}/diff?with=draft`, { headers: { Accept: 'application/json', 'X-Requested-With': 'fetch' } });
      d = await r.json();
      if (!r.ok) throw new Error(d.error);
    } catch (e) { toast(t('request_fail')); return; }
    const li = $(`#sw-vers li[data-rev="${rev}"]`);
    openStage({ kind: 'ver', rev });
    const go = h('button', { type: 'button', class: 'btn', disabled: !d.changed }, t('next'));
    const head = h('div', { class: 'sw-red', id: 'sw-cmp', tabindex: '-1', role: 'region', 'aria-label': t('compare') },
      h('div', null, h('h2', null, $('.t', li).textContent + ' · ' + $('time', li).textContent),
        h('p', null, d.too_large ? t('too_large') : d.changed ? [t('changed_n', { n: fmt(d.changed) }), ' · ', h('del', null, t('only_old')), ' ', h('ins', null, t('only_now'))] : t('no_change'))),
      h('div', { class: 'g' }, h('button', { type: 'button', class: 'btn btn-primary', disabled: !d.too_large && !d.changed, onclick: () => revert(rev) }, t('revert')), !d.too_large && go,
        h('button', { type: 'button', class: 'btn', onclick: dismiss }, t('close'))));
    if (d.too_large) {
      const col = (k, s) => h('div', { class: 'col' }, h('h3', null, k), h('div', { class: 'tx' }, s));
      stage.replaceChildren(srTitle(), head, h('div', { class: 'sw-cols' }, col($('.t', li).textContent, d.old), col(t('now'), d.new)));
    } else {
      const op = { same: '=', del: '-', add: '+' };
      const rows = pairUp(d.parts.map((p) => [op[p.op], p.text]));
      stage.replaceChildren(srTitle(), head, h('div', { class: 'sw-text' }, rows.map((r) => (r.same !== undefined ? h('p', null, r.same) : h('p', { class: 'chg' }, inline(r.a, r.b))))));
    }
    let k = -1;
    const next = () => { const all = $$('.chg', stage); if (all.length) { k = (k + 1) % all.length; all[k].scrollIntoView({ block: 'center' }); } return all.length; };
    go.onclick = () => { const n = next(); say(`${k + 1}/${n}`); };
    main.scrollTop = 0;
    next();
    head.focus({ preventScroll: true });
  }

  /** 쓰던 초안까지 서버에 있어야 되돌린다 — 서버가 그 초안을 버전으로 남기고 번호를 준다. */
  async function revert(rev) {
    if (!(await flush())) { if (!S.conflict) blocked(); return; }
    const r = await serial(async () => {
      const text = ta.value, prev = $('[data-current]', id('vers'))?.dataset.rev;
      if (text !== S.sent) return { error: 'typed' };
      const done = await post('/revert/' + rev, { base_version: S.base });
      if (done.ok) {
        done.undo = done.draft_revision_id || prev;
        stored({ base: done.content_version, body: done.content, draft: 0, sent: done.content });
        replaceText(text, done.content);
        await refresh();
      }
      return done;
    });
    if (!r) return;
    if (r.ok) {
      closeStage();
      ta.focus({ preventScroll: true });
      toast(t('reverted'), r.undo && { label: t('undo_revert'), fn: () => revert(r.undo) });
    } else if (r.error === 'typed') revert(rev);
    else if (r.error === 'conflict') {
      closeStage();
      toast(t('revert_conflict'), { label: t('load'), sticky: true, fn: load });
    } else toast(r.error === 'busy' ? t('node_busy') : t('request_fail'));
  }

  // ── 충돌 ────────────────────────────────────────────────────────
  /**
   * 판이 어긋났다. 내 글(`text`)은 서버가 이미 갖고 있다 — 저장된 글과 나란히 보여 고르게 한다.
   * 고를 것이 없었으면 참.
   */
  async function meet(text) {
    let now;
    try { now = await latest(); } catch (e) { now = null; }
    if (!now?.doc) { failed(now ? 'auth' : 'net'); return false; }
    const d = now.draft, mine = (x) => same(x, S.sent) || S.lost.has(digest(x));
    // 서버에 내가 못 본 글이 없다(내 저장의 답을 잃었다) — 판만 맞추고 다시 저장한다.
    if ((now.version === S.base || mine(now.body)) && (!d || d.version === S.draft || mine(d.content))) {
      stored({ base: now.version, body: now.body, draft: d ? d.version : 0, sent: d ? d.content : now.body });
      swap(now.doc);
      return save();
    }
    if (ta.value !== text) {
      // 그사이 더 썼다 — 입력을 멈춰 두고 더 쓴 글까지 남긴 뒤에 연다.
      openStage({ kind: 'conflict' });
      stage.replaceChildren(srTitle(), h('p', { class: 'wait' }, h('span', { class: 'sw-spin' }), t('saving')));
      const done = await save(true);
      if (!S.conflict) { closeStage(); ta.focus({ preventScroll: true }); }
      return done;
    }
    // 저장된 쪽이 다른 탭의 초안이면 그것이 가장 새 글이다. 옛 판의 초안(내 것)은 견줄 글이 아니다.
    const theirs = d && d.base === now.version && d.version !== S.draft ? d.content : now.body;
    if (same(text, theirs)) {
      // 고를 것은 없지만, 화면에 보인 적 없는 옛 초안이 있으면 버전에 남기고 치운다.
      const r = d && !same(d.content, text) ? await put(now, text) : { ok: true, draft_version: d ? d.version : 0 };
      if (!r.ok) { failed(r.error); return false; }
      closeStage();
      stored({ base: now.version, body: now.body, draft: r.draft_version, sent: text });
      swap(now.doc);
      return !dirty();
    }
    closeStage();
    stored({ conflict: true, sent: S.sent, at: S.at });
    openStage({ kind: 'conflict' });
    drawConflict(now, text, theirs);
    return false;
  }
  /** `now` 를 본 뒤 고른 글을 서버에 둔다. 덮이는 초안은 버전에 남긴다(keep_replaced). */
  async function put(now, text) {
    const d = now.draft ? now.draft.version : 0, asBody = same(text, now.body);
    if (asBody && !d) return { ok: true, draft_version: 0 };
    const r = await post('/draft', { content: text, base_version: now.version, draft_version: d, keep_replaced: '1' });
    return r.draft_version && asBody ? post('/draft/discard', { draft_version: r.draft_version }) : r;
  }
  function drawConflict(now, mine, theirs) {
    const ops = lcs(mine.trim().split('\n\n'), theirs.trim().split('\n\n'));
    // 너무 길어 문단을 짝지을 수 없으면 글 전체를 한 쌍으로 고른다.
    const rows = ops ? pairUp(ops) : [{ a: mine.trim(), b: theirs.trim() }];
    const body = h('div', { class: 'sw-merge' });
    let kept = [], n = 0;
    const flushSame = () => { if (kept.length) body.append(h('details', { class: 'same' }, h('summary', null, t('cf_same', { n: fmt(kept.length) })), h('div', null, kept.join('\n\n')))); kept = []; };
    for (const r of rows) {
      if (r.same !== undefined) { kept.push(r.same); continue; }
      flushSame();
      const [a, b] = twoSides(r.a ?? '', r.b ?? '');
      const opt = (side1, name, text, nodes) => {
        const input = h('input', { type: 'radio', name: 'sw-d' + n, value: side1 });
        input.checked = side1 === 'a';
        r[side1 + 'Input'] = input;
        return h('label', { class: 'opt' }, h('b', null, t(name)), input, h('span', { class: 'tx' }, text === null ? t('cf_none') : nodes));
      };
      body.append(h('fieldset', { class: 'pair' }, h('legend', { class: 'sw-sr' }, t('cf_pair', { n: n + 1 })), opt('a', 'cf_mine', r.a, a), opt('b', 'cf_theirs', r.b, b)));
      n++;
    }
    flushSame();
    const all = (x) => () => rows.forEach((r) => { if (r[x + 'Input']) r[x + 'Input'].checked = true; });
    const btn = (k, fn, cls = '') => h('button', { type: 'button', class: 'btn ' + cls, onclick: fn }, t(k));
    const done = btn('cf_save', async () => {
      done.disabled = true;
      const text = rows.map((r) => (r.same !== undefined ? r.same : r.aInput.checked ? r.a : r.b)).filter((x) => x !== null).join('\n\n');
      await resolve(now, mine, text);
      done.disabled = false;
    }, 'btn-primary');
    const head = h('div', { class: 'sw-red cf', id: 'sw-cmp', tabindex: '-1', role: 'region', 'aria-label': t('cf_title') },
      h('div', null, h('h2', null, t('cf_title')), h('p', null, t('cf_note', { n: fmt(n) }))),
      h('div', { class: 'g' }, btn('cf_later', dismiss), btn('cf_all_mine', all('a')), btn('cf_all_theirs', all('b')), done));
    stage.replaceChildren(srTitle(), head, body);
    main.scrollTop = 0;
    head.focus({ preventScroll: true });
    say(t('cf_title') + '. ' + t('cf_note', { n: fmt(n) }));
  }
  /** 고른 글을 지금 판 위에 임시 저장한다. 그사이 또 바뀌었으면 다시 충돌이다. */
  function resolve(now, mine, text) {
    return serial(async () => {
      if (!text.trim()) { toast(t('empty')); return; }
      const r = await put(now, text);
      if (r.ok && ta.value !== mine) await save(true); // 닫고 더 썼다 — 고른 글을 덮지 않고 다시 견준다
      else if (r.ok) {
        stored({ base: now.version, body: now.body, draft: r.draft_version, sent: text, keep: 0 });
        closeStage();
        replaceText(mine, text);
        await refresh();
        ta.focus({ preventScroll: true });
        toast(t('cf_done'));
      } else if (r.error === 'conflict') {
        S.lost.clear();
        replaceText(mine, text);
        await meet(text);
      } else toast(texts['e.' + r.error] || t('request_fail'));
    });
  }

  // ── 다른 동작 앞에서 글 지키기 ──────────────────────────────────
  let acting = false;
  async function once(fn) {
    if (acting) return;
    acting = true;
    try { await fn(); } finally { acting = false; }
  }
  /**
   * 이 화면을 떠난다. 저장한 글과 화면이 달라지지 않게 입력을 멈추고, 먼저 시작한 쓰기를 기다린다.
   * 늦어지면 저절로 풀지 않고 묻는다 — 풀어 준 뒤에 이동이 끝나면 그사이 친 글이 사라진다.
   */
  async function leave(go) {
    const text = ta.value;
    S.leaving = true;
    ta.readOnly = true;
    await chain;
    if (ta.value !== text || S.conflict) { stay(); plan(); return; }
    setTimeout(() => { if (S.leaving) toast(t('leaving_slow'), { label: t('keep_writing'), sticky: true, fn: () => { stop(); stay(); ta.focus({ preventScroll: true }); } }); }, 5000);
    go();
  }
  function stay() { S.leaving = false; ta.readOnly = false; }

  /** 저장하지 못해 하려던 일을 멈췄다. */
  const blocked = () => !S.leaving && toast(S.conflict ? t('leave_conflict') : erased() ? t('empty_hint') : S.fail && S.fail !== 'net' ? why() : t('not_saved'));
  /** 확정하지 못한 까닭. 이미 다른 곳에 보인 것은 다시 말하지 않는다. */
  function refused(code) {
    if (code === 'typed') toast(t('typed'));
    else if (!['cancel', 'conflict', 'busy'].includes(code)) blocked();
  }
  form.addEventListener('submit', (e) => {
    e.preventDefault();
    once(async () => {
      const code = await confirmBody();
      if (code === 'ok') { toast(t('confirmed')); ta.focus({ preventScroll: true }); }
      else if (code === 'typed') toast(t('confirmed'));
      else if (code === 'blank') toast(t('blank'));
      else refused(code);
    });
  });
  app.addEventListener('submit', (e) => {
    const f = e.target.closest('form.sw-act');
    if (!f) return;
    e.preventDefault();
    once(async () => {
      if (f.dataset.confirm && !confirm(f.dataset.confirm)) return;
      // 비우려고 글을 다 지웠다 — 빈 글은 확정할 수 없으니 초안만 버전에 남기고 비운다.
      const erased = f.action.endsWith('/clear') && blank() && !S.conflict;
      const code = erased ? await serial(erase) : await confirmBody();
      if (code === 'ok' || code === 'blank') await leave(() => f.submit());
      else refused(code);
    });
  });
  async function erase() {
    if (!blank()) return 'typed';
    const text = ta.value, r = S.draft ? await drop() : { ok: true };
    if (r.error === 'conflict') { await meet(text); return 'conflict'; }
    if (!r.ok) return r.error;
    Object.assign(S, { draft: 0, sent: S.body });
    return blank() ? 'ok' : 'typed';
  }
  app.addEventListener('click', (e) => {
    const a = e.target.closest('a[href]');
    if (!a || e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    if (a.matches('.sw-cmp')) { e.preventDefault(); openVersion(a.dataset.rev); return; }
    e.preventDefault();
    once(async () => {
      if (await flush()) await leave(() => { location.href = a.href; });
      else blocked();
    });
  });
  const unsaved = () => dirty() || S.conflict;
  addEventListener('beforeunload', (e) => { if (!S.leaving && unsaved()) e.preventDefault(); });
  addEventListener('pageshow', (e) => { if (e.persisted) { stay(); look(); } });
  /** 다시 이어졌거나, 다른 탭에서 다시 로그인하고 돌아왔다 — 멈춘 저장을 푼다. 지금 빈 화면이라도 다음 글부터 저장된다. */
  function resume() {
    S.back = true;
    if (!S.fail) return;
    S.halt = false;
    plan(); // 조합 중이면 flush 는 기다린다 — 20초 한도를 먼저 건다
    flush();
  }
  addEventListener('online', resume);
  addEventListener('focus', resume);

  $('button', id('save')).onclick = () => {
    const kind = mode();
    if (kind === 'fail') resume();
    else if (kind === 'conflict') { if (!stageNow) flush(true); }
    else if (kind === 'empty') { if (S.leaving) return; S.keep++; S.early ||= S.unsure || S.sending; replaceText(ta.value, S.last); plan(); ta.focus(); }
    else { frame.openTools(); setPanel('ver'); id('confirm').focus(); }
  };

  // ── 다른 곳에서 바뀐 것 ─────────────────────────────────────────
  // 본문을 보내지 않는 가벼운 목록이라 되묻는다. AI 가 쓰는 동안은 자주, 아니면 뜸하게.
  let lookTimer = 0, told = 0;
  async function look() {
    clearTimeout(lookTimer);
    let working = false;
    if (!document.hidden) {
      try {
        const base = S.base, r = await fetch(app.dataset.statusUrl, { headers: { Accept: 'application/json', 'X-Requested-With': 'fetch' } });
        const rows = await r.json();
        for (const n of rows) {
          working = working || n.status === 'generating' || n.status === 'reviewing';
          const s = $(`#sw-eps a[data-id="${n.id}"] .s`);
          if (s && s.dataset.s !== n.status) { s.dataset.s = n.status; s.textContent = t('s.' + n.status); }
        }
        const n = id('n');
        if (n) n.textContent = n.dataset.t.replace('{n}', rows.filter((x) => ['drafted', 'reviewed', 'approved'].includes(x.status)).length).replace('{m}', rows.length);
        const me = rows.find((n) => String(n.id) === app.dataset.node);
        if (me && !writing && S.base === base) {
          if (me.status !== app.dataset.status) await refresh();
          if (me.content_version !== base && !S.conflict && told !== me.content_version) {
            told = me.content_version;
            // 쓰던 글이 없으면 묻고 불러오고, 있으면 충돌 화면에서 고르게 한다. 저절로 바꾸지 않는다.
            if (same(ta.value, S.body)) toast(t('new_version'), { label: t('load'), sticky: true, fn: load });
            else flush(true);
          }
        }
      } catch (e) { /* 다음 차례에 다시 본다 */ }
    }
    lookTimer = setTimeout(look, working ? 4000 : 15000);
  }
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) { resume(); look(); }
    else if (unsaved()) hurry();
  });

  // ── 옆 패널 ───────────────────────────────────────────
  const TAB = 'ondol.studio.tab';
  const tabs = $$('[role=tab]', app);
  let panel = null;
  function setPanel(p, passing) {
    panel = p;
    keepLine(() => {
      if (p) side.dataset.open = p; else delete side.dataset.open;
      frame.sync();
    });
    tabs.forEach((b) => {
      const on = b.dataset.p === p;
      b.setAttribute('aria-selected', on);
      b.tabIndex = on || (!p && b === tabs[0]) ? 0 : -1;
      if (on) id('ph').textContent = b.textContent.trim();
    });
    if (!passing) try { localStorage.setItem(TAB, p || ''); } catch (e) { /* 저장소가 막힌 브라우저 */ }
  }
  frame.closePanel = () => setPanel(null);
  tabs.forEach((b, i) => {
    b.onclick = () => setPanel(b.dataset.p === panel ? null : b.dataset.p);
    b.onkeydown = (e) => {
      const k = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!k) return;
      e.preventDefault();
      const n = tabs[(i + k + tabs.length) % tabs.length];
      setPanel(n.dataset.p);
      n.focus();
    };
  });
  function shut() { const b = id('t-' + panel); setPanel(null); b.focus(); }
  id('shut').onclick = shut;

  // 좁은 화면에는 위 막대에 자리가 없어 확정·승인을 버전 패널로 옮긴다.
  function layout() {
    if (phone.matches) id('acts-slot').append(id('acts'));
    else $('.sw-top').insertBefore(id('acts'), $('[data-fold=tools]').parentElement);
    render();
    paint();
  }
  phone.addEventListener('change', layout);

  // ── 단추·단축키 ─────────────────────────────────────────────────
  $$('[data-tool]').forEach((b) => {
    b.onmousedown = (e) => e.preventDefault(); // 고른 글이 풀리지 않게
    b.onclick = () => openAi(b.dataset.tool);
  });
  float.addEventListener('keydown', (e) => {
    const k = { ArrowRight: 1, ArrowLeft: -1 }[e.key], all = $$('button', float);
    if (k) { e.preventDefault(); all[(all.indexOf(document.activeElement) + k + all.length) % all.length].focus(); }
    if (e.key === 'Escape') { e.stopPropagation(); ta.focus({ preventScroll: true }); }
  });
  document.addEventListener('keydown', (e) => {
    if (e.isComposing) return;
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === 's') { e.preventDefault(); flush(); }
    else if (mod && e.key === 'Enter' && !stageNow) {
      e.preventDefault();
      readSel();
      if (!float.hidden) $('button', float).focus();
      else { frame.openTools(); setPanel('ai'); id('dir').focus(); }
    } else if (e.key === 'Escape') {
      if (stageNow) dismiss();
      else if (panel && side.checkVisibility()) shut(); // 접혀 안 보이는 도구 칸은 그대로 둔다
    }
  });

  // ── 시작 ────────────────────────────────────────────────────────
  stampTimes();
  counts();
  picked();
  layout();
  // 휴대폰의 패널은 원고를 덮으므로 저절로 열지 않는다.
  let last = null;
  try { last = localStorage.getItem(TAB); } catch (e) { /* 저장소가 막힌 브라우저 */ }
  if (!phone.matches && tabs.some((b) => b.dataset.p === last)) setPanel(last);
  let width = 0;
  new ResizeObserver(() => { if (!stageNow && main.clientWidth !== width) { width = main.clientWidth; paint(); } }).observe(main);
  document.fonts?.ready.then(() => { if (!stageNow) paint(); });
  // 초안을 쓴 뒤 본문이 바뀌었다 — 충돌 화면으로.
  if (S.base !== num(app.dataset.version)) flush(true);
  else if (dirty()) { noteText(false); plan(true); } // 스크립트가 오기 전에 쓴 글
  lookTimer = setTimeout(look, 4000);
})();
