-- 소셜 로그인 (D-087): 외부 제공자(카카오/네이버/구글) 계정 ↔ 회원 연결.
-- 한 회원이 여러 제공자를 연결할 수 있고, (제공자, 제공자 uid)는 전역 유일.
CREATE TABLE IF NOT EXISTS user_identities (
    id BIGSERIAL PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    provider_uid TEXT NOT NULL,
    -- 제공자가 알려준 이메일(참고용 표시 — 계정 매칭에는 쓰지 않는다, D-087 보안 노트)
    email TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (provider, provider_uid)
);
CREATE INDEX IF NOT EXISTS idx_user_identities_user ON user_identities(user_id);
