import { test, expect } from '@playwright/test';
import { be, fe, langSwitchTest } from './_helpers';

/** realestate — 직방/다방형 부동산 (트랙 A :3008 / 트랙 B :3108, D-114). */
const A = be('realestate');
const B = fe('realestate');

test('트랙 A — 매물 목록·거래유형 필터', async ({ page }) => {
  await page.goto(`${A}/board/listings`);
  await expect(page.getByText('한강뷰 아파트')).toBeVisible();
  // 전세 칩 필터 — 월세/매매 매물이 사라진다
  await page.goto(`${A}/board/listings?cat=${encodeURIComponent('전세')}`);
  await expect(page.getByText('조용한 주택가 전세')).toBeVisible();
  await expect(page.getByText('신혼 아파트 매매')).toHaveCount(0);
});

test('지도 데이터 계약 — /re/geo.json 좌표 6건', async ({ request }) => {
  const res = await request.get(`${A}/re/geo.json`);
  expect(res.ok()).toBeTruthy();
  const pins = await res.json();
  expect(pins.length).toBe(6);
  for (const p of pins) {
    expect(typeof p.lat).toBe('number');
    expect(typeof p.lng).toBe('number');
    expect(p.title).toBeTruthy();
    expect(p.price).toBeTruthy();
  }
});

test('트랙 B — 목록·Leaflet 지도 가격핀·상세', async ({ page }) => {
  await page.goto(`${B}/`);
  await expect(page.getByText('한강뷰 아파트').first()).toBeVisible();
  // 클라이언트 Leaflet 지도가 뜨고 가격 핀이 렌더된다
  await expect(page.locator('.leaflet-container')).toBeVisible();
  await expect(page.locator('.leaflet-container').getByText('6억 2,000')).toBeVisible();
  // 상세
  await page.locator('a[href^="/listing/"]').first().click();
  await expect(page).toHaveURL(/\/listing\/\d+/);
});

langSwitchTest(B);
