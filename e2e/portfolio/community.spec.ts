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

test('트랙 B — 글 상세 렌더 + 댓글 섹션(D-120)', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('오늘 작업물 투척한다').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  await expect(page.getByText('이번에 만든 랜딩 페이지 시안입니다', { exact: false })).toBeVisible();
  // 댓글 렌더(D-120) — 시드된 데모 댓글이 상세에 붙는다
  await expect(page.getByText('시안 깔끔하네요', { exact: false })).toBeVisible();
});

test('트랙 B — 게시판 스위처로 다른 갤러리 도달(D-120)', async ({ page }) => {
  await page.goto(`${B}/board/talk`);
  // 자유 갤러리(talk)로 이동 — 스위처 탭이 활성 게시판을 노출
  await expect(page.getByText('자유 갤러리').first()).toBeVisible();
});

test('트랙 B — 통합검색(D-126): 헤더 폼 → /search 결과', async ({ page }) => {
  await page.goto(`${B}/search?q=${encodeURIComponent('작업')}`);
  // 검색 결과에 히트한 글 제목이 링크로 노출
  await expect(page.getByRole('link', { name: /작업물/ }).first()).toBeVisible();
});

test('트랙 B — 동적 SEO 메타(D-125): 상세 title이 글 제목', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('오늘 작업물 투척한다').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  // generateMetadata 로 상세 title = "글제목 · Community"
  await expect(page).toHaveTitle(/오늘 작업물 투척한다/);
});

test('회원 프로필 계약 — /profile.json 작성자별 글(D-132)', async ({ request }) => {
  const nick = encodeURIComponent('디자이너 소연');
  const p = await (await request.get(`${A}/profile.json?nick=${nick}`)).json();
  expect(p.found).toBe(true);
  expect(p.post_count).toBeGreaterThanOrEqual(2);
  expect(p.posts.length).toBe(p.post_count);
  // 없는 회원
  const none = await (await request.get(`${A}/profile.json?nick=nobody_xyz`)).json();
  expect(none.found).toBe(false);
});

test('트랙 B — 상세 작성자 → 프로필 페이지(D-132)', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.getByText('오늘 작업물 투척한다').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  // 작성자 링크 클릭 → 프로필로 이동, 그 회원의 글 목록이 보인다
  await page.locator('a[href^="/u/"]').first().click();
  await expect(page).toHaveURL(/\/u\//);
  await expect(page.getByText('디자이너 소연').first()).toBeVisible();
});

langSwitchTest(B);
