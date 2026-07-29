/**
 * 친구 추가 (§11-2) — 아이디/닉네임 검색 → 요청.
 *
 * 결과를 **오류가 아니라 안내로** 보여준다: 교차 요청으로 즉시 친구가 되거나, 이미 친구이거나,
 * 거절 유예 중이거나 — 전부 규칙이 정한 정상 흐름이다. 빨간 배너로 띄우면 사용자는
 * 자기가 뭘 잘못했다고 읽는다.
 *
 * 판정은 `data/rules.ts` 의 `friendRequestOutcome` 하나이고, 목업도 그것을 부른다 —
 * 서버가 붙어도 같은 코드가 돌아온다 (§11-0 방어 3).
 */
import { useState } from 'react';
import { FlatList, View } from 'react-native';

import type { UserSummary } from '../../src/api/types';
import { Avatar, Body, Button, Divider, Field, Muted, Screen } from '../../src/ui';
import { useRequestFriend } from '../../src/hooks/friends';
import { useUserSearch } from '../../src/hooks/chat';
import { useT } from '../../src/i18n';
import type { MessageKey } from '../../src/i18n';
import type { FriendRequestOutcome } from '../../src/data/rules';

/** 결과 코드 → 문구 키. 코드가 늘면 여기서 컴파일이 깨진다. */
const RESULT_KEYS: Record<FriendRequestOutcome, MessageKey> = {
  requested: 'add_friend.result.requested',
  accepted: 'add_friend.result.accepted',
  already_friends: 'add_friend.result.already_friends',
  self: 'add_friend.result.self',
  blocked: 'add_friend.result.blocked',
  limit_reached: 'add_friend.result.limit_reached',
  rejected_recently: 'add_friend.result.rejected_recently',
};

export default function AddFriendScreen() {
  const t = useT();
  const [q, setQ] = useState('');
  const [notice, setNotice] = useState<string | null>(null);
  const { data, isFetching } = useUserSearch(q);
  const request = useRequestFriend();

  function send(user: UserSummary) {
    setNotice(null);
    request.mutate(user.id, {
      onSuccess: (outcome) => setNotice(t(RESULT_KEYS[outcome], { name: user.name })),
    });
  }

  return (
    <Screen>
      <View className="gap-1 px-4 py-3">
        <Field
          placeholder={t('add_friend.placeholder')}
          autoCapitalize="none"
          autoCorrect={false}
          autoFocus
          value={q}
          onChangeText={(v) => {
            setQ(v);
            setNotice(null);
          }}
        />
        <Muted>{t('add_friend.hint')}</Muted>
      </View>

      {notice ? (
        <View className="mx-4 mb-2 rounded-xl bg-neutral-100 px-4 py-3 dark:bg-neutral-800">
          <Body>{notice}</Body>
        </View>
      ) : null}

      <FlatList
        data={data ?? []}
        keyExtractor={(u) => String(u.id)}
        renderItem={({ item }) => (
          <View className="flex-row items-center gap-3 px-4 py-3">
            <Avatar name={item.name} uri={item.avatar} />
            <Body className="flex-1 font-semibold" numberOfLines={1}>
              {item.name}
            </Body>
            <Button
              label={t('add_friend.send')}
              disabled={request.isPending}
              onPress={() => send(item)}
              className="px-3 py-2"
            />
          </View>
        )}
        ItemSeparatorComponent={Divider}
        ListEmptyComponent={
          q.trim() && !isFetching ? (
            <View className="p-6">
              <Muted>{t('friends.no_match')}</Muted>
            </View>
          ) : null
        }
      />
    </Screen>
  );
}
