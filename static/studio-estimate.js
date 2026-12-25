/* 실행 전 확인 창 (D-327) — `data-est` 가 붙은 폼을 누르면 예상을 먼저 보이고, "시작"을 눌러야 원래대로 제출한다.
   제출 자체는 폼을 다루던 코드에 그대로 맡긴다 — 여기서는 순서만 한 단계 늦춘다. */
(() => {
  'use strict';
  const dlg = document.getElementById('est-dlg');
  if (!dlg || !dlg.showModal) return;
  const $ = (id) => document.getElementById(id);
  const texts = {};
  dlg.querySelectorAll('[data-k]').forEach((e) => { texts[e.dataset.k] = e.textContent; });
  const yes = $('est-yes'), box = $('est-box'), lead = $('est-lead'), title = $('est-title');
  let asked = null; // { form, by } — 지금 묻고 있는 폼
  let pass = null;  // 확인을 마치고 다시 제출하는 폼

  // 문서에서 먼저 받는다(capture) — 폼마다 달린 제출 처리보다 앞선다.
  document.addEventListener('submit', (e) => {
    const f = e.target;
    if (!f.dataset || !f.dataset.est || f === pass) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    ask(f, e.submitter);
  }, true);

  function query(f) {
    const q = new URLSearchParams({ action: f.dataset.est });
    if (f.dataset.estNode) q.set('node', f.dataset.estNode);
    if (f.dataset.estCritique) q.set('critique', f.dataset.estCritique);
    const scope = f.elements.namedItem('scope');
    if (scope && scope.value) q.set('scope', scope.value);
    const chapter = f.elements.namedItem('chapter'), directive = f.elements.namedItem('directive');
    if (chapter && chapter.value) q.set('chapter', chapter.value);
    if (directive && directive.value) q.set('directive', String([...directive.value].length));
    return q;
  }

  async function ask(form, by) {
    if (dlg.open) return;
    const mine = asked = { form, by };
    title.textContent = texts.wait_title;
    lead.textContent = form.dataset.confirm || '';
    lead.hidden = !lead.textContent;
    say(texts.wait);
    yes.textContent = texts['go_' + form.dataset.est];
    yes.disabled = true;
    dlg.showModal();
    let r = null;
    try {
      const res = await fetch(dlg.dataset.url + '?' + query(form), { headers: { 'X-Requested-With': 'fetch', Accept: 'application/json' } });
      r = await res.json();
    } catch (_) { /* 아래에서 "계산하지 못했다"고 말한다 */ }
    if (asked !== mine || !dlg.open) return;
    if (r && r.targets === 0) { go(); return; } // 할 일이 없다 — 원래 안내("집필할 절이 없습니다" 등)가 말한다.
    if (r && r.error === 'ai') { say(texts.no_model); return; }
    if (r && r.html) {
      title.textContent = r.title;
      box.innerHTML = r.html; // 서버가 그린 조각이다(값은 서버에서 이스케이프한다).
    } else {
      say(texts.fail);
    }
    yes.disabled = false;
  }
  function say(text) {
    const p = document.createElement('p');
    p.textContent = text;
    box.replaceChildren(p);
  }
  function go() {
    const { form, by } = asked;
    dlg.close();
    if (!form.isConnected) return;
    // 이 창이 물었으므로 폼에 딸린 확인은 한 번 건너뛴다.
    const confirmText = form.dataset.confirm;
    delete form.dataset.confirm;
    pass = form;
    form.requestSubmit(by && by.isConnected ? by : undefined);
    pass = null;
    if (confirmText !== undefined) form.dataset.confirm = confirmText;
  }
  yes.addEventListener('click', go);
  $('est-no').addEventListener('click', () => dlg.close());
  dlg.addEventListener('close', () => { asked = null; });
  // 바깥을 누르면 닫는다.
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  // 다른 화면의 단축키(Esc 로 패널 닫기 등)가 창 뒤에서 함께 움직이지 않게 한다.
  dlg.addEventListener('keydown', (e) => e.stopPropagation());
})();
