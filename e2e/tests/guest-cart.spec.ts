import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { registerUser, login, logout, uniq } from '../helpers';

// 비회원 장바구니 병합 (D-032): 비로그인 담은 장바구니가 로그인 시 회원 것으로 병합된다.
test.use({ storageState: { cookies: [], origins: [] } });

test('비회원 장바구니 → 로그인 시 병합', async ({ page, browser, baseURL }) => {
  // 관리자로 상품 하나 준비
  const prod = `E2E게스트상품 ${uniq()}`;
  const adminCtx = await browser.newContext({ baseURL, storageState: ADMIN_STATE });
  const admin = await adminCtx.newPage();
  await admin.goto('/admin/shop/products/new', { waitUntil: 'networkidle' });
  await admin.fill('input[name="name"]', prod);
  await admin.fill('input[name="price"]', '3000');
  await admin.fill('input[name="stock"]', '10');
  await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('button.btn-primary[type="submit"]').click()]);

  try {
    // 회원 미리 가입(병합 대상) 후 로그아웃 → 비회원 상태
    const creds = await registerUser(page);
    await logout(page);

    // 비회원으로 상품 담기
    await page.goto('/shop', { waitUntil: 'networkidle' });
    await page.getByRole('link', { name: new RegExp(prod.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) }).first().click();
    await page.waitForLoadState('networkidle');
    await Promise.all([page.waitForLoadState('networkidle'), page.locator('form[action="/shop/cart"] button[type="submit"]').click()]);
    await page.goto('/shop/cart', { waitUntil: 'networkidle' });
    await expect(page.getByText(prod)).toBeVisible(); // 비회원 장바구니에 담김

    // 로그인 → 병합
    await login(page, creds.username, creds.password);
    await page.goto('/shop/cart', { waitUntil: 'networkidle' });
    await expect(page.getByText(prod)).toBeVisible(); // 로그인 후에도 유지(병합)
    await expect(page.getByText('장바구니가 비어')).toHaveCount(0);
  } finally {
    // 정리: 상품 삭제
    await admin.goto('/admin/shop/products', { waitUntil: 'networkidle' });
    admin.on('dialog', (d) => d.accept());
    await admin.locator(`tr:has-text("${prod}") form[action$="/delete"] button`).first().click().catch(() => {});
    await adminCtx.close();
  }
});
