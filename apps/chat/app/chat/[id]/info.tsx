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
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { Avatar, Body, Button, ConfirmSheet, Divider, Field, Muted, Screen, Title } from '../../../src/ui';
import {
  displayTitle,
  useConversation,
  useInvite,
  useRemoveParticipant,
  useUpdateConversation,
  useUserSearch,
} from '../../../src/hooks/chat';
import { useSessionStore } from '../../../src/stores/session';
import { useT } from '../../../src/i18n';

export default function ConversationInfoScreen() {
  const t = useT();
  const router = useRouter();
  const me = useSessionStore((s) => s.user?.id ?? 0);
  const insets = useSafeAreaInsets();
  const { id } = useLocalSearchParams<{ id: string }>();
  const conversationId = Number(id);

  const { data: detail } = useConversation(conversationId);
  const invite = useInvite(conversationId);
  const remove = useRemoveParticipant(conversationId);
  const [q, setQ] = useState('');
  const { data: candidates } = useUserSearch(q);
  const rename = useUpdateConversation(conversationId);
  const [newTitle, setNewTitle] = useState<string | null>(null);
  const [leaving, setLeaving] = useState(false);

  const isGroup = detail?.kind === 'group';
  const isOwner = detail?.my_role === 'owner';
  const canManage = isGroup && isOwner;
  const title = detail ? displayTitle(detail, me) : '';

  // 되돌릴 수 없는 동작이라 확인을 받는다 — 마지막 참여자면 대화 자체가 정리된다.
  // `Alert` 이 아니라 `ConfirmSheet` 인 이유는 D-186: Alert 은 웹에서 아무 일도 하지 않는다.
  async function doLeave() {
    setLeaving(false);
    await remove.mutateAsync(me);
    router.replace('/(tabs)');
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
                      rename.mutate(newTitle, { onSuccess: () => setNewTitle(null) })
                    }
                  />
                </View>
              )
            ) : null}
            <Muted>{t('info.participants')}</Muted>
          </View>
        }
        renderItem={({ item }) => (
          <View className="flex-row items-center gap-3 px-4 py-3">
            <Avatar name={item.name} size={36} />
            <Body className="flex-1">{item.name}</Body>
            <Muted>{item.role === 'owner' ? t('info.owner') : t('info.member')}</Muted>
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
                      <Avatar name={u.name} size={32} />
                      <Body className="flex-1">{u.name}</Body>
                      <Muted>+</Muted>
                    </Pressable>
                  ))}
              </>
            ) : (
              <Muted>{isGroup ? t('info.owner_only') : t('info.direct_fixed')}</Muted>
            )}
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
