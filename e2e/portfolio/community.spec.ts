import { test, expect } from '@playwright/test';
import { be, fe, apiToken, langSwitchTest } from './_helpers';

/** community — 디시인사이드형 갤러리 (트랙 A :3001 / 트랙 B :3101). */
const A = be('community');
const B = fe('community');

test('트랙 A — 갤러리 목록·글 보기', async ({ page }) => {
  await page.goto(`${A}/board/gd`);
  await expect(page.getByText('디자인 갤러리').first()).toBeVisible();
  await expect(page.getByText('오늘 작업물 투척한다')).toBeVisible();
  // 글 보기로 진입
  await page.getByText('오늘 작업물 투척한다').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  await expect(page.getByText('이번에 만든 랜딩 페이지 시안입니다', { exact: false })).toBeVisible();
});

test('트랙 A — 카테고리 칩 필터(?cat=)', async ({ page }) => {
  await page.goto(`${A}/board/gd?cat=${encodeURIComponent('질문')}`);
  await expect(page.getByText('이 폰트 조합 어떰..?')).toBeVisible();
  await expect(page.getByText('오늘 작업물 투척한다')).toHaveCount(0);
});

test('API 계약 — 데모 클라이언트로 게시글 읽기(board:read)', async ({ request }) => {
  const token = await apiToken(request, A, 'community', 'board:read');
  const res = await request.get(`${A}/api/v1/boards/gd/posts`, {
    headers: { authorization: `Bearer ${token}` },
  });
  expect(res.ok()).toBeTruthy();
  const body = await res.json();
  expect(body.data.length).toBeGreaterThan(0);
  expect(body.data[0]).toHaveProperty('category');
});

test('트랙 B — 홈이 API 데이터를 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  // 목록 테이블 + 실시간 인기(트렌딩) 사이드바 양쪽에 노출될 수 있어 first 로 좁힌다
  await expect(page.getByText('오늘 작업물 투척한다').first()).toBeVisible();
});

test('트랙 B — 글 상세 렌더', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('오늘 작업물 투척한다').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  await expect(page.getByText('이번에 만든 랜딩 페이지 시안입니다', { exact: false })).toBeVisible();
});

langSwitchTest(B);
