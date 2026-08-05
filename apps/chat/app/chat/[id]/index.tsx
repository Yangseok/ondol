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
  Image,
  Keyboard,
  KeyboardAvoidingView,
  Platform,
  Pressable,
  View,
} from 'react-native';
import * as ImagePicker from 'expo-image-picker';
import { Ionicons } from '@expo/vector-icons';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import type { Message, ReportReason, RetentionMode } from '../../../src/api/types';
import { Body, Button, ConfirmSheet, Field, Muted, Screen, Sheet, SheetItem } from '../../../src/ui';
import {
  REPORT_REASONS,
  REPORT_SNAPSHOT_CONTEXT,
  canDeleteMessage,
  canReportMessage,
  canSendIn,
  effectiveRetentionDays,
  generateClientMessageId,
  isHiddenByBlock,
  isSendable,
  shouldShowRetentionNotice,
} from '../../../src/data/rules';
import { useBlockUser, useBlockedIds, useReport } from '../../../src/hooks/moderation';
import { useOfflineQueue } from '../../../src/stores/offlineQueue';
import {
  PAGE_SIZE,
  displayTitle,
  useChatPolicy,
  useConversation,
  useLoadOlderMessages,
  useDeleteMessage,
  useMarkRead,
  useMessages,
  useSendMessage,
  useSendWithAttachments,
} from '../../../src/hooks/chat';
import { dayLabel, isToday, timeStamp } from '../../../src/ui/time';
import { useSessionStore } from '../../../src/stores/session';
import { useT } from '../../../src/i18n';
import type { MessageKey } from '../../../src/i18n';

/** 사유 코드 → 문구 키. 코드가 늘면 여기서 컴파일이 깨진다. */
const REASON_KEYS: Record<ReportReason, MessageKey> = {
  spam: 'report.reason.spam',
  abuse: 'report.reason.abuse',
  sexual: 'report.reason.sexual',
  illegal: 'report.reason.illegal',
  other: 'report.reason.other',
};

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

function Bubble({
  message,
  mine,
  showName,
  blocked,
  failed,
  onLongPress,
  onRetry,
}: {
  message: Message;
  mine: boolean;
  showName: boolean;
  blocked: boolean;
  /** 네트워크 실패로 오프라인 전송 큐에 남은 메시지인가 (§11-4 2-8). */
  failed: boolean;
  onLongPress: () => void;
  onRetry: () => void;
}) {
  const t = useT();
  const lang = useSessionStore((s) => s.lang);
  const [revealed, setRevealed] = useState(false);
  // 낙관적 전송분은 음수 id — 아직 서버(목업)가 확정하지 않았다는 표시로 흐리게 그린다.
  const pending = message.id < 0;

  // 차단한 사람의 메시지는 **지우지 않고 접는다** — 지우면 대화 맥락에 구멍이 생겨
  // 남은 사람들의 대화가 읽히지 않는다 (§11-3). 펼쳐 볼 수는 있다.
  if (blocked && !revealed) {
    return (
      <View className="items-start px-4 py-1">
        <Pressable
          accessibilityRole="button"
          onPress={() => setRevealed(true)}
          className="flex-row items-center gap-2 rounded-2xl bg-neutral-100 px-3 py-2 dark:bg-neutral-800"
        >
          <Muted className="text-xs">{t('moderation.blocked_message')}</Muted>
          <Muted className="text-xs font-semibold text-brand">{t('moderation.show_anyway')}</Muted>
        </Pressable>
      </View>
    );
  }

  // 삭제된 메시지는 **자리를 남긴다** (2-2) — 흔적 없이 사라지면 대화가 어긋난 것처럼 읽힌다.
  if (message.deleted_at) {
    return (
      <View className={`px-4 py-1 ${mine ? 'items-end' : 'items-start'}`}>
        <View className="rounded-2xl border border-neutral-200 px-3 py-2 dark:border-neutral-800">
          <Muted className="text-sm italic">{t('room.deleted')}</Muted>
        </View>
      </View>
    );
  }

  return (
    <Pressable
      // 실패한 전송은 눌러서 재시도한다(2-8) — 아직 서버에 없는 자리(전송 중·실패)는
      // 길게 눌러도 삭제·신고 메뉴를 띄우지 않는다(그 메뉴는 실제 메시지 id 가 있어야 뜻이 있다).
      onPress={failed ? onRetry : undefined}
      onLongPress={pending ? undefined : onLongPress}
      delayLongPress={350}
      className={`px-4 py-1 ${mine ? 'items-end' : 'items-start'}`}
    >
      {showName && !mine ? <Muted className="mb-0.5 ml-1 text-xs">{message.sender_name}</Muted> : null}
      <View className={`max-w-[78%] flex-row items-end gap-1 ${mine ? '' : 'flex-row-reverse'}`}>
        {/* 실패했으면 시각 대신 "!" — 눌러서 다시 보낸다는 신호. 시각은 줄어들면 안 된다 —
            줄어들면 "오후 07:06" 이 두 줄로 접힌다. */}
        {failed ? (
          <Ionicons name="alert-circle" size={14} color="#dc2626" accessibilityLabel={t('room.send_failed')} />
        ) : (
          <Muted className="mb-0.5 shrink-0 text-[10px]">{timeStamp(message.created_at, lang)}</Muted>
        )}
        {/* `shrink` 가 핵심이다: React Native 는 flexShrink 기본값이 **0** 이라(웹 CSS 는 1),
            이게 없으면 긴 메시지가 위 `max-w-[78%]` 를 무시하고 한 줄로 뻗어 화면 밖으로 잘린다.
            줄어들 수 있어야 비로소 안쪽 Text 가 줄바꿈한다. */}
        <View
          className={`shrink rounded-2xl px-3 py-2 ${
            mine ? 'bg-brand' : 'bg-neutral-100 dark:bg-neutral-800'
          } ${pending || failed ? 'opacity-60' : ''}`}
        >
          {message.attachments.map((a) => (
            <Image
              key={a.id}
              accessibilityLabel={a.mime}
              source={{ uri: a.path }}
              style={{ width: 200, height: 150, borderRadius: 12 }}
              resizeMode="cover"
            />
          ))}
          {message.content ? (
            <Body className={`${mine ? 'text-white' : ''} ${message.attachments.length ? 'mt-1' : ''}`}>
              {message.content}
            </Body>
          ) : null}
        </View>
      </View>
    </Pressable>
  );
}

/** 입력바의 기본 아래 여백 — 안전영역이 없는 기기(대부분의 Android)에서 쓰던 값 그대로. */
const COMPOSER_PAD = 8;

/**
 * 보존 안내 (§11-6) — 보존 기간이 켜진 대화에 **항상** 띄운다.
 *
 * 지워지는데 알리지 않으면 사용자는 그것을 사고로 여긴다 (D-157). 닫을 수 있게 하지 않는
 * 이유도 같다: 한 번 닫으면 몇 달 뒤 메시지가 사라질 때 아무 예고도 없었던 것이 된다.
 *
 * 문구는 **삭제 방식에 따라 갈린다.** `anonymize` 인데 "삭제됩니다"라고 적으면 거짓말이 되고,
 * 사용자는 남아 있는 시각·발신자를 보고 시스템이 틀렸다고 여긴다.
 */
function RetentionNotice({ days, mode }: { days: number; mode: RetentionMode }) {
  const t = useT();
  return (
    <View className="flex-row items-center gap-2 border-b border-amber-100 bg-amber-50 px-4 py-2 dark:border-amber-900/40 dark:bg-amber-950/40">
      <Ionicons name="time-outline" size={14} color="#b45309" />
      <Muted className="flex-1 text-xs text-amber-800 dark:text-amber-200">
        {t(mode === 'anonymize' ? 'room.retention_anonymize' : 'room.retention_hard', { n: days })}
      </Muted>
    </View>
  );
}

export default function ChatRoomScreen() {
  const t = useT();
  const lang = useSessionStore((s) => s.lang);
  const me = useSessionStore((s) => s.user?.id ?? 0);
  const router = useRouter();
  const { id } = useLocalSearchParams<{ id: string }>();
  const conversationId = Number(id);

  const { data: detail } = useConversation(conversationId);
  const { data: policy } = useChatPolicy();
  const { data: messages, isLoading } = useMessages(conversationId);
  const send = useSendMessage(conversationId);
  const sendWithFiles = useSendWithAttachments(conversationId);
  const deleteMessage = useDeleteMessage(conversationId);
  const markRead = useMarkRead(conversationId);
  const loadOlder = useLoadOlderMessages(conversationId);
  const [draft, setDraft] = useState('');
  // 오프라인 전송 큐(2-8) — 어느 낙관적 자리가 재전송 대기 중인지.
  const failedByClientId = useOfflineQueue((s) => s.byClientMessageId);

  // 신고·차단 (§11-3) — 둘은 **짝으로 간다**: 신고만 있으면 처리될 때까지 계속 당하고,
  // 차단만 있으면 가해자가 다음 사람에게 간다. 그래서 같은 시트에서 함께 제안한다.
  const blockedIds = useBlockedIds();
  const blockUser = useBlockUser();
  const report = useReport();
  const [target, setTarget] = useState<Message | null>(null);
  const [deleting, setDeleting] = useState<Message | null>(null);
  const [blocking, setBlocking] = useState<Message | null>(null);
  const [reporting, setReporting] = useState<Message | null>(null);
  const [reason, setReason] = useState<ReportReason | null>(null);
  const [reportDetail, setReportDetail] = useState('');
  const [notice, setNotice] = useState<string | null>(null);

  function doBlock() {
    const id = blocking?.sender_id;
    setBlocking(null);
    if (id == null) return;
    blockUser.mutate(id, { onSuccess: () => setNotice(t('moderation.block_done')) });
  }

  function submitReport() {
    if (!reporting || !reason) return;
    report.mutate(
      {
        reported_user_id: reporting.sender_id,
        conversation_id: conversationId,
        message_id: reporting.id,
        reason,
        detail: reportDetail.trim(),
      },
      {
        onSuccess: () => {
          setReporting(null);
          setReason(null);
          setReportDetail('');
          setNotice(t('report.done'));
        },
      },
    );
  }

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
    // 본문도 첨부도 없으면 보내지 않는다 — 규칙은 `rules.isSendable` 하나다 (2-1).
    if (!isSendable(content, 0)) return;
    setDraft('');
    // 여기서 한 번만 만든다 — 재시도는 이 값을 그대로 재사용해야 멱등키 구실을 한다 (2-8).
    send.mutate({ content, clientMessageId: generateClientMessageId() });
  };

  /** 오프라인 전송 큐(2-8) 재시도 — 실패했던 그 메시지의 client_message_id 를 그대로 쓴다. */
  function retry(message: Message) {
    if (!message.client_message_id) return;
    send.mutate({ content: message.content, clientMessageId: message.client_message_id });
  }

  /**
   * 사진 첨부 (2-1) — 고른 즉시 보낸다.
   *
   * 미리보기 후 "보내기"를 한 번 더 누르게 하지 않는 이유: 사진은 **고르는 순간 의도가 끝난다.**
   * 잘못 보냈으면 지우면 된다(2-2 소프트 삭제) — 되돌릴 수단이 있으니 단계를 늘리지 않는다.
   */
  async function attach() {
    const picked = await ImagePicker.launchImageLibraryAsync({ mediaTypes: ['images'], quality: 0.8 });
    if (picked.canceled || !picked.assets.length) return;
    const a = picked.assets[0];
    const content = draft.trim();
    setDraft('');
    sendWithFiles.mutate({
      content,
      files: [{ uri: a.uri, mime: a.mimeType ?? 'image/jpeg', size: a.fileSize ?? 0 }],
    });
  }

  function doDelete() {
    const id = deleting?.id;
    setDeleting(null);
    if (id != null) deleteMessage.mutate(id);
  }

  return (
    <Screen>
      <Stack.Screen
        options={{
          title,
          headerRight: () => (
            <View className="flex-row items-center gap-4">
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={t('room.search')}
                onPress={() => router.push(`/chat/search?conversation=${conversationId}`)}
              >
                <Ionicons name="search-outline" size={22} color="#2563eb" />
              </Pressable>
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={t('room.info')}
                onPress={() => router.push(`/chat/${conversationId}/info`)}
              >
                <Ionicons name="information-circle-outline" size={24} color="#2563eb" />
              </Pressable>
            </View>
          ),
        }}
      />
      {/* 정책이 아직 안 왔으면 그리지 않는다 — 잠깐 떴다 사라지는 경고는 경고가 아니다. */}
      {policy && shouldShowRetentionNotice(policy.retention_days) ? (
        <RetentionNotice days={effectiveRetentionDays(policy.retention_days)} mode={policy.retention_mode} />
      ) : null}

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
            const clientId = item.message.client_message_id;
            return (
              <Bubble
                message={item.message}
                mine={item.message.sender_id === me || item.message.id < 0}
                showName={showName}
                blocked={isHiddenByBlock(item.message, blockedIds)}
                failed={clientId != null && clientId in failedByClientId}
                onLongPress={() => setTarget(item.message)}
                onRetry={() => retry(item.message)}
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

        {/* 공지 채널(read_only)에서는 멤버가 쓸 수 없다 (§11-5) — 입력바를 두면 눌러 보고 나서야 안다. */}
        {detail && !canSendIn(detail, detail.my_role) ? (
          <View
            className="border-t border-neutral-100 px-4 pt-3 dark:border-neutral-800"
            style={{ paddingBottom: composerBottom }}
          >
            <Muted className="text-center">{t('room.read_only_notice')}</Muted>
          </View>
        ) : (
        <View
          className="flex-row items-end gap-2 border-t border-neutral-100 px-3 pt-2 dark:border-neutral-800"
          style={{ paddingBottom: composerBottom }}
        >
          {/* multiline 입력은 내용만큼 계속 자란다 — 상한이 없으면 긴 초안이 화면을 통째로
              먹고 메시지가 안 보인다. 상한을 넘으면 입력창 안에서 스크롤된다. */}
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={t('room.attach')}
            disabled={sendWithFiles.isPending}
            onPress={attach}
            className="h-11 w-11 items-center justify-center rounded-full bg-neutral-100 dark:bg-neutral-800"
          >
            <Ionicons name="image-outline" size={20} color="#6b7280" />
          </Pressable>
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
        )}
      </KeyboardAvoidingView>

      {/* 접수·차단 결과는 화면을 막지 않는 한 줄로 — 되돌릴 수 없는 동작이었음을 알리되
          다음 행동을 방해하지 않는다. */}
      {notice ? (
        <Pressable
          accessibilityRole="button"
          onPress={() => setNotice(null)}
          className="absolute inset-x-4 bottom-24 rounded-xl bg-neutral-900 px-4 py-3 dark:bg-neutral-100"
        >
          <Body className="text-center text-white dark:text-neutral-900">{notice}</Body>
        </Pressable>
      ) : null}

      {/* 말풍선 롱프레스 → 신고 / 차단. 내 메시지에는 신고가 뜨지 않는다. */}
      <Sheet visible={!!target} onClose={() => setTarget(null)} title={t('moderation.actions')}>
        {target && detail && canDeleteMessage(target, me, detail.my_role) ? (
          <SheetItem
            label={t('room.delete')}
            destructive
            onPress={() => {
              setDeleting(target);
              setTarget(null);
            }}
          />
        ) : null}
        {target && canReportMessage(target, me) ? (
          <SheetItem
            label={t('moderation.report')}
            onPress={() => {
              setReporting(target);
              setTarget(null);
            }}
          />
        ) : null}
        {target && target.sender_id != null && target.sender_id !== me ? (
          <SheetItem
            label={t('moderation.block')}
            destructive
            onPress={() => {
              setBlocking(target);
              setTarget(null);
            }}
          />
        ) : null}
        <SheetItem label={t('common.cancel')} onPress={() => setTarget(null)} />
      </Sheet>

      {/* 삭제는 모두에게 반영된다 — 한 번 묻는다. */}
      <ConfirmSheet
        visible={!!deleting}
        title={t('room.delete')}
        message={t('room.delete_confirm')}
        confirmLabel={t('room.delete')}
        cancelLabel={t('common.cancel')}
        destructive
        onConfirm={doDelete}
        onCancel={() => setDeleting(null)}
      />

      {/* 차단은 되돌리기 어렵다(해제는 설정에 있다) — 한 번 묻는다. */}
      <ConfirmSheet
        visible={!!blocking}
        title={t('moderation.block')}
        message={t('moderation.block_confirm', { name: blocking?.sender_name ?? '' })}
        confirmLabel={t('moderation.block')}
        cancelLabel={t('common.cancel')}
        destructive
        onConfirm={doBlock}
        onCancel={() => setBlocking(null)}
      />

      {/* 사유 선택 — **무엇이 함께 전달되는지 미리 알린다.** 신고는 사적 대화를 여는 행위다. */}
      <Sheet
        visible={!!reporting}
        onClose={() => {
          setReporting(null);
          setReason(null);
          setReportDetail('');
        }}
        title={t('report.title')}
      >
        {REPORT_REASONS.map((r) => (
          <Pressable
            key={r}
            accessibilityRole="radio"
            accessibilityState={{ selected: reason === r }}
            onPress={() => setReason(r)}
            className={`flex-row items-center justify-between rounded-xl px-4 py-3 ${
              reason === r ? 'bg-brand-soft dark:bg-brand-ink' : ''
            }`}
          >
            <Body>{t(REASON_KEYS[r])}</Body>
            {reason === r ? <Ionicons name="checkmark" size={18} color="#2563eb" /> : null}
          </Pressable>
        ))}
        <Field
          className="mt-2"
          placeholder={t('report.detail_placeholder')}
          value={reportDetail}
          onChangeText={setReportDetail}
          multiline
        />
        <Muted className="px-2 py-2 text-xs">
          {t('report.snapshot_notice', { n: REPORT_SNAPSHOT_CONTEXT })}
        </Muted>
        <Button
          label={t('report.submit')}
          disabled={!reason || report.isPending}
          onPress={submitReport}
        />
      </Sheet>
    </Screen>
  );
}
