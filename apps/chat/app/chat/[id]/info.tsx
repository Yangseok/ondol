/**
 * 대화 정보 — 참여자 목록 + 초대/내보내기/나가기.
 *
 * 권한 규칙은 **서버가 정본**이다(그룹 방장만 초대·내보내기, 1:1 은 참여자 고정 — D-169).
 * 화면은 그 규칙을 미리 비추기만 한다: 할 수 없는 일은 버튼을 감추고 이유를 적는다.
 * 감췄다고 안전해지는 것은 아니므로, 서버가 거절하면 그 응답이 최종이다.
 */
import { useState } from 'react';
import { FlatList, Pressable, View } from 'react-native';
import { Ionicons } from '@expo/vector-icons';
import * as Clipboard from 'expo-clipboard';
import * as ImagePicker from 'expo-image-picker';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { Avatar, Body, Button, ConfirmSheet, Divider, ErrorBanner, Field, Muted, Screen, Title } from '../../../src/ui';
import {
  displayAvatar,
  displayTitle,
  useChatPolicy,
  useConversation,
  useInvite,
  useRemoveParticipant,
  useUpdateConversation,
  useUpdateConversationAvatar,
  useUserSearch,
} from '../../../src/hooks/chat';
import {
  INVITE_DEFAULT_TTL_DAYS,
  effectiveRetentionDays,
  inviteUsable,
  type FriendRequestOutcome,
} from '../../../src/data/rules';
import { useCreateInvite, useInvites, useRevokeInvite } from '../../../src/hooks/invites';
import { useRequestFriend } from '../../../src/hooks/friends';
import { useSessionStore } from '../../../src/stores/session';
import { useT } from '../../../src/i18n';
import type { MessageKey } from '../../../src/i18n';

/**
 * 친구 요청 결과 → 문구 키 (§16-3-C, D-223) — `friends/add.tsx` 와 같은 맵. 상태를
 * 미리 조회해 버튼을 가리지 않는다 — **눌러 보면 서버가 결과를 알려준다**는 같은 패턴을
 * 그대로 잇는다(요청/이미 친구/차단됨 전부 오류가 아니라 안내다).
 */
const FRIEND_RESULT_KEYS: Record<FriendRequestOutcome, MessageKey> = {
  requested: 'add_friend.result.requested',
  accepted: 'add_friend.result.accepted',
  already_friends: 'add_friend.result.already_friends',
  self: 'add_friend.result.self',
  blocked: 'add_friend.result.blocked',
  limit_reached: 'add_friend.result.limit_reached',
  rejected_recently: 'add_friend.result.rejected_recently',
};

export default function ConversationInfoScreen() {
  const t = useT();
  const router = useRouter();
  const me = useSessionStore((s) => s.user?.id ?? 0);
  const insets = useSafeAreaInsets();
  const { id } = useLocalSearchParams<{ id: string }>();
  const conversationId = Number(id);

  const { data: detail } = useConversation(conversationId);
  const { data: policy } = useChatPolicy();
  const invite = useInvite(conversationId);
  const remove = useRemoveParticipant(conversationId);
  const [q, setQ] = useState('');
  const { data: candidates } = useUserSearch(q);
  const rename = useUpdateConversation(conversationId);
  const changeAvatar = useUpdateConversationAvatar(conversationId);
  const [avatarError, setAvatarError] = useState<string | null>(null);
  // 방에서 만난 사람과 이어가기 (§16-3-C, D-223) — 이름을 붙이지 않는다(D-219).
  const requestFriend = useRequestFriend();
  const [friendNotice, setFriendNotice] = useState<string | null>(null);
  // 초대 링크 (§11-5) — 방장만 만들고 폐기한다.
  const { data: invites } = useInvites(conversationId);
  const createInvite = useCreateInvite(conversationId);
  const revokeInvite = useRevokeInvite(conversationId);
  const [copied, setCopied] = useState(false);
  const [newTitle, setNewTitle] = useState<string | null>(null);
  const [leaving, setLeaving] = useState(false);

  // 1:1 은 참여자가 고정이라 관리할 것이 없다. 그룹·채널은 방장이 관리한다 (§11-5).
  const isGroup = detail?.kind === 'group' || detail?.kind === 'channel';
  const isOwner = detail?.my_role === 'owner';
  const canManage = isGroup && isOwner;
  const title = detail ? displayTitle(detail, me) : '';
  // 전역·대화별 두 축의 합성은 규칙 함수 하나가 정한다 — 화면이 다시 계산하지 않는다.
  const retentionDays = effectiveRetentionDays(policy?.retention_days ?? 0, detail?.retention_days ?? null);

  // 되돌릴 수 없는 동작이라 확인을 받는다 — 마지막 참여자면 대화 자체가 정리된다.
  // `Alert` 이 아니라 `ConfirmSheet` 인 이유는 D-186: Alert 은 웹에서 아무 일도 하지 않는다.
  async function doLeave() {
    setLeaving(false);
    await remove.mutateAsync(me);
    // '/(tabs)' 는 이제 방 찾기(§13, D-219)로 간다 — 방을 나간 직후엔 남은 내 대화 목록으로
    // 돌아가는 게 맞으므로 그 탭을 직접 지정한다.
    router.replace('/chats');
  }

  /**
   * 그룹 아바타 변경 (2-3 뒤쪽 절반) — 첨부(2-1)와 같은 방식으로 **고른 즉시** 올린다.
   * 미리보기 단계를 두지 않는 이유도 같다: 사진은 고르는 순간 의도가 끝나고, 잘못 골랐으면
   * 다시 누르면 된다(되돌릴 수단이 있으니 단계를 늘리지 않는다).
   */
  async function pickAvatar() {
    const picked = await ImagePicker.launchImageLibraryAsync({ mediaTypes: ['images'], quality: 0.8 });
    if (picked.canceled || !picked.assets.length) return;
    const a = picked.assets[0];
    setAvatarError(null);
    changeAvatar.mutate(
      { uri: a.uri, mime: a.mimeType ?? 'image/jpeg', size: a.fileSize ?? 0 },
      {
        onError: (e) => {
          // 화면엔 일반 문구만 보여주지만(D-184, 임시 문구 금지 원칙과 별개로 사용자에게
          // 서버 내부 사정을 노출하지 않는다), 실제 원인은 Metro 콘솔에 남긴다 — 그래야
          // "다시 시도해 주세요"만 보고는 알 수 없는 원인(네트워크·형식·권한)을 진단할 수 있다.
          console.error('[avatar upload failed]', e);
          setAvatarError(t('info.avatar_upload_failed'));
        },
      },
    );
  }

  return (
    <Screen>
      <Stack.Screen options={{ title: t('room.info') }} />
      <FlatList
        data={detail?.participants ?? []}
        keyExtractor={(p) => String(p.user_id)}
        ItemSeparatorComponent={Divider}
        // 목록 끝의 "나가기"가 홈 인디케이터·곡률 영역에 깔리지 않게 (대화방 입력바와 같은 이유).
        contentContainerStyle={{ paddingBottom: insets.bottom }}
        ListHeaderComponent={
          <View className="gap-2 px-4 py-4">
            {/* 아바타 변경도 방장만 (2-3 뒤쪽 절반). 1:1 은 상대 사진을 그대로 쓰므로
                바꿀 것이 없다(`displayAvatar` 가 이미 그 예외를 안다, D-193). */}
            <View className="items-center py-2">
              <Pressable
                accessibilityRole={canManage ? 'button' : undefined}
                accessibilityLabel={t('info.change_avatar')}
                disabled={!canManage || changeAvatar.isPending}
                onPress={canManage ? pickAvatar : undefined}
                className="relative"
              >
                <Avatar name={title} uri={detail ? displayAvatar(detail, me) : ''} size={72} />
                {canManage ? (
                  <View className="absolute -bottom-1 -right-1 rounded-full border-2 border-white bg-brand p-1.5 dark:border-neutral-900">
                    <Ionicons name="camera" size={14} color="#fff" />
                  </View>
                ) : null}
              </Pressable>
            </View>
            <ErrorBanner message={avatarError} />

            {/* 제목 변경은 방장만 (2-3). 1:1 은 제목 자체가 없다(상대 이름으로 그린다).
                **제목 자체를 누를 수 있게** 한다 — 바꾸고 싶은 것을 누르는 것이 가장 짧은 길이다.
                옆의 연필은 "여기 누를 수 있다"를 보이게 하는 표식이고, 아래 "이름 변경"은
                그 표식을 못 본 사람을 위한 두 번째 길이다(하나만 두면 한쪽은 못 찾는다). */}
            {canManage && newTitle === null ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={t('info.rename')}
                className="flex-row items-center gap-2"
                onPress={() => setNewTitle(detail?.title ?? '')}
              >
                <Title>{title}</Title>
                <Ionicons name="pencil" size={16} color="#2563eb" />
              </Pressable>
            ) : newTitle === null ? (
              <Title>{title}</Title>
            ) : null}
            {canManage ? (
              newTitle === null ? (
                <Pressable accessibilityRole="button" onPress={() => setNewTitle(detail?.title ?? '')}>
                  <Body className="text-sm font-medium text-brand">{t('info.rename')}</Body>
                </Pressable>
              ) : (
                <View className="flex-row items-center gap-2">
                  <Field
                    className="flex-1"
                    autoFocus
                    value={newTitle}
                    onChangeText={setNewTitle}
                    placeholder={t('info.rename_placeholder')}
                  />
                  <Button
                    label={t('info.save')}
                    disabled={rename.isPending}
                    className="px-3 py-2"
                    onPress={() =>
                      rename.mutate({ title: newTitle }, { onSuccess: () => setNewTitle(null) })
                    }
                  />
                </View>
              )
            ) : null}

            {/* 보존 기간 (§11-6) — 대화방 상단 배너와 **같은 값**을 여기서도 적는다.
                배너는 지나가며 읽는 것이고, 이 화면은 "이 대화가 어떤 대화인가"를 확인하러 오는
                곳이다. 무제한일 때도 적는다: 값이 없는 것과 "안 지운다"는 다르다. */}
            <View className="flex-row items-center justify-between rounded-xl bg-neutral-100 px-3 py-2 dark:bg-neutral-800">
              <Muted className="text-xs">{t('info.retention')}</Muted>
              <Body className="text-sm">
                {retentionDays > 0
                  ? t('info.retention_days', { n: retentionDays })
                  : t('info.retention_unlimited')}
              </Body>
            </View>

            {friendNotice ? (
              <View className="rounded-xl bg-neutral-100 px-4 py-3 dark:bg-neutral-800">
                <Body>{friendNotice}</Body>
              </View>
            ) : null}

            <Muted>{t('info.participants')}</Muted>
          </View>
        }
        renderItem={({ item }) => (
          <View className="flex-row items-center gap-3 px-4 py-3">
            <Avatar name={item.name} uri={item.avatar} size={36} />
            <Body className="flex-1">{item.name}</Body>
            <Muted>{item.role === 'owner' ? t('info.owner') : t('info.member')}</Muted>
            {/* 방에서 만난 사람과 이어가기(§16-3-C) — 방장 여부와 무관하게 누구나 누를 수
                있다(내보내기와 달리 관리 권한이 아니라 "나와 이 사람" 사이의 일이다).
                상태를 미리 조회하지 않는다 — 눌러 보면 서버가 결과(이미 친구/차단됨 등)를
                안내로 알려준다(friends/add.tsx 와 같은 패턴). */}
            {item.user_id !== me ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={t('info.add_person')}
                disabled={requestFriend.isPending}
                onPress={() => {
                  setFriendNotice(null);
                  requestFriend.mutate(item.user_id, {
                    onSuccess: (outcome) =>
                      setFriendNotice(t(FRIEND_RESULT_KEYS[outcome], { name: item.name })),
                  });
                }}
                className="rounded-lg bg-neutral-100 p-1.5 dark:bg-neutral-800"
              >
                <Ionicons name="person-add-outline" size={16} color="#2563eb" />
              </Pressable>
            ) : null}
            {canManage && item.user_id !== me ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={t('info.remove')}
                onPress={() => remove.mutate(item.user_id)}
                className="rounded-lg bg-red-50 px-3 py-1 dark:bg-red-950"
              >
                <Body className="text-sm text-red-600 dark:text-red-400">{t('info.remove')}</Body>
              </Pressable>
            ) : null}
          </View>
        )}
        ListFooterComponent={
          <View className="gap-3 px-4 py-6">
            {canManage ? (
              <>
                <Muted>{t('info.invite')}</Muted>
                <Field value={q} onChangeText={setQ} placeholder={t('new.search_placeholder')} />
                {(candidates ?? [])
                  .filter((u) => !detail?.participants.some((p) => p.user_id === u.id))
                  .map((u) => (
                    <Pressable
                      key={u.id}
                      accessibilityRole="button"
                      className="flex-row items-center gap-3 py-2"
                      onPress={() => {
                        invite.mutate([u.id]);
                        setQ('');
                      }}
                    >
                      <Avatar name={u.name} uri={u.avatar} size={32} />
                      <Body className="flex-1">{u.name}</Body>
                      <Muted>+</Muted>
                    </Pressable>
                  ))}
              </>
            ) : (
              <Muted>{isGroup ? t('info.owner_only') : t('info.direct_fixed')}</Muted>
            )}
            {/* 초대 링크 — 아이디를 모르는 사람을 앱 밖에서 데려오는 유일한 길 (§11-5).
                1:1 은 참여자가 고정이라 링크가 없다. */}
            {canManage ? (
              <View className="gap-2 pt-2">
                <Muted>{t('invite.section')}</Muted>
                {(invites ?? []).map((invite) => {
                  const usable = inviteUsable(invite, new Date());
                  return (
                    <View key={invite.code} className="gap-1 rounded-xl bg-neutral-100 p-3 dark:bg-neutral-800">
                      <Body className={`text-sm ${usable ? '' : 'line-through opacity-50'}`} numberOfLines={1}>
                        {invite.url}
                      </Body>
                      <View className="flex-row items-center gap-3">
                        <Muted className="flex-1 text-xs">
                          {invite.revoked_at
                            ? t('invite.revoked')
                            : `${t('invite.expires', { date: shortDate(invite.expires_at) })} · ${
                                invite.max_uses == null
                                  ? t('invite.uses_unlimited', { used: invite.used_count })
                                  : t('invite.uses', { used: invite.used_count, max: invite.max_uses })
                              }`}
                        </Muted>
                        {usable ? (
                          <>
                            <Pressable
                              accessibilityRole="button"
                              onPress={async () => {
                                await Clipboard.setStringAsync(invite.url);
                                setCopied(true);
                              }}
                            >
                              <Body className="text-sm font-medium text-brand">{t('invite.copy')}</Body>
                            </Pressable>
                            <Pressable accessibilityRole="button" onPress={() => revokeInvite.mutate(invite.code)}>
                              <Body className="text-sm font-medium text-red-600 dark:text-red-400">
                                {t('invite.revoke')}
                              </Body>
                            </Pressable>
                          </>
                        ) : null}
                      </View>
                    </View>
                  );
                })}
                {(invites ?? []).length === 0 ? <Muted className="text-xs">{t('invite.empty')}</Muted> : null}
                {copied ? <Muted className="text-xs">{t('invite.copied')}</Muted> : null}
                <Button
                  label={t('invite.create')}
                  variant="ghost"
                  disabled={createInvite.isPending}
                  onPress={() => {
                    setCopied(false);
                    createInvite.mutate({ ttlDays: INVITE_DEFAULT_TTL_DAYS, maxUses: null });
                  }}
                />
                {/* 만료가 있다는 사실을 만들기 전에 알린다 — 무기한이라고 기대하면 안 된다. */}
                <Muted className="text-xs">{t('invite.ttl_note')}</Muted>
              </View>
            ) : null}

            <Button label={t('info.leave')} variant="danger" onPress={() => setLeaving(true)} />
          </View>
        }
      />

      <ConfirmSheet
        visible={leaving}
        title={t('info.leave')}
        message={t('info.leave_confirm')}
        confirmLabel={t('info.leave')}
        cancelLabel={t('common.cancel')}
        destructive
        onConfirm={doLeave}
        onCancel={() => setLeaving(false)}
      />
    </Screen>
  );
}

/** 링크 만료일 — 짧게(연도는 생략하지 않는다: 1년짜리 링크가 생길 수도 있다). */
function shortDate(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}. ${d.getMonth() + 1}. ${d.getDate()}.`;
}
