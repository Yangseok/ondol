/**
 * 계정 훅 (§11-4 2-12) — 탈퇴 화면이 쓰는 것.
 *
 * 삭제가 성공하면 서버가 토큰을 전량 폐기하므로, 앱도 세션을 비워야 한다 —
 * 그러지 않으면 다음 요청이 401 로 튕기며 사용자는 "지웠는데 아직 로그인돼 있다"를 본다.
 */
import { useMutation, useQuery } from '@tanstack/react-query';

import type { ReauthProof } from '../api/types';
import { authClient } from '../data/authClient';

export function useWithdrawalOptions() {
  return useQuery({ queryKey: ['withdrawalOptions'], queryFn: () => authClient.withdrawalOptions() });
}

export function useDeleteAccount() {
  return useMutation({ mutationFn: (proof: ReauthProof) => authClient.deleteAccount(proof) });
}
