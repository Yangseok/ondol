/**
 * fetch 한 겹 (M9, D-209) — 모든 `real*Client` 가 여기만 부른다.
 *
 * 하는 일은 셋뿐이다: base URL 붙이기, `Authorization: Bearer` 주입, access token 만료(401)면
 * refresh token 으로 **한 번만** 갱신해 재시도. 그 이상은 하지 않는다 — 캐싱·재시도 정책은
 * React Query 의 몫이다(D-137 §2, 서버 상태는 한 곳이 갖는다).
 */
import { Platform } from 'react-native';

import { API_BASE, CLIENT_ID } from '../config';
import { useSessionStore } from '../stores/session';

/**
 * 서버 오류 봉투 `{ "error": { "code", "message" } }` 를 그대로 들고 다니는 예외.
 *
 * 일부 오류는 `error` 옆에 형제 필드를 더 싣는다(로그인의 `captcha_required` → `challenge`,
 * `withdrawal_pending` → `pending`) — `raw` 에 파싱된 몸체 전체를 남겨 그 필드를 꺼낼 수 있게 한다.
 */
export class ApiClientError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly raw: unknown = null,
  ) {
    super(message);
    this.name = 'ApiClientError';
  }

  /** `raw` 에서 주어진 키를 꺼낸다 — 없으면 `undefined`(호출부가 타입 단언으로 좁힌다). */
  extra(key: string): unknown {
    return (this.raw as Record<string, unknown> | null)?.[key];
  }
}

/**
 * access token 갱신 — 동시에 여러 요청이 401 을 맞아도 갱신은 **한 번만** 나간다.
 * refresh 도 실패하면(회전된 토큰 재사용 등) 세션을 지운다 — 화면은 `useAuthGate` 가
 * 로그인으로 돌려보낸다.
 */
let refreshing: Promise<string | null> | null = null;

async function refreshAccessToken(): Promise<string | null> {
  if (!refreshing) {
    refreshing = doRefresh().finally(() => {
      refreshing = null;
    });
  }
  return refreshing;
}

async function doRefresh(): Promise<string | null> {
  const refreshToken = useSessionStore.getState().refreshToken;
  if (!refreshToken) return null;
  let res: Response;
  try {
    res = await fetch(`${API_BASE}/api/oauth/token`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({
        grant_type: 'refresh_token',
        refresh_token: refreshToken,
        client_id: CLIENT_ID,
      }).toString(),
    });
  } catch {
    return null; // 네트워크 오류 — 세션은 건드리지 않는다(다음 시도에서 다시 해 본다).
  }
  if (!res.ok) {
    useSessionStore.getState().signOut();
    return null;
  }
  // refresh 응답은 로그인 응답과 다른 모양이다 — `scope`(공백구분 문자열) 하나뿐이고
  // `user` 가 없다(oauth.rs::token_refresh). 그래서 토큰만 갈아끼우고 user 는 그대로 둔다.
  const body: { access_token: string; refresh_token: string } = await res.json();
  useSessionStore.getState().updateTokens(body.access_token, body.refresh_token);
  return body.access_token;
}

interface RequestOptions {
  method?: 'GET' | 'POST' | 'PATCH' | 'DELETE';
  body?: unknown;
  /** 초대 미리보기처럼 인증 없이도 되는 경로 — 지금은 화면이 로그인 뒤에만 도달해 실사용 없음. */
  auth?: boolean;
}

async function parseResponse<T>(res: Response): Promise<T> {
  const text = await res.text();
  const json: unknown = text.length > 0 ? JSON.parse(text) : null;
  if (!res.ok) {
    const envelope = json as { error?: { code?: string; message?: string } } | null;
    throw new ApiClientError(
      res.status,
      envelope?.error?.code ?? 'unknown_error',
      envelope?.error?.message ?? `HTTP ${res.status}`,
      json,
    );
  }
  return json as T;
}

/** `${API_BASE}/api/v1${path}` 를 호출하고 응답 몸체(봉투 포함)를 그대로 돌려준다. */
export async function apiFetch<T = unknown>(path: string, opts: RequestOptions = {}): Promise<T> {
  const { method = 'GET', body, auth = true } = opts;

  const doFetch = async (token: string | null): Promise<Response> => {
    const headers: Record<string, string> = {};
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    if (auth && token) headers.Authorization = `Bearer ${token}`;
    return fetch(`${API_BASE}/api/v1${path}`, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
  };

  const token = useSessionStore.getState().accessToken;
  let res = await doFetch(token);
  if (res.status === 401 && auth && useSessionStore.getState().refreshToken) {
    const fresh = await refreshAccessToken();
    if (fresh) res = await doFetch(fresh);
  }
  return parseResponse<T>(res);
}

/**
 * 첨부 업로드 (§11-4 2-1) — multipart 라 `apiFetch` 의 JSON 본문 경로를 못 쓴다.
 * 401 재시도 로직은 그대로 필요해 별도 함수로 두되 갱신 로직은 공유한다.
 *
 * **네이티브와 웹의 `FormData`가 다르다**: RN 의 `FormData.append`는 `{ uri, name, type }`
 * 객체를 파일로 받는 비표준 확장이라, 브라우저 `fetch`에 그대로 넘기면 파일이 아니라
 * `"[object Object]"` 문자열이 실린다 — 서버는 `no_file`로 답하고 화면엔 "다시 시도"만
 * 뜬다(원인이 하나도 안 드러난다). 웹에서는 `uri`(`expo-image-picker`가 주는 `data:`/`blob:`)
 * 를 실제 `Blob`으로 바꿔야 한다.
 */
export async function apiUpload<T>(
  path: string,
  file: { uri: string; mime: string; name: string },
): Promise<T> {
  const doFetch = async (token: string | null): Promise<Response> => {
    const form = new FormData();
    if (Platform.OS === 'web') {
      const blob = await (await fetch(file.uri)).blob();
      form.append('file', blob, file.name);
    } else {
      form.append('file', { uri: file.uri, name: file.name, type: file.mime } as unknown as Blob);
    }
    const headers: Record<string, string> = {};
    if (token) headers.Authorization = `Bearer ${token}`;
    return fetch(`${API_BASE}/api/v1${path}`, { method: 'POST', headers, body: form });
  };

  const token = useSessionStore.getState().accessToken;
  let res = await doFetch(token);
  if (res.status === 401 && useSessionStore.getState().refreshToken) {
    const fresh = await refreshAccessToken();
    if (fresh) res = await doFetch(fresh);
  }
  return parseResponse<T>(res);
}
