import { defineConfig, devices } from '@playwright/test';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const BASE_URL = process.env.BASE_URL ?? 'http://127.0.0.1:3000';

/**
 * rBoard E2E 설정.
 * - 기본은 로컬 dev 서버(http://127.0.0.1:3000)를 대상으로 한다.
 * - webServer: 서버가 안 떠 있으면 `cargo run`으로 자동 기동(이미 떠 있으면 재사용).
 *   (PostgreSQL은 `docker compose up -d`로 먼저 떠 있어야 함 — README 참고)
 * - 테스트는 고유 이름의 데이터를 만들고 스스로 정리(self-clean)해 dev DB 오염을 최소화한다.
 */
export default defineConfig({
  testDir: './tests',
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
    command: 'cargo run',
    cwd: path.resolve(__dirname, '..'),
    url: BASE_URL,
    reuseExistingServer: true,
    timeout: 180_000,
    stdout: 'ignore',
    stderr: 'pipe',
  },
});
