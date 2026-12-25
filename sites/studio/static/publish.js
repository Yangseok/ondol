/* 발행 화면 (D-331): 이렇게 저장하면 걸어 둔 예약과 부딪치는지 서버에 묻고, 부딪치면 확인을 받는다. */
(() => {
  const box = document.getElementById('dk-pub');
  const form = document.querySelector('form[action$="/publish/reader"]');
  if (!box || !form) return;
  let asked = false;
  let asking = false;
  form.addEventListener('submit', async (e) => {
    if (asked) return;
    e.preventDefault();
    if (asking) return;
    asking = true;
    const query = new URLSearchParams({ upto: form.elements.upto.value });
    if (form.elements.public.checked) query.set('public', '1');
    let text = box.dataset.unknown; // 확인하지 못했으면 그렇다고 말하고 묻는다.
    try {
      const res = await fetch(`${box.dataset.url}?${query}`, { headers: { accept: 'application/json', 'x-requested-with': 'fetch' }, signal: AbortSignal.timeout(8000) });
      if (res.ok && !res.redirected) text = (await res.json()).text;
    } catch { /* 위의 문장으로 묻는다 */ }
    asking = false;
    if (text && !confirm(text)) return;
    asked = true;
    form.requestSubmit(e.submitter ?? undefined);
    asked = false;
  });
})();
