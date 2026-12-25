/* 작업대 (D-330). 화면은 서버가 그린다. 여기서는 저장을 이동 없이 하고 결과를 알린다. */
(() => {
  const root = document.querySelector('.dk');
  const toast = document.getElementById('dk-toast');
  let timer;
  function say(text, bad) {
    clearTimeout(timer);
    toast.classList.toggle('bad', !!bad);
    toast.textContent = text;
    if (!bad) timer = setTimeout(() => { toast.textContent = ''; }, 4000);
  }

  const send = (form, data) => fetch(form.action, {
    method: 'POST',
    headers: { 'x-requested-with': 'fetch', accept: 'application/json' },
    body: new URLSearchParams({ csrf_token: root.dataset.csrf, ...data }),
  });
  /** 서버가 그린 화면을 가져온다. 로그인이 풀렸으면 다른 화면이 오므로 받지 않는다. */
  async function load(url) {
    const res = await fetch(url);
    if (res.redirected || !res.ok) throw new Error('lost');
    return new DOMParser().parseFromString(await res.text(), 'text/html');
  }
  /** 가져온 화면의 같은 자리로 바꾼다. */
  const swap = (id, page) => document.getElementById(id).replaceWith(document.adoptNode(page.getElementById(id)));

  /** 저장하고 까닭을 돌려준다: 'ok' | 'bad'(값이 틀림) | 'lost'(로그인이 풀림·책이나 회차가 없음) | 'fail'. */
  async function save(form, data) {
    try {
      const res = await send(form, data);
      // 로그인이 풀리거나 남의 책이 되면 서버는 다른 화면으로 보낸다 — 200 이어도 저장된 것이 아니다.
      if (res.redirected || res.status === 403 || res.status === 404) return 'lost';
      if (res.status === 400) return 'bad';
      return res.ok && (await res.json()).ok ? 'ok' : 'fail';
    } catch {
      return 'fail';
    }
  }

  // ── 회차 상태 ──
  const stageText = document.getElementById('dk-text')?.dataset.stage;
  for (const select of document.querySelectorAll('.dk-ep select')) {
    let kept = select.value; // 서버에 있는 값
    let queue = Promise.resolve();
    select.addEventListener('change', () => {
      const wanted = select.value;
      // 빨리 여러 번 바꿔도 고른 순서대로 저장한다.
      queue = queue.then(async () => {
        const result = await save(select.form, { stage: wanted });
        if (result === 'ok') {
          kept = wanted;
          const label = [...select.options].find((o) => o.value === wanted).text;
          if (select.value === wanted) say(stageText.replace('{n}', select.dataset.no).replace('{s}', label));
          return;
        }
        if (select.value === wanted) select.value = kept;
        say(result === 'lost' ? root.dataset.lost : root.dataset.fail, true);
      });
    });
  }

  // ── 하루 목표 ──
  if (document.getElementById('dk-goal')) goal();
  function goal() {
    const dialog = document.getElementById('dk-goal');
    const form = document.getElementById('dk-goal-form');
    const input = document.getElementById('dk-goal-n');
    const error = document.getElementById('dk-goal-err');
    const button = form.querySelector('.btn');
    form.noValidate = true;
    function open() {
      error.textContent = '';
      dialog.showModal();
      input.focus();
      input.select();
    }
    document.addEventListener('click', (e) => {
      if (e.target.id !== 'dk-goal-open' || e.ctrlKey || e.metaKey || e.shiftKey) return;
      e.preventDefault();
      open();
    });
    dialog.addEventListener('close', () => document.getElementById('dk-goal-open')?.focus());
    // 주소에 ?goal 이 붙어 열린 화면
    if (dialog.open) {
      dialog.close();
      open();
    }
    let saving = false;
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      if (saving) return;
      const chars = Number(input.value);
      if (!Number.isInteger(chars) || chars < 1 || chars > Number(form.dataset.max)) {
        error.textContent = error.dataset.range;
        input.focus();
        return;
      }
      error.textContent = '';
      saving = true;
      button.setAttribute('aria-disabled', 'true');
      const result = await save(form, { chars: String(chars) });
      saving = false;
      button.removeAttribute('aria-disabled');
      if (result !== 'ok') {
        error.textContent = { bad: error.dataset.range, lost: root.dataset.lost, fail: root.dataset.fail }[result];
        input.focus();
        return;
      }
      // 숫자와 문장은 서버가 만든 것을 그대로 가져온다.
      try {
        swap('dk-day', await load(location.pathname));
      } catch {
        location.assign(location.pathname);
        return;
      }
      dialog.close();
      say(form.dataset.done);
    });
  }

  // ── 예약 공개 ──
  if (document.getElementById('dk-rel-box')) release();
  function release() {
    const box = document.getElementById('dk-rel-box');
    let opener = null;
    let asked = 0; // 늦게 온 답이 나중에 고른 것을 덮지 않게 한다.
    let saving = false;
    const $ = (id) => document.getElementById(id);

    async function open(href, from) {
      const mine = ++asked;
      let page;
      try {
        page = await load(href);
      } catch {
        location.assign(href);
        return;
      }
      if (mine !== asked) return;
      opener = from;
      box.replaceChildren(document.adoptNode(page.getElementById('dk-rel')));
      show();
    }
    function show() {
      const dialog = $('dk-rel');
      dialog.removeAttribute('open');
      dialog.addEventListener('close', () => {
        asked++;
        box.replaceChildren();
        (opener?.isConnected ? opener : $('dk-rel-open')).focus();
      });
      dialog.showModal();
      const form = $('dk-rel-form');
      if (!form) return;
      form.noValidate = true;
      $('dk-rel-node').focus();
      usable();
      let wait;
      const again = (ms) => { clearTimeout(wait); $('dk-rel-save').disabled = true; asked++; wait = setTimeout(check, ms); };
      $('dk-rel-node').addEventListener('change', () => again(0));
      $('dk-rel-at').addEventListener('input', () => again(250));
      form.addEventListener('submit', (e) => { e.preventDefault(); clearTimeout(wait); reserve(form); });
      listen();
    }
    const listen = () => $('dk-rel-cancel')?.addEventListener('submit', (e) => { e.preventDefault(); finish(e.target, {}, location.href); });
    /** 거절될 때를 적어 둔 채로는 누를 수 없다. */
    const usable = () => { $('dk-rel-save').disabled = !!$('dk-rel-note').querySelector('.dk-err'); };
    const chosen = () => ({ node: $('dk-rel-node').value, at: $('dk-rel-at').value });

    /** 고른 회차와 때로 무슨 일이 일어나는지 서버에 다시 묻는다. */
    async function check() {
      const mine = ++asked;
      try {
        const page = await load(`${location.pathname}?${new URLSearchParams({ reserve: '1', ...chosen() })}`);
        if (mine !== asked || !$('dk-rel')) return;
        $('dk-rel-note').replaceChildren(...page.getElementById('dk-rel-note').childNodes);
        $('dk-rel-h').textContent = page.getElementById('dk-rel-h').textContent;
        $('dk-rel-save').textContent = page.getElementById('dk-rel-save').textContent;
        swap('dk-rel-old', page);
        listen();
        usable();
      } catch {
        if (mine === asked && $('dk-rel')) $('dk-rel-save').disabled = false; // 확인은 저장할 때 서버가 다시 한다.
      }
    }
    function refuse(text) {
      const p = document.createElement('p');
      p.className = 'dk-err';
      p.textContent = text;
      $('dk-rel-note').replaceChildren(p);
    }
    function reserve(form) {
      const { node, at } = chosen();
      finish(form, { node, publish_at: at }, `${location.pathname}?month=${at.slice(0, 7)}`);
    }
    /** 보내고, 되면 일정표를 다시 그리고 알린다. 안 되면 패널에 까닭을 남긴다. */
    async function finish(form, data, after) {
      if (saving) return;
      saving = true;
      const mine = ++asked;
      let answer = null;
      let lost = false;
      try {
        const res = await send(form, data);
        lost = res.redirected || res.status === 403 || res.status === 404;
        if (!lost) answer = await res.json();
      } catch { /* 아래에서 알린다 */ }
      saving = false;
      if (!answer?.ok) {
        const text = answer?.error ?? (lost ? root.dataset.lost : root.dataset.fail);
        if (mine === asked && $('dk-rel')) refuse(text); else say(text, true);
        return;
      }
      try {
        const url = new URL(after, location.href);
        for (const k of ['reserve', 'node', 'at']) url.searchParams.delete(k);
        const page = await load(url);
        swap('dk-cal-body', page);
        swap('dk-rel-open', page);
        history.replaceState(null, '', url);
      } catch {
        location.assign(after);
        return;
      }
      $('dk-rel')?.close();
      say(answer.say);
    }

    document.addEventListener('click', (e) => {
      const link = e.target.closest('a[data-rel]');
      if (!link || e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
      e.preventDefault();
      open(link.href, link);
    });
    // 주소에 ?reserve 가 붙어 열린 화면
    if ($('dk-rel')) show();
  }

  // ── 가상 독자 ──
  if (document.getElementById('dk-rd-form')) reader();
  function reader() {
    const form = document.getElementById('dk-rd-form');
    const pick = document.getElementById('dk-rd-node');
    const button = document.getElementById('dk-rd-go');
    const message = document.getElementById('dk-rd-msg');
    const texts = document.getElementById('dk-rd-text').dataset;
    let asked = 0;
    let busy = false;
    pick.addEventListener('change', async () => {
      const mine = ++asked;
      const node = pick.value;
      form.action = form.action.replace(/\/section\/\d+\//, `/section/${node}/`);
      form.dataset.estNode = node;
      const line = document.getElementById('dk-rd-est');
      line.textContent = '';
      try {
        const page = await load(`${location.pathname}?node=${node}`);
        if (mine === asked) line.textContent = page.getElementById('dk-rd-est').textContent;
      } catch { /* 확인 창이 다시 계산해 보인다 */ }
    });
    function tell(kind, title, text) {
      const box = document.createElement('div');
      box.className = kind;
      const p = document.createElement('p');
      if (title) {
        const b = document.createElement('b');
        b.textContent = title;
        p.append(b, ' ');
      }
      p.append(text);
      box.append(p);
      message.replaceChildren(box);
    }
    // 읽는 동안에는 확인 창부터 다시 열리지 않게 한다.
    button.addEventListener('click', (e) => { if (busy) e.preventDefault(); });
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      if (busy) return;
      busy = true;
      button.setAttribute('aria-disabled', 'true');
      tell('dk-busy', '', texts.busy);
      let why = 'fail';
      try {
        const res = await send(form, { persona: form.elements.persona.value });
        why = res.redirected || res.status === 403 || res.status === 404 ? 'lost' : (await res.json()).why ?? 'ok';
      } catch { /* 아래에서 알린다 */ }
      busy = false;
      button.removeAttribute('aria-disabled');
      if (why !== 'ok') {
        tell('dk-note bad', why === 'fail' ? texts.title : '', texts[why] ?? texts.fail);
        return;
      }
      try {
        swap('dk-rvs', await load(location.pathname));
      } catch {
        location.reload();
        return;
      }
      message.replaceChildren();
      document.querySelector('.dk-rv h2')?.focus();
    });
  }
})();
