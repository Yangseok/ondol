import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 프로모션 팝업/배너 (D-023): 생성 → 관리 목록 노출 → 삭제.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('팝업 생성 → 목록 노출 → 삭제', async ({ page }) => {
  const title = `E2E팝업 ${uniq()}`;
  await page.goto('/admin/promo/popup/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="title"]', title);
  await page.fill('textarea[name="content"]', '<b>E2E 팝업 내용</b>');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);
  await page.goto('/admin/promo', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${title}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`tr:has-text("${title}")`)).toHaveCount(0);
});

test('배너 생성 → 목록 노출 → 삭제', async ({ page }) => {
  const title = `E2E배너 ${uniq()}`;
  await page.goto('/admin/promo/banner/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="title"]', title);
  await page.fill('input[name="image_url"]', '/uploads/e2e-banner.png');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);
  await page.goto('/admin/promo', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${title}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`tr:has-text("${title}")`)).toHaveCount(0);
});
