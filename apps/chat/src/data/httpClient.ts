/**
 * fetch 한 겹 (M9, D-209) — 모든 `real*Client` 가 여기만 부른다.
 *
 * 하는 일은 셋뿐이다: base URL 붙이기, `Authorization: Bearer` 주입, access token 만료(401)면
 * refresh token 으로 **한 번만** 갱신해 재시도. 그 이상은 하지 않는다 — 캐싱·재시도 정책은
 * React Query 의 몫이다(D-137 §2, 서버 상태는 한 곳이 갖는다).
 */
import { File, UploadType } from 'expo-file-system';
import * as ImageManipulator from 'expo-image-manipulator';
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

/**
 * 상태 코드 + 본문 문자열 → 결과(또는 예외).
 *
 * `Response` 가 아니라 이 둘을 받는 이유: 네이티브 업로드는 `fetch` 를 쓰지 않아
 * `Response` 자체가 없다(`apiUpload` 참고). 봉투 해석 규칙은 한 곳에만 둔다.
 *
 * JSON 이 아닌 본문(프록시가 돌려주는 HTML 502 등)에도 봉투 규칙을 적용한다 —
 * `JSON.parse` 예외가 그대로 올라가면 화면에는 `Unexpected token <` 이 뜨고
 * 정작 알아야 할 상태 코드가 사라진다.
 */
function parseBody<T>(status: number, text: string): T {
  let json: unknown = null;
  if (text.length > 0) {
    try {
      json = JSON.parse(text);
    } catch {
      json = null;
    }
  }
  if (status < 200 || status >= 300) {
    const envelope = json as { error?: { code?: string; message?: string } } | null;
    throw new ApiClientError(
      status,
      envelope?.error?.code ?? 'unknown_error',
      envelope?.error?.message ?? `HTTP ${status}`,
      json,
    );
  }
  return json as T;
}

async function parseResponse<T>(res: Response): Promise<T> {
  return parseBody<T>(res.status, await res.text());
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
 * 고른 이미지는 업로드 전에 항상 `ImageManipulator`를 한 번 거친다(GIF 는 예외 —
 * 재인코딩하면 애니메이션이 사라진다, 서버 `is_raster()`도 같은 이유로 GIF 를 건너뛴다).
 * 이유가 둘이다:
 *
 * 1. **포맷** — HEIC/HEIF(아이폰 카메라 기본 저장 포맷)는 서버가 못 읽는다. 재인코딩에
 *    쓰는 `image` crate 에 그 코덱이 없다(특허 걸린 코덱이라 시스템 라이브러리 의존을
 *    새로 넣어야 하는데, 이 저장소는 여러 파생 서비스의 뼈대라 그 대가가 크다).
 * 2. **URI 접근성** — 안드로이드 포토 피커가 주는 `content://` URI 를 RN 의 `fetch()`가
 *    못 읽는 경우가 있다(권한 범위 밖 리소스 취급 — 예외 대신 몸체가 "File not found" 인
 *    응답이 와서, 예전엔 그 문자열을 사진인 양 올리고 있었다). `ImageManipulator`는
 *    네이티브 API 로 같은 URI 를 직접 디코드하므로 항상 읽을 수 있는 `file://` 캐시
 *    경로를 돌려준다 — 포맷 문제와 URI 접근 문제를 한 번에 우회한다. 읽지 못하면 여기서
 *    **예외를 던진다**: 못 읽는다는 사실이 드러나는 자리가 여기여야 한다.
 */
const GIF_MIME = /^image\/gif/i;

/**
 * 서버 `media::MAX_EDGE` 와 같은 값. 서버도 이 크기로 다시 줄이지만(D-099 백스톱),
 * **10MB 상한 검사가 그보다 먼저** 일어나므로 큰 사진은 여기서 줄여야 통과한다.
 */
const MAX_EDGE = 2048;
/**
 * 재인코딩 품질. `manipulateAsync` 의 기본값은 1.0 인데, 그러면 이미 압축돼 있던 2MB 짜리
 * 사진이 풀 해상도 무손실급으로 다시 인코딩돼 **원본보다 커지고** 10MB 상한에 걸린다
 * (D-212 후속에서 실제로 `File is too large` 로 터졌다). 화면에 보일 사진이라 0.8 이면 충분하다.
 */
const JPEG_QUALITY = 0.8;

async function normalizeForUpload(
  file: { uri: string; mime: string; name: string },
): Promise<{ uri: string; mime: string; name: string }> {
  if (GIF_MIME.test(file.mime)) return file;
  const opts = { format: ImageManipulator.SaveFormat.JPEG, compress: JPEG_QUALITY };
  // 1차: 포맷 정규화 + 압축. 여기서 실제 크기(`width`/`height`)를 처음 알게 된다 —
  // 그래서 축소가 필요한지는 이 다음에야 판단할 수 있다(작은 사진을 MAX_EDGE 로 맞추면
  // 확대돼 오히려 용량이 는다).
  let out = await ImageManipulator.manipulateAsync(file.uri, [], opts);
  if (Math.max(out.width, out.height) > MAX_EDGE) {
    // 긴 변만 지정하면 비율은 유지된다 — 짧은 변까지 주면 찌그러진다.
    const resize = out.width >= out.height ? { width: MAX_EDGE } : { height: MAX_EDGE };
    out = await ImageManipulator.manipulateAsync(out.uri, [{ resize }], opts);
  }
  return { uri: out.uri, mime: 'image/jpeg', name: file.name.replace(/\.\w+$/, '') + '.jpg' };
}

/**
 * 첨부 업로드 (§11-4 2-1) — multipart 라 `apiFetch` 의 JSON 본문 경로를 못 쓴다.
 * 401 재시도 로직은 그대로 필요해 별도 함수로 두되 갱신 로직은 공유한다.
 *
 * **여기만은 플랫폼이 갈린다.** D-211 에서 "분기 없이 `fetch(uri).then(r => r.blob())` 로
 * 통일한다"고 정했는데 그 전제가 틀렸다: **안드로이드의 RN `fetch()` 는 로컬 `file://` 을
 * 읽지 못한다.** 예외를 던지지도 않는다 — 몸체가 `"File not found"`(14바이트)인 응답을 주고,
 * 그 문자열이 그대로 멀티파트에 실려 서버에 `.jpg` 로 저장됐다(디스크에서 직접 확인, D-212
 * 후속 5). `ImageManipulator` 가 만들어 준 캐시 경로조차 못 읽으므로 우회할 방법이 없다.
 *
 * 그래서 **로컬 파일을 읽는 방식만** 갈랐다(보내는 규약은 양쪽 다 multipart `file` 필드로 같다):
 * - **네이티브**: `expo-file-system` 의 `File.upload()` — 네이티브가 파일을 직접 읽어
 *   멀티파트로 보낸다. JS 로 바이트를 한 번도 옮기지 않으니 `Blob`·`FormData` 상호운용
 *   문제(D-211 의 `Unsupported FormDataPart implementation`)가 원천적으로 없다.
 * - **웹**: `expo-file-system` 이 웹에서는 경고만 내는 빈 껍데기다. 대신 웹의 피커·
 *   `ImageManipulator` 는 `data:`/`blob:` URI 를 주고 브라우저 `fetch` 가 그걸 그대로 읽는다.
 */
export async function apiUpload<T>(
  path: string,
  file: { uri: string; mime: string; name: string },
): Promise<T> {
  const normalized = await normalizeForUpload(file);
  const url = `${API_BASE}/api/v1${path}`;

  const post = async (token: string | null): Promise<{ status: number; text: string }> => {
    const headers: Record<string, string> = {};
    if (token) headers.Authorization = `Bearer ${token}`;

    if (Platform.OS === 'web') {
      const blob = await (await fetch(normalized.uri)).blob();
      const form = new FormData();
      form.append('file', blob, normalized.name);
      const res = await fetch(url, { method: 'POST', headers, body: form });
      return { status: res.status, text: await res.text() };
    }

    const local = new File(normalized.uri);
    // `size` 는 **못 읽으면 0** 이라고 문서가 못박는다 — 읽기 실패를 여기서 확정한다.
    // 예전처럼 못 읽은 것을 사진인 양 올려 보내는 일이 다시 생기지 않게.
    if (local.size === 0) {
      throw new ApiClientError(0, 'file_read_failed', 'Could not read the selected file.');
    }
    const res = await local.upload(url, {
      httpMethod: 'POST',
      uploadType: UploadType.MULTIPART,
      fieldName: 'file',
      mimeType: normalized.mime,
      headers,
    });
    return { status: res.status, text: res.body };
  };

  const token = useSessionStore.getState().accessToken;
  let res = await post(token);
  if (res.status === 401 && useSessionStore.getState().refreshToken) {
    const fresh = await refreshAccessToken();
    if (fresh) res = await post(fresh);
  }
  return parseBody<T>(res.status, res.text);
}
