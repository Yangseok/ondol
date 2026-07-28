/**
 * 설정 — 계정·언어·알림.
 *
 * 화면에는 데이터 출처를 적지 않는다 (D-170 번복): 목업이라도 **실제 제품과 같은 화면**이어야
 * 화면 검토가 제대로 된다. 지금이 목업이라는 사실은 README 와 `chatClient.IS_MOCK` 에 남아 있다.
 */
import { Pressable, ScrollView, Switch, View } from 'react-native';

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

export default function SettingsScreen() {
  const t = useT();
  const { user, lang, setLang, notificationsEnabled, setNotifications, signOut } = useSessionStore();

  return (
    <Screen>
      <ScrollView>
        <Section title={t('settings.account')}>
          <Title>{user?.name ?? ''}</Title>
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
