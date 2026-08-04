/** vitest 전용 스텁 (D-209) — `react-native.ts` 스텁과 같은 이유. */
export const SaveFormat = { JPEG: 'jpeg', PNG: 'png', WEBP: 'webp' } as const;

/** 실제 모듈은 축소 판단에 쓰이는 `width`/`height` 를 함께 준다 — 스텁도 그 모양을 지킨다. */
export async function manipulateAsync(
  uri: string,
  _actions: unknown[],
  _options?: unknown,
): Promise<{ uri: string; width: number; height: number }> {
  return { uri, width: 1, height: 1 };
}
