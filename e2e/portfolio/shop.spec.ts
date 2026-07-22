import { test, expect } from '@playwright/test';
import { be, fe, langSwitchTest } from './_helpers';

/** shop — Shopify/Apple형 쇼핑몰 (트랙 A :3006 / 트랙 B :3106). */
const A = be('shop');
const B = fe('shop');

test('트랙 A — 상품 목록·상세·장바구니 담기', async ({ page }) => {
  await page.goto(`${A}/shop`);
  await expect(page.getByText('미니멀 데스크 램프')).toBeVisible();
  await page.getByText('미니멀 데스크 램프').first().click();
  await expect(page).toHaveURL(/\/shop\/item\/\d+/);
  // 게스트 장바구니(코어 기능) — 담기 후 카트에 상품명이 보인다
  const addBtn = page.locator('button[type="submit"]').filter({ hasText: /담기|장바구니/ }).first();
  await addBtn.click();
  await page.goto(`${A}/shop/cart`);
  await expect(page.getByText('미니멀 데스크 램프')).toBeVisible();
});

test('트랙 B — 상품 그리드·상세 렌더 + 후기·핸드오프(D-121)', async ({ page }) => {
  await page.goto(`${B}/`);
  await expect(page.getByText('미니멀 데스크 램프')).toBeVisible();
  await page.getByText('미니멀 데스크 램프').first().click();
  await expect(page).toHaveURL(/\/product\/\d+/);
  await expect(page.getByText('책상 위 어디든 어울리는', { exact: false })).toBeVisible();
  // 구매 후기 렌더(D-121) — 시드된 후기 내용 + 별점 요약
  await expect(page.getByText('밝기 조절이 은은하고', { exact: false })).toBeVisible();
  await expect(page.getByText(/★\s*\d/).first()).toBeVisible();
  // 장바구니(쓰기) 핸드오프(D-121) — 서버 flow /shop/item/{id} 로 링크
  await expect(page.locator('a[href*="/shop/item/"]').first()).toBeVisible();
});

langSwitchTest(B);
