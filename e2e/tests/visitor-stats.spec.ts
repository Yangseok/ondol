import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';

// 접속자 통계 (D-029): 차트 + 분포 + 최근 접속 목록 렌더.
test.use({ storageState: ADMIN_STATE });

test('접속자 통계 화면 — 차트/분포/최근 접속 섹션 렌더', async ({ page }) => {
  await page.goto('/admin/visitors', { waitUntil: 'networkidle' });
  await expect(page.getByRole('heading', { name: '접속자 통계' })).toBeVisible();
  // Chart.js 캔버스
  await expect(page.locator('canvas#visitor-chart')).toBeVisible();
  // 최근 접속 + 분포 섹션
  await expect(page.getByRole('heading', { name: '최근 접속 100건' })).toBeVisible();
  await expect(page.getByRole('heading', { name: /기기 분포/ })).toBeVisible();
});
