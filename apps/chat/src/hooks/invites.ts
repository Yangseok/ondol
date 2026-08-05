/**
 * 초대 링크 · 공개 채널 훅 (§11-5).
 *
 * 참여는 **대화 목록을 바꾼다** — 들어간 대화가 목록에 나타나야 하므로 함께 무효화한다.
 */
import { useMutation, useQuery } from '@tanstack/react-query';

import type { ChannelSort } from '../api/types';
import { channelClient, inviteClient } from '../data/inviteClient';
import { keys as chatKeys } from './chat';
import { useInvalidate } from './invalidate';

export const inviteKeys = {
  list: (conversationId: number) => ['invites', conversationId] as const,
  preview: (code: string) => ['invitePreview', code] as const,
  channels: (q: string, sort: ChannelSort) => ['channels', q, sort] as const,
};

export function useInvites(conversationId: number) {
  return useQuery({
    queryKey: inviteKeys.list(conversationId),
    queryFn: () => inviteClient.list(conversationId),
  });
}

export function useCreateInvite(conversationId: number) {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (input: { ttlDays: number; maxUses: number | null }) =>
      inviteClient.create(conversationId, input.ttlDays, input.maxUses),
    onSuccess: () => invalidate(inviteKeys.list(conversationId)),
  });
}

export function useRevokeInvite(conversationId: number) {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (code: string) => inviteClient.revoke(conversationId, code),
    onSuccess: () => invalidate(inviteKeys.list(conversationId)),
  });
}

export function useInvitePreview(code: string) {
  return useQuery({
    queryKey: inviteKeys.preview(code),
    queryFn: () => inviteClient.preview(code),
    enabled: code.length > 0,
    retry: false,
  });
}

export function useAcceptInvite() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (code: string) => inviteClient.accept(code),
    onSuccess: () => invalidate(chatKeys.conversations),
  });
}

export function useChannels(q: string, sort: ChannelSort) {
  return useQuery({
    queryKey: inviteKeys.channels(q, sort),
    queryFn: () => channelClient.list(q, sort),
  });
}

export function useJoinChannel() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (input: { id: number; password?: string }) =>
      channelClient.join(input.id, input.password),
    onSuccess: (_r, { id }) => invalidate(chatKeys.conversations, chatKeys.conversation(id)),
  });
}

/** 방 만들기(§16-3-A) — 성공하면 방 목록도 무효화한다(방금 만든 방이 바로 보여야 한다). */
export function useCreateRoom() {
  const invalidate = useInvalidate();
  return useMutation({
    mutationFn: (input: { title: string; maxMembers: number | null; password: string | null }) =>
      channelClient.create(input),
    onSuccess: () => invalidate(['channels']),
  });
}
