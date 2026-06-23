import { test, expect } from '@playwright/test';
import { registerUser } from '../helpers';

// 게시판 쓰기 레벨 게이팅 (D-019): 일반회원(level 2)은 notice(write_level 10)에 글 못 씀, free(2)는 가능.
test.use({ storageState: { cookies: [], origins: [] } });

test('쓰기 레벨 게이팅 — 일반회원은 공지(레벨10) 작성 불가, 자유(레벨2) 가능', async ({ page }) => {
  await registerUser(page); // level 2

  // 공지 게시판: 글쓰기 버튼 미노출
  await page.goto('/board/notice', { waitUntil: 'networkidle' });
  await expect(page.getByRole('link', { name: '글쓰기' })).toHaveCount(0);

  // 공지 글쓰기 URL 직접 접근 → 게시판으로 리다이렉트(폼 없음)
  await page.goto('/board/notice/write', { waitUntil: 'networkidle' });
  expect(new URL(page.url()).pathname).toBe('/board/notice');
  await expect(page.locator('#post-form input[name="title"]')).toHaveCount(0);

  // 자유 게시판: 글쓰기 가능(폼 노출)
  await page.goto('/board/free', { waitUntil: 'networkidle' });
  await expect(page.getByRole('link', { name: '글쓰기' })).toBeVisible();
  await page.goto('/board/free/write', { waitUntil: 'networkidle' });
  await expect(page.locator('#post-form input[name="title"]')).toBeVisible();
});
