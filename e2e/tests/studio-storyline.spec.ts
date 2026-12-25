import { test, expect, type Page } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 작품 바이블의 관계·사건·복선 탭 (D-326). 모델 호출은 없다 — 화면과 저장만 본다.
// STUDIO_SHOTS=폴더 를 주면 탭마다 밝은·어두운, 1440·390 폭으로 그 폴더에 남긴다.

test.describe('작품 바이블: 관계·사건·복선', () => {
  test.use({ storageState: ADMIN_STATE });
  test.describe.configure({ mode: 'serial' });

  test.beforeEach(async ({ context }) => {
    await context.route((u) => !['127.0.0.1', 'localhost'].includes(u.hostname), (r) => r.abort());
  });

  /** 화면과 같은 세션으로 폼을 보낸다. */
  async function post(page: Page, url: string, form: Record<string, string>) {
    const html = await (await page.request.get('/studio/new')).text();
    const csrf_token = html.match(/name="csrf_token" value="([^"]+)"/)![1];
    return page.request.post(url, { form: { csrf_token, ...form }, headers: { accept: 'application/json', 'x-requested-with': 'fetch' } });
  }
  /** 회차 다섯(앞의 `written` 개는 쓴 것)과 인물 셋이 있는 책. */
  async function book(page: Page, written = 3) {
    const res = await post(page, '/studio', { title: `E2E관계 ${uniq()}`, kind: 'fiction', model_preset: 'local' });
    const pid = res.url().match(/\/studio\/(\d+)/)![1];
    await post(page, `/studio/${pid}/outline/add`, { kind: 'chapter', title: '첫 장' });
    const parent_id = (await (await page.request.get(`/studio/${pid}/outline`)).text()).match(/name="parent_id" value="(\d+)"/)![1];
    for (const title of ['막차', '꼬리표', '장부', '레일', '첫차']) await post(page, `/studio/${pid}/outline/add`, { kind: 'section', parent_id, title });
    const rows: { id: number }[] = await (await page.request.get(`/studio/${pid}/outline/status`)).json();
    const ids = rows.map((r) => String(r.id));
    for (const id of ids.slice(0, written))
      expect((await post(page, `/studio/${pid}/node/${id}/edit`, { content: '청운역은 육 년 전에 폐역이 됐다.', base_version: '0' })).status()).toBe(200);
    for (const name of ['서이도', '문하진', '윤 역장']) await post(page, `/studio/${pid}/bible/character/add`, { name });
    return { pid, ids };
  }
  const tab = (page: Page, name: string) => page.getByRole('tab', { name, exact: true });
  const side = (page: Page) => page.locator('#bv-side');
  const toast = (page: Page) => page.locator('#bv-toast');
  const step = (page: Page, label: string) => page.locator('#bv-p-rel .bv-step', { hasText: label });
  const events = (page: Page) => page.locator('#bv-evs > li .ttl');

  /** 테마를 바꿔 건다 — 어두운 테마는 사이트의 dark 테마 파일 그대로다. 색이 바뀌는 전환이 끝날 때까지 기다린다. */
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
  /** 밝은·어두운 × 1440·390 캡처. */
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
  /** 글자와 그 바탕의 대비(WCAG 2.x 상대 휘도). 바탕이 비치면 불투명한 조상까지 올라가 겹쳐 센다. */
  async function contrast(page: Page, selector: string) {
    return page.locator(selector).first().evaluate((el) => {
      const rgba = (c: string) => { const m = c.match(/[\d.]+/g)!.map(Number); return [m[0], m[1], m[2], m[3] ?? 1]; };
      const over = (top: number[], under: number[]) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
      const layers: number[][] = [];
      for (let n: Element | null = el; n; n = n.parentElement) {
        const bg = rgba(getComputedStyle(n).backgroundColor);
        if (bg[3] > 0) layers.push(bg);
        if (bg[3] === 1) break;
      }
      const back = layers.reduceRight((under, top) => over(top, under), [255, 255, 255, 1]);
      const text = over(rgba(getComputedStyle(el).color), back);
      const lum = (c: number[]) => { const [r, g, b] = c.map((v) => { const x = v / 255; return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
      const [hi, lo] = [lum(text), lum(back)].sort((a, b) => b - a);
      return (hi + 0.05) / (lo + 0.05);
    });
  }

  test('탭은 다섯이고 키보드로 옮겨 다닌다', async ({ page }) => {
    const { pid } = await book(page);
    await page.goto(`/studio/${pid}/bible`);
    await expect(page.getByRole('tab')).toHaveText(['설정 자료', '관계', '사건', '복선', 'AI에 보내지 않기']);
    await expect(tab(page, '설정 자료')).toHaveAttribute('aria-selected', 'true');
    await shot(page, '설정자료');
    // 왼쪽 메뉴에는 복선 화면이 따로 없다.
    await expect(page.locator('.studio-nav a[href$="/threads"]')).toHaveCount(0);

    await tab(page, '설정 자료').focus();
    await page.keyboard.press('ArrowRight');
    await expect(tab(page, '관계')).toBeFocused();
    await expect(page).toHaveURL(/#relations$/);
    await expect(page.getByRole('heading', { level: 1, name: '인물 관계' })).toBeVisible();
    await page.keyboard.press('ArrowRight');
    await expect(page.getByRole('heading', { level: 1, name: '사건 순서' })).toBeVisible();
    await page.keyboard.press('End');
    await expect(tab(page, 'AI에 보내지 않기')).toBeFocused();
    await expect(page).toHaveURL(/#ai$/);
    await page.keyboard.press('ArrowRight');
    await expect(tab(page, '설정 자료')).toBeFocused();
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.press('ArrowLeft');
    await expect(tab(page, '복선')).toHaveAttribute('aria-selected', 'true');
    await expect(page).toHaveURL(/#threads$/);
    // 고른 탭만 탭 순서에 있다.
    await expect(page.locator('.bv-tabs [tabindex="0"]')).toHaveCount(1);
    // 주소로 바로 열어도 그 탭이다.
    await page.goto(`/studio/${pid}/bible#events`);
    await expect(tab(page, '사건')).toHaveAttribute('aria-selected', 'true');
    await expect(page.getByRole('tabpanel', { name: '사건' })).toBeVisible();
  });

  test('관계를 적고, 회차에 따라 달라진 관계를 더한다', async ({ page }) => {
    const { pid } = await book(page);
    await page.goto(`/studio/${pid}/bible#relations`);
    await expect(page.getByText('적어 둔 관계가 없습니다')).toBeVisible();
    await shot(page, '관계-없음');

    await page.getByRole('button', { name: '관계 추가' }).click();
    await expect(side(page)).toBeVisible();
    await expect(side(page).getByLabel('누가')).toBeFocused();
    await shot(page, '관계-추가');
    // 빈 채로 저장하면 까닭을 알리고 그 칸으로 간다. 적은 것은 남는다.
    await side(page).getByLabel('덧붙일 말 (안 써도 됩니다)').fill('남길 글');
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(side(page).getByRole('alert')).toHaveText('어떤 관계인지 적어 주세요.');
    await expect(side(page).getByLabel('어떤 관계')).toBeFocused();
    await expect(side(page).getByLabel('덧붙일 말 (안 써도 됩니다)')).toHaveValue('남길 글');
    await side(page).getByLabel('어떤 관계').fill('역무원과 승객');
    await side(page).getByLabel('누구를').selectOption({ label: '서이도' });
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(side(page).getByRole('alert')).toHaveText('서로 다른 두 사람을 골라 주세요.');
    await shot(page, '관계-저장실패');
    await side(page).getByLabel('누구를').selectOption({ label: '문하진' });
    await side(page).getByLabel('어떤 관계').press('Enter');
    await expect(toast(page)).toHaveText('관계를 저장했습니다.');
    await expect(tab(page, '관계')).toHaveAttribute('aria-selected', 'true');
    await expect(step(page, '역무원과 승객')).toContainText('처음부터');
    await expect(step(page, '역무원과 승객')).toContainText('3화의 관계');

    // 같은 시작의 관계는 두 번 적지 못한다.
    await page.getByRole('button', { name: '서이도에서 문하진 관계의 변화 추가' }).click();
    await expect(side(page).getByRole('heading', { name: '서이도 → 문하진' })).toBeVisible();
    await expect(side(page).getByLabel('누가')).toBeHidden();
    await side(page).getByLabel('어떤 관계').fill('겹치는 관계');
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(side(page).getByRole('alert')).toHaveText('그 회차에서 시작하는 관계가 이미 있습니다.');
    // 2화부터, 5화부터 달라진다.
    await side(page).getByLabel('어떤 관계').fill('믿기 시작한 동료');
    await side(page).getByLabel('언제부터').selectOption({ label: '2화 꼬리표' });
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(step(page, '믿기 시작한 동료')).toContainText('3화의 관계');
    await page.getByRole('button', { name: '서이도에서 문하진 관계의 변화 추가' }).click();
    await side(page).getByLabel('어떤 관계').fill('등을 돌린 사이');
    await side(page).getByLabel('언제부터').selectOption({ label: '5화 첫차' });
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(step(page, '등을 돌린 사이')).toContainText('아직 보내지 않음');
    await expect(step(page, '역무원과 승객')).not.toContainText('3화의 관계');
    await expect(page.locator('#bv-p-rel .bv-step b')).toHaveText(['역무원과 승객', '믿기 시작한 동료', '등을 돌린 사이']);
    await shot(page, '관계');

    // 기준 회차를 바꾸면 그 회차의 관계에 표시가 간다.
    await page.getByLabel('기준 회차').selectOption({ label: '1화 막차' });
    await expect(page).toHaveURL(/\?at=\d+#relations$/);
    await expect(step(page, '역무원과 승객')).toContainText('1화의 관계');
    await expect(step(page, '믿기 시작한 동료')).toContainText('아직 보내지 않음');
    // Esc 로 닫으면 연 단추로 돌아간다.
    const add = page.getByRole('button', { name: '관계 추가' });
    await add.click();
    await page.keyboard.press('Escape');
    await expect(side(page)).toBeHidden();
    await expect(add).toBeFocused();
  });

  test('시작 회차가 지워진 관계는 자리를 잃고, 다시 고를 수 있다', async ({ page }) => {
    const { pid, ids } = await book(page);
    const cast = [...(await (await page.request.get(`/studio/${pid}/bible`)).text()).matchAll(/data-relations-of="(\d+)"/g)].map((m) => m[1]);
    expect((await post(page, `/studio/${pid}/bible/relation/add`, { from: cast[0], to: cast[1], label: '빚진 사이', start: ids[4] })).status()).toBe(200);
    expect((await post(page, `/studio/${pid}/outline/node/${ids[4]}/delete`, {})).status()).toBeLessThan(400);
    await page.goto(`/studio/${pid}/bible#relations`);
    await expect(step(page, '빚진 사이')).toContainText('위치 없음');
    await expect(step(page, '빚진 사이')).toContainText('시작 회차가 지워져 AI에 보내지 않습니다.');
    await shot(page, '관계-위치없음');
    await page.getByRole('button', { name: '시작 회차 고르기' }).click();
    await side(page).getByLabel('시작 회차').selectOption({ label: '2화 꼬리표' });
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(toast(page)).toHaveText('시작 회차를 정했습니다.');
    await expect(step(page, '빚진 사이')).toContainText('2화부터');
    // 인물을 지우기 전에 딸린 관계가 함께 지워진다고 알린다.
    await tab(page, '설정 자료').click();
    let asked = '';
    page.once('dialog', (d) => { asked = d.message(); void d.dismiss(); });
    await page.locator(`form[data-relations-of="${cast[0]}"] button`).click();
    expect(asked).toBe('이 인물이 낀 관계 1개도 함께 지워집니다. 삭제할까요?');
  });

  test('사건을 적고 이야기 속 차례를 옮긴다', async ({ page }) => {
    const { pid } = await book(page);
    await page.goto(`/studio/${pid}/bible#events`);
    await expect(page.getByText('지금 쓰는 3화까지 나온 사건만 AI에 보냅니다.')).toBeVisible();
    await expect(page.getByText('적어 둔 사건이 없습니다')).toBeVisible();
    for (const [title, time, ep] of [['막차가 선다', '오늘 밤', '1화 막차'], ['청운역이 폐역이 된다', '육 년 전 겨울', '3화 장부'], ['첫차가 온다', '', '5화 첫차']]) {
      await page.getByRole('button', { name: '사건 추가' }).click();
      if (title === '막차가 선다') {
        await side(page).getByRole('button', { name: '저장' }).click();
        await expect(side(page).getByRole('alert')).toHaveText('무슨 일인지 적어 주세요.');
        await expect(side(page).getByLabel('무슨 일이')).toBeFocused();
        await shot(page, '사건-추가');
      }
      await side(page).getByLabel('무슨 일이').fill(title);
      await side(page).getByLabel('이야기 속 언제').fill(time);
      await side(page).getByLabel('나오는 회차').selectOption({ label: ep });
      await side(page).getByRole('button', { name: '저장' }).click();
      await expect(toast(page)).toHaveText('사건을 저장했습니다.');
    }
    await expect(events(page)).toHaveText(['막차가 선다', '청운역이 폐역이 된다', '첫차가 온다']);
    await expect(page.locator('#bv-evs > li', { hasText: '첫차가 온다' })).toContainText('아직 보내지 않음');
    await expect(page.locator('#bv-evs > li', { hasText: '청운역이 폐역이 된다' })).toContainText('3화에 나옴');
    // 맨 앞은 더 앞으로, 맨 뒤는 더 뒤로 못 간다.
    await expect(page.getByRole('button', { name: '막차가 선다, 앞으로 옮기기' })).toBeDisabled();
    await expect(page.getByRole('button', { name: '첫차가 온다, 뒤로 옮기기' })).toBeDisabled();

    // 키보드로 옮긴다 — 옮긴 뒤에도 같은 단추에 초점이 남는다.
    const up = page.getByRole('button', { name: '청운역이 폐역이 된다, 앞으로 옮기기' });
    await up.focus();
    await page.keyboard.press('Enter');
    await expect(events(page)).toHaveText(['청운역이 폐역이 된다', '막차가 선다', '첫차가 온다']);
    await expect(page.getByRole('button', { name: '청운역이 폐역이 된다, 뒤로 옮기기' })).toBeFocused();
    await shot(page, '사건');
    // 회차 순서로 보면 옮기는 단추가 없다. 돌아오면 이야기 속 차례 그대로다.
    await page.getByRole('radio', { name: '회차 순서' }).check();
    await expect(events(page)).toHaveText(['막차가 선다', '청운역이 폐역이 된다', '첫차가 온다']);
    await expect(page.locator('#bv-evs [data-mv]').first()).toBeHidden();
    await shot(page, '사건-회차순서');
    await page.getByRole('radio', { name: '일어난 순서' }).check();
    await expect(events(page)).toHaveText(['청운역이 폐역이 된다', '막차가 선다', '첫차가 온다']);
    await page.reload();
    await expect(events(page)).toHaveText(['청운역이 폐역이 된다', '막차가 선다', '첫차가 온다']);
  });

  test('복선은 거둘 회차를 정하고, 지난 것을 따로 보인다', async ({ page }) => {
    const { pid, ids } = await book(page);
    // 옛 주소는 복선 탭으로 간다.
    await page.goto(`/studio/${pid}/threads`);
    await expect(page).toHaveURL(new RegExp(`/studio/${pid}/bible#threads$`));
    await expect(tab(page, '복선')).toHaveAttribute('aria-selected', 'true');
    await expect(page.getByText('적어 둔 복선이 없습니다')).toBeVisible();
    await shot(page, '복선-없음');

    await page.getByRole('button', { name: '복선 추가' }).click();
    await side(page).getByLabel('심은 내용').fill('접수일이 내일인 꼬리표');
    await side(page).getByLabel('심은 회차').selectOption({ label: '1화 막차' });
    await side(page).getByLabel('거둘 회차').selectOption({ label: '2화 꼬리표' });
    // 거둘 회차는 심은 회차부터 고를 수 있다 — 심은 회차를 바꾸면 따라 바뀐다.
    await side(page).getByLabel('심은 회차').selectOption({ label: '3화 장부' });
    await expect(side(page).getByLabel('거둘 회차')).toHaveValue('');
    await expect(side(page).getByLabel('거둘 회차').locator('option:disabled')).toHaveText(['1화 막차', '2화 꼬리표']);
    await side(page).getByLabel('심은 회차').selectOption({ label: '1화 막차' });
    await expect(side(page).getByLabel('거둘 회차').locator('option:disabled')).toHaveCount(0);
    await side(page).getByLabel('거둘 회차').selectOption({ label: '2화 꼬리표' });
    await shot(page, '복선-추가');
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(page).toHaveURL(/#threads$/);
    await expect(toast(page)).toHaveText('복선을 저장했습니다.');
    const late = page.locator('#bv-th-late li', { hasText: '접수일이 내일인 꼬리표' });
    await expect(late).toContainText('지남');
    await expect(late).toContainText('1화에 심음 · 2화에서 거두기로 했음');
    expect((await post(page, `/studio/${pid}/threads/add`, { label: '두 번째 칸의 승객', planted_node: ids[1] })).status()).toBeLessThan(400);
    expect((await post(page, `/studio/${pid}/threads/add`, { label: '보관 기한 없음', planted_node: ids[0], due_node: ids[2] })).status()).toBeLessThan(400);
    await page.reload();
    await expect(page.locator('#bv-th-now li')).toContainText(['보관 기한 없음']);
    await expect(page.locator('#bv-th-rest li')).toContainText(['두 번째 칸의 승객']);
    await shot(page, '복선');

    // 거둘 회차는 고르면 바로 저장한다. 심은 회차보다 앞은 고를 수 없다.
    const due = page.getByLabel('두 번째 칸의 승객, 거둘 회차');
    await expect(due.locator('option')).toHaveText(['거둘 회차 안 정함', '2화 꼬리표', '3화 장부', '4화 레일', '5화 첫차']);
    await due.selectOption({ label: '4화 레일' });
    await expect(toast(page)).toHaveText('4화에서 거두기로 했습니다.');
    await expect(page.getByLabel('두 번째 칸의 승객, 거둘 회차')).toHaveValue(ids[3]);
    // 서버도 심은 회차보다 앞선 거둘 회차를 받지 않는다.
    expect((await post(page, `/studio/${pid}/threads/add`, { label: '앞선 복선', planted_node: ids[2], due_node: ids[0] })).status()).toBe(400);
    // 거둠 — 거두기로 한 회차(2화)가 아니라 지금 쓰는 회차(3화)에서 거둔 것으로 적힌다.
    await page.getByRole('button', { name: '접수일이 내일인 꼬리표, 거둠으로 표시' }).click();
    await expect(toast(page)).toHaveText('3화에서 거둔 것으로 표시했습니다.');
    await expect(page.locator('#bv-th-late')).toHaveCount(0);
    const done = page.locator('#bv-th-done');
    await done.locator('summary').click();
    await expect(done.locator('li')).toContainText('1화에 심음 · 3화에서 거둠');
    // 거둔 회차는 골라서 고친다 — 심은 회차보다 앞은 없다.
    const got = page.getByLabel('접수일이 내일인 꼬리표, 거둔 회차');
    await expect(got).toHaveValue(ids[2]);
    await got.selectOption({ label: '2화 꼬리표' });
    await expect(toast(page)).toHaveText('거둔 회차를 고쳤습니다.');
    await page.locator('#bv-th-done summary').click();
    await expect(page.locator('#bv-th-done li')).toContainText('1화에 심음 · 2화에서 거둠');
    await expect(page.getByLabel('접수일이 내일인 꼬리표, 거둔 회차')).toHaveValue(ids[1]);
    await shot(page, '복선-거둔것');
    await page.getByRole('button', { name: '접수일이 내일인 꼬리표, 다시 열기' }).click();
    await expect(page.locator('#bv-th-late li')).toContainText(['접수일이 내일인 꼬리표']);
    // 지우기도 이 탭에서 한다.
    page.once('dialog', (d) => void d.accept());
    await page.getByRole('button', { name: '접수일이 내일인 꼬리표, 지우기' }).click();
    await expect(page).toHaveURL(/#threads$/);
    await expect(page.locator('#bv-p-th')).not.toContainText('접수일이 내일인 꼬리표');
  });

  test('복선 이름이 빈칸뿐이면 보내지 않고 까닭을 알린다', async ({ page }) => {
    const { pid } = await book(page);
    await page.goto(`/studio/${pid}/bible#threads`);
    await page.getByRole('button', { name: '복선 추가' }).click();
    let sent = 0;
    page.on('request', (r) => { if (r.method() === 'POST') sent++; });
    await side(page).getByLabel('심은 내용').fill('   ');
    await side(page).getByLabel('심은 회차').selectOption({ label: '2화 꼬리표' });
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(side(page).getByRole('alert')).toHaveText('심은 내용을 적어 주세요.');
    await expect(side(page).getByLabel('심은 내용')).toBeFocused();
    await expect(side(page).getByLabel('심은 회차').locator('option:checked')).toHaveText('2화 꼬리표');
    expect(sent).toBe(0);
    // 고쳐서 다시 누르면 저장한다.
    await side(page).getByLabel('심은 내용').fill('보관 기한 없음');
    await page.keyboard.press('Enter');
    await expect(toast(page)).toHaveText('복선을 저장했습니다.');
    await expect(page.locator('#bv-p-th')).toContainText('보관 기한 없음');
  });

  test('관계와 사건도 AI에 보내지 않을 수 있다', async ({ page }) => {
    const { pid, ids } = await book(page);
    const cast = [...(await (await page.request.get(`/studio/${pid}/bible`)).text()).matchAll(/data-relations-of="(\d+)"/g)].map((m) => m[1]);
    await post(page, `/studio/${pid}/bible/relation/add`, { from: cast[2], to: cast[1], label: '딸', start: '' });
    await post(page, `/studio/${pid}/bible/event/add`, { title: '청운역이 폐역이 된다', story_time: '육 년 전 겨울', node: ids[0] });
    await page.goto(`/studio/${pid}/bible#ai`);
    const sw = (name: string) => page.getByRole('switch', { name: `${name}, AI에 보내지 않기`, exact: true });
    await sw('윤 역장 → 문하진: 딸').click();
    await expect(sw('윤 역장 → 문하진: 딸')).toHaveAttribute('aria-checked', 'true');
    await sw('청운역이 폐역이 된다').click();
    await expect(sw('청운역이 폐역이 된다')).toHaveAttribute('aria-checked', 'true');
    await shot(page, 'AI제외');
    // 관계·사건 탭에 표시가 붙고, 다시 열어도 그대로다.
    await page.reload();
    await expect(sw('윤 역장 → 문하진: 딸')).toHaveAttribute('aria-checked', 'true');
    await tab(page, '관계').click();
    await expect(step(page, '딸').getByText('AI에 보내지 않음')).toBeVisible();
    await tab(page, '사건').click();
    await expect(page.locator('#bv-evs > li', { hasText: '청운역이 폐역이 된다' }).getByText('AI에 보내지 않음')).toBeVisible();
  });

  test('관계와 사건을 고치고 지운다. 자리를 잃은 사건은 회차를 다시 고른다', async ({ page }) => {
    const { pid, ids } = await book(page);
    const cast = [...(await (await page.request.get(`/studio/${pid}/bible`)).text()).matchAll(/data-relations-of="(\d+)"/g)].map((m) => m[1]);
    expect((await post(page, `/studio/${pid}/bible/relation/add`, { from: cast[0], to: cast[1], label: '동료', note: '아직 서먹하다', start: ids[1] })).status()).toBe(200);
    expect((await post(page, `/studio/${pid}/bible/event/add`, { title: '막차가 선다', story_time: '그날 밤', node: ids[4] })).status()).toBe(200);
    expect((await post(page, `/studio/${pid}/bible/event/add`, { title: '첫차가 온다', node: ids[0] })).status()).toBe(200);
    expect((await post(page, `/studio/${pid}/outline/node/${ids[4]}/delete`, {})).status()).toBeLessThan(400);

    // 관계 — 지금 값이 채워져 열린다.
    await page.goto(`/studio/${pid}/bible#relations`);
    const fix = page.getByRole('button', { name: '서이도 → 문하진: 동료, 고치기' });
    await fix.click();
    await expect(side(page).getByRole('heading', { name: '관계 고치기' })).toBeVisible();
    await expect(side(page).getByLabel('어떤 관계')).toHaveValue('동료');
    await expect(side(page).getByLabel('덧붙일 말 (안 써도 됩니다)')).toHaveValue('아직 서먹하다');
    await expect(side(page).getByLabel('언제부터')).toHaveValue(ids[1]);
    await shot(page, '관계-고치기');
    await side(page).getByLabel('어떤 관계').fill('');
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(side(page).getByRole('alert')).toHaveText('어떤 관계인지 적어 주세요.');
    await side(page).getByLabel('어떤 관계').fill('등을 돌린 사이');
    await side(page).getByLabel('언제부터').selectOption({ label: '처음부터' });
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(toast(page)).toHaveText('관계를 저장했습니다.');
    await expect(step(page, '등을 돌린 사이')).toContainText('처음부터');
    await expect(step(page, '등을 돌린 사이')).toContainText('아직 서먹하다');
    // 지우기는 묻고 나서 — 아니라고 하면 남는다.
    const drop = page.getByRole('button', { name: '서이도 → 문하진: 등을 돌린 사이, 지우기' });
    let asked = '';
    page.once('dialog', (d) => { asked = d.message(); void d.dismiss(); });
    await drop.click();
    expect(asked).toBe('이 관계를 삭제할까요?');
    await expect(step(page, '등을 돌린 사이')).toBeVisible();
    page.once('dialog', (d) => void d.accept());
    await drop.click();
    await expect(page).toHaveURL(/#relations$/);
    await expect(page.getByText('적어 둔 관계가 없습니다')).toBeVisible();

    // 사건 — 나오는 회차(5화)가 지워져 자리를 잃었다. 회차를 다시 고르면 되살아난다.
    await tab(page, '사건').click();
    const lost = page.locator('#bv-evs > li', { hasText: '막차가 선다' });
    await expect(lost).toContainText('위치 없음');
    await expect(lost).toContainText('나오는 회차가 지워져 AI에 보내지 않습니다.');
    await shot(page, '사건-위치없음');
    await page.getByRole('button', { name: '막차가 선다, 고치기' }).click();
    await expect(side(page).getByRole('heading', { name: '사건 고치기' })).toBeVisible();
    await expect(side(page).getByLabel('무슨 일이')).toHaveValue('막차가 선다');
    await expect(side(page).getByLabel('이야기 속 언제')).toHaveValue('그날 밤');
    // 자리를 잃은 사건의 회차 칸은 지금 쓰는 회차다.
    await expect(side(page).getByLabel('나오는 회차')).toHaveValue(ids[2]);
    await shot(page, '사건-고치기');
    await side(page).getByLabel('무슨 일이').fill('막차가 멈춘다');
    await side(page).getByLabel('나오는 회차').selectOption({ label: '2화 꼬리표' });
    await side(page).getByRole('button', { name: '저장' }).click();
    await expect(toast(page)).toHaveText('사건을 저장했습니다.');
    const fixed = page.locator('#bv-evs > li', { hasText: '막차가 멈춘다' });
    await expect(fixed).toContainText('2화에 나옴');
    await expect(fixed).not.toContainText('위치 없음');
    // 자리가 있는 사건은 그 회차가 골라져 열린다.
    await page.getByRole('button', { name: '첫차가 온다, 고치기' }).click();
    await expect(side(page).getByLabel('나오는 회차')).toHaveValue(ids[0]);
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: '첫차가 온다, 고치기' })).toBeFocused();
    page.once('dialog', (d) => { asked = d.message(); void d.accept(); });
    await page.getByRole('button', { name: '막차가 멈춘다, 지우기' }).click();
    await expect(page).toHaveURL(/#events$/);
    expect(asked).toBe('이 사건을 삭제할까요?');
    await expect(events(page)).toHaveText(['첫차가 온다']);
  });

  test('밝은·어두운 테마 모두 알림과 고른 단추의 글자가 읽힌다 (대비 4.5:1)', async ({ page }) => {
    const { pid, ids } = await book(page);
    expect((await post(page, `/studio/${pid}/bible/event/add`, { title: '막차가 선다', node: ids[0] })).status()).toBe(200);
    expect((await post(page, `/studio/${pid}/threads/add`, { label: '접수일이 내일인 꼬리표', planted_node: ids[0] })).status()).toBeLessThan(400);
    await page.goto(`/studio/${pid}/bible#threads`);
    // 알림을 실제로 띄운다 — 거둘 회차를 고르면 저장하고 알린다.
    await page.getByLabel('접수일이 내일인 꼬리표, 거둘 회차').selectOption({ label: '4화 레일' });
    await expect(toast(page)).toHaveText('4화에서 거두기로 했습니다.');
    const seen: Record<string, number> = {};
    for (const dark of [false, true]) {
      await theme(page, dark);
      const name = dark ? '어두운' : '밝은';
      seen[`${name} 알림`] = await contrast(page, '#bv-toast');
      await tab(page, '사건').click();
      await expect(page.getByRole('radio', { name: '일어난 순서' })).toBeChecked();
      seen[`${name} 고른 단추`] = await contrast(page, '.bv-pills input:checked + span');
      seen[`${name} 안 고른 단추`] = await contrast(page, '.bv-pills input:not(:checked) + span');
      await tab(page, '복선').click();
    }
    // 어두운 테마에서 알림이 뜬 모습을 남긴다.
    await page.getByLabel('접수일이 내일인 꼬리표, 거둘 회차').selectOption({ label: '5화 첫차' });
    // 앞의 알림이 아직 떠 있을 수 있다 — 다시 읽은 화면의 새 알림을 기다린다.
    await expect(toast(page)).toHaveText('5화에서 거두기로 했습니다.');
    if (process.env.STUDIO_SHOTS) {
      await theme(page, true);
      await page.screenshot({ path: path.join(process.env.STUDIO_SHOTS, '복선-알림-1440-어두운.png') });
      await theme(page, false);
    }
    for (const [what, ratio] of Object.entries(seen)) expect(ratio, `${what} ${ratio.toFixed(2)}:1`).toBeGreaterThanOrEqual(4.5);
    console.log('대비', JSON.stringify(Object.fromEntries(Object.entries(seen).map(([k, v]) => [k, Number(v.toFixed(2))]))));
  });

  test('좁은 화면에서는 탭 줄을 옆으로 밀고, 폼은 아래에서 올라온다', async ({ page }) => {
    const { pid } = await book(page);
    await page.setViewportSize({ width: 320, height: 700 });
    await page.goto(`/studio/${pid}/bible`);
    const tabs = page.locator('.bv-tabs');
    // 탭 줄만 넘치고 쪽 전체는 옆으로 밀리지 않는다.
    expect(await tabs.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    await tab(page, '설정 자료').focus();
    await page.keyboard.press('End');
    await expect(tab(page, 'AI에 보내지 않기')).toBeInViewport({ ratio: 1 });
    if (process.env.STUDIO_SHOTS) {
      fs.mkdirSync(process.env.STUDIO_SHOTS, { recursive: true });
      await page.screenshot({ path: path.join(process.env.STUDIO_SHOTS, '탭넘침-320-끝.png') });
      await page.setViewportSize({ width: 390, height: 844 });
      await page.screenshot({ path: path.join(process.env.STUDIO_SHOTS, '탭넘침-390-끝.png') });
      await page.keyboard.press('Home');
      await page.screenshot({ path: path.join(process.env.STUDIO_SHOTS, '탭넘침-390-처음.png') });
    }
    await page.setViewportSize({ width: 390, height: 844 });
    await tab(page, '관계').click();
    await page.getByRole('button', { name: '관계 추가' }).click();
    const box = (await side(page).boundingBox())!;
    expect(Math.round(box.x)).toBe(0);
    expect(Math.round(box.width)).toBe(390);
    expect(Math.round(box.y + box.height)).toBe(844);
    // 누를 것은 44px 이상이다.
    for (const el of await side(page).locator('input, select, button').all()) expect((await el.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  });
});
