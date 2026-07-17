import { test, expect } from '@playwright/test';
import { be, fe, langSwitchTest } from './_helpers';

/** forum — Discourse형 토론 포럼 (트랙 A :3002 / 트랙 B :3102). */
const A = be('forum');
const B = fe('forum');

test('트랙 A — 질문 게시판 목록·스레드 보기', async ({ page }) => {
  await page.goto(`${A}/board/ask`);
  await expect(page.getByText('SeaORM과 sqlx를 언제 각각 써야 하나요?')).toBeVisible();
  await page.getByText('SeaORM과 sqlx를 언제 각각 써야 하나요?').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
});

test('트랙 A — 상태 칩 필터(해결됨)', async ({ page }) => {
  await page.goto(`${A}/board/ask?cat=${encodeURIComponent('해결됨')}`);
  // 필터 결과가 전체 목록보다 좁혀졌는지: 미해결 질문이 사라진다
  await expect(page.getByText('Axum에서 미들웨어 순서 때문에 세션이 안 잡힙니다')).toHaveCount(0);
});

test('트랙 B — 홈이 스레드 목록을 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  await expect(page.getByText('SeaORM과 sqlx를 언제 각각 써야 하나요?')).toBeVisible();
});

test('트랙 B — 스레드 상세 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('SeaORM과 sqlx를 언제 각각 써야 하나요?').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
});

langSwitchTest(B);
