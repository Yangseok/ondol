import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { uniq } from '../helpers';

// 개발자 웹훅 등록의 SSRF 방어 (D-059): 사설/루프백/메타데이터 IP는 거부, 공인 IP만 허용.
// 공인 판정은 결정적이도록 DNS가 필요없는 IP 리터럴(8.8.8.8)을 쓴다.
test.use({ storageState: ADMIN_STATE });

test.beforeEach(async ({ page }) => {
  page.on('dialog', (d) => d.accept());
});

test('웹훅 등록 — 내부 IP는 SSRF 차단, 공인 IP는 등록 (D-059)', async ({ page }) => {
  const appName = `E2E웹훅앱 ${uniq()}`;

  // 개발자 앱 생성
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  await page.fill('form[action="/developer/apps"] input[name="name"]', appName);
  const sc = page.locator('form[action="/developer/apps"] input[name="scopes"]').first();
  if (await sc.count()) await sc.check();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    page.locator('form[action="/developer/apps"] button[type="submit"]').click(),
  ]);

  // 방금 만든 앱의 웹훅 페이지로 이동
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  const card = page.locator('section, article, li, tr, div').filter({ hasText: appName }).first();
  await Promise.all([
    page.waitForLoadState('networkidle'),
    card.locator('a[href$="/webhooks"]').first().click(),
  ]);
  await expect(page).toHaveURL(/\/developer\/apps\/\d+\/webhooks/);

  const urlField = () => page.locator('form[action$="/webhooks"] input[name="url"]');
  const pickEvent = async () => {
    const ev = page.locator('form[action$="/webhooks"] input[name="events"]').first();
    if (await ev.count()) await ev.check();
  };
  const submit = () =>
    Promise.all([
      page.waitForLoadState('networkidle'),
      page.locator('form[action$="/webhooks"] button[type="submit"]').click(),
    ]);
  // 개발자/API 페이지 메시지는 영어 고정(D-093) — UI 언어와 무관하게 이 문구가 뜬다
  const blocked = /Only public addresses are allowed/;

  // 1) 클라우드 메타데이터 주소 → 차단
  await urlField().fill('http://169.254.169.254/latest/meta-data/');
  await pickEvent();
  await submit();
  await expect(page.getByText(blocked)).toBeVisible();

  // 2) 사설 대역 → 차단
  await urlField().fill('http://192.168.0.10/hook');
  await pickEvent();
  await submit();
  await expect(page.getByText(blocked)).toBeVisible();

  // 3) 루프백 → 차단
  await urlField().fill('http://127.0.0.1:9000/hook');
  await pickEvent();
  await submit();
  await expect(page.getByText(blocked)).toBeVisible();

  // 4) 공인 IP → 등록 성공(시크릿 1회 노출 + 목록에 노출)
  await urlField().fill('https://8.8.8.8/e2e-hook');
  await pickEvent();
  await submit();
  await expect(page.getByText('8.8.8.8')).toBeVisible();

  // 정리: 등록된 웹훅 삭제 + 앱 삭제
  const whDel = page.locator('form[action$="/delete"] button:has-text("삭제")').first();
  if (await whDel.count()) {
    await Promise.all([page.waitForLoadState('networkidle'), whDel.click()]).catch(() => {});
  }
  await page.goto('/developer/apps', { waitUntil: 'networkidle' });
  const appCard = page.locator('section, article, li, tr, div').filter({ hasText: appName }).first();
  const appDel = appCard.locator('form[action$="/delete"] button').first();
  if (await appDel.count()) {
    await Promise.all([page.waitForLoadState('networkidle'), appDel.click()]).catch(() => {});
  }
});
