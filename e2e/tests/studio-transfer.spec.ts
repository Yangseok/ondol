import { test, expect, type Page } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 원고 가져오기 · 내보내기 (D-328). 파일은 진짜로 올리고 받는다.
// STUDIO_SHOTS=폴더 를 주면 화면을 밝은·어두운, 1440·390 폭으로, STUDIO_SAMPLES=폴더 를 주면 받은 파일을 남긴다.

const NAMES = ['장마가 끝난 역', '젖은 승차권', '역무실의 두 번째 열쇠', '이름 없는 정기권', '새벽 네 시의 방송', '돌아오지 않는 우산'];
const EPISODES = [
  '작가의 말. 본편보다 삼 년 앞선 이야기입니다.',
  ...NAMES.map((n, i) => `제${i + 1}화 ${n}\n\n${n} — 이도는 장부를 덮고 창밖을 보았다. <b>제3화를 보고 나서야</b> 안내등이 깜박였다.\n\n${'승강장에는 아무도 없었다. '.repeat(40 + i * 7)}`),
].join('\n\n');
const file = (name: string, text: string | Buffer) => ({ name, mimeType: 'text/plain', buffer: Buffer.from(text) });

test.describe('원고 가져오기 · 내보내기', () => {
  test.use({ storageState: ADMIN_STATE });

  /** 화면과 같은 세션으로 폼을 보낸다. */
  async function post(page: Page, url: string, form: Record<string, string>) {
    const html = await (await page.request.get('/studio/new')).text();
    const csrf_token = html.match(/name="csrf_token" value="([^"]+)"/)![1];
    return page.request.post(url, { form: { csrf_token, ...form }, headers: { accept: 'application/json', 'x-requested-with': 'fetch' } });
  }
  /** 쓴 회차 둘이 있는 책. */
  async function book(page: Page) {
    const title = `폐역 & <관리인> ${uniq()}`;
    const res = await post(page, '/studio', { title, kind: 'fiction', model_preset: 'local' });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/outline/add`, { kind: 'chapter', title: '첫 장' });
    const parent_id = (await (await page.request.get(`/studio/${pid}/outline`)).text()).match(/name="parent_id" value="(\d+)"/)![1];
    for (const t of ['막차', '장부']) await post(page, `/studio/${pid}/outline/add`, { kind: 'section', parent_id, title: t });
    const ids = (await rows(page, pid)).map((r) => String(r.id));
    for (const id of ids) expect((await post(page, `/studio/${pid}/node/${id}/edit`, { content: `있던 글 ${id}`, base_version: '0' })).status()).toBe(200);
    return { pid, ids, title };
  }
  const rows = async (page: Page, pid: string): Promise<{ id: number }[]> => (await page.request.get(`/studio/${pid}/outline/status`)).json();
  const count = (page: Page) => page.locator('#tr-count');
  const alertBox = (page: Page) => page.locator('#tr-msg').getByRole('alert');

  async function theme(page: Page, dark: boolean) {
    await page.locator('link[rel=stylesheet][href*="/themes/"]').evaluate((el: HTMLLinkElement, dark) => new Promise<void>((done) => {
      const to = dark ? '/themes/dark/assets/style.css' : (el.dataset.light ??= el.getAttribute('href')!);
      el.dataset.light ??= el.getAttribute('href')!;
      if (el.getAttribute('href') === to) return done();
      el.onload = () => done();
      el.setAttribute('href', to);
    }), dark);
    await page.waitForTimeout(400);
  }
  async function shot(page: Page, name: string) {
    const dir = process.env.STUDIO_SHOTS;
    if (!dir) return;
    fs.mkdirSync(dir, { recursive: true });
    const size = page.viewportSize()!;
    for (const [w, h] of [[1440, 900], [390, 844]]) {
      await page.setViewportSize({ width: w, height: h });
      for (const dark of [false, true]) {
        await theme(page, dark);
        await page.screenshot({ path: path.join(dir, `${name}-${w}-${dark ? '어두운' : '밝은'}.png`) });
      }
    }
    await theme(page, false);
    await page.setViewportSize(size);
  }
  /** 화면에 보이는 글자마다 바탕과의 대비를 세어(WCAG 2.x) 4.5 에 못 미치는 것을 돌려준다. 못 쓰는 단추는 뺀다. */
  async function faint(page: Page, within: string) {
    return page.locator(within).evaluate((root) => {
      const rgba = (c: string) => { const m = c.match(/[\d.]+/g)!.map(Number); return [m[0], m[1], m[2], m[3] ?? 1]; };
      const over = (top: number[], under: number[]) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
      const lum = (c: number[]) => { const [r, g, b] = c.map((v) => { const x = v / 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
      const bad: string[] = [];
      let seen = 0;
      for (const el of root.querySelectorAll<HTMLElement>('*')) {
        const text = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent!.trim()).join('');
        if (!text || !el.checkVisibility() || el.closest(':disabled, [data-off] .btn, noscript')) continue;
        const layers: number[][] = [];
        for (let n: Element | null = el; n; n = n.parentElement) {
          const bg = rgba(getComputedStyle(n).backgroundColor);
          if (bg[3] > 0) layers.push(bg);
          if (bg[3] === 1) break;
        }
        const back = layers.reduceRight((under, top) => over(top, under), [255, 255, 255, 1]);
        const [hi, lo] = [lum(over(rgba(getComputedStyle(el).color), back)), lum(back)].sort((a, b) => b - a);
        const ratio = (hi + 0.05) / (lo + 0.05);
        seen++;
        if (ratio < 4.5) bad.push(`${text.slice(0, 20)} ${ratio.toFixed(2)}`);
      }
      return seen ? bad : ['글자가 없다'];
    });
  }
  /** 이 화면이 세 폭에서 옆으로 넘치지 않고, 두 테마에서 읽히는지. */
  async function fits(page: Page, panel: string) {
    const size = page.viewportSize()!;
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 844 });
      const wide = await page.evaluate(() => [...document.querySelectorAll<HTMLElement>('.sw-main *')]
        .filter((e) => e.checkVisibility() && !e.closest('.tr-sr') && e.getBoundingClientRect().right > innerWidth + 1).map((e) => e.className || e.tagName));
      expect(wide, `${width}`).toEqual([]);
      if (width < 800) {
        const small = await page.locator(panel).evaluate((r) => [...r.querySelectorAll<HTMLElement>('button, a.btn, .tr-pills label')].filter((e) => e.checkVisibility() && e.getBoundingClientRect().height < 43.5).map((e) => e.textContent));
        expect(small, `${width} — 손가락으로 누를 크기`).toEqual([]);
      }
    }
    await page.setViewportSize(size);
    for (const dark of [false, true]) {
      await theme(page, dark);
      expect(await faint(page, panel), dark ? '어두운' : '밝은').toEqual([]);
    }
    await theme(page, false);
  }

  test.beforeEach(async ({ context, page }) => {
    await context.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
    page.on('pageerror', (e) => { throw e; });
  });

  test('파일을 고르면 나눈 결과를 보이고, 눌러야 들어간다', async ({ page }) => {
    const b = await book(page);
    await page.goto(`/studio/${b.pid}`);
    await page.locator('.sw-rail').getByRole('link', { name: '가져오기' }).click();
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('원고 가져오기');
    await expect(page.locator('.sw-rail [aria-current]')).toHaveText('가져오기');
    await expect(page.locator('.sw-top .bt')).toHaveText('가져오기 · 내보내기');
    await fits(page, '#tr-p-in');
    await shot(page, '가져오기-고르기전');

    await page.locator('#tr-file').setInputFiles(file('청운역_외전_모음.txt', EPISODES));
    await expect(count(page)).toHaveText('회차 7개로 나눴습니다빠진 줄 없음');
    await expect(count(page)).toBeFocused();
    const items = page.locator('#tr-list li:not(.ch)');
    await expect(items).toHaveCount(7);
    await expect(page.locator('#tr-list .ch')).toHaveText(['장 · 청운역_외전_모음']);
    await expect(items.nth(0)).toContainText('첫 제목 앞의 글');
    await expect(items.nth(1).locator('.n')).toHaveText('4');
    await expect(items.nth(1).locator('.ttl')).toHaveText('제1화 장마가 끝난 역');
    await expect(items.nth(1)).toContainText('<b>제3화를 보고 나서야</b>'); // 글자로만 그린다
    await expect(page.locator('#tr-info')).toContainText('UTF-8 · ');
    await expect(page.locator('#tr-public')).toBeEmpty();
    await expect(page.locator('#tr-where')).toHaveText('2화 뒤에 초안으로 들어갑니다.');
    await fits(page, '#tr-p-in');
    await shot(page, '가져오기-미리보기');

    // 기준을 바꾸면 초점은 그 자리에 남고 결과만 바뀐다.
    await page.locator('[name=tr-rule][value=auto]').focus();
    for (let i = 0; i < 4; i++) await page.keyboard.press('ArrowRight');
    await expect(items).toHaveCount(1);
    await expect(items.first().locator('.ttl')).toHaveText('청운역_외전_모음');
    await expect(page.locator('[name=tr-rule][value=none]')).toBeFocused();
    await page.locator('.tr-pills label', { hasText: '회차 제목' }).click();
    await expect(items).toHaveCount(7);
    expect(await rows(page, b.pid), '아직 아무것도 들어가지 않았다').toHaveLength(2);

    await page.getByRole('button', { name: '회차 7개 가져오기' }).click();
    await expect(page.locator('#tr-done-h')).toHaveText('회차 7개를 가져왔습니다');
    await expect(page.locator('#tr-done-h')).toBeFocused();
    await expect(page.locator('#tr-done')).toContainText('3화부터 9화까지 초안으로 들어갔습니다.');
    await expect(page.locator('#tr-done')).toContainText('요약이 없는 회차가 7개입니다. AI는 이 회차들의 요약 대신 본문의 앞뒤 일부만 참고합니다.');
    await fits(page, '#tr-p-in');
    await shot(page, '가져오기-적용뒤');
    const after = await rows(page, b.pid);
    expect(after.slice(0, 2).map((r) => String(r.id))).toEqual(b.ids);
    expect(after).toHaveLength(9);
    await page.getByRole('link', { name: '목차에서 보기' }).click();
    await expect(page.locator('body')).toContainText('제6화 돌아오지 않는 우산');
    // 집필 화면의 버전 이력에 어디서 온 글인지 남는다.
    await page.goto(`/studio/${b.pid}/node/${after[3].id}`);
    expect(await page.locator('#sw-text, textarea[name=content]').first().inputValue()).toContain('장마가 끝난 역 — 이도는');
    await expect(page.locator('body')).toContainText('파일에서 가져옴');
  });

  test('전체 공개 중인 작품은 공개 범위를 먼저 알린다', async ({ page }) => {
    const b = await book(page);
    await post(page, `/studio/${b.pid}/publish/reader`, { public: 'on', upto: '' });
    await page.goto(`/studio/${b.pid}/import`);
    await page.locator('#tr-file').setInputFiles(file('외전.md', '# 하나\n글\n# 둘\n글'));
    await expect(page.locator('#tr-public')).toContainText('이 작품은 전체 공개 중입니다.');
    await expect(page.locator('#tr-public')).toContainText('지금 있는 2화까지로 정합니다.');
    await expect(page.locator('#tr-public')).toContainText('가져오는 회차 제목과 장 제목은 독자 목차에 바로 보입니다. 장 제목은 파일 이름으로 만든 ‘외전’입니다.');
    await fits(page, '#tr-p-in');
    await shot(page, '가져오기-전체공개');
    await page.locator('#tr-ok').click();
    await expect(page.locator('#tr-done')).toContainText('공개 범위는 2화까지입니다.');
    await page.goto(`/studio/${b.pid}/publish`);
    await expect(page.locator('input[name=upto]')).toHaveValue('2');
    await post(page, `/studio/${b.pid}/publish/reader`, {});
  });

  test('일부만 공개한 작품도 제목이 독자에게 보인다고 알린다', async ({ page, browser, baseURL }) => {
    const b = await book(page);
    await post(page, `/studio/${b.pid}/publish/reader`, { public: 'on', upto: '1' });
    await page.goto(`/studio/${b.pid}/import`);
    await page.locator('#tr-file').setInputFiles(file('3권_초고_반려본.txt', '제1화 범인은 역장\n글\n제2화 끝\n글'));
    const notice = page.locator('#tr-public');
    await expect(notice).toContainText('이 작품은 공개 중입니다. 가져오는 회차 제목과 장 제목은 독자 목차에 바로 보입니다. 장 제목은 파일 이름으로 만든 ‘3권_초고_반려본’입니다.');
    await expect(notice).not.toContainText('공개 범위');
    await fits(page, '#tr-p-in');
    await shot(page, '가져오기-일부공개');
    await page.locator('#tr-ok').click();
    await expect(page.locator('#tr-done')).toContainText('회차 제목과 장 제목은 지금 독자 목차에 보입니다.');
    await expect(page.locator('#tr-done-pub')).toBeHidden();
    await fits(page, '#tr-p-in');
    await shot(page, '가져오기-적용뒤-일부공개');
    // 알린 대로다 — 손님에게 제목은 보이고 글은 열리지 않는다.
    const guest = await (await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } })).newPage();
    await guest.goto(`/books/${b.pid}`);
    await expect(guest.locator('body')).toContainText('제1화 범인은 역장');
    await expect(guest.locator('body')).toContainText('3권_초고_반려본');
    const added = (await rows(page, b.pid))[2].id;
    expect((await guest.request.get(`/books/${b.pid}/${added}`)).status()).toBe(404);
    await guest.context().close();
    await post(page, `/studio/${b.pid}/publish/reader`, {});
  });

  test('회차 없는 공개 작품 — 발행 화면에서 그대로 저장해도 아무 회차도 열리지 않는다', async ({ page, browser, baseURL }) => {
    const res = await post(page, '/studio', { title: `빈 공개 ${uniq()}`, kind: 'fiction', model_preset: 'local' });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/publish/reader`, { public: 'on', upto: '' });
    await page.goto(`/studio/${pid}/import`);
    await page.locator('#tr-file').setInputFiles(file('외전.txt', EPISODES));
    await expect(page.locator('#tr-public')).toContainText('아직 아무 회차도 공개하지 않습니다. 공개할 회차는 발행 화면에서 정하세요.');
    await page.locator('#tr-ok').click();
    await expect(page.locator('#tr-done')).toContainText('아직 공개한 회차는 없습니다.');
    await page.getByRole('link', { name: '발행 화면에서 공개 범위 정하기' }).click();
    await expect(page.locator('#pub-none')).toHaveText('공개한 회차 없음(0)');
    await expect(page.locator('input[name=upto]')).toHaveValue('0');
    await page.locator('#pub-none').scrollIntoViewIfNeeded();
    await shot(page, '발행-공개한회차없음');
    await page.getByRole('button', { name: '공개 설정 저장' }).click();
    await page.waitForLoadState();
    await expect(page.locator('input[name=upto]')).toHaveValue('0');
    const guest = await (await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } })).newPage();
    for (const r of await rows(page, pid)) expect((await guest.request.get(`/books/${pid}/${r.id}`)).status()).toBe(404);
    // 빈칸은 전처럼 전체 공개다.
    await page.locator('input[name=upto]').fill('');
    await page.getByRole('button', { name: '공개 설정 저장' }).click();
    await expect(page.locator('#pub-none')).toHaveCount(0);
    await expect(page.locator('input[name=upto]')).toHaveValue('');
    expect((await guest.request.get(`/books/${pid}/${(await rows(page, pid))[0].id}`)).status()).toBe(200);
    await guest.context().close();
    await post(page, `/studio/${pid}/publish/reader`, {});
  });

  test('내보낸 마크다운을 다시 가져오면 장이 살고, 넣지 않는 줄을 말한다', async ({ page }) => {
    const b = await book(page);
    const md = await (await page.request.get(`/studio/${b.pid}/export/markdown`)).text();
    await page.goto(`/studio/${b.pid}/import`);
    await page.locator('#tr-file').setInputFiles(file('내 책.md', md));
    await expect(page.locator('#tr-list li')).toHaveCount(3);
    await expect(page.locator('#tr-list .ch')).toHaveText(['장 · 첫 장']);
    await expect(page.locator('#tr-left')).toHaveText(`작품 제목과 소개로 보이는 줄은 넣지 않습니다: ${b.title}`);
    await expect(count(page)).toHaveText('회차 2개로 나눴습니다');
    await fits(page, '#tr-p-in');
    await shot(page, '가져오기-장있는원고');
  });

  test('받지 못하는 파일은 까닭을 말하고 고르는 자리로 돌아온다', async ({ page }) => {
    const b = await book(page);
    await page.goto(`/studio/${b.pid}/import`);
    const input = page.locator('#tr-file');
    const zip = Buffer.from('PK\x03\x04\x14\0\0\0\b\0외전', 'latin1');
    for (const [name, f, says] of [
      ['형식오류', file('외전_최종.txt', zip), '외전_최종.txt의 글자를 읽을 수 없습니다. 아무것도 가져오지 않았습니다.'],
      ['너무큼', file('전집.txt', Buffer.alloc(5 * 1024 * 1024 + 1, 'a')), '파일이 5MB보다 큽니다.'],
      ['', file('빈.txt', ' \r\n'), '파일에 글이 없습니다.'],
      ['', file('원고.docx', zip), '원고.docx은(는) 가져올 수 없는 형식입니다.'],
      ['', file('긴.txt', '가'.repeat(100_001)), '‘긴’의 글이 10만 자를 넘습니다.'],
      ['', file('많은.txt', Array.from({ length: 1001 }, (_, i) => `제${i + 1}화\n글`).join('\n')), '회차가 1,001개로 나뉘었습니다.'],
    ] as const) {
      await input.setInputFiles(f);
      await expect(alertBox(page)).toContainText(says);
      await expect(input).toBeFocused();
      await expect(page.locator('#tr-view')).toBeHidden();
      if (name) { await fits(page, '#tr-p-in'); await shot(page, `가져오기-${name}`); }
    }
    // 회차가 많아도 가져오기 단추는 화면 아래에 붙어 있다.
    const size = page.viewportSize()!;
    await input.setInputFiles(file('많은.txt', Array.from({ length: 200 }, (_, i) => `제${i + 1}화\n글`).join('\n')));
    for (const width of [390, 1440]) {
      await page.setViewportSize({ width, height: 844 });
      await page.evaluate(() => scrollTo(0, 0));
      await expect(page.locator('.tr-act')).toBeInViewport({ ratio: 0.99 });
    }
    await page.setViewportSize(size);
    await page.locator('#tr-re').click();
    await expect(input).toBeFocused();
    // 업로드 상한이 더 작은 서버는 JSON 이 아닌 413 을 답한다 — 그래도 까닭은 크기다.
    await page.route('**/import/preview?*', (r) => r.fulfill({ status: 413, contentType: 'text/html', body: '<h1>413</h1>' }), { times: 1 });
    await input.setInputFiles(file('외전.txt', EPISODES));
    await expect(alertBox(page)).toContainText('파일이 5MB보다 큽니다.');
    // 같은 파일을 다시 골라도 다시 읽는다. 맞는 파일을 고르면 알림이 사라진다.
    await input.setInputFiles(file('외전.txt', EPISODES));
    await expect(count(page)).toBeVisible();
    await expect(alertBox(page)).toHaveCount(0);
    expect(await rows(page, b.pid)).toHaveLength(2);
  });

  test('미리보기 뒤 파일이 바뀌거나 막히면 넣지 않는다', async ({ page }, info) => {
    const b = await book(page);
    await page.goto(`/studio/${b.pid}/import`);
    const input = page.locator('#tr-file');
    const ok = page.locator('#tr-ok');
    // 브라우저가 바뀐 파일을 그대로 보내는 경우 — 서버가 지문으로 막는다.
    await input.setInputFiles(file('외전.txt', EPISODES));
    await expect(ok).toBeEnabled();
    await page.route('**/import?csrf_token=*', async (r) => {
      await r.continue({ postData: Buffer.from(r.request().postDataBuffer()!.toString('latin1').replace('</b>', '</i>'), 'latin1') });
    }, { times: 1 });
    await ok.click();
    await expect(alertBox(page)).toContainText('미리보기 뒤에 파일이 바뀌었습니다.');
    const again = page.getByRole('button', { name: '다시 미리보기' });
    await expect(again).toBeFocused();
    await expect(ok).toBeDisabled();
    await shot(page, '가져오기-파일바뀜');
    await page.keyboard.press('Enter');
    await expect(count(page)).toBeFocused();
    await expect(ok).toBeEnabled();

    // AI 가 쓰는 중이면 고른 파일을 두고 기다렸다 다시 누를 수 있다.
    await page.route('**/import?csrf_token=*', (r) => r.fulfill({ status: 409, json: { error: 'busy', no: 2 } }), { times: 1 });
    await ok.click();
    await expect(alertBox(page)).toContainText('AI가 2화를 쓰고 있습니다.');
    await expect(ok).toBeEnabled();
    await shot(page, '가져오기-집필중');

    // 답이 끊기면 들어갔는지 모른다고 말한다.
    await page.route('**/import?csrf_token=*', (r) => r.abort(), { times: 1 });
    await ok.click();
    await expect(alertBox(page)).toContainText('다시 누르기 전에 목차 맨 끝을 확인해 주세요.');

    // 디스크의 파일이 바뀌면 브라우저가 다시 읽지 못한다.
    const disk = info.outputPath('디스크.txt');
    fs.writeFileSync(disk, EPISODES);
    await input.setInputFiles(disk);
    await expect(count(page)).toBeFocused();
    fs.writeFileSync(disk, `${EPISODES} 고침`);
    await ok.click();
    await expect(alertBox(page)).toContainText('미리보기 뒤에 파일이 바뀌었습니다.');
    expect(await rows(page, b.pid)).toHaveLength(2);
  });

  test('키보드만으로 가져오고 형식을 골라 받는다', async ({ page }) => {
    const b = await book(page);
    await page.goto(`/studio/${b.pid}/import`);
    const [tabIn, tabOut] = [page.getByRole('tab', { name: '가져오기' }), page.getByRole('tab', { name: '내보내기' })];
    await tabIn.focus();
    await page.keyboard.press('Tab');
    await expect(page.locator('#tr-file')).toBeFocused();
    const chooser = page.waitForEvent('filechooser');
    await page.keyboard.press('Enter');
    await (await chooser).setFiles(file('외전.txt', EPISODES));
    await expect(count(page)).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.locator('#tr-ok')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.locator('#tr-done-h')).toBeFocused();

    await tabIn.focus();
    await page.keyboard.press('ArrowRight');
    await expect(tabOut).toBeFocused();
    await expect(tabOut).toHaveAttribute('aria-selected', 'true');
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('원고 내보내기');
    expect(new URL(page.url()).hash).toBe('#export');
    await page.reload();
    await expect(tabOut).toHaveAttribute('aria-selected', 'true');
    await tabOut.focus();
    await page.keyboard.press('Tab');
    await expect(page.locator('[name=tr-fm][value=epub]')).toBeFocused();
    await page.keyboard.press('ArrowDown');
    const dl = page.locator('#tr-dl');
    await expect(dl).toHaveText('DOCX 내려받기');
    await page.keyboard.press('Tab');
    const got = page.waitForEvent('download');
    await page.keyboard.press('Enter');
    expect((await got).suggestedFilename()).toMatch(/\.docx$/);
    await expect(dl).toBeFocused();
    await expect(dl).toHaveText('DOCX 내려받기');
  });

  test('내보낸 파일이 형식 검사를 통과하고, 고치던 글은 빠진다', async ({ page }, info) => {
    const b = await book(page);
    await page.goto(`/studio/${b.pid}/import`);
    await page.locator('#tr-file').setInputFiles(file('외전.txt', EPISODES));
    await page.locator('#tr-ok').click();
    await expect(page.locator('#tr-done-h')).toBeVisible();
    await page.goto(`/studio/${b.pid}/import#export`);
    await expect(page.locator('#tr-drafts')).toHaveCount(0);
    expect((await post(page, `/studio/${b.pid}/node/${b.ids[1]}/draft`, { content: '아직 고치는 글', base_version: '1', draft_version: '0' })).status()).toBe(200);
    await page.reload();
    await expect(page.locator('#tr-drafts')).toContainText('확정하지 않은 회차가 1개 있습니다. 2화의 고치던 글은 파일에 들어가지 않습니다.');
    await expect(page.getByRole('link', { name: '2화 열어 확정하기' })).toHaveAttribute('href', `/studio/${b.pid}/node/${b.ids[1]}`);
    await fits(page, '#tr-p-out');
    await shot(page, '내보내기-고르기');

    const saved: Record<string, string> = {};
    for (const [value, label, ext] of [['epub', 'EPUB', 'epub'], ['docx', 'DOCX', 'docx'], ['txt', 'TXT', 'txt'], ['markdown', '마크다운', 'md']]) {
      await page.locator(`[name=tr-fm][value=${value}]`).check();
      const wait = page.waitForEvent('download');
      await page.getByRole('button', { name: `${label} 내려받기` }).click();
      const d = await wait;
      if (value !== 'markdown') expect(d.suggestedFilename()).toBe(`${b.title.replace(/[<>]/g, '_')}.${ext}`);
      saved[ext] = info.outputPath(`견본.${ext}`);
      await d.saveAs(saved[ext]);
      await expect(page.locator('#tr-out-msg')).toContainText(`${label} 파일을 받았습니다.`);
    }
    execFileSync('epubcheck', ['--failonwarnings', saved.epub], { stdio: 'pipe' });
    const list = execFileSync('unzip', ['-l', saved.docx]).toString();
    for (const part of ['[Content_Types].xml', '_rels/.rels', 'word/document.xml', 'word/styles.xml']) expect(list).toContain(part);
    const txt = fs.readFileSync(saved.txt, 'utf8');
    expect(txt).toContain(`있던 글 ${b.ids[1]}`);
    expect(txt).not.toContain('아직 고치는 글');
    if (process.env.STUDIO_SAMPLES) for (const ext of ['epub', 'docx', 'txt']) {
      fs.mkdirSync(process.env.STUDIO_SAMPLES, { recursive: true });
      fs.copyFileSync(saved[ext], path.join(process.env.STUDIO_SAMPLES, `견본.${ext}`));
    }

    // 만들지 못하면 받았다고 하지 않는다.
    await page.route('**/export/markdown', (r) => r.fulfill({ status: 500, body: '' }), { times: 1 });
    await page.locator('#tr-dl').click();
    await expect(page.locator('#tr-out-msg').getByRole('alert')).toContainText('파일을 만들지 못했습니다.');
    await expect(page.locator('#tr-dl')).toBeEnabled();
  });
});
