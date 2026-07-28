import { test, expect, Page } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 프로모션 팝업/배너 (D-023): 생성 → 관리 목록 노출 → 삭제.
test.use({ storageState: ADMIN_STATE });

/** 목록에서 제목이 title 인 행. 제목 칸은 인라인 수정 input 이라 value 로 찾는다 (D-165). */
const promoRow = (page: Page, title: string) => page.locator(`tr:has(input[value="${title}"])`);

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
  // 제목은 인라인 수정 폼의 input 값이다(D-165) — 텍스트가 아니라 value 로 행을 찾는다.
  const row = promoRow(page, title);
  await expect(row).toHaveCount(1);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    row.locator('form[action$="/delete"] button').first().click(),
  ]);
  await expect(promoRow(page, title)).toHaveCount(0);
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
  const row = promoRow(page, title);
  await expect(row).toHaveCount(1);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    row.locator('form[action$="/delete"] button').first().click(),
  ]);
  await expect(promoRow(page, title)).toHaveCount(0);
});
