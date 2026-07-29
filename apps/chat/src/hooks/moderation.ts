/**
 * 신고·차단 서버 상태 훅 (§11-3).
 *
 * 차단은 **여러 화면을 동시에 바꾼다**: 대화방의 말풍선이 접히고, 친구 관계가 끊기고,
 * 차단 목록에 줄이 는다. 그래서 성공 시 친구·대화 캐시까지 함께 무효화한다 —
 * 한 곳만 갱신하면 다른 탭이 옛 답을 들고 있게 된다.
 */
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import type { ReportInput } from '../api/types';
import { moderationClient } from '../data/moderationClient';
import { friendKeys } from './friends';
import { keys as chatKeys } from './chat';

export const moderationKeys = {
  blocks: ['blocks'] as const,
};

export function useBlocks() {
  return useQuery({ queryKey: moderationKeys.blocks, queryFn: () => moderationClient.listBlocks() });
}

/** 차단한 사용자 id 목록 — 말풍선을 접을지 판정하는 `rules.isHiddenByBlock` 의 입력. */
export function useBlockedIds(): number[] {
  const { data } = useBlocks();
  return (data ?? []).map((b) => b.user.id);
}

function useInvalidateAfterBlock() {
  const qc = useQueryClient();
  return () => {
    qc.invalidateQueries({ queryKey: moderationKeys.blocks });
    // 차단은 친구 관계를 해제한다 (§11-3: 차단이 친구보다 세다).
    qc.invalidateQueries({ queryKey: friendKeys.all });
    qc.invalidateQueries({ queryKey: chatKeys.conversations });
  };
}

export function useBlockUser() {
  const invalidate = useInvalidateAfterBlock();
  return useMutation({ mutationFn: (userId: number) => moderationClient.block(userId), onSuccess: invalidate });
}

export function useUnblockUser() {
  const invalidate = useInvalidateAfterBlock();
  return useMutation({ mutationFn: (userId: number) => moderationClient.unblock(userId), onSuccess: invalidate });
}

/** 신고는 캐시를 바꾸지 않는다 — 접수 사실만 돌아오고 처리 결과는 알리지 않는다. */
export function useReport() {
  return useMutation({ mutationFn: (input: ReportInput) => moderationClient.report(input) });
}
