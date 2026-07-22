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
  // 상세 + 미니맵(D-129) — 단일 매물 위치 지도
  await page.locator('a[href^="/listing/"]').first().click();
  await expect(page).toHaveURL(/\/listing\/\d+/);
  await expect(page.locator('.leaflet-container')).toBeVisible();
});

test('구조화 검색 계약 — /re/search.json 거래유형·면적 밴드 필터(D-128)', async ({ request }) => {
  // 전체 6건 + 구조화 컬럼(area_m2/district) 노출
  const all = await (await request.get(`${A}/re/search.json`)).json();
  expect(all.length).toBe(6);
  expect(typeof all[0].area_m2).toBe('number');
  expect(all[0]).toHaveProperty('district');
  // 면적 밴드: 소형(≤40㎡) 2건(23·33㎡)
  const small = await (await request.get(`${A}/re/search.json?area=small`)).json();
  expect(small.length).toBe(2);
  for (const l of small) expect(l.area_m2).toBeLessThan(40);
  // 대형(>70㎡) 2건 + 매매 조합
  const bigSale = await (await request.get(`${A}/re/search.json?area=large&deal=${encodeURIComponent('매매')}`)).json();
  expect(bigSale.length).toBe(2);
  for (const l of bigSale) {
    expect(l.area_m2).toBeGreaterThanOrEqual(70);
    expect(l.deal).toBe('매매');
  }
});

test('트랙 B — 면적 필터 UI가 목록을 좁힌다(D-128)', async ({ page }) => {
  await page.goto(`${B}/`);
  const all = await page.locator('a[href^="/listing/"]').count();
  // 소형 면적 필터 → 목록 카드가 좁혀진다(지도 핀은 전체 유지)
  await page.goto(`${B}/?area=small`);
  const small = await page.locator('a[href^="/listing/"]').count();
  expect(small).toBeGreaterThan(0);
  expect(small).toBeLessThan(all);
});

langSwitchTest(B);
