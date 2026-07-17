import { test, expect } from '@playwright/test';
import { be, fe, apiToken, langSwitchTest } from './_helpers';

/** studio — Substack/리디형 집필·출판 리더 (트랙 A :3010 / 트랙 B :3111, D-108 2단계). */
const A = be('studio');
const B = fe('studio');

test('트랙 A — 공개 서재: 게스트가 출간작 표지·본문을 읽는다', async ({ page }) => {
  await page.goto(`${A}/books`);
  await page.getByText('여름의 문장들').first().click();
  await expect(page).toHaveURL(/\/books\/\d+/);
  await expect(page.getByText('1장 — 유월')).toBeVisible();
  // 절 목록은 접힌 <details> 안에 있다 — 장을 펼친 뒤 절 본문으로
  await page.locator('details.bk-ch summary', { hasText: '1장 — 유월' }).click();
  await page.getByText('비가 그친 뒤의 도시').first().click();
  await expect(page).toHaveURL(/\/books\/\d+\/\d+/);
});

test('API 계약 — book:read 로 출간작만 노출(D-112)', async ({ request }) => {
  const token = await apiToken(request, A, 'studio', 'book:read');
  const res = await request.get(`${A}/api/v1/books`, {
    headers: { authorization: `Bearer ${token}` },
  });
  expect(res.ok()).toBeTruthy();
  const body = await res.json();
  expect(body.data.some((b: { title: string }) => b.title === '여름의 문장들')).toBeTruthy();
});

test('트랙 B — 서재·리더 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('여름의 문장들').first().click();
  await expect(page).toHaveURL(/\/book\/\d+/);
  await expect(page.getByText('1장 — 유월')).toBeVisible();
  await page.getByText('비가 그친 뒤의 도시').first().click();
  await expect(page).toHaveURL(/\/book\/\d+\/\d+/);
});

langSwitchTest(B);
