-- 앱별 로그인 허용 그룹 (D-304). 외부 앱(예: 사내 위키)이 Ondol 계정으로 로그인할 때
-- **지정한 그룹의 회원만** 통과시킨다. 그룹은 D-048 의 member_groups 를 그대로 쓴다.
-- 이 표에 행이 없으면 제한 없음(기존 동작 그대로).
--
-- 그룹 쪽 FK 는 CASCADE 가 아니라 RESTRICT 다. 허용 그룹이 지워지며 행이 따라 사라지면
-- "행 없음 = 제한 없음"이 되어 **직원 전용 앱이 모든 회원에게 열린다**(fail-open).
-- 그래서 쓰이는 그룹은 지울 수 없게 막고, 그룹 삭제 화면도 이 표를 먼저 확인한다.
-- 앱이 지워지면 설정도 함께 지운다(CASCADE, D-005).

CREATE TABLE IF NOT EXISTS api_client_login_groups (
    client_id BIGINT NOT NULL REFERENCES api_clients(id) ON DELETE CASCADE,
    group_id  BIGINT NOT NULL REFERENCES member_groups(id) ON DELETE RESTRICT,
    PRIMARY KEY (client_id, group_id)
);
CREATE INDEX IF NOT EXISTS idx_api_client_login_groups_group ON api_client_login_groups(group_id);
