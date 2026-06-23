import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

/** global-setup 이 저장한 관리자 로그인 상태. 관리자 스펙에서 test.use({ storageState: ADMIN_STATE }). */
export const ADMIN_STATE = path.join(__dirname, '.auth', 'admin.json');
