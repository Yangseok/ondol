/**
 * 이 기기의 안정적 식별자 (§12-2, D-172) — 설치 단위로 하나, `expo-secure-store`에 보관한다.
 * 재설치하면 새 값이 된다(SecureStore는 앱 삭제와 함께 지워진다) — 그게 서버 스펙이 전제하는
 * 그대로다("재설치하면 새 device_id 가 생겨 옛 줄이 남는다").
 *
 * **웹은 1차 범위 밖이다** — `SecureStore`가 웹에서 동작하지 않는다(`stores/session.ts`와 같은
 * 이유, 네이티브 키체인/키스토어 전용 API). 웹에서는 빈 문자열을 돌려주고, 호출부
 * (`authClient.ts`)가 그 경우 `device` 필드 자체를 안 보낸다.
 */
import Constants from 'expo-constants';
import * as SecureStore from 'expo-secure-store';
import { Platform } from 'react-native';

const STORE_KEY = 'ondol_device_id';

/** CSPRNG 이 아니다 — `generateClientMessageId()`(rules.ts)와 같은 판단: 이 값은 비밀이
 *  아니라 "같은 기기인지"만 구분하면 충분하다. */
function generateDeviceId(): string {
  const hex = () => Math.floor(Math.random() * 16).toString(16);
  return Array.from({ length: 32 }, hex).join('');
}

let cached: string | null = null;

/** 없으면 만들어 저장하고, 있으면 그 값을 그대로 돌려준다. */
export async function getOrCreateDeviceId(): Promise<string> {
  if (Platform.OS === 'web') return '';
  if (cached) return cached;
  const existing = await SecureStore.getItemAsync(STORE_KEY);
  if (existing) {
    cached = existing;
    return existing;
  }
  const id = generateDeviceId();
  await SecureStore.setItemAsync(STORE_KEY, id);
  cached = id;
  return id;
}

/** 로그인 요청의 `device` 필드에 실을 나머지 정보 — 전부 표시용이라 실패해도 빈 문자열로 채운다. */
export function currentDeviceMeta(): { platform: string; model: string; os_version: string; app_version: string } {
  return {
    platform: Platform.OS,
    model: Constants.deviceName ?? '',
    os_version: String(Platform.Version ?? ''),
    app_version: Constants.expoConfig?.version ?? '',
  };
}
