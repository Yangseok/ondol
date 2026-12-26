import { defineConfig, devices } from '@playwright/test';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const BASE_URL = process.env.BASE_URL ?? 'http://127.0.0.1:3000';
/**
 * 어느 사이트를 띄우나 (D-330). 스튜디오 스펙을 골라 돌리면(`npx playwright test studio`) `sites/studio`,
 * 그 밖에는 `sites/main` 이다. 작업대(studio-desk)는 `sites/studio` 에만 있어 다른 때는 목록에서 뺀다.
 * 고른 값은 환경에 적어 둔다 — 작업 프로세스는 명령줄을 물려받지 않는다.
 */
const STUDIO = (process.env.E2E_SITE ??= process.argv.slice(2).some((a) => /\bstudio/.test(a)) ? 'studio' : 'main') === 'studio';

/**
 * Ondol E2E 설정.
 * - 기본은 로컬 dev 서버(http://127.0.0.1:3000)를 대상으로 한다.
 * - webServer: 서버가 안 떠 있으면 `cargo run`으로 자동 기동(이미 떠 있으면 재사용).
 *   (PostgreSQL은 `docker compose up -d`로 먼저 떠 있어야 함 — README 참고)
 * - 테스트는 고유 이름의 데이터를 만들고 스스로 정리(self-clean)해 dev DB 오염을 최소화한다.
 */
export default defineConfig({
  testDir: './tests',
  testIgnore: STUDIO ? [] : ['**/studio-desk.spec.ts'],
  globalSetup: './global-setup.ts',
  fullyParallel: false,        // 공유 dev DB라 액션 테스트는 순차 실행이 안전
  workers: 1,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: [['list'], ['html', { open: 'never' }]],
  timeout: 30_000,
  expect: { timeout: 7_000 },
  use: {
    baseURL: BASE_URL,
    actionTimeout: 10_000,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    locale: 'ko-KR',
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] } },
  ],
  webServer: {
    command: STUDIO ? 'cargo run -p studio' : 'cargo run',
    cwd: path.resolve(__dirname, '..'),
    url: BASE_URL,
    reuseExistingServer: true,
    timeout: 180_000,
    stdout: 'ignore',
    stderr: 'pipe',
    // 더미 SMTP — 메일러를 '활성'으로 만들어 mail.spec이 발송 큐 적재 흐름을 검증하게 한다.
    // 127.0.0.1:2525엔 실제 수신 서버가 없어 워커 발송은 무해하게 실패(메일 안 나감).
    // dotenvy는 기존 env를 덮지 않으므로 이 값이 .env의 실제 SMTP보다 우선 → E2E가 실 메일 발송 안 함.
    env: {
      ...process.env,
      // 스튜디오 사이트는 처음 뜰 때 데모 책과 테마를 심는다 — DB 를 따로 주지 않았으면 개발 DB(ondol, 데모의 ondol_studio)가 아니라 시험 DB 를 쓴다.
      // 없으면 먼저 만든다: docker exec ondol-pg createdb -U ondol ondol_studio_e2e
      ...(STUDIO && {
        DATABASE_URL: process.env.DATABASE_URL ?? 'postgres://ondol:ondol@localhost:5432/ondol_studio_e2e',
        SITE_TEMPLATE_DIR: 'sites/studio/templates',
        SITE_I18N_DIR: 'sites/studio/i18n',
      }),
      // 이 스위트는 한국어 문구를 단언하므로 서버 기본 언어를 ko로 고정한다 (D-095는 기본 en).
      // dev 머신은 .env DEFAULT_LANG=ko라 티가 안 났지만 CI 신선 환경은 미설정 → en이 됐었다.
      DEFAULT_LANG: process.env.DEFAULT_LANG ?? 'ko',
      // 이 설정이 서버를 **새로 띄우고 DB 가 비어 있으면** 시드되는 관리자 비밀번호.
      // helpers 의 ADMIN_PW 와 같은 값을 써야 global-setup 로그인이 통과한다 — 둘이 갈리면
      // 익명 세션으로 관리자 스펙이 무더기로 깨진다(원인이 안 보이는 종류의 실패다).
      ADMIN_INITIAL_PASSWORD:
        process.env.ADMIN_INITIAL_PASSWORD ?? process.env.ADMIN_PW ?? 'admin123',
      // 자격증명 암호화(D-071)는 APP_SECRET 이 없으면 **저장 자체를 거부**한다. SNS 채널 등록이
      // 조용히 `?error=secret` 으로 튕기고, 30초 뒤 엉뚱한 `nochannel` 로 나타났다(D-255).
      // DEFAULT_LANG 과 같은 병 — dev 머신은 .env 라 티가 안 나고 CI 신선 환경만 깨진다.
      APP_SECRET: process.env.APP_SECRET ?? 'e2e-app-secret',
      // 하루 AI 한도의 기본은 "한도 없음"이다(D-332) — 한도를 다 쓴 화면을 보는 시험이 있어 숫자를 준다.
      AI_DAILY_LIMIT: process.env.AI_DAILY_LIMIT ?? '50',
      SMTP_HOST: process.env.SMTP_HOST ?? '127.0.0.1',
      SMTP_PORT: process.env.SMTP_PORT ?? '2525',
      SMTP_USER: process.env.SMTP_USER ?? 'e2e',
      SMTP_PASS: process.env.SMTP_PASS ?? 'e2e',
      SMTP_FROM: process.env.SMTP_FROM ?? 'e2e@example.test',
    },
  },
});
