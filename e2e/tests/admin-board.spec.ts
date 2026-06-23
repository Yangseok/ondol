import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('게시판 생성 → 공개 노출 → 수정 → 삭제', async ({ page }) => {
  const slug = 'e2e' + uniq().toLowerCase().replace(/[^a-z0-9]/g, '');
  const name = `E2E게시판 ${uniq()}`;

  // 생성
  await page.goto('/admin/boards/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="slug"]', slug);
  await page.fill('input[name="name"]', name);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);

  // 관리 목록에 노출
  await page.goto('/admin/boards', { waitUntil: 'networkidle' });
  await expect(page.getByText(slug, { exact: true })).toBeVisible();

  // 공개 게시판 접근 가능
  const pub = await page.goto(`/board/${slug}`, { waitUntil: 'domcontentloaded' });
  expect(pub!.status()).toBe(200);
  await expect(page.getByRole('heading', { name })).toBeVisible();

  // 수정 (이름 변경)
  await page.goto('/admin/boards', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${slug}") a[href$="/edit"]`).first().click(),
  ]);
  const name2 = name + ' (수정)';
  await page.fill('input[name="name"]', name2);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);
  await page.goto(`/board/${slug}`, { waitUntil: 'networkidle' });
  await expect(page.getByRole('heading', { name: name2 })).toBeVisible();

  // 삭제 (목록 행의 삭제 버튼)
  await page.goto('/admin/boards', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator(`tr:has-text("${slug}") form[action$="/delete"] button`).first().click(),
  ]);
  // 삭제 후 공개 접근 불가 → 홈으로 리다이렉트(D-060 친절 처리)
  await page.goto(`/board/${slug}`, { waitUntil: 'domcontentloaded' });
  expect(new URL(page.url()).pathname, '삭제된 게시판 접근은 홈으로 리다이렉트').toBe('/');
});
