import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('상품 등록 → 장바구니 → 주문(체크아웃) → 내 주문 → 주문 취소 → 상품 삭제', async ({ page }) => {
  const prod = `E2E주문상품 ${uniq()}`;

  // 상품 등록 (재고 충분)
  await page.goto('/admin/shop/products/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="name"]', prod);
  await page.fill('input[name="price"]', '5000');
  await page.fill('input[name="stock"]', '20');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);

  // 상점 → 상세 → 장바구니 담기
  await page.goto('/shop', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.getByRole('link', { name: new RegExp(prod.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) }).first().click(),
  ]);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/shop/cart"] button[type="submit"]').click(),
  ]);

  // 장바구니 → 주문하기 → 체크아웃 폼
  await page.goto('/shop/cart', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('a[href="/shop/checkout"]').first().click(),
  ]);
  await page.fill('input[name="orderer_name"]', '홍길동');
  await page.fill('input[name="phone"]', '010-1234-5678');
  await page.fill('input[name="address"]', '서울시 테스트구 E2E로 1');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/shop/checkout"] button[type="submit"]').click(),
  ]);
  // 주문 생성 → 주문 상세 또는 내 주문 목록
  await page.goto('/shop/orders', { waitUntil: 'networkidle' });
  await expect(page.getByText(prod)).toBeVisible();

  // 주문 상세 진입 → 취소
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('a[href^="/shop/order/"]').first().click(),
  ]);
  const cancel = page.locator('form[action$="/cancel"] button[type="submit"]').first();
  if (await cancel.count()) {
    await Promise.all([page.waitForLoadState('networkidle'), cancel.click()]);
  }

  // 정리: 상품 삭제
  await page.goto('/admin/shop/products', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${prod}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`tr:has-text("${prod}")`)).toHaveCount(0);
});
