/**
 * 클라이언트 전용 상태 (D-137 §2 원칙) — **서버 데이터는 여기 두지 않는다**.
 *
 * 대화·메시지는 React Query 캐시가 소유한다. 여기 있는 것은 토큰·현재 사용자·언어처럼
 * 화면 사이를 따라다니는 값뿐이다. 둘을 섞으면 동기화 지옥이 된다.
 */
import { create } from 'zustand';

import type { Lang } from '../i18n';
import { currentUser } from '../data/chatClient';

interface SessionUser {
  id: number;
  name: string;
}

interface SessionState {
  user: SessionUser | null;
  /** 서버 연결 시 expo-secure-store 에 보관할 값 — 목업 단계에서는 비어 있다. */
  accessToken: string | null;
  lang: Lang;
  notificationsEnabled: boolean;
  signIn: () => void;
  signOut: () => void;
  setLang: (lang: Lang) => void;
  setNotifications: (on: boolean) => void;
}

export const useSessionStore = create<SessionState>((set) => ({
  user: null,
  accessToken: null,
  lang: 'ko',
  notificationsEnabled: true,
  // 목업 로그인 — 실제로는 expo-auth-session(PKCE) 왕복 후 토큰을 SecureStore 에 넣는다.
  signIn: () => set({ user: { id: currentUser.id, name: currentUser.name } }),
  signOut: () => set({ user: null, accessToken: null }),
  setLang: (lang) => set({ lang }),
  setNotifications: (notificationsEnabled) => set({ notificationsEnabled }),
}));
