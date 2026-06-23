import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SKIN_ZIP = path.join(__dirname, '..', 'fixtures', 'test-skin.zip');

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('스킨 zip 설치(핫스왑) → 게시판 적용 → 삭제(폴백)', async ({ page }) => {
  // 적용 대상 임시 게시판 생성
  const slug = 'e2eskn' + uniq().toLowerCase().replace(/[^a-z0-9]/g, '');
  await page.goto('/admin/boards/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="slug"]', slug);
  await page.fill('input[name="name"]', 'E2E스킨게시판');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);

  // 스킨 zip 설치 (multipart)
  await page.goto('/admin/appearance', { waitUntil: 'networkidle' });
  await page.locator('input[type="file"]').first().setInputFiles(SKIN_ZIP);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button:has-text("설치")').first().click(),
  ]);
  // 설치 목록에 e2eskin 노출
  await expect(page.getByText('e2eskin')).toBeVisible();

  // 게시판 스킨을 e2eskin으로 변경 → 재시작 없이 즉시 그 템플릿 적용
  await page.goto(`/admin/boards`, { waitUntil: 'networkidle' });
  await page.locator(`tr:has-text("${slug}") a[href$="/edit"]`).first().click();
  await page.waitForLoadState('networkidle');
  await page.locator('select[name="skin"]').selectOption('e2eskin').catch(async () => {
    // value가 라벨일 수 있어 라벨로도 시도
    await page.locator('select[name="skin"]').selectOption({ label: 'E2E Test Skin' });
  });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);
  await page.goto(`/board/${slug}`, { waitUntil: 'networkidle' });
  await expect(page.locator('.e2e-skin-marker')).toBeVisible();

  // 스킨 삭제 → 핫스왑으로 코어 폴백(마커 사라짐)
  await page.goto('/admin/appearance', { waitUntil: 'networkidle' });
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/admin/appearance/skin/e2eskin/delete"] button').first().click(),
  ]);
  await page.goto(`/board/${slug}`, { waitUntil: 'networkidle' });
  await expect(page.locator('.e2e-skin-marker')).toHaveCount(0);

  // 정리: 임시 게시판 삭제
  await page.goto('/admin/boards', { waitUntil: 'networkidle' });
  await page.locator(`tr:has-text("${slug}") form[action$="/delete"] button`).first().click();
});
