/**
 * 내 기기 관리 (§12-2, D-172) — 폰을 잃어버리면 **그 기기만** 끊을 수 있어야 한다.
 *
 * 등록은 이 화면에 없다 — 로그인할 때 서버가 이미 등록해 둔다. 여기서는 목록을 보고,
 * 이름을 붙이고(기기가 여럿일 때 구분용), 원격 로그아웃만 한다.
 *
 * **지금 이 기기를 지우면 그 자리에서 로그아웃된다** — 서버가 그 토큰을 즉시 폐기하므로
 * 다음 요청은 401이다. 화면이 조용히 401을 기다리지 않고, 지운 게 현재 기기면 바로
 * `signOut()`을 불러 로그인 화면으로 보낸다 — 사용자가 실제로 로그아웃됐다는 걸
 * 눈으로 확인해야 한다(D-157).
 */
import { useState } from 'react';
import { FlatList, Pressable, View } from 'react-native';
import { Ionicons } from '@expo/vector-icons';

import type { Device } from '../../src/api/types';
import { Body, ConfirmSheet, Divider, Field, Muted, Screen, Sheet, SheetItem } from '../../src/ui';
import { useDevices, useRenameDevice, useRevokeDevice } from '../../src/hooks/devices';
import { useSessionStore } from '../../src/stores/session';
import { dayLabel } from '../../src/ui/time';
import { useT } from '../../src/i18n';

function platformIcon(platform: string): 'phone-portrait-outline' | 'logo-android' | 'logo-apple' | 'globe-outline' {
  if (platform === 'ios') return 'logo-apple';
  if (platform === 'android') return 'logo-android';
  if (platform === 'web') return 'globe-outline';
  return 'phone-portrait-outline';
}

export default function DevicesScreen() {
  const t = useT();
  const lang = useSessionStore((s) => s.lang);
  const signOut = useSessionStore((s) => s.signOut);
  const { data, isLoading } = useDevices();
  const rename = useRenameDevice();
  const revoke = useRevokeDevice();

  const [editing, setEditing] = useState<Device | null>(null);
  const [label, setLabel] = useState('');
  const [revoking, setRevoking] = useState<Device | null>(null);

  function openEdit(d: Device) {
    setLabel(d.label);
    setEditing(d);
  }

  function saveLabel() {
    if (!editing) return;
    const id = editing.device_id;
    setEditing(null);
    rename.mutate({ deviceId: id, label: label.trim() });
  }

  function doRevoke() {
    if (!revoking) return;
    const { device_id, current } = revoking;
    setRevoking(null);
    revoke.mutate(device_id, {
      onSuccess: () => {
        // 지운 게 지금 이 기기면 서버는 이미 그 토큰을 죽였다 — 화면도 그 사실을 바로 반영한다.
        if (current) signOut();
      },
    });
  }

  return (
    <Screen>
      <FlatList
        data={data ?? []}
        keyExtractor={(d) => d.device_id}
        renderItem={({ item }) => (
          <View className="flex-row items-center gap-3 px-4 py-3">
            <Ionicons name={platformIcon(item.platform)} size={22} color="#6b7280" />
            <View className="flex-1">
              <View className="flex-row items-center gap-1.5">
                <Body className="font-semibold" numberOfLines={1}>
                  {item.label || item.model || item.platform}
                </Body>
                {item.current ? (
                  <View className="rounded-full bg-brand/10 px-2 py-0.5">
                    <Muted className="text-xs text-brand">{t('devices.current')}</Muted>
                  </View>
                ) : null}
              </View>
              <Muted className="text-xs">
                {t('devices.last_seen', { date: dayLabel(item.last_seen_at, lang) })}
              </Muted>
            </View>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={t('devices.rename')}
              onPress={() => openEdit(item)}
              className="p-2"
            >
              <Ionicons name="pencil-outline" size={18} color="#6b7280" />
            </Pressable>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={t('devices.revoke')}
              onPress={() => setRevoking(item)}
              className="p-2"
            >
              <Ionicons name="log-out-outline" size={18} color="#dc2626" />
            </Pressable>
          </View>
        )}
        ItemSeparatorComponent={Divider}
        ListEmptyComponent={
          <View className="p-6">
            <Muted>{isLoading ? t('list.loading') : t('devices.empty')}</Muted>
          </View>
        }
      />

      <Sheet visible={!!editing} onClose={() => setEditing(null)} title={t('devices.rename')}>
        <View className="gap-3 px-2 pb-1">
          <Field
            placeholder={t('devices.rename_placeholder')}
            value={label}
            onChangeText={setLabel}
            autoFocus
          />
          <SheetItem label={t('devices.save')} onPress={saveLabel} />
        </View>
      </Sheet>

      <ConfirmSheet
        visible={!!revoking}
        title={t('devices.revoke')}
        message={
          revoking?.current ? t('devices.revoke_confirm_current') : t('devices.revoke_confirm')
        }
        confirmLabel={t('devices.revoke')}
        cancelLabel={t('common.cancel')}
        destructive
        onConfirm={doRevoke}
        onCancel={() => setRevoking(null)}
      />
    </Screen>
  );
}
