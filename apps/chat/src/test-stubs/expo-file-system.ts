/** vitest 전용 스텁 (D-209) — `react-native.ts` 스텁과 같은 이유. */
export const UploadType = { BINARY_CONTENT: 0, MULTIPART: 1 } as const;

/** 실제 `File` 은 `Blob` 을 구현하고 `size`/`type` 과 네이티브 멀티파트 `upload()` 를 갖는다. */
export class File {
  readonly size = 1;
  readonly type = 'image/jpeg';
  constructor(readonly uri: string) {}
  async upload(
    _url: string,
    _options?: unknown,
  ): Promise<{ body: string; status: number; headers: Record<string, string> }> {
    return { body: '', status: 200, headers: {} };
  }
}
