-- 앱 로그인 (§11-1, D-137) — 1st-party 플래그 + 세션 없는 캡차 챌린지.

-- `POST /api/v1/auth/login` 은 **아이디와 비밀번호를 받는다.** 아무 등록 앱에나 열어 주면
-- 서드파티가 우리 회원의 비밀번호를 직접 받게 되고, OAuth 를 둔 이유가 무너진다.
-- 그래서 ROPC 가 아니라 **우리 앱 하나에만 열린 문**으로 둔다.
--
-- 기본값이 FALSE 인 것이 요점이다: 기존 클라이언트와 앞으로 등록될 서드파티는 전부 막힌 상태로
-- 시작하고, 여는 것은 운영자의 명시적 행위여야 한다.
ALTER TABLE api_clients ADD COLUMN IF NOT EXISTS first_party BOOLEAN NOT NULL DEFAULT FALSE;

-- 캡차 챌린지 (D-091 프로바이더 선택제를 세션 없는 클라이언트로 확장).
--
-- **왜 테이블인가**: 웹은 문제와 정답을 세션에 둔다(`security::captcha::CAPTCHA_KEY`). 앱에는
-- 세션이 없다 — Bearer 토큰으로 다니기 때문이다. 정답을 앱에 내려보내는 것은 캡차를 없애는
-- 것과 같으므로, 서버가 보관하고 `id` 로만 묶는다.
--
-- **왜 다중 인스턴스에 인메모리가 아닌가**: 발급한 인스턴스와 검증하는 인스턴스가 다르면
-- 정답이 없다고 나온다(D-179 와 같은 함정). 로그인 시도할 때만 닿는 경로라 왕복 비용은
-- bcrypt 옆에서 무시할 수준이다.
CREATE TABLE IF NOT EXISTS captcha_challenges (
    -- 앱에 내려보내는 식별자. 추측해도 얻을 것이 없지만(정답이 아니다) UUID 로 둔다.
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('arithmetic', 'image', 'turnstile')),
    -- 정답(산술은 합, 이미지는 5자 코드). turnstile 은 Cloudflare 가 판정하므로 빈 문자열.
    --
    -- 평문으로 두는 이유: 캡차 정답은 비밀이 아니다. 이 값을 읽을 수 있는 상대는 이미 DB 를
    -- 읽고 있고, 그 상황에서 지켜야 할 것은 캡차가 아니다. 해시로 두면 대소문자 무시 비교
    -- (이미지)와 수 비교(산술)를 할 수 없어 오히려 판정이 나빠진다.
    answer TEXT NOT NULL DEFAULT '',
    -- 한 번 검증에 쓰이면 TRUE — **틀려도** TRUE 다. 같은 문제를 다시 주면 산술은 후보가
    -- 18개뿐이라 전수로 뚫린다 (domain::app_auth::challenge_state).
    used BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- 정리 워커가 만료 행을 지운다 — 없으면 발급만 하고 답하지 않은 챌린지가 영원히 쌓인다.
CREATE INDEX IF NOT EXISTS idx_captcha_challenges_created ON captcha_challenges(created_at);
