import { test, expect } from '@playwright/test';

// 친절한 에러 페이지 (D-060): 없는 경로는 404 HTML, /api/* 는 JSON.
test.use({ storageState: { cookies: [], origins: [] } });

test('없는 웹 경로 → 404 친절 페이지(HTML)', async ({ page }) => {
  const res = await page.goto('/e2e-no-such-page-xyz', { waitUntil: 'domcontentloaded' });
  expect(res!.status()).toBe(404);
  await expect(page.locator('.error-title')).toContainText('찾을 수 없');
});

test('없는 API 경로 → 404 JSON', async ({ request }) => {
  const res = await request.get('/api/zzz-no-such');
  expect(res.status()).toBe(404);
  expect(res.headers()['content-type'] ?? '').toContain('json');
});
