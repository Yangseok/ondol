-- 가입 IP 기록 (D-136 B) — 어뷰저 탐지의 IP 재사용(다계정) 신호용.
-- 가입 시점 client_ip를 저장해, 같은 IP에서 만든 계정 수(ip_reuse)를 위험 특징으로 쓴다.
ALTER TABLE users ADD COLUMN IF NOT EXISTS signup_ip TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_users_signup_ip ON users (signup_ip);
