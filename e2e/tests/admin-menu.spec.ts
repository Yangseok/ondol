import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('메뉴 생성 → 노출 → 삭제', async ({ page }) => {
  const title = `E2E메뉴 ${uniq()}`;
  await page.goto('/admin/menus', { waitUntil: 'networkidle' });

  // 새 메뉴 만들기
  await page.locator('form[action="/admin/menus"] input[name="title"]').fill(title);
  await page.locator('form[action="/admin/menus"] input[name="url"]').fill('/board/free');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/admin/menus"] button[type="submit"]').click(),
  ]);

  // 목록(편집 행)에 노출 — 해당 제목 input 존재
  await expect(page.locator(`input[name="title"][value="${title}"]`)).toHaveCount(1);

  // 삭제 (해당 행의 삭제 버튼)
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has(input[value="${title}"]) form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`input[name="title"][value="${title}"]`)).toHaveCount(0);
});
