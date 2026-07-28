/**
 * 앱 UI 프리미티브 (D-170) — nativewind 로 스타일을 준 최소 부품 모음.
 *
 * gluestack-ui v2 를 쓰기로 했었지만(D-137 #3) 그 라이브러리는 CLI 가 컴포넌트를 프로젝트에
 * 복사해 넣는 방식이라, 화면부터 보려는 지금 단계에서는 설치 자체가 관문이 된다.
 * 여기 있는 것은 전부 **얇은 래퍼**라 나중에 gluestack 컴포넌트로 갈아끼울 때
 * 화면 코드는 그대로 두고 이 파일만 바꾸면 된다.
 */
import { Pressable, Text, TextInput, View } from 'react-native';
import type { PressableProps, TextInputProps, TextProps, ViewProps } from 'react-native';

export function Screen({ className = '', ...props }: ViewProps & { className?: string }) {
  return <View className={`flex-1 bg-white dark:bg-neutral-950 ${className}`} {...props} />;
}

/** 텍스트 3종은 RN `Text` 의 속성(numberOfLines·접근성 등)을 그대로 통과시킨다. */
type TypographyProps = TextProps & { className?: string };

export function Title({ className = '', ...props }: TypographyProps) {
  return <Text className={`text-xl font-bold text-neutral-900 dark:text-neutral-50 ${className}`} {...props} />;
}

export function Body({ className = '', ...props }: TypographyProps) {
  return <Text className={`text-base text-neutral-700 dark:text-neutral-300 ${className}`} {...props} />;
}

export function Muted({ className = '', ...props }: TypographyProps) {
  return <Text className={`text-sm text-neutral-500 dark:text-neutral-400 ${className}`} {...props} />;
}

export function Button({
  label,
  variant = 'primary',
  disabled,
  className = '',
  ...props
}: PressableProps & { label: string; variant?: 'primary' | 'ghost' | 'danger'; className?: string }) {
  const tone =
    variant === 'primary'
      ? 'bg-brand active:bg-brand-ink'
      : variant === 'danger'
        ? 'bg-red-50 active:bg-red-100 dark:bg-red-950'
        : 'bg-neutral-100 active:bg-neutral-200 dark:bg-neutral-800';
  const text =
    variant === 'primary'
      ? 'text-white'
      : variant === 'danger'
        ? 'text-red-600 dark:text-red-400'
        : 'text-neutral-800 dark:text-neutral-100';
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      className={`rounded-xl px-4 py-3 ${tone} ${disabled ? 'opacity-40' : ''} ${className}`}
      {...props}
    >
      <Text className={`text-center text-base font-semibold ${text}`}>{label}</Text>
    </Pressable>
  );
}

export function Field({ className = '', ...props }: TextInputProps & { className?: string }) {
  return (
    <TextInput
      placeholderTextColor="#9ca3af"
      className={`rounded-xl border border-neutral-200 bg-neutral-50 px-4 py-3 text-base text-neutral-900 dark:border-neutral-800 dark:bg-neutral-900 dark:text-neutral-50 ${className}`}
      {...props}
    />
  );
}

/** 이름 첫 글자 아바타 — 아직 프로필 이미지가 계약에 없다(있으면 여기만 바뀐다). */
export function Avatar({ name, size = 44 }: { name: string; size?: number }) {
  const initial = name.trim().charAt(0) || '?';
  return (
    <View
      style={{ width: size, height: size, borderRadius: size / 2 }}
      className="items-center justify-center bg-brand-soft dark:bg-brand-ink"
    >
      <Text className="text-base font-bold text-brand-ink dark:text-white">{initial}</Text>
    </View>
  );
}

/** 안읽음 배지 — 0이면 아무것도 그리지 않는다. */
export function UnreadBadge({ count }: { count: number }) {
  if (count <= 0) return null;
  return (
    <View className="min-w-[22px] items-center rounded-full bg-brand px-2 py-0.5">
      <Text className="text-xs font-bold text-white">{count > 99 ? '99+' : count}</Text>
    </View>
  );
}

export function Divider() {
  return <View className="h-px bg-neutral-100 dark:bg-neutral-800" />;
}

export function EmptyState({ title, body }: { title: string; body?: string }) {
  return (
    <View className="flex-1 items-center justify-center gap-2 px-10">
      <Title className="text-center">{title}</Title>
      {body ? <Muted className="text-center">{body}</Muted> : null}
    </View>
  );
}
