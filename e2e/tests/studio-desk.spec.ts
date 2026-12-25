import { test, expect, type Page } from '@playwright/test';
import { execSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 작업대 — 회차 상태, 하루 목표와 기록, 일정표 (D-330). sites/studio 를 띄웠을 때만 돈다(playwright.config.ts).
// STUDIO_SHOTS=폴더 를 주면 화면을 밝은·어두운, 1440·390 폭으로 남긴다. 지난 날의 기록은 화면으로 만들 수 없어,
// STUDIO_SQL(표준 입력으로 SQL 을 받는 명령)도 주면 넣고 찍는다.

test.describe('작업대', () => {
  test.use({ storageState: ADMIN_STATE });

  /** 화면과 같은 세션으로 폼을 보낸다. */
  async function post(page: Page, url: string, form: Record<string, string>) {
    const html = await (await page.request.get('/studio/new')).text();
    const csrf_token = html.match(/name="csrf_token" value="([^"]+)"/)![1];
    return page.request.post(url, { form: { csrf_token, ...form }, headers: { accept: 'application/json', 'x-requested-with': 'fetch' } });
  }
  /** 회차가 `titles` 인 책. 글은 `write` 로 넣는다. */
  async function book(page: Page, titles = ['막차', '분실물 장부', '빈칸 행선지']) {
    const title = `폐역 & <관리인> ${uniq()}`;
    const res = await post(page, '/studio', { title, kind: 'fiction', model_preset: 'local' });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/outline/add`, { kind: 'chapter', title: '첫 장' });
    const parent_id = (await (await page.request.get(`/studio/${pid}/outline`)).text()).match(/name="parent_id" value="(\d+)"/)![1];
    for (const t of titles) await post(page, `/studio/${pid}/outline/add`, { kind: 'section', parent_id, title: t });
    const rows: { id: number }[] = await (await page.request.get(`/studio/${pid}/outline/status`)).json();
    return { pid, ids: rows.map((r) => String(r.id)) };
  }
  async function write(page: Page, pid: string, id: string, content: string, base: number, origin = '') {
    expect((await post(page, `/studio/${pid}/node/${id}/edit`, { content, base_version: String(base), origin })).status()).toBe(200);
  }
  /** 목표는 사람마다 하나라 앞 시험의 것이 남는다. */
  const goal = (page: Page, pid: string, chars: number) => post(page, `/desk/${pid}/goal`, { chars: String(chars) });
  const toast = (page: Page) => page.locator('#dk-toast');
  const stage = (page: Page, n: number) => page.getByLabel(`${n}화 상태`);

  async function theme(page: Page, dark: boolean) {
    await page.locator('link[rel=stylesheet][href*="/themes/"]').evaluate((el: HTMLLinkElement, dark) => new Promise<void>((done) => {
      el.dataset.light ??= el.getAttribute('href')!;
      const to = dark ? '/themes/dark/assets/style.css' : el.dataset.light!;
      if (el.getAttribute('href') === to) return done();
      el.onload = () => done();
      el.setAttribute('href', to);
    }), dark);
    await page.waitForTimeout(400);
  }
  async function shot(page: Page, name: string, show?: string) {
    const dir = process.env.STUDIO_SHOTS;
    if (!dir) return;
    fs.mkdirSync(dir, { recursive: true });
    const size = page.viewportSize()!;
    for (const [w, h] of [[1440, 900], [390, 844]]) {
      await page.setViewportSize({ width: w, height: h });
      for (const dark of [false, true]) {
        await theme(page, dark);
        if (show) await page.locator(show).evaluate((e) => e.scrollIntoView({ block: 'center' }));
        await page.screenshot({ path: path.join(dir, `${name}-${w}-${dark ? '어두운' : '밝은'}.png`) });
      }
    }
    await theme(page, false);
    await page.setViewportSize(size);
  }
  /** 화면에 보이는 글자마다 바탕과의 대비를 세어(WCAG 2.x) 4.5 에 못 미치는 것을 돌려준다. */
  async function faint(page: Page, within: string) {
    return page.locator(within).evaluate((root) => {
      const rgba = (c: string) => { const m = c.match(/[\d.]+/g)!.map(Number); return [m[0], m[1], m[2], m[3] ?? 1]; };
      const over = (top: number[], under: number[]) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
      const lum = (c: number[]) => { const [r, g, b] = c.map((v) => { const x = v / 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
      const bad: string[] = [];
      let seen = 0;
      for (const el of root.querySelectorAll<HTMLElement>('*')) {
        const text = el instanceof HTMLInputElement ? el.value : [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent!.trim()).join('');
        if (!text || !el.checkVisibility() || el.closest('noscript, option, .dk-sr')) continue;
        const layers: number[][] = [];
        for (let n: Element | null = el; n; n = n.parentElement) {
          const bg = rgba(getComputedStyle(n).backgroundColor);
          if (bg[3] > 0) layers.push(bg);
          if (bg[3] === 1) break;
        }
        const back = layers.reduceRight((under, top) => over(top, under), [255, 255, 255, 1]);
        const [hi, lo] = [lum(over(rgba(getComputedStyle(el).color), back)), lum(back)].sort((a, b) => b - a);
        seen++;
        if ((hi + 0.05) / (lo + 0.05) < 4.5) bad.push(`${text.slice(0, 20)} ${((hi + 0.05) / (lo + 0.05)).toFixed(2)}`);
      }
      return seen ? bad : ['글자가 없다'];
    });
  }
  /** 세 폭에서 옆으로 넘치지 않고, 좁은 폭에서 누를 만하고, 두 테마에서 읽히는지. */
  async function fits(page: Page) {
    const size = page.viewportSize()!;
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 844 });
      const wide = await page.evaluate(() => [...document.querySelectorAll<HTMLElement>('.dk *')]
        .filter((e) => e.checkVisibility() && !e.closest('.dk-sr') && (e.getBoundingClientRect().right > innerWidth + 1 || e.getBoundingClientRect().left < -1)).map((e) => e.className || e.tagName));
      expect(wide, `${width}`).toEqual([]);
      if (width < 800) {
        const small = await page.locator('.dk').evaluate((r) => [...r.querySelectorAll<HTMLElement>('button, select, summary, input:not([type=hidden]), .btn, .dk-link, .dk-tabs a, .dk-mon a')]
          .filter((e) => e.checkVisibility() && e.getBoundingClientRect().height < 43.5).map((e) => e.textContent || e.tagName));
        expect(small, `${width} — 손가락으로 누를 크기`).toEqual([]);
      }
    }
    for (const width of [390, 1440]) {
      await page.setViewportSize({ width, height: 844 });
      for (const dark of [false, true]) {
        await theme(page, dark);
        expect(await faint(page, '.dk'), `${width} ${dark ? '어두운' : '밝은'}`).toEqual([]);
      }
    }
    await theme(page, false);
    await page.setViewportSize(size);
  }

  test.beforeEach(async ({ context, page }) => {
    await context.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
    page.on('pageerror', (e) => { throw e; });
  });

  test('회차 상태를 바꾸면 그 자리에서 저장되고 공개·집필은 그대로다', async ({ page }) => {
    const b = await book(page);
    await write(page, b.pid, b.ids[0], '막차가 떠난 뒤였다.', 0);
    await write(page, b.pid, b.ids[1], '장부를 폈다.', 0);
    const before = await (await page.request.get(`/studio/${b.pid}/outline/status`)).json();

    await page.goto(`/studio/${b.pid}`);
    await page.getByRole('link', { name: '작업대' }).click();
    await expect(page).toHaveURL(`/desk/${b.pid}`);
    await expect(page.locator('.studio-nav a.active')).toContainText('작업대');
    const rows = page.locator('.dk-ep');
    await expect(rows.locator('.n')).toHaveText(['3', '2', '1']);
    await expect(stage(page, 3)).toHaveValue('idea');
    await expect(stage(page, 1)).toHaveValue('draft');
    await expect(rows.nth(2)).toContainText('비공개');

    // 키보드만으로 바꾼다. 초점은 그 자리에 남는다.
    await stage(page, 2).focus();
    await page.keyboard.press('ArrowDown');
    if ((await stage(page, 2).inputValue()) === 'draft') await stage(page, 2).selectOption('revise'); // 맥은 화살표로 목록을 연다
    await expect(toast(page)).toHaveText('2화를 ‘퇴고’ 상태로 저장했습니다.');
    for (const s of ['idea', 'draft', 'revise', 'done']) await stage(page, 1).selectOption(s); // 빠르게 여러 번
    await expect(toast(page)).toHaveText('1화를 ‘완료’ 상태로 저장했습니다.');
    await fits(page);
    await page.reload();
    await expect(stage(page, 2)).toHaveValue('revise');
    await expect(stage(page, 1)).toHaveValue('done');
    expect(await (await page.request.get(`/studio/${b.pid}/outline/status`)).json()).toEqual(before);

    const go = page.getByRole('link', { name: '3화 이어 쓰기' });
    await expect(go).toHaveAttribute('href', `/studio/${b.pid}/node/${b.ids[2]}`);
    await go.click();
    await page.locator('.sw-menu summary').click();
    await page.getByRole('link', { name: '작업대' }).click();
    await expect(page).toHaveURL(`/desk/${b.pid}`);
  });

  test('저장하지 못하면 알리고 고른 값을 되돌린다', async ({ page, context }) => {
    const b = await book(page);
    await page.goto(`/desk/${b.pid}`);
    await page.route('**/stage', (r) => r.abort());
    await stage(page, 1).selectOption('done');
    await expect(toast(page)).toContainText('저장하지 못했습니다. 연결을');
    await expect(stage(page, 1)).toHaveValue('idea');
    await fits(page);
    await shot(page, '상태-저장실패');
    await page.unroute('**/stage');
    await stage(page, 1).selectOption('done');
    await expect(toast(page)).toContainText('저장했습니다');
    await expect(toast(page)).not.toHaveClass(/bad/);

    // 로그인이 풀리면 서버는 다른 화면으로 보낸다 — 저장된 것으로 보이면 안 된다.
    const cookies = await context.cookies();
    await context.clearCookies();
    await stage(page, 1).selectOption('draft');
    await expect(toast(page)).toContainText('새로 고친 뒤');
    await expect(stage(page, 1)).toHaveValue('done');
    await context.addCookies(cookies);
  });

  test('하루 목표를 정하고, 직접 쓴 글만 목표에 센다', async ({ page }) => {
    const b = await book(page);
    await page.goto(`/desk/${b.pid}`);
    const first = await page.getByRole('link', { name: '하루 목표 정하기' }).isVisible();
    if (first) {
      await fits(page);
      await shot(page, '목표-없음');
    }
    const open = page.locator('#dk-goal-open');
    const dialog = page.getByRole('dialog', { name: '하루 목표' });
    const input = page.getByLabel('하루에 직접 쓸 글자 수');
    await open.focus();
    await page.keyboard.press('Enter');
    await expect(input).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await expect(open).toBeFocused();

    await open.click();
    for (const bad of ['0', '-5', '1.5', '', '1000001']) {
      await input.fill(bad);
      await page.keyboard.press('Enter');
      await expect(dialog.getByRole('alert')).toHaveText('1부터 1,000,000 사이의 수를 적어 주세요.');
    }
    await fits(page);
    await shot(page, '목표-틀린값');
    await page.route('**/goal', (r) => r.abort());
    await input.fill('20');
    await page.keyboard.press('Enter');
    await expect(dialog.getByRole('alert')).toContainText('저장하지 못했습니다');
    await expect(input).toHaveValue('20');
    await shot(page, '목표-저장실패');
    await page.unroute('**/goal');
    await page.keyboard.press('Enter');
    await expect(dialog).toBeHidden();
    await expect(toast(page)).toHaveText('하루 목표를 저장했습니다.');
    await expect(open).toHaveText('목표 20자 바꾸기');
    await expect(open).toBeFocused();
    await expect(page.locator('#dk-day')).toContainText('목표까지 20자 남았습니다.');

    // 초안은 세지 않고, 확정하면 센다. AI 결과를 넣은 것은 따로다.
    await write(page, b.pid, b.ids[0], '가'.repeat(12), 0);
    await write(page, b.pid, b.ids[0], '가'.repeat(42), 1, 'ai');
    await page.reload();
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('오늘 12자 썼습니다');
    await expect(page.getByRole('progressbar')).toHaveAttribute('aria-valuetext', '12자, 목표의 60%');
    await expect(page.locator('#dk-day')).toContainText('목표까지 8자 남았습니다. AI가 쓴 글을 넣은 30자는 따로 셉니다.');
    await fits(page);
    await shot(page, '목표-진행중');
    await write(page, b.pid, b.ids[1], '나'.repeat(8), 0);
    await page.reload();
    await expect(page.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '100');
    await expect(page.locator('#dk-day')).toContainText('오늘 목표를 채웠습니다.');
    await shot(page, '목표-달성');

    // 목표를 다시 열면 지금 목표가 들어 있다.
    await open.click();
    await expect(input).toHaveValue('20');
  });

  test('지난 이레 기록을 펼친다', async ({ page }) => {
    const b = await book(page);
    await page.goto(`/desk/${b.pid}`);
    await page.locator('.dk-week summary').focus();
    await page.keyboard.press('Enter');
    await expect(page.locator('.dk-log tbody tr')).toHaveCount(7);
    await expect(page.locator('.dk-week')).toContainText('줄인 날은 음수로 적습니다.');
    await fits(page);
    await shot(page, '기록-빈것', '.dk-week');
  });

  test('일정표는 달을 넘기고, 좁은 화면에서는 목록이 된다', async ({ page }) => {
    const b = await book(page);
    await page.goto(`/desk/${b.pid}`);
    await page.getByRole('link', { name: '일정표' }).click();
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('연재 일정표');
    await expect(page.locator('.dk')).toContainText('지금 독자가 볼 수 있는 회차가 없습니다.');
    await expect(page.locator('.dk')).toContainText('한국 시간 자정');
    await expect(page.getByRole('link', { name: '일정표' })).toHaveAttribute('aria-current', 'page');
    await fits(page);
    await shot(page, '일정표-빈것');

    await write(page, b.pid, b.ids[0], '가'.repeat(1234), 0);
    await write(page, b.pid, b.ids[0], '가'.repeat(1300), 1, 'ai');
    await page.reload();
    const today = page.locator('.dk-cal .tdy');
    await expect(today).toContainText('1,234자');
    await expect(today).toContainText('AI 66자');
    const month = await page.locator('.dk-mon h2').textContent();
    await page.getByRole('link', { name: '지난달' }).focus();
    await page.keyboard.press('Enter');
    await expect(page.locator('.dk-mon h2')).not.toHaveText(month!);
    await expect(page.locator('.dk')).toContainText('이달에는 기록이 없습니다.');
    await page.getByRole('link', { name: '다음 달' }).click();
    await expect(page.locator('.dk-mon h2')).toHaveText(month!);
    await fits(page);

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.locator('.dk-cal')).toBeHidden();
    await expect(page.locator('.dk-ag li')).toHaveCount(1);
    await expect(page.locator('.dk-ag li')).toContainText('직접 1,234자');
  });

  test('회차가 없는 책', async ({ page }) => {
    const b = await book(page, []);
    await page.goto(`/desk/${b.pid}`);
    await expect(page.locator('.dk-none')).toContainText('아직 회차가 없습니다');
    await fits(page);
    await shot(page, '회차-없음');
  });

  test('알림은 잠시 뒤 사라지고 실패는 남는다', async ({ page }) => {
    const b = await book(page);
    await page.clock.install();
    await page.goto(`/desk/${b.pid}`);
    await stage(page, 1).selectOption('done');
    await expect(toast(page)).toContainText('저장했습니다');
    await page.clock.runFor(4_100);
    await expect(toast(page)).toBeEmpty();
    await page.route('**/stage', (r) => r.abort());
    await stage(page, 1).selectOption('idea');
    await expect(toast(page)).toContainText('저장하지 못했습니다');
    await page.clock.runFor(60_000);
    await expect(toast(page)).toContainText('저장하지 못했습니다');
  });

  test('자바스크립트가 없어도 저장된다', async ({ page, browser, baseURL }) => {
    const b = await book(page);
    const ctx = await browser.newContext({ storageState: ADMIN_STATE, javaScriptEnabled: false, baseURL, locale: 'ko-KR' });
    const plain = await ctx.newPage();
    await plain.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
    await plain.goto(`/desk/${b.pid}`);
    const row = plain.locator('.dk-ep').first();
    await row.locator('select').selectOption('revise');
    await row.getByRole('button', { name: '저장' }).click();
    await expect(plain).toHaveURL(`/desk/${b.pid}`);
    await expect(row.locator('select')).toHaveValue('revise');
    await plain.locator('#dk-goal-open').click();
    await plain.getByLabel('하루에 직접 쓸 글자 수').fill('777');
    await plain.locator('#dk-goal-form').getByRole('button').click();
    await expect(plain.locator('#dk-goal-open')).toHaveText('목표 777자 바꾸기');
    await ctx.close();
  });

  test('연재 중인 책의 모습', async ({ page }) => {
    const b = await book(page, ['야간 근무 첫날', '서지 않는 열차', '역무실 한 칸', '3번 승강장의 분실물과 아무도 찾으러 오지 않은 아주 긴 제목의 우산', '내일 잃어버릴 것', '문하진의 육 년']);
    for (const [i, n] of [2076, 2130, 1962, 1493, 2051].entries()) await write(page, b.pid, b.ids[i], '밤의 승강장. '.repeat(400).slice(0, n), 0);
    await write(page, b.pid, b.ids[3], '밤의 승강장. '.repeat(400).slice(0, 1500), 1); // 뒤 회차는 재검토가 된다
    for (const [i, s] of ['done', 'done', 'revise'].entries()) await post(page, `/desk/${b.pid}/section/${b.ids[i]}/stage`, { stage: s });
    await post(page, `/studio/${b.pid}/publish/reader`, { public: 'on', upto: '3' });
    await goal(page, b.pid, 12_000);
    if (process.env.STUDIO_SQL) {
      const day = (ago: number, human: number, ai: number) => `(${Number(b.pid)}, (now() AT TIME ZONE 'Asia/Seoul')::date - ${ago}, ${human}, ${ai})`;
      execSync(process.env.STUDIO_SQL, { input: `INSERT INTO studio_daily_log VALUES ${[day(1, 2310, 820), day(2, 1655, 0), day(4, -340, 0), day(5, 2084, 1130), day(6, 1420, 260), day(7, 2215, 0), day(12, 980, 0)].join(',')};` });
    }
    await page.goto(`/desk/${b.pid}`);
    await expect(page.locator('.dk-ep', { hasText: '내일 잃어버릴 것' })).toContainText('재검토');
    await expect(page.locator('.dk-ep .p')).toHaveText(['비공개', '비공개', '비공개', '공개 중', '공개 중', '공개 중']);
    await fits(page);
    await shot(page, '회차-목록');
    await page.locator('.dk-week summary').click();
    await fits(page);
    await shot(page, '기록-있는것', '.dk-week');
    await page.goto(`/desk/${b.pid}/calendar`);
    await expect(page.locator('.dk')).toContainText('지금 독자는 3화까지 볼 수 있습니다.');
    await fits(page);
    await shot(page, '일정표-있는것');
  });
});
