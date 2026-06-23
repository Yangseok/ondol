import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('RBAC 권한 그룹 생성 → 노출 → 삭제 (D-048)', async ({ page }) => {
  const name = `E2E역할 ${uniq()}`;
  await page.goto('/admin/roles', { waitUntil: 'networkidle' });

  // 새 그룹 생성 (이름 + capability 하나 체크)
  const createForm = page.locator('form[action="/admin/roles"]');
  await createForm.locator('input[name="name"]').fill(name);
  const cap = createForm.locator('input[name="caps"]').first();
  if (await cap.count()) await cap.check();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    createForm.locator('button[type="submit"]').click(),
  ]);

  // 생성된 그룹 카드(이름 input) 노출
  await expect(page.locator(`input[name="name"][value="${name}"]`)).toHaveCount(1);

  // 삭제 (해당 카드의 formaction=delete 버튼)
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`form.role-card:has(input[value="${name}"]) button[formaction$="/delete"]`).first().click(),
  ]);
  await expect(page.locator(`input[name="name"][value="${name}"]`)).toHaveCount(0);
});
