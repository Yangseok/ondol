import { test, expect, Browser, Page } from '@playwright/test';
import { adminContext, registerUser, fillEditor, uniq } from '../helpers';

// 비밀글 접근제어: 작성자·관리자만 열람, 다른 회원은 차단.
test.use({ storageState: { cookies: [], origins: [] } });

async function freshUser(browser: Browser, baseURL?: string): Promise<{ page: Page; close: () => Promise<void> }> {
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  page.on('dialog', (d) => d.accept());
  await registerUser(page);
  return { page, close: () => ctx.close() };
}

test('비밀글 — 작성자/관리자만 열람, 다른 회원은 차단', async ({ browser, baseURL }) => {
  const author = await freshUser(browser, baseURL);
  const other = await freshUser(browser, baseURL);
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const body = `비밀본문 ${uniq()}`;

  try {
    // 작성자: 비밀글 작성
    await author.page.goto('/board/free/write', { waitUntil: 'networkidle' });
    await author.page.fill('input[name="title"]', `E2E비밀글 ${uniq()}`);
    await fillEditor(author.page, body);
    await author.page.locator('input[name="is_secret"]').check();
    await Promise.all([
      author.page.waitForLoadState('networkidle'),
      author.page.locator('#post-form button.btn-primary[type="submit"]').click(),
    ]);
    await expect(author.page).toHaveURL(/\/post\/\d+/);
    const postUrl = author.page.url();

    // 작성자 본인은 본문 열람 가능
    await author.page.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(author.page.getByText(body)).toBeVisible();

    // 다른 회원: 차단 → 게시판으로 리다이렉트 + 안내, 본문 미노출
    await other.page.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(other.page.getByText(body)).toHaveCount(0);
    await expect(other.page.getByText('작성자와 관리자만')).toBeVisible();

    // 관리자: 열람 가능
    await admin.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(admin.getByText(body)).toBeVisible();

    // 정리: 관리자가 글 삭제
    const del = admin.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first();
    if (await del.count()) await Promise.all([admin.waitForLoadState('networkidle'), del.click()]);
  } finally {
    await author.close();
    await other.close();
    await closeAdmin();
  }
});
