import { test, expect } from '@playwright/test';
import { adminContext, registerUser, uniq } from '../helpers';

// 상점 운영화 (D-033): 상품 옵션 → 옵션 선택 주문 → 운송장 등록 → 구매 후기.
test.use({ storageState: { cookies: [], origins: [] } });

test('상품 옵션 → 옵션 주문 → 운송장 등록 → 구매 후기', async ({ browser, baseURL }) => {
  const prod = `E2E옵션상품 ${uniq()}`;
  const optName = '빨강/L';
  const orderer = `E2E구매자${uniq()}`;
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctxU = await browser.newContext({ baseURL });
  const user = await ctxU.newPage();
  user.on('dialog', (d) => d.accept());

  try {
    // 1) 상품 등록
    await admin.goto('/admin/shop/products/new', { waitUntil: 'networkidle' });
    await admin.fill('input[name="name"]', prod);
    await admin.fill('input[name="price"]', '10000');
    await admin.fill('input[name="stock"]', '0'); // 옵션 재고로 관리
    await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('button.btn-primary[type="submit"]').click()]);

    // 상품 id 확보 (상점에서 상세 링크)
    await admin.goto('/shop', { waitUntil: 'networkidle' });
    await admin.getByRole('link', { name: new RegExp(prod.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) }).first().click();
    await admin.waitForLoadState('networkidle');
    const pid = admin.url().match(/\/shop\/item\/(\d+)/)![1];

    // 2) 옵션 추가
    await admin.goto(`/admin/shop/products/${pid}/edit`, { waitUntil: 'networkidle' });
    const optForm = admin.locator(`form[action="/admin/shop/products/${pid}/options"]`);
    await optForm.locator('input[name="name"]').fill(optName);
    await optForm.locator('input[name="stock"]').fill('5');
    await Promise.all([admin.waitForLoadState('networkidle'), optForm.locator('button[type="submit"]').click()]);

    // 3) 회원 주문: 상세에서 옵션 선택 → 장바구니 → 체크아웃
    await registerUser(user);
    await user.goto(`/shop/item/${pid}`, { waitUntil: 'networkidle' });
    await expect(user.locator('select[name="option_id"]')).toBeVisible(); // 옵션 노출 확인
    const optVal = await user.locator(`select[name="option_id"] option`, { hasText: optName }).first().getAttribute('value');
    await user.locator('select[name="option_id"]').selectOption(optVal!);
    await Promise.all([user.waitForLoadState('networkidle'), user.locator('form[action="/shop/cart"] button[type="submit"]').click()]);
    await user.goto('/shop/cart', { waitUntil: 'networkidle' });
    await Promise.all([user.waitForLoadState('networkidle'), user.locator('a[href="/shop/checkout"]').first().click()]);
    await user.fill('input[name="orderer_name"]', orderer);
    await user.fill('input[name="phone"]', '010-2222-3333');
    await user.fill('input[name="address"]', '서울시 옵션구 E2E로 9');
    await Promise.all([user.waitForLoadState('networkidle'), user.locator('form[action="/shop/checkout"] button[type="submit"]').click()]);

    // 주문 id 확보
    await user.goto('/shop/orders', { waitUntil: 'networkidle' });
    await user.getByRole('link', { name: /주문|상세|보기/ }).first().click().catch(async () => {
      await user.locator('a[href^="/shop/order/"]').first().click();
    });
    await user.waitForLoadState('networkidle');
    const oid = user.url().match(/\/shop\/order\/(\d+)/)?.[1];

    // 4) 관리자: 주문 상태 paid + 운송장 등록
    await admin.goto('/admin/shop/orders', { waitUntil: 'networkidle' });
    const row = admin.locator(`tr:has-text("${orderer}")`).first();
    await row.locator('select[name="status"]').selectOption('paid').catch(() => {});
    await row.locator('input[name="courier"]').fill('CJ대한통운');
    await row.locator('input[name="tracking_no"]').fill('1234567890');
    await Promise.all([admin.waitForLoadState('networkidle'), row.locator('form[action$="/status"] button[type="submit"]').click()]);

    // 5) 회원: 주문 상세에서 운송장 확인
    if (oid) {
      await user.goto(`/shop/order/${oid}`, { waitUntil: 'networkidle' });
      await expect(user.getByText('1234567890')).toBeVisible();
    }

    // 6) 회원: 구매 후기 작성 (paid 상태라 가능)
    const review = `E2E후기 ${uniq()}`;
    await user.goto(`/shop/item/${pid}`, { waitUntil: 'networkidle' });
    await user.locator('form[action$="/review"] textarea[name="content"]').fill(review);
    await Promise.all([user.waitForLoadState('networkidle'), user.locator('form[action$="/review"] button[type="submit"]').click()]);
    await user.goto(`/shop/item/${pid}`, { waitUntil: 'networkidle' });
    await expect(user.getByText(review)).toBeVisible();

    // 정리: 상품 삭제
    await admin.goto('/admin/shop/products', { waitUntil: 'networkidle' });
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator(`tr:has-text("${prod}") form[action$="/delete"] button`).first().click(),
    ]);
  } finally {
    await ctxU.close();
    await closeAdmin();
  }
});
