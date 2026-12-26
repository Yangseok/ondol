import { test, expect, type Page } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq, registerUser, login, ADMIN_USER, ADMIN_PW } from '../helpers';

// AI 저작 스튜디오 (D-070). AI 목차 생성·집필은 LLM 의존(비결정적·느림)이라
// cargo 통합테스트가 검증하고, e2e는 권한·CRUD·기획·화면·마크다운 다운로드 등
// 결정적 흐름을 본다.

test.describe('AI 저작 스튜디오', () => {
  test.use({ storageState: ADMIN_STATE });

  test('프로젝트 생성 → 기획 저장 → 목차·발행 화면 + 마크다운 다운로드', async ({ page, request }) => {
    const title = `E2E책 ${uniq()}`;

    // 목록 화면
    await page.goto('/studio', { waitUntil: 'networkidle' });
    await expect(page.getByRole('heading', { name: '내 책' })).toBeVisible();

    // 새 책 만들기
    await page.goto('/studio/new', { waitUntil: 'networkidle' });
    await page.fill('input[name="title"]', title);
    await page.selectOption('select[name="kind"]', 'fiction');
    await page.fill('textarea[name="topic"]', '기억을 잃은 등대지기 이야기');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button:has-text("만들고 기획 시작")').click(),
    ]);
    await expect(page).toHaveURL(/\/studio\/\d+\/plan/);
    const pid = page.url().match(/\/studio\/(\d+)\/plan/)![1];

    // 기획 저장 → 값 유지
    await page.fill('input[name="logline"]', '한 줄 로그라인');
    await page.fill('textarea[name="synopsis"]', '짧은 시놉시스입니다.');
    await page.fill('input[name="target_chars"]', '8000');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button:has-text("기획 저장")').click(),
    ]);
    await expect(page.locator('input[name="logline"]')).toHaveValue('한 줄 로그라인');
    await expect(page.locator('textarea[name="synopsis"]')).toHaveValue('짧은 시놉시스입니다.');

    // 목차 화면 — AI 생성 버튼 노출(클릭은 LLM 의존이라 생략)
    await page.goto(`/studio/${pid}/outline`, { waitUntil: 'networkidle' });
    await expect(page.getByRole('button', { name: /목차 생성/ })).toBeVisible();

    // 발행 화면 + 마크다운 export(빈 책이라도 제목 헤더가 들어간 .md)
    await page.goto(`/studio/${pid}/publish`, { waitUntil: 'networkidle' });
    await expect(page.getByRole('heading', { name: '발행', exact: true })).toBeVisible();
    await expect(page.locator('a:has-text("내려받기")')).toBeVisible();
    const md = await request.get(`/studio/${pid}/export/markdown`);
    expect(md.status()).toBe(200);
    expect(md.headers()['content-type']).toContain('markdown');
    expect(await md.text()).toContain(`# ${title}`);
  });

  test('인쇄용 발행 페이지(PDF용 HTML) 렌더', async ({ page, request }) => {
    // 프로젝트 하나 만들고 인쇄 페이지 200 + 제목 포함
    await page.goto('/studio/new', { waitUntil: 'networkidle' });
    const title = `E2E인쇄 ${uniq()}`;
    await page.fill('input[name="title"]', title);
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button:has-text("만들고 기획 시작")').click(),
    ]);
    const pid = page.url().match(/\/studio\/(\d+)\/plan/)![1];
    const res = await request.get(`/studio/${pid}/export/print`);
    expect(res.status()).toBe(200);
    expect(await res.text()).toContain(title);
  });
});

test('권한 — Studio 권한 없는 일반 회원은 진입 불가', async ({ browser, baseURL }) => {
  const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const page = await ctx.newPage();
  try {
    await registerUser(page); // 일반 회원(studio 권한 없음)
    await page.goto('/studio', { waitUntil: 'networkidle' });
    // 핸들러가 홈으로 리다이렉트 → 스튜디오 화면이 아님
    expect(page.url()).not.toMatch(/\/studio/);
    await expect(page.getByRole('heading', { name: '내 책' })).toHaveCount(0);
  } finally {
    await ctx.close();
  }
});

// 한 화면 집필 (D-322). AI 응답은 브라우저에서 가로채므로 모델을 부르지 않는다.
test.describe('한 화면 집필', () => {
  test.use({ storageState: ADMIN_STATE });
  test.beforeEach(async ({ context }) => {
    // 글꼴 등 외부 요청을 끊는다 — 저장·비교는 이 서버만으로 된다.
    await context.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
  });

  type Book = { pid: string; ids: string[]; url: (i?: number) => string };
  const ta = (p: Page) => p.locator('#sw-ta');
  const state = (p: Page) => p.locator('#sw-save');
  const toast = (p: Page) => p.locator('.sw-toast');
  const kind = (p: Page, s: string) => expect(state(p)).toHaveAttribute('data-s', s);
  const tab = (p: Page, name: string) => p.getByRole('tab', { name });

  /** 화면과 같은 세션으로 폼을 보낸다 — 다른 탭 노릇도 한다. */
  async function post(page: Page, path: string, form: Record<string, string>) {
    const html = await (await page.request.get('/studio/new')).text();
    const csrf_token = html.match(/name="csrf_token" value="([^"]+)"/)![1];
    return page.request.post(path, { form: { csrf_token, ...form }, headers: { accept: 'application/json', 'x-requested-with': 'fetch' } });
  }
  async function book(page: Page, ...bodies: string[]): Promise<Book> {
    const res = await post(page, '/studio', { title: `E2E집필 ${uniq()}`, kind: 'fiction', model_preset: 'local' });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/outline/add`, { kind: 'chapter', title: '첫 장' });
    const outline = async () => (await page.request.get(`/studio/${pid}/outline`)).text();
    const parent_id = (await outline()).match(/name="parent_id" value="(\d+)"/)![1];
    for (const i of bodies.keys()) await post(page, `/studio/${pid}/outline/add`, { kind: 'section', parent_id, title: `절 ${i + 1}` });
    const rows: { id: number }[] = await (await page.request.get(`/studio/${pid}/outline/status`)).json();
    const ids = rows.map((r) => String(r.id));
    for (const [i, content] of bodies.entries())
      if (content) expect((await post(page, `/studio/${pid}/node/${ids[i]}/edit`, { content, base_version: '0' })).status()).toBe(200);
    return { pid, ids, url: (i = 0) => `/studio/${pid}/node/${ids[i]}` };
  }
  const select = (page: Page, text: string) =>
    ta(page).evaluate((el: HTMLTextAreaElement, t) => { el.focus(); const s = el.value.indexOf(t); el.setSelectionRange(s, s + t.length); }, text);
  /** 서버에 있는 버전들의 글. */
  async function versions(page: Page, b: Book, i = 0) {
    const html = await (await page.request.get(b.url(i))).text();
    const revs = new Set([...html.matchAll(/data-rev="(\d+)"/g)].map((m) => m[1]));
    return Promise.all([...revs].map(async (r) => (await page.request.get(`${b.url(i)}/revision/${r}`)).text()));
  }
  const estimate = { estimate: { in_low: 900, in_high: 1400, out_high: 600, calls: 1, may_exceed_output: true }, omitted: { canon: 2, summaries: 0, stale_summaries: 1 } };
  async function fakeAi(page: Page, text: string, before?: () => Promise<unknown>) {
    const asked: URLSearchParams[] = [];
    await page.route('**/assist', async (r) => {
      const form = new URLSearchParams(r.request().postData()!);
      asked.push(form);
      if (form.get('estimate')) return r.fulfill({ json: estimate });
      await before?.();
      return r.fulfill({ json: { text, omitted: estimate.omitted } });
    });
    return asked;
  }

  test('쓰기 → 자동 저장 → 확정 → 비교 → 되돌리기 → 취소를 한 주소에서', async ({ page }) => {
    const b = await book(page, '처음 문단입니다.\n\n둘째 문단입니다.');
    await page.goto(b.url());
    await expect(state(page)).toHaveAttribute('data-s', 'ok');
    await ta(page).fill('처음 문단입니다.\n\n둘째 문단을 고쳤습니다.');
    await expect(state(page)).toContainText('임시 저장됨');
    expect(await versions(page, b)).toHaveLength(1); // 자동 저장은 버전을 만들지 않는다
    await page.getByRole('button', { name: '확정' }).dblclick();
    await expect(toast(page)).toContainText('확정했습니다');
    await expect(state(page)).toHaveAttribute('data-s', 'ok');
    expect(await versions(page, b)).toHaveLength(2); // 두 번 눌러도 한 번

    await tab(page, '버전').click();
    await page.locator('#sw-vers li:not([data-current]) .sw-cmp').last().click();
    await expect(page.locator('.sw-red')).toBeFocused();
    await expect(page.locator('.sw-text .chg')).toHaveCount(1);
    await expect(page.locator('.sw-text del')).toContainText('문단입니다.');
    await expect(page.locator('.sw-text ins')).toContainText('고쳤습니다.');
    await page.getByRole('button', { name: '이 글로 되돌리기' }).click();
    await expect(ta(page)).toHaveValue('처음 문단입니다.\n\n둘째 문단입니다.');
    await page.getByRole('button', { name: '되돌리기 취소' }).click();
    await expect(ta(page)).toHaveValue('처음 문단입니다.\n\n둘째 문단을 고쳤습니다.');
    await expect(page).toHaveURL(b.url());
  });

  test('두 탭 충돌 — 자동 저장이 멈추고 두 글이 모두 남는다', async ({ page, context }) => {
    const b = await book(page, '같은 문단.\n\n원래 문단.');
    const other = await context.newPage();
    await page.goto(b.url());
    await other.goto(b.url());
    await other.locator('#sw-ta').fill('같은 문단.\n\n다른 탭의 문단.');
    await expect(state(other)).toContainText('임시 저장됨');

    let drafts = 0;
    page.on('request', (r) => { if (r.url().endsWith('/draft')) drafts++; });
    await ta(page).fill('같은 문단.\n\n내 문단.');
    await expect(page.locator('.sw-red.cf')).toBeFocused();
    await expect(state(page)).toHaveAttribute('data-s', 'conflict');
    await page.getByRole('button', { name: '나중에' }).click();
    await expect(ta(page)).toHaveValue('같은 문단.\n\n내 문단.');
    await ta(page).pressSequentially(' 더 쓴 글');
    await page.waitForTimeout(1800);
    expect(drafts).toBe(1); // 409 뒤로는 보내지 않는다
    // 글이 다른 채로는 다른 절로 가지도, 확정하지도 않는다
    await page.locator('#sw-eps a').first().click();
    await expect(toast(page)).toContainText('남길 글을 먼저');

    await page.getByRole('button', { name: '비교하기' }).click();
    await page.getByRole('radio', { name: /저장된 글/ }).check();
    await page.getByRole('button', { name: '고른 대로 저장' }).click();
    await expect(ta(page)).toHaveValue('같은 문단.\n\n다른 탭의 문단.');
    await expect(state(page)).toContainText('임시 저장됨');
    const all = await versions(page, b);
    expect(all).toContain('같은 문단.\n\n내 문단. 더 쓴 글');
    expect(all).toContain('같은 문단.\n\n다른 탭의 문단.');
  });

  test('쓰던 글을 확정한 글로 되돌리면 초안이 남지 않고, 그때 충돌한 다른 탭의 초안은 버전에 남는다', async ({ page, context }) => {
    const b = await book(page, '확정한 글');
    const other = await context.newPage();
    await page.goto(b.url());
    await ta(page).fill('쓰다 만 글');
    await expect(state(page)).toContainText('임시 저장됨');
    await ta(page).fill('확정한 글');
    await expect(state(page)).toHaveAttribute('data-s', 'ok');
    expect(await (await page.request.get(b.url())).text()).not.toContain('id="sw-body"');

    await ta(page).fill('다시 쓰다 만 글');
    await expect(state(page)).toContainText('임시 저장됨');
    await other.goto(b.url());
    await other.locator('#sw-ta').fill('다른 탭의 초안');
    await expect(state(other)).toContainText('임시 저장됨');
    await ta(page).fill('확정한 글');
    await page.getByRole('button', { name: '고른 대로 저장' }).click();
    await expect(state(page)).toHaveAttribute('data-s', 'ok');
    expect(await versions(page, b)).toContain('다른 탭의 초안');
  });

  test('저장 안 한 글이 있는 채 승인·되돌리기·이동을 눌러도 글이 남는다', async ({ page }) => {
    const b = await book(page, '첫 판', '다음 절');
    await page.goto(b.url());
    await ta(page).fill('승인 직전에 쓴 글');
    await Promise.all([page.waitForNavigation(), page.getByRole('button', { name: '승인' }).click()]);
    await expect(ta(page)).toHaveValue('승인 직전에 쓴 글');
    await expect(page.locator('#sw-meta')).toContainText('승인됨');

    await ta(page).fill('되돌리기 직전에 쓴 글');
    await tab(page, '버전').click();
    await page.locator('#sw-vers li[data-rev]').last().locator('.sw-cmp').click();
    await page.getByRole('button', { name: '이 글로 되돌리기' }).click();
    await expect(ta(page)).toHaveValue('첫 판');
    expect(await versions(page, b)).toContain('되돌리기 직전에 쓴 글');

    await ta(page).fill('옮겨 가기 직전에 쓴 글');
    await page.locator('#sw-eps a').nth(1).click();
    await expect(page).toHaveURL(b.url(1));
    await page.goto(b.url());
    await expect(ta(page)).toHaveValue('옮겨 가기 직전에 쓴 글');

    // 저장이 안 되면 그 동작을 하지 않는다
    await page.route(/\/(edit|draft)$/, (r) => r.abort());
    await ta(page).fill('저장되지 않는 글');
    let left = false;
    page.on('request', (r) => { left ||= /\/review$/.test(r.url()) || r.url().endsWith(b.url(1)); });
    page.on('dialog', (d) => d.accept());
    await tab(page, 'AI').click();
    // 퇴고는 예상 비용을 먼저 묻는다(D-327). 이 시험에는 모델이 없으므로 예상을 받지 못한 것으로 둔다.
    await page.route('**/estimate?**', (r) => r.abort());
    await page.getByRole('button', { name: 'AI 퇴고' }).click();
    await page.locator('#est-dlg').getByRole('button', { name: '퇴고 시작' }).click();
    await expect(toast(page)).toContainText('저장하지 못해');
    await page.locator('#sw-eps a').nth(1).click();
    await expect(toast(page)).toContainText('저장하지 못해');
    expect(left).toBe(false);
    await expect(ta(page)).toHaveValue('저장되지 않는 글');
  });

  test('고른 문장 AI — 예상 → 만들기 → 적용 → 되돌리기, 마크업은 글자로', async ({ page }) => {
    // 😀 은 UTF-16 으로 두 칸이다 — 위치를 글자 수로 세면 한 칸 밀린다.
    const b = await book(page, '😀 앞 문장. 고칠 문장. 뒤 문장.');
    const text = '고친 <img src=x onerror="window.hacked=1"> 문장.';
    const asked = await fakeAi(page, text);
    await page.goto(b.url());
    await ta(page).fill('😀 앞 문장. 고칠 문장. 뒤 문장. 덧붙임.');
    await select(page, '고칠 문장.');
    await page.getByRole('toolbar').getByRole('button', { name: '다듬기' }).click();
    const card = page.locator('.sw-card');
    await expect(card).toContainText('900~1,400토큰');
    await expect(card).toContainText('캐논 2건');
    await expect(card).toContainText('결과가 중간에 끊길 수 있습니다');
    await expect(card).toContainText('먼저 확정합니다');
    await card.getByRole('button', { name: '만들기' }).click();
    await expect(card.getByRole('button', { name: '적용' })).toBeFocused();
    expect(asked[1].get('selection')).toBe('고칠 문장.');
    expect(asked[1].get('before')).toBe('😀 앞 문장. ');
    expect(asked[1].get('base_version')).toBe('2'); // 쓰던 글을 확정한 판
    await expect(card.locator('img')).toHaveCount(0);
    await card.getByRole('button', { name: '적용' }).click();
    await expect(ta(page)).toHaveValue(`😀 앞 문장. ${text} 뒤 문장. 덧붙임.`);
    expect(await page.evaluate(() => (window as { hacked?: number }).hacked)).toBeUndefined();
    await toast(page).getByRole('button', { name: '되돌리기' }).click();
    await expect(ta(page)).toHaveValue('😀 앞 문장. 고칠 문장. 뒤 문장. 덧붙임.');
  });

  test('AI 가 쓰는 사이 글이 바뀌면 넣지 않는다', async ({ page }) => {
    const b = await book(page, '앞 문장. 고칠 문장.');
    await fakeAi(page, '늦은 결과.', () => post(page, `${b.url()}/edit`, { content: '다른 곳에서 바꾼 글', base_version: '1' }));
    await page.goto(b.url());
    await select(page, '고칠 문장.');
    await page.getByRole('toolbar').getByRole('button', { name: '묘사 늘리기' }).click();
    await page.getByRole('button', { name: '만들기' }).click();
    await page.getByRole('button', { name: '적용' }).click();
    await expect(page.locator('.sw-card')).toContainText('글이 바뀌어 넣지 않았습니다');
    await expect(page.getByRole('button', { name: '적용' })).toBeDisabled();
    await page.locator('.sw-card').getByRole('button', { name: '새 글 불러오기' }).click();
    await expect(ta(page)).toHaveValue('다른 곳에서 바꾼 글');
    expect((await versions(page, b)).filter((v) => v.includes('늦은 결과'))).toHaveLength(0);
  });

  test('커서 자리에서 이어쓰기 — 뒤 문단과 붙지 않는다', async ({ page }) => {
    const b = await book(page, '앞 문단.\n\n뒤 문단.');
    const asked = await fakeAi(page, '이어 쓴 문단.');
    await page.goto(b.url());
    await tab(page, 'AI').click();
    await page.getByLabel(/다음에 일어날 일/).fill('비가 그친다');
    await ta(page).evaluate((el: HTMLTextAreaElement) => { el.focus(); el.setSelectionRange(7, 7); });
    await page.locator('#sw-p-ai').getByRole('button', { name: '이어쓰기' }).click();
    await page.getByRole('button', { name: '만들기' }).click();
    await page.getByRole('button', { name: '적용' }).click();
    await expect(ta(page)).toHaveValue('앞 문단.\n\n이어 쓴 문단.\n\n뒤 문단.');
    expect(asked[1].get('directive')).toBe('비가 그친다');
    expect(asked[1].get('before')).toBe('앞 문단.\n\n');
  });

  test('마지막에 연 탭을 기억하고 화살표·Esc 로 다룬다', async ({ page }) => {
    const b = await book(page, '글', '글 둘');
    await page.goto(b.url());
    await expect(page.locator('#sw-side')).toBeHidden();
    await tab(page, '바이블').click();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    await expect(tab(page, '버전')).toBeFocused();
    await expect(page.getByRole('tabpanel', { name: '버전' })).toBeVisible();
    await page.goto(b.url(1));
    await expect(tab(page, '버전')).toHaveAttribute('aria-selected', 'true');
    await page.getByRole('button', { name: '패널 닫기' }).click();
    await expect(tab(page, '버전')).toBeFocused();
    await page.reload();
    await expect(page.locator('#sw-side')).toBeHidden();
  });

  test('네트워크가 끊겨도 글이 남고, 이어지면 저장된다', async ({ page, context }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    await context.setOffline(true);
    await ta(page).fill('끊긴 동안 쓴 글');
    await expect(state(page)).toHaveAttribute('data-s', 'fail');
    await expect(page.locator('#sw-fail')).toContainText('이 화면에 남아');
    await expect(ta(page)).toHaveValue('끊긴 동안 쓴 글');
    // 저장 안 된 글이 있으면 창을 닫을 때 묻는다
    let asked = '';
    page.once('dialog', (d) => { asked = d.type(); return d.dismiss(); });
    await page.reload({ timeout: 1000 }).catch(() => undefined);
    expect(asked).toBe('beforeunload');
    await context.setOffline(false);
    await expect(state(page)).toContainText('임시 저장됨');
    await page.reload();
    await expect(ta(page)).toHaveValue('끊긴 동안 쓴 글');
  });

  test('한글을 조합하는 동안에는 보내지 않는다', async ({ page, context }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    const sent: string[] = [];
    page.on('request', (r) => { if (r.url().endsWith('/draft')) sent.push(new URLSearchParams(r.postData()!).get('content')!); });
    await ta(page).evaluate((el: HTMLTextAreaElement) => { el.focus(); el.setSelectionRange(1, 1); });
    const ime = await context.newCDPSession(page);
    await ime.send('Input.imeSetComposition', { text: '하', selectionStart: 1, selectionEnd: 1 });
    await page.waitForTimeout(1500);
    expect(sent).toEqual([]);
    await ime.send('Input.insertText', { text: '한' });
    await expect(state(page)).toContainText('임시 저장됨');
    expect(sent).toEqual(['글한']);
  });

  test('다른 곳에서 새 판이 생기면 알리고, 화면의 글은 저절로 바꾸지 않는다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    await post(page, `${b.url()}/edit`, { content: '워커가 쓴 글', base_version: '1' });
    await expect(toast(page)).toContainText('새 글이 있습니다', { timeout: 15_000 });
    await expect(ta(page)).toHaveValue('글');
    await toast(page).getByRole('button', { name: '새 글 불러오기' }).click();
    await expect(ta(page)).toHaveValue('워커가 쓴 글');
  });

  test('키보드만으로 고르고 고치고 확정한다', async ({ page }) => {
    const b = await book(page, '고칠 말');
    await fakeAi(page, '고친 말');
    await page.goto(b.url());
    await ta(page).focus();
    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.press('ControlOrMeta+Enter');
    await expect(page.getByRole('toolbar').getByRole('button').first()).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('button', { name: '만들기' })).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(ta(page)).toBeFocused();
    expect(await ta(page).evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd])).toEqual([0, 4]);
    await page.keyboard.press('ControlOrMeta+Enter');
    await page.keyboard.press('Enter');
    await expect(page.getByRole('button', { name: '만들기' })).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('button', { name: '적용' })).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(ta(page)).toHaveValue('고친 말');
    await expect(ta(page)).toBeFocused();
  });

  test('휴대폰 폭 — 넘치지 않고, 목록·확정·패널을 쓸 수 있다', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    const b = await book(page, '휴대폰 글', '둘째');
    await page.goto(b.url());
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
    await page.getByRole('button', { name: '회차 목록 열기' }).click();
    await expect(page.locator('#sw-eps [aria-current]')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: '회차 목록 열기' })).toBeFocused();
    await ta(page).fill('휴대폰에서 고친 글');
    await expect(state(page)).toContainText('임시 저장됨');
    await state(page).getByRole('button', { name: '확정' }).click();
    await expect(page.locator('#sw-confirm')).toBeFocused();
    await page.locator('#sw-confirm').click();
    await expect(state(page)).toHaveAttribute('data-s', 'ok');
    for (const btn of await page.locator('.sw-dock button').all()) expect((await btn.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  });

  test('스크립트가 없어도 읽고 확정하고 되돌린다', async ({ page, browser, baseURL }) => {
    const b = await book(page, '처음 글');
    const ctx = await browser.newContext({ baseURL, storageState: ADMIN_STATE, javaScriptEnabled: false });
    const plain = await ctx.newPage();
    await plain.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
    await plain.goto(b.url());
    await plain.locator('#sw-ta').fill('폼으로 저장한 글');
    await plain.getByRole('button', { name: '확정' }).click();
    await expect(plain.locator('#sw-ta')).toHaveValue('폼으로 저장한 글');
    await plain.getByRole('button', { name: '되돌리기' }).last().click();
    await expect(plain.locator('#sw-ta')).toHaveValue('처음 글');
    await ctx.close();
  });

  test('목차에서 키보드로 열어, 확정을 두 번 눌러도 버전은 하나만 늘고 뒤로 가면 목차다', async ({ page }) => {
    const b = await book(page, '첫 글');
    await page.goto(`/studio/${b.pid}/outline`);
    await page.getByRole('link', { name: '집필 화면 열기' }).focus();
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(b.url());
    await ta(page).fill('고친 글');
    await page.getByRole('button', { name: '확정' }).dblclick();
    await expect(toast(page)).toContainText('확정했습니다');
    await expect.poll(async () => (await versions(page, b)).length).toBe(2);
    await page.goBack();
    await expect(page).toHaveURL(`/studio/${b.pid}/outline`);
    expect(await versions(page, b)).toHaveLength(2);
    // 저장이 거절되면 되돌리지 않고, 쓰던 글과 다른 탭의 글이 모두 남는다.
    await page.goto(b.url());
    expect((await post(page, `${b.url()}/edit`, { content: '다른 탭의 글', base_version: '2' })).status()).toBe(200);
    await ta(page).fill('충돌하는 글');
    await expect(compare(page)).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(ta(page)).toHaveValue('충돌하는 글');
    expect(await versions(page, b)).toContain('다른 탭의 글');
  });

  // ── 글을 잃지 않는다: 화면의 글과 서버의 초안은 서버에 남은 뒤에만 바뀐다 ──
  const compare = (p: Page) => p.locator('.sw-red.cf');
  const loadNew = (p: Page) => p.getByRole('button', { name: '새 글 불러오기' });
  async function takeTheirs(page: Page) {
    await expect(compare(page)).toBeFocused();
    await page.getByRole('button', { name: '모두 저장된 글' }).click();
    await page.getByRole('button', { name: '고른 대로 저장' }).click();
    await expect(toast(page)).toContainText('고른 대로');
  }
  /** 다른 곳에서 바뀐 것을 주기적으로 묻는 요청을 막는다 — 확인이 오기 전에 누른 경우를 본다. */
  const blind = (page: Page) => page.route('**/outline/status', (r) => r.abort());
  const draftOf = async (page: Page, b: Book) => /data-draft="/.test(await (await page.request.get(b.url())).text());
  function sentDrafts(page: Page) {
    const sent: string[] = [];
    page.on('request', (r) => { if (r.url().endsWith('/draft')) sent.push(new URLSearchParams(r.postData()!).get('content')!); });
    return sent;
  }
  /** 다음 요청의 답을 붙잡아 둔다. */
  async function hold(page: Page, path: RegExp) {
    let go!: () => void, came!: () => void;
    const gate = new Promise<void>((r) => { go = r; }), arrived = new Promise<void>((r) => { came = r; });
    await page.route(path, async (r) => { const res = await r.fetch(); came(); await gate; await r.fulfill({ response: res }); }, { times: 1 });
    return { arrived, go };
  }

  test('불러오기 — 되돌리기가 거절된 뒤에도 임시 저장한 글을 덮지 않는다', async ({ page }) => {
    const b = await book(page, '첫 글');
    await blind(page);
    await page.goto(b.url());
    await ta(page).fill('임시 저장한 내 글');
    await expect(state(page)).toContainText('임시 저장됨');
    await post(page, `${b.url()}/edit`, { content: '다른 탭이 확정한 글', base_version: '1' });
    await tab(page, '버전').click();
    await page.locator('#sw-vers .sw-cmp').first().click();
    await page.getByRole('button', { name: '이 글로 되돌리기' }).click();
    await loadNew(page).click();
    await expect(ta(page)).toHaveValue('임시 저장한 내 글');
    await takeTheirs(page);
    await expect(ta(page)).toHaveValue('다른 탭이 확정한 글');
    await ta(page).fill('다른 탭이 확정한 글.');
    await expect(state(page)).toContainText('임시 저장됨');
    expect(await versions(page, b)).toContain('임시 저장한 내 글');
  });

  test('불러오기 — 문장 AI 가 거절된 뒤에도 임시 저장한 글을 덮지 않는다', async ({ page }) => {
    const b = await book(page, '첫 글');
    await blind(page);
    await page.route('**/assist', (r) => r.fulfill({ status: 409, json: { error: 'conflict' } }));
    await page.goto(b.url());
    await ta(page).fill('임시 저장한 내 글');
    await expect(state(page)).toContainText('임시 저장됨');
    await post(page, `${b.url()}/edit`, { content: '다른 탭이 확정한 글', base_version: '1' });
    await select(page, '내 글');
    await page.getByRole('toolbar').getByRole('button', { name: '다듬기' }).click();
    await loadNew(page).click();
    await expect(ta(page)).toHaveValue('임시 저장한 내 글');
    await takeTheirs(page);
    expect(await versions(page, b)).toContain('임시 저장한 내 글');
  });

  test('불러오기 — 새 글 알림이 떠 있을 때 친 글을 지우지 않는다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    await post(page, `${b.url()}/edit`, { content: '워커가 쓴 글', base_version: '1' });
    await expect(loadNew(page)).toBeVisible({ timeout: 15_000 });
    await ta(page).fill('방금 친 글');
    await loadNew(page).dispatchEvent('click');
    await expect(ta(page)).toHaveValue('방금 친 글');
    await takeTheirs(page);
    expect(await versions(page, b)).toContain('방금 친 글');
  });

  test('불러오기 — 다른 기기에 남은 옛 초안을 보지도 않고 덮지 않는다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    expect((await post(page, `${b.url()}/draft`, { content: '다른 기기의 초안', base_version: '1', draft_version: '0' })).status()).toBe(200);
    await post(page, `${b.url()}/edit`, { content: '워커가 쓴 글', base_version: '1' });
    await expect(loadNew(page)).toBeVisible({ timeout: 15_000 });
    await loadNew(page).click();
    await expect(ta(page)).toHaveValue('다른 기기의 초안');
    await takeTheirs(page);
    await ta(page).fill('워커가 쓴 글.');
    await expect(state(page)).toContainText('임시 저장됨');
    expect(await versions(page, b)).toContain('다른 기기의 초안');
  });

  test('쉬지 않고 써도 20초마다 저장한다', async ({ page }) => {
    const b = await book(page, '글');
    await page.clock.install();
    await page.goto(b.url());
    const sent = sentDrafts(page);
    await ta(page).focus();
    await page.keyboard.press('ControlOrMeta+End');
    for (let i = 0; i < 70; i++) {
      await page.keyboard.type('가');
      await page.clock.runFor(300);
    }
    await expect.poll(() => sent.length).toBeGreaterThan(0);
    expect(sent[0].length).toBeGreaterThan(30); // 멈춘 뒤에야 보냈으면 71자다
    expect(sent[0].length).toBeLessThan(71);
  });

  test('조합이 끝나지 않아도 20초면 보내고, 조합하던 글자는 깨지지 않는다', async ({ page, context }) => {
    const b = await book(page, '글');
    await page.clock.install();
    await page.goto(b.url());
    const sent = sentDrafts(page);
    await ta(page).evaluate((el: HTMLTextAreaElement) => { el.focus(); el.setSelectionRange(1, 1); });
    await page.keyboard.type(' 앞 문단 ');
    const ime = await context.newCDPSession(page);
    await ime.send('Input.imeSetComposition', { text: '하', selectionStart: 1, selectionEnd: 1 });
    await page.clock.runFor(19_000);
    expect(sent).toEqual([]);
    await page.clock.runFor(1_500);
    await expect.poll(() => sent).toEqual(['글 앞 문단 하']);
    await ime.send('Input.imeSetComposition', { text: '한', selectionStart: 1, selectionEnd: 1 });
    await expect(ta(page)).toHaveValue('글 앞 문단 한');
    await ime.send('Input.insertText', { text: '한' });
    await expect(ta(page)).toHaveValue('글 앞 문단 한');
    await page.clock.runFor(1_500);
    await expect.poll(() => sent).toEqual(['글 앞 문단 하', '글 앞 문단 한']);
  });

  test('다시 로그인해 토큰이 바뀌어도 이어서 저장한다', async ({ page, context }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    const sent = sentDrafts(page);
    await context.clearCookies();
    const other = await context.newPage();
    await login(other, ADMIN_USER, ADMIN_PW);
    await ta(page).fill('로그인이 바뀐 뒤에 쓴 글');
    await expect(state(page)).toContainText('임시 저장됨');
    expect(sent).toHaveLength(2); // 거절 한 번, 새 토큰으로 한 번
    await Promise.all([page.waitForNavigation(), page.getByRole('button', { name: '승인' }).click()]);
    await expect(page.locator('#sw-meta')).toContainText('승인됨');
  });

  test('로그인이 끊기면 그렇게 알리고 멈추며, 다시 로그인하고 돌아오면 저장된다', async ({ page, context }) => {
    const b = await book(page, '글');
    await page.clock.install();
    await page.goto(b.url());
    const sent = sentDrafts(page);
    await context.clearCookies();
    await ta(page).fill('끊긴 뒤에 쓴 글');
    await page.clock.runFor(1_500);
    await expect(page.locator('#sw-fail')).toContainText('로그인이 끊겼거나');
    await expect(toast(page)).toContainText('로그인이 끊겼거나'); // 원고 아래쪽에서 쓰고 있어도 보인다
    await ta(page).pressSequentially(' 더');
    for (let i = 0; i < 6; i++) await page.clock.runFor(20_000);
    expect(sent).toHaveLength(1);
    await expect(ta(page)).toHaveValue('끊긴 뒤에 쓴 글 더');
    const other = await context.newPage();
    await login(other, ADMIN_USER, ADMIN_PW);
    await page.evaluate(() => window.dispatchEvent(new Event('focus'))); // 자동 브라우저는 창 초점을 늘 가진 것으로 친다
    await expect(state(page)).toContainText('임시 저장됨');
    await expect(page.locator('#sw-fail')).toBeHidden();
    await page.reload();
    await expect(ta(page)).toHaveValue('끊긴 뒤에 쓴 글 더');
  });

  test('너무 긴 글은 네트워크 문제가 아니라 길이로 알린다', async ({ page }) => {
    const b = await book(page, '글');
    await page.clock.install();
    await page.goto(b.url());
    const sent = sentDrafts(page);
    await ta(page).fill('가'.repeat(120_000));
    await page.clock.runFor(1_500);
    await expect(page.locator('#sw-fail')).toContainText('너무 길어');
    await page.clock.runFor(60_000);
    expect(sent).toHaveLength(1);
    await ta(page).fill('줄인 글');
    await page.clock.runFor(1_500);
    await expect(state(page)).toContainText('임시 저장됨');
  });

  test('충돌을 미루고 더 쓴 글도 승인을 누르면 버전에 남는다', async ({ page }) => {
    const b = await book(page, '원래 글');
    await page.goto(b.url());
    await post(page, `${b.url()}/draft`, { content: '다른 탭의 글', base_version: '1', draft_version: '0' });
    await ta(page).fill('내 글');
    await expect(compare(page)).toBeFocused();
    await page.getByRole('button', { name: '나중에' }).click();
    await ta(page).fill('내 글에 더 쓴 글');
    await page.getByRole('button', { name: '승인' }).click();
    await takeTheirs(page);
    await expect(ta(page)).toHaveValue('다른 탭의 글');
    expect(await versions(page, b)).toContain('내 글에 더 쓴 글');
  });

  test('충돌 화면이 열리는 사이에 친 글도 버전에 남는다', async ({ page }) => {
    const b = await book(page, '원래 글');
    await page.goto(b.url());
    await post(page, `${b.url()}/draft`, { content: '다른 탭의 글', base_version: '1', draft_version: '0' });
    const reply = await hold(page, /\/draft$/);
    await ta(page).fill('내 글');
    await reply.arrived;
    await ta(page).fill('내 글, 그사이 친 글');
    reply.go();
    await takeTheirs(page);
    expect(await versions(page, b)).toContain('내 글, 그사이 친 글');
  });

  test('AI 결과를 넣는 사이 닫고 쓴 글을 덮지 않는다', async ({ page }) => {
    const b = await book(page, '앞 문장. 고칠 문장.');
    await fakeAi(page, '고친 문장.');
    await page.goto(b.url());
    await select(page, '고칠 문장.');
    await page.getByRole('toolbar').getByRole('button', { name: '다듬기' }).click();
    await page.getByRole('button', { name: '만들기' }).click();
    const reply = await hold(page, /\/edit$/);
    await page.getByRole('button', { name: '적용' }).click();
    await reply.arrived;
    await page.keyboard.press('Escape');
    await ta(page).fill('닫고 새로 쓴 글');
    reply.go();
    await expect(toast(page)).toContainText('버전에');
    await expect(ta(page)).toHaveValue('닫고 새로 쓴 글');
    await expect(state(page)).toContainText('임시 저장됨');
    expect(await versions(page, b)).toContain('앞 문장. 고친 문장.');
  });

  test('AI 적용이 차례를 기다리는 사이 닫고 써서 저장한 글을 덮지 않는다', async ({ page }) => {
    const b = await book(page, '앞 문장. 고칠 문장.');
    await blind(page);
    await fakeAi(page, '고친 문장.');
    await page.goto(b.url());
    await select(page, '고칠 문장.');
    await page.getByRole('toolbar').getByRole('button', { name: '다듬기' }).click();
    await page.getByRole('button', { name: '만들기' }).click();
    await expect(page.getByRole('button', { name: '적용' })).toBeEnabled();
    const first = await hold(page, /\/draft$/), check = await hold(page, new RegExp(`${b.url()}$`));
    let applied = false;
    page.on('request', (r) => { applied ||= r.url().endsWith('/edit'); });
    await page.getByRole('button', { name: '적용' }).click();
    await check.arrived;
    await page.evaluate(() => { // 확인이 끝나 적용이 줄에 서기 직전에 앞선 저장이 줄을 잡는다
      const el = document.getElementById('sw-ta') as HTMLTextAreaElement;
      el.value += ' 앞선 글.';
      el.dispatchEvent(new Event('input'));
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 's', metaKey: true, ctrlKey: true }));
    });
    await first.arrived;
    check.go();
    first.go();
    await kind(page, 'draft');
    await expect(ta(page)).toHaveValue('앞 문장. 고칠 문장. 앞선 글.');
    expect(applied).toBe(false);
  });

  test('승인을 누른 뒤에 친 글이 있으면 승인하지 않고 알린다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    await ta(page).fill('승인할 글');
    const reply = await hold(page, /\/edit$/);
    let approved = false;
    page.on('request', (r) => { approved ||= r.url().endsWith('/approve'); });
    await page.getByRole('button', { name: '승인' }).click();
    await reply.arrived;
    await ta(page).fill('승인할 글, 그사이 친 글');
    reply.go();
    await expect(toast(page)).toContainText('그사이 쓴 글');
    await expect(state(page)).toContainText('임시 저장됨');
    expect(approved).toBe(false);
    await expect(ta(page)).toHaveValue('승인할 글, 그사이 친 글');
  });

  test('글을 다 지우면 비우는 길을 알리고, 본문 비우기가 된다', async ({ page }) => {
    const b = await book(page, '비울 글');
    await page.goto(b.url());
    await ta(page).fill('쓰다 만 글');
    await expect(state(page)).toContainText('임시 저장됨');
    await ta(page).fill('');
    await expect(page.locator('#sw-fail')).toContainText('본문 비우기');
    page.on('dialog', (d) => d.accept());
    await tab(page, '버전').click();
    await Promise.all([page.waitForNavigation({ timeout: 5000 }), page.getByRole('button', { name: '본문 비우기' }).click()]);
    await page.goto(b.url());
    await expect(ta(page)).toHaveValue('');
    await expect(state(page)).toHaveAttribute('data-s', 'blank');
    const all = await versions(page, b);
    expect(all).toContain('비울 글');
    expect(all).toContain('쓰다 만 글');
  });

  test('본문이 없는 절에 잘못 쓴 글은 지울 수 있다', async ({ page }) => {
    const b = await book(page, '', '둘째 절');
    await page.goto(b.url());
    await ta(page).fill('잘못 쓴 글');
    await expect(state(page)).toContainText('임시 저장됨');
    await ta(page).fill('');
    await expect(state(page)).toHaveAttribute('data-s', 'blank');
    expect(await draftOf(page, b)).toBe(false);
    expect(await versions(page, b)).toContain('잘못 쓴 글');
    await page.locator('#sw-eps a').nth(1).click();
    await expect(page).toHaveURL(b.url(1));
  });

  test('옮겨 갔다가 뒤로 와도 마지막에 쓴 글이 있다', async ({ page }) => {
    const b = await book(page, '첫 글', '둘째 절');
    // 요청을 가로채는 동안 Playwright 는 캐시를 끈다 — 담아 두지 말라는 답인지는 머리글로 본다.
    expect((await page.goto(b.url()))!.headers()['cache-control']).toBe('no-store');
    await ta(page).fill('옮기기 전에 쓴 글');
    await page.locator('#sw-eps a').nth(1).click();
    await expect(page).toHaveURL(b.url(1));
    await page.goBack();
    await expect(ta(page)).toHaveValue('옮기기 전에 쓴 글');
    await ta(page).fill('돌아와서 쓴 글');
    await expect(state(page)).toContainText('임시 저장됨');
  });

  test('저장 실패는 화면 낭독기에 한 번만 알린다', async ({ page, context }) => {
    const b = await book(page, '글');
    await page.clock.install();
    await page.goto(b.url());
    await page.evaluate(() => {
      const heard: string[] = ((window as unknown as { heard: string[] }).heard = []);
      new MutationObserver(() => { const t = document.getElementById('sw-live')!.textContent!; if (t) heard.push(t); }).observe(document.getElementById('sw-live')!, { childList: true });
    });
    await context.setOffline(true);
    await ta(page).fill('끊긴 동안 쓴 글');
    for (let i = 0; i < 20; i++) {
      await page.clock.runFor(2_000);
      if (i === 5) await ta(page).pressSequentially(' 더');
    }
    await expect(state(page)).toHaveAttribute('data-s', 'fail');
    const heard = await page.evaluate(() => (window as unknown as { heard: string[] }).heard);
    expect(heard.filter((x) => x.includes('저장'))).toHaveLength(1);
    expect(heard[0]).toContain('이 화면에 남아');
    expect(await page.locator('#sw-fail').getAttribute('role')).toBeNull(); // 두 곳에서 읽지 않는다
    await context.setOffline(false);
  });

  test('새 절을 처음 확정하면 본문 비우기가 바로 나온다', async ({ page }) => {
    const b = await book(page, '');
    await page.goto(b.url());
    await tab(page, '버전').click();
    await expect(page.getByRole('button', { name: '본문 비우기' })).toHaveCount(0);
    await ta(page).fill('처음 쓴 글');
    await page.getByRole('button', { name: '확정' }).click();
    await expect(toast(page)).toContainText('확정했습니다');
    await expect(page.getByRole('button', { name: '본문 비우기' })).toBeVisible();
  });

  // ── 서로 독립인 사실(멈춤·충돌·빈 글·보내는 중·떠나는 중)은 서로를 가리지 않는다 ──
  /** 저장은 되고 답만 끊긴다. */
  const loseReply = (page: Page, path: RegExp) => page.route(path, async (r) => { await r.fetch(); await r.abort(); }, { times: 1 });

  test('로그인이 끊긴 채 글을 비웠다가 다시 로그인해도, 새로 쓴 글이 저장되고 덮이지 않는다', async ({ page, context }) => {
    const b = await book(page, '본문');
    await page.clock.install();
    await page.goto(b.url());
    await context.clearCookies();
    await ta(page).fill('끊긴 뒤에 쓴 글');
    await page.clock.runFor(1_500);
    await kind(page, 'fail');
    await ta(page).fill('');
    await login(await context.newPage(), ADMIN_USER, ADMIN_PW);
    await page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await ta(page).fill('끊긴 뒤에 쓴 글, 다시 붙여 넣고 더 쓴 글');
    await expect(page.getByRole('button', { name: '글 되살리기' })).toBeHidden();
    await page.clock.runFor(20_000);
    await kind(page, 'draft');
    await page.reload();
    await expect(ta(page)).toHaveValue('끊긴 뒤에 쓴 글, 다시 붙여 넣고 더 쓴 글');
  });

  test('글 되살리기는 마지막에 쓴 글을 돌려주고, 이어서 저장한다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.goto(b.url());
    const reply = await hold(page, /\/draft$/);
    await ta(page).fill('방금 쓴 글');
    await reply.arrived;
    await ta(page).fill('');
    await page.getByRole('button', { name: '글 되살리기' }).click();
    await expect(ta(page)).toHaveValue('방금 쓴 글');
    reply.go();
    await kind(page, 'draft');
  });

  // 느린 회선에서는 원고 칸이 스크립트보다 먼저 보인다. 그때 친 글을 "저장됨"으로 여기면 글을 잃는다.
  for (const [name, body, draft] of [['빈 절', '', ''], ['본문이 있는 절', '첫 글', ''], ['초안이 있는 절', '첫 글', '쓰던 초안']]) {
    test(`스크립트가 늦게 와도 그 전에 친 글을 저장한다 — ${name}`, async ({ page }) => {
      const b = await book(page, body), served = draft || body;
      if (draft) expect((await post(page, `${b.url()}/draft`, { content: draft, base_version: '1', draft_version: '0' })).status()).toBe(200);
      const script = await hold(page, /\/studio-write\.js/);
      await page.goto(b.url(), { waitUntil: 'commit' });
      await script.arrived;
      await expect(ta(page)).toHaveValue(served);
      await ta(page).fill('먼저 친 글');
      script.go();
      await expect.poll(async () => (await page.request.get(b.url())).text()).toContain('먼저 친 글');
      await kind(page, 'draft');
      await page.getByRole('button', { name: '확정' }).click();
      await expect(toast(page)).toContainText('확정했습니다');
      await page.reload();
      await kind(page, 'ok');
      await expect(ta(page)).toHaveValue('먼저 친 글');
      await expect(page.getByRole('button', { name: '확정' })).toBeHidden();
    });
  }

  test('뒤로 돌아오면 브라우저가 옛 글을 되살리지 않고, 새 글을 덮지 않는다', async ({ page }) => {
    const b = await book(page, '첫 글');
    await page.goto(b.url());
    await ta(page).fill('내가 쓴 초안');
    await kind(page, 'draft');
    const draft_version = (await (await page.request.get(b.url())).text()).match(/data-draft="(\d+)"/)![1];
    await page.goto(`/studio/${b.pid}/outline`);
    expect((await post(page, `${b.url()}/edit`, { content: '다른 기기의 글', base_version: '1', draft_version })).status()).toBe(200);
    const sent: string[] = [];
    page.on('request', (r) => { if (r.method() === 'POST' && /\/(draft|edit)$/.test(r.url())) sent.push(r.url()); });
    await page.goBack();
    await expect(ta(page)).toHaveValue('다른 기기의 글');
    await kind(page, 'ok');
    await page.waitForResponse(/\/outline\/status$/); // 저장을 미루는 1초를 넘긴다
    expect(sent).toEqual([]);
  });

  test('스크립트가 오기 전에 다 지운 글도 되살린다', async ({ page }) => {
    const b = await book(page, '첫 글');
    const script = await hold(page, /\/studio-write\.js/);
    await page.goto(b.url(), { waitUntil: 'commit' });
    await script.arrived;
    await ta(page).fill('');
    script.go();
    await kind(page, 'empty');
    await page.getByRole('button', { name: '글 되살리기' }).click();
    await expect(ta(page)).toHaveValue('첫 글');
    await kind(page, 'ok');
  });

  const restore = (p: Page) => p.getByRole('button', { name: '글 되살리기' });
  const toEnd = (p: Page) => ta(p).evaluate((e: HTMLTextAreaElement) => { e.focus(); e.setSelectionRange(e.value.length, e.value.length); });
  const wipe = async (p: Page, key = 'Backspace') => { await ta(p).focus(); await p.keyboard.press('ControlOrMeta+a'); await p.keyboard.press(key); await expect(ta(p)).toHaveValue(''); };

  test('저장이 멈춘 채 더 쓴 글도 되살린다', async ({ page, context }) => {
    const b = await book(page, '본문');
    await page.clock.install();
    await page.goto(b.url());
    await context.clearCookies();
    await ta(page).fill('멈추기 전 글');
    await page.clock.runFor(1_500);
    await kind(page, 'fail');
    await ta(page).pressSequentially(', 멈춘 뒤에 더 쓴 글');
    await page.clock.runFor(60_000);
    await wipe(page, 'ControlOrMeta+x'); // 안내대로 옮기려고 잘라냈다
    await restore(page).click();
    await expect(ta(page)).toHaveValue('멈추기 전 글, 멈춘 뒤에 더 쓴 글');
  });

  test('다시 로그인한 뒤 상태의 단추를 누르면 바로 저장한다', async ({ page, context }) => {
    const b = await book(page, '본문');
    await page.goto(b.url());
    await context.clearCookies();
    await ta(page).fill('끊긴 뒤에 쓴 글');
    await kind(page, 'fail');
    await login(await context.newPage(), ADMIN_USER, ADMIN_PW);
    await page.locator('#sw-save button').click();
    await kind(page, 'draft');
    await expect(ta(page)).toHaveValue('끊긴 뒤에 쓴 글');
  });

  test('보낸 적 없는 글도 되살리고, 되살린 글은 저장된다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.clock.install();
    await page.goto(b.url());
    const sent = sentDrafts(page);
    await ta(page).pressSequentially('보내기 전 글 ');
    await wipe(page);
    expect(sent).toEqual([]);
    await restore(page).click();
    await expect(ta(page)).toHaveValue(/보내기 전 글 /);
    const text = await ta(page).inputValue();
    await page.clock.runFor(1_500);
    await kind(page, 'draft');
    await page.reload();
    await expect(ta(page)).toHaveValue(text);
  });

  test('늦게 온 저장의 답이 되살릴 글을 옛 글로 돌리지 않는다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.goto(b.url());
    const reply = await hold(page, /\/draft$/);
    await ta(page).fill('보낸 글');
    await reply.arrived;
    await ta(page).fill('보낸 글, 그 뒤에 더 쓴 글');
    await wipe(page);
    const answered = page.waitForResponse(/\/draft$/);
    reply.go();
    await answered;
    await restore(page).click();
    await expect(ta(page)).toHaveValue('보낸 글, 그 뒤에 더 쓴 글');
  });

  test('지우다 만 글이 답을 잃고 저장됐으면, 되살린 글을 다시 보낸다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.goto(b.url());
    await ta(page).fill('저장된 글');
    await kind(page, 'draft');
    await loseReply(page, /\/draft$/);
    await ta(page).fill('저장된');
    await kind(page, 'fail');
    await wipe(page);
    await restore(page).click();
    await ta(page).fill('저장된 글'); // 서버가 받았다고 답한 마지막 글과 같다
    await kind(page, 'draft');
    await page.reload();
    await expect(ta(page)).toHaveValue('저장된 글');
  });

  /** 저장된 초안이 있는 화면에서 전체를 고른 채 한 글자를 잘못 치고 1초 안에 지운 뒤 되살린다. */
  async function slip(page: Page, long = '초안 길게 이어 쓴 원고') {
    const b = await book(page, '본문');
    await page.goto(b.url());
    await ta(page).fill(long);
    await kind(page, 'draft');
    await ta(page).focus();
    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.type('a');
    await page.keyboard.press('Backspace');
    await expect(ta(page)).toHaveValue('');
    await restore(page).click();
    await expect(ta(page)).toHaveValue('a');
    return { b, long, kept: async () => (await versions(page, b)).filter((v) => v.includes(long)).length };
  }

  test('한 글자만 되살려도, 덮이는 초안이 버전에 한 번 남는다', async ({ page }) => {
    const { b, kept } = await slip(page);
    await kind(page, 'draft');
    expect(await kept()).toBe(1);
    // 그 뒤의 저장은 평소와 같다 — 버전을 더 만들지 않는다.
    const all = (await versions(page, b)).length;
    await ta(page).fill('a 이어 쓴 글');
    await kind(page, 'draft');
    expect(await versions(page, b)).toHaveLength(all);
    await page.reload();
    await expect(ta(page)).toHaveValue('a 이어 쓴 글');
    await tab(page, '버전').click();
    await expect(page.locator('#sw-vers')).toContainText('덮이기 전 초안');
  });

  test('되살린 글을 저장하다 답을 잃고 더 써도, 덮인 초안은 한 번만 남는다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.goto(b.url());
    await ta(page).fill('답 잃기 전 초안');
    await kind(page, 'draft');
    await loseReply(page, /\/draft$/);
    await ta(page).focus();
    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.type('a');
    await page.keyboard.press('Backspace');
    await restore(page).click();
    await kind(page, 'fail');
    await ta(page).fill('a 더 쓴 글');
    await kind(page, 'draft');
    expect((await versions(page, b)).filter((v) => v.includes('답 잃기 전 초안'))).toHaveLength(1);
    await page.reload();
    await expect(ta(page)).toHaveValue('a 더 쓴 글');
  });

  test('되살리자마자 확정해도 덮이는 초안이 남는다', async ({ page }) => {
    const { kept } = await slip(page);
    await page.getByRole('button', { name: '확정', exact: true }).click();
    await kind(page, 'ok');
    await expect(ta(page)).toHaveValue('a');
    expect(await kept()).toBe(1);
  });

  test('답을 잃은 뒤 되살리고 곧바로 확정해도, 확정되고 초안이 남는다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.goto(b.url());
    await loseReply(page, /\/draft$/);
    await ta(page).fill('답을 잃고 저장된 초안');
    await kind(page, 'fail');
    await ta(page).focus();
    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.type('a');
    await page.keyboard.press('Backspace');
    await restore(page).click();
    await page.getByRole('button', { name: '확정', exact: true }).click();
    await kind(page, 'ok');
    await expect(ta(page)).toHaveValue('a');
    expect((await versions(page, b)).filter((v) => v.includes('답을 잃고 저장된 초안'))).toHaveLength(1);
  });

  test('되살린 뒤 본문과 같은 글로 돌아와 초안을 버릴 때도 남는다', async ({ page }) => {
    const { kept } = await slip(page);
    await ta(page).fill('본문');
    await kind(page, 'ok');
    expect(await kept()).toBe(1);
  });

  test('되살린 글이 서버의 초안과 같으면 버전을 만들지 않는다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.goto(b.url());
    await ta(page).fill('저장된 초안');
    await kind(page, 'draft');
    const all = (await versions(page, b)).length;
    const sent = sentDrafts(page);
    await wipe(page);
    await restore(page).click();
    await expect(ta(page)).toHaveValue('저장된 초안');
    await kind(page, 'draft');
    await page.waitForTimeout(1_500);
    expect(sent).toEqual([]);
    expect(await versions(page, b)).toHaveLength(all);
    await page.getByRole('button', { name: '확정', exact: true }).click();
    await kind(page, 'ok');
    expect(await versions(page, b)).toHaveLength(all + 1);
  });

  test('한 글자씩 끝까지 지워도 지우기 시작할 때의 글을 되살린다', async ({ page }) => {
    const b = await book(page, '본문');
    await page.clock.install();
    await page.goto(b.url());
    await ta(page).fill('길게 쓴 글');
    await toEnd(page);
    for (let i = 0; i < 6; i++) await page.keyboard.press('Backspace');
    await expect(ta(page)).toHaveValue('');
    await restore(page).click();
    await expect(ta(page)).toHaveValue('길게 쓴 글');
    // 지우다 1초를 쉬면 거기까지가 고친 글이다.
    await toEnd(page);
    await page.keyboard.press('Backspace');
    await page.clock.runFor(1_100);
    await wipe(page);
    await restore(page).click();
    await expect(ta(page)).toHaveValue('길게 쓴 ');
  });

  test('조합·붙여넣기·실행 취소·되돌리기·AI 적용 뒤에도 비우기 직전의 글을 되살린다', async ({ page, context }) => {
    const b = await book(page, '첫 글');
    await fakeAi(page, 'AI 글');
    await page.goto(b.url());
    const back = async (text: string) => { await wipe(page); await restore(page).click(); await expect(ta(page)).toHaveValue(text); };

    const ime = await context.newCDPSession(page);
    await ta(page).focus();
    await toEnd(page);
    await ime.send('Input.imeSetComposition', { text: '하', selectionStart: 1, selectionEnd: 1 });
    await ime.send('Input.insertText', { text: '한' });
    await back('첫 글한');

    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.insertText('붙여 넣은 글');
    await back('붙여 넣은 글');

    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.insertText('취소할 글');
    await page.keyboard.press('ControlOrMeta+z');
    const undone = await ta(page).inputValue();
    expect(undone.trim()).not.toBe('');
    await back(undone);

    await ta(page).fill('고칠 문장.');
    await page.getByRole('button', { name: '확정', exact: true }).click();
    await kind(page, 'ok');
    await select(page, '고칠 문장.');
    await page.getByRole('toolbar').getByRole('button', { name: '다듬기' }).click();
    await page.getByRole('button', { name: '만들기' }).click();
    await page.getByRole('button', { name: '적용' }).click();
    await expect(ta(page)).toHaveValue('AI 글');
    await expect(ta(page)).toBeFocused(); // 글은 카드가 닫히기 전에 먼저 바뀐다 — 그때 누른 키는 원고에 닿지 않는다
    await back('AI 글');
    await kind(page, 'ok');

    await tab(page, '버전').click();
    await page.locator('#sw-vers li[data-rev]').last().locator('.sw-cmp').click();
    await page.getByRole('button', { name: '이 글로 되돌리기' }).click();
    await expect(page.locator('#sw-cmp')).toBeHidden();
    await expect(ta(page)).toHaveValue('첫 글');
    await back('첫 글');
  });

  test('충돌을 미루고 글을 다 지워도 비교하기로 돌아갈 수 있다', async ({ page }) => {
    const b = await book(page, '원래 글');
    await page.goto(b.url());
    await post(page, `${b.url()}/draft`, { content: '다른 탭의 글', base_version: '1', draft_version: '0' });
    await ta(page).fill('내 글');
    await expect(compare(page)).toBeFocused();
    await page.getByRole('button', { name: '나중에' }).click();
    await ta(page).fill('');
    await page.getByRole('button', { name: '비교하기' }).click();
    await takeTheirs(page);
    await expect(ta(page)).toHaveValue('다른 탭의 글');
    expect(await versions(page, b)).toContain('내 글');
  });

  for (const [what, path] of [['임시 저장', /\/draft$/], ['확정', /\/edit$/]] as const) {
    test(`${what}은 됐는데 답만 끊긴 뒤 더 써도 자기 글과 충돌하지 않는다`, async ({ page }) => {
      const b = await book(page, '본문');
      await page.goto(b.url());
      await loseReply(page, path);
      await ta(page).fill('답을 못 받은 글');
      if (what === '확정') await page.getByRole('button', { name: '확정', exact: true }).click();
      await kind(page, 'fail');
      await ta(page).fill('답을 못 받은 글에 더 쓴 글');
      await kind(page, 'draft');
      await expect(compare(page)).toHaveCount(0);
      await page.reload();
      await expect(ta(page)).toHaveValue('답을 못 받은 글에 더 쓴 글');
    });
  }

  test('이동이 늦어져도 입력은 저절로 풀리지 않고, 계속 쓰기를 고르면 이동을 멈춘다', async ({ page }) => {
    const b = await book(page, '첫 글', '둘째 절');
    // 화면의 1초를 0.1초로 줄인다.
    await page.addInitScript(() => { const real = window.setTimeout; window.setTimeout = ((f: () => void, ms = 0) => real(f, ms / 10)) as typeof setTimeout; });
    await page.goto(b.url());
    await page.route(`**${b.url(1)}`, () => new Promise(() => {}));
    // 이동이 끝나지 않은 동안에는 밖에서 물을 수 없다 — 이동 앞에서 시작한 스크립트 하나로 본다.
    const seen = await page.evaluate(async () => {
      const el = document.getElementById('sw-ta') as HTMLTextAreaElement, wait = (s: number) => new Promise((ok) => setTimeout(ok, s * 1000));
      document.querySelectorAll<HTMLElement>('#sw-eps a')[1].click();
      await wait(2);
      const before = el.readOnly;
      await wait(20);
      const after = el.readOnly, stay = document.querySelector<HTMLElement>('.sw-toast button');
      stay?.click();
      if (!stay) window.stop();
      return { before, after, label: stay?.textContent };
    });
    expect(seen).toEqual({ before: true, after: true, label: '여기서 계속 쓰기' });
    await expect(ta(page)).toBeFocused();
    await page.keyboard.type('남아서 쓴 글 ');
    await kind(page, 'draft');
    await expect(page).toHaveURL(b.url());
  });

  test('떠나는 사이 누른 되돌리기는 실행되지 않는다', async ({ page }) => {
    const b = await book(page, '첫 글', '둘째 절');
    await post(page, `${b.url()}/edit`, { content: '고친 글', base_version: '1' });
    await page.goto(b.url());
    await tab(page, '버전').click();
    await page.locator('.sw-cmp').last().click();
    await expect(page.getByRole('button', { name: '이 글로 되돌리기' })).toBeVisible();
    let reverted = false;
    page.on('request', (r) => { reverted ||= /\/revert\//.test(r.url()); });
    await page.route(`**${b.url(1)}`, async (r) => { await new Promise((ok) => setTimeout(ok, 1_000)); await r.continue(); });
    await page.evaluate(async () => {
      const revert = [...document.querySelectorAll<HTMLElement>('.sw-red button')].find((x) => x.textContent === '이 글로 되돌리기')!;
      document.querySelectorAll<HTMLElement>('#sw-eps a')[1].click();
      await new Promise((ok) => setTimeout(ok, 200));
      revert.click();
    });
    await expect(page).toHaveURL(b.url(1));
    expect(reverted).toBe(false);
    await page.goto(b.url());
    await expect(ta(page)).toHaveValue('고친 글');
  });

  test('충돌에서 고른 글을 저장하는 사이 닫고 더 쓰면, 고른 글을 덮지 않고 다시 견준다', async ({ page }) => {
    const b = await book(page, '원래 글');
    await page.goto(b.url());
    await post(page, `${b.url()}/draft`, { content: '다른 탭의 글', base_version: '1', draft_version: '0' });
    await ta(page).fill('내 글');
    await expect(compare(page)).toBeFocused();
    const reply = await hold(page, /\/draft$/);
    await page.getByRole('button', { name: '모두 저장된 글' }).click();
    await page.getByRole('button', { name: '고른 대로 저장' }).click();
    await reply.arrived;
    await page.keyboard.press('Escape');
    await ta(page).fill('내 글, 닫고 더 쓴 글');
    reply.go();
    await expect(compare(page)).toBeFocused();
    await expect(compare(page).locator('xpath=..')).toContainText('다른 탭의 글');
    expect(await versions(page, b)).toContain('내 글, 닫고 더 쓴 글');
  });

  test('확정의 답을 기다리는 동안 더 쓴 글을 옛 글로 덮지 않는다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.url());
    await ta(page).fill('확정할 글');
    const reply = await hold(page, /\/edit$/);
    await page.getByRole('button', { name: '확정' }).click();
    await reply.arrived;
    await ta(page).fill('확정할 글, 그사이 쓴 글');
    reply.go();
    await expect(state(page)).toContainText('임시 저장됨');
    await expect(ta(page)).toHaveValue('확정할 글, 그사이 쓴 글');
    expect(await versions(page, b)).toContain('확정할 글');
    await page.reload();
    await expect(ta(page)).toHaveValue('확정할 글, 그사이 쓴 글');
  });
});

// AI에 보내지 않기 (D-324). 모델은 부르지 않는다 — 스위치가 저장되고 화면이 그 상태를 말하는지만 본다.
test.describe('AI에 보내지 않기', () => {
  test.use({ storageState: ADMIN_STATE });
  test.beforeEach(async ({ context }) => {
    await context.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
  });

  async function post(page: Page, path: string, form: Record<string, string>) {
    const html = await (await page.request.get('/studio/new')).text();
    const csrf_token = html.match(/name="csrf_token" value="([^"]+)"/)![1];
    return page.request.post(path, { form: { csrf_token, ...form }, maxRedirects: 0 });
  }
  /** 인물 둘(하나는 비밀이 있다)·캐논·세계관·복선이 있는 책. */
  async function book(page: Page) {
    const res = await page.request.post('/studio', {
      form: { csrf_token: (await (await page.request.get('/studio/new')).text()).match(/name="csrf_token" value="([^"]+)"/)![1], title: `E2E숨김 ${uniq()}`, kind: 'fiction', model_preset: 'local' },
    });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/bible/character/add`, { name: '서이도', role: '폐역 관리인', personality: '무뚝뚝하다', secret: '승강장에서 하진을 봤다' });
    await post(page, `/studio/${pid}/bible/character/add`, { name: '문하진', role: '승객' });
    await post(page, `/studio/${pid}/bible/canon/add`, { statement: '밤 열차는 혼자 있을 때만 온다' });
    await post(page, `/studio/${pid}/bible/lore/add`, { kind: 'term', key: '수칙 7조', value: '역이 닫혔다고 말하지 말 것' });
    await post(page, `/studio/${pid}/threads/add`, { label: '두 번째 칸의 승객' });
    return pid;
  }
  const sw = (page: Page, name: string) => page.getByRole('switch', { name: `${name}, AI에 보내지 않기`, exact: true });
  const on = (page: Page, name: string) => expect(sw(page, name)).toHaveAttribute('aria-checked', 'true');
  const off = (page: Page, name: string) => expect(sw(page, name)).toHaveAttribute('aria-checked', 'false');

  test('스위치를 켜면 바로 저장되고, 설정 자료에는 보내지 않는다는 표시가 남는다', async ({ page }) => {
    const pid = await book(page);
    await page.goto(`/studio/${pid}/bible`);
    await expect(page.getByRole('tabpanel', { name: 'AI에 보내지 않기' })).toBeHidden();
    await page.getByRole('tab', { name: 'AI에 보내지 않기' }).click();
    await expect(page).toHaveURL(/#ai$/);
    await expect(page.getByRole('heading', { level: 1, name: 'AI에 보내지 않기' })).toBeVisible();

    // 비밀 칸은 처음부터 켜져 있다. 나머지는 꺼져 있다.
    await on(page, '서이도 비밀');
    await off(page, '서이도 역할');
    await off(page, '밤 열차는 혼자 있을 때만 온다');
    const person = page.locator('.bv-ppl', { hasText: '서이도' });
    await expect(person.locator('.bv-sum')).toHaveText('비밀 칸을 보내지 않음');
    await expect(page.locator('.bv-ppl', { hasText: '문하진' }).locator('.bv-sum')).toHaveText('모두 보냄');

    for (const name of ['밤 열차는 혼자 있을 때만 온다', '수칙 7조', '두 번째 칸의 승객', '서이도 역할']) {
      await sw(page, name).click();
      await on(page, name);
      await expect(sw(page, name)).toHaveText('보내지 않음');
    }
    await expect(person.locator('.bv-sum')).toHaveText('역할, 비밀 칸을 보내지 않음');

    // 다시 열어도 그대로다 — 화면만 바뀐 것이 아니다.
    await page.reload();
    await expect(page.getByRole('tab', { name: 'AI에 보내지 않기' })).toHaveAttribute('aria-selected', 'true');
    for (const name of ['밤 열차는 혼자 있을 때만 온다', '수칙 7조', '두 번째 칸의 승객', '서이도 역할', '서이도 비밀']) await on(page, name);
    await off(page, '서이도 성격');

    // 숨긴 항목은 설정 자료 탭에 그대로 보이고, 표시가 붙는다.
    await page.getByRole('tab', { name: '설정 자료' }).click();
    const canon = page.locator('#bv-p-set details', { hasText: '밤 열차는 혼자 있을 때만 온다' });
    await expect(canon.getByText('AI에 보내지 않음')).toBeVisible();
    await expect(page.locator('#bv-p-set details', { hasText: '서이도' }).first().getByText('AI에 보내지 않음')).toBeHidden();
    // 복선은 작품 바이블의 복선 탭에 있다 — 옛 주소로 가도 그 탭이 열린다 (D-326).
    await page.goto(`/studio/${pid}/threads`);
    await expect(page.locator('#bv-p-th li', { hasText: '두 번째 칸의 승객' }).getByText('AI에 보내지 않음')).toBeVisible();

    // 끄면 표시도 사라진다.
    await page.goto(`/studio/${pid}/bible#ai`);
    await sw(page, '밤 열차는 혼자 있을 때만 온다').click();
    await off(page, '밤 열차는 혼자 있을 때만 온다');
    await page.getByRole('tab', { name: '설정 자료' }).click();
    await expect(canon.getByText('AI에 보내지 않음')).toBeHidden();
  });

  test('인물 전체를 켜면 칸은 함께 켜진 채 잠기고, 끄면 칸마다의 값으로 돌아온다', async ({ page }) => {
    const pid = await book(page);
    await page.goto(`/studio/${pid}/bible#ai`);
    const person = page.locator('.bv-ppl', { hasText: '서이도' });
    await sw(page, '서이도 전체').click();
    await on(page, '서이도 전체');
    for (const name of ['서이도 역할', '서이도 성격', '서이도 비밀']) {
      await on(page, name);
      await expect(sw(page, name)).toBeDisabled();
    }
    await expect(person.locator('.bv-sum')).toHaveText('인물 전체를 보내지 않음');
    await page.getByRole('tab', { name: '설정 자료' }).click();
    await expect(page.locator('#bv-p-set details', { hasText: '서이도' }).first().getByText('AI에 보내지 않음')).toBeVisible();

    await page.reload();
    await page.getByRole('tab', { name: 'AI에 보내지 않기' }).click();
    await expect(sw(page, '서이도 역할')).toBeDisabled();
    await sw(page, '서이도 전체').click();
    await off(page, '서이도 전체');
    await off(page, '서이도 역할');
    await on(page, '서이도 비밀');
    await expect(sw(page, '서이도 역할')).toBeEnabled();
    await expect(person.locator('.bv-sum')).toHaveText('비밀 칸을 보내지 않음');
  });

  test('저장에 실패하면 스위치를 그대로 두고 알린다', async ({ page }) => {
    const pid = await book(page);
    await page.goto(`/studio/${pid}/bible#ai`);
    await page.route(/\/visibility$/, (r) => r.fulfill({ status: 500, body: 'oops' }));
    await sw(page, '수칙 7조').click();
    await expect(page.getByRole('alert')).toContainText('바꾸지 못했습니다.');
    await off(page, '수칙 7조');
    await expect(sw(page, '수칙 7조')).toHaveText('보냄');
    // 서버가 거절한 것도 같다(다른 탭에서 지운 항목).
    await page.unroute(/\/visibility$/);
    await page.route(/\/visibility$/, (r) => r.fulfill({ status: 404, contentType: 'application/json', body: '{"error":"not_found"}' }));
    await sw(page, '수칙 7조').click();
    await expect(page.getByRole('alert')).toBeVisible();
    await off(page, '수칙 7조');
    // 다시 누르면 되고, 알림은 사라진다.
    await page.unroute(/\/visibility$/);
    await sw(page, '수칙 7조').click();
    await on(page, '수칙 7조');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await page.reload();
    await on(page, '수칙 7조');
  });

  test('받아 둔 비평이 있으면 숨길 때 다시 받아야 한다고 알리고, 옛 비평은 퇴고에 쓰이지 않는다', async ({ page }) => {
    const pid = await book(page);
    await page.goto(`/studio/${pid}/bible#ai`);
    // 비평 없이 숨기면 알릴 것이 없다.
    await sw(page, '수칙 7조').click();
    await on(page, '수칙 7조');
    await expect(page.locator('#bv-msg')).toBeEmpty();
    // 서버가 비평이 있다고 답한 경우.
    await page.route(/\/visibility$/, async (r) => {
      const res = await r.fetch();
      await r.fulfill({ response: res, json: { ...(await res.json()), critiques_stale: true } });
    });
    await sw(page, '두 번째 칸의 승객').click();
    await on(page, '두 번째 칸의 승객');
    await expect(page.locator('#bv-msg')).toContainText('지금까지 받은 비평은 퇴고에 쓸 수 없습니다.');
    await page.goto(`/studio/${pid}/outline?err=crit_hidden`);
    await expect(page.getByText('비평을 다시 받아 주세요')).toBeVisible();
  });

  test('키보드만으로 탭을 옮기고 스위치를 바꾼다', async ({ page }) => {
    const pid = await book(page);
    await page.goto(`/studio/${pid}/bible`);
    const set = page.getByRole('tab', { name: '설정 자료' }), ai = page.getByRole('tab', { name: 'AI에 보내지 않기' });
    await set.focus();
    // 탭이 다섯이 됐다 (D-326) — 첫 탭에서 왼쪽으로 가면 끝 탭이고, 끝 탭에서 오른쪽으로 가면 첫 탭이다.
    await page.keyboard.press('ArrowLeft');
    await expect(ai).toBeFocused();
    await expect(ai).toHaveAttribute('aria-selected', 'true');
    await expect(set).toHaveAttribute('tabindex', '-1');
    await page.keyboard.press('ArrowRight');
    await expect(set).toBeFocused();
    await page.keyboard.press('End');
    await expect(ai).toBeFocused();
    // 탭 다음 초점은 첫 인물이고, 그 안의 스위치로 이어진다.
    await page.keyboard.press('Tab');
    await expect(page.locator('.bv-ppl summary').first()).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(sw(page, '서이도 전체')).toBeFocused();
    await page.keyboard.press('Space');
    await on(page, '서이도 전체');
    await expect(sw(page, '서이도 전체')).toBeFocused();
    await page.keyboard.press('Enter');
    await off(page, '서이도 전체');
    // 잠긴 칸은 건너뛴다 — 전체를 켠 뒤 다음 초점은 다음 인물이다.
    await page.keyboard.press('Space');
    await on(page, '서이도 전체');
    await page.keyboard.press('Tab');
    await expect(page.locator('.bv-ppl summary').nth(1)).toBeFocused();
  });

  test('390px 에서도 옆으로 넘치지 않고 스위치를 누를 수 있다', async ({ page }) => {
    const pid = await book(page);
    await post(page, `/studio/${pid}/bible/canon/add`, { statement: '띄어쓰기없이아주길게이어지는설정문장'.repeat(8) });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`/studio/${pid}/bible#ai`);
    await on(page, '서이도 비밀');
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    for (const b of await page.getByRole('switch').all()) {
      const box = (await b.boundingBox())!;
      expect(box.height).toBeGreaterThanOrEqual(44);
      expect(box.x + box.width).toBeLessThanOrEqual(390);
    }
    await sw(page, '서이도 성격').click();
    await on(page, '서이도 성격');
  });

  test('거둔 퇴고가 있으면 몇 건인지 알린다', async ({ page }) => {
    const pid = await book(page);
    await page.goto(`/studio/${pid}/bible#ai`);
    await page.route(/\/visibility$/, async (r) => {
      const res = await r.fetch();
      await r.fulfill({ response: res, json: { ...(await res.json()), critiques_stale: true, dropped_reviews: 2 } });
    });
    await sw(page, '수칙 7조').click();
    await on(page, '수칙 7조');
    await expect(page.locator('#bv-msg')).toContainText('지금까지 받은 비평은 퇴고에 쓸 수 없습니다.');
    await expect(page.locator('#bv-msg')).toContainText('기다리던 퇴고 2건은 돌리지 않습니다');
    // 거둔 것이 없으면 그 말은 하지 않는다.
    await page.unroute(/\/visibility$/);
    await sw(page, '두 번째 칸의 승객').click();
    await on(page, '두 번째 칸의 승객');
    await expect(page.locator('#bv-msg')).not.toContainText('돌리지 않습니다');
  });

  test('집필 화면은 숨긴 자료에 표시를 붙이고, AI가 읽는 것에서 뺀다', async ({ page }) => {
    const pid = await book(page);
    await post(page, `/studio/${pid}/outline/add`, { kind: 'chapter', title: '첫 장' });
    const parent_id = (await (await page.request.get(`/studio/${pid}/outline`)).text()).match(/name="parent_id" value="(\d+)"/)![1];
    await post(page, `/studio/${pid}/outline/add`, { kind: 'section', parent_id, title: '절 1' });
    const nid = ((await (await page.request.get(`/studio/${pid}/outline/status`)).json()) as { id: number }[])[0].id;
    const reads = (label: string) => page.locator('#sw-p-ai .reads li', { has: page.getByText(label, { exact: true }) }).locator('span').last();
    const badge = 'AI에 보내지 않음';

    await page.goto(`/studio/${pid}/node/${nid}`);
    await expect(page.locator('#sw-p-bible').getByText(badge)).toHaveCount(0);
    await page.getByRole('tab', { name: 'AI', exact: true }).click();
    await expect(reads('캐릭터')).toHaveText('2');
    await expect(reads('캐논')).toHaveText('1');
    await expect(reads('세계관 · 설정')).toHaveText('1');
    await expect(reads('복선')).toHaveText('1');

    // 설정 자료 화면에서 숨긴다 — 인물 하나 전체, 캐논, 복선, 그리고 다른 인물의 칸 하나.
    await page.goto(`/studio/${pid}/bible#ai`);
    for (const name of ['문하진 전체', '밤 열차는 혼자 있을 때만 온다', '두 번째 칸의 승객', '서이도 역할']) {
      await sw(page, name).click();
      await on(page, name);
    }
    await page.goto(`/studio/${pid}/node/${nid}`);
    const bible = page.locator('#sw-p-bible');
    await page.getByRole('tab', { name: '바이블', exact: true }).click(); // 마지막에 본 탭(AI)으로 열린다.
    // 숨긴 것도 그대로 보이고, 표시가 붙는다.
    await expect(bible.locator('details.who', { hasText: '문하진' }).getByText(badge)).toBeVisible();
    await expect(bible.locator('details.who', { hasText: '서이도' }).getByText(badge)).toHaveCount(0);
    await expect(bible.locator('li', { hasText: '밤 열차는 혼자 있을 때만 온다' }).getByText(badge)).toBeVisible();
    await expect(bible.locator('li', { hasText: '두 번째 칸의 승객' }).getByText(badge)).toBeVisible();
    await expect(bible.locator('li', { hasText: '수칙 7조' }).getByText(badge)).toHaveCount(0);
    await expect(bible.getByText(badge)).toHaveCount(3);
    // 칸만 숨긴 인물은 펼치면 어느 칸이 가지 않는지 알린다.
    await bible.locator('details.who', { hasText: '서이도' }).locator('summary').click();
    await expect(bible.getByText('역할, 비밀 칸을 보내지 않음')).toBeVisible();
    // 세는 것은 모델이 실제로 읽는 것뿐이다.
    await page.getByRole('tab', { name: 'AI', exact: true }).click();
    await expect(reads('캐릭터')).toHaveText('1');
    await expect(reads('캐논')).toHaveText('0');
    await expect(reads('세계관 · 설정')).toHaveText('1');
    await expect(reads('복선')).toHaveText('0');
    // 좁은 화면에서도 표시가 넘치지 않는다.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`/studio/${pid}/node/${nid}`);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  });

  test('설정 자료가 없으면 비어 있다고 알린다', async ({ page }) => {
    const res = await post(page, '/studio', { title: `E2E빈책 ${uniq()}`, kind: 'fiction', model_preset: 'local' });
    const pid = res.headers()['location'].match(/\/studio\/(\d+)/)![1];
    await page.goto(`/studio/${pid}/bible#ai`);
    await expect(page.getByText('적어 둔 설정 자료가 없습니다')).toBeVisible();
    await expect(page.getByRole('switch')).toHaveCount(0);
  });
});
