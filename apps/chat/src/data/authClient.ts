/**
 * 인증 데이터 접근 한 겹 (§11-1) — `chatClient` 와 같은 규약이다.
 *
 * 화면은 여기만 보고, 실제 연결(M9)에서 바뀌는 것은 이 파일 하나다:
 *   1. `POST /api/v1/auth/login { client_id, login_id, password, captcha_token? }`
 *   2. 성공 시 토큰을 **expo-secure-store** 에 저장(메모리·AsyncStorage 아님)
 *   3. 소셜은 `expo-auth-session` 브라우저 왕복 / Apple 만 네이티브 시트
 *
 * ## 목업이 오류를 "만들어 내는" 이유
 *
 * 로그인 화면에서 정작 어려운 것은 성공이 아니라 **실패 경로**다(잠금·캡차·휴면·탈퇴 유예).
 * 서버 없이 그 화면들을 완성하려면 목업이 오류 코드를 낼 수 있어야 한다 —
 * 그래서 아이디로 코드를 고르게 해 두었다(아래 `MOCK_TRIGGERS`).
 * 이 표는 **연결과 동시에 사라진다**(파일째 교체).
 */
import type {
  AuthErrorCode,
  AuthSession,
  CaptchaChallenge,
  ReauthProof,
  SocialProvider,
  WithdrawalOptions,
  WithdrawalPending,
  WithdrawalResult,
} from '../api/types';
import { CLIENT_ID, IS_MOCK } from '../config';
import { currentDeviceMeta, getOrCreateDeviceId } from './device';
import { ME } from './mockDb';
import { apiFetch, ApiClientError } from './httpClient';
import { useSessionStore } from '../stores/session';

/** 서버 오류 코드를 그대로 들고 다니는 예외 — 화면은 `code` 로만 분기한다. */
export class AuthError extends Error {
  constructor(
    readonly code: AuthErrorCode,
    readonly extra?: {
      /** `withdrawal_pending` 일 때 — 화면이 영구 삭제 예정일을 보여준다 */
      pending?: WithdrawalPending;
      /**
       * `captcha_required` 일 때 — **문제를 함께 준다.**
       * 이게 없으면 화면에 입력칸만 생기고 무엇을 보고 답하는지가 없다.
       */
      challenge?: CaptchaChallenge;
    },
  ) {
    super(code);
    this.name = 'AuthError';
  }
}

export interface LoginInput {
  loginId: string;
  password: string;
  /**
   * `captcha_required` 를 받은 뒤 재시도할 때 채운다.
   * `id` 는 서버가 발급한 챌린지 식별자 — 앱에는 세션이 없으므로 이걸로 정답과 묶는다.
   */
  captcha?: { id: string; answer: string };
}

export interface AuthClient {
  login(input: LoginInput): Promise<AuthSession>;
  /** 소셜은 화면이 아니라 시스템 브라우저/네이티브 시트가 주인공이다 */
  loginWithSocial(provider: SocialProvider): Promise<AuthSession>;
  /** 유예 중 계정을 되살린다 — **로그인이 곧 복구 동의는 아니다**(§11-4-A 선결 2) */
  restoreWithdrawal(loginId: string, password: string): Promise<AuthSession>;
  /** 탈퇴 화면이 그릴 것 — 가능한 재인증 수단과 유예 일수 */
  withdrawalOptions(): Promise<WithdrawalOptions>;
  /**
   * 계정 삭제 (§11-4 2-12) — **웹 탈퇴와 정확히 같은 동작**이다(`WithdrawService` 재사용).
   * 웹은 유예, 앱은 즉시처럼 갈라지면 어느 쪽이 회사의 정책인지 아무도 답하지 못하게 된다.
   * 성공 시 서버가 이 계정의 토큰을 전량 폐기한다.
   */
  deleteAccount(proof: ReauthProof): Promise<WithdrawalResult>;
}

/**
 * 목업 전용 — 아이디로 실패 경로를 고른다. 비밀번호는 아무 값이나 받는다(길이만 폼이 검사).
 * 그 외 아이디는 전부 성공한다.
 */
const MOCK_TRIGGERS: Record<string, AuthErrorCode> = {
  wrong: 'invalid_credentials',
  captcha: 'captcha_required',
  locked: 'too_many_attempts',
  dormant: 'dormant_account',
  withdrawn: 'withdrawal_pending',
};

const delay = (ms = 400) => new Promise<void>((r) => setTimeout(r, ms));

/**
 * 목업 캡차 — 기본 프로바이더인 **산술**(D-091)을 흉내 낸다. 의존성 0으로 화면에서 실제로
 * 풀어 볼 수 있는 유일한 종류다(이미지는 서버 렌더, Turnstile 은 위젯이 필요하다).
 * 발급한 정답을 들고 있다가 채점한다 — 아무 값이나 받으면 캡차 화면을 검증할 수 없다.
 */
const issued = new Map<string, number>();

function issueChallenge(): CaptchaChallenge {
  const a = 1 + Math.floor(Math.random() * 9);
  const b = 1 + Math.floor(Math.random() * 9);
  const id = `c${Date.now()}${Math.floor(Math.random() * 1000)}`;
  issued.set(id, a + b);
  return { id, kind: 'arithmetic', question: `${a} + ${b}`, image_url: null, site_key: null };
}

function graded(captcha: LoginInput['captcha']): boolean {
  if (!captcha) return false;
  const expected = issued.get(captcha.id);
  // 1회용 — 맞든 틀리든 태운다(같은 답을 재사용하지 못하게).
  issued.delete(captcha.id);
  return expected != null && Number(captcha.answer.trim()) === expected;
}

function session(name: string): AuthSession {
  return {
    access_token: 'mock-access-token',
    refresh_token: 'mock-refresh-token',
    token_type: 'Bearer',
    expires_in: 3600,
    scopes: ['chat:read', 'chat:write'],
    user: { ...ME, name },
  };
}

const mockClient: AuthClient = {
  async login({ loginId, captcha }) {
    await delay();
    const code = MOCK_TRIGGERS[loginId.trim().toLowerCase()];
    if (code === 'captcha_required') {
      // 맞히면 통과, 틀리거나 처음이면 **새 문제**를 준다 — 같은 문제를 다시 주면
      // 화면에서 틀린 답을 고쳤는지 알 수 없다.
      if (graded(captcha)) return session(ME.name);
      throw new AuthError(code, { challenge: issueChallenge() });
    }
    if (code === 'withdrawal_pending') {
      const purgeAt = new Date(Date.now() + 5 * 86_400_000).toISOString();
      throw new AuthError(code, { pending: { purge_at: purgeAt } });
    }
    if (code) throw new AuthError(code);
    return session(ME.name);
  },

  async loginWithSocial(_provider) {
    await delay(600);
    return session(ME.name);
  },

  async restoreWithdrawal(_loginId, _password) {
    await delay();
    return session(ME.name);
  },

  async withdrawalOptions() {
    await delay(200);
    return { has_password: true, social_providers: ['kakao'] as SocialProvider[], grace_days: 7 };
  },

  async deleteAccount(proof) {
    await delay(500);
    if (proof.kind === 'password' && proof.password.trim().length === 0) {
      throw new AuthError('invalid_credentials');
    }
    const graceDays = 7;
    return { purge_at: new Date(Date.now() + graceDays * 86_400_000).toISOString() };
  },
};

/** 서버가 아는 코드는 `AuthError` 로, 그 밖(네트워크 등)은 화면이 이미 구분해 처리한다. */
const KNOWN_CODES = new Set<AuthErrorCode>([
  'invalid_credentials',
  'captcha_required',
  'too_many_attempts',
  'dormant_account',
  'client_not_first_party',
  'client_disabled',
  'provider_disabled',
  'provider_unavailable',
  'invalid_social_token',
  'social_email_taken',
  'withdrawal_pending',
]);

/**
 * `captcha_required`/`withdrawal_pending` 은 `challenge`/`pending` 이 함께 와야 뜻이 서므로
 * 각 메서드가 직접 처리한다(위 `login`) — 여기서는 그 밖의 알려진 코드만 옮긴다.
 */
function toAuthError(e: unknown): unknown {
  if (!(e instanceof ApiClientError)) return e;
  if (KNOWN_CODES.has(e.code as AuthErrorCode)) return new AuthError(e.code as AuthErrorCode);
  return e;
}

/**
 * 로그인 요청에 실을 기기·언어 필드 (§12-2, D-172) — 웹에서는 `device_id`가 빈 문자열이라
 * 아예 안 싣는다(서버가 그 경우 기기 등록을 건너뛴다, 굳이 빈 값을 보낼 이유가 없다).
 */
async function deviceFields(): Promise<{ device?: object; lang: string }> {
  const deviceId = await getOrCreateDeviceId();
  const lang = useSessionStore.getState().lang;
  if (!deviceId) return { lang };
  return { device: { device_id: deviceId, ...currentDeviceMeta() }, lang };
}

const realClient: AuthClient = {
  async login({ loginId, password, captcha }) {
    try {
      return await apiFetch<AuthSession>('/auth/login', {
        method: 'POST',
        auth: false,
        body: {
          client_id: CLIENT_ID,
          login_id: loginId,
          password,
          captcha: captcha ? { id: captcha.id, answer: captcha.answer } : undefined,
          ...(await deviceFields()),
        },
      });
    } catch (e) {
      if (e instanceof ApiClientError && e.code === 'captcha_required') {
        throw new AuthError('captcha_required', { challenge: e.extra('challenge') as CaptchaChallenge });
      }
      if (e instanceof ApiClientError && e.code === 'withdrawal_pending') {
        throw new AuthError('withdrawal_pending', { pending: e.extra('pending') as WithdrawalPending });
      }
      throw toAuthError(e);
    }
  },

  async loginWithSocial(_provider) {
    // 카카오·네이버·구글·Apple 실연동(브라우저/네이티브 시트 왕복)은 아직 없다 — 자격증명이
    // 없어 API 구현이 불가능한 현재 단계에서는 건너뛴다. 서버가 "이 사이트에 그 제공자가
    // 설정되지 않았다"고 답할 때와 같은 코드라 화면 문구가 이미 자연스럽다.
    throw new AuthError('provider_unavailable');
  },

  async restoreWithdrawal(loginId, password) {
    try {
      return await apiFetch<AuthSession>('/auth/restore', {
        method: 'POST',
        auth: false,
        body: { client_id: CLIENT_ID, login_id: loginId, password, ...(await deviceFields()) },
      });
    } catch (e) {
      throw toAuthError(e);
    }
  },

  async withdrawalOptions() {
    // 이 응답은 `{data:...}` 로 감싸지 않는다(핸들러가 그대로 반환) — chat.rs 계열과 다르다.
    return apiFetch<WithdrawalOptions>('/auth/withdrawal-options');
  },

  async deleteAccount(proof: ReauthProof) {
    try {
      return await apiFetch<WithdrawalResult>('/auth/account', {
        method: 'DELETE',
        body:
          proof.kind === 'password'
            ? { kind: 'password', password: proof.password }
            : { kind: 'social' },
      });
    } catch (e) {
      throw toAuthError(e);
    }
  },
};

export const authClient: AuthClient = IS_MOCK ? mockClient : realClient;

/**
 * 회원가입·비밀번호 찾기는 **웹으로 보낸다** (§11-1).
 * 앱에 가입 폼을 두면 약관·본인확인·캡차·이메일 인증을 앱에서 다시 구현해야 하고,
 * 그 순간 두 벌의 가입 정책이 생긴다 — 뼈대에서 가장 피해야 할 갈래다.
 *
 * 출처(도메인)는 `config.WEB_ORIGIN` — 코드가 아니라 `.env` 가 정한다 (D-184).
 */
export const WEB_LINKS = {
  signup: '/register',
  forgotPassword: '/password/forgot',
} as const;
