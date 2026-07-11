import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';

test.use({ storageState: ADMIN_STATE });

// GET 도달성: 공개 + 관리자 페이지가 5xx 없이 응답하는지 (POST 전용 액션 라우트 제외)
const PAGES = [
  '/', '/search?q=test', '/wiki', '/faq', '/shop', '/shop/cart', '/shop/orders',
  '/reserve', '/reserve/my',
  '/board/notice', '/board/free', '/board/qna', '/board/picture', '/board/blog',
  '/notifications', '/messages', '/scraps', '/drafts',
  '/admin', '/admin/posts', '/admin/boards', '/admin/boards/new', '/admin/groups',
  '/admin/menus', '/admin/pages', '/admin/faqs', '/admin/polls', '/admin/promo',
  '/admin/promotions', '/admin/members', '/admin/roles', '/admin/reports', '/admin/inquiries',
  '/admin/mail', '/admin/visitors', '/admin/waf', '/admin/wiki', '/admin/api',
  '/admin/settings', '/admin/appearance', '/admin/compose', '/admin/reservations',
  '/admin/shop/products', '/admin/shop/products/new', '/admin/shop/orders',
  '/api/site', '/sitemap.xml', '/robots.txt',
];

for (const url of PAGES) {
  test(`도달성: ${url}`, async ({ page }) => {
    const res = await page.goto(url, { waitUntil: 'domcontentloaded' });
    expect(res, `${url} 응답 없음`).toBeTruthy();
    expect(res!.status(), `${url} 상태`).toBeLessThan(400);
  });
}
