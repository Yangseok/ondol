import { test, expect, type Page } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 스튜디오의 틀 — 어느 화면에서나 같은 메뉴 띠, 회차 목록, 접기 (D-335). 모델은 부르지 않는다.
// STUDIO_SHOTS=폴더 를 주면 화면을 1440·1024·390 폭, 밝은·어두운 테마로 남긴다.

test.describe('스튜디오 틀', () => {
  test.use({ storageState: ADMIN_STATE });
  test.beforeEach(async ({ context, page }) => {
    await context.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
    page.on('pageerror', (e) => { throw e; });
  });

  const LONG = Array.from({ length: 40 }, (_, i) => `${i + 1}번째 문단이다. 배가 닿기 전부터 등대가 보였다. 불은 꺼져 있었고 서이도는 난간을 잡은 손에 힘을 주었다.`).join('\n\n');

  async function post(page: Page, url: string, form: Record<string, string>) {
    const html = await (await page.request.get('/studio/new')).text();
    const csrf_token = html.match(/name="csrf_token" value="([^"]+)"/)![1];
    return page.request.post(url, { form: { csrf_token, ...form }, headers: { accept: 'application/json', 'x-requested-with': 'fetch' } });
  }
  /** 회차마다 글 하나. 빈 문자열이면 아직 쓰지 않은 회차다. */
  async function book(page: Page, ...bodies: string[]) {
    const title = `등대지기의 마지막 편지 ${uniq()}`;
    const res = await post(page, '/studio', { title, kind: 'fiction', model_preset: 'local' });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/outline/add`, { kind: 'chapter', title: '1장 섬' });
    const parent_id = (await (await page.request.get(`/studio/${pid}/outline`)).text()).match(/name="parent_id" value="(\d+)"/)![1];
    const names = ['폐등대', '부치지 못한 편지', '안개 신호', '마지막 근무일지'];
    for (const i of bodies.keys()) await post(page, `/studio/${pid}/outline/add`, { kind: 'section', parent_id, title: names[i] });
    const rows: { id: number }[] = await (await page.request.get(`/studio/${pid}/outline/status`)).json();
    const ids = rows.map((r) => String(r.id));
    for (const [i, content] of bodies.entries())
      if (content) expect((await post(page, `/studio/${pid}/node/${ids[i]}/edit`, { content, base_version: '0' })).status()).toBe(200);
    return { pid, ids, title, write: (i = 0) => `/studio/${pid}/node/${ids[i]}` };
  }
  const rail = (p: Page) => p.getByRole('navigation', { name: '스튜디오 메뉴' });
  const list = (p: Page) => p.locator('#sw-left');
  const row = (p: Page, id: string) => p.locator(`details[data-node-id="${id}"]`);
  const btn = (p: Page, name: string) => p.locator('.sw-top').getByRole('button', { name });
  const hide = { menu: '메뉴 접기', list: '회차 목록 접기', tools: '도구 접기', all: '원고만 보기' };
  const show = { menu: '메뉴 펴기', list: '회차 목록 펴기', tools: '도구 펴기', all: '원래대로 펴기' };

  async function shot(page: Page, name: string, widths = [1440, 1024, 390]) {
    const dir = process.env.STUDIO_SHOTS;
    if (!dir) return;
    fs.mkdirSync(dir, { recursive: true });
    const size = page.viewportSize()!;
    const theme = page.locator('link[rel=stylesheet][href*="/themes/"]');
    const light = await theme.evaluate((el: HTMLLinkElement) => (el.dataset.light ??= el.getAttribute('href')!));
    const wear = (href: string) => theme.evaluate((el: HTMLLinkElement, to) => new Promise<void>((done) => {
      if (el.getAttribute('href') === to) return done();
      el.onload = () => done();
      el.setAttribute('href', to);
    }), href);
    for (const width of widths) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      for (const [label, href] of [['밝은', light!], ['어두운', '/themes/dark/assets/style.css']]) {
        await wear(href);
        await page.waitForTimeout(300); // 색 전환이 끝난 뒤에 찍는다
        await page.screenshot({ path: path.join(dir, `${name}-${width}-${label}.png`) });
      }
    }
    await wear(light!);
    await page.setViewportSize(size);
  }

  test('목차에서는 글이 있든 없든 "집필 화면 열기" 하나로 같은 창에서 쓰러 간다', async ({ page, context }) => {
    const b = await book(page, '첫 회차의 글', '');
    await page.goto(`/studio/${b.pid}/outline`);
    for (const id of b.ids) await expect(row(page, id).getByRole('link', { name: '집필 화면 열기' })).toHaveAttribute('href', `/studio/${b.pid}/node/${id}`);
    await expect(page.getByText('본문 보기')).toHaveCount(0);
    // AI 가 쓰는 단추는 글이 없는 회차에만 있고 이름으로 갈린다.
    await expect(row(page, b.ids[0]).getByRole('button', { name: 'AI로 쓰기' })).toBeHidden();
    await expect(row(page, b.ids[1]).getByRole('button', { name: 'AI로 쓰기' })).toBeVisible();
    await expect(page.getByRole('button', { name: '이 장 AI로 쓰기' })).toBeVisible();
    await shot(page, '목차');

    await row(page, b.ids[1]).getByRole('link', { name: '집필 화면 열기' }).focus();
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(b.write(1));
    await expect(page.locator('#sw-ta')).toBeVisible();
    expect(context.pages()).toHaveLength(1);
    // 옛 패널의 주소는 없다.
    expect((await page.request.get(`${b.write()}/panel`)).status()).toBe(404);
  });

  test('집필 화면에서 확정하고 목차로 돌아오면 상태와 완료 수가 맞는다', async ({ page }) => {
    const b = await book(page, '첫 회차의 글', '');
    await page.goto(`/studio/${b.pid}/outline`);
    const done = page.locator('.sw-top .cnt');
    await expect(done).toHaveText('1 / 2절 완료');
    await expect(list(page).getByRole('link', { name: /목차 전체/ })).toContainText('1/2 완료');
    await row(page, b.ids[1]).getByRole('link', { name: '집필 화면 열기' }).click();
    await page.locator('#sw-ta').fill('둘째 회차에 처음 쓴 글');
    await page.getByRole('button', { name: '확정' }).click();
    await expect(page.locator('#sw-save')).toHaveAttribute('data-s', 'ok');
    // 목록의 "목차 전체"로도, 브라우저의 뒤로로도 새 상태를 본다.
    for (const back of [() => list(page).getByRole('link', { name: /목차 전체/ }).click(), async () => { await page.goto(b.write(1)); await page.goBack(); }]) {
      await back();
      await expect(page).toHaveURL(`/studio/${b.pid}/outline`);
      await expect(done).toHaveText('2 / 2절 완료');
      await expect(row(page, b.ids[1]).locator('.sec-badge')).toContainText('완료');
      await expect(row(page, b.ids[1]).getByRole('button', { name: 'AI로 쓰기' })).toBeHidden();
      await expect(list(page).locator(`a[data-id="${b.ids[1]}"] .s`)).toHaveText('초안');
    }
  });

  test('진행 소식이 오면 목차의 줄·회차 목록·완료 수가 함께 바뀐다', async ({ page }) => {
    const b = await book(page, '글', '');
    await page.routeWebSocket(/\/outline\/ws$/, (ws) => { ws.onMessage(() => {}); setTimeout(() => ws.send(JSON.stringify({ node_id: Number(b.ids[1]), status: 'generating', char_count: 0 })), 300); setTimeout(() => ws.send(JSON.stringify({ node_id: Number(b.ids[1]), status: 'drafted', char_count: 1200 })), 1500); });
    await page.goto(`/studio/${b.pid}/outline`);
    await expect(page.locator('#write-strip')).toBeVisible();
    await expect(page.locator('#strip-now')).toContainText('부치지 못한 편지');
    await expect(list(page).locator(`a[data-id="${b.ids[1]}"] .s`)).toHaveText('생성 중');
    await expect(page.locator('.sw-top .cnt')).toHaveText('2 / 2절 완료');
    await expect(list(page).getByRole('link', { name: /목차 전체/ })).toContainText('2/2 완료');
    await expect(list(page).locator(`a[data-id="${b.ids[1]}"] .s`)).toHaveText('초안');
    await expect(page.locator('#write-strip')).toBeHidden();
    await expect(row(page, b.ids[1]).getByRole('link', { name: '집필 화면 열기' })).toBeVisible();
  });

  test('어느 스튜디오 화면이든 메뉴 띠가 같고, 지금 있는 곳을 표시한다', async ({ page }) => {
    const b = await book(page, '글');
    const want = async () => (await rail(page).getByRole('link').allInnerTexts()).map((s) => s.trim());
    await page.goto(`/studio/${b.pid}`);
    const names = await want();
    expect(names.filter((n) => n !== '작업대')).toEqual(['내 책', '대시보드', '기획', '바이블', '목차·본문', '점검', '가져오기', '발행', '모델 설정']);
    for (const [url, now, eps] of [
      ['', '대시보드', false], ['/plan', '기획', false], ['/bible', '바이블', false], ['/proposals', '바이블', true], ['/outline', '목차·본문', true],
      [`/node/${b.ids[0]}`, '목차·본문', true], ['/report', '점검', false], ['/import', '가져오기', false], ['/publish', '발행', false],
    ] as const) {
      await page.goto(`/studio/${b.pid}${url}`);
      expect(await want(), url).toEqual(names);
      await expect(rail(page).locator('[aria-current]'), url).toHaveText(now);
      await expect(page.locator('#sw-eps'), url).toHaveCount(eps ? 1 : 0);
      // 첫 줄이 머리줄 밑에 숨지 않는다.
      const top = await page.locator('.sw-main').evaluate((m) => [...m.children].find((e) => e.checkVisibility() && e.getBoundingClientRect().height > 0)!.getBoundingClientRect().top);
      expect(top, url).toBeGreaterThanOrEqual((await page.locator('.sw-top').boundingBox())!.height);
      await shot(page, `화면${url.replace(/\/node.*/, '/node').replaceAll('/', '_') || '_대시보드'}`, [1440, 390]);
      for (const a of await rail(page).getByRole('link').all()) {
        expect(await a.evaluate((e) => e.scrollWidth <= e.clientWidth), `${url} ${await a.innerText()}`).toBe(true);
      }
    }
    for (const [url, now] of [['/studio', '내 책'], ['/studio/new', '새 책']]) {
      await page.goto(url);
      expect(await want()).toEqual(['내 책', '새 책']);
      await expect(rail(page).locator('[aria-current]')).toHaveText(now);
    }
  });

  test('"원고에서 설정 찾기"는 작품 바이블의 탭이고, 옛 주소로도 열린다', async ({ page }) => {
    const b = await book(page, '글', '둘째 글');
    await page.goto(`/studio/${b.pid}/bible`);
    await expect(rail(page).getByRole('link', { name: /설정 (제안|찾기)/ })).toHaveCount(0);
    await page.getByRole('link', { name: '원고에서 찾기' }).click();
    await expect(page).toHaveURL(`/studio/${b.pid}/proposals`);
    const tabs = page.getByRole('navigation', { name: '작품 바이블' });
    await expect(tabs.getByRole('link')).toHaveText(['설정 자료', '원고에서 찾기', '관계', '사건', '복선', 'AI에 보내지 않기']);
    await expect(tabs.locator('[aria-current]')).toHaveText('원고에서 찾기');
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('원고에서 설정 찾기');
    await expect(page).toHaveTitle(/^원고에서 설정 찾기 — /);
    await expect(page.getByText('AI가 확정한 원고를 읽고, 바이블에 아직 없는 인물·관계·세계관·사건·복선 같은 설정을 찾아 카드로 보여 줍니다.')).toBeVisible();
    await expect(page.locator('#sp-cards').getByText('아직 이 회차에서 찾아보지 않았습니다')).toBeVisible();
    await shot(page, '원고에서찾기-처음');
    await tabs.getByRole('link', { name: '관계' }).click();
    await expect(page).toHaveURL(`/studio/${b.pid}/bible#relations`);
    await expect(page.getByRole('tab', { name: '관계' })).toHaveAttribute('aria-selected', 'true');
    // 회차를 고르는 옛 주소도 그대로다.
    await page.goto(`/studio/${b.pid}/proposals?node=${b.ids[1]}`);
    await expect(page.locator('#sw-eps [aria-current]')).toContainText('부치지 못한 편지');
    await page.goto(`/studio/${b.pid}/bible`);
    await shot(page, '바이블');
  });

  test('메뉴·회차·도구를 따로 접고, 원고만 보기는 단추와 단축키로 켜고 끈다', async ({ page }) => {
    const b = await book(page, LONG, '둘째 글');
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(b.write());
    const paper = page.locator('.sw-sheet');
    expect((await paper.boundingBox())!.width).toBe(680);
    await shot(page, '집필-모두폄', [1440, 1024]);

    // 마우스로 접으면 원고의 초점이 그대로고, 키보드로 접으면 그 단추에 남아 같은 자리에서 다시 편다.
    await page.locator('#sw-ta').focus();
    await btn(page, hide.menu).click();
    await expect(rail(page)).toBeHidden();
    await expect(btn(page, show.menu)).toHaveAttribute('aria-expanded', 'false');
    await expect(page.locator('#sw-ta')).toBeFocused();
    await btn(page, show.menu).focus();
    await page.keyboard.press('Enter');
    await expect(rail(page)).toBeVisible();
    await expect(btn(page, hide.menu)).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(rail(page)).toBeHidden();
    await expect(list(page)).toBeVisible();
    await btn(page, hide.list).click();
    await expect(list(page)).toBeHidden();
    await btn(page, hide.tools).click();
    await expect(page.locator('.sw-dock')).toBeHidden();
    expect((await page.locator('#sw-main').boundingBox())!.width).toBe(1440);
    // 셋을 다 접은 것이 원고만 보기다. 글줄 폭은 그대로다.
    await expect(btn(page, show.all)).toBeVisible();
    expect((await paper.boundingBox())!.width).toBe(680);
    await shot(page, '집필-원고만', [1440, 1024]);

    // 새로 열어도 그대로이고, 단축키로 모두 편다.
    await page.reload();
    await expect(list(page)).toBeHidden();
    await expect(rail(page)).toBeHidden();
    await page.locator('#sw-ta').focus();
    await page.keyboard.press('ControlOrMeta+Backslash');
    await expect(rail(page)).toBeVisible();
    await expect(list(page)).toBeVisible();
    await expect(page.locator('.sw-dock')).toBeVisible();
    await expect(page.locator('#sw-ta')).toBeFocused();
    await expect(page.locator('#sw-ta')).toHaveValue(LONG);

    // 원고만 보기를 끄면 그 앞의 모양으로 돌아온다. Esc 는 끄지 않는다.
    await btn(page, hide.menu).click();
    await page.keyboard.press('ControlOrMeta+Backslash');
    await expect(list(page)).toBeHidden();
    await page.keyboard.press('Escape');
    await expect(list(page)).toBeHidden();
    await btn(page, show.all).click();
    await expect(list(page)).toBeVisible();
    await expect(rail(page)).toBeHidden();
  });

  test('도구가 접혀 있을 때 Esc 를 눌러도, 다시 펴면 열려 있던 탭이 그대로다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.write());
    const tab = page.getByRole('tab', { name: 'AI' }), side = page.locator('#sw-side');
    await tab.click();
    for (const [fold, unfold] of [[hide.all, show.all], [hide.tools, show.tools]]) {
      await btn(page, fold).click();
      await expect(side).toBeHidden();
      await page.locator('#sw-ta').focus();
      await page.keyboard.press('Escape');
      await expect(page.locator('#sw-ta')).toBeFocused();
      await btn(page, unfold).click();
      await expect(side, fold).toBeVisible();
      await expect(tab).toHaveAttribute('aria-selected', 'true');
    }
    // 접은 채 Esc 를 누르고 새로 열어도 탭을 기억한다.
    await btn(page, hide.tools).click();
    await page.keyboard.press('Escape');
    await page.reload();
    await btn(page, show.tools).click();
    await expect(side).toBeVisible();
    // 보이는 도구 칸은 전처럼 Esc 로 닫는다.
    await page.locator('#sw-ta').focus();
    await page.keyboard.press('Escape');
    await expect(side).toBeHidden();
  });

  test('접기 단추는 어느 화면에서나 같은 크기다', async ({ page }) => {
    const b = await book(page, '글');
    await page.setViewportSize({ width: 1440, height: 900 });
    const seen: unknown[] = [];
    for (const url of [`/studio/${b.pid}/outline`, b.write(), `/studio/${b.pid}/proposals`]) {
      await page.goto(url);
      seen.push(await page.locator('.sw-fold').evaluateAll((all) => all.slice(0, 2).map((e) => [e.getBoundingClientRect().width, e.getBoundingClientRect().height, getComputedStyle(e.querySelector('span')!).fontSize])));
    }
    expect(seen[1]).toEqual(seen[0]);
    expect(seen[2]).toEqual(seen[0]);
  });

  test('"이어쓰기" 동그라미는 어느 폭에서도 글을 가리거나 칸 밖으로 잘리지 않는다', async ({ page }) => {
    const b = await book(page, LONG);
    for (const tools of [false, true]) {
      for (const width of [1440, 1241, 1240, 1024, 821]) {
        await page.setViewportSize({ width, height: 900 });
        await page.goto(b.write());
        if ((await page.locator('#sw-side').isVisible()) !== tools) await page.getByRole('tab', { name: 'AI' }).click();
        await page.locator('#sw-ta').click({ position: { x: 5, y: 40 } });
        const dot = (await page.locator('.sw-goon').boundingBox())!, text = (await page.locator('#sw-ta').boundingBox())!, main = (await page.locator('#sw-main').boundingBox())!;
        expect(dot.x + dot.width, `${width} 글`).toBeLessThanOrEqual(text.x);
        expect(dot.x, `${width} 칸`).toBeGreaterThanOrEqual(main.x);
        expect(dot.width, `${width} 누를 크기`).toBeGreaterThanOrEqual(24);
      }
    }
  });

  test('집필 화면과 다른 화면은 접은 모양을 따로 기억한다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.write());
    await btn(page, hide.list).click();
    await btn(page, hide.menu).click();
    await page.goto(`/studio/${b.pid}/outline`);
    await expect(rail(page)).toBeVisible();
    await expect(list(page)).toBeVisible();
    await expect(page.locator('.sw-top').getByRole('button', { name: /도구|원고만/ })).toHaveCount(0);
    await btn(page, hide.menu).click();
    // 다른 화면끼리는 함께 기억한다.
    await page.goto(`/studio/${b.pid}/plan`);
    await expect(rail(page)).toBeHidden();
    await btn(page, show.menu).click();
    await page.goto(`/studio/${b.pid}/outline`);
    await expect(rail(page)).toBeVisible();
    await btn(page, hide.list).click();
    await shot(page, '목차-접음', [1440, 1024]);
    await page.goto(b.write());
    await expect(rail(page)).toBeHidden();
    await expect(list(page)).toBeHidden();
  });

  test('접힌 곳에는 키보드 초점이 가지 않고, 접을 때 그 안에 있던 초점은 단추로 온다', async ({ page }) => {
    const b = await book(page, '글', '둘째 글');
    await page.goto(b.write());
    await page.locator('#sw-eps a').first().focus();
    await page.keyboard.press('ControlOrMeta+Backslash');
    await expect(btn(page, show.list)).toBeFocused();
    await page.locator('#sw-ta').focus();
    for (let i = 0; i < 25; i++) {
      await page.keyboard.press('Tab');
      expect(await page.evaluate(() => !!document.activeElement!.closest('.sw-rail, .sw-left, .sw-dock, .sw-side'))).toBe(false);
    }
  });

  test('접고 펴도 읽던 줄이 그 자리에 있다', async ({ page }) => {
    const b = await book(page, LONG);
    await page.setViewportSize({ width: 1024, height: 800 });
    await page.goto(b.write());
    await page.getByRole('tab', { name: 'AI' }).click();
    /** 원고에서 20번째 문단이 시작하는 높이 — 거울층의 글자로 잰다. */
    const at = () => page.evaluate(() => {
      const glass = document.querySelector('#sw-mirror')!.firstChild as Text, i = glass.data.indexOf('20번째'), r = document.createRange();
      r.setStart(glass, i); r.setEnd(glass, i + 1);
      return Math.round(r.getBoundingClientRect().top);
    });
    await page.locator('#sw-main').evaluate((m) => {
      const glass = document.querySelector('#sw-mirror')!.firstChild as Text, i = glass.data.indexOf('20번째'), r = document.createRange();
      r.setStart(glass, i); r.setEnd(glass, i + 1);
      m.scrollTop += r.getBoundingClientRect().top - m.getBoundingClientRect().top - 4;
    });
    const before = await at();
    await btn(page, hide.all).click();
    await expect.poll(async () => Math.abs((await at()) - before)).toBeLessThanOrEqual(40);
    await btn(page, show.all).click();
    await expect.poll(async () => Math.abs((await at()) - before)).toBeLessThanOrEqual(40);
  });

  test('도구가 접혀 있어도 단축키로 AI 를 부르면 펴진다', async ({ page }) => {
    const b = await book(page, '글');
    await page.goto(b.write());
    await btn(page, hide.tools).click();
    await page.locator('#sw-ta').focus();
    await page.keyboard.press('ControlOrMeta+Enter');
    await expect(page.locator('#sw-dir')).toBeFocused();
    await expect(btn(page, hide.tools)).toHaveAttribute('aria-expanded', 'true');
    // 근거 구절을 보러 온 주소도 도구를 편다.
    await btn(page, hide.tools).click();
    await page.goto('about:blank');
    await page.goto(`${b.write()}#proposals`);
    await expect(page.locator('#sp-view')).toBeVisible();
  });

  test('좁은 화면에서 도구 칸을 열면 회차 목록이 저절로 접히고, 닫으면 돌아온다', async ({ page }) => {
    const b = await book(page, '글');
    await page.setViewportSize({ width: 1240, height: 800 });
    await page.goto(b.write());
    await expect(list(page)).toBeVisible();
    await page.getByRole('tab', { name: 'AI' }).click();
    await expect(list(page)).toBeHidden();
    await expect(rail(page)).toBeVisible();
    await expect(btn(page, show.list)).toHaveAttribute('aria-expanded', 'false');
    await shot(page, '집필-도구열림', [1024]);
    // 회차 단추를 누르면 목록이 이긴다 — 도구 칸이 닫힌다.
    await btn(page, show.list).click();
    await expect(list(page)).toBeVisible();
    await expect(page.locator('#sw-side')).toBeHidden();
    // 저절로 접힌 것은 기억하지 않는다 — 넓은 화면에서는 함께 보인다.
    await page.getByRole('tab', { name: 'AI' }).click();
    await page.setViewportSize({ width: 1241, height: 800 });
    await expect(list(page)).toBeVisible();
    await expect(page.locator('#sw-side')).toBeVisible();
  });

  test('접는 단추는 어느 폭에서도 위 막대를 넘치지 않는다', async ({ page }) => {
    const b = await book(page, LONG);
    await page.goto(b.write());
    await page.locator('#sw-ta').evaluate((el: HTMLTextAreaElement) => { el.setRangeText(' 더 쓴 글.', el.value.length, el.value.length, 'end'); el.dispatchEvent(new Event('input', { bubbles: true })); });
    await expect(page.locator('#sw-confirm')).toBeVisible();
    for (const width of [1440, 1280, 1024, 900, 821]) {
      await page.setViewportSize({ width, height: 800 });
      const top = (await page.locator('.sw-top').boundingBox())!;
      for (const b of await page.locator('.sw-top button:visible, .sw-top .cnt:visible').all()) {
        const box = (await b.boundingBox())!;
        expect(box.x >= top.x - 1 && box.x + box.width <= width + 1, `${width} ${await b.innerText()}`).toBe(true);
      }
      for (const name of ['메뉴', '회차 목록', '도구', '원고만']) await expect(btn(page, name).last(), `${width}`).toBeVisible();
    }
  });

  test('휴대폰 폭 — 접기 단추 없이 서랍으로 열고, 목차가 넘치지 않는다', async ({ page }) => {
    const b = await book(page, '글', '');
    await page.goto(`/studio/${b.pid}/outline`);
    await btn(page, hide.menu).click();
    await btn(page, hide.list).click();
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.locator('.sw-fold:visible')).toHaveCount(0);
    const wide = () => page.evaluate(() => [...document.querySelectorAll<HTMLElement>('.sw-main *')]
      .filter((e) => e.checkVisibility() && !e.closest('.sw-sr') && (e.getBoundingClientRect().right > innerWidth + 1 || e.getBoundingClientRect().left < -1)).map((e) => e.className || e.tagName));
    expect(await wide()).toEqual([]);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
    for (const id of b.ids) {
      const name = (await row(page, id).locator('.sw-t').boundingBox())!;
      expect(name.width, '제목이 세로로 서지 않는다').toBeGreaterThan(200);
      for (const x of [row(page, id).getByRole('link', { name: '집필 화면 열기' }), row(page, id).getByRole('button', { name: '삭제' })]) {
        const box = (await x.boundingBox())!;
        expect(box.x >= 0 && box.x + box.width <= 390).toBe(true);
        expect(box.height).toBeGreaterThanOrEqual(40);
      }
    }
    // 넓은 화면에서 접어 두었어도 서랍에는 메뉴 띠와 회차 목록이 다 있다.
    const burger = page.getByRole('button', { name: '메뉴와 회차 목록 열기' });
    await burger.click();
    await expect(rail(page)).toBeVisible();
    await expect(list(page)).toBeVisible();
    await expect(list(page).getByRole('link', { name: /목차 전체/ })).toBeFocused();
    await shot(page, '목차-서랍', [390]);
    await page.keyboard.press('Escape');
    await expect(rail(page)).toBeHidden();
    await expect(burger).toBeFocused();
    // 회차 목록이 없는 화면에서는 메뉴 띠만 나온다.
    await page.goto(`/studio/${b.pid}/plan`);
    await page.getByRole('button', { name: '메뉴 열기' }).click();
    await expect(rail(page).locator('[aria-current]')).toBeFocused();
    await rail(page).getByRole('link', { name: '발행' }).click();
    await expect(page).toHaveURL(`/studio/${b.pid}/publish`);
    // 휴대폰에서는 단축키가 아무것도 접지 않는다.
    await page.goto(b.write());
    await page.keyboard.press('ControlOrMeta+Backslash');
    await expect(page.locator('.sw-dock')).toBeVisible();
    await shot(page, '집필', [390]);
  });

  test('스크립트가 없어도 메뉴 띠와 목차로 다닌다', async ({ page, browser, baseURL }) => {
    const b = await book(page, '글');
    const ctx = await browser.newContext({ baseURL, storageState: ADMIN_STATE, javaScriptEnabled: false });
    const plain = await ctx.newPage();
    await plain.goto(`/studio/${b.pid}/outline`);
    await expect(plain.locator('.sw-fold:visible')).toHaveCount(0);
    await row(plain, b.ids[0]).getByRole('link', { name: '집필 화면 열기' }).click();
    await expect(plain).toHaveURL(b.write());
    await rail(plain).getByRole('link', { name: '기획' }).click();
    await expect(plain).toHaveURL(`/studio/${b.pid}/plan`);
    await ctx.close();
  });

  test('메뉴 띠의 영어·일본어 이름도 띠 안에 들어간다', async ({ page }) => {
    const b = await book(page, '글');
    // 고른 언어는 세션에 남고, 관리자 세션은 시험들이 함께 쓴다 — 꼭 되돌린다.
    try {
      for (const lang of ['en', 'ja']) {
        await page.request.get(`/lang/${lang}`);
        await page.goto(`/studio/${b.pid}/outline`);
        const cut = await page.locator('.sw-rail a').evaluateAll((all) => all.filter((e) => e.scrollWidth > e.clientWidth || e.getBoundingClientRect().height > 60).map((e) => e.textContent));
        expect(cut, lang).toEqual([]);
        expect(await page.locator('.sw-rail').innerText(), lang).not.toMatch(/[가-힣]|st\./);
        await shot(page, `목차-${lang}`, [1440]);
      }
    } finally {
      await page.request.get('/lang/ko');
    }
  });
});
