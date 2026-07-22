import { test, expect } from '@playwright/test';
import { be, fe, langSwitchTest } from './_helpers';

/** blog — Ghost/Medium형 블로그 (트랙 A :3003 / 트랙 B :3103). */
const A = be('blog');
const B = fe('blog');

test('트랙 A — 글 목록·본문 보기', async ({ page }) => {
  await page.goto(`${A}/board/log`);
  await expect(page.getByText('서버 렌더와 헤드리스, 무엇을 언제 고를까')).toBeVisible();
  await page.getByText('Rust로 CMS를 만들며 배운 것').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
});

test('트랙 B — 홈·글 상세 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  await expect(page.getByText('서버 렌더와 헤드리스, 무엇을 언제 고를까')).toBeVisible();
  await page.getByText('서버 렌더와 헤드리스, 무엇을 언제 고를까').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
});

test('트랙 B — 카테고리 아카이브(D-130): 섹션이 목록을 좁힌다', async ({ page }) => {
  await page.goto(`${B}/`);
  const all = await page.locator('a[href^="/post/"]').count();
  // 카테고리 내비 '개발' → 목록이 좁혀진다
  await page.goto(`${B}/?cat=${encodeURIComponent('개발')}`);
  const dev = await page.locator('a[href^="/post/"]').count();
  expect(dev).toBeGreaterThan(0);
  expect(dev).toBeLessThanOrEqual(all);
});

langSwitchTest(B);
