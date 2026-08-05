/**
 * 방 찾기 (§13, D-219) — 목록에서 검색해 **누구나 들어올 수 있는 방**. 첫 탭이다.
 *
 * 초대라는 행위 자체가 없다: 방장이 아이디를 알아야 부를 수 있는 그룹과 달리, 공개 방은
 * 찾아오게 둔다. `read_only` 인 방은 방장만 쓰므로 사실상 **방송 채널**이 된다.
 *
 * §11-5 의 "채널 찾기"를 그대로 승격한 화면이다(내용은 아직 안 바뀜 — 정원·비밀방은
 * Phase 16-3 A/B2에서 뒤따른다). 참여자 상한(100, D-169)을 적용하지 않는 유일한 대화
 * 종류다 — 대신 참여 레이트리밋으로 막는다.
 */
import { useState } from 'react';
import { FlatList, View } from 'react-native';
import { useRouter } from 'expo-router';
import { Ionicons } from '@expo/vector-icons';

import { Avatar, Body, Button, Divider, Field, Muted, Screen } from '../../src/ui';
import { useChannels, useJoinChannel } from '../../src/hooks/invites';
import { useT } from '../../src/i18n';

export default function ChannelsScreen() {
  const t = useT();
  const router = useRouter();
  const [q, setQ] = useState('');
  const { data, isLoading } = useChannels(q);
  const join = useJoinChannel();

  return (
    <Screen>
      <View className="px-4 py-3">
        <Field
          placeholder={t('channels.search_placeholder')}
          autoCapitalize="none"
          autoCorrect={false}
          value={q}
          onChangeText={setQ}
        />
      </View>

      <FlatList
        data={data ?? []}
        keyExtractor={(c) => String(c.id)}
        renderItem={({ item }) => (
          <View className="flex-row items-center gap-3 px-4 py-3">
            <Avatar name={item.title} uri={item.avatar} />
            <View className="flex-1">
              <View className="flex-row items-center gap-1.5">
                <Body className="font-semibold" numberOfLines={1}>
                  {item.title}
                </Body>
                {/* 공지 채널은 들어가기 전에 알린다 — 못 쓰는 곳인 줄 모르고 들어가면 안 된다. */}
                {item.read_only ? <Ionicons name="megaphone-outline" size={13} color="#9ca3af" /> : null}
              </View>
              <Muted className="text-xs">
                {t('channels.members', { n: item.participant_count })}
                {item.read_only ? ` · ${t('channels.read_only')}` : ''}
              </Muted>
            </View>
            {/* 이미 참여 중이면 "열기" — 같은 버튼이 다른 일을 하지 않게 문구를 가른다. */}
            <Button
              label={item.joined ? t('channels.open') : t('channels.join')}
              variant={item.joined ? 'ghost' : 'primary'}
              disabled={join.isPending}
              className="px-3 py-2"
              onPress={() => {
                if (item.joined) {
                  router.push(`/chat/${item.id}`);
                  return;
                }
                join.mutate(item.id, { onSuccess: () => router.push(`/chat/${item.id}`) });
              }}
            />
          </View>
        )}
        ItemSeparatorComponent={Divider}
        ListEmptyComponent={
          <View className="p-6">
            <Muted>{isLoading ? t('list.loading') : t('channels.empty')}</Muted>
          </View>
        }
      />
    </Screen>
  );
}
