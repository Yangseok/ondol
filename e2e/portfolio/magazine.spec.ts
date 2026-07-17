import { test, expect } from '@playwright/test';
import { be, fe, langSwitchTest } from './_helpers';

/** magazine — NYT/Verge형 편집 매거진 (트랙 A :3004 / 트랙 B :3104). */
const A = be('magazine');
const B = fe('magazine');

test('트랙 A — 피처 목록·기사 보기', async ({ page }) => {
  await page.goto(`${A}/board/feature`);
  await expect(page.getByText('러스트로 CMS를 짓는다는 것')).toBeVisible();
  await page.getByText('인터뷰: 뼈대를 만드는 사람들').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
});

test('트랙 B — 홈·기사 상세 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  await expect(page.getByText('러스트로 CMS를 짓는다는 것')).toBeVisible();
  await page.getByText('디자인 토큰, 조직의 언어가 되다').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
});

langSwitchTest(B);
