# 데모 콘텐츠 — `sites/main` 전용

> 기획: [docs/main-renewal](../../../docs/main-renewal/) · 패리티 규칙: [05](../../../docs/main-renewal/05-parity.md)

`demo::seed_all()` 이 `include_str!` 로 임베드해 읽는 **데이터 파일**이다. Rust 코드가 아니라
콘텐츠라 여기 따로 둔다 — 교정·증량·번역이 코드 변경 없이 된다.

## 파일

```
users.toml        회원 12
posts/
  free.toml       자유게시판
  qna.toml        질문답변
  gallery.toml    갤러리 (첨부 사진)
  forum.toml      토론
  magazine.toml   매거진 (cover_image · summary · tags)
  blog.toml       블로그 (cover_image · summary · tags)
shop.toml         상품
reserve.toml      공연·전시 + 회차
wiki.toml         위키 문서 (상호 [[링크]])
books.toml        책
banners.toml      홈 하단 배너
photos/           위 항목이 참조하는 사진 (테마 자산의 사본)
```

**테마 자산(`themes/<id>/assets/photos`)을 런타임에 읽지 않는다** — 테마는 교체 가능한
패키지라 사라질 수 있다. 사본을 여기 두고, 시드가 `state.files.save()` 로 `uploads/` 에 넣는다.

## 스키마

```toml
# posts/*.toml
[[post]]
author      = "진우"          # users.toml 의 nickname. 생략하면 손님 글
title       = "..."
category    = "후기"           # boards.categories 안의 값
body        = """..."""        # HTML 아님 — 시드가 문단을 <p> 로 감싼다
days_ago    = 2                # 작성 시각 = now - days_ago (분 단위는 시드가 흩는다)
likes       = 218              # posts.likes 에 그대로 (post_votes 는 만들지 않는다 — D-238)
views       = 3120             # posts.hit
cover       = "magazine-1.webp"  # 선택. posts.cover_image (매거진·블로그)
summary     = "..."              # 선택. posts.summary
tags        = ["개발", "회고"]   # 선택. post_tags
attachments = ["re-2.webp"]      # 선택. attachments (갤러리)
notice      = true               # 선택. posts.is_notice

[[post.comment]]
author   = "서연"
body     = "..."
days_ago = 1
parent   = 0                   # 선택. 같은 글 안 댓글의 1-기반 순번 → 대댓글
```

## 규칙

- **미리보기와 한 몸이다.** `docs/main-renewal/preview.html` 에 보이는 제목·작성자·추천수는
  여기 값 그대로다. 한쪽만 고치면 홈 패리티 스펙(`e2e/tests/home-parity.spec.ts`)이 깨진다.
- **본문은 번역하지 않는다.** 사용자 콘텐츠이므로 `DEFAULT_LANG` 한 벌
  ([04 §3](../../../docs/main-renewal/04-seed-data.md)). 매거진 일부만 영어·일본어로 쓴다.
- **분포는 일부러 비대칭이다** — 추천은 롱테일, 댓글 0건인 글이 40%, 헤비 작성자 3명이 절반.
  균일하면 채워도 가짜로 보인다([04 §5](../../../docs/main-renewal/04-seed-data.md)).
- **파생 사이트는 이 폴더를 지운다.** `init_db()` 의 `demo::seed_all()` 한 줄과 함께.
- **파일의 첫 항목이 가장 새 것이다.** 상품·책 목록은 `created_at DESC` 라, 로더가 뒤로 갈수록
  오래된 시각을 준다. 위에서부터 읽는 사람의 기대와 화면이 같아진다.
- `users.toml` 의 `bio` 는 **코어 스키마에 대응 컬럼이 없다.** 데이터를 쓰는 사람이 인물의
  목소리를 일관되게 유지하도록 파일에만 남겨 둔 메모다(로더가 무시한다).
