import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { fillEditor, uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

// 삭제 등은 confirm() 대화상자를 띄울 수 있어 자동 수락
test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('게시글 작성 → 조회 → 수정 → 댓글 작성/삭제 → 글 삭제', async ({ page }) => {
  // 1) 작성
  await page.goto('/board/free/write', { waitUntil: 'networkidle' });
  const title = `E2E글 ${uniq()}`;
  await page.fill('input[name="title"]', title);
  await fillEditor(page, 'E2E 본문 내용입니다. 라이프사이클 검증.');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button.btn-primary[type="submit"]').click(),
  ]);
  // 글 보기로 이동
  await expect(page).toHaveURL(/\/post\/\d+/);
  const postUrl = page.url();
  await expect(page.getByRole('heading', { name: title })).toBeVisible();
  await expect(page.getByText('E2E 본문 내용입니다')).toBeVisible();

  // 2) 수정
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('a[href$="/edit"]').first().click(),
  ]);
  const title2 = title + ' (수정됨)';
  await page.fill('input[name="title"]', title2);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button.btn-primary[type="submit"]').click(),
  ]);
  await expect(page.getByRole('heading', { name: title2 })).toBeVisible();

  // 3) 댓글 작성
  const commentText = `E2E 댓글 ${uniq()}`;
  await page.locator('textarea[name="content"]').first().fill(commentText);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action*="/comment"] button[type="submit"]').first().click(),
  ]);
  await expect(page.getByText(commentText)).toBeVisible();
  await expect(page.getByText(/댓글\s*1\s*개/)).toBeVisible();

  // 4) 댓글 삭제
  const delComment = page.locator('form[action*="/comment"][action*="/delete"] button[type="submit"], a[href*="/comment"][href*="delete"]').first();
  await Promise.all([page.waitForLoadState('networkidle'), delComment.click()]);
  await expect(page.getByText(commentText)).toHaveCount(0);

  // 5) 글 삭제
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  const delPost = page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first();
  await Promise.all([page.waitForLoadState('networkidle'), delPost.click()]);
  // 삭제 후 해당 글 접근 시 더 이상 노출되지 않고 홈으로 리다이렉트(D-060 친절 처리)
  await page.goto(postUrl, { waitUntil: 'domcontentloaded' });
  expect(new URL(page.url()).pathname, '삭제된 글 접근은 홈으로 리다이렉트').toBe('/');
});
