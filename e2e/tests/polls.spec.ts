import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('설문 생성(활성) → 홈에서 투표 → 결과 반영 → 삭제', async ({ page }) => {
  const q = `E2E설문 ${uniq()}`;
  // 생성 (is_active=true 기본) — 항목 2개
  await page.goto('/admin/polls/new', { waitUntil: 'networkidle' });
  await page.fill('input[name="question"]', q);
  await page.fill('textarea[name="items"]', '항목하나\n항목둘');
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('button.btn-primary[type="submit"]').click(),
  ]);

  // 홈의 설문 박스에 노출(최신 활성) → 첫 항목 선택 후 투표 (관리자도 회원으로서 투표 가능)
  await page.goto('/', { waitUntil: 'networkidle' });
  const box = page.locator('.poll-box');
  await expect(box).toContainText(q);
  await box.locator('input[name="item_id"]').first().check();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    box.locator('button[type="submit"]').click(),
  ]);
  // 투표 후 결과(총 N표) 노출
  await page.goto('/', { waitUntil: 'networkidle' });
  await expect(page.locator('.poll-box')).toContainText('표');

  // 삭제 — 질문 칸은 인라인 수정 input 이므로 텍스트가 아니라 value 로 행을 찾는다 (D-165)
  await page.goto('/admin/polls', { waitUntil: 'networkidle' });
  const row = page.locator(`tr:has(input[value="${q}"])`);
  await expect(row).toHaveCount(1);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    row.locator('form[action$="/delete"] button').first().click(),
  ]);
  await expect(page.locator(`tr:has(input[value="${q}"])`)).toHaveCount(0);
});
