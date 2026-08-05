/**
 * 서버 상태 훅 (React Query) — 대화·메시지의 소유자는 이 캐시다 (D-137 §6 상태 원칙).
 *
 * 데이터 출처는 `chatClient` 한 곳뿐이라, 목업 → 실제 API 전환 시 이 파일은 바뀌지 않는다.
 */
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import { chatClient } from '../data/chatClient';
import { ApiClientError } from '../data/httpClient';
import { useOfflineQueue } from '../stores/offlineQueue';
import { useInvalidate } from './invalidate';
import type { ConversationCard, ConversationSettingsPatch, ConversationUpdatePatch, Message } from '../api/types';

export const keys = {
  policy: ['chatPolicy'] as const,
  conversations: ['conversations'] as const,
  conversation: (id: number) => ['conversation', id] as const,
  messages: (id: number) => ['messages', id] as const,
  unread: ['unread'] as const,
  userSearch: (q: string) => ['userSearch', q] as const,
};

/** 한 번에 불러오는 메시지 수 — 서버 기본값과 맞춘다. */
export const PAGE_SIZE = 30;

/**
 * 전역 채팅 정책 (§11-6) — 관리자가 바꿀 때까지 변하지 않으므로 길게 재사용한다.
 *
 * `staleTime: Infinity` 는 "다시 묻지 않는다"가 아니라 "스스로 낡았다고 여기지 않는다"다 —
 * 대화방에 들어갈 때마다 같은 값을 다시 받아 오면 그만큼 첫 화면이 늦는다.
 */
export function useChatPolicy() {
  return useQuery({
    queryKey: keys.policy,
    queryFn: () => chatClient.policy(),
    staleTime: Infinity,
  });
}

export function useConversations() {
  return useQuery({ queryKey: keys.conversations, queryFn: () => chatClient.listConversations() });
}

export function useConversation(id: number) {
  return useQuery({ queryKey: keys.conversation(id), queryFn: () => chatClient.conversation(id) });
}

export function useUnreadTotal() {
  return useQuery({ queryKey: keys.unread, queryFn: () => chatClient.unreadTotal() });
}

/**
 * 메시지 목록 — 서버는 최신순으로 주지만 화면은 **오래된 것이 위**라서 뒤집어 둔다.
 * 커서(`next_before`)는 화면이 들고 있다가 "이전 더 보기"에서 넘긴다.
 */
export function useMessages(id: number) {
  return useQuery({
    queryKey: keys.messages(id),
    queryFn: async () => {
      const newestFirst = await chatClient.messages(id, null, PAGE_SIZE);
      return [...newestFirst].reverse();
    },
  });
}

export function useLoadOlderMessages(id: number) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (before: number) => {
      const older = await chatClient.messages(id, before, PAGE_SIZE);
      return [...older].reverse();
    },
    onSuccess: (older) => {
      if (!older.length) return;
      qc.setQueryData<Message[]>(keys.messages(id), (prev) => [...older, ...(prev ?? [])]);
    },
  });
}

/**
 * 낙관적 전송 — 보낸 즉시 화면에 올린다. 실패하면 **서버가 답했는지**로 갈린다(2-8):
 * 서버가 거부했으면(레이트리밋·읽기전용 등 `ApiClientError`) 되돌린다 — 재시도해도 같은
 * 답이 반복될 뿐이다. 네트워크 자체가 끊겨 응답을 못 받았으면 **오프라인 전송 큐**에
 * 남겨 화면에 그대로 두고, 사용자가 눌러서 재시도할 수 있게 한다.
 *
 * 재시도는 `content`(변수)를 다시 부르는 게 아니라 **저장해 둔 `client_message_id`를
 * 그대로 재사용**해야 한다 — 그래야 실제로는 도착했는데 응답만 유실된 경우에도 서버가
 * 같은 메시지를 돌려준다(D-148 선점).
 *
 * 임시 메시지는 **음수 id** 로 구분한다(서버 id 와 절대 겹치지 않는다).
 */
export function useSendMessage(id: number) {
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  const markFailed = useOfflineQueue((s) => s.markFailed);
  const clearFailed = useOfflineQueue((s) => s.clearFailed);
  return useMutation({
    mutationFn: (vars: { content: string; clientMessageId: string }) =>
      chatClient.send(id, vars.content, vars.clientMessageId),
    onMutate: async (vars) => {
      await qc.cancelQueries({ queryKey: keys.messages(id) });
      const previous = qc.getQueryData<Message[]>(keys.messages(id)) ?? [];
      // 재시도라면 이 client_message_id 를 가진 낙관적 자리가 이미 있다 — 새로 만들지 않고
      // 그 자리를 그대로 쓴다(실패 표시만 잠깐 걷어 "전송 중"으로 되돌아간다).
      const existing = previous.find((m) => m.client_message_id === vars.clientMessageId);
      if (existing) {
        clearFailed(vars.clientMessageId);
        return { previous, optimisticId: existing.id };
      }
      const optimistic: Message = {
        id: -Date.now(),
        conversation_id: id,
        sender_id: null,
        sender_name: '',
        sender_avatar: '',
        content: vars.content.trim(),
        created_at: new Date().toISOString(),
        deleted_at: null,
        deleted_by: null,
        attachments: [],
        client_message_id: vars.clientMessageId,
      };
      qc.setQueryData<Message[]>(keys.messages(id), [...previous, optimistic]);
      return { previous, optimisticId: optimistic.id };
    },
    onError: (err, vars, ctx) => {
      if (err instanceof ApiClientError) {
        // 서버가 거부했다 — 오프라인이 아니다. 되돌린다(기존 동작).
        if (ctx) qc.setQueryData<Message[]>(keys.messages(id), ctx.previous);
        return;
      }
      // 네트워크 실패 — 낙관적 자리는 화면에 남기고, 재전송 대상으로 표시만 해 둔다.
      markFailed(vars.clientMessageId, { conversationId: id, content: vars.content });
    },
    onSuccess: (saved, vars, ctx) => {
      clearFailed(vars.clientMessageId);
      // 실시간 이벤트(`useChatRealtime`)가 REST 응답보다 먼저 도착하면, 그쪽이 이미 실제 id로
      // 한 줄을 끼워 넣어 뒀을 수 있다 — 서버가 소켓 발행을 HTTP 응답보다 먼저 하기 때문에
      // 순서가 뒤집힐 수 있다(§16-2 실시간 팬아웃). 그 경우 낙관적 자리를 그냥 지우면 되고,
      // 아직 안 왔으면(보통 경로) 낙관적 자리를 실제 메시지로 바꿔치기한다 — 어느 쪽이든
      // **결과에 같은 id가 두 번 남으면 안 된다**(FlatList 중복 key 경고+행 두 줄).
      qc.setQueryData<Message[]>(keys.messages(id), (prev) => {
        const withoutOptimistic = (prev ?? []).filter((m) => m.id !== ctx?.optimisticId);
        if (withoutOptimistic.some((m) => m.id === saved.id)) return withoutOptimistic;
        return [...withoutOptimistic, saved];
      });
      invalidate(keys.conversations);
    },
  });
}

export function useMarkRead(id: number) {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (upToMessageId: number) => chatClient.markRead(id, upToMessageId),
    // 목록 배지와 전체 배지가 함께 줄어야 한다.
    onSuccess: () => invalidate(keys.conversations, keys.unread, keys.conversation(id)),
  });
}

export function useUserSearch(q: string) {
  return useQuery({
    queryKey: keys.userSearch(q),
    queryFn: () => chatClient.searchUsers(q),
    // 검색어가 없으면 서버도 빈 결과를 준다 — 요청 자체를 아낀다.
    enabled: q.trim().length > 0,
  });
}

export function useCreateConversation() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (input: { kind: 'direct' | 'group'; title: string; participantIds: number[] }) =>
      chatClient.createConversation(input.kind, input.title, input.participantIds),
    onSuccess: () => invalidate(keys.conversations),
  });
}

export function useInvite(id: number) {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (userIds: number[]) => chatClient.invite(id, userIds),
    onSuccess: () => invalidate(keys.conversation(id), keys.conversations),
  });
}

export function useRemoveParticipant(id: number) {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (userId: number) => chatClient.removeParticipant(id, userId),
    onSuccess: () => invalidate(keys.conversation(id), keys.conversations),
  });
}

/**
 * 화면 제목 — **1:1 만 예외**다.
 *
 * direct 는 서버가 제목을 빈 문자열로 주므로 상대 이름으로 대신 그린다.
 * 그 외(group·channel)는 자기 이름을 갖는다 — `kind === 'group'` 만 보면 채널이 1:1 로 취급되어
 * **방장 이름이 채널 제목 자리에 나온다**(실제로 그랬다).
 */
export function displayTitle(
  c: { kind: string; title: string; participants: { user_id: number; name: string }[] },
  me: number,
): string {
  if (c.kind !== 'direct') return c.title || c.participants.map((p) => p.name).join(', ');
  const peer = c.participants.find((p) => p.user_id !== me);
  return peer?.name ?? '';
}

/**
 * 목록·헤더에 그릴 아바타 (§11-4 2-9) — **`displayTitle` 과 같은 규칙을 따라야 한다.**
 *
 * 1:1 은 대화 자신의 아바타가 없다(서버가 빈 문자열을 준다). 제목만 상대 이름으로 바꾸고
 * 아바타는 대화 것을 쓰면, **이름은 상대인데 사진은 비어 있는 줄**이 된다 — 둘이 어긋난다.
 * 그래서 두 함수를 나란히 두고 같은 예외(`kind !== 'direct'`)를 쓴다.
 */
export function displayAvatar(
  c: { kind: string; avatar: string; participants: { user_id: number; avatar: string }[] },
  me: number,
): string {
  if (c.kind !== 'direct') return c.avatar;
  return c.participants.find((p) => p.user_id !== me)?.avatar ?? '';
}

/** 목록에서 쓰는 미리보기 — 마지막 메시지가 없으면 빈 값을 준다(문구는 화면이 고른다). */
export function previewOf(card: ConversationCard): string {
  return card.last_message?.content ?? '';
}

// ── §11-4 대화방 기능 ─────────────────────────────────────────────────────────

/**
 * 첨부를 달아 보낸다 (2-1). 업로드와 전송이 **두 단계**라 낙관적 갱신을 하지 않는다 —
 * 업로드가 끝나야 무엇을 보냈는지 알 수 있고, 그 전에 말풍선을 그리면 되돌릴 것이 늘어난다.
 */
export function useSendWithAttachments(id: number) {
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: async (input: { content: string; files: { uri: string; mime: string; size: number }[] }) => {
      const uploaded = await Promise.all(
        input.files.map((f) => chatClient.uploadAttachment(id, f.uri, f.mime, f.size)),
      );
      return chatClient.sendWithAttachments(id, input.content, uploaded);
    },
    onSuccess: (saved) => {
      qc.setQueryData<Message[]>(keys.messages(id), (prev) => [...(prev ?? []), saved]);
      invalidate(keys.conversations);
    },
  });
}

/** 소프트 삭제 (2-2) — 서버가 돌려준 행으로 갈아끼운다(본문은 비어서 온다). */
export function useDeleteMessage(id: number) {
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (messageId: number) => chatClient.deleteMessage(messageId),
    onSuccess: (deleted) => {
      qc.setQueryData<Message[]>(keys.messages(id), (prev) =>
        (prev ?? []).map((m) => (m.id === deleted.id ? deleted : m)),
      );
      invalidate(keys.conversations);
    },
  });
}

/** 제목 변경 (2-3) — 방장만. 목록과 상세가 함께 바뀐다. */
export function useUpdateConversation(id: number) {
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (patch: ConversationUpdatePatch) => chatClient.updateConversation(id, patch),
    onSuccess: (_result, patch) => {
      // 결과를 **이미 아는** 변경이라 캐시를 먼저 고쳐 놓는다 — 재조회가 늦거나 실패해도
      // 화면에는 바뀐 값이 보인다. 재조회는 그 위에 서버의 최종값을 덮는다.
      // 보낸 필드만 고친다 — patch 에 없는 키까지 덮어쓰면 안 보낸 값이 지워진다.
      qc.setQueryData<ConversationCard[]>(keys.conversations, (prev) =>
        (prev ?? []).map((c) => {
          if (c.id !== id) return c;
          const next = { ...c };
          if (patch.title !== undefined) next.title = patch.title.trim();
          if (patch.avatar !== undefined) next.avatar = patch.avatar;
          return next;
        }),
      );
      invalidate(keys.conversation(id), keys.conversations);
    },
  });
}

/**
 * 그룹 아바타 변경 (§11-4 2-3 뒤쪽 절반) — 첨부(2-1)와 같은 업로드 경로를 재사용한다.
 * 업로드 → PATCH 두 단계를 한 뮤테이션으로 묶는다 — `useSendWithAttachments` 와 같은 이유로,
 * 업로드가 끝나야 무엇을 바꿨는지 알 수 있다.
 */
export function useUpdateConversationAvatar(id: number) {
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: async (file: { uri: string; mime: string; size: number }) => {
      const uploaded = await chatClient.uploadAttachment(id, file.uri, file.mime, file.size, 'avatar');
      await chatClient.updateConversation(id, { avatar: uploaded.path });
      return uploaded.path;
    },
    onSuccess: (avatar) => {
      qc.setQueryData<ConversationCard[]>(keys.conversations, (prev) =>
        (prev ?? []).map((c) => (c.id === id ? { ...c, avatar } : c)),
      );
      invalidate(keys.conversation(id), keys.conversations);
    },
  });
}

/** 메시지 검색 (2-7) — 검색어가 없으면 요청 자체를 아낀다. */
export function useMessageSearch(q: string, conversationId: number | null) {
  return useQuery({
    queryKey: ['messageSearch', q, conversationId] as const,
    queryFn: () => chatClient.searchMessages(q, conversationId),
    enabled: q.trim().length > 0,
  });
}

/**
 * 대화별 알림·고정·숨김 (2-6).
 *
 * 결과를 **이미 아는** 변경이라 캐시를 먼저 고친다(D-188 과 같은 이유) — 고정/숨김은
 * 목록의 순서와 구성을 바꾸므로, 재조회를 기다리면 눌렀는데 아무 일도 안 일어난 것처럼 보인다.
 */
export function useConversationSettings() {
  const qc = useQueryClient();
  const invalidate = useInvalidate();
  return useMutation({
    // **대상 id 를 인자로 받는다.** 훅 호출 시점에 묶으면, 시트를 닫으면서 호출하는 순간
    // 대상이 이미 null 이 되어 있을 수 있다 — 그러면 없는 대화를 고치려다 조용히 실패한다.
    mutationFn: ({ id, patch }: { id: number; patch: ConversationSettingsPatch }) =>
      chatClient.updateSettings(id, patch),
    onSuccess: (settings, { id }) => {
      qc.setQueryData<ConversationCard[]>(keys.conversations, (prev) =>
        (prev ?? []).map((c) => (c.id === id ? { ...c, my_settings: settings } : c)),
      );
      invalidate(keys.conversations, keys.conversation(id));
    },
  });
}
