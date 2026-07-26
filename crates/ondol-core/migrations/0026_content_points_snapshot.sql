-- 글·댓글 적립 포인트 스냅샷 (D-152) — 회수는 "그때 준 만큼"이어야 한다.
--
-- 배경: 글/댓글 삭제 시 **현재 게시판 설정값**(`boards.point_write`/`point_comment`)으로 회수했다.
-- 관리자가 설정을 올리면 예전에 10점 받고 쓴 글을 지울 때 50점이 빠져나가고(사용자 손해,
-- 잔액이 음수까지 내려갔다), 내리면 준 것보다 덜 회수돼 차액이 남는다(무상 적립 경로).
-- 주문 적립을 스냅샷으로 고친 D-140 과 같은 결함이 콘텐츠 포인트에도 있었다.
--
-- 기존 행은 실제 지급액을 알 수 없다 — 지금까지와 **같은 근사**(현재 설정값)로 채워
-- 배포 순간 동작이 갑자기 달라지지 않게 한다. 비회원 글/댓글은 적립이 없었으므로 0.

ALTER TABLE posts ADD COLUMN IF NOT EXISTS points_earned BIGINT NOT NULL DEFAULT 0;
ALTER TABLE comments ADD COLUMN IF NOT EXISTS points_earned BIGINT NOT NULL DEFAULT 0;

UPDATE posts p SET points_earned = b.point_write
FROM boards b
WHERE b.id = p.board_id AND p.user_id IS NOT NULL AND p.points_earned = 0;

UPDATE comments c SET points_earned = b.point_comment
FROM posts p JOIN boards b ON b.id = p.board_id
WHERE p.id = c.post_id AND c.user_id IS NOT NULL AND c.points_earned = 0;
