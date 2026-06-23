import { test, expect, Browser, Page } from '@playwright/test';
import { registerUser, uniq } from '../helpers';

// admin.json에 의존하지 않도록 두 명의 신규 회원으로 검증(발신 A → 수신 B).
test.use({ storageState: { cookies: [], origins: [] } });

async function freshUser(browser: Browser, baseURL?: string): Promise<{ page: Page; close: () => Promise<void>; username: string }> {
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  page.on('dialog', (d) => d.accept());
  const creds = await registerUser(page);
  return { page, close: () => ctx.close(), username: creds.username };
}

test('쪽지 전송(회원A→회원B) → 보낸함 + 받은함 노출 → 읽음 → 삭제', async ({ browser, baseURL }) => {
  const a = await freshUser(browser, baseURL);
  const b = await freshUser(browser, baseURL);
  try {
    const body = `E2E쪽지 ${uniq()}`;
    // A → B 전송
    await a.page.goto('/messages', { waitUntil: 'networkidle' });
    await a.page.locator('form[action="/messages"] input[name="to"]').fill(b.username);
    await a.page.locator('form[action="/messages"] textarea[name="content"]').fill(body);
    await Promise.all([
      a.page.waitForLoadState('networkidle'),
      a.page.locator('form[action="/messages"] button[type="submit"]').click(),
    ]);
    // A 보낸쪽지함
    await a.page.goto('/messages/sent', { waitUntil: 'networkidle' });
    await expect(a.page.getByText(body)).toBeVisible();

    // B 받은쪽지함 → 읽음 → 삭제
    await b.page.goto('/messages', { waitUntil: 'networkidle' });
    await expect(b.page.getByText(body)).toBeVisible();
    const readBtn = b.page.locator('form[action$="/read"] button').first();
    if (await readBtn.count()) {
      await Promise.all([b.page.waitForLoadState('networkidle'), readBtn.click()]);
    }
    await Promise.all([
      b.page.waitForLoadState('networkidle'),
      b.page.locator('form[action$="/delete"] button').first().click(),
    ]);
    await b.page.goto('/messages', { waitUntil: 'networkidle' });
    await expect(b.page.getByText(body)).toHaveCount(0);
  } finally {
    await a.close();
    await b.close();
  }
});
