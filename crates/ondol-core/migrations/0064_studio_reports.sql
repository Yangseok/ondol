-- 일관성 점검 리포트 이력 (D-327).
-- 지금까지는 점검 결과를 화면에 한 번 보이고 버렸다. 성공한 점검만 여기 남긴다.
-- 실행할 때의 예상 토큰·금액을 함께 적는다 — 단가는 나중에 바뀔 수 있어 다시 계산하면 다른 값이 된다.
-- 추가만 한다. 옛 코드는 이 표를 모른 채 그대로 돈다.
-- 되돌리기: 코드만 옛 것으로 돌리면 된다. 표까지 지우려면 `DROP TABLE book_reports;`(지난 리포트가 사라진다).

CREATE TABLE IF NOT EXISTS book_reports (
  id                   BIGSERIAL PRIMARY KEY,
  project_id           BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
  -- 모델이 답한 글 그대로(마크다운). 보일 때 HTML 로 바꾸며 거른다.
  body                 TEXT NOT NULL,
  model                TEXT NOT NULL DEFAULT '',
  est_input_low        BIGINT NOT NULL,
  est_input_high       BIGINT NOT NULL,
  -- 예상 금액(통화 단위의 백만분의 1). 단가를 몰랐으면 셋 다 비운다 — 0 은 "공짜"다.
  est_cost_low_micros  BIGINT,
  est_cost_high_micros BIGINT,
  est_cost_currency    TEXT,
  -- JSON: {"canon": 빠진 설정 수, "summaries": 빠진 요약 수, "episodes": [{"no": 1, "title": "..."}]}
  omitted              TEXT NOT NULL DEFAULT '{}',
  created_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
  CHECK ((est_cost_low_micros IS NULL) = (est_cost_high_micros IS NULL)
     AND (est_cost_low_micros IS NULL) = (est_cost_currency IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_book_reports ON book_reports(project_id, id DESC);
