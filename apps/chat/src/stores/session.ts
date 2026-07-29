/**
 * 클라이언트 전용 상태 (D-137 §2 원칙) — **서버 데이터는 여기 두지 않는다**.
 *
 * 대화·메시지는 React Query 캐시가 소유한다. 여기 있는 것은 토큰·현재 사용자·언어처럼
 * 화면 사이를 따라다니는 값뿐이다. 둘을 섞으면 동기화 지옥이 된다.
 */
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
   * 지금은 메모리에만 있다. **M9 에서 expo-secure-store 로 옮긴다** —
   * 토큰을 AsyncStorage 에 두면 백업·루팅된 기기에서 평문으로 새어 나간다.
   */
  accessToken: string | null;
  refreshToken: string | null;
  /** "자동 로그인" — 끄면 앱을 닫을 때 토큰을 버린다(M9 에서 저장 여부를 이 값으로 가른다) */
  rememberMe: boolean;
  lang: Lang;
  notificationsEnabled: boolean;
  signIn: (session: AuthSession, rememberMe: boolean) => void;
  signOut: () => void;
  setLang: (lang: Lang) => void;
  setNotifications: (on: boolean) => void;
}

export const useSessionStore = create<SessionState>((set) => ({
  user: null,
  accessToken: null,
  refreshToken: null,
  rememberMe: true,
  lang: 'ko',
  notificationsEnabled: true,
  signIn: (session, rememberMe) =>
    set({
      user: session.user,
      accessToken: session.access_token,
      refreshToken: session.refresh_token,
      rememberMe,
    }),
  signOut: () => set({ user: null, accessToken: null, refreshToken: null }),
  setLang: (lang) => set({ lang }),
  setNotifications: (notificationsEnabled) => set({ notificationsEnabled }),
}));
