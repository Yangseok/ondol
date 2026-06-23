import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { writePost, uniq } from '../helpers';

test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('게시글 상세 SEO — JSON-LD 구조화 데이터 + OG 메타 (D-041)', async ({ page }) => {
  const title = `E2E SEO글 ${uniq()}`;
  const postUrl = await writePost(page, 'free', title, 'SEO 본문');
  await page.goto(postUrl, { waitUntil: 'networkidle' });

  // JSON-LD 구조화 데이터 존재 + Article 타입
  const ld = page.locator('script[type="application/ld+json"]');
  await expect(ld).toHaveCount(1);
  const ldText = await ld.textContent();
  expect(ldText).toContain('"@type"');

  // OG 메타: 제목 = 글 제목, type=article
  await expect(page.locator('meta[property="og:title"]')).toHaveAttribute('content', new RegExp(title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')));
  await expect(page.locator('meta[property="og:type"]')).toHaveAttribute('content', 'article');

  // 정리
  const del = page.locator('form[action^="/post/"][action$="/delete"] button[type="submit"]').first();
  if (await del.count()) await Promise.all([page.waitForLoadState('networkidle'), del.click()]);
});

test('sitemap.xml / robots.txt 제공', async ({ request }) => {
  const sm = await request.get('/sitemap.xml');
  expect(sm.status()).toBe(200);
  expect((await sm.text())).toContain('<urlset');
  const rb = await request.get('/robots.txt');
  expect(rb.status()).toBe(200);
  expect((await rb.text()).toLowerCase()).toContain('sitemap');
});
