import { test, expect, Page } from '@playwright/test';
import { adminContext, registerUser, uniq } from '../helpers';

// 주문 완료 시 구매자 이메일로 주문 완료 메일이 발송 큐에 적재된다 (D-068 order_complete).
// 메일 큐 적재는 SMTP 설정 여부와 무관(직접 INSERT)하므로 항상 검증 가능.
test.use({ storageState: { cookies: [], origins: [] } });

/** 관리자 메일 페이지의 큐 합계(대기+발송완료+실패)를 읽는다. */
async function mailQueueTotal(admin: Page): Promise<number> {
  await admin.goto('/admin/mail', { waitUntil: 'networkidle' });
  const txt = (await admin.locator('p.desc', { hasText: '발송 큐' }).first().textContent()) ?? '';
  const nums = (txt.match(/\d+/g) ?? []).map(Number);
  return nums.slice(0, 3).reduce((a, b) => a + b, 0);
}

test('주문 완료 → 구매자 메일이 발송 큐에 적재 (D-068)', async ({ browser, baseURL }) => {
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);
  const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const buyer = await ctx.newPage();
  const prod = `E2E주문메일상품 ${uniq()}`;
  const rx = new RegExp(prod.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
  try {
    // 관리자: 상품 등록 (재고 충분)
    await admin.goto('/admin/shop/products/new', { waitUntil: 'networkidle' });
    await admin.fill('input[name="name"]', prod);
    await admin.fill('input[name="price"]', '5000');
    await admin.fill('input[name="stock"]', '20');
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator('button.btn-primary[type="submit"]').click(),
    ]);

    const before = await mailQueueTotal(admin);

    // 구매자: 가입(이메일 자동 부여) → 장바구니 → 체크아웃
    await registerUser(buyer);
    await buyer.goto('/shop', { waitUntil: 'networkidle' });
    await Promise.all([
      buyer.waitForLoadState('networkidle'),
      buyer.getByRole('link', { name: rx }).first().click(),
    ]);
    await Promise.all([
      buyer.waitForLoadState('networkidle'),
      buyer.locator('form[action="/shop/cart"] button[type="submit"]').click(),
    ]);
    await buyer.goto('/shop/cart', { waitUntil: 'networkidle' });
    await Promise.all([
      buyer.waitForLoadState('networkidle'),
      buyer.locator('a[href="/shop/checkout"]').first().click(),
    ]);
    await buyer.fill('input[name="orderer_name"]', '구매자');
    await buyer.fill('input[name="phone"]', '010-2222-3333');
    await buyer.fill('input[name="address"]', '서울시 주문구 메일로 1');
    await Promise.all([
      buyer.waitForLoadState('networkidle'),
      buyer.locator('form[action="/shop/checkout"] button[type="submit"]').click(),
    ]);
    await expect(buyer).toHaveURL(/\/shop\/order\/\d+/);

    // 관리자: 주문 완료 메일 1건이 큐에 추가됨(대기 또는 발송완료로 집계되어 합계 증가)
    const after = await mailQueueTotal(admin);
    expect(after, '주문 후 메일 큐 합계가 1 이상 증가').toBeGreaterThanOrEqual(before + 1);
  } finally {
    await ctx.close();
    // 정리: 상품 삭제(주문이 걸려 있으면 실패할 수 있어 best-effort)
    await admin.goto('/admin/shop/products', { waitUntil: 'networkidle' }).catch(() => {});
    const delBtn = admin
      .locator('tr', { hasText: prod })
      .locator('form[action$="/delete"] button')
      .first();
    if (await delBtn.count().catch(() => 0)) {
      await Promise.all([admin.waitForLoadState('networkidle'), delBtn.click()]).catch(() => {});
    }
    await closeAdmin();
  }
});
