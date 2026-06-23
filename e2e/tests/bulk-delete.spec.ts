import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('게시판 일괄 삭제 — 여러 개 선택 후 한 번에 삭제', async ({ page }) => {
  const slugs = [0, 1, 2].map(() => 'e2ebulk' + uniq().toLowerCase().replace(/[^a-z0-9]/g, ''));
  // 3개 생성
  for (const slug of slugs) {
    await page.goto('/admin/boards/new', { waitUntil: 'networkidle' });
    await page.fill('input[name="slug"]', slug);
    await page.fill('input[name="name"]', `E2E일괄 ${slug}`);
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button.btn-primary[type="submit"]').click(),
    ]);
  }

  // 내가 만든 3개의 체크박스만 선택 (전체선택 금지 — 시드 게시판 보호)
  await page.goto('/admin/boards', { waitUntil: 'networkidle' });
  for (const slug of slugs) {
    await page.locator(`tr:has-text("${slug}") input[name="ids"]`).check();
  }
  // 일괄 삭제
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#board-bulk-del button[type="submit"]').click(),
  ]);

  // 3개 모두 사라지고 시드 게시판은 남음
  for (const slug of slugs) {
    await expect(page.locator(`tr:has-text("${slug}")`)).toHaveCount(0);
  }
  await expect(page.getByText('free', { exact: true })).toBeVisible();
});

test('FAQ 일괄 삭제', async ({ page }) => {
  const qs = [0, 1, 2].map((i) => `E2E일괄질문 ${uniq()}-${i}`);
  for (const q of qs) {
    await page.goto('/admin/faqs/new', { waitUntil: 'networkidle' });
    await page.fill('input[name="question"]', q);
    await page.fill('textarea[name="answer"]', '일괄 답변');
    await Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('button.btn-primary[type="submit"]').click(),
    ]);
  }
  await page.goto('/admin/faqs', { waitUntil: 'networkidle' });
  for (const q of qs) {
    await page.locator(`tr:has-text("${q}") input[name="ids"]`).check();
  }
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#faq-bulk-del button[type="submit"]').click(),
  ]);
  for (const q of qs) {
    await expect(page.locator(`tr:has-text("${q}")`)).toHaveCount(0);
  }
});
