-- 글 태그의 표시 이름 (D-290). 태그 문자열(post_tags.tag)은 **값**이다 — 태그 목록 주소
-- (/board/{slug}/tag/{tag})와 필터가 그대로 쓰므로 번역하지 않는다. 화면에 보이는 이름만 바꾼다
-- (카테고리의 value/label 분리와 같은 규칙, D-244).
--
-- 태그는 행으로 존재하지 않는 문자열이라 외래키를 걸 대상이 없다. 쓰이지 않게 된 태그의
-- 번역이 남아도 화면에는 영향이 없고, 같은 태그가 다시 쓰이면 그대로 살아난다.

CREATE TABLE IF NOT EXISTS tag_translations (
    tag   TEXT NOT NULL,
    lang  TEXT NOT NULL,
    label TEXT NOT NULL,
    PRIMARY KEY (tag, lang)
);
