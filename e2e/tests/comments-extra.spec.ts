import { test, expect, Browser, Page } from '@playwright/test';
import { registerUser, writePost, uniq } from '../helpers';

// 비밀댓글 접근제어 + 댓글 좋아요(본인 댓글 제외).
test.use({ storageState: { cookies: [], origins: [] } });

async function freshUser(browser: Browser, baseURL?: string): Promise<{ page: Page; close: () => Promise<void> }> {
  const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const page = await ctx.newPage();
  page.on('dialog', (d) => d.accept());
  await registerUser(page);
  return { page, close: () => ctx.close() };
}

async function addComment(page: Page, postUrl: string, body: string, secret = false) {
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  await page.locator('#comment-form textarea[name="content"]').fill(body);
  if (secret) await page.locator('#comment-form input[name="is_secret"]').check();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#comment-form button[type="submit"]').click(),
  ]);
}

test('비밀댓글 — 글쓴이는 열람, 다른 회원은 내용 비노출', async ({ browser, baseURL }) => {
  const author = await freshUser(browser, baseURL); // 글쓴이
  const commenter = await freshUser(browser, baseURL);
  const other = await freshUser(browser, baseURL);
  try {
    const postUrl = await writePost(author.page, 'free', `E2E비밀댓글글 ${uniq()}`);
    const secretBody = `비밀댓글내용 ${uniq()}`;
    await addComment(commenter.page, postUrl, secretBody, true);

    // 글쓴이(author)는 비밀댓글 내용 열람 가능
    await author.page.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(author.page.getByText(secretBody)).toBeVisible();

    // 다른 회원(other)은 내용 미노출(🔒만)
    await other.page.goto(postUrl, { waitUntil: 'networkidle' });
    await expect(other.page.getByText(secretBody)).toHaveCount(0);
  } finally {
    await author.close();
    await commenter.close();
    await other.close();
  }
});

test('댓글 좋아요 — 타인 댓글에 좋아요 시 카운트 증가', async ({ browser, baseURL }) => {
  const author = await freshUser(browser, baseURL);
  const commenter = await freshUser(browser, baseURL);
  try {
    const postUrl = await writePost(author.page, 'free', `E2E댓글좋아요글 ${uniq()}`);
    await addComment(commenter.page, postUrl, `좋아요대상댓글 ${uniq()}`);

    // author가 commenter의 댓글에 좋아요(본인 댓글 아님)
    await author.page.goto(postUrl, { waitUntil: 'networkidle' });
    await Promise.all([
      author.page.waitForLoadState('networkidle'),
      author.page.locator('form[action$="/like"] button[type="submit"]').first().click(),
    ]);
    await expect(author.page.locator('form[action$="/like"] button').first()).toContainText('👍 1');
  } finally {
    await author.close();
    await commenter.close();
  }
});
