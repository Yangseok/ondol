-- 운영자 입력 이름의 다국어 (D-244) — 메뉴·게시판·게시판그룹.
--
-- 왜 범용 테이블(entity, entity_id, field, lang, value) 하나로 하지 않았나:
-- 그러면 **외래키를 걸 수 없다.** 이 저장소는 삭제 정합성을 FK ON DELETE CASCADE 에
-- 의존하기로 정해 뒀고(D-005), 범용 테이블은 게시판을 지울 때마다 손으로 지워야 하는
-- 고아 행을 만든다. 지우는 것을 잊는 것이 정확히 D-005 가 막으려던 종류의 버그다.
-- 대상이 셋뿐이라 표를 셋 두는 편이 싸다.
--
-- 원본(menus.title 등)은 그대로 둔다 — **기본 언어의 값이자 폴백**이다.
-- 번역 행이 없거나 빈 문자열이면 원본을 쓴다.

CREATE TABLE IF NOT EXISTS menu_translations (
    menu_id BIGINT NOT NULL REFERENCES menus(id) ON DELETE CASCADE,
    lang    TEXT   NOT NULL,
    title   TEXT   NOT NULL DEFAULT '',
    PRIMARY KEY (menu_id, lang)
);

CREATE TABLE IF NOT EXISTS board_translations (
    board_id    BIGINT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    lang        TEXT   NOT NULL,
    name        TEXT   NOT NULL DEFAULT '',
    description TEXT   NOT NULL DEFAULT '',
    -- 원본과 **같은 개수**의 `|` 목록이어야 쓴다. 개수가 다르면 잘못 짝지어지므로
    -- 번역 전체를 버리고 원본을 쓴다 (domain/localize.rs 의 순수 함수가 판정).
    categories  TEXT   NOT NULL DEFAULT '',
    PRIMARY KEY (board_id, lang)
);

CREATE TABLE IF NOT EXISTS board_group_translations (
    group_id BIGINT NOT NULL REFERENCES board_groups(id) ON DELETE CASCADE,
    lang     TEXT   NOT NULL,
    name     TEXT   NOT NULL DEFAULT '',
    PRIMARY KEY (group_id, lang)
);
