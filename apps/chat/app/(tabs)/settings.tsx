/**
 * 설정 — 계정·언어·알림.
 *
 * 화면에는 데이터 출처를 적지 않는다 (D-170 번복): 목업이라도 **실제 제품과 같은 화면**이어야
 * 화면 검토가 제대로 된다. 목업으로 돌아갈지는 README 와 `config.IS_MOCK`(.env `EXPO_PUBLIC_MOCK`)
 * 하나로 정한다(D-209).
 */
import { Pressable, ScrollView, Switch, View } from 'react-native';
import { Ionicons } from '@expo/vector-icons';
import { useRouter } from 'expo-router';

import { Body, Button, Divider, Muted, Screen, Title } from '../../src/ui';
import { LANGS, useT } from '../../src/i18n';
import { useSessionStore } from '../../src/stores/session';

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <View className="gap-2 px-4 py-4">
      <Muted className="uppercase">{title}</Muted>
      {children}
    </View>
  );
}

/** 다른 화면으로 넘어가는 한 줄 — 설정 안의 하위 화면(차단 목록 등)에 쓴다. */
function LinkRow({ label, onPress }: { label: string; onPress: () => void }) {
  return (
    <Pressable
      accessibilityRole="button"
      className="-mx-2 flex-row items-center gap-3 rounded-xl px-2 py-2 active:bg-neutral-100 dark:active:bg-neutral-800"
      onPress={onPress}
    >
      <Body className="flex-1">{label}</Body>
      <Ionicons name="chevron-forward" size={18} color="#9ca3af" />
    </Pressable>
  );
}

export default function SettingsScreen() {
  const t = useT();
  const router = useRouter();
  const { user, lang, setLang, notificationsEnabled, setNotifications, signOut } = useSessionStore();

  return (
    <Screen>
      <ScrollView>
        <Section title={t('settings.account')}>
          <Title>{user?.name ?? ''}</Title>
          {/* 차단 해제는 여기에만 있다 — 차단하면 그 사람의 메시지가 접혀서
              대화방에서는 해제 버튼을 찾을 수가 없다. */}
          <LinkRow label={t('blocks.title')} onPress={() => router.push('/settings/blocks')} />
          {/* 폰을 잃어버리면 그 기기만 끊을 수 있어야 한다 (§12-2, D-172). */}
          <LinkRow label={t('devices.title')} onPress={() => router.push('/settings/devices')} />
          {/* 앱 안에서 계정을 지울 수 있어야 한다 — App Store 5.1.1(v) 필수 (§11-4 2-12). */}
          <LinkRow label={t('withdraw.title')} onPress={() => router.push('/settings/withdraw')} />
        </Section>
        <Divider />

        <Section title={t('settings.language')}>
          <View className="flex-row gap-2">
            {LANGS.map((l) => (
              <Pressable
                key={l.code}
                accessibilityRole="radio"
                accessibilityState={{ selected: lang === l.code }}
                onPress={() => setLang(l.code)}
                className={`rounded-xl px-4 py-2 ${
                  lang === l.code ? 'bg-brand' : 'bg-neutral-100 dark:bg-neutral-800'
                }`}
              >
                <Body className={lang === l.code ? 'text-white' : ''}>{l.label}</Body>
              </Pressable>
            ))}
          </View>
        </Section>
        <Divider />

        <Section title={t('settings.notifications')}>
          <View className="flex-row items-center justify-between">
            <Body>{t('settings.notifications')}</Body>
            <Switch value={notificationsEnabled} onValueChange={setNotifications} />
          </View>
        </Section>
        <Divider />

        <View className="px-4 py-6">
          <Button label={t('settings.logout')} variant="ghost" onPress={signOut} />
        </View>
      </ScrollView>
    </Screen>
  );
}
