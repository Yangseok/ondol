/**
 * 내 기기 관리 데이터 접근 (§12-2, D-172) — `chatClient` 와 같은 규약.
 *
 * 등록은 이 클라이언트에 없다 — 로그인 요청(`authClient`)의 `device` 필드로만 일어난다.
 * 여기 세 메서드는 이미 등록된 기기를 **보고 관리**하는 것만 한다.
 */
import type { Device } from '../api/types';
import { apiFetch } from './httpClient';
import { IS_MOCK } from '../config';
import { getOrCreateDeviceId } from './device';
import { mockDevices } from './mockDb';

export interface DeviceClient {
  list(): Promise<Device[]>;
  rename(deviceId: string, label: string): Promise<void>;
  revoke(deviceId: string): Promise<void>;
}

interface Envelope<T> {
  data: T;
}

const realClient: DeviceClient = {
  async list() {
    return (await apiFetch<Envelope<Device[]>>('/auth/devices')).data;
  },
  async rename(deviceId, label) {
    await apiFetch(`/auth/devices/${deviceId}`, { method: 'PATCH', body: { label } });
  },
  async revoke(deviceId) {
    await apiFetch(`/auth/devices/${deviceId}`, { method: 'DELETE' });
  },
};

const mockClient: DeviceClient = {
  list: async () => mockDevices.list(await getOrCreateDeviceId()),
  rename: (deviceId, label) => mockDevices.rename(deviceId, label),
  revoke: (deviceId) => mockDevices.revoke(deviceId),
};

export const deviceClient: DeviceClient = IS_MOCK ? mockClient : realClient;
