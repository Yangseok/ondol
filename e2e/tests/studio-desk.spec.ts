import { test, expect, type Page } from '@playwright/test';
import { execSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import type { AddressInfo } from 'node:net';
import path from 'node:path';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 작업대 — 회차 상태, 하루 목표와 기록, 일정표 (D-330), 예약 공개와 가상 독자 (D-331). sites/studio 를 띄웠을 때만 돈다(playwright.config.ts).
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
        const text = el instanceof HTMLInputElement ? (el.type === 'radio' ? '' : el.value) : [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent!.trim()).join('');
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
    await expect(page.locator('#dk-day')).toContainText('목표까지 8자 남았습니다. AI 글을 넣어 늘어난 30자는 따로 셉니다.');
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

  // ── 예약 공개 (D-331) ──

  /** 한국 시간으로 오늘부터 `days` 일 뒤의 `time` — 입력칸에 넣는 값. */
  const later = (days: number, time = '20:00') => `${new Date(Date.now() + (days * 24 + 9) * 3_600_000).toISOString().slice(0, 10)}T${time}`;
  const panel = (page: Page) => page.locator('#dk-rel');
  const reserve = (page: Page, pid: string, node: string, publish_at: string) => post(page, `/desk/${pid}/release`, { node, publish_at });
  const open = (page: Page, pid: string, upto: number) => post(page, `/studio/${pid}/publish/reader`, { public: 'on', upto: String(upto) });
  /** 글이 있는 회차 다섯, 앞의 하나만 공개한 책. */
  async function serial(page: Page, written = 5) {
    const b = await book(page, ['야간 근무 첫날', '서지 않는 열차', '역무실 한 칸', '분실물 우산', '내일 잃어버릴 것']);
    for (const id of b.ids.slice(0, written)) await write(page, b.pid, id, '밤의 승강장에 불이 하나 켜져 있었다.', 0);
    await open(page, b.pid, 1);
    return b;
  }

  test('예약을 걸고, 바꾸고, 취소한다', async ({ page }) => {
    test.setTimeout(90_000);
    const b = await serial(page);
    await page.goto(`/desk/${b.pid}/calendar`);
    await shot(page, '예약-없음');
    const go = page.getByRole('link', { name: '예약 공개', exact: true });
    await go.focus();
    await page.keyboard.press('Enter');
    const node = page.getByLabel('회차', { exact: true });
    const at = page.getByLabel('공개할 때 (한국 시간)');
    await expect(node).toBeFocused();
    await expect(node.locator('option:checked')).toHaveText('2화 서지 않는 열차');
    await expect(node.locator('option')).toHaveCount(4); // 공개한 1화는 없다
    await expect(panel(page)).not.toContainText('함께 공개됩니다');
    await fits(page);
    await shot(page, '예약-걸기');
    await page.keyboard.press('Escape');
    await expect(panel(page)).toHaveCount(0);
    await expect(go).toBeFocused();

    // 회차를 바꾸면 함께 공개되는 회차를 말한다.
    await go.click();
    await at.fill(later(3));
    await node.selectOption({ label: '4화 분실물 우산' });
    await expect(panel(page)).toContainText('2~4화가 함께 공개됩니다.');
    await expect(at).toHaveValue(later(3));
    await fits(page);
    await shot(page, '예약-함께공개');
    await page.locator('#dk-rel-save').click();
    await expect(panel(page)).toHaveCount(0);
    await expect(toast(page)).toContainText('4화를');
    await expect(toast(page)).toContainText('20:00에 공개합니다.');
    await expect(go).toBeFocused();
    await expect(page).toHaveURL(`/desk/${b.pid}/calendar?month=${later(3).slice(0, 7)}`);
    const item = page.locator('.dk-cal').getByRole('link', { name: '20:00 2~4화 공개' });
    await expect(item).toBeVisible();
    await fits(page);
    await shot(page, '예약-대기');

    // 회차 목록에도 보인다. 독자에게는 아직 아니다.
    await page.getByRole('link', { name: '회차', exact: true }).click();
    const [, m, d] = later(3).slice(0, 10).split('-');
    await expect(page.locator('.dk-ep .p')).toHaveText(['비공개', `${m}/${d} 20:00`, `${m}/${d} 20:00`, `${m}/${d} 20:00`, '공개 중']);
    await fits(page);
    await shot(page, '예약-회차목록');

    await page.goto(`/desk/${b.pid}/calendar?month=${later(3).slice(0, 7)}`);
    await item.click();
    await expect(page.getByRole('dialog', { name: '4화 예약' })).toBeVisible();
    await expect(at).toHaveValue(later(3));
    await fits(page);
    await shot(page, '예약-바꾸기');
    await at.fill(later(3, '21:30'));
    await page.getByRole('button', { name: '예약 바꾸기' }).click();
    await expect(toast(page)).toContainText('21:30에 공개합니다.');
    await expect(item).toHaveCount(0);
    await page.locator('.dk-cal').getByRole('link', { name: '21:30 2~4화 공개' }).click();
    await page.getByRole('button', { name: '예약 취소' }).click();
    await expect(toast(page)).toHaveText('4화 예약을 취소했습니다.');
    await expect(page.locator('.dk-cal .it.w')).toHaveCount(0);
    await expect(go).toBeFocused(); // 누른 칸은 사라졌다
    await fits(page);
    await shot(page, '예약-취소');
  });

  test('걸 수 없는 예약은 까닭을 말하고 걸지 않는다', async ({ page, context }) => {
    test.setTimeout(90_000);
    const b = await serial(page, 3);
    await reserve(page, b.pid, b.ids[2], later(4));
    await page.goto(`/desk/${b.pid}/calendar`);
    await page.getByRole('link', { name: '예약 공개', exact: true }).click();
    const node = page.getByLabel('회차', { exact: true });
    const at = page.getByLabel('공개할 때 (한국 시간)');
    const save = page.locator('#dk-rel-save');
    const why = panel(page).locator('.dk-err');

    await node.selectOption({ label: '2화 서지 않는 열차' });
    await at.fill(later(6));
    await expect(why).toContainText('뒤의 3화가');
    await expect(save).toBeDisabled();
    await fits(page);
    await shot(page, '거절-뒤회차순서');
    await node.selectOption({ label: '4화 분실물 우산' });
    await at.fill(later(2));
    await expect(why).toContainText('앞의 3화가 더 늦은');
    await expect(save).toBeDisabled();
    await shot(page, '거절-앞회차순서');
    await at.fill(later(-1));
    await expect(why).toHaveText('이미 지난 때입니다. 지금보다 뒤로 정해 주세요.');
    await expect(save).toBeDisabled();
    await fits(page);
    await shot(page, '거절-지난시각');
    await at.fill('');
    await expect(why).toHaveText('공개할 때를 정해 주세요.');

    // 글이 없는 회차는 걸 수는 있으나 그대로면 막힌다고 말한다.
    await at.fill(later(5));
    await expect(panel(page)).toContainText('이대로면 예약이 막힙니다.');
    await expect(panel(page)).toContainText('4화: 아직 글이 없음');
    await expect(save).toBeEnabled();
    await fits(page);
    await shot(page, '예약-막힐상태');

    // 확인한 뒤에 다른 창에서 순서가 바뀌었어도 서버가 거절한다. 패널은 닫히지 않는다.
    await reserve(page, b.pid, b.ids[2], later(8));
    await save.click();
    await expect(why).toContainText('앞의 3화가 더 늦은');
    await expect(at).toHaveValue(later(5));
    // 연결이 끊기거나 로그인이 풀려도 저장된 척하지 않는다.
    await at.fill(later(9));
    await expect(save).toBeEnabled();
    await page.route('**/release', (r) => r.abort());
    await save.click();
    await expect(why).toContainText('저장하지 못했습니다');
    await page.unroute('**/release');
    const cookies = await context.cookies();
    await context.clearCookies();
    await save.click();
    await expect(why).toContainText('새로 고친 뒤');
    await context.addCookies(cookies);
    await page.reload();
    await expect(page.locator('.dk')).not.toContainText('4화 공개');
  });

  test('공개할 회차 수를 정하지 않은 책은 발행 화면으로 안내한다', async ({ page }) => {
    const b = await serial(page);
    await post(page, `/studio/${b.pid}/publish/reader`, { public: 'on', upto: '' });
    await write(page, b.pid, b.ids[0], '다시 고친 글이다.', 1); // 뒤 회차는 재검토가 되어 공개되지 않는다
    await page.goto(`/desk/${b.pid}/calendar?reserve=1`);
    await expect(panel(page)).toContainText('이 책은 완성한 회차를 모두 바로 공개하고 있습니다.');
    await expect(page.locator('#dk-rel-save')).toBeDisabled();
    await fits(page);
    await shot(page, '거절-모두공개');
    await page.getByRole('link', { name: '발행 화면으로 가기' }).click();
    await expect(page).toHaveURL(`/studio/${b.pid}/publish`);
  });

  test('때가 되면 손님에게 보이고, 공개할 수 없으면 막히고 까닭을 말한다', async ({ page, browser, baseURL }) => {
    test.setTimeout(360_000);
    const b = await serial(page);
    // 앞 회차를 고쳐 뒤가 모두 재검토가 된 책 — 같은 때에 걸어도 이쪽은 열리지 않아야 한다.
    const stuck = await serial(page);
    await write(page, stuck.pid, stuck.ids[0], '첫 회차를 고쳤다.', 1);
    const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] }, locale: 'ko-KR' });
    // 공개 API 는 손님에게도 앱의 토큰을 달라고 한다.
    await page.goto('/developer/apps');
    await page.fill('form[action="/developer/apps"] input[name="name"]', `E2E예약 ${uniq()}`);
    await page.locator('form[action="/developer/apps"] input[name="scopes"][value="book:read"]').check();
    await page.locator('form[action="/developer/apps"] button[type="submit"]').click();
    const code = async (name: string) => (await page.locator(`tr:has-text("${name}") code`).first().textContent())!.trim();
    const issued = await ctx.request.post('/api/oauth/token', { form: { grant_type: 'client_credentials', client_id: await code('client_id'), client_secret: await code('client_secret'), scope: 'book:read' } });
    const headers = { authorization: `Bearer ${(await issued.json()).access_token}` };
    const guest = { get: (url: string) => ctx.request.get(url, url.startsWith('/api/') ? { headers } : {}) };
    const seen = async (n: number) => [
      (await guest.get(`/books/${b.pid}/${b.ids[n]}`)).status(),
      (await guest.get(`/api/v1/books/${b.pid}/nodes/${b.ids[n]}`)).status(),
    ];
    expect(await seen(0)).toEqual([200, 200]);
    // 책의 차례와 첫 회차에 적힌 글 — 예약하기 전과 뒤가 같아야 한다.
    const reader = await ctx.newPage();
    const shown = async () => {
      const texts = [await (await guest.get(`/api/v1/books/${b.pid}`)).text()];
      for (const url of [`/books/${b.pid}/${b.ids[0]}`, `/books/${b.pid}`]) { // 차례에는 읽던 곳이 남으므로 나중에 본다
        await reader.goto(url);
        texts.push((await reader.locator('main').textContent())!);
      }
      return texts;
    };
    const before = await shown();
    expect(before[2]).toContain('야간 근무 첫날');

    // 서버의 1분 작업이 여는 것을 그대로 기다린다. 입력이 분 단위라 초를 버리므로 적어도 70초 뒤다 —
    // 그 안에 아래의 "아직 보이지 않는다"를 다 본다.
    const soon = new Date(Date.now() + 9 * 3_600_000 + 130_000).toISOString().slice(0, 16);
    for (const x of [b, stuck]) expect(await (await reserve(page, x.pid, x.ids[2], soon)).json()).toMatchObject({ ok: true });
    for (const n of [1, 2, 3]) expect(await seen(n), `${n + 1}화`).toEqual([404, 404]);
    expect(await shown(), '예약한 것이 드러난다').toEqual(before);
    await expect.poll(() => seen(2), { timeout: 270_000, intervals: [3_000] }).toEqual([200, 200]);
    expect(Date.now() + 9 * 3_600_000, '정한 때보다 먼저 열렸다').toBeGreaterThanOrEqual(Date.parse(`${soon}:00Z`));
    expect(await seen(1)).toEqual([200, 200]);
    expect(await seen(3)).toEqual([404, 404]);
    await page.goto(`/desk/${b.pid}/calendar`);
    await expect(page.locator('.dk')).toContainText('지금 독자는 3화까지 볼 수 있습니다.');
    await expect(page.locator('.dk-cal .it.o')).toHaveText('3화 공개함');
    await fits(page);
    await shot(page, '예약-완료');

    const note = page.locator('.dk-note.bad');
    await expect(async () => {
      await page.goto(`/desk/${stuck.pid}/calendar`);
      await expect(note).toContainText('공개되지 않았습니다. 그때 앞의 2화가 ‘재검토’ 상태여서 공개할 수 없었습니다. 지금은 2화가 ‘재검토’ 상태입니다. 막힌 예약은 저절로 공개되지 않습니다.', { timeout: 1_000 });
    }).toPass({ timeout: 70_000 });
    for (const n of [1, 2]) expect((await guest.get(`/books/${stuck.pid}/${stuck.ids[n]}`)).status()).toBe(404);
    await expect(page.locator('.dk-cal .it.b')).toContainText('3화 막힘');
    await fits(page);
    await shot(page, '예약-막힘');
    for (const n of [1, 2]) await write(page, stuck.pid, stuck.ids[n], '맞추어 고쳤다.', 1);
    await page.reload();
    await expect(note).toContainText('지금은 정리되었습니다.');
    await note.getByRole('link').click();
    await expect(page.getByLabel('회차', { exact: true }).locator('option:checked')).toHaveText('3화 역무실 한 칸');
    await page.locator('#dk-rel-save').click();
    await expect(toast(page)).toContainText('3화를');
    await expect(note).toHaveCount(0);
    await ctx.close();
  });

  test('발행 화면에서 예약과 부딪치면 묻는다', async ({ page }) => {
    const b = await serial(page);
    await reserve(page, b.pid, b.ids[2], later(3));
    const asked: string[] = [];
    let yes = false;
    page.on('dialog', async (d) => { asked.push(d.message()); await (yes ? d.accept() : d.dismiss()); });
    const upto = page.locator('form[action$="/publish/reader"] [name=upto]');
    const save = page.locator('form[action$="/publish/reader"] button');
    const guestSees = async () => (await (await page.request.get(`/desk/${b.pid}/calendar`)).text()).match(/지금 독자는 (\d+)화까지/)?.[1];

    await page.goto(`/studio/${b.pid}/publish`);
    await upto.fill('4');
    await save.click();
    await expect.poll(() => asked.length).toBe(1);
    expect(asked[0]).toMatch(/^예약해 둔 회차가 지금 바로 공개 범위에 들어갑니다: 3화\(.+ 20:00\)\. 계속할까요\?$/);
    expect(await guestSees()).toBe('1');
    // 비공개로 바꿔도 예약은 남는다고 말한다.
    await page.locator('form[action$="/publish/reader"] [name=public]').uncheck();
    await save.click();
    await expect.poll(() => asked.length).toBe(2);
    expect(asked[1]).toContain('예약은 남아 있어');
    // 확인하지 못해도 조용히 넘어가지 않는다.
    await page.reload();
    await page.route('**/release/affected*', (r) => r.abort());
    await upto.fill('4');
    await save.click();
    await expect.poll(() => asked.length).toBe(3);
    expect(asked[2]).toContain('확인하지 못했습니다');
    await page.unroute('**/release/affected*');
    // 부딪치지 않으면 묻지 않는다.
    await upto.fill('2');
    await Promise.all([page.waitForEvent('load'), save.click()]);
    expect(asked).toHaveLength(3);
    expect(await guestSees()).toBe('2');
    yes = true;
    await upto.fill('4');
    await Promise.all([page.waitForEvent('load'), save.click()]);
    expect(asked).toHaveLength(4);
    expect(await guestSees()).toBe('4');
  });

  test('예약 패널은 제목이 이미 보인다고 말한다', async ({ page }) => {
    const b = await serial(page);
    await page.goto(`/desk/${b.pid}/calendar?reserve=1`);
    await expect(panel(page)).toContainText('회차 제목은 지금도 책의 차례에 보입니다. 예약은 본문만 가립니다.');
    await fits(page);
    await shot(page, '예약-제목안내');
    await post(page, `/studio/${b.pid}/publish/reader`, { upto: '1' });
    await page.reload();
    await expect(panel(page)).toContainText('지금 이 책은 비공개입니다.');
    await expect(panel(page)).not.toContainText('회차 제목은');
  });

  // ── 옛 값으로 덮어쓰지 않기, 줄어든 범위 알리기, 폼의 입력 칸 (D-332) ──

  /** `.studio-main` 안이 세 폭에서 옆으로 넘치지 않는지, `within` 이 두 테마에서 읽히는지. */
  async function readable(page: Page, within: string) {
    const size = page.viewportSize()!;
    for (const width of [320, 390, 1440]) {
      await page.setViewportSize({ width, height: 844 });
      const box = (await page.locator(within).boundingBox())!;
      expect(box.x >= 0 && box.x + box.width <= width + 1, `${width}: ${JSON.stringify(box)}`).toBe(true);
      for (const dark of [false, true]) {
        await theme(page, dark);
        expect(await faint(page, within), `${width} ${dark ? '어두운' : '밝은'}`).toEqual([]);
      }
    }
    await theme(page, false);
    await page.setViewportSize(size);
  }

  test('발행 화면을 연 뒤 공개 범위가 바뀌었으면 덮어쓰지 않고 다시 묻는다', async ({ page }) => {
    const b = await serial(page);
    const upto = page.locator('form[action$="/publish/reader"] [name=upto]');
    const save = page.getByRole('button', { name: '공개 설정 저장' });
    const notice = page.locator('#pub-changed');
    const range = async () => (await (await page.request.get(`/desk/${b.pid}/calendar`)).text()).match(/지금 독자는 (\d+)화까지/)?.[1];
    for (const [now, typed] of [['3', '2'], ['1', '4']]) { // 예약이 넓힌 것을 닫지 않고, 다른 창이 줄인 것을 열지 않는다
      await open(page, b.pid, 2);
      await page.goto(`/studio/${b.pid}/publish`);
      await expect(notice).toHaveCount(0);
      await open(page, b.pid, Number(now));
      await upto.fill(typed);
      await save.focus();
      await Promise.all([page.waitForEvent('load'), page.keyboard.press('Enter')]);
      await expect(notice).toContainText('저장하지 않았습니다.');
      await expect(notice).toContainText(`지금은 ‘공개, 절 ${now}개까지’입니다. 저장하려던 것은 ‘공개, 절 ${typed}개까지’입니다.`);
      expect(await range()).toBe(now);
      await expect(upto).toHaveValue(now);
    }
    await readable(page, '#pub-changed');
    await shot(page, '발행-다시묻기', '#pub-changed');
    // 보고 나서 다시 저장하면 그대로 된다.
    await upto.fill('4');
    await Promise.all([page.waitForEvent('load'), save.click()]);
    await expect(notice).toHaveCount(0);
    expect(await range()).toBe('4');
  });

  test('목차를 고쳐 공개 회차가 줄면 목차 화면이 말한다', async ({ page }) => {
    const b = await serial(page);
    await open(page, b.pid, 3);
    const notice = page.locator('#range-shrunk');
    await page.goto(`/studio/${b.pid}/outline`);
    const down = (n: number) => page.locator(`form[action$="/node/${b.ids[n]}/move"]:has(input[value=down]) button`);
    await down(0).focus();
    await Promise.all([page.waitForEvent('load'), page.keyboard.press('Enter')]);
    await expect(notice).toHaveCount(0); // 공개한 것끼리 바꾼 자리다
    await down(2).focus();
    await Promise.all([page.waitForEvent('load'), page.keyboard.press('Enter')]);
    await expect(notice).toContainText('공개 회차가 3개에서 2개로 줄었습니다.');
    await expect(notice).toHaveRole('status');
    await readable(page, '#range-shrunk');
    await shot(page, '목차-범위줄어듦', '#range-shrunk');
    await notice.getByRole('link', { name: '발행 화면' }).click();
    await expect(page).toHaveURL(`/studio/${b.pid}/publish`);
    await expect(page.locator('form[action$="/publish/reader"] [name=upto]')).toHaveValue('2');
  });

  /** 폼의 입력 칸마다 글자·자리표시·못 쓰는 칸의 대비(WCAG 2.x)와 바탕색. */
  async function controls(page: Page) {
    return page.locator('.studio-main').evaluate((root) => {
      const pen = Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true })!;
      const rgba = (c: string) => { pen.clearRect(0, 0, 1, 1); pen.fillStyle = c; pen.fillRect(0, 0, 1, 1); const [r, g, b, a] = pen.getImageData(0, 0, 1, 1).data; return [r, g, b, a / 255]; };
      const over = (top: number[], under: number[]) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
      const lum = (c: number[]) => { const [r, g, b] = c.map((v) => { const x = v / 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
      const under = (el: Element) => {
        const layers: number[][] = [];
        for (let n: Element | null = el; n; n = n.parentElement) {
          const bg = rgba(getComputedStyle(n).backgroundColor);
          if (bg[3] > 0) layers.push(bg);
          if (bg[3] === 1) break;
        }
        return layers.reduceRight((low, top) => over(top, low), [255, 255, 255, 1]);
      };
      const ratio = (el: Element, pseudo?: string) => {
        const s = getComputedStyle(el, pseudo);
        const ink = rgba(s.color);
        ink[3] *= Number(s.opacity);
        const back = under(el);
        const [hi, lo] = [lum(over(ink, back)), lum(back)].sort((a, b) => b - a);
        return Math.round(((hi + 0.05) / (lo + 0.05)) * 100) / 100;
      };
      type Control = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;
      return [...root.querySelectorAll<Control>('.studio-form input:not([type=hidden], [type=checkbox], [type=radio]), .studio-form textarea, .studio-form select')].map((el) => {
        const was = el.disabled;
        el.disabled = false;
        const text = ratio(el);
        const hint = el instanceof HTMLSelectElement ? null : ratio(el, '::placeholder');
        const back = under(el).slice(0, 3).join(',');
        el.disabled = true;
        const off = ratio(el);
        const offHint = el instanceof HTMLSelectElement ? null : ratio(el, '::placeholder');
        el.disabled = was;
        return { name: `${el.tagName.toLowerCase()}[${el.name}]`, back, text, hint, off, offHint };
      });
    });
  }

  test('스튜디오 폼의 입력 칸은 두 테마에서 글자가 읽힌다', async ({ page }) => {
    test.setTimeout(90_000);
    const b = await serial(page);
    const found: Record<string, number[]> = {};
    const bad: string[] = [];
    const kinds = new Set<string>();
    for (const [name, url] of [['새책', '/studio/new'], ['기획', `/studio/${b.pid}/plan`], ['목차', `/studio/${b.pid}/outline`], ['바이블', `/studio/${b.pid}/bible`], ['발행', `/studio/${b.pid}/publish`]]) {
      await page.goto(url);
      if (name !== '바이블') await shot(page, `입력칸-${name}`);
      for (const dark of [false, true]) {
        await theme(page, dark);
        const list = await controls(page);
        expect(list.length, name).toBeGreaterThan(0);
        for (const c of list) {
          kinds.add(c.name.split('[')[0]);
          if (!dark && c.back !== '255,255,255') bad.push(`${name} 밝은 ${c.name} 바탕 ${c.back}`);
          for (const part of ['text', 'hint', 'off', 'offHint'] as const) {
            const n = c[part];
            if (n === null) continue;
            (found[`${dark ? '어두운' : '밝은'} ${part}`] ??= []).push(n);
            if (n < 4.5) bad.push(`${name} ${dark ? '어두운' : '밝은'} ${c.name} ${part} ${n}`);
          }
        }
      }
    }
    expect([...kinds].sort()).toEqual(['input', 'select', 'textarea']);
    if (process.env.STUDIO_SHOTS) {
      const least = Object.fromEntries(Object.entries(found).map(([k, v]) => [k, Math.min(...v)]));
      fs.writeFileSync(path.join(process.env.STUDIO_SHOTS, '입력칸-대비.json'), `${JSON.stringify(least, null, 1)}\n`);
    }
    expect(bad).toEqual([]);
  });

  test('자바스크립트가 없어도 예약을 걸고 취소한다', async ({ page, browser, baseURL }) => {
    const b = await serial(page);
    const ctx = await browser.newContext({ storageState: ADMIN_STATE, javaScriptEnabled: false, baseURL, locale: 'ko-KR' });
    const plain = await ctx.newPage();
    await plain.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
    await plain.goto(`/desk/${b.pid}/calendar`);
    await plain.getByRole('link', { name: '예약 공개', exact: true }).click();
    await plain.getByLabel('공개할 때 (한국 시간)').fill(later(-2));
    await plain.getByRole('button', { name: '예약하기' }).click();
    await expect(plain.locator('.dk-err')).toHaveText('이미 지난 때입니다. 지금보다 뒤로 정해 주세요.');
    await expect(plain.getByLabel('공개할 때 (한국 시간)')).toHaveValue(later(-2));
    await plain.getByLabel('공개할 때 (한국 시간)').fill(later(3));
    await plain.getByRole('button', { name: '예약하기' }).click();
    await plain.locator('.dk-cal').getByRole('link', { name: '20:00 2화 공개' }).click();
    await plain.getByRole('button', { name: '예약 취소' }).click();
    await expect(plain.locator('.dk-cal .it.w')).toHaveCount(0);
    await ctx.close();
  });

  // ── 가상 독자 (D-331) ── 모델은 이 파일이 띄우는 가짜 서버가 흉내 낸다.
  test.describe('가상 독자', () => {
    test.describe.configure({ mode: 'serial' });
    const ANSWER = '# 우산 하나로 끝까지 읽었습니다\n\n폐역 관리인이 왜 혼자 있는지는 몰랐지만, **접수일이 내일**이라는 꼬리표에서 붙잡혔습니다.\n\n<img src=x onerror="window.__xss=1"> 다음 화는 누를 것 같습니다.';
    let llm: http.Server;
    let status = 200;
    let asked: string[] = [];
    /** 답을 붙잡아 두는 문 — 열기 전까지 모델이 답하지 않는다. */
    let gate: Promise<void> = Promise.resolve();
    let preset = '';
    const PURPOSES = ['studio_critic', 'studio'];
    const dlg = (page: Page) => page.locator('#est-dlg');
    const go = (page: Page) => page.locator('#dk-rd-go');

    test.beforeAll(async ({ browser, baseURL }) => {
      llm = http.createServer((req, res) => {
        let body = '';
        req.on('data', (c) => { body += c; });
        req.on('end', async () => {
          asked.push(body);
          await gate;
          res.statusCode = status;
          res.setHeader('content-type', 'application/json');
          res.end(JSON.stringify({ choices: [{ message: { content: ANSWER } }] }));
        });
      });
      await new Promise<void>((done) => llm.listen(0, '127.0.0.1', done));
      const ctx = await browser.newContext({ baseURL, storageState: ADMIN_STATE });
      const page = await ctx.newPage();
      const name = `e2e-독자-${uniq()}`;
      await post(page, '/admin/ai/preset', {
        name, provider: 'openai_compat', model: 'fake-model', base_url: `http://127.0.0.1:${(llm.address() as AddressInfo).port}/v1`,
        context_window: '32000', limit_output: 'on', output_tokens: '4000', price_in: '3', price_out: '15', price_currency: 'USD',
      });
      preset = (await (await page.request.get('/admin/ai')).text()).split(`<b>${name}</b>`)[1].match(/action="\/admin\/ai\/preset\/(\d+)"/)![1];
      await ctx.close();
    });
    test.afterAll(async ({ browser, baseURL }) => {
      const ctx = await browser.newContext({ baseURL, storageState: ADMIN_STATE });
      const page = await ctx.newPage();
      for (const purpose of PURPOSES) await post(page, '/admin/ai/assign', { purpose, preset_id: '0' });
      if (preset) await post(page, `/admin/ai/preset/${preset}/delete`, {});
      await ctx.close();
      llm.closeAllConnections();
      await new Promise((done) => llm.close(done));
    });
    test.beforeEach(() => { status = 200; asked = []; gate = Promise.resolve(); });

    test('모델이 없으면 그렇게 말하고 누를 수 없다', async ({ page }) => {
      const b = await serial(page);
      for (const purpose of PURPOSES) await post(page, '/admin/ai/assign', { purpose, preset_id: '0' });
      await page.goto(`/desk/${b.pid}/reader`);
      await expect(page.locator('#dk-rd-msg')).toContainText('AI 모델이 배정되지 않아');
      await expect(go(page)).toBeDisabled();
      await fits(page);
      await shot(page, '가상독자-모델없음');
      await post(page, '/admin/ai/assign', { purpose: 'studio_critic', preset_id: preset });
    });

    test('예상을 보고, 읽히고, 평을 받는다', async ({ page }) => {
      test.setTimeout(90_000);
      const b = await serial(page, 3);
      await post(page, `/studio/${b.pid}/bible/character/add`, { name: '비밀인물' });
      await page.goto(`/desk/${b.pid}`);
      await page.getByRole('link', { name: '가상 독자' }).click();
      const pick = page.getByLabel('읽을 회차');
      await expect(pick.locator('option')).toHaveCount(3); // 글이 없는 회차는 없다
      await expect(pick.locator('option:checked')).toHaveText('3화 역무실 한 칸');
      await expect(page.locator('#dk-rd-est')).toContainText('호출 1회 · 읽기');
      await expect(page.locator('#dk-rvs')).toHaveText('아직 받은 평이 없습니다.');
      await fits(page);
      await shot(page, '가상독자-빈것');
      await pick.selectOption({ label: '2화 서지 않는 열차' });
      await expect(page.locator('#dk-rd-est')).toContainText('호출 1회 · 읽기');

      // 키보드로 독자를 고르고 연다. 취소하면 아무것도 보내지 않는다.
      await page.getByRole('radio', { name: '처음 온 독자' }).focus();
      await page.keyboard.press('ArrowRight');
      await expect(page.getByRole('radio', { name: '매회 읽는 독자' })).toBeChecked();
      await go(page).focus();
      await page.keyboard.press('Enter');
      await expect(dlg(page).getByRole('heading')).toHaveText('2화의 평을 받을까요?');
      await expect(dlg(page)).toContainText('2화 본문, 앞 회차 요약 1개');
      await expect(dlg(page)).toContainText('fake-model');
      await shot(page, '가상독자-예상');
      await page.keyboard.press('Escape');
      await expect(dlg(page)).toBeHidden();
      expect(asked).toHaveLength(0);

      let release = () => {};
      gate = new Promise((done) => { release = done; });
      await go(page).click();
      await dlg(page).getByRole('button', { name: '평 받기' }).click();
      await expect(page.locator('#dk-rd-msg')).toHaveText('읽는 중입니다…');
      await fits(page);
      await shot(page, '가상독자-실행중');
      await go(page).click({ force: true }); // 읽는 동안 또 눌러도 묻지도 보내지도 않는다
      await expect(dlg(page)).toBeHidden();
      release();
      const review = page.locator('.dk-rv');
      await expect(review).toHaveCount(1);
      await expect(review.getByRole('heading')).toHaveText('우산 하나로 끝까지 읽었습니다');
      await expect(review.getByRole('heading')).toBeFocused();
      await expect(review).toContainText('2화 · 매회 읽는 독자');
      await expect(review).toContainText('<img src=x'); // 글자로만 보인다
      expect(await page.evaluate(() => (window as unknown as { __xss?: number }).__xss)).toBeUndefined();
      expect(asked).toHaveLength(1);
      expect(asked[0]).not.toContain('비밀인물');
      await expect(page.locator('#dk-rd-msg')).toBeEmpty();
      await fits(page);
      await shot(page, '가상독자-결과');

      await write(page, b.pid, b.ids[1], '열차가 섰다.', 1);
      await page.reload();
      await expect(review).toContainText('이전 판 기준');
      await fits(page);
      await shot(page, '가상독자-이전판');
    });

    test('답을 받지 못하거나 한도를 다 쓰면 알리고 전의 평은 둔다', async ({ page }) => {
      const b = await serial(page);
      await page.goto(`/desk/${b.pid}/reader`);
      const run = async () => { await go(page).click(); await dlg(page).getByRole('button', { name: '평 받기' }).click(); };
      await run();
      await expect(page.locator('.dk-rv')).toHaveCount(1);
      status = 400;
      await run();
      await expect(page.locator('#dk-rd-msg')).toContainText('평을 받지 못했습니다. AI가 답하지 않았습니다. 전에 받은 평은 그대로 있습니다.');
      await expect(page.locator('.dk-rv')).toHaveCount(1);
      await expect(go(page)).not.toHaveAttribute('aria-disabled');
      await fits(page);
      await shot(page, '가상독자-실패');
      await page.route('**/reader-review', (r) => r.fulfill({ status: 429, json: { ok: false, why: 'quota' } }));
      await run();
      await expect(page.locator('#dk-rd-msg')).toContainText('오늘 쓸 수 있는 AI 사용량을 다 썼습니다.');
      await expect(page.locator('.dk-rv')).toHaveCount(1);
      await fits(page);
      await shot(page, '가상독자-한도');
    });

    test('글이 있는 회차가 없는 책', async ({ page }) => {
      const b = await book(page);
      await page.goto(`/desk/${b.pid}/reader`);
      await expect(page.locator('.dk-none')).toContainText('읽을 글이 있는 회차가 없습니다.');
      await fits(page);
      await shot(page, '가상독자-글없음');
    });
  });
});
