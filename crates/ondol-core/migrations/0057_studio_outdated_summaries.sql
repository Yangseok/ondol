-- 예전 편집이 남긴 낡은 요약 비우기 (D-310, 1회).
-- 전에는 사람이 본문을 고쳐도 절 요약이 옛 내용으로 남아 다음 집필 문맥에 들어갔다. 지금은 저장할 때
-- 비우지만, 이미 고쳐 둔 절에는 그 요약이 남아 있다. 요약이 비면 문맥에는 본문 발췌가 대신 들어간다.
--
-- 비우는 조건(모두 만족):
--   ① 요약을 새로 정한 마지막 버전(AI 집필·되돌리기·비우기) **뒤에** 요약 없이 저장된 편집 버전이 있다.
--   ② 그 편집이 바로 앞 버전과 내용이 다르다 — 바꾸지 않고 저장했을 뿐이면 요약은 아직 맞다.
--      줄바꿈 표기(CRLF·LF)만 다른 것도 같은 글이다 — 브라우저 폼은 여러 줄 글을 CRLF 로 보낸다.
--   ③ 지금 요약과 같은 글이 버전 이력에 남아 있다 — 원문이 사라지는 행은 건너뛴다.
--   ④ 본문·요약이 모두 지금과 같은 집필·되돌리기 버전이 **없다** — 있으면 그 요약은 이 본문의 것이다.
--      퇴고 버전은 요약을 물려받을 뿐이라 여기에 치지 않는다.
-- '직접 수정'·'되돌리기'는 i18n 키를 쓰기 전(D-105 이전)의 사유 표기다.
UPDATE book_nodes n
   SET summary = ''
 WHERE n.kind = 'section' AND n.summary <> ''
   AND EXISTS (SELECT 1 FROM book_node_revisions k WHERE k.node_id = n.id AND k.summary = n.summary)
   AND NOT EXISTS (
        SELECT 1 FROM book_node_revisions w
         WHERE w.node_id = n.id AND w.summary = n.summary
           AND replace(w.content, chr(13), '') = replace(n.content, chr(13), '')
           AND (w.source = 'ai' OR w.reason IN ('st.rev.reverted', '되돌리기')))
   AND EXISTS (
        SELECT 1 FROM book_node_revisions e
         WHERE e.node_id = n.id AND e.source = 'human' AND e.summary = ''
           AND e.reason IN ('st.rev.edited', '직접 수정')
           AND e.id > COALESCE((
                SELECT MAX(s.id) FROM book_node_revisions s
                 WHERE s.node_id = n.id AND s.reason <> 'st.rev.late'
                   AND (s.source = 'ai' OR s.reason IN ('st.rev.reverted', 'st.rev.cleared', 'st.rev.reset_kept', '되돌리기'))), 0)
           AND replace(e.content, chr(13), '') IS DISTINCT FROM (
                SELECT replace(p.content, chr(13), '') FROM book_node_revisions p
                 WHERE p.node_id = n.id AND p.id < e.id AND p.reason <> 'st.rev.late'
                 ORDER BY p.id DESC LIMIT 1));
