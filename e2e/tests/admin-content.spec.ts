import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('게시판 그룹 생성 → 삭제', async ({ page }) => {
  const name = `E2E그룹 ${uniq()}`;
  await page.goto('/admin/groups', { waitUntil: 'networkidle' });
  await page.locator('form[action="/admin/groups"] input[name="name"]').fill(name);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/admin/groups"] button[type="submit"]').click(),
  ]);
  await expect(page.locator(`input[name="name"][value="${name}"]`)).toHaveCount(1);
  // 삭제
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has(input[value="${name}"]) form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`input[name="name"][value="${name}"]`)).toHaveCount(0);
});

test('FAQ 생성 → 노출 → 삭제', async ({ page }) => {
  const q = `E2E질문 ${uniq()}`;
  await page.goto('/admin/faqs/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="question"]', q);
  await page.fill('textarea[name="answer"]', 'E2E 답변');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);
  await expect(page.getByText(q)).toBeVisible();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${q}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`tr:has-text("${q}")`)).toHaveCount(0);
});

test('CMS 페이지 생성 → 목록 노출 → 삭제', async ({ page }) => {
  const slug = 'e2epg' + uniq().toLowerCase().replace(/[^a-z0-9]/g, '');
  const title = `E2E페이지 ${uniq()}`;
  await page.goto('/admin/pages/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="slug"]', slug);
  await page.fill('input[name="title"]', title);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);
  // 목록에 노출 (slug는 /page/<slug> 링크로, 제목은 셀 텍스트로 렌더)
  await page.goto('/admin/pages', { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  // 삭제
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${title}") form[action$="/delete"] button`).first().click(),
  ]);
  await expect(page.locator(`tr:has-text("${title}")`)).toHaveCount(0);
});

test('회원 포인트 지급 → 내역 반영 (지급/회수로 잔액 복원)', async ({ page }) => {
  // admin 상세로 진입
  await page.goto('/admin/members', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('tr:has-text("admin") a[href*="/admin/members/"]').first().click(),
  ]);
  expect(page.url()).toMatch(/\/admin\/members\/\d+/);

  const reason = `E2E적립 ${uniq()}`;
  await page.fill('form[action$="/point"] input[name="amount"]', '777');
  await page.fill('form[action$="/point"] input[name="reason"]', reason);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/point"] button[type="submit"]').click(),
  ]);
  // 포인트 내역에 사유 반영
  await expect(page.getByText(reason)).toBeVisible();

  // 잔액 복원: -777 회수
  await page.fill('form[action$="/point"] input[name="amount"]', '-777');
  await page.fill('form[action$="/point"] input[name="reason"]', reason + ' 회수');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action$="/point"] button[type="submit"]').click(),
  ]);
});
