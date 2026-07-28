/**
 * 대화방 — 말풍선 목록 + 입력바.
 *
 * `react-native-gifted-chat` 대신 뒤집힌 FlatList 로 직접 그린다 (D-170): gifted-chat 은
 * 네이티브 모듈(keyboard-controller)을 끌어와 dev build 가 있어야 도는데, 지금 목적은
 * **Expo Go/웹에서 바로 화면을 보는 것**이다. 말풍선 레이아웃은 이 파일 하나에 있으므로
 * 나중에 gifted-chat 으로 갈아끼워도 다른 화면은 영향받지 않는다.
 *
 * 화면에 들어오면 **마지막 메시지까지 읽음 처리**한다 — 서버가 커서를 뒤로 보내지 않으므로
 * 여러 번 호출해도 안전하다.
 */
import { useEffect, useMemo, useState } from 'react';
import {
  FlatList,
  Keyboard,
  KeyboardAvoidingView,
  Platform,
  Pressable,
  View,
} from 'react-native';
import { Ionicons } from '@expo/vector-icons';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import type { Message } from '../../../src/api/types';
import { Body, Field, Muted, Screen } from '../../../src/ui';
import {
  PAGE_SIZE,
  displayTitle,
  useConversation,
  useLoadOlderMessages,
  useMarkRead,
  useMessages,
  useSendMessage,
} from '../../../src/hooks/chat';
import { dayLabel, isToday, timeStamp } from '../../../src/ui/time';
import { useSessionStore } from '../../../src/stores/session';
import { useT } from '../../../src/i18n';

/** 목록에 끼워 넣는 날짜 구분선 — 메시지와 구분하려고 태그를 붙인다. */
type Row = { kind: 'day'; key: string; iso: string } | { kind: 'message'; key: string; message: Message };

function buildRows(messages: Message[]): Row[] {
  const rows: Row[] = [];
  let lastDay = '';
  for (const m of messages) {
    const day = m.created_at.slice(0, 10);
    if (day !== lastDay) {
      rows.push({ kind: 'day', key: `day-${day}`, iso: m.created_at });
      lastDay = day;
    }
    rows.push({ kind: 'message', key: `m-${m.id}`, message: m });
  }
  return rows;
}

function Bubble({ message, mine, showName }: { message: Message; mine: boolean; showName: boolean }) {
  const lang = useSessionStore((s) => s.lang);
  // 낙관적 전송분은 음수 id — 아직 서버(목업)가 확정하지 않았다는 표시로 흐리게 그린다.
  const pending = message.id < 0;
  return (
    <View className={`px-4 py-1 ${mine ? 'items-end' : 'items-start'}`}>
      {showName && !mine ? <Muted className="mb-0.5 ml-1 text-xs">{message.sender_name}</Muted> : null}
      <View className={`max-w-[78%] flex-row items-end gap-1 ${mine ? '' : 'flex-row-reverse'}`}>
        {/* 시각은 줄어들면 안 된다 — 줄어들면 "오후 07:06" 이 두 줄로 접힌다. */}
        <Muted className="mb-0.5 shrink-0 text-[10px]">{timeStamp(message.created_at, lang)}</Muted>
        {/* `shrink` 가 핵심이다: React Native 는 flexShrink 기본값이 **0** 이라(웹 CSS 는 1),
            이게 없으면 긴 메시지가 위 `max-w-[78%]` 를 무시하고 한 줄로 뻗어 화면 밖으로 잘린다.
            줄어들 수 있어야 비로소 안쪽 Text 가 줄바꿈한다. */}
        <View
          className={`shrink rounded-2xl px-3 py-2 ${
            mine ? 'bg-brand' : 'bg-neutral-100 dark:bg-neutral-800'
          } ${pending ? 'opacity-60' : ''}`}
        >
          <Body className={mine ? 'text-white' : ''}>{message.content}</Body>
        </View>
      </View>
    </View>
  );
}

/** 입력바의 기본 아래 여백 — 안전영역이 없는 기기(대부분의 Android)에서 쓰던 값 그대로. */
const COMPOSER_PAD = 8;

export default function ChatRoomScreen() {
  const t = useT();
  const lang = useSessionStore((s) => s.lang);
  const me = useSessionStore((s) => s.user?.id ?? 0);
  const router = useRouter();
  const { id } = useLocalSearchParams<{ id: string }>();
  const conversationId = Number(id);

  const { data: detail } = useConversation(conversationId);
  const { data: messages, isLoading } = useMessages(conversationId);
  const send = useSendMessage(conversationId);
  const markRead = useMarkRead(conversationId);
  const loadOlder = useLoadOlderMessages(conversationId);
  const [draft, setDraft] = useState('');

  // 홈 인디케이터·화면 곡률 영역 (iPhone) — 입력바가 여기에 깔리면 잘려 보인다.
  // 안전영역이 0 인 기기에서는 기존과 똑같은 여백이 남는다(Android 회귀 없음).
  const insets = useSafeAreaInsets();
  const [keyboardVisible, setKeyboardVisible] = useState(false);
  useEffect(() => {
    // iOS 는 will* 이 키보드 애니메이션과 함께 와서 자연스럽고, Android 에는 will* 이 없다.
    const showEvent = Platform.OS === 'ios' ? 'keyboardWillShow' : 'keyboardDidShow';
    const hideEvent = Platform.OS === 'ios' ? 'keyboardWillHide' : 'keyboardDidHide';
    const show = Keyboard.addListener(showEvent, () => setKeyboardVisible(true));
    const hide = Keyboard.addListener(hideEvent, () => setKeyboardVisible(false));
    return () => {
      show.remove();
      hide.remove();
    };
  }, []);
  // 키보드가 올라오면 그 자리를 키보드가 덮으므로 안전영역을 더하지 않는다 — 더하면 빈 띠가 생긴다.
  const composerBottom = keyboardVisible ? COMPOSER_PAD : Math.max(insets.bottom, COMPOSER_PAD);

  const title = detail ? displayTitle(detail, me) : '';
  const rows = useMemo(() => buildRows(messages ?? []), [messages]);
  // 뒤집힌 목록이라 "가장 오래된 것"이 배열 끝에 온다.
  const oldestId = messages?.find((m) => m.id > 0)?.id ?? null;
  const newestId = messages?.length ? messages[messages.length - 1].id : null;
  const hasMore = (messages?.length ?? 0) >= PAGE_SIZE;

  useEffect(() => {
    if (newestId && newestId > 0) markRead.mutate(newestId);
    // 새 메시지가 도착할 때마다 커서를 밀어 준다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [newestId]);

  const submit = () => {
    const content = draft.trim();
    if (!content) return;
    setDraft('');
    send.mutate(content);
  };

  return (
    <Screen>
      <Stack.Screen
        options={{
          title,
          headerRight: () => (
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={t('room.info')}
              onPress={() => router.push(`/chat/${conversationId}/info`)}
            >
              <Ionicons name="information-circle-outline" size={24} color="#2563eb" />
            </Pressable>
          ),
        }}
      />
      <KeyboardAvoidingView
        className="flex-1"
        behavior={Platform.OS === 'ios' ? 'padding' : undefined}
        keyboardVerticalOffset={90}
      >
        <FlatList
          data={[...rows].reverse()}
          inverted
          keyExtractor={(row) => row.key}
          renderItem={({ item, index, separators }) => {
            if (item.kind === 'day') {
              return (
                <View className="items-center py-3">
                  <Muted className="text-xs">
                    {isToday(item.iso) ? t('room.today') : dayLabel(item.iso, lang)}
                  </Muted>
                </View>
              );
            }
            // 뒤집힌 목록에서 "바로 다음(=화면상 위)" 행이 같은 사람이면 이름을 반복하지 않는다.
            const reversed = [...rows].reverse();
            const above = reversed[index + 1];
            const showName =
              !above || above.kind === 'day' || above.message.sender_id !== item.message.sender_id;
            void separators;
            return (
              <Bubble
                message={item.message}
                mine={item.message.sender_id === me || item.message.id < 0}
                showName={showName}
              />
            );
          }}
          ListFooterComponent={
            hasMore && oldestId ? (
              <Pressable
                accessibilityRole="button"
                className="items-center py-3"
                disabled={loadOlder.isPending}
                onPress={() => loadOlder.mutate(oldestId)}
              >
                <Muted>{t('room.load_older')}</Muted>
              </Pressable>
            ) : null
          }
          ListEmptyComponent={
            <View className="items-center py-10">
              <Muted>{isLoading ? t('list.loading') : t('room.empty')}</Muted>
            </View>
          }
        />

        <View
          className="flex-row items-end gap-2 border-t border-neutral-100 px-3 pt-2 dark:border-neutral-800"
          style={{ paddingBottom: composerBottom }}
        >
          {/* multiline 입력은 내용만큼 계속 자란다 — 상한이 없으면 긴 초안이 화면을 통째로
              먹고 메시지가 안 보인다. 상한을 넘으면 입력창 안에서 스크롤된다. */}
          <Field
            className="max-h-32 flex-1"
            value={draft}
            onChangeText={setDraft}
            placeholder={t('room.composer_placeholder')}
            multiline
            onSubmitEditing={submit}
          />
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={t('room.send')}
            disabled={!draft.trim()}
            onPress={submit}
            className={`h-11 w-11 items-center justify-center rounded-full ${
              draft.trim() ? 'bg-brand' : 'bg-neutral-200 dark:bg-neutral-800'
            }`}
          >
            <Ionicons name="arrow-up" size={20} color="white" />
          </Pressable>
        </View>
      </KeyboardAvoidingView>
    </Screen>
  );
}
