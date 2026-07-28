-- 가입 경로와 디바이스 (D-172) — 앱이 생기면서 드러난 두 공백.
--
-- 이 마이그레이션이 **채팅 Phase 2 보다 먼저** 오는 이유: 가입 경로는 **소급이 안 되는 데이터**다.
-- 나중에 붙이면 그때까지 가입한 회원이 웹으로 왔는지 앱으로 왔는지 영영 알 수 없다.

-- ── 가입 경로 ──────────────────────────────────────────────────────────────
-- `signup_ip` 는 이미 있으므로 재사용한다(새 컬럼을 만들지 않는다).

-- 채널은 우리가 아는 다섯이 전부다. 오타 하나가 통계를 망치므로 CHECK 로 닫는다.
ALTER TABLE users ADD COLUMN IF NOT EXISTS signup_channel TEXT NOT NULL DEFAULT 'web';
DO $$ BEGIN
    ALTER TABLE users ADD CONSTRAINT users_signup_channel_check
        CHECK (signup_channel IN ('web','app','admin','import','api'));
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- 제공자는 **닫지 않는다** — 파생 사이트가 `SiteHooks::oauth_providers()` 로 제공자를 더하므로
-- (D-164) 닫힌 열거는 그 확장을 그대로 막는다. 같은 테이블의 두 컬럼이 반대 정책을 갖는 이유는
-- 확장 지점이 한쪽에만 있기 때문이다.
ALTER TABLE users ADD COLUMN IF NOT EXISTS signup_provider TEXT NOT NULL DEFAULT 'local';

-- 앱이 여럿일 수 있다(채팅 앱·다른 파생 앱) → 어느 클라이언트에서 가입했는지.
ALTER TABLE users ADD COLUMN IF NOT EXISTS signup_client_id BIGINT
    REFERENCES api_clients(id) ON DELETE SET NULL;
ALTER TABLE users ADD COLUMN IF NOT EXISTS signup_user_agent TEXT NOT NULL DEFAULT '';

-- 백필은 **짐작이 아니라 근거로** 한다: `user_identities` 에서 가장 이른 연결의 제공자를
-- 가입 제공자로 본다(최초 연결 = 가입 경로인 경우가 대부분이라 정확도가 높다).
-- 채널은 전부 'web' 으로 남긴다 — 앱이 없던 시절이므로 이건 짐작이 아니라 사실이다.
UPDATE users u
   SET signup_provider = first_link.provider
  FROM (
        SELECT DISTINCT ON (user_id) user_id, provider
          FROM user_identities
         ORDER BY user_id, created_at, id
       ) AS first_link
 WHERE first_link.user_id = u.id
   AND u.signup_provider = 'local';

CREATE INDEX IF NOT EXISTS idx_users_signup_channel ON users(signup_channel);
CREATE INDEX IF NOT EXISTS idx_users_signup_provider ON users(signup_provider);

-- ── 디바이스 ──────────────────────────────────────────────────────────────
-- 목적 셋: ① 내 기기 목록 + 원격 로그아웃(폰을 잃어버리면 그 기기만 끊는다)
--          ② 푸시 대상  ③ 새 기기 로그인 알림
CREATE TABLE IF NOT EXISTS user_devices (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 앱이 설치 시 만들어 SecureStore 에 보관하는 안정적 UUID(설치 단위). 재설치하면 새 값이 된다.
    device_id TEXT NOT NULL,
    platform TEXT NOT NULL DEFAULT 'ios' CHECK (platform IN ('ios','android','web')),
    model TEXT NOT NULL DEFAULT '',
    os_version TEXT NOT NULL DEFAULT '',
    app_version TEXT NOT NULL DEFAULT '',
    label TEXT NOT NULL DEFAULT '',
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_ip TEXT NOT NULL DEFAULT '',
    revoked_at TIMESTAMPTZ,
    -- **전역 UNIQUE 가 아니라 회원 스코프**다: `device_id` 는 클라이언트가 주장하는 값이라,
    -- 전역으로 두면 남의 device_id 를 주장해 그 행을 건드릴 수 있다. 회원 안에 가두면
    -- 주장으로 벌어질 최악이 "내 목록에 이상한 줄 하나"로 끝난다.
    PRIMARY KEY (user_id, device_id)
);
CREATE INDEX IF NOT EXISTS idx_user_devices_seen ON user_devices(user_id, last_seen_at DESC);

-- 기기 폐기가 **토큰 폐기까지** 가려면 연결고리가 필요하다. 끊지 못하는 "로그아웃"은
-- 화면이 거짓말을 하는 것이다(D-157).
ALTER TABLE api_tokens ADD COLUMN IF NOT EXISTS device_id TEXT;
CREATE INDEX IF NOT EXISTS idx_api_tokens_device ON api_tokens(user_id, device_id)
    WHERE device_id IS NOT NULL;
