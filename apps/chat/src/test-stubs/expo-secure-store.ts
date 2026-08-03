/** vitest 전용 스텁 (D-209) — `react-native.ts` 스텁과 같은 이유. */
export async function getItemAsync(_key: string): Promise<string | null> {
  return null;
}
export async function setItemAsync(_key: string, _value: string): Promise<void> {}
export async function deleteItemAsync(_key: string): Promise<void> {}
