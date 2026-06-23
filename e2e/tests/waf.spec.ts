import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';

// 경량 WAF (D-040): 차단 User-Agent 규칙 → 해당 UA 요청 403, 일반 UA는 통과.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

async function setWaf(admin, field: string, value: string) {
  await admin.goto('/admin/waf', { waitUntil: 'networkidle' });
  await admin.locator(`input[name="${field}"]`).fill(value);
  await Promise.all([
    admin.waitForLoadState('networkidle'),
    admin.locator('form[action="/admin/waf"] button[type="submit"]').click(),
  ]);
}
const setUaBlock = (admin, v: string) => setWaf(admin, 'waf_ua_block', v);

test('WAF — 차단 UA 규칙이 즉시 적용되어 해당 UA 요청을 403 처리', async ({ page, browser, baseURL }) => {
  const token = 'e2ebadbot';
  try {
    // 규칙 저장(재시작 없이 다음 요청부터 적용)
    await setUaBlock(page, token);

    // 차단 UA로 요청 → 403
    const badCtx = await browser.newContext({ baseURL, userAgent: `Mozilla/5.0 ${token}/1.0`, storageState: { cookies: [], origins: [] } });
    const blocked = await badCtx.request.get('/');
    expect(blocked.status(), '차단 UA는 403').toBe(403);
    await badCtx.close();

    // 일반 UA는 통과(200)
    const okCtx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
    const ok = await okCtx.request.get('/');
    expect(ok.status(), '일반 UA는 통과').toBe(200);
    await okCtx.close();
  } finally {
    await setUaBlock(page, ''); // 규칙 해제(원복)
  }
});

test('WAF — 허니팟 경로 접근은 403', async ({ page, request }) => {
  const trap = '/e2e-honeypot-trap';
  try {
    await setWaf(page, 'waf_honeypots', trap);
    const res = await request.get(trap);
    expect(res.status(), '허니팟 경로는 403').toBe(403);
  } finally {
    await setWaf(page, 'waf_honeypots', ''); // 원복
  }
});
