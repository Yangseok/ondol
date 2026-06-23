import { test, expect } from '@playwright/test';
import { adminContext, registerUser, uniq } from '../helpers';

// 주문 라이프사이클 (D-033): 주문 시 재고 차감 + 상태 전이(결제완료→배송중→배송완료).
test.use({ storageState: { cookies: [], origins: [] } });

test('주문 시 재고 차감 + 상태 전이(결제완료→배송중→배송완료)', async ({ browser, baseURL }) => {
  const prod = `E2E라이프상품 ${uniq()}`;
  const orderer = `E2E라이프구매자${uniq()}`;
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxU = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const user = await ctxU.newPage();
  user.on('dialog', (d) => d.accept());

  try {
    // 상품(재고 10)
    await admin.goto('/admin/shop/products/new', { waitUntil: 'networkidle' });
    await admin.fill('input[name="name"]', prod);
    await admin.fill('input[name="price"]', '5000');
    await admin.fill('input[name="stock"]', '10');
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('button.btn-primary[type="submit"]').click()]);

    // 상품 id
    await admin.goto('/shop', { waitUntil: 'networkidle' });
    await admin.getByRole('link', { name: new RegExp(prod.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) }).first().click();
    await admin.waitForLoadState('networkidle');
    const pid = admin.url().match(/\/shop\/item\/(\d+)/)![1];

    // 회원이 2개 주문
    await registerUser(user);
    await user.goto(`/shop/item/${pid}`, { waitUntil: 'networkidle' });
    await user.fill('input[name="qty"]', '2');
    await Promise.all([user.waitForLoadState('networkidle'), user.locator('form[action="/shop/cart"] button[type="submit"]').click()]);
    await user.goto('/shop/cart', { waitUntil: 'networkidle' });
    await Promise.all([user.waitForLoadState('networkidle'), user.locator('a[href="/shop/checkout"]').first().click()]);
    await user.fill('input[name="orderer_name"]', orderer);
    await user.fill('input[name="phone"]', '010-7777-8888');
    await user.fill('input[name="address"]', '서울시 라이프구 1');
    await Promise.all([user.waitForLoadState('networkidle'), user.locator('form[action="/shop/checkout"] button[type="submit"]').click()]);

    // 재고 차감 확인: 10 - 2 = 8
    await admin.goto(`/admin/shop/products/${pid}/edit`, { waitUntil: 'networkidle' });
    // 상품 폼의 재고(옵션추가 폼에도 stock이 있는데 그쪽은 required 아님 → required로 한정)
    await expect(admin.locator('input[name="stock"][required]')).toHaveValue('8');

    // 상태 전이: 결제완료 → 배송중 → 배송완료
    const order = admin.locator(`tr:has-text("${orderer}")`).first();
    for (const st of ['paid', 'shipping', 'done']) {
      await admin.goto('/admin/shop/orders', { waitUntil: 'networkidle' });
      const row = admin.locator(`tr:has-text("${orderer}")`).first();
      await row.locator('select[name="status"]').selectOption(st);
      await Promise.all([admin.waitForLoadState('networkidle'), row.locator('form[action$="/status"] button[type="submit"]').click()]);
    }

    // 회원 주문 상세 → 배송완료
    await user.goto('/shop/orders', { waitUntil: 'networkidle' });
    await user.locator('a[href^="/shop/order/"]').first().click();
    await user.waitForLoadState('networkidle');
    await expect(user.getByText('배송완료')).toBeVisible();

    // 정리
    await admin.goto('/admin/shop/products', { waitUntil: 'networkidle' });
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator(`tr:has-text("${prod}") form[action$="/delete"] button`).first().click()]);
  } finally {
    await ctxU.close();
    await closeAdmin();
  }
});
