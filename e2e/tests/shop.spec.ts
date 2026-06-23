import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('카테고리 생성 → 상품 등록 → 상점 노출 → 장바구니 담기/빼기 → 상품/카테고리 삭제', async ({ page }) => {
  const cat = `E2E분류 ${uniq()}`;
  const prod = `E2E상품 ${uniq()}`;

  // 1) 카테고리 생성 (상품 관리 페이지 인라인 폼)
  await page.goto('/admin/shop/products', { waitUntil: 'networkidle' });
  await page.locator('form[action="/admin/shop/categories"] input[name="name"]').fill(cat);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/admin/shop/categories"] button[type="submit"]').click(),
  ]);
  await expect(page.getByRole('cell', { name: cat })).toBeVisible();

  // 2) 상품 등록
  await page.goto('/admin/shop/products/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="name"]', prod);
  await page.fill('input[name="price"]', '12000');
  await page.fill('input[name="stock"]', '10');
  // 방금 만든 카테고리 선택(있으면)
  const catSel = page.locator('select[name="category_id"]');
  if (await catSel.count()) await catSel.selectOption({ label: cat }).catch(() => {});
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);

  // 3) 상점에 노출 + 상세 진입
  await page.goto('/shop', { waitUntil: 'networkidle' });
  await expect(page.getByText(prod)).toBeVisible();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.getByRole('link', { name: new RegExp(prod.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')) }).first().click(),
  ]);
  expect(page.url()).toMatch(/\/shop\/item\/\d+/);

  // 4) 장바구니 담기
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/shop/cart"] button[type="submit"]').click(),
  ]);
  await page.goto('/shop/cart', { waitUntil: 'networkidle' });
  await expect(page.getByText(prod)).toBeVisible();
  await expect(page.getByText('장바구니가 비어')).toHaveCount(0);

  // 5) 장바구니에서 제거
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/cart/"][action$="/delete"], form[action*="/cart/"][action$="/delete"] button[type="submit"]').first().click(),
  ]);
  await expect(page.getByText('장바구니가 비어')).toBeVisible();

  // 6) 상품 삭제 (관리 목록 행)
  await page.goto('/admin/shop/products', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${prod}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`tr:has-text("${prod}")`)).toHaveCount(0);

  // 7) 카테고리 삭제 (관리 목록 행)
  await page.goto('/admin/shop/products', { waitUntil: 'networkidle' });
  const catRow = page.locator(`tr:has-text("${cat}"), li:has-text("${cat}")`).first();
  if (await catRow.locator('form[action*="/categories/"][action$="/delete"] button').count()) {
    await Promise.all([
      page.waitForLoadState('networkidle'),
      catRow.locator('form[action*="/categories/"][action$="/delete"] button').first().click(),
    ]);
  }
});
