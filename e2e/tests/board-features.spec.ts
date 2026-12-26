import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { ensureBoard, fillEditor, submitForm, uniq } from '../helpers';

// 공지 고정 / 카테고리 / 태그.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

async function writeWith(page, opts: { title: string; category?: string; tags?: string }) {
  await page.goto('/board/free/write', { waitUntil: 'networkidle' });
  await page.fill('input[name="title"]', opts.title);
  await fillEditor(page, '본문');
  if (opts.category) await page.locator('select[name="category"]').selectOption({ label: opts.category }).catch(() => {});
  if (opts.tags) await page.fill('input[name="tags"]', opts.tags);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button.btn-primary[type="submit"]').click(),
  ]);
  return page.url();
}

async function del(page, postUrl: string) {
  await page.goto(postUrl, { waitUntil: 'networkidle' });
  const b = page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first();
  if (await b.count()) await Promise.all([page.waitForLoadState('networkidle'), b.click()]);
}

test('공지 고정 — is_notice 글이 목록 공지 영역에 노출', async ({ page }) => {
  const title = `E2E공지 ${uniq()}`;
  const url = await writeWith(page, { title });
  // 공지 지정은 글쓰기 폼이 아니라 관리자 글 상세에서 한다 (D-287/D-292)
  await page.goto(`/admin/posts/${new URL(url).pathname.split('/').pop()}`, { waitUntil: 'networkidle' });
  await submitForm(page, page.locator('button[name="action"][value="notice_on"]'));
  await page.goto('/board/free', { waitUntil: 'networkidle' });
  // 공지 행(tr.notice-row)에 해당 글 + '공지' 배지
  const row = page.locator('tr.notice-row', { hasText: title });
  await expect(row).toHaveCount(1);
  await expect(row.locator('span.badge')).toHaveText('공지');
  await del(page, url);
});

test('카테고리 필터 — cat 파라미터로 해당 카테고리 글만', async ({ page }) => {
  const title = `E2E카테고리 ${uniq()}`;
  // 'free' 보드 카테고리(잡담/정보/후기) 중 하나
  const url = await writeWith(page, { title, category: '잡담' });
  await page.goto('/board/free?cat=' + encodeURIComponent('잡담'), { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  // 다른 카테고리로 필터하면 안 보임
  await page.goto('/board/free?cat=' + encodeURIComponent('정보'), { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toHaveCount(0);
  await del(page, url);
});

test('태그 — 태그 페이지에 해당 글 노출 (블로그 스킨)', async ({ page }) => {
  // 태그 입력란은 블로그 스킨 글쓰기에서만 노출됨 → 'blog' 보드 사용 (CI 신선 DB엔 없어 생성)
  await ensureBoard(page, 'blog', '블로그', 'blog');
  const tag = 'e2etag' + uniq().toLowerCase().replace(/[^a-z0-9]/g, '');
  const title = `E2E태그 ${uniq()}`;
  await page.goto('/board/blog/write', { waitUntil: 'networkidle' });
  await page.fill('input[name="title"]', title);
  await fillEditor(page, '본문');
  await page.fill('input[name="tags"]', tag);
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('#post-form button.btn-primary[type="submit"]').click(),
  ]);
  const url = page.url();
  await page.goto(`/board/blog/tag/${tag}`, { waitUntil: 'networkidle' });
  await expect(page.getByText(title)).toBeVisible();
  await del(page, url);
});
