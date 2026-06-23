import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { fillEditor, uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test('위키 문서 생성 → 조회 → 편집 → 히스토리(2개 리비전)', async ({ page }) => {
  const title = `E2E위키_${uniq()}`;
  const body1 = '위키 최초 본문입니다.';
  const body2 = '위키 편집된 본문입니다.';

  // 생성: 없는 문서 편집 진입 → 작성 폼
  await page.goto(`/wiki/${encodeURIComponent(title)}/edit`, { waitUntil: 'networkidle' });
  if (await page.locator('input[name="title"]').count()) {
    await page.fill('input[name="title"]', title);
  }
  await fillEditor(page, body1);
  if (await page.locator('input[name="comment"]').count()) await page.fill('input[name="comment"]', '최초 작성');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#wiki-form button.btn-primary[type="submit"]').click(),
  ]);

  // 조회: 본문 노출
  await page.goto(`/wiki/${encodeURIComponent(title)}`, { waitUntil: 'networkidle' });
  await expect(page.getByText(body1)).toBeVisible();

  // 편집
  await page.goto(`/wiki/${encodeURIComponent(title)}/edit`, { waitUntil: 'networkidle' });
  // 기존 본문 비우고 새 본문 입력
  const ed = page.locator('#editor [contenteditable="true"]:visible').first();
  await ed.click();
  await page.keyboard.press('Control+A');
  await page.keyboard.press('Delete');
  await page.keyboard.type(body2);
  if (await page.locator('input[name="comment"]').count()) await page.fill('input[name="comment"]', '본문 수정');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#wiki-form button.btn-primary[type="submit"]').click(),
  ]);
  await page.goto(`/wiki/${encodeURIComponent(title)}`, { waitUntil: 'networkidle' });
  await expect(page.getByText(body2)).toBeVisible();

  // 히스토리: 리비전 2개 이상
  await page.goto(`/wiki/${encodeURIComponent(title)}/history`, { waitUntil: 'networkidle' });
  const revs = page.locator('a[href*="/rev/"]');
  expect(await revs.count(), '리비전이 2개 이상이어야 함').toBeGreaterThanOrEqual(2);
});
