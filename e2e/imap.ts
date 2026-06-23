import { ImapFlow } from 'imapflow';
import { simpleParser } from 'mailparser';

export interface ImapConfig {
  host: string;
  port: number;
  secure: boolean;
  auth: { user: string; pass: string };
  mailbox: string; // 메일을 받는 주소(= 가입 시 사용할 이메일)
}

/**
 * 환경변수에서 IMAP 설정을 읽는다. 없으면 null(테스트는 skip).
 *   IMAP_HOST, IMAP_USER, IMAP_PASS (필수), IMAP_PORT(기본 993), IMAP_SECURE(기본 true),
 *   IMAP_MAILBOX(수신 주소, 기본 IMAP_USER)
 */
export function imapConfigFromEnv(): ImapConfig | null {
  const { IMAP_HOST, IMAP_USER, IMAP_PASS } = process.env;
  if (!IMAP_HOST || !IMAP_USER || !IMAP_PASS) return null;
  return {
    host: IMAP_HOST,
    port: Number(process.env.IMAP_PORT ?? 993),
    secure: (process.env.IMAP_SECURE ?? 'true') !== 'false',
    auth: { user: IMAP_USER, pass: IMAP_PASS },
    mailbox: process.env.IMAP_MAILBOX ?? IMAP_USER,
  };
}

/**
 * INBOX에서 subject가 일치하는 메일을 폴링하며 찾고, 본문에서 linkRe로 링크를 추출한다.
 * 찾으면 해당 메일을 삭제(테스트 후 사서함 청소)하고 매치 문자열을 반환. 타임아웃 시 null.
 */
export async function waitForEmailLink(
  cfg: ImapConfig,
  opts: { subject: string; linkRe: RegExp; timeoutMs?: number; intervalMs?: number },
): Promise<string | null> {
  const { subject, linkRe, timeoutMs = 60_000, intervalMs = 3_000 } = opts;
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const client = new ImapFlow({ host: cfg.host, port: cfg.port, secure: cfg.secure, auth: cfg.auth, logger: false });
    await client.connect();
    const lock = await client.getMailboxLock('INBOX');
    try {
      const uids = (await client.search({ subject }, { uid: true })) || [];
      for (const uid of [...uids].reverse()) {
        const msg = await client.fetchOne(uid, { source: true }, { uid: true });
        const mail = await simpleParser((msg as any).source);
        const text = `${mail.text ?? ''} ${mail.html ?? ''}`;
        const m = text.match(linkRe);
        if (m) {
          await client.messageDelete(uid, { uid: true });
          return m[0];
        }
      }
    } finally {
      lock.release();
      await client.logout();
    }
    await new Promise((r) => setTimeout(r, intervalMs));
  }
  return null;
}
