-- 앱별 "동의 생략" (D-305). 관리자가 켠 앱은 /oauth/authorize 에서 동의 화면 없이 바로 code 를 발급한다.
-- 기본은 꺼짐(기존 동작 그대로). 켤 수 있는 앱은 기밀 클라이언트 + redirect_uri 등록 앱뿐이고
-- (저장 시 검증), 회원 셀프서비스(/developer/apps)에는 노출하지 않는다 — 관리 화면 /admin/api/{id}/settings 에서만.
ALTER TABLE api_clients ADD COLUMN IF NOT EXISTS skip_consent BOOLEAN NOT NULL DEFAULT FALSE;
