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

  /** 저장하고 까닭을 돌려준다: 'ok' | 'bad'(값이 틀림) | 'lost'(로그인이 풀림·책이나 회차가 없음) | 'fail'. */
  async function save(form, data) {
    try {
      const res = await fetch(form.action, {
        method: 'POST',
        headers: { 'x-requested-with': 'fetch', accept: 'application/json' },
        body: new URLSearchParams({ csrf_token: root.dataset.csrf, ...data }),
      });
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
  const dialog = document.getElementById('dk-goal');
  if (!dialog) return;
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
      const page = new DOMParser().parseFromString(await (await fetch(location.pathname)).text(), 'text/html');
      document.getElementById('dk-day').replaceWith(document.adoptNode(page.getElementById('dk-day')));
    } catch {
      location.assign(location.pathname);
      return;
    }
    dialog.close();
    say(form.dataset.done);
  });
})();
