import { test, expect } from '@playwright/test';

// 헤드리스 공개 부트스트랩 API (토큰 불필요)
test.use({ storageState: { cookies: [], origins: [] } });

test('GET /api/site 는 공개이며 메타·메뉴·토큰·렌더모드를 제공', async ({ request }) => {
  const res = await request.get('/api/site', { headers: { Origin: 'http://example.com' } });
  expect(res.status()).toBe(200);
  expect(res.headers()['access-control-allow-origin'], 'CORS 허용 헤더').toBeTruthy();

  const body = await res.json();
  expect(body.site, '사이트 메타').toBeTruthy();
  expect(body.site.name).toBeTruthy();
  expect(Array.isArray(body.menus), '메뉴 트리(배열)').toBeTruthy();
  expect(body.tokens, '디자인 토큰').toBeTruthy();
  expect(['classic', 'headless']).toContain(body.render_mode);
  // 활성 테마는 설치된 패키지여야 함(유령 값 금지 — D-066 자가치유)
  expect(body.theme).not.toBe('');
});
