/**
 * 실시간 이벤트 → 캐시 (M4/M9, D-209) — `chatSocket` 은 배선만, 반영 규칙은 여기.
 *
 * 어디까지 **끼워 넣고** 어디부터 **다시 묻는가**: 지금 화면에 뜬 메시지 목록에는 새 메시지를
 * 바로 끼워 넣는다(그게 실시간의 요점이다). 그 밖의 파생값(목록 정렬·안읽음·참여자 변화)은
 * 무효화로 처리한다(D-188) — 서버가 무엇을 계산해 줬는지 이벤트 하나로는 다 알 수 없고,
 * 잘못 추측해 보여주는 비용이 재조회 한 번보다 크다.
 */
import { useEffect, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';

import type { ChatEvent, Message } from '../api/types';
import { IS_MOCK } from '../config';
import { connectChatSocket } from '../data/chatSocket';
import { useSessionStore } from '../stores/session';
import { keys } from './chat';
import { friendKeys } from './friends';
import { useInvalidate } from './invalidate';

export function useChatRealtime() {
  const accessToken = useSessionStore((s) => s.accessToken);
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  // 클로저 안에서 최신 invalidate/qc 를 쓰기 위한 ref — 소켓은 accessToken 이 바뀔 때만 새로 연다.
  const handlers = useRef({ qc, invalidate });
  handlers.current = { qc, invalidate };

  useEffect(() => {
    if (IS_MOCK || !accessToken) return;
    const handle = connectChatSocket(accessToken, (event) => onEvent(event, handlers.current));
    return () => handle.close();
  }, [accessToken]);
}

function onEvent(event: ChatEvent, { qc, invalidate }: { qc: ReturnType<typeof useQueryClient>; invalidate: ReturnType<typeof useInvalidate> }) {
  switch (event.type) {
    case 'message': {
      // 그 대화방이 지금 열려 있으면(캐시가 있으면) 바로 끼워 넣는다.
      // 없으면 손대지 않는다 — 안 열어 본 대화의 메시지 캐시를 미리 만들 이유가 없다.
      qc.setQueryData<Message[]>(keys.messages(event.conversation_id), (prev) => {
        if (!prev) return prev;
        if (prev.some((m) => m.id === event.id)) return prev; // 내가 보낸 메시지는 REST 응답으로 이미 들어와 있다.
        return [
          ...prev,
          {
            id: event.id,
            conversation_id: event.conversation_id,
            sender_id: event.sender_id,
            sender_name: event.sender_name,
            sender_avatar: '',
            content: event.content,
            created_at: event.created_at,
            deleted_at: null,
            deleted_by: null,
            attachments: [],
            client_message_id: null,
          },
        ];
      });
      invalidate(keys.conversations, keys.unread);
      break;
    }
    case 'message_deleted':
      invalidate(keys.messages(event.conversation_id), keys.conversations);
      break;
    case 'read':
      invalidate(keys.conversations, keys.unread, keys.conversation(event.conversation_id));
      break;
    case 'participant':
      invalidate(keys.conversation(event.conversation_id), keys.conversations);
      break;
    case 'conversation_updated':
      invalidate(keys.conversation(event.conversation_id), keys.conversations);
      break;
    case 'typing':
      // 어떤 화면도 타이핑 표시를 그리지 않는다 — 쓰지 않는 상태를 미리 만들지 않는다.
      break;
    case 'friend_request':
    case 'friend_accepted':
      // 배지·목록·요청함 전부 같은 접두사 아래 있다 — 새로 뜨거나(요청함) 옮겨야(친구
      // 목록) 할 때 어느 화면이 지금 떠 있는지 몰라도 하나로 다 갱신된다.
      invalidate(friendKeys.all);
      break;
  }
}
