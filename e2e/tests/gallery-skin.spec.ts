import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { ensureBoard, writePost, uniq } from '../helpers';

// 게시판 스킨 (D-066): 갤러리 스킨 보드(picture)는 갤러리 레이아웃으로 렌더된다.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('갤러리 스킨 보드는 .gallery 레이아웃으로 렌더', async ({ page }) => {
  await ensureBoard(page, 'picture', '사진첩', 'gallery'); // CI 신선 DB엔 없음
  const title = `E2E갤러리 ${uniq()}`;
  const url = await writePost(page, 'picture', title, '갤러리 본문');
  await page.goto('/board/picture', { waitUntil: 'networkidle' });
  // 갤러리 스킨 컨테이너 + 카드
  await expect(page.locator('.gallery')).toBeVisible();
  await expect(page.locator('.gallery-card', { hasText: title }).first()).toBeVisible();

  // 정리
  await page.goto(url, { waitUntil: 'networkidle' });
  const del = page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first();
  if (await del.count()) await Promise.all([page.waitForLoadState('networkidle'), del.click()]);
});
