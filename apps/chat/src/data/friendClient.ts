/**
 * 친구 데이터 접근 한 겹 (§11-2) — `chatClient`·`authClient` 와 같은 규약이다.
 *
 * 연결(M9)에서 바뀌는 것은 이 파일 하나다:
 *   `GET /chat/friends?status=` · `POST /chat/friends` · `POST /chat/friends/{id}/accept|reject`
 *   `DELETE /chat/friends/{id}` · `GET /chat/friends/pending_count`
 */
import type { Friend, FriendListFilter } from '../api/types';
import { ME, mockFriends } from './mockDb';
import type { FriendRequestOutcome } from './rules';

export interface FriendClient {
  list(filter: FriendListFilter): Promise<Friend[]>;
  /** 받은 요청 수 — 탭 배지 */
  pendingCount(): Promise<number>;
  /**
   * 요청 — **결과 코드를 돌려준다**(예외가 아니다). 교차 요청으로 즉시 친구가 되거나,
   * 이미 친구이거나, 거절 유예 중이거나 — 전부 화면이 다른 문구를 보여줘야 하는 정상 흐름이다.
   */
  request(userId: number): Promise<FriendRequestOutcome>;
  accept(userId: number): Promise<void>;
  reject(userId: number): Promise<void>;
  /** 보낸 요청 취소 · 친구 끊기 */
  remove(userId: number): Promise<void>;
}

const mockClient: FriendClient = {
  list: (filter) => mockFriends.list(ME.id, filter),
  pendingCount: () => mockFriends.pendingCount(ME.id),
  request: (userId) => mockFriends.request(ME.id, userId),
  accept: (userId) => mockFriends.accept(ME.id, userId),
  reject: (userId) => mockFriends.reject(ME.id, userId),
  remove: (userId) => mockFriends.remove(ME.id, userId),
};

export const friendClient: FriendClient = mockClient;
