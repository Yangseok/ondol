/**
 * 실시간 연결 (M4/M9, D-209) — `/api/v1/chat/ws`.
 *
 * **웹에서는 연결하지 않는다.** 인증이 `Authorization: Bearer` 헤더뿐인데, 브라우저의
 * `WebSocket` API 는 핸드셰이크에 커스텀 헤더를 실을 방법이 없다(표준의 한계이지 이 앱의
 * 선택이 아니다). React Native 의 `WebSocket` 은 세 번째 인자로 헤더를 받는 **네이티브
 * 전용 확장**이라 iOS/Android 에서는 그대로 된다. 끊기면 지수 백오프로 재연결하고,
 * 그사이 놓친 이벤트는 서버의 계약(`ws_loop` 주석)대로 다음 재조회가 메운다.
 */
import { Platform } from 'react-native';

import { API_BASE } from '../config';
import type { ChatEvent } from '../api/types';

const MAX_BACKOFF_MS = 30_000;

function wsUrl(): string {
  return `${API_BASE.replace(/^http/, 'ws')}/api/v1/chat/ws`;
}

export interface ChatSocketHandle {
  close: () => void;
}

/**
 * 연결을 열고 이벤트마다 `onEvent` 를 부른다. `accessToken` 이 바뀌면(로그인·refresh) 호출자가
 * 다시 불러야 한다 — 이 함수는 한 번의 연결 수명만 관리한다.
 */
export function connectChatSocket(accessToken: string, onEvent: (e: ChatEvent) => void): ChatSocketHandle {
  let closed = false;
  let socket: WebSocket | null = null;
  let attempt = 0;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;

  function scheduleReconnect() {
    if (closed) return;
    const delay = Math.min(1000 * 2 ** attempt, MAX_BACKOFF_MS);
    attempt += 1;
    retryTimer = setTimeout(open, delay);
  }

  function open() {
    if (closed || Platform.OS === 'web') return;
    // RN 전용 3번째 인자 — 표준 WebSocket 타입 선언에는 없어 캐스팅한다.
    const WS = WebSocket as unknown as new (
      url: string,
      protocols: null,
      options: { headers: Record<string, string> },
    ) => WebSocket;
    socket = new WS(wsUrl(), null, { headers: { Authorization: `Bearer ${accessToken}` } });
    socket.onopen = () => {
      attempt = 0; // 정상 연결되면 다음 끊김의 백오프는 처음부터.
    };
    socket.onmessage = (ev) => {
      try {
        onEvent(JSON.parse(String(ev.data)) as ChatEvent);
      } catch {
        // 파싱 실패한 프레임은 버린다 — 한 건 때문에 소켓을 끊을 이유는 없다.
      }
    };
    socket.onclose = scheduleReconnect;
    socket.onerror = () => socket?.close();
  }

  open();

  return {
    close: () => {
      closed = true;
      if (retryTimer) clearTimeout(retryTimer);
      socket?.close();
    },
  };
}
