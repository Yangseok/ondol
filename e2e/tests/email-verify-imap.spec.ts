import { test, expect } from '@playwright/test';
import { adminContext, registerUser, login } from '../helpers';
import { imapConfigFromEnv, waitForEmailLink } from '../imap';

// 실제 메일 인증 라운드트립(D-022): 인증 메일을 IMAP으로 받아 토큰을 꺼내 가입을 완료한다.
// IMAP_HOST/IMAP_USER/IMAP_PASS 환경변수 + 서버의 실제 SMTP 발송이 있어야 의미 → 미설정 시 skip.
test.use({ storageState: { cookies: [], origins: [] } });

const imap = imapConfigFromEnv();

test('이메일 인증 메일을 IMAP으로 수신 → 토큰으로 가입 완료 → 로그인', async ({ browser, baseURL }) => {
  test.skip(!imap, 'IMAP_HOST/IMAP_USER/IMAP_PASS 미설정 — 실제 메일 인증 라운드트립 skip');
  const cfg = imap!;
  const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);

  async function setVerify(on: boolean) {
    await admin.goto('/admin/settings', { waitUntil: 'networkidle' });
    const box = admin.locator('input[name="require_email_verification"]');
    if (on) await box.check(); else await box.uncheck();
    await Promise.all([
      admin.waitForLoadState('networkidle'),
      admin.locator('form[action="/admin/settings"] button[type="submit"]').first().click(),
    ]);
  }
  await setVerify(true);

  const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
  const user = await ctx.newPage();
  try {
    // 1) 인증 사서함 주소로 가입 → 인증 메일 발송, 아직 미인증이라 로그인 불가 상태
    const creds = await registerUser(user, { email: cfg.mailbox });

    // 2) IMAP으로 인증 메일 수신 → 링크 추출(메일은 읽고 삭제)
    const link = await waitForEmailLink(cfg, {
      subject: '가입 인증',
      linkRe: /verify-email\?token=[A-Za-z0-9-]+/,
    });
    expect(link, '인증 메일이 IMAP으로 도착해야 함').toBeTruthy();

    // 3) 인증 링크 방문 → 계정 활성화
    await user.goto('/' + link, { waitUntil: 'networkidle' });

    // 4) 이제 로그인 성공(인증 전이었다면 차단됐을 것)
    await login(user, creds.username, creds.password);
    await expect(user.locator('a[href="/logout"]')).toBeVisible();
  } finally {
    await ctx.close();
    await setVerify(false); // 설정 원복
    await closeAdmin();
  }
});
