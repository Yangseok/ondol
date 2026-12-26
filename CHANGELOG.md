# Changelog

뼈대(`ondol-core`)의 **공개 API 변경 기록**이다 — D-081 폐기 정책의 기록부
([DERIVED-SITES.md §4](docs/DERIVED-SITES.md)). 릴리스는 git 태그(`v0.x`)로 하고,
파생 사이트가 업스트림을 머지하기 **전에** 읽어야 할 것만 적는다:
Deprecated(폐기 표시) · Removed(제거) · BREAKING(즉시 파괴) · Added(파생이 쓸 수 있는 새 확장 지점).
기능 변경의 근거와 전체 이력은 [DECISIONS.md](docs/DECISIONS.md)에 있다.

공개 API = `SiteHooks` · `run()`/`build_app()` · `ondol_core::` 재노출 · 핸들러 모듈 `routes()` ·
`AppState` 공개 필드 (D-081). 폐기 표시된 릴리스의 **다음** 릴리스부터 제거할 수 있다(한 버전 유예).

## 미출시 — 집필 스튜디오 원고 보호와 AI 문장 제안 (D-308 ~ D-335)

- **보안**: `/studio/{id}/node/{nid}/revision/{rev}` 가 자기 책 번호에 남의 절·버전 번호를 붙이면 남의 원고를 내보내던 누출을 막았다. 스튜디오를 회원에게 연 파생 사이트는 바로 머지할 것. 복선에도 이 책의 절만 붙는다.
- **버그 수정**: 집필 화면의 스크립트가 도착하기 전에(느린 회선) 친 글이 "저장됨"으로 보이고 저장되지 않던 문제. `studio/node.html` 을 덮어쓴 테마는 원고 폼의 `autocomplete="off"` 를 지켜야 한다 — 없으면 뒤로 돌아왔을 때 브라우저가 되살린 옛 글이 새 글을 덮는다.
- **버그 수정**: AI 퇴고를 마친 절(`reviewed`)과 그 뒤 절이 독자 화면·공개 API 에서 사라지던 문제, 영어·일본어 책의 퇴고가 항상 실패하던 문제.
- **동작 변경**: "이어가기"는 사람이 쓴 글(AI 가 퇴고한 사람 글 포함)을 다시 쓰지 않는다. 콕 집은 재생성은 그대로다. 퇴고한 절도 앞 절이 바뀌면 `stale` 이 된다.
- **동작 변경**: "종료" 뒤 도착한 AI 결과는 본문이 되지 않고 버전 이력에만 남는다. 늦은 목차는 버린다.
- **동작 변경**: 목차를 만드는 사이 글이나 초안을 저장하면 목차를 바꾸지 않고 이유를 보인다. 예전에는 그 글이 버전 이력까지 함께 지워졌다.
- **동작 변경**: AI 퇴고 결과에 장면 구분선이 원문보다 많거나 분량이 두 배를 넘으면 자르지 않고 거부하며, 절 화면에 이유를 보인다. 여러 안·수정 메모·머리말은 본문에서 걷어낸다.
- **동작 변경**: 절 본문은 줄바꿈을 LF 로 맞춰 저장한다. 여러 줄 글을 고치지 않고 저장해도 AI 글·요약이 유지된다.
- **동작 변경**: 본문을 고치면 그 절의 요약이 비고, 다음 집필 문맥과 게시판 요약본에는 본문 발췌가 들어간다.
- **동작 변경**: 게시판·연재로 초안을 보내도 책이 공개되지 않고, 공개 중인 책은 "이어가기"를 눌러도 공개로 남는다.
- **Added**: 마이그레이션 `0057_studio_outdated_summaries`(기동 시 자동 적용, studio) — 예전에 사람이 고친 절에 남은 옛 요약을 한 번 비운다. 원문은 버전 이력에 남아 있고, 확실하지 않은 행은 건드리지 않는다.
- **동작 변경**: 두 탭에서 같은 절을 고치면 늦게 저장한 쪽이 거절되고, 거절된 글은 버전 기록에 남는다. 내용이 있는 절에 빈 글을 저장하지 않으며, 고치지 않은 글을 저장하면 버전도 뒤 절 `stale` 도 생기지 않는다(`stale` 을 풀려면 승인).
- **Added**: 절 초안 자동 저장 API(`POST …/node/{nid}/draft`, `…/draft/discard`), 저장할 때 "뒤 회차에 영향 없음"(`no_downstream_impact`). `…/edit` 는 `X-Requested-With: fetch` 면 JSON 으로 답한다.
- **Added**: 마이그레이션 `0058_studio_drafts`(기동 시 자동 적용, studio) — `book_nodes.content_version` 과 그 값을 올리는 트리거, `book_node_drafts` 표. DB 계정에 트리거를 만들 권한이 필요하다(테이블 소유자면 된다).
- 템플릿 오버레이로 `studio/node.html`·`node_panel.html` 을 바꾼 파생 사이트는 편집 폼에 숨은 칸 `base_version`(`node.content_version`)을 넣어야 충돌을 알아챈다. 없어도 종전처럼 저장되고 서버 로그에 경고가 남는다.
- **BREAKING**: `SectionService::edit` 가 `EditRequest` 를 받고 `Saved`·`Unchanged`·`Conflict`·`EmptyRejected` 를 돌려준다. `book::generate_outline` 이 잡 번호를 받고 `OutlineOutcome` 을 돌려준다. `OutlineGenParams` 에 `manuscript` 가 생겼다. 워커 밖에서 직접 부르던 코드만 해당한다.
- **Added**: `book::{COMPLETE_STATUSES, is_complete_status}`.
- **Added**: 고른 문장 다듬기·늘리기·대사·문체와 이어쓰기 API(`POST …/node/{nid}/assist`, D-317). 원고에는 쓰지 않고 제안만 돌려준다. 화면은 다음 항목에서 붙는다.
- **버그 수정**: 확정 저장과 목차 이동·삽입이 겹치면 한쪽이 500 으로 끝나던 교착, 지워진 절의 자동 저장이 404 대신 500 이던 문제.
- **동작 변경**: 재시도용 짧은 퇴고 프롬프트에서 비평이 만든 지시를 "최우선"으로 올리지 않는다(D-158).
- **BREAKING**: `book::build_review_prompt_minimal` 이 `directive_from_model` 을 받는다.
- **Added**: `book::PromptBible`(모델에 보내는 설정 자료, D-318), `domain::ai_cost::estimate_tokens`.
- **Added**: 버전 비교 API(`GET …/revision/{rev}/diff`, D-319)와 `domain::text_diff`.
- **동작 변경**: 되돌리기가 `base_version` 을 받아 그사이 본문이 바뀌었으면 거절하고, 확정하지 않은 초안을 버전으로 남긴다(D-320). `X-Requested-With: fetch` 면 JSON 으로 답한다. `studio/node.html`·`node_panel.html` 을 덮어쓴 테마는 되돌리기 폼에도 숨은 칸 `base_version`(`node.content_version`)을 넣을 것(없으면 종전처럼 되돌린다). `studio/base.html` 을 덮어썼으면 되돌리기도 JSON 으로 받아 거절을 알릴 것.
- **버그 수정**: 목차 조작이 겹치면 순서 번호가 겹치거나 앞의 이동이 사라지던 문제, 장 삭제·목차 비우기가 확정 저장과 겹치면 500 으로 끝나던 교착(D-321).
- **BREAKING**: `SectionService::revert` 가 `base_version` 을 받고 `Reverted`·`Conflict` 를 돌려준다.
- **템플릿 컨텍스트 추가**: 절 화면의 `volumes`(목차)·`bible`(작가용 바이블)·`draft`(확정하지 않은 초안 또는 null). `outline/status` 의 `content_version`.
- **동작 변경**: 절 화면(`studio/node.html`)이 한 화면 집필로 바뀌었다(D-322) — 회차 목록·원고·바이블/AI/버전 탭, 자동 저장, 고른 문장 AI, 버전 비교, 충돌 풀기, 지운 글 되살리기. 이 화면은 `Cache-Control: no-store` 로 답한다. `/static/studio-write.{css,js}` 를 쓰므로 `STATIC_DIR` 를 따로 두는 사이트는 두 파일을 복사할 것. `studio/node.html` 을 덮어쓴 테마는 예전 화면 그대로 동작한다.
- **동작 변경**: 목차의 본문 모달은 승인·되돌리기·퇴고·다시 쓰기 전에 고친 글을 먼저 저장하고, 저장이 안 되면 그 동작을 하지 않는다. 고친 글을 둔 채 닫으면 묻는다. 답을 받아 다시 그릴 때까지 글 칸은 읽기 전용이다(그사이 친 글이 사라졌다). `studio/base.html` 을 덮어쓴 테마는 `saveFirst`·`unsaved`·`hold` 를 옮겨 올 것.
- **Added**: 자동 저장 API 의 `keep_replaced=1`(D-323) — 충돌을 풀며 저장할 때 덮이는 초안을 버전으로 남긴다.
- **Added**: `keep_replaced=draft`(D-322) — 지운 글을 되살린 뒤 처음 저장할 때 덮이는 초안을 `st.rev.draft` 버전으로 남긴다. 이 버전의 이름을 "되돌리기 전 초안"에서 "덮이기 전 초안"으로 바꿨다. `studio-write.js` 를 복사해 쓰는 사이트는 다시 복사할 것.
- **BREAKING**: `AutosaveRequest` 에 `keep_replaced`(`KeepReplaced`), `DraftRepository` 에 `archive_draft`, `studio_repository` 의 `revision()` 이 `RevisionText` 를 돌려준다.
- **템플릿 컨텍스트 추가**: 절 화면의 `threads`(거두지 않은 복선, `planted_no`)·`review_error`, `node.updated_at`.
- **템플릿 컨텍스트 추가**: 절 화면·패널의 `revs[].current`. `studio/node.html`·`studio/node_panel.html` 을 덮어쓴 테마는 `loop.first` 대신 이 값으로 "현재"를 표시할 것.
- **Added**: 설정 자료의 "AI에 보내지 않기"(D-324) — 작품 바이블의 새 탭과 `POST …/bible/{kind}/{item}/visibility`. 켠 캐논·인물·세계관·플롯 비트·복선과 인물의 칸은 모델에 보내는 어떤 요청에도 들어가지 않는다. 인물에 `secret`(비밀) 칸이 생겼고 처음부터 숨김이다.
- **Added**: 마이그레이션 `0059_studio_ai_visibility`·`0060_studio_ai_hidden_seq`(기동 시 자동 적용, studio) — 설정 표 다섯 개의 `ai_hidden`, `book_characters.secret`·`ai_hidden_fields`, `book_projects.ai_hidden_at`·`ai_hidden_seq`, `book_critiques.hidden_seq`, `book_jobs.hidden_seq`. 추가만 한다. **되돌리기 주의**: 코드만 옛 버전으로 돌리면 숨긴 자료가 다시 모델로 간다(옛 코드는 `ai_hidden` 을 보지 않는다).
- **동작 변경**: 설정 자료를 숨긴 뒤에는 그 전에 받은 비평을 퇴고에 쓸 수 없고(`?err=crit_hidden`), 비평에서 나온 퇴고 잡은 돌리지 않는다 — 지우지 않고 `failed` 로 두며 `last_error` 에 문구 키 `st.review.dropped_hidden` 을 남긴다. 작가가 쓴 지시의 퇴고는 그대로 돈다. 숨긴 복선은 모델의 답으로 닫히지 않는다.
- **동작 변경**: 집필 화면의 "AI가 함께 읽는 것"이 숨기지 않은 설정 자료만 센다. `studio/node.html` 을 덮어쓴 테마는 `bible.*[].ai_hidden`·`threads[].ai_hidden` 으로 같은 처리를 해야 한다.
- **Added**: `book::{CHARACTER_FIELDS, REVIEW_DROPPED_HIDDEN}`, `PromptBible::{has_canon, without_hidden}`.
- **템플릿 컨텍스트 추가**: `studio/bible.html` 의 `threads`(복선 번호·라벨·`ai_hidden`), 캐논·인물·세계관·비트 행의 `ai_hidden`, 인물의 `secret`·`ai_hidden_fields`. `studio/threads.html` 의 복선 행에 `ai_hidden`. `studio/bible.html` 을 덮어쓴 테마는 새 탭이 없어 숨길 수 없다(보내는 동작은 종전과 같다). 인물 폼에 `secret` 칸이 없으면 적어 둔 비밀은 그대로 둔다.
- **Added**: 설정 제안 카드(D-325) — 원고에서 인물·캐논·세계관·복선을 뽑아 카드로 보이고, 작가가 누른 카드만 한 장씩 바이블에 들어간다. 버린 내용은 이름과 설명이 모두 같으면 다시 나오지 않는다. 길: `POST …/node/{nid}/extract`, `GET …/node/{nid}/proposals`, `GET /studio/{id}/proposals`, `POST …/proposals/{card}/accept|dismiss`. 마이그레이션 `0061_studio_proposals`·`0062_studio_proposal_runs`(기동 시 자동 적용, studio, 추가만). 새 템플릿 `studio/proposals.html`·`studio/proposal_text.html`, 새 스크립트 `static/studio-proposals.js`. `studio/node.html` 을 덮어쓴 파생 사이트는 바이블 탭의 `#sp-root`·`#sp-bible` 묶음과 스크립트 줄을 옮겨야 제안이 보인다(옮기지 않아도 집필은 그대로 된다). 스튜디오 메뉴에 "설정 제안"이 생겼다.
- **동작 변경**: 집필 후처리는 작가가 카드에서 버린 사실을 승인 전 캐논으로 다시 쌓지 않는다(D-325).
- **템플릿 컨텍스트 추가**(D-325, 기존 키는 유지): `studio/node.html` 에 `proposal_count`(이 회차의 남은 카드 수)·`proposal_ran`(이 회차에서 뽑은 적이 있는가). 새 `studio/proposals.html` 은 `project`, `episodes[]`(`id`·`no`·`title`·`has_text`·`cards`), `current`(고른 회차, 없으면 null), `ran`, `studio_screen = "proposals"` 를 받는다.
- **동작 변경**: 숨긴 항목과 "같은 이름"을 견줄 때(D-324) 보이지 않는 글자·풀어 쓴 한글 자모·전각/반각 차이를 같은 이름으로 본다(D-325). 더 많이 걸러지는 쪽으로만 바뀐다.
- **주소 이동**(D-326): "복선 추적" 화면이 작품 바이블의 **복선 탭**으로 옮겨졌다. `GET /studio/{id}/threads` 는 `/studio/{id}/bible#threads` 로 보내고(303), 왼쪽 메뉴의 복선 항목은 없앴다. 복선을 더하고·거두고·다시 열고·지우는 `POST /studio/{id}/threads/…` 는 그대로이며 끝나면 복선 탭으로 돌아간다. `/studio/{id}/threads` 로 링크를 건 테마·파생 사이트는 그대로 동작하지만 `…/bible#threads` 로 바꾸기를 권한다.
- **Removed**(D-326): 템플릿 `studio/threads.html`. 이 파일을 덮어쓴 테마는 더 쓰이지 않는다 — 고친 내용은 `studio/bible.html` 의 복선 탭으로 옮길 것. `studio/bible.html` 의 컨텍스트 `threads` 도 없앴다(아래 `story.thread_list` 로 대신한다). `studio/bible.html` 을 덮어쓴 테마는 탭 다섯을 그리도록 고쳐야 관계·사건·복선을 쓸 수 있다.
- **Added**(D-326): 인물 관계·사건 순서·복선의 거둘 회차. 작품 바이블의 탭이 다섯이 됐다(설정 자료·관계·사건·복선·AI에 보내지 않기, 주소 끝 `#relations`·`#events`·`#threads`·`#ai`). 길: `POST …/bible/relation/add`, `…/bible/relation/{item}`, `…/bible/event/add`, `…/bible/event/{item}`, `…/bible/event/{item}/move`, `…/threads/{tid}/due`(모두 JSON). `…/bible/{kind}/{item}/delete`·`/visibility` 의 `kind` 에 `relation`·`event` 가 더해졌다. `…/threads/add` 는 `due_node` 도 받는다.
- **Added**: 마이그레이션 `0063_studio_relations`(기동 시 자동 적용, studio) — `book_relations`, `book_events`, `book_threads.due_node`. 추가만 한다.
- **동작 변경**(D-326): 본문 집필·퇴고·고른 문장 AI 의 프롬프트에 그 절까지의 인물 관계와 사건이 실린다(적어 둔 것이 없으면 프롬프트는 그대로다). 그 절에서 거두기로 한 복선에는 "이번 절에서 회수"가 붙는다. 고른 문장 AI·이어쓰기에도 거두지 않은 복선이 실린다.
- **동작 변경**(D-326): 복선을 "거둠"으로 바꿀 때 회차를 주지 않으면(빈 값 포함) 지금 쓰는 회차가 거둔 회차로 적힌다. 예전에는 비어 있었다. 거둔 회차는 거둔 복선의 줄에서 골라 고친다(`resolved_node`).
- **동작 변경**(D-326): 거둘 회차가 심은 회차보다 앞이면 받지 않는다 — `POST …/threads/add` 는 400, `POST …/threads/{tid}/due` 는 400 `early`.
- **동작 변경**(D-326): 관계·사건의 글자 상한(관계의 말·사건 이름 200자, 덧붙임 500자, 이야기 속 언제 100자). 넘으면 400 `long`.
- **동작 변경**(D-326): 집필 화면의 "AI가 함께 읽는 것"에 그 회차에 보내는 관계·사건의 수가 더해졌다(컨텍스트 `sent_relations`·`sent_events`). `studio/node.html` 을 덮어쓴 테마에는 보이지 않는다.
- **Removed**(D-326): 옛 복선 화면의 번역 키 `st.threads_heading`·`st.threads_tip`·`st.threads_desc`·`st.resolve_tip`·`st.planted_tip`·`st.planted_prefix`·`st.resolved_prefix`·`st.resolved_at_ph`·`st.no_threads`. 테마가 이 키를 쓰면 키 이름이 그대로 보인다.
- **동작 변경**(D-326): 설정 제안 카드가 관계·사건도 받는다(`kind` `relation`·`event`). 받기의 답에 409 `character`(설정 자료에 없는 인물)가 더해졌다. 예전에는 형식이 틀린 것으로 세어 버렸다.
- **BREAKING**(D-326): `book::load_writing_context` 가 절 번호(`node_id`)를 받는다. `book::{SectionInput, ReviewInput}` 에 `relations`·`events`, `WritingContext` 에 `relations`·`events`·`open_threads`, `Omitted` 에 `relations`·`events`, `Budget` 에 `story_cap` 칸이 생겼다 — 이 구조체를 직접 만드는 파생 사이트는 칸을 채워야 한다. `book::ProposalKind` 에 `Relation`·`Event` 가 생겼다(`ALL` 은 여섯) — 빠짐없이 가르는 `match` 는 가지를 더해야 한다.
- **Added**(D-326): `domain::storyline`(`Start`, `effective_relations`, `event_visible`, `thread_overdue`, `current_episode`), `PromptBible::{relations_at, events_at, open_threads_at, hides}`.
- **템플릿 컨텍스트 추가**(D-326): `studio/bible.html` 의 `story` — `episodes[]`(`id`·`no`·`title`), `current`·`at`(지금 쓰는 회차·관계 탭의 기준 회차, 없으면 null), `pairs[]`(`from_id`·`to_id`·`from_name`·`to_name`·`steps[]`: `id`·`label`·`note`·`state` now|past|later|lost·`start_no`·`start_node`·`ai_hidden`), `events[]`(`id`·`title`·`note`·`story_time`·`state` shown|later|lost·`episode_no`·`node_id`·`ai_hidden`), `threads.{late,now,rest,done}[]`(`id`·`label`·`open`·`planted_no`·`resolved_no`·`resolved_node`·`due_node`·`due_no`·`from_no`·`ai_hidden`), `thread_list[]`(`id`·`label`·`ai_hidden`). `characters[]` 에 `relation_count`. 주소의 `?at={절 번호}` 가 관계 탭의 기준 회차를 바꾼다.
- **동작 변경**(D-327): 집필 뒤의 요약·연속성 검사 호출도 책 주인의 일일 한도(`AI_DAILY_LIMIT`)에 센다. **같은 분량을 써도 한도가 약 두 배 빨리 닳는다** — 한도를 빠듯하게 둔 사이트는 값을 올릴 것. 본문을 쓴 뒤 한도가 끝나면 본문은 저장하고 책을 멈춘다(`review_reason` = `st.rr.pp_quota`). 다음에 "이어가기"를 누르면 그 절은 본문을 두고 요약만 한다. 요약만 하다가 모델이 실패하면 사유가 `st.rr.pp_retry` 가 되고 다음에도 요약만 한다. 그사이 앞 절이 바뀌었으면 그 절도 `stale` 이 되어 본문부터 다시 쓴다.
- **동작 변경**(D-327): 일관성 점검이 모델의 창을 넘는 자료를 뺀다. 예전에는 늘 전부 보냈다. 창에 들면 지금도 전부 간다. 넘치면 회차 요약은 앞쪽부터, 캐논은 나중에 적은 것부터 빼고 무엇을 뺐는지 화면에 보인다. 창은 관리자 ▸ AI 모델 관리의 컨텍스트 크기다 — 실제보다 작게 적어 두었으면 고칠 것.
- **동작 변경**(D-327): 점검은 한 책에서 한 번에 하나만 돈다(도는 중이면 `/report?err=busy`). 답을 기다리는 동안 설정을 숨기면 결과를 저장하지 않는다(`?err=hidden`).
- **Security**(D-327): 리포트 화면이 모델이 쓴 그림·틀·스타일을 버린다 — 화면을 여는 것만으로 바깥 주소를 부르지 않는다. `book::render_report_html` 의 결과에서 `img` 등이 사라지고 링크에 `nofollow` 가 붙는다.
- **동작 변경**(D-327): `POST /studio/{id}/report/run` 이 화면을 바로 그리지 않고 303 으로 결과 화면에 보낸다. 성공한 점검만 저장한다.
- **Added**(D-327): 마이그레이션 `0064_studio_reports`(기동 시 자동 적용, studio) — `book_reports`. `0065_ai_preset_prices` — `ai_presets.price_in_micros`·`price_out_micros`·`price_currency`. `0066_studio_report_hidden_seq`(studio) — `book_reports.hidden_seq`. 추가만 한다. 단가를 적지 않으면 금액 없이 토큰만 보인다.
- **Added**(D-327): 길 `GET /studio/{id}/report/{번호}`, `POST /studio/{id}/report/{번호}/delete`, `GET /studio/{id}/estimate`. 템플릿 `studio/report_view.html`·`studio/estimate.html`·`studio/estimate_dialog.html`, 정적 파일 `static/studio-report.css`·`static/studio-estimate.js`(`STATIC_DIR` 를 따로 두는 사이트는 복사할 것).
- **동작 변경**(D-327): 집필·재개·퇴고·비평·비평 적용 단추를 누르면 예상 비용을 보이는 확인 창이 먼저 뜬다. `studio/outline.html`·`dashboard.html`·`node.html`·`node_panel.html` 을 덮어쓴 테마는 예전처럼 바로 시작한다 — 쓰려면 폼에 `data-est` 를 붙이고 `studio/estimate_dialog.html` 을 넣을 것.
- **템플릿 컨텍스트 변경**(D-327): `studio/report.html` 이 `est`(예상 또는 null)·`reports[]`·`notice`(`fail`·`quota`·`ai`·`busy`·`hidden`·빈 값)를 받는다. 예전의 결과 값(`report`·`report_html`)은 `studio/report_view.html` 이 받는다(`rep`·`mentioned[]` 와 함께). `studio/report.html` 을 덮어쓴 테마는 결과가 보이지 않으므로 새로 맞출 것.
- **동작 변경**(D-327): 관리자 AI 프리셋 폼에 `price_in`·`price_out`·`price_currency` 가 생겼다. 이 칸이 없는 옛 폼으로 저장하면 적어 둔 단가를 그대로 둔다.
- **Added**(D-327): `domain::ai_cost`(`ModelPrice`, `CallPlan`, `CostRange`, `estimate_cost`, `add_cost`, `parse_price`, `price_text`), `ai::preset_price`.
- **Removed**(D-327): 번역 키 `st.report_title`·`st.report_desc`·`st.run_report`·`st.report_hint`·`st.report_result`·`st.analyzing`·`st.banner.report_no_model`·`st.banner.report_fail`.
- **Added**(D-328): 원고 가져오기(TXT·마크다운)와 TXT·EPUB·DOCX 내보내기. 길 `GET·POST /studio/{id}/import`, `POST /studio/{id}/import/preview`, `GET /studio/{id}/export/{txt,epub,docx}`. 가져온 회차는 목차 맨 끝에 붙고 사람 글로 보호된다. 마이그레이션은 없다.
- **동작 변경**(D-328): 전체 공개 중인 책에 원고를 가져오면 공개 범위(`published_upto`)를 그때 있던 회차 수로 정한다. 가져온 회차는 작가가 범위를 늘려야 공개된다. 제목은 공개 중인 책이면 바로 독자 목차에 보인다.
- **동작 변경**(D-328): 발행 화면의 공개 절 수 0 은 "공개한 회차 없음"이다. 예전에는 0 을 저장하면 전체 공개가 됐다. 빈칸은 그대로 전체 공개다. `studio/publish.html` 을 덮어쓴 테마는 `upto` 칸의 `min` 을 0 으로 하고 값이 0 일 때도 그대로 보일 것 — 빈칸으로 보이면 저장할 때 전체 공개가 된다.
- 템플릿 `studio/transfer.html` 이 새 파일 `/static/studio-transfer.{css,js}` 를 쓴다(D-328) — `STATIC_DIR` 를 따로 두는 사이트는 두 파일을 복사할 것. `studio/base.html`·`node.html`·`proposals.html` 을 덮어쓴 테마는 메뉴에 `/studio/{id}/import` 링크를 넣어야 화면에 들어갈 수 있다.
- **Added**(D-328): `domain::manuscript`(`SplitRule`, `split_manuscript`, `SplitManuscript`), `book::{decode_text, import_base, lock_for_import, import_sections, load_export_book, render_txt, render_epub, render_docx}`.
- **테스트 환경**(D-328): `cargo test` 와 스튜디오 E2E 에 `epubcheck` 가 필요하다(macOS `brew install epubcheck`, CI·리눅스 `scripts/install-epubcheck.sh`). 서버를 돌리는 데는 필요 없다.
- **Added**(D-329): `SiteHooks::minutely`(기본 구현 있음) — 1분 주기의 사이트 전용 작업. 여러 인스턴스가 동시에 돌리지는 않지만 1분에 여러 번 불릴 수 있으니 두 번 돌아도 결과가 같게 쓴다. 40초를 넘기면 버려진다(D-330). 기존 사이트는 고칠 것이 없다.
- **Added**(D-329): `ondol_core::studio::{StudioProject, ProjectFull}` — 사이트의 핸들러가 스튜디오 권한과 책의 주인을 확인하는 추출기. 경로의 책 번호 이름은 `{id}` 여야 한다.
- **Added**(D-329): 템플릿 자리 `studio/site_nav.html` — 작품 메뉴에 사이트 항목을 넣는다. 코어에서는 비어 있다. `studio/base.html`·`node.html`·`proposals.html` 을 덮어쓴 테마는 "내 책 목록" 뒤에 `{% include "studio/site_nav.html" %}` 를 넣어야 나온다.
- **Added**(D-330): `sites/studio` 에 작업대(`/desk/{id}`) — 회차 상태, 하루 목표와 기록, 일정표. 표 셋은 그 사이트의 `init_db` 가 만들고 코어 스키마는 그대로다. 화면을 보려면 `SITE_TEMPLATE_DIR`·`SITE_I18N_DIR` 를 `sites/studio` 의 폴더로 둘 것(`sites/studio/.env.studio.example`).
- **Added**(D-330): `maintenance::run_site_minutely_within`(시간 제한을 받는 시험용 입구). `StudioProject` 는 `#[non_exhaustive]` 다 — 밖에서 분해할 때 `..` 를 붙인다.
- **보안**(D-331): 공개 범위를 정해 연재하는 책에서 공개한 절을 지우거나 비공개 절을 앞으로 옮기면, 공개한 적 없는 절이 독자 화면과 공개 API 에 열리던 문제를 막았다. 목차를 고칠 때마다 범위를 다시 센다. 이미 열린 절은 되돌리지 않으므로 연재 중인 책은 발행 화면에서 회차 수를 확인할 것.
- **동작 변경**(D-331): 목차를 새로 만들거나 비우면 정해 둔 공개 범위가 0 이 된다. 제한 없이 공개하는 책은 그대로다.
- **동작 변경**(D-331): `SiteHooks::minutely` 가 받는 `state` 의 `pool`·`db` 는 훅 전용 풀(커넥션 셋)이다. 문장은 30초, 잠금 기다림은 10초에서 끊긴다.
- **Added**(D-331): `book::boundary_after`, 템플릿 자리 `studio/site_publish.html`(발행 화면). `studio/publish.html` 을 덮어쓴 테마는 리더 공개 폼 뒤에 `{% include "studio/site_publish.html" %}` 를 넣어야 나온다.
- **Added**(D-331): `sites/studio` 에 예약 공개와 가상 독자. 표 셋은 그 사이트의 `init_db` 가 만든다.
- **동작 변경**(D-332): `AI_DAILY_LIMIT` 를 적지 않으면 **한도가 없다**. 예전 기본값은 50 이었다. **가입이 열려 있거나 회원에게 AI 를 연 사이트는 숫자를 적을 것.** `unlimited`(대소문자 무시)와 빈 값도 한도 없음, `0` 은 그대로 AI 금지다. 쓴 횟수는 한도가 없어도 센다.
- **동작 변경**(D-332): `AI_DAILY_LIMIT` 에 읽을 수 없는 값(음수, 소수, 글자)이 있으면 기동하지 않는다. 예전에는 조용히 50 이 되었다. 머지하기 전에 `.env` 를 확인할 것.
- **BREAKING**(D-332): `Config.ai_daily_limit` 와 `ai::{consume_quota, metered, resolve_writer_metered}` 가 받는 한도의 타입이 `u32` 에서 `config::AiDailyLimit`(`Unlimited`·`Calls(n)`)로 바뀌었다. `today_usage(..) >= limit` 로 견주던 곳은 `limit.reached(used)` 로 고칠 것. `compose.html` 의 `ai_limit` 는 한도가 없으면 null 이다.
- **동작 변경**(D-332): 발행 화면을 연 뒤 공개 설정이 바뀌었으면 저장하지 않고 지금 값과 저장하려던 값을 보인다. `studio/publish.html` 을 덮어쓴 테마는 리더 공개 폼에 숨은 칸 `was_public`(`1`·`0`)과 `was_upto`(개수 또는 빈 값), 폼 위에 `reader_changed` 를 넣어야 한다. 두 칸이 없으면 예전처럼 덮어쓰고 경고 로그를 남긴다.
- **동작 변경**(D-332): 절을 지우거나 옮겨 공개 범위가 줄면 목차 화면이 몇 개에서 몇 개로 줄었는지 말한다(`range_shrunk`). `studio/outline.html` 을 덮어쓴 테마는 이 값을 보여야 나온다.
- **버그 수정**(D-332): 어두운 테마에서 스튜디오 폼의 입력 칸 글자가 보이지 않던 문제. 바탕이 `--c-surface`, 안내 글자가 `--c-muted` 를 따른다.
- **BREAKING**: 재노출하는 `ondol_core::zip` 이 2 에서 9 로 올랐다(D-333, 보안 권고). `ZipFile::name()` 이 `Result<Cow<str>>` 를 돌려준다. 직접 쓰는 사이트만 해당한다.
- **동작 변경**(D-335): 모든 스튜디오 화면이 같은 틀(왼쪽 메뉴 띠, 접기 단추)을 쓴다. 새 파일 `static/studio-frame.{css,js}`, `templates/studio/{rail,left_head,folds}.html`. `STATIC_DIR` 를 따로 두는 사이트는 새 두 파일과 바뀐 `studio-write.{css,js}`·`studio-proposals.js`·`studio-transfer.css` 를 복사할 것.
- **BREAKING**(D-335, 템플릿): `studio/base.html` 의 클래스 `.studio-app`·`.studio-side`·`.studio-nav`·`.studio-main` 이 없어지고 `.sw`·`.sw-rail`·`.sw-main` 이 대신한다. 블록 `studio` 는 그대로이고 `studio_title`·`studio_top`·`studio_list` 가 더해졌다. `studio/base.html`·`node.html`·`outline.html`·`proposals.html` 을 덮어쓴 테마는 새 틀로 다시 만들 것. `studio/site_nav.html` 은 메뉴 띠에 맞게 아이콘과 글자를 넣고 `active` 대신 `aria-current="page"` 를 쓴다.
- **Removed**(D-335): 목차의 옆 패널 — `GET …/node/{nid}/panel`, 템플릿 `studio/node_panel.html`, `openNodePanel`. 집필 화면(`…/node/{nid}`)으로 링크할 것. 이 문서의 위 항목에서 `node_panel.html` 을 말하는 것은 더 해당하지 않는다.
- **동작 변경**(D-335): "설정 제안" 화면이 "원고에서 설정 찾기"가 되어 작품 바이블의 탭으로 옮겨졌다. 주소 `/studio/{id}/proposals` 는 그대로다. 왼쪽 메뉴의 항목은 없앴다. 목차의 "본문 보기"는 "집필 화면 열기", AI 가 쓰는 단추는 "AI로 쓰기"가 됐다.
- **템플릿 컨텍스트 추가**(D-335): 목차·집필·찾기 화면의 `list_all`·`list_done`(절 수·끝난 절 수), 작품 바이블과 찾기 화면의 `cards_total`(책 전체의 남은 카드 수).
- **Removed**(D-335): 쓰지 않게 된 번역 키 약 40개(`st.*`, 옛 메뉴·패널·제안 화면의 것). 테마가 쓰면 키 이름이 그대로 보인다.

## 미출시 — 이메일 변경 확인 대기 · 앱 생성 PRG (D-306, D-307)

- **Added**: 마이그레이션 `0056_email_change_pending`(기동 시 자동 적용) — `email_tokens` 에 `new_email`·`created_at`. 기존 행·`users.email_verified` 는 바뀌지 않는다.
- **동작 변경**: `/profile` 에서 새 이메일을 넣으면 바로 저장하지 않고 새 주소로 확인 링크(`/profile/email/confirm?token=`)를 보낸다. 대기 중 표시·다시 보내기(`POST /profile/email/resend`)·취소(`POST /profile/email/cancel`). `profile.html` 을 덮어쓴 테마는 `pending_email`(email·expires_at) 블록을 넣을 것(없으면 대기 사실이 화면에 안 보인다). 비우기·대소문자만 바꾸기는 즉시 반영. 형식이 틀리거나 남이 쓰는 주소는 거부.
- **Added**: 메일 시나리오 `email_change`(새 주소로 링크, `{{link}}`)·`email_changed`(옛 주소로 알림, `{{new_email}}` 가림) — `/admin/mail/templates` 에서 편집. `MAIL_SCENARIOS` 길이가 4→6.
- **동작 변경**: 관리자 `/admin/members/{id}` 에서 **자기** 이메일은 못 바꾼다(`?error=email_self`). 남의 이메일 변경은 감사 로그(`member_email_change`)에 남고, 그 회원의 확인 대기를 지운다.
- **동작 변경**: 카카오·구글 소셜 가입은 제공자가 확인한 이메일만 받는다(`is_email_verified`/`email_verified` 가 true 가 아니면 빈 이메일로 가입).
- **동작 변경 (PRG)**: `POST /developer/apps`·`/admin/api/apps`·`/developer/apps/{id}/rotate`·`/developer/apps/{id}/webhooks` 가 시크릿 화면을 바로 그리지 않고 303 으로 목록 GET 에 보낸다. 시크릿은 그 GET 에서 한 번만 보이고(`Cache-Control: no-store`) 새로고침하면 사라진다. `admin/api_apps.html` 을 덮어쓴 테마는 재발급 폼에 숨은 칸 `from=admin` 을 넣을 것(없으면 재발급 뒤 `/developer/apps` 로 간다). 폼 POST 응답 본문에서 시크릿을 읽던 스크립트는 리다이렉트를 따라가야 한다.

## 미출시 — 앱별 동의 생략 (D-305)

- **Added**: 마이그레이션 `0055_api_client_skip_consent`(기동 시 자동 적용, 기본 꺼짐). `/admin/api/{id}/settings` 에 "동의 생략" 체크박스 — `admin/api_app_settings.html` 을 덮어쓴 테마는 `skip_consent` 체크박스를 넣을 것(없으면 저장할 때마다 꺼진다).
- **동작 변경**: `GET /oauth/authorize` 가 OIDC `prompt` 를 읽는다 — `consent` 는 언제나 동의 화면, `none` 은 화면 없이 code 또는 `error=login_required|consent_required|access_denied`. 동의 생략을 켜지 않은 앱의 동작은 `prompt` 를 빼면 그대로다.

## 미출시 — Ondol 을 로그인 제공자로: OIDC userinfo · 앱별 로그인 허용 그룹 (D-304)

- **Added**: `GET|POST /api/oauth/userinfo`(OIDC Core §5.3) — `require_api` 뒤. 신원 스코프 `openid profile email` 은 앱 허용 스코프에 없어도 사용자 위임에서 부여된다.
- **Added**: 마이그레이션 `0054_api_client_login_groups`(기동 시 자동 적용) + 관리 화면 `/admin/api/{id}/settings`(redirect_uri · 로그인 허용 그룹). 새 템플릿 `admin/api_app_settings.html`, `oauth/denied.html`.
- **동작 변경**: `/api/oauth/token` 이 `Authorization: Basic`(client_secret_basic)도 받는다(본문과 섞으면 400). 기밀 클라이언트의 코드 교환은 PKCE 를 써도 `client_secret` 이 필요하다(BREAKING — 기밀 앱이 시크릿 없이 PKCE 만 보내던 경우). 외부 앱의 로그인 허용 그룹으로 쓰이는 그룹은 `/admin/roles` 에서 삭제되지 않는다(FK RESTRICT). `admin/api.html` 을 덮어쓴 테마는 행마다 "설정" 링크(`/admin/api/{id}/settings`)를 넣을 것.

## 미출시 — 관리자 로그인 유도 · 게시글 다국어 (D-289, D-290)

- **동작 변경**: 비로그인 `GET /admin*` 이 홈(`/`) 대신 `/login?next=<경로>` 로 간다. 로그인 뒤 원래 경로로 돌아간다(탭마다 따로, D-295). 로그인한 비권한자는 그대로 홈. 이미 로그인한 채 `/login` 을 열면 `next`(또는 `/`)로 넘어간다. `login.html` 을 덮어쓴 테마는 숨은 칸 `next` 를 넣을 것.
- **Added**: 게시글 번역 `post_translations` + `/post/{id}/translate`(AI 초안 `/translate/ai`), 태그 표시 이름 `tag_translations` + `/admin/tags`.
- **Added**: `handlers::localize::{overlay_posts, pick_owned, post_text, all_post_texts, save_post_text, post_search_or, tag_labels, tag_items, TagItem, PostText}` — 파생 사이트의 자체 목록도 표시 언어로 덧씌울 수 있다. `handlers::admin_login_gate`.
- **동작 변경**: `/admin/posts` 목록의 제목이 공개 글 대신 관리자 상세 `/admin/posts/{id}` 로 간다(D-292). 공개 글은 새 창 아이콘 열. `admin/posts.html` 을 덮어쓴 테마는 열이 하나 늘었다.
- **Added**: 관리자 글 수정 `/admin/posts/{id}/edit`(D-293). `POST /post/{id}/edit`·`/attachment/{id}/delete` 가 `?back=admin` 을 받는다. 글 폼 본문이 `partials/post_form_body.html` 로 분리됐다 — `post_form.html` 을 덮어쓴 테마는 그대로 동작한다.
- **버그 수정**: 태그·표지 칸이 없는 폼(블로그형이 아닌 스킨)으로 글을 고치면 태그가 지워지던 문제(D-293). 파생 사이트에서 이미 사라진 태그는 되살아나지 않는다.
- **템플릿 컨텍스트 추가**(기존 키는 유지): 글 보기 `post_lang`·`can_translate`·`tag_items`, 목록 `tag_cloud[].label`, 태그 목록 `active_tag_label`. 스킨이 태그를 직접 그린다면 `tag.value`(링크)와 `tag.label`(표시)을 나눠 쓸 것.

## 미출시 — 보안 수정 (D-288)

- **보안**: `/post/{id}.md` 가 내부 게시판(D-246) 글을 비회원에게 내보내던 누출을 막았다. 내부 게시판을 쓰는 파생 사이트는 바로 머지할 것. AI 작문의 참고 글 조회도 내부 글을 제외한다.
- **Added**: `handlers::sanitize_html` — 파생 사이트의 자체 글쓰기 화면이 코어와 같은 정화 정책을 쓴다.

## [Unreleased]

### BREAKING — 게시판 운영을 `/admin/posts` 로 이전 (D-287)
- `post::routes()` 에서 `POST /post/{id}/move`, `POST /post/{id}/copy` **제거** — 대체: `POST /admin/posts`
  (`action=move|copy`, `target_board_id`). 핸들러 `post::move_post`/`copy_post` 도 없앴다.
  공개 UI 를 없애는 변경이라 유예 없이 제거했다. 해당 URL 로 폼을 올리는 오버레이는 404 가 된다.
- `POST /admin/posts` 는 `action` 필수(`delete|move|copy|notice_on|notice_off`). 없으면 삭제가 아니라 무동작이다 —
  `admin/posts.html` 을 오버레이한 사이트는 삭제 버튼에 `name="action" value="delete"` 를 붙인다.
- 글쓰기·수정 폼의 `is_notice` 는 무시한다. 공지는 `/admin/posts` 에서만 바뀌고, 글 수정은 기존 값을 유지한다.
  템플릿 컨텍스트의 `can_notice` 도 없앴다(`{% if can_notice %}` 는 거짓으로 평가되어 오류는 없다).

### Deprecated (다음 릴리스에서 제거 가능, D-287)
- `post_view.html` 컨텍스트의 `move_boards` — 항상 빈 목록이다. 대체: `can_manage_board`(글 관리 링크 노출).

### Added — 글 운영 (D-287)
- 가드 `handlers::guard::{AdminEntry, BoardDesk}` · 템플릿 컨텍스트 `can_manage_posts`.
  `board_managers` 담당자는 이제 `/admin` 과 `/admin/posts`(자기 게시판만)를 쓴다.
  파생 테마가 헤더를 오버레이했다면 관리자 링크 조건에 `or can_manage_posts` 를 더한다.

### Removed — v0.2.0 에서 폐기 표시한 것, 유예 만료 (D-286)
- `AppState.ai_quota` 필드와 `handlers::ai::AiQuota` — 대체: `ai::consume_quota` / `ai::metered` (D-149).
  `AppState` 를 직접 조립하는 파생 테스트 하네스가 있다면 그 필드 한 줄을 지운다.
- `book::readable_sections` — 대체: `book::readable_for_viewer` (D-149)
- `security::new_captcha` / `security::verify_captcha` — 대체: `security::captcha_challenge` /
  `security::captcha_verify` (D-091, 프로바이더 선택제)

### Added — 파생 사이트 시드 툴킷 (D-286)
- `demo::{ensure_group, ensure_board, BoardSpec, board_is_empty, admin_id, seed_member, insert_posts,
  PostSeed, insert_comments, backfill_covers, set_setting_once, activate_theme_once}` —
  사이트 크레이트 10벌이 각자 복붙해 들고 있던 시드 골격. 기존 `demo::seed_headless_api_client` 는 그대로다.
- `demo::member_profile_json` — `/profile.json?nick=` 회원 프로필 JSON 핸들러(D-132). 사이트가
  `routes()` 에서 마운트한다. DB 오류를 삼키지 않고 500 으로 올린다(예전 사이트 사본은 `found:false` 로 삼켰다).

## [0.2.0] — 2026-08-18

### Deprecated (다음 릴리스에서 제거 가능)
- `AppState.ai_quota` · `handlers::ai::AiQuota` (D-149)
- `book::readable_sections` (D-149)
- `security::new_captcha` / `security::verify_captcha` (D-091)

### Highlights
- 모바일 채팅(Expo 앱 + 채팅 백엔드, 로비 모델) · 파생 사이트 포트폴리오 20벌 · ML 분류·탐지 ·
  예약·예매 + PG 결제 · i18n 전면화(ko/en/ja) · 다중 인스턴스 하드닝 · SNS 마케팅 자동화 · 설치 마법사
- `SiteHooks` 확장 지점 추가: `payment_gateways()` · `oauth_providers()` · `extra_capabilities()` (D-164, 기본 구현 제공)
- 선택 도메인 feature flag (D-163) — 파생은 필요한 도메인만 켠다

## [0.1.1] — 2026-07-05
- 소셜 로그인 + 구조 리팩터링 캠페인 (D-080~D-089)

## [0.1.0] — 2026-07-03
- 첫 공개 릴리스
