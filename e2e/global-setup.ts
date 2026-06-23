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
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  await login(page, ADMIN_USER, ADMIN_PW);

  // 로그인 검증: 관리자 페이지 접근 가능해야 함
  const res = await page.goto('/admin', { waitUntil: 'networkidle' });
  if (!res || res.status() >= 400 || page.url().includes('/login')) {
    throw new Error(`관리자 로그인 실패 — admin 계정/비밀번호(${ADMIN_PW}) 확인 필요`);
  }
  await ctx.storageState({ path: path.join(AUTH_DIR, 'admin.json') });
  await browser.close();
}
