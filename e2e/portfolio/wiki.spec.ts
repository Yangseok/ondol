import { test, expect } from '@playwright/test';
import { be, fe, langSwitchTest } from './_helpers';

/** wiki — Notion/Nextra형 문서 위키 (트랙 A :3005 / 트랙 B :3105). */
const A = be('wiki');
const B = fe('wiki');

test('트랙 A — 위키 인덱스·문서 보기', async ({ page }) => {
  await page.goto(`${A}/wiki`);
  await page.locator('a[href="/wiki/아키텍처"], a[href*="%EC%95%84%ED%82%A4%ED%85%8D%EC%B2%98"]').first().click();
  await expect(page.getByRole('heading', { name: /아키텍처/ }).first()).toBeVisible();
});

test('트랙 B — 홈·문서 상세 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  await expect(page.getByText('아키텍처').first()).toBeVisible();
  await page.getByText('아키텍처').first().click();
  await expect(page).toHaveURL(/\/doc\//);
});

test('트랙 B — 통합검색(D-126): 위키 문서 검색', async ({ page }) => {
  await page.goto(`${B}/search?q=${encodeURIComponent('아키텍처')}`);
  // 위키 섹션에 문서 링크(/doc/) 노출
  await expect(page.locator('a[href*="/doc/"]').first()).toBeVisible();
});

test('트랙 B — 최근 변경(D-130): 문서 목록 + 수정일', async ({ page }) => {
  await page.goto(`${B}/recent`);
  // 문서 링크(/doc/)와 날짜(time)가 렌더된다
  await expect(page.locator('a[href*="/doc/"]').first()).toBeVisible();
  await expect(page.locator('time').first()).toBeVisible();
});

langSwitchTest(B);
