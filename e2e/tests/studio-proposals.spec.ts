import { test, expect, type Page } from '@playwright/test';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import type { AddressInfo } from 'node:net';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 원고에서 찾은 설정 카드 (D-325). 모델은 이 파일이 띄우는 가짜 서버가 흉내 낸다 — 서버의 찾기·판정·저장은 진짜다.
// STUDIO_SHOTS=폴더 를 주면 화면을 밝은·어두운, 1440·390 폭으로 그 폴더에 남긴다.

const STORY = [
  '청운역은 육 년 전에 폐역이 됐다.',
  '손잡이에 분실물 꼬리표가 묶여 있었다. 접수일은 내일이었다.',
  '"네. 내일 잃어버릴 거거든요."',
  '손전등 불빛 안에서 여자애의 그림자는 승강장 쪽이 아니라 레일 쪽으로 누워 있었다.',
  '이도는 그 이름을 매일 저녁 장부에 옮겨 적었다. 미수령, 문하진, 보관 기한 없음.',
].join('\n\n');
const XSS = '<img src=x onerror="window.__xss=1">';
const ITEMS = [
  { kind: 'character', name: '문하진', role: '승객, 열일곱 살', personality: '거침없다', quote: '“네. 내일 잃어버릴 거거든요.”' },
  { kind: 'canon', statement: '밤 열차를 타고 온 사람의 그림자는 불빛 쪽으로 눕는다', quote: '여자애의 그림자는 승강장 쪽이 아니라 레일 쪽으로 누워 있었다.' },
  { kind: 'lore', key: '미수령 장부', value: '주인이 찾아가지 않은 물건을 적는 장부', quote: '이도는 그 이름을 매일 저녁 장부에 옮겨 적었다.' },
  { kind: 'thread', label: '접수일이 내일인 꼬리표', quote: '접수일은 내일이었다.' },
  { kind: 'lore', key: XSS, value: '<script>window.__xss=2</script>', quote: '청운역은 육 년 전에 폐역이 됐다.' },
  { kind: 'character', name: '윤 역장', role: '전임자', quote: '윤 역장은 끝내 딸의 이름을 부르지 못했다.', status: 'accepted' },
  { kind: 'relation', from: '서이도', to: '문하진', quote: '청운역은 육 년 전에 폐역이 됐다.' },
];

test.describe('원고에서 설정 찾기', () => {
  test.use({ storageState: ADMIN_STATE });
  test.describe.configure({ mode: 'serial' });

  let llm: http.Server;
  let reply: unknown[] = ITEMS;
  let asked: string[] = [];
  let preset = '';

  /** 화면과 같은 세션으로 폼을 보낸다. */
  async function post(page: Page, url: string, form: Record<string, string>) {
    const html = await (await page.request.get('/studio/new')).text();
    const csrf_token = html.match(/name="csrf_token" value="([^"]+)"/)![1];
    return page.request.post(url, { form: { csrf_token, ...form }, headers: { accept: 'application/json', 'x-requested-with': 'fetch' } });
  }
  async function book(page: Page, ...bodies: string[]) {
    const res = await post(page, '/studio', { title: `E2E제안 ${uniq()}`, kind: 'fiction', model_preset: 'local' });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/outline/add`, { kind: 'chapter', title: '첫 장' });
    const parent_id = (await (await page.request.get(`/studio/${pid}/outline`)).text()).match(/name="parent_id" value="(\d+)"/)![1];
    for (const i of bodies.keys()) await post(page, `/studio/${pid}/outline/add`, { kind: 'section', parent_id, title: `절 ${i + 1}` });
    const rows: { id: number }[] = await (await page.request.get(`/studio/${pid}/outline/status`)).json();
    const ids = rows.map((r) => String(r.id));
    for (const [i, content] of bodies.entries())
      if (content) expect((await post(page, `/studio/${pid}/node/${ids[i]}/edit`, { content, base_version: '0' })).status()).toBe(200);
    return { pid, ids };
  }
  const bibleHtml = async (page: Page, pid: string) => (await page.request.get(`/studio/${pid}/bible`)).text();
  const cards = (page: Page) => page.locator('#sp-cards');
  const row = (page: Page, title: string) => cards(page).locator('button.row', { hasText: title });
  const opened = (page: Page) => cards(page).locator('.sp-pc.on');
  const toast = (page: Page) => page.locator('.sw-toast');

  /** 밝은·어두운 × 1440·390 캡처. 어두운 테마는 사이트의 dark 테마 파일을 그대로 건다. */
  async function shot(page: Page, name: string) {
    const dir = process.env.STUDIO_SHOTS;
    if (!dir) return;
    fs.mkdirSync(dir, { recursive: true });
    const size = page.viewportSize()!;
    const theme = page.locator('link[rel=stylesheet][href*="/themes/"]');
    const light = await theme.evaluate((el: HTMLLinkElement) => (el.dataset.light ??= el.getAttribute('href')!));
    for (const [w, h] of [[1440, 900], [390, 844]]) {
      await page.setViewportSize({ width: w, height: h });
      for (const [label, href] of [['밝은', light!], ['어두운', '/themes/dark/assets/style.css']]) {
        await theme.evaluate((el: HTMLLinkElement, to) => new Promise<void>((done) => {
          if (el.getAttribute('href') === to) return done();
          el.onload = () => done();
          el.setAttribute('href', to);
        }), href);
        await page.waitForTimeout(400); // 색이 바뀌는 전환이 끝난 뒤에 찍는다.
        await page.screenshot({ path: path.join(dir, `${name}-${w}-${label}.png`) });
      }
    }
    await theme.evaluate((el: HTMLLinkElement, to) => new Promise<void>((done) => { el.onload = () => done(); el.setAttribute('href', to); }), light);
    await page.setViewportSize(size);
  }

  test.beforeAll(async ({ browser, baseURL }) => {
    llm = http.createServer((req, res) => {
      let body = '';
      req.on('data', (c) => { body += c; });
      req.on('end', () => {
        asked.push(body);
        res.setHeader('content-type', 'application/json');
        res.end(JSON.stringify({ choices: [{ message: { content: JSON.stringify({ items: reply }) } }] }));
      });
    });
    await new Promise<void>((done) => llm.listen(0, '127.0.0.1', done));
    const port = (llm.address() as AddressInfo).port;
    // 기획 용도(studio_planner)에만 건다 — 다른 스튜디오 시험은 모델이 없는 채로 돈다.
    const ctx = await browser.newContext({ baseURL, storageState: ADMIN_STATE });
    const page = await ctx.newPage();
    const name = `e2e-제안-${uniq()}`;
    await post(page, '/admin/ai/preset', { name, provider: 'openai_compat', model: 'fake', base_url: `http://127.0.0.1:${port}/v1`, context_window: '32000', output_tokens: '4000' });
    const html = await (await page.request.get('/admin/ai')).text();
    preset = html.split(`<b>${name}</b>`)[1].match(/action="\/admin\/ai\/preset\/(\d+)"/)![1];
    await post(page, '/admin/ai/assign', { purpose: 'studio_planner', preset_id: preset });
    await ctx.close();
  });
  test.afterAll(async ({ browser, baseURL }) => {
    const ctx = await browser.newContext({ baseURL, storageState: ADMIN_STATE });
    const page = await ctx.newPage();
    await post(page, '/admin/ai/assign', { purpose: 'studio_planner', preset_id: '0' });
    if (preset) await post(page, `/admin/ai/preset/${preset}/delete`, {});
    await ctx.close();
    await new Promise((done) => llm.close(done));
  });
  test.beforeEach(async ({ context }) => {
    reply = ITEMS;
    asked = [];
    await context.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
  });

  test('찾기 → 한 장씩 추가·버리기. 누르기 전에는 바이블이 그대로다', async ({ page }) => {
    const b = await book(page, STORY, '둘째 회차의 글');
    await page.goto(`/studio/${b.pid}/proposals`);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('원고에서 설정 찾기');
    await expect(page.locator('#sp-ep')).toHaveText('1화 절 1');
    await expect(cards(page).getByText('아직 이 회차에서 찾아보지 않았습니다')).toBeVisible();
    await expect(cards(page).getByText(/호출 1회 · 입력 [\d,]+~[\d,]+토큰\(추정\)/)).toBeVisible();
    expect(asked, '예상은 모델을 부르지 않는다').toHaveLength(0);
    await shot(page, '없음');

    await page.getByRole('button', { name: '1화 원고에서 찾기' }).click();
    await expect(page.locator('#sp-msg')).toContainText('카드 6장을 찾았습니다. 형식이 맞지 않는 1장은 뺐습니다.');
    expect(asked).toHaveLength(1);
    await expect(page.locator('#sp-ep')).toHaveText('1화 절 1 · 찾은 카드 6장');
    await expect(page.locator('.sw-top .cnt')).toHaveText('남은 카드 6장');
    await expect(page.locator('#sw-eps a[aria-current] .s')).toHaveText('카드 6');
    // 첫 카드가 펼쳐져 있고 초점은 추가 단추에 있다.
    await expect(opened(page).getByRole('heading', { name: '문하진' })).toBeVisible();
    await expect(opened(page)).toContainText('승객, 열일곱 살');
    await expect(opened(page).locator('blockquote')).toHaveText('“네. 내일 잃어버릴 거거든요.”');
    const add = page.getByRole('button', { name: '문하진 바이블에 추가 (인물)' });
    await expect(add).toBeFocused();
    await shot(page, '기본');
    // 찾기만으로는 아무것도 들어가지 않는다.
    expect(await bibleHtml(page, b.pid)).not.toContain('문하진');

    // 키보드로 한 장 추가 — 그 한 장만 들어간다.
    await page.keyboard.press('Enter');
    await expect(toast(page)).toHaveText('‘문하진’을(를) 인물에 추가했습니다.');
    await expect(page.locator('.sw-top .cnt')).toHaveText('남은 카드 5장');
    await expect(page.locator('.bv-tabs [aria-current]')).toHaveText('원고에서 찾기5');
    const bible = await bibleHtml(page, b.pid);
    expect(bible.split('문하진').length - 1).toBeGreaterThan(0);
    expect(bible).not.toContain('미수령 장부');
    expect(bible).not.toContain('그림자는 불빛 쪽으로');
    // 다음 카드가 펼쳐지고 초점이 옮겨 간다.
    await expect(page.getByRole('button', { name: '밤 열차를 타고 온 사람의 그림자는 불빛 쪽으로 눕는다 바이블에 추가 (캐논)' })).toBeFocused();
    await page.getByRole('button', { name: '밤 열차를 타고 온 사람의 그림자는 불빛 쪽으로 눕는다 버리기' }).click();
    await expect(toast(page)).toHaveText('카드를 버렸습니다.');
    await expect(page.locator('.sw-top .cnt')).toHaveText('남은 카드 4장');
    expect(await bibleHtml(page, b.pid)).not.toContain('그림자는 불빛 쪽으로');

    // 모델이 낸 태그는 글자로 보인다. 실행되지 않는다.
    await row(page, XSS).click();
    await expect(opened(page).getByRole('heading')).toHaveText(XSS);
    await expect(opened(page)).toContainText('<script>window.__xss=2</script>');
    expect(await cards(page).locator('img, script').count()).toBe(0);
    expect(await page.evaluate(() => (window as unknown as { __xss?: number }).__xss)).toBeUndefined();

    // 원고에 없는 구절을 단 제안은 따로 묶이고, 추가 단추가 강조되지 않는다. 모델이 붙인 상태 칸은 무시됐다.
    await page.locator('.sp-quiet summary').click();
    await expect(page.locator('.sp-quiet summary')).toHaveText('원고에서 찾지 못한 인용 1장');
    await page.locator('.sp-quiet button.row', { hasText: '윤 역장' }).click();
    await expect(opened(page).getByText('확인 안 됨')).toBeVisible();
    await expect(opened(page).getByText('이 구절은 1화 원고에 없습니다. AI가 지어냈을 수 있습니다.')).toBeVisible();
    await expect(page.getByRole('button', { name: '윤 역장 바이블에 추가 (인물)' })).not.toHaveClass(/btn-primary/);
    expect(await bibleHtml(page, b.pid)).not.toContain('윤 역장');
    await shot(page, '못찾은인용');

    // 이미 있는 이름은 넣지 않고 카드를 남긴다.
    await post(page, `/studio/${b.pid}/bible/lore/add`, { kind: 'term', key: '미수령  장부' });
    await row(page, '미수령 장부').click();
    await page.getByRole('button', { name: '미수령 장부 바이블에 추가 (세계관)' }).click();
    await expect(opened(page).getByRole('alert')).toHaveText('같은 세계관이(가) 이미 있어 추가하지 않았습니다. 버려도 바이블은 그대로입니다.');
    await expect(page.getByRole('button', { name: '미수령 장부 버리기' })).toBeFocused();
    await expect(page.locator('.sw-top .cnt')).toHaveText('남은 카드 4장');
    await shot(page, '중복');
    await page.getByRole('button', { name: '미수령 장부 버리기' }).click();
    await expect(page.locator('.sw-top .cnt')).toHaveText('남은 카드 3장');

    // 새로 열어도 남은 카드는 그대로이고, 다시 뽑아도 버린 것·넣은 것은 돌아오지 않는다.
    const again = await (await post(page, `/studio/${b.pid}/node/${b.ids[0]}/extract`, {})).json();
    expect(again.added).toBe(0);
    await page.reload();
    await expect(page.locator('.sw-top .cnt')).toHaveText('남은 카드 3장');
    await expect(row(page, '밤 열차를 타고 온 사람의 그림자는')).toHaveCount(0);
    await expect(row(page, '미수령 장부')).toHaveCount(0);
    // 다른 회차에는 카드가 없다.
    await page.locator('#sw-eps a', { hasText: '절 2' }).click();
    await expect(page.locator('#sp-ep')).toHaveText('2화 절 2');
    await expect(page.locator('.sw-top .cnt')).toHaveText('');
    await expect(page.locator('#sw-eps a', { hasText: '절 1' }).locator('.s')).toHaveText('카드 3');
  });

  test('다 정하면 남은 카드가 없다고 알리고 다시 찾을 수 있다', async ({ page }) => {
    reply = ITEMS.slice(3, 4);
    const b = await book(page, STORY);
    await page.goto(`/studio/${b.pid}/proposals`);
    await page.getByRole('button', { name: '1화 원고에서 찾기' }).click();
    await page.getByRole('button', { name: '접수일이 내일인 꼬리표 바이블에 추가 (복선)' }).click();
    await expect(cards(page).getByText('남은 카드가 없습니다')).toBeVisible();
    await expect(page.locator('#sw-eps a[aria-current] .s')).toHaveText('');
    const rerun = page.getByRole('button', { name: '1화 원고에서 다시 찾기' });
    await expect(rerun).toBeFocused();
    await shot(page, '남은것없음');
    // 복선은 이 회차에 심은 것으로 들어간다.
    // 옛 복선 화면의 주소는 작품 바이블의 복선 탭으로 간다 (D-326).
    await page.goto(`/studio/${b.pid}/threads`);
    await expect(page).toHaveURL(new RegExp(`/studio/${b.pid}/bible#threads$`));
    await expect(page.locator('#bv-p-th li', { hasText: '접수일이 내일인 꼬리표' })).toContainText('1화에 심음');
    // 다시 찾아도 이미 넣은 것은 새 카드가 아니다.
    await page.goto(`/studio/${b.pid}/proposals`);
    await page.getByRole('button', { name: '1화 원고에서 다시 찾기' }).click();
    await expect(page.locator('#sp-msg')).toContainText('새로 찾은 설정이 없습니다.');
  });

  test('집필 화면 바이블 탭 — 근거 구절을 원고에 칠하고, 넣으면 바이블 보기에 나타난다', async ({ page }) => {
    const b = await book(page, STORY);
    expect((await (await post(page, `/studio/${b.pid}/node/${b.ids[0]}/extract`, {})).json()).added).toBe(6);
    await page.goto(`/studio/${b.pid}/proposals`);
    await opened(page).getByRole('link', { name: '원고에서 보기' }).click();
    await expect(page).toHaveURL(new RegExp(`/studio/${b.pid}/node/${b.ids[0]}#proposal-\\d+$`));
    await expect(page.getByRole('tab', { name: '바이블', exact: true })).toHaveAttribute('aria-selected', 'true');
    await expect(opened(page).getByRole('heading', { name: '문하진' })).toBeVisible();
    await expect(page.locator('#sp-bible')).toBeHidden();
    const painted = () => page.evaluate(() => [...(CSS.highlights.get('sw-quote') ?? [])].map((r) => (r as Range).toString()).join('|'));
    await expect.poll(painted).toBe('"네. 내일 잃어버릴 거거든요."');
    await shot(page, '집필화면안');
    // 다른 카드를 펼치면 그 구절로 바뀐다.
    await row(page, '접수일이 내일인 꼬리표').click();
    await expect.poll(painted).toBe('접수일은 내일이었다.');
    // 원고에 없는 구절은 칠하지 않는다.
    await page.locator('.sp-quiet summary').click();
    await page.locator('.sp-quiet button.row', { hasText: '윤 역장' }).click();
    await expect.poll(painted).toBe('');
    // 넣는다 — 장수가 줄고, 바이블 보기에 바로 나타난다. 쓰던 글은 건드리지 않는다.
    await page.locator('#sw-ta').evaluate((el: HTMLTextAreaElement) => { el.setRangeText(' 덧붙인 글.', el.value.length, el.value.length, 'end'); el.dispatchEvent(new Event('input', { bubbles: true })); });
    await row(page, '문하진').click();
    await page.getByRole('button', { name: '문하진 바이블에 추가 (인물)' }).click();
    await expect(page.getByRole('button', { name: '찾은 카드 5장' })).toBeVisible();
    await page.getByRole('button', { name: '바이블 보기' }).click();
    await expect(page.locator('#sp-view')).toBeHidden();
    await expect(page.locator('#sp-bible details.who', { hasText: '문하진' })).toBeVisible();
    await expect.poll(painted).toBe('');
    await expect(page.locator('#sw-ta')).toHaveValue(new RegExp('덧붙인 글\\.$'));
    // 넓게 보기는 이 회차의 찾기 화면이다.
    await page.getByRole('button', { name: '찾은 카드 5장' }).click();
    await expect(page.getByRole('link', { name: '넓게 보기' })).toHaveAttribute('href', `/studio/${b.pid}/proposals?node=${b.ids[0]}`);
    // 메뉴 띠에서는 바이블을 거쳐 간다.
    await page.locator('.sw-rail').getByRole('link', { name: '바이블' }).click();
    await expect(page.getByRole('link', { name: /^원고에서 찾기/ })).toHaveText('원고에서 찾기5');
    await page.getByRole('link', { name: /^원고에서 찾기/ }).click();
    await expect(page).toHaveURL(`/studio/${b.pid}/proposals`);
  });

  test('그 회차에 이미 다른 관계가 있으면 관계용 문구로 알린다', async ({ page }) => {
    const { pid, ids } = await book(page, STORY);
    for (const name of ['서이도', '문하진']) await post(page, `/studio/${pid}/bible/character/add`, { name });
    reply = ['역무원과 승객', '지키지 못한 아이'].map((label) => ({ kind: 'relation', from: '서이도', to: '문하진', label, quote: '청운역은 육 년 전에 폐역이 됐다.' }));
    expect((await post(page, `/studio/${pid}/node/${ids[0]}/extract`, {})).status()).toBe(200);
    await page.goto(`/studio/${pid}/proposals?node=${ids[0]}`);
    const add = cards(page).getByRole('button', { name: /추가/ });
    await add.first().click();
    await expect(toast(page)).toContainText('서이도 → 문하진');
    await add.first().click();
    await expect(cards(page).getByRole('alert')).toHaveText('이 회차에서 시작하는 두 사람의 관계가 이미 있어 추가하지 않았습니다. 관계 탭에서 고치거나 이 카드를 버리세요.');
  });

  test('찾지 못한 까닭과 읽지 못한 분량을 알린다', async ({ page }) => {
    const b = await book(page, STORY);
    await page.goto(`/studio/${b.pid}/proposals`);
    await page.route('**/extract', (r) => (new URLSearchParams(r.request().postData()!).get('estimate') ? r.fallback() : r.fulfill({ json: { error: 'quota' } })));
    await page.getByRole('button', { name: '1화 원고에서 찾기' }).click();
    await expect(page.getByRole('alert')).toHaveText('설정을 찾지 못했습니다. 오늘 쓸 수 있는 AI 사용량을 다 썼습니다. 내일 다시 할 수 있습니다. 원고와 바이블은 그대로입니다.');
    await expect(page.getByRole('button', { name: '1화 원고에서 찾기' })).toBeEnabled();
    await shot(page, '한도초과');
    await page.unroute('**/extract');
    // 서버에 닿지 못해도 멈추지 않고 알린다.
    await page.route('**/extract', (r) => r.abort());
    await page.getByRole('button', { name: '1화 원고에서 찾기' }).click();
    await expect(page.getByRole('alert')).toContainText('서버에 닿지 못했습니다.');
    await page.unroute('**/extract');
    await page.route('**/extract', async (r) => {
      const res = await r.fetch();
      await r.fulfill({ response: res, json: { ...(await res.json()), unread: 1240 } });
    });
    await page.getByRole('button', { name: '1화 원고에서 찾기' }).click();
    await expect(page.locator('.sp-note.warn')).toHaveText('1화의 뒤 1,240자는 읽지 못했습니다. 원고가 길어 앞부분에서만 설정을 찾았습니다.');
    await shot(page, '원고김');
    // 글이 없는 회차는 뽑을 수 없다고 알린다.
    const empty = await book(page, '');
    await page.goto(`/studio/${empty.pid}/proposals`);
    await expect(cards(page).getByText('확정한 원고가 없습니다.')).toBeVisible();
    await expect(page.getByRole('button', { name: '1화 원고에서 찾기' })).toBeDisabled();
  });

  test('누른 단추가 사라지는 길에서도 초점이 남고, 단추 문구는 찾아본 일을 따른다', async ({ page }) => {
    const b = await book(page, STORY);
    const lost = () => page.evaluate(() => document.activeElement === document.body || document.activeElement === null);
    // 새 카드가 없어도 찾아본 것이다. 새로 열어도 "다시 찾기"다.
    reply = [];
    await page.goto(`/studio/${b.pid}/proposals`);
    await page.getByRole('button', { name: '1화 원고에서 찾기' }).click();
    await expect(page.locator('#sp-msg')).toContainText('새로 찾은 설정이 없습니다.');
    await expect(page.getByRole('button', { name: '1화 원고에서 다시 찾기' })).toBeFocused();
    await page.reload();
    await expect(page.getByRole('button', { name: '1화 원고에서 다시 찾기' })).toBeVisible();
    await expect(page.getByRole('button', { name: '1화 원고에서 찾기' })).toHaveCount(0);

    // 찾기가 실패했다 — 초점은 다시 누를 단추에 있다.
    await page.route('**/extract', (r) => (new URLSearchParams(r.request().postData()!).get('estimate') ? r.fallback() : r.fulfill({ json: { error: 'fail' } })));
    await page.getByRole('button', { name: '1화 원고에서 다시 찾기' }).focus();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('alert')).toContainText('설정을 찾지 못했습니다.');
    await expect(page.getByRole('button', { name: '1화 원고에서 다시 찾기' })).toBeFocused();
    expect(await lost()).toBe(false);
    await page.unroute('**/extract');

    // 다른 탭에서 이미 버린 카드를 눌렀다 — 목록을 새로 받고 초점은 다음 카드로 간다.
    reply = ITEMS.slice(0, 2);
    await page.keyboard.press('Enter');
    const add = page.getByRole('button', { name: '문하진 바이블에 추가 (인물)' });
    await expect(add).toBeFocused();
    const id = await add.getAttribute('data-add');
    expect((await post(page, `/studio/${b.pid}/proposals/${id}/dismiss`, {})).status()).toBe(200);
    await page.keyboard.press('Enter');
    await expect(toast(page)).toHaveText('다른 곳에서 이미 정한 카드입니다. 목록을 새로 받았습니다.');
    await expect(row(page, '문하진')).toHaveCount(0);
    await expect(page.getByRole('button', { name: '밤 열차를 타고 온 사람의 그림자는 불빛 쪽으로 눕는다 바이블에 추가 (캐논)' })).toBeFocused();

    // 카드를 정한 뒤 목록을 다시 받지 못했다 — 초점은 "다시 불러오기"에 가고, 눌러도 실패하면 그 자리에 남는다.
    const fact = await page.locator('[data-add]').getAttribute('data-add');
    expect((await post(page, `/studio/${b.pid}/proposals/${fact}/dismiss`, {})).status()).toBe(200);
    await page.route('**/node/*/proposals', (r) => r.abort());
    await page.keyboard.press('Enter');
    const retry = page.getByRole('button', { name: '다시 불러오기' });
    await expect(page.getByRole('alert')).toContainText('카드를 불러오지 못했습니다.');
    await expect(retry).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(retry).toBeFocused();
    expect(await lost()).toBe(false);
    // 다시 되면 남은 것이 없다고 알리고 초점은 다시 찾기 단추로 간다.
    await page.unroute('**/node/*/proposals');
    await page.keyboard.press('Enter');
    await expect(cards(page).getByText('남은 카드가 없습니다')).toBeVisible();
    await expect(page.getByRole('button', { name: '1화 원고에서 다시 찾기' })).toBeFocused();
  });

  test('휴대폰 폭 — 넘치지 않고, 회차 목록을 열어 옮겨 간다', async ({ page }) => {
    const b = await book(page, STORY, '둘째 회차의 글');
    await post(page, `/studio/${b.pid}/node/${b.ids[0]}/extract`, {});
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`/studio/${b.pid}/proposals`);
    await expect(opened(page).getByRole('heading', { name: '문하진' })).toBeVisible();
    const fits = () => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);
    expect(await fits()).toBe(true);
    // 단추는 손가락으로 누를 만한 크기다.
    const box = await page.getByRole('button', { name: '문하진 바이블에 추가 (인물)' }).boundingBox();
    expect(box!.height).toBeGreaterThanOrEqual(44);
    await page.getByRole('button', { name: '회차 목록 열기' }).click();
    await expect(page.locator('#sw-eps a[aria-current]')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: '회차 목록 열기' })).toBeFocused();
    await page.getByRole('button', { name: '회차 목록 열기' }).click();
    await page.locator('#sw-eps a', { hasText: '절 2' }).click();
    await expect(page.locator('#sp-ep')).toHaveText('2화 절 2');
    // 집필 화면의 패널 안에서도 넘치지 않는다.
    await page.goto(`/studio/${b.pid}/node/${b.ids[0]}#proposals`);
    await expect(opened(page).getByRole('heading', { name: '문하진' })).toBeVisible();
    expect(await fits()).toBe(true);
  });

  test('스크립트가 없으면 쓸 수 없다고 알리고 바이블로 보낸다', async ({ page, browser, baseURL }) => {
    const b = await book(page, STORY);
    const ctx = await browser.newContext({ baseURL, storageState: ADMIN_STATE, javaScriptEnabled: false });
    const plain = await ctx.newPage();
    await plain.goto(`/studio/${b.pid}/proposals`);
    await expect(plain.getByText('이 화면은 스크립트가 켜져 있어야 쓸 수 있습니다.')).toBeVisible();
    await expect(plain.locator('.sp-note a')).toHaveAttribute('href', `/studio/${b.pid}/bible`);
    // 집필 화면은 그대로 읽힌다 — 카드 전환 단추만 없다.
    await plain.goto(`/studio/${b.pid}/node/${b.ids[0]}`);
    await expect(plain.locator('.sp-seg')).toBeHidden();
    await expect(plain.locator('#sw-ta')).toHaveValue(STORY);
    await ctx.close();
  });
});
