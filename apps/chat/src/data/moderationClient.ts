/**
 * 신고·차단 경계 (§11-3) — `chatClient` 와 같은 규약.
 *
 * 둘을 한 파일에 두는 이유: **짝으로 가는 기능**이다. 신고만 있으면 처리될 때까지 계속 당하고,
 * 차단만 있으면 가해자가 다음 사람에게 간다. 화면도 같은 시트에서 함께 제안한다.
 *
 * 연결(M9): `POST /chat/reports` · `GET/POST /chat/blocks` · `DELETE /chat/blocks/{id}`
 */
import type { BlockedUser, ReportInput, ReportReceipt } from '../api/types';
import { mockModeration } from './mockDb';
import { apiFetch } from './httpClient';
import { IS_MOCK } from '../config';

export interface ModerationClient {
  /**
   * 신고 — 서버가 **신고 시점의 메시지 사본**(대상 ± 앞뒤 5건)을 함께 박제한다.
   * 가해자가 지워도 판단할 수 있고, 동시에 관리자가 대화 전체를 열람하지 않아도 된다.
   */
  report(input: ReportInput): Promise<ReportReceipt>;
  listBlocks(): Promise<BlockedUser[]>;
  block(userId: number): Promise<void>;
  unblock(userId: number): Promise<void>;
}

const mockClient: ModerationClient = {
  report: (input) => mockModeration.report(input),
  listBlocks: () => mockModeration.listBlocks(),
  block: (userId) => mockModeration.block(userId),
  unblock: (userId) => mockModeration.unblock(userId),
};

const realClient: ModerationClient = {
  async report(input) {
    return (await apiFetch<{ data: ReportReceipt }>('/chat/reports', { method: 'POST', body: input })).data;
  },
  async listBlocks() {
    return (await apiFetch<{ data: BlockedUser[] }>('/chat/blocks')).data;
  },
  async block(userId) {
    await apiFetch('/chat/blocks', { method: 'POST', body: { user_id: userId } });
  },
  async unblock(userId) {
    await apiFetch(`/chat/blocks/${userId}`, { method: 'DELETE' });
  },
};

export const moderationClient: ModerationClient = IS_MOCK ? mockClient : realClient;
