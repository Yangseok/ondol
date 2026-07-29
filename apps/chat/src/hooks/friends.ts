/**
 * 친구 서버 상태 훅 (§11-2) — `hooks/chat.ts` 와 같은 규약(React Query 가 소유자).
 *
 * 변경이 일어나면 **관련된 목록을 함께 무효화**한다: 수락은 요청함에서 빼고 친구 목록에 넣고
 * 배지를 줄인다 — 한 화면만 갱신하면 다른 탭이 옛 답을 들고 있게 된다.
 */
import { useMutation, useQuery } from '@tanstack/react-query';

import type { FriendListFilter } from '../api/types';
import { friendClient } from '../data/friendClient';
import { useInvalidate } from './invalidate';

export const friendKeys = {
  list: (filter: FriendListFilter) => ['friends', filter] as const,
  all: ['friends'] as const,
  pendingCount: ['friends', 'pendingCount'] as const,
};

export function useFriends(filter: FriendListFilter) {
  return useQuery({ queryKey: friendKeys.list(filter), queryFn: () => friendClient.list(filter) });
}

export function usePendingRequestCount() {
  return useQuery({ queryKey: friendKeys.pendingCount, queryFn: () => friendClient.pendingCount() });
}

/** 목록 3종 + 배지를 한 번에 — 어느 동작이든 둘 이상을 바꾼다. */
function useInvalidateFriends() {
  const invalidate = useInvalidate();
  return () => invalidate(friendKeys.all);
}

export function useRequestFriend() {
  const invalidate = useInvalidateFriends();
  return useMutation({
    mutationFn: (userId: number) => friendClient.request(userId),
    onSuccess: invalidate,
  });
}

export function useRespondToRequest() {
  const invalidate = useInvalidateFriends();
  return useMutation({
    mutationFn: ({ userId, accept }: { userId: number; accept: boolean }) =>
      accept ? friendClient.accept(userId) : friendClient.reject(userId),
    onSuccess: invalidate,
  });
}

export function useRemoveFriend() {
  const invalidate = useInvalidateFriends();
  return useMutation({
    mutationFn: (userId: number) => friendClient.remove(userId),
    onSuccess: invalidate,
  });
}
