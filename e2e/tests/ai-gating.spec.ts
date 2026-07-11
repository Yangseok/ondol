import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { ensureAdminAssist, registerUser } from '../helpers';

// 관리자: AI 글쓰기 버튼 + 이동가능 모달 동작
test.describe('관리자 AI 글쓰기', () => {
  test.use({ storageState: ADMIN_STATE });

  test('글쓰기 폼에 AI 버튼 + 모달 열기/닫기', async ({ page }) => {
    // ✨ 버튼은 admin_assist 배정이 있어야 노출(D-071) — CI 신선 DB엔 없어 준비한다
    await ensureAdminAssist(page);
    await page.goto('/board/free/write', { waitUntil: 'networkidle' });
    const aiBtn = page.locator('.ai-open');
    await expect(aiBtn).toBeVisible();

    await aiBtn.click();
    const modal = page.locator('.ai-modal');
    await expect(modal).toBeVisible();
    // 핵심 요소: 프롬프트 입력 + 생성 버튼 + 닫기
    await expect(modal.locator('textarea').first()).toBeVisible();
    await expect(modal.getByText('생성')).toBeVisible();

    // 닫기(✕)
    await modal.locator('.ai-close, button:has-text("✕"), [aria-label="닫기"]').first().click();
    await expect(modal).toBeHidden();
  });
});

// 일반회원: AI 기능 접근 불가 (게이팅)
test.describe('일반회원 AI 게이팅', () => {
  test.use({ storageState: { cookies: [], origins: [] } });

  test('글쓰기 폼에 AI 버튼 없음 + /admin/compose 차단', async ({ page }) => {
    await registerUser(page);

    await page.goto('/board/free/write', { waitUntil: 'networkidle' });
    await expect(page.locator('.ai-open')).toHaveCount(0);

    // /admin/compose 직접 접근 → 관리자 아님 → 리다이렉트(홈/로그인), compose UI 미노출
    await page.goto('/admin/compose', { waitUntil: 'networkidle' });
    expect(page.url()).not.toContain('/admin/compose');
    await expect(page.getByRole('heading', { name: '묶음 작성기' })).toHaveCount(0);

    // ai 보조 API도 권한 차단(403 또는 리다이렉트)
    const res = await page.request.post('/ai/assist', { data: { task: 'prompt', instruction: 'x' }, failOnStatusCode: false });
    expect(res.status(), 'AI 보조 API는 일반회원 차단').toBeGreaterThanOrEqual(400);
  });
});
