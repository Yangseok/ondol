import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq, registerUser } from '../helpers';

// AI 저작 스튜디오 (D-070). AI 목차 생성·집필은 LLM 의존(비결정적·느림)이라
// cargo 통합테스트가 검증하고, e2e는 권한·CRUD·기획·화면·마크다운 다운로드 등
// 결정적 흐름을 본다.

test.describe('AI 저작 스튜디오', () => {
  test.use({ storageState: ADMIN_STATE });

  test('프로젝트 생성 → 기획 저장 → 목차·발행 화면 + 마크다운 다운로드', async ({ page, request }) => {
    const title = `E2E책 ${uniq()}`;

    // 목록 화면
    await page.goto('/studio', { waitUntil: 'networkidle' });
    await expect(page.getByRole('heading', { name: '내 책' })).toBeVisible();

    // 새 책 만들기
    await page.goto('/studio/new', { waitUntil: 'networkidle' });
    await page.fill('input[name="title"]', title);
    await page.selectOption('select[name="kind"]', 'fiction');
    await page.fill('textarea[name="topic"]', '기억을 잃은 등대지기 이야기');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button:has-text("만들고 기획 시작")').click(),
    ]);
    await expect(page).toHaveURL(/\/studio\/\d+\/plan/);
    const pid = page.url().match(/\/studio\/(\d+)\/plan/)![1];

    // 기획 저장 → 값 유지
    await page.fill('input[name="logline"]', '한 줄 로그라인');
    await page.fill('textarea[name="synopsis"]', '짧은 시놉시스입니다.');
    await page.fill('input[name="target_chars"]', '8000');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button:has-text("기획 저장")').click(),
    ]);
    await expect(page.locator('input[name="logline"]')).toHaveValue('한 줄 로그라인');
    await expect(page.locator('textarea[name="synopsis"]')).toHaveValue('짧은 시놉시스입니다.');

    // 목차 화면 — AI 생성 버튼 노출(클릭은 LLM 의존이라 생략)
    await page.goto(`/studio/${pid}/outline`, { waitUntil: 'networkidle' });
    await expect(page.getByRole('button', { name: /목차 생성/ })).toBeVisible();

    // 발행 화면 + 마크다운 export(빈 책이라도 제목 헤더가 들어간 .md)
    await page.goto(`/studio/${pid}/publish`, { waitUntil: 'networkidle' });
    await expect(page.getByRole('heading', { name: '발행', exact: true })).toBeVisible();
    await expect(page.locator('a:has-text("내려받기")')).toBeVisible();
    const md = await request.get(`/studio/${pid}/export/markdown`);
    expect(md.status()).toBe(200);
    expect(md.headers()['content-type']).toContain('markdown');
    expect(await md.text()).toContain(`# ${title}`);
  });

  test('인쇄용 발행 페이지(PDF용 HTML) 렌더', async ({ page, request }) => {
    // 프로젝트 하나 만들고 인쇄 페이지 200 + 제목 포함
    await page.goto('/studio/new', { waitUntil: 'networkidle' });
    const title = `E2E인쇄 ${uniq()}`;
    await page.fill('input[name="title"]', title);
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button:has-text("만들고 기획 시작")').click(),
    ]);
    const pid = page.url().match(/\/studio\/(\d+)\/plan/)![1];
    const res = await request.get(`/studio/${pid}/export/print`);
    expect(res.status()).toBe(200);
    expect(await res.text()).toContain(title);
  });
});

test('권한 — Studio 권한 없는 일반 회원은 진입 불가', async ({ browser, baseURL }) => {
  const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const page = await ctx.newPage();
  try {
    await registerUser(page); // 일반 회원(studio 권한 없음)
    await page.goto('/studio', { waitUntil: 'networkidle' });
    // 핸들러가 홈으로 리다이렉트 → 스튜디오 화면이 아님
    expect(page.url()).not.toMatch(/\/studio/);
    await expect(page.getByRole('heading', { name: '내 책' })).toHaveCount(0);
  } finally {
    await ctx.close();
  }
});
