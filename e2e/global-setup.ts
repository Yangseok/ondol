import { chromium, FullConfig } from '@playwright/test';
import { ADMIN_USER, ADMIN_PW, login } from './helpers';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const AUTH_DIR = path.join(__dirname, '.auth');

/**
 * 전역 셋업: 관리자 로그인 상태(storageState)를 한 번 만들어 저장한다.
 * 각 테스트는 test.use({ storageState }) 로 재사용해 매번 로그인하지 않는다.
 */
export default async function globalSetup(config: FullConfig) {
  fs.mkdirSync(AUTH_DIR, { recursive: true });
  const baseURL = config.projects[0]?.use?.baseURL as string ?? 'http://127.0.0.1:3000';

  const browser = await chromium.launch();
  // locale ko-KR: 첫 방문 언어 자동감지(D-096)가 관리자 세션을 ko로 고정하게 한다 —
  // 테스트들의 use.locale(ko-KR)과 일치. 미지정이면 en-US라 한국어 단언이 환경 따라 흔들린다.
  const ctx = await browser.newContext({ baseURL, locale: 'ko-KR' });
  const page = await ctx.newPage();
  await login(page, ADMIN_USER, ADMIN_PW);

  // 로그인 검증: **관리자 화면이 실제로 그려졌는지**를 본다.
  //
  // 예전에는 `status() >= 400 || url().includes('/login')` 만 봤는데 둘 다 새는 조건이었다.
  // 비로그인으로 `/admin` 을 열면 **303 → `/`**(홈)이다 — `/login` 이 아니라 홈이고, 홈은 200 이다.
  // 그래서 잘못된 비밀번호로도 검증을 통과해 **익명 storageState 가 저장됐고**, 관리자 스펙
  // 59개가 `input[name="slug"]` 를 못 찾는 타임아웃으로 줄줄이 깨졌다. 원인이 비밀번호라는
  // 신호가 어디에도 없어서 찾는 데 오래 걸렸다.
  //
  // 도착 주소가 아니라 **관리자 전용 표식**(admin/base.html 의 헤더)이 있는지로 판정한다.
  const res = await page.goto('/admin', { waitUntil: 'networkidle' });
  const isAdminPage = await page.locator('header.admin-header').count();
  if (!res || res.status() >= 400 || !isAdminPage) {
    throw new Error(
      `관리자 로그인 실패 — admin 계정/비밀번호(${ADMIN_PW}) 확인 필요.\n` +
        `  현재 주소: ${page.url()}\n` +
        `  DB 의 비밀번호가 다르면 ADMIN_PW 환경변수로 넘기거나 DB 를 다시 시드하세요:\n` +
        `    ADMIN_PW=<비밀번호> npx playwright test\n` +
        `    또는 DROP DATABASE 후 ADMIN_INITIAL_PASSWORD=<비밀번호> cargo run`,
    );
  }
  await ctx.storageState({ path: path.join(AUTH_DIR, 'admin.json') });
  await browser.close();
}
