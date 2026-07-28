import { test, expect } from '@playwright/test';
import { ADMIN_STATE } from '../fixtures';
import { adminContext, registerUser, uniq } from '../helpers';
import { imapConfigFromEnv } from '../imap';
import { ImapFlow } from 'imapflow';
import { simpleParser } from 'mailparser';

// 메일 템플릿 관리: 시나리오별 제목/본문 편집 + 발송 시 {{변수}} 치환.

test.describe('관리자 템플릿 편집', () => {
  test.use({ storageState: ADMIN_STATE });

  test('템플릿 제목/본문 수정 → 저장 → 반영', async ({ page }) => {
    await page.goto('/admin/mail/templates', { waitUntil: 'networkidle' });
    const form = page.locator('form[action="/admin/mail/templates/verify_email"]');
    const orig = await form.locator('input[name="subject"]').inputValue();
    const origBody = await form.locator('textarea[name="body"]').inputValue();
    const marker = `[E2E${uniq()}]`;
    try {
      // 제목에 마커 추가 후 저장. 커스텀 템플릿은 제목·본문이 **함께** 있어야 저장된다(D-151) —
      // 한쪽만 채우면 저장되지 않으므로 본문도 채워 둔다.
      await form.locator('input[name="subject"]').fill(orig + ' ' + marker);
      await form.locator('textarea[name="body"]').fill(origBody || 'E2E 본문 {{link}}');
      await Promise.all([page.waitForLoadState('networkidle'), form.locator('button[type="submit"]').click()]);
      await expect(page.locator('.success')).toBeVisible();

      // 다시 열어도 반영 유지
      await page.goto('/admin/mail/templates', { waitUntil: 'networkidle' });
      await expect(page.locator('form[action="/admin/mail/templates/verify_email"] input[name="subject"]')).toHaveValue(new RegExp(marker.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')));
    } finally {
      // 원복 — 원래 둘 다 비어 있었다면 그 상태로 저장해 커스텀 행을 지운다(코드 기본값 복귀)
      const f = page.locator('form[action="/admin/mail/templates/verify_email"]');
      await f.locator('input[name="subject"]').fill(orig);
      await f.locator('textarea[name="body"]').fill(origBody);
      await Promise.all([page.waitForLoadState('networkidle'), f.locator('button[type="submit"]').click()]);
    }
  });
});

// 발송 실증: 본문의 {{nickname}}이 실제 닉네임으로 치환되어 도착하는지 IMAP으로 확인.
test.describe('템플릿 변수 치환(실제 발송)', () => {
  test.use({ storageState: { cookies: [], origins: [] } });
  const imap = imapConfigFromEnv();

  test('가입 인증 본문의 {{nickname}}이 실제 닉네임으로 치환되어 발송', async ({ browser, baseURL }) => {
    test.skip(!imap, 'IMAP_* 미설정 — 발송 치환 실증 skip');
    const cfg = imap!;
    const { page: admin, close: closeAdmin } = await adminContext(browser, baseURL);

    // 원본 본문 백업 + 마커/변수 포함 본문으로 교체
    await admin.goto('/admin/mail/templates', { waitUntil: 'networkidle' });
    const vf = admin.locator('form[action="/admin/mail/templates/verify_email"]');
    const origBody = await vf.locator('textarea[name="body"]').inputValue();
    const origSubject = await vf.locator('input[name="subject"]').inputValue();
    const marker = `E2ETPL${uniq()}`;
    const newBody = `안녕하세요 {{nickname}}님 [${marker}]\n\n{{link}}`;

    // 인증 가입 ON
    async function setVerify(on: boolean) {
      await admin.goto('/admin/settings', { waitUntil: 'networkidle' });
      const box = admin.locator('input[name="require_email_verification"]');
      if (on) await box.check(); else await box.uncheck();
      await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('form[action="/admin/settings"] button[type="submit"]').first().click()]);
    }

    const ctxU = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] } });
    const user = await ctxU.newPage();
    try {
      await admin.goto('/admin/mail/templates', { waitUntil: 'networkidle' });
      await vf.locator('textarea[name="body"]').fill(newBody);
      // 제목·본문이 함께 있어야 커스텀 템플릿이 저장된다 (D-151)
      await vf.locator('input[name="subject"]').fill(origSubject || '가입 인증');
      await Promise.all([admin.waitForLoadState('networkidle'), vf.locator('button[type="submit"]').click()]);
      await setVerify(true);

      // IMAP 사서함 주소로 가입(닉네임 = 고유값)
      const nick = 'TPLNICK' + uniq();
      await registerUser(user, { email: cfg.mailbox, nickname: nick });

      // 인증 메일 본문 수신 → 치환 확인
      const body = await fetchVerifyBody(cfg);
      expect(body, '인증 메일 수신').toBeTruthy();
      expect(body!).toContain(marker);
      expect(body!).toContain(nick);          // {{nickname}} → 실제 닉네임 치환됨
      expect(body!).not.toContain('{{nickname}}'); // 리터럴이 남으면 안 됨
    } finally {
      await ctxU.close();
      // 본문 원복 + 설정 원복
      await admin.goto('/admin/mail/templates', { waitUntil: 'networkidle' });
      await admin.locator('form[action="/admin/mail/templates/verify_email"] textarea[name="body"]').fill(origBody);
      await admin.locator('form[action="/admin/mail/templates/verify_email"] input[name="subject"]').fill(origSubject);
      await Promise.all([admin.waitForLoadState('networkidle'), admin.locator('form[action="/admin/mail/templates/verify_email"] button[type="submit"]').click()]);
      await setVerify(false);
      await closeAdmin();
    }
  });
});

// 인증 메일의 전체 본문을 IMAP에서 읽어 반환(메일 삭제 포함).
async function fetchVerifyBody(cfg: ReturnType<typeof imapConfigFromEnv> & object): Promise<string | null> {
  // waitForEmailLink와 동일 폴링이되 본문 전체를 돌려준다.
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline) {
    const c = new ImapFlow({ host: cfg.host, port: cfg.port, secure: cfg.secure, auth: cfg.auth, logger: false });
    await c.connect();
    const lock = await c.getMailboxLock('INBOX');
    try {
      const uids = (await c.search({ subject: '가입 인증' }, { uid: true })) || [];
      for (const uid of [...uids].reverse()) {
        const msg = await c.fetchOne(uid, { source: true }, { uid: true });
        const mail = await simpleParser((msg as any).source);
        const text = `${mail.text ?? ''} ${mail.html ?? ''}`;
        if (text.includes('verify-email?token=')) {
          await c.messageDelete(uid, { uid: true });
          return text;
        }
      }
    } finally {
      lock.release();
      await c.logout();
    }
    await new Promise((r) => setTimeout(r, 3000));
  }
  return null;
}
