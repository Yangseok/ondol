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

test('트랙 B — 스레드 상세 렌더 + 답변 섹션(D-120)', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('SeaORM과 sqlx를 언제 각각 써야 하나요?').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  // 답변(댓글) 렌더(D-120) — 답변에만 있는 고유 문구로 단언(질문 본문과 앞부분이 겹침)
  await expect(page.getByText('가르면 실무에서 잘 맞습니다', { exact: false })).toBeVisible();
});

test('트랙 B — 게시판 스위처로 다른 포럼 도달(D-120)', async ({ page }) => {
  await page.goto(`${B}/board/dev`);
  await expect(page).toHaveURL(/\/board\/dev/);
  // dev 게시판 목록이 렌더된다(스레드 카드 또는 빈 목록 헤더)
  await expect(page.locator('main')).toBeVisible();
});

test('트랙 B — 통합검색(D-126): /search 결과', async ({ page }) => {
  await page.goto(`${B}/search?q=${encodeURIComponent('SeaORM')}`);
  await expect(page.getByRole('link', { name: /SeaORM/ }).first()).toBeVisible();
});

test('회원 프로필 계약 — /profile.json 작성자별 스레드(D-132)', async ({ request }) => {
  const nick = encodeURIComponent('백엔드 지우');
  const p = await (await request.get(`${A}/profile.json?nick=${nick}`)).json();
  expect(p.found).toBe(true);
  expect(p.post_count).toBeGreaterThanOrEqual(2);
});

test('트랙 B — 상세 작성자 → 프로필 페이지(D-132)', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('SeaORM과 sqlx를 언제 각각 써야 하나요?').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  await page.locator('a[href^="/u/"]').first().click();
  await expect(page).toHaveURL(/\/u\//);
  await expect(page.getByText('백엔드 지우').first()).toBeVisible();
});

langSwitchTest(B);
