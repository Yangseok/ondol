/**
 * 앱 설정 — 외부 의존은 전부 `.env` 로 (D-026 뼈대 이식성 규약을 앱에도 적용).
 *
 * 서버(`crates/ondol-core/src/config.rs`)가 호스트·키를 `.env` 로 받는 것과 같은 이유다:
 * 파생 서비스가 이 앱을 복제해 **코드를 고치지 않고** 자기 서버를 가리킬 수 있어야 한다.
 * 값이 소스에 박히면 파생마다 코드가 갈라지고, 그 갈래는 되돌아오지 않는다.
 *
 * ## `EXPO_PUBLIC_` 접두사인 이유
 *
 * Expo 는 이 접두사가 붙은 변수만 번들에 넣어 준다(`process.env.EXPO_PUBLIC_*`).
 * 뒤집어 말하면 **여기 있는 값은 전부 공개값**이다 — 앱 번들은 뜯어볼 수 있으므로
 * 비밀은 절대 두지 않는다. 클라이언트 시크릿이 필요 없는 것이 채팅 앱을 `client_type='public'`
 * + PKCE 로 잡은 이유이기도 하다 (§11-1).
 *
 * 값은 빌드 시점에 박힌다 — 바꾸려면 다시 빌드해야 한다(런타임 조회가 아니다).
 */

import { Linking } from 'react-native';

/** 값이 비어 있으면 기본값 — 설정 없이도 로컬 개발이 굴러가야 한다. */
function env(value: string | undefined, fallback: string): string {
  const v = (value ?? '').trim();
  return v.length > 0 ? v : fallback;
}

/**
 * 서버 주소. 로그인·채팅 API 와 업로드 이미지가 전부 여기서 나온다.
 * 기본값은 Expo 개발 서버에서 접근 가능한 로컬 주소다(안드로이드 실기기는 LAN IP 로 바꾼다).
 */
export const API_BASE = env(process.env.EXPO_PUBLIC_API_BASE, 'http://127.0.0.1:3000');

/**
 * 웹으로 보내는 화면(회원가입·비밀번호 찾기·휴면 해제)의 출처.
 *
 * 보통 `API_BASE` 와 같지만 **분리해 둔다** — 헤드리스 구성(D-111 트랙 B)에서는
 * 사람이 보는 사이트와 API 호스트가 다르다.
 */
export const WEB_ORIGIN = env(process.env.EXPO_PUBLIC_WEB_ORIGIN, API_BASE);

/**
 * 1st-party 로그인에 쓰는 OAuth 클라이언트 id (§11-1).
 * 공개값이다 — 시크릿이 아니라 `api_clients.first_party` 플래그가 신뢰를 판정한다.
 */
export const CLIENT_ID = env(process.env.EXPO_PUBLIC_CLIENT_ID, 'ondol-chat-app');

/**
 * 서버가 주는 상대 경로(업로드·프로필·캡차 이미지)를 절대 주소로 — 화면은 이것만 부른다.
 *
 * 이미 완성된 주소는 **그대로 돌려준다**. `http(s):` 뿐 아니라 `data:` 도 포함한다 —
 * 캡차처럼 이미지를 인라인으로 실어 보내는 응답이 있고, 여기에 호스트를 덧붙이면
 * 주소가 망가진 채 조용히 깨진 이미지가 된다.
 */
export function absoluteUrl(path: string): string {
  if (/^(https?:|data:)/i.test(path)) return path;
  return `${API_BASE}${path.startsWith('/') ? '' : '/'}${path}`;
}

/**
 * 사람이 보는 웹 페이지를 시스템 브라우저로 연다 (회원가입·비밀번호 찾기·웹 탈퇴).
 *
 * `absoluteUrl` 과 **다른 출처**를 쓴다: 저건 서버가 준 리소스 경로(API_BASE)를 위한 것이고,
 * 이건 사람이 읽는 사이트(WEB_ORIGIN)를 위한 것이다. 헤드리스 구성(D-111 트랙 B)에서는
 * 그 둘이 다른 호스트다 — 섞으면 로그인 화면의 "회원가입"이 API 호스트로 간다.
 *
 * 실패해도 화면을 막지 않는다 — 링크가 안 열리는 것이 지금 하려던 일을 못 하게 만들 이유는 없다.
 */
export function openWeb(path: string): void {
  Linking.openURL(`${WEB_ORIGIN}${path}`).catch(() => {});
}

/**
 * 목업 대신 실제 서버에 붙일지 (M9, D-209) — `src/data/*Client.ts` 전부가 여기 하나만 본다.
 *
 * 기본값은 `false`(실연결)다: 화면(M7)이 이미 다 있고 서버(M8)도 다 있으므로, 이제부터는
 * 서버 없이 화면만 볼 때만 명시적으로 켜는 값이 됐다 — 예전엔 반대였다(기본이 목업이고
 * 서버가 아직 없었다).
 */
export const IS_MOCK = env(process.env.EXPO_PUBLIC_MOCK, 'false') === 'true';
