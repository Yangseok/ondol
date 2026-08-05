/**
 * 내 기기 관리 서버 상태 훅 (§12-2, D-172) — `hooks/moderation.ts` 와 같은 규약.
 */
import { useMutation, useQuery } from '@tanstack/react-query';

import { deviceClient } from '../data/deviceClient';
import { useInvalidate } from './invalidate';

const deviceKeys = {
  list: ['devices'] as const,
};

export function useDevices() {
  return useQuery({ queryKey: deviceKeys.list, queryFn: () => deviceClient.list() });
}

export function useRenameDevice() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: ({ deviceId, label }: { deviceId: string; label: string }) =>
      deviceClient.rename(deviceId, label),
    onSuccess: () => invalidate(deviceKeys.list),
  });
}

/** 원격 로그아웃 — **지금 이 기기**를 지우면 다음 요청부터 401 이라 화면이 로그인으로 튕긴다. */
export function useRevokeDevice() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (deviceId: string) => deviceClient.revoke(deviceId),
    onSuccess: () => invalidate(deviceKeys.list),
  });
}
