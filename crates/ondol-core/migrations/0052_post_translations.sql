-- 게시글 본문의 다국어 (D-290) — D-244(운영자 입력 이름)를 글로 넓힌다.
--
-- 원본(posts.title·summary·content)은 그대로 둔다 — **기본 언어의 값이자 폴백**이다.
-- 번역 행이 없거나 칸이 비면 원본을 쓴다. 글을 지우면 번역도 함께 지운다(D-005).
--
-- updated_at 은 "원문이 번역 뒤에 고쳐졌다"를 알려 주는 데 쓴다 —
-- posts.updated_at 이 이 값보다 나중이면 번역 화면이 다시 확인하라고 표시한다.

CREATE TABLE IF NOT EXISTS post_translations (
    post_id    BIGINT      NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
    lang       TEXT        NOT NULL,
    title      TEXT        NOT NULL DEFAULT '',
    summary    TEXT        NOT NULL DEFAULT '',
    content    TEXT        NOT NULL DEFAULT '',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (post_id, lang)
);
