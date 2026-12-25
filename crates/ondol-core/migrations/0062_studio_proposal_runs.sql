-- 설정 뽑기를 한 회차 (D-325 검수 4).
--
-- 화면은 "설정 뽑기"와 "다시 뽑기"를 가른다. 제안 행이 있는지로 가르면 두 가지가 어긋난다:
-- 뽑았는데 새 카드가 없으면 뽑은 적이 없는 것이 되고(한도를 또 쓰게 한다), 뽑지 않았어도 집필이 남긴
-- 대기 캐논 카드를 버리면 뽑은 것이 된다. 그래서 뽑은 일 자체를 적는다.
-- 추가만 한다. 옛 코드는 이 표를 모른다. 되돌리기: 코드만 돌리면 된다(표를 지워도 잃는 것은 단추 문구뿐이다).
CREATE TABLE IF NOT EXISTS book_proposal_runs (
    node_id    BIGINT PRIMARY KEY REFERENCES book_nodes(id) ON DELETE CASCADE,
    project_id BIGINT NOT NULL REFERENCES book_projects(id) ON DELETE CASCADE,
    ran_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_book_proposal_runs_project ON book_proposal_runs (project_id);

-- 이 표가 생기기 전에 뽑은 회차. 대기 캐논을 버려 생긴 행(버림·판 0·구절 없음)은 뽑은 것이 아니다.
INSERT INTO book_proposal_runs (node_id, project_id)
SELECT DISTINCT node_id, project_id FROM book_proposals
 WHERE node_id IS NOT NULL AND NOT (status = 'dismissed' AND content_version = 0 AND quote = '')
ON CONFLICT (node_id) DO NOTHING;
