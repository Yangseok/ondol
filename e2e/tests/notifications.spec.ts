import { test, expect, Browser, Page } from '@playwright/test';
import { registerUser, writePost, uniq } from '../helpers';

// admin 비의존 — 두 명의 신규 회원으로 알림을 결정적으로 생성(댓글 → 글쓴이 알림, D-011).
test.use({ storageState: { cookies: [], origins: [] } });

async function freshUser(browser: Browser, baseURL?: string): Promise<{ page: Page; close: () => Promise<void>; username: string }> {
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  page.on('dialog', (d) => d.accept());
  const creds = await registerUser(page);
  return { page, close: () => ctx.close(), username: creds.username };
}

test('댓글이 글쓴이에게 알림 생성 → 목록 노출 → 모두 읽음', async ({ browser, baseURL }) => {
  const a = await freshUser(browser, baseURL); // 글쓴이
  const b = await freshUser(browser, baseURL); // 댓글러
  try {
    // A가 글 작성
    const postUrl = await writePost(a.page, 'free', `E2E알림글 ${uniq()}`);

    // B가 A의 글에 댓글 → A에게 알림
    await b.page.goto(postUrl, { waitUntil: 'networkidle' });
    await b.page.locator('#comment-form textarea[name="content"]').fill('알림 트리거 댓글');
    await Promise.all([
      b.page.waitForLoadState('networkidle'),
      b.page.locator('#comment-form button[type="submit"]').click(),
    ]);

    // A의 알림함에 안 읽은 알림 노출
    await a.page.goto('/notifications', { waitUntil: 'networkidle' });
    await expect(a.page.locator('.notif-item')).toHaveCount(1);
    await expect(a.page.locator('.notif-item.unread')).toHaveCount(1);

    // 모두 읽음 처리 → unread 없음
    await Promise.all([
      a.page.waitForLoadState('networkidle'),
      a.page.locator('form[action="/notifications/read-all"] button[type="submit"]').click(),
    ]);
    await a.page.goto('/notifications', { waitUntil: 'networkidle' });
    await expect(a.page.locator('.notif-item.unread')).toHaveCount(0);
    await expect(a.page.locator('.notif-item')).toHaveCount(1); // 알림 자체는 남음
  } finally {
    await a.close();
    await b.close();
  }
});
