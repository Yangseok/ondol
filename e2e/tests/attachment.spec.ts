import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FILE = path.join(__dirname, '..', 'fixtures', 'avatar.png'); // 첨부용 작은 파일

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('게시글 첨부파일 업로드 → 목록 노출 → 다운로드', async ({ page, request }) => {
  await page.goto('/board/free/write', { waitUntil: 'networkidle' });
  const title = `E2E첨부 ${uniq()}`;
  await page.fill('input[name="title"]', title);
  const body = page.locator('#editor [contenteditable="true"]:visible').first();
  await body.click();
  await page.keyboard.type('첨부 본문');
  await page.locator('input[name="files"]').setInputFiles(FILE);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button.btn-primary[type="submit"]').click(),
  ]);
  const postUrl = page.url();
  expect(postUrl).toMatch(/\/post\/\d+/);

  // 첨부파일 영역에 파일명 + 다운로드 링크
  const link = page.locator('.attachments a[href^="/attachment/"]').first();
  await expect(link).toBeVisible();
  await expect(link).toContainText('avatar.png');

  // 다운로드 (관리자 쿠키로 요청) → 200
  const href = await link.getAttribute('href');
  const res = await request.get(href!);
  expect(res.status(), '첨부 다운로드 200').toBe(200);

  // 정리
  const del = page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first();
  if (await del.count()) await Promise.all([page.waitForLoadState('networkidle'), del.click()]);
});

test('에디터 이미지 업로드 → JSON url 반환 → 이미지 서빙', async ({ page, request }) => {
  // 글쓰기 페이지에서 CSRF 토큰 확보(meta 태그 — 에디터 업로드는 쿼리스트링 csrf 검사, 멀티파트)
  await page.goto('/board/free/write', { waitUntil: 'networkidle' });
  const csrf = await page.locator('meta[name="csrf-token"]').getAttribute('content');

  const fs = await import('node:fs');
  const res = await request.post(`/upload/editor-image?csrf_token=${csrf}&board=free`, {
    multipart: { image: { name: 'pic.png', mimeType: 'image/png', buffer: fs.readFileSync(FILE) } },
  });
  expect(res.status(), '업로드 200').toBe(200);
  const json = await res.json();
  expect(json.url, '업로드 url 반환').toMatch(/^\/uploads\/.+\.png$/);

  // 반환된 url로 이미지 서빙 확인
  const img = await request.get(json.url);
  expect(img.status(), '업로드 이미지 서빙 200').toBe(200);
});
