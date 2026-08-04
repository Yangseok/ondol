/**
 * 클라이언트 전용 상태 (D-137 §2 원칙) — **서버 데이터는 여기 두지 않는다**.
 *
 * 대화·메시지는 React Query 캐시가 소유한다. 여기 있는 것은 토큰·현재 사용자·언어처럼
 * 화면 사이를 따라다니는 값뿐이다. 둘을 섞으면 동기화 지옥이 된다.
 */
import { Platform } from 'react-native';
import * as SecureStore from 'expo-secure-store';
import { create } from 'zustand';

import type { AuthSession } from '../api/types';
import type { Lang } from '../i18n';

interface SessionUser {
  id: number;
  name: string;
  avatar: string;
}

interface SessionState {
  user: SessionUser | null;
  /**
   * **expo-secure-store 에 저장한다** — AsyncStorage 에 두면 백업·루팅된 기기에서
   * 평문으로 새어 나간다. `rememberMe=false` 면 애초에 저장하지 않는다("자동 로그인" 끄기).
   */
  accessToken: string | null;
  refreshToken: string | null;
  rememberMe: boolean;
  lang: Lang;
  notificationsEnabled: boolean;
  /** 기동 시 저장된 세션을 복원하는 동안 true — 끝나기 전에는 로그인 화면으로 튕기면 안 된다. */
  hydrated: boolean;
  /**
   * 딥링크 × 인증 게이트(§11-7 M9 잔여, D-216) — 비로그인 상태로 딥링크에 들어와 로그인
   * 화면으로 튕길 때 원래 가려던 경로. **일부러 영속시키지 않는다**(`persist()`가 담는
   * `Persisted`에 없음) — 다음에 앱을 켰을 때 몇 주 전 목적지로 돌아가면 오히려 혼란스럽다.
   */
  pendingRedirect: string | null;
  signIn: (session: AuthSession, rememberMe: boolean) => void;
  signOut: () => void;
  /** httpClient 의 refresh 왕복 전용 — user·rememberMe 는 손대지 않는다. */
  updateTokens: (accessToken: string, refreshToken: string) => void;
  setLang: (lang: Lang) => void;
  setNotifications: (on: boolean) => void;
  setPendingRedirect: (path: string | null) => void;
}

/**
 * SecureStore 는 **웹에서 동작하지 않는다**(네이티브 키체인/키스토어 전용 API). 웹은 항상
 * 메모리뿐이라 새로고침하면 로그아웃된다 — README 의 "Expo Go·웹에서 그대로 돈다"는 화면
 * 확인용 전제이지, 웹에서의 세션 영속을 약속하지 않는다.
 */
const STORE_KEY = 'ondol-chat-session';
const canPersist = Platform.OS !== 'web';

interface Persisted {
  user: SessionUser;
  accessToken: string;
  refreshToken: string;
}

async function persist(state: Persisted | null): Promise<void> {
  if (!canPersist) return;
  try {
    if (state) await SecureStore.setItemAsync(STORE_KEY, JSON.stringify(state));
    else await SecureStore.deleteItemAsync(STORE_KEY);
  } catch {
    // 저장 실패(기기 정책 등)로 로그인 자체를 막지 않는다 — 다음 기동에 다시 로그인하면 된다.
  }
}

export const useSessionStore = create<SessionState>((set, get) => ({
  user: null,
  accessToken: null,
  refreshToken: null,
  rememberMe: true,
  lang: 'ko',
  notificationsEnabled: true,
  hydrated: !canPersist, // 웹은 애초에 복원할 것이 없으니 즉시 "복원 끝"
  pendingRedirect: null,
  signIn: (session, rememberMe) => {
    set({
      user: session.user,
      accessToken: session.access_token,
      refreshToken: session.refresh_token,
      rememberMe,
    });
    void persist(
      rememberMe
        ? { user: session.user, accessToken: session.access_token, refreshToken: session.refresh_token }
        : null,
    );
  },
  signOut: () => {
    set({ user: null, accessToken: null, refreshToken: null });
    void persist(null);
  },
  updateTokens: (accessToken, refreshToken) => {
    set({ accessToken, refreshToken });
    const { user, rememberMe } = get();
    if (user && rememberMe) void persist({ user, accessToken, refreshToken });
  },
  setLang: (lang) => set({ lang }),
  setNotifications: (notificationsEnabled) => set({ notificationsEnabled }),
  setPendingRedirect: (pendingRedirect) => set({ pendingRedirect }),
}));

/**
 * 기동 시 1회 호출(`app/_layout.tsx`) — 저장된 세션이 있으면 복원한다.
 * 손상된 값(구버전 스키마 등)은 지우고 로그인부터 다시 시킨다 — 반쯤 복원된 세션으로
 * 화면에 들어가면 어디서 401 이 뜰지 예측할 수 없다.
 */
export async function hydrateSession(): Promise<void> {
  if (!canPersist) return;
  try {
    const raw = await SecureStore.getItemAsync(STORE_KEY);
    if (raw) {
      const parsed: Persisted = JSON.parse(raw);
      if (parsed.user && parsed.accessToken && parsed.refreshToken) {
        useSessionStore.setState({
          user: parsed.user,
          accessToken: parsed.accessToken,
          refreshToken: parsed.refreshToken,
        });
      }
    }
  } catch {
    await SecureStore.deleteItemAsync(STORE_KEY).catch(() => {});
  } finally {
    useSessionStore.setState({ hydrated: true });
  }
}
