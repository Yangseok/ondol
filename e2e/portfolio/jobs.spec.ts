import { test, expect } from '@playwright/test';
import { be, fe, freshUserContext, langSwitchTest } from './_helpers';

/** jobs — 잡코리아/원티드형 구인구직 (트랙 A :3007 / 트랙 B :3107, D-114). */
const A = be('jobs');
const B = fe('jobs');

test('트랙 A — 공고 목록·직군 필터·상세', async ({ page }) => {
  await page.goto(`${A}/board/jobs`);
  const all = await page.locator('a[href^="/jobs/"]').count();
  expect(all).toBeGreaterThanOrEqual(6);
  // 직군 칩 필터 — 개발 직군만 남는다
  await page.goto(`${A}/board/jobs?cat=${encodeURIComponent('개발')}`);
  const filtered = await page.locator('a[href^="/jobs/"]').count();
  expect(filtered).toBeGreaterThan(0);
  expect(filtered).toBeLessThan(all);
  // 상세: 게스트에겐 로그인 유도가 보인다
  await page.locator('a[href^="/jobs/"]').first().click();
  await expect(page).toHaveURL(/\/jobs\/\d+/);
  await expect(page.getByText('로그인하고 지원하기')).toBeVisible();
});

test('트랙 A — 지원 플로우: 가입 → 지원 → 접수 확인 → 중복 차단', async ({ browser }) => {
  // 신규 회원으로 지원 — 스택을 띄워 둔 채 반복 실행해도 멱등하다
  const { page, close } = await freshUserContext(browser, A);
  try {
    await page.goto('/jobs/1');
    await page.fill('textarea[name="message"]', 'E2E 포트폴리오 링크: https://example.test');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.getByRole('button', { name: '이 공고에 지원하기' }).click(),
    ]);
    await expect(page.getByText('지원이 접수되었습니다')).toBeVisible();
    // 재방문 시 지원 완료(비활성) — 중복 지원 불가 (UNIQUE(post_id, user_id))
    await page.goto('/jobs/1');
    await expect(page.getByRole('button', { name: '지원 완료' })).toBeDisabled();
  } finally {
    await close();
  }
});

test('트랙 B — 공고 목록·상세 렌더 + 지원 핸드오프(D-121)', async ({ page }) => {
  await page.goto(`${B}/`);
  await page.locator('a[href^="/post/"]').first().click();
  await expect(page).toHaveURL(/\/post\/\d+/);
  // 지원(쓰기) 핸드오프(D-121) — 서버 flow /jobs/{id} 로 링크
  await expect(page.locator('a[href*="/jobs/"]').first()).toBeVisible();
});

langSwitchTest(B);
