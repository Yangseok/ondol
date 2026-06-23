import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { fillEditor, uniq } from '../helpers';

// 단일 컨텍스트(관리자). 멀티 컨텍스트 동시 로그인은 Playwright 컨텍스트 간 세션 간섭이 있어 단일 액터로 검증.
// (서로 다른 사용자 간 흐름은 cargo 통합 테스트가 별도 커버)
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('1:1 문의 접수 → 관리자 목록 노출 → 단일 삭제', async ({ page }) => {
  const title = `E2E문의 ${uniq()}`;
  await page.goto('/inquiry', { waitUntil: 'networkidle' });
  await page.fill('input[name="title"]', title);
  await page.fill('textarea[name="content"]', '문의 내용 E2E 검증입니다.');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/inquiry"] button[type="submit"]').first().click(),
  ]);

  // 관리자: 목록 노출 → 단일 삭제
  await page.goto('/admin/inquiries', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  // 문의는 <details> 항목으로 렌더됨 — 해당 항목의 삭제 폼 클릭
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`details:has-text("${title}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.getByText(title)).toHaveCount(0);
});

test('게시글 신고 → 관리자 신고목록 노출 → 단일 삭제', async ({ page }) => {
  // 신고 대상 글 작성
  await page.goto('/board/free/write', { waitUntil: 'networkidle' });
  const ptitle = `E2E신고대상 ${uniq()}`;
  await page.fill('input[name="title"]', ptitle);
  await fillEditor(page, '신고 대상 본문');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button.btn-primary[type="submit"]').click(),
  ]);
  const postUrl = page.url();
  expect(postUrl).toMatch(/\/post\/\d+/);

  // 신고 (신고 폼은 <details> 안 — 펼치기)
  const reason = `E2E신고사유 ${uniq()}`;
  const summary = page.locator('summary:has-text("신고")').first();
  if (await summary.count()) await summary.click();
  await page.locator('form[action$="/report"] input[name="reason"]').first().fill(reason);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/report"] button[type="submit"]').first().click(),
  ]);

  // 관리자: 신고 목록에 사유 노출 → 단일 삭제
  await page.goto('/admin/reports', { waitUntil: 'networkidle' });
  await expect(page.getByText(reason)).toBeVisible();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${reason}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`tr:has-text("${reason}")`)).toHaveCount(0);

  // 정리: 신고 대상 글 삭제
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  await page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first().click();
});
