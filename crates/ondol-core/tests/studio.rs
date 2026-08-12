//! `studio` 기능이 켜져 있을 때만 도는 테스트 (D-163).
#![cfg(feature = "studio")]

//! AI 저작 스튜디오 (D-070) — 권한 게이트·프로젝트 생성/모델시드·기획 저장·접근 격리.

mod common;
use common::{location, uniq, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn non_studio_member_cannot_enter() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 권한 없는 일반 회원
    let res = app.cget(&u.client, "/studio").await;
    assert_ne!(res.status(), 200, "Studio 권한 없으면 진입 불가(리다이렉트)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn admin_creates_project_with_model_seed() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await; // 관리자는 Studio 자동 보유
    assert_eq!(app.cget(&admin.client, "/studio").await.status(), 200, "관리자 진입");

    let res = app
        .post_form(
            &admin.client,
            "/studio",
            "/studio/new",
            &[
                ("title", "QA소설"),
                ("kind", "fiction"),
                ("genre", "SF"),
                ("topic", "주제 아이디어"),
                ("model_preset", "mix"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let loc = location(&res);
    assert!(loc.ends_with("/plan"), "생성 후 기획으로: {loc}");
    let pid: i64 =
        loc.trim_start_matches("/studio/").trim_end_matches("/plan").parse().expect("pid");

    // (D-071) 모델 시드 폐지 — 프로젝트 생성은 별도 모델 설정을 만들지 않는다.

    // 입력한 한 줄 아이디어는 seed(씨앗)로 보관되고 synopsis는 비어 있어야(AI가 채움)
    let (seed, syn): (String, String) =
        ondol_core::sqlx::query_as("SELECT seed, synopsis FROM book_projects WHERE id=$1")
            .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(seed, "주제 아이디어", "아이디어는 seed로 저장");
    assert_eq!(syn, "", "synopsis는 비어 둠");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn plan_save_persists() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "초안"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();

    let syn = format!("시놉시스 {}", uniq());
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/plan"),
            &format!("/studio/{pid}/plan"),
            &[
                ("title", "고친 제목"),
                ("kind", "nonfiction"),
                ("logline", "한 줄"),
                ("target_chars", "120000"),
                ("synopsis", syn.as_str()),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (title, kind, tc, s): (String, String, i64, String) = ondol_core::sqlx::query_as(
        "SELECT title, kind, target_chars, synopsis FROM book_projects WHERE id=$1",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(title, "고친 제목");
    assert_eq!(kind, "nonfiction");
    assert_eq!(tc, 120000);
    assert_eq!(s, syn);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn outline_manual_edit_and_delete() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "목차책"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();

    // 목차 노드 직접 삽입(장 + 절)
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let sec: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, brief)
         VALUES ($1,$2,1,1,'section','옛 제목','옛 brief') RETURNING id",
    )
    .bind(pid)
    .bind(chap)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/outline")).await.status(), 200);

    // 절 수정
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/outline/node/{sec}"),
            &format!("/studio/{pid}/outline"),
            &[("title", "새 제목"), ("brief", "새 brief")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (t, b): (String, String) =
        ondol_core::sqlx::query_as("SELECT title, brief FROM book_nodes WHERE id=$1")
            .bind(sec)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(t, "새 제목");
    assert_eq!(b, "새 brief");

    // 절 삭제
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/outline/node/{sec}/delete"),
            &format!("/studio/{pid}/outline"),
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_nodes WHERE id=$1")
            .bind(sec)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 0, "절 삭제됨");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn write_start_enqueues_sections() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "집필QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    // 장 + 섹션 2개(pending) 삽입
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for (oi, t) in [(1, "1절"), (2, "2절")] {
        ondol_core::sqlx::query(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, status) VALUES ($1,$2,$3,1,'section',$4,'pending')",
        )
        .bind(pid)
        .bind(chap)
        .bind(oi as i64)
        .bind(t)
        .execute(&app.pool)
        .await
        .unwrap();
    }

    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/write/start"), &format!("/studio/{pid}/outline"), &[])
        .await;
    assert_eq!(res.status(), 303);

    // 섹션 2개가 잡큐에 적재되고 프로젝트는 writing
    let (jobs,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND kind='section' AND status='pending'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs, 2, "섹션 2건 잡 적재");
    let (st, paused): (String, bool) =
        ondol_core::sqlx::query_as("SELECT status, paused FROM book_projects WHERE id=$1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(st, "writing");
    assert!(!paused);

    // 일시정지 토글
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/write/pause"), &format!("/studio/{pid}"), &[])
        .await;
    assert_eq!(res.status(), 303);
    let (paused,): (bool,) = ondol_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(paused, "일시정지 반영");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn node_review_edit_stale_approve_revert() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "검토QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for oi in 1..=3i64 {
        let nid: i64 = ondol_core::sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, content, char_count, status)
             VALUES ($1,$2,$3,1,'section',$4,$5,$6,'drafted') RETURNING id",
        )
        .bind(pid).bind(chap).bind(oi).bind(format!("{oi}절")).bind(format!("원본{oi}")).bind(3i64)
        .fetch_one(&app.pool).await.unwrap();
        ondol_core::sqlx::query("INSERT INTO book_node_revisions (node_id, content, source, reason) VALUES ($1,$2,'ai','집필')")
            .bind(nid).bind(format!("원본{oi}")).execute(&app.pool).await.unwrap();
        ids.push(nid);
    }
    let (n1, n3) = (ids[0], ids[2]);

    // 절1 직접 수정 → content 반영 + human 버전 + 하류 stale
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/node/{n1}/edit"), &format!("/studio/{pid}/node/{n1}"), &[("content", "수정된 1절 본문")])
        .await;
    assert_eq!(res.status(), 303);
    let (c, st): (String, String) =
        ondol_core::sqlx::query_as("SELECT content, status FROM book_nodes WHERE id=$1").bind(n1).fetch_one(&app.pool).await.unwrap();
    assert_eq!(c, "수정된 1절 본문");
    assert_eq!(st, "drafted");
    let (humans,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_node_revisions WHERE node_id=$1 AND source='human'").bind(n1).fetch_one(&app.pool).await.unwrap();
    assert!(humans >= 1, "직접 수정 버전 기록");
    let (s2,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1").bind(ids[1]).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s2, "stale", "하류 절 stale 표시");

    // 절3 승인
    app.post_form(&admin.client, &format!("/studio/{pid}/node/{n3}/approve"), &format!("/studio/{pid}/node/{n3}"), &[]).await;
    let (s3,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1").bind(n3).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s3, "approved");

    // 절1을 초기 AI 버전으로 되돌리기
    let ai_rev: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM book_node_revisions WHERE node_id=$1 AND source='ai' ORDER BY id LIMIT 1").bind(n1).fetch_one(&app.pool).await.unwrap();
    app.post_form(&admin.client, &format!("/studio/{pid}/node/{n1}/revert/{ai_rev}"), &format!("/studio/{pid}/node/{n1}"), &[]).await;
    let (rc,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM book_nodes WHERE id=$1").bind(n1).fetch_one(&app.pool).await.unwrap();
    assert_eq!(rc, "원본1", "되돌리기로 옛 버전 복원");
    // 되돌리기는 복원이므로 하류 stale을 해제해야(재검토 안 뜸).
    let (s2b,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1").bind(ids[1]).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s2b, "drafted", "되돌리기 후 하류 stale 해제");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn auto_pause_on_consecutive_failures() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "자동정지QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for oi in 1..=3i64 {
        ondol_core::sqlx::query(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, status) VALUES ($1,$2,$3,1,'section',$4,'pending')",
        )
        .bind(pid).bind(chap).bind(oi).bind(format!("{oi}절"))
        .execute(&app.pool).await.unwrap();
    }
    ondol_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();

    // 워커를 여러 번 돌리면 각 섹션이 3회 실패 → failed → 연속 실패로 자동 일시정지
    for _ in 0..15 {
        let _ = ondol_core::book::process_queue(&app.state).await;
    }
    let (paused,): (bool,) = ondol_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert!(paused, "섹션 연속 실패 시 프로젝트 자동 일시정지");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn outline_add_chapter_scoped_write_and_stop() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "장단위QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    let add = |kind: &'static str, parent: Option<i64>, title: &'static str| {
        let admin = &admin;
        let app = &app;
        async move {
            let mut fields: Vec<(&str, String)> =
                vec![("kind", kind.into()), ("title", title.into())];
            if let Some(p) = parent {
                fields.push(("parent_id", p.to_string()));
            }
            let f: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
            app.post_form(&admin.client, &format!("/studio/{pid}/outline/add"), &format!("/studio/{pid}/outline"), &f).await
        }
    };
    // 장 추가 → 절 2개(장별 개별 조절)
    add("chapter", None, "1장").await;
    let chap1: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM book_nodes WHERE project_id=$1 AND kind='chapter' ORDER BY id LIMIT 1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    add("section", Some(chap1), "1절").await;
    add("section", Some(chap1), "2절").await;
    // 둘째 장 + 절 1개
    add("chapter", None, "2장").await;
    let chap2: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM book_nodes WHERE project_id=$1 AND kind='chapter' ORDER BY id DESC LIMIT 1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    add("section", Some(chap2), "A절").await;
    let (c1, c2): (i64, i64) = ondol_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_nodes WHERE parent_id=$1), (SELECT COUNT(*) FROM book_nodes WHERE parent_id=$2)",
    ).bind(chap1).bind(chap2).fetch_one(&app.pool).await.unwrap();
    assert_eq!((c1, c2), (2, 1), "장별로 절 수가 다르게 구성됨");

    // 장 단위 집필: 1장만 큐 적재 → 1장 절(2)만, 2장 절은 안 됨
    app.post_form(&admin.client, &format!("/studio/{pid}/write/start"), &format!("/studio/{pid}/outline"), &[("chapter", &chap1.to_string())]).await;
    let (in_ch1, in_ch2): (i64, i64) = ondol_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_jobs j JOIN book_nodes n ON n.id=j.node_id WHERE n.parent_id=$1),
                (SELECT COUNT(*) FROM book_jobs j JOIN book_nodes n ON n.id=j.node_id WHERE n.parent_id=$2)",
    ).bind(chap1).bind(chap2).fetch_one(&app.pool).await.unwrap();
    assert_eq!((in_ch1, in_ch2), (2, 0), "장 단위 집필은 그 장의 절만 큐 적재");

    // 종료(stop): 대기 잡 제거 + 정지
    app.post_form(&admin.client, &format!("/studio/{pid}/write/stop"), &format!("/studio/{pid}"), &[]).await;
    let (pending,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND status='pending'")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(pending, 0, "종료 시 대기 잡 제거");
    let (paused,): (bool,) = ondol_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert!(paused, "종료 시 정지");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn node_panel_fragment_renders() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "패널QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status)
         VALUES ($1,$2,1,1,'section','첫 절','본문 내용입니다.',8,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    // 버전 1개 보관(목록에 '보기' 버튼이 생기도록)
    let revid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_node_revisions (node_id, content, summary, source, reason) VALUES ($1,'옛 버전 본문','','ai','집필') RETURNING id",
    ).bind(nid).fetch_one(&app.pool).await.unwrap();

    // 모달 fragment: 200 + 본문/드래그핸들/버전 영역 포함, base(헤더) 미상속
    let res = app.cget(&admin.client, &format!("/studio/{pid}/node/{nid}/panel")).await;
    assert_eq!(res.status(), 200);
    let html = res.text().await.unwrap();
    assert!(html.contains("np-drag-handle"), "드래그 핸들");
    assert!(html.contains("name=\"content\""), "본문 편집칸");
    assert!(html.contains("본문 내용입니다."), "본문 로드");
    assert!(html.contains("버전 기록"), "버전 영역");
    assert!(html.contains("rev-view"), "버전별 '보기' 버튼");
    assert!(!html.contains("studio-app"), "fragment라 셸(헤더) 미포함");

    // 버전 본문 조회 엔드포인트: 그 버전의 content를 평문으로
    let res = app.cget(&admin.client, &format!("/studio/{pid}/node/{nid}/revision/{revid}")).await;
    assert_eq!(res.status(), 200);
    assert_eq!(res.text().await.unwrap(), "옛 버전 본문", "버전 본문 평문 반환");
    // 없는 버전 → 404
    let res404 = app.cget(&admin.client, &format!("/studio/{pid}/node/{nid}/revision/999999")).await;
    assert_eq!(res404.status(), 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn outline_status_json_and_pending_view_link() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "진행QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // 대기(pending)이지만 본문이 있는 절(재생성 예약 상황)
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status)
         VALUES ($1,$2,1,1,'section','첫 절','기존 본문',5,'pending') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 상태 엔드포인트: JSON으로 절 status/char_count 반환
    let res = app.cget(&admin.client, &format!("/studio/{pid}/outline/status")).await;
    assert_eq!(res.status(), 200);
    assert!(res.headers().get("content-type").unwrap().to_str().unwrap().contains("application/json"));
    let body = res.text().await.unwrap();
    assert!(body.contains(&format!("\"id\":{nid}")) && body.contains("\"status\":\"pending\""), "절 상태 JSON: {body}");

    // outline 화면: 대기 절이어도 본문 있으면 본문보기 링크 노출(hidden 아님)
    let html = app.cget(&admin.client, &format!("/studio/{pid}/outline")).await.text().await.unwrap();
    let anchor = format!("/studio/{pid}/node/{nid}\" class=\"btn btn-sm node-open sec-view\"");
    let pos = html.find(&anchor).expect("본문보기 링크 존재");
    // 링크 태그 안에 hidden 속성이 없어야 함(가시)
    let tag_end = html[pos..].find('>').unwrap();
    assert!(!html[pos..pos + tag_end].contains("hidden"), "대기지만 본문 있으면 본문보기 보임");
}

/// 워커가 집필을 시작/완료할 때 진행 이벤트를 브로드캐스트하는지(WebSocket의 데이터원)를
/// LLM 없이 결정론적으로 검증한다 — writer를 죽은 주소로 두면 "generating"은 LLM 호출 전에
/// 발신되고, 재시도 소진 후 "needs_review"가 발신된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn write_progress_broadcasts_generating_then_review() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "진행이벤트QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,1,1,'section','1절','pending') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    ondol_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();

    // 워커가 발신하는 진행 이벤트를 구독(돌리기 전에 구독해야 캡처됨).
    let mut rx = app.state.book_progress.subscribe();
    // 재시도 소진까지 여러 번 — generating(시작) 후 최종 실패 시 needs_review.
    // 다른 프로젝트의 잔여 잡이 틱 예산을 먼저 소모할 수 있어(D-106 서사 순서 처리)
    // 목표 이벤트가 잡힐 때까지 여유 있게 돌고, 틱마다 즉시 수거해 브로드캐스트 lag를 피한다.
    let mut saw_generating = false;
    let mut saw_review = false;
    for _ in 0..30 {
        let _ = ondol_core::book::process_queue(&app.state).await;
        loop {
            match rx.try_recv() {
                Ok(ev) => {
                    if ev.node_id == nid && ev.status == "generating" { saw_generating = true; }
                    if ev.node_id == nid && ev.status == "needs_review" { saw_review = true; }
                }
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        if saw_generating && saw_review { break; }
    }
    assert!(saw_generating, "집필 시작 시 generating 이벤트 발신");
    assert!(saw_review, "재시도 소진 후 needs_review 이벤트 발신");
}

/// "이어가기"/"이 장 집필"이 실패(needs_review)한 절도 재집필 대상으로 적재하는지,
/// 그리고 장 단위는 그 장만 적재하는지(전체로 새지 않음) 검증.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn enqueue_includes_needs_review_and_scopes_by_chapter() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "재집필QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    // 두 장, 각 장에 needs_review 절 1개씩(+ 완료 절은 적재 안 됨 확인용)
    let mk_chap = |oi: i64, title: &'static str| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,$2,0,'chapter',$3) RETURNING id",
            ).bind(pid).bind(oi).bind(title).fetch_one(&app.pool).await.unwrap()
        }
    };
    let mk_sec = |parent: i64, oi: i64, status: &'static str| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,$3,1,'section','절',$4) RETURNING id",
            ).bind(pid).bind(parent).bind(oi).bind(status).fetch_one(&app.pool).await.unwrap()
        }
    };
    let c1 = mk_chap(0, "1장").await;
    let c1_review = mk_sec(c1, 1, "needs_review").await;
    let _c1_done = mk_sec(c1, 2, "drafted").await; // 완료는 재집필 대상 아님
    let c2 = mk_chap(3, "2장").await;
    let c2_review = mk_sec(c2, 4, "needs_review").await;

    // 이 장 집필(1장): 1장의 needs_review만 적재, 2장은 손대지 않음, 완료 절도 제외
    let n = ondol_core::book::enqueue_sections(&app.pool, pid, Some(c1)).await.unwrap();
    assert_eq!(n, 1, "1장의 needs_review 1개만 적재");
    let queued: Vec<i64> = ondol_core::sqlx::query_scalar(
        "SELECT node_id FROM book_jobs WHERE project_id=$1 AND status='pending' ORDER BY node_id",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(queued, vec![c1_review], "1장 needs_review만 큐(완료·2장 제외)");

    // 이어가기(전체): 큐 재구성(D-106) — 기존 대기 잡을 비우고 현재 목차 기준으로 새로 적재.
    // 반환값은 "실제 남은 절 수"가 된다(예전엔 새로 추가된 수만 반환해 오해를 낳았다).
    let n2 = ondol_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();
    assert_eq!(n2, 2, "전체 집필은 큐를 재구성해 남은 절 전체(2)를 적재");
    let all: Vec<i64> = ondol_core::sqlx::query_scalar(
        "SELECT node_id FROM book_jobs WHERE project_id=$1 AND status='pending' ORDER BY node_id",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(all, vec![c1_review, c2_review], "양 장의 needs_review가 큐에 적재됨(중복 없음)");
    // 뒷정리: 남긴 대기 잡이 뒤 테스트의 워커 틱 예산을 훔치지 않게 일시정지(D-106 서사 순서 처리).
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
        .bind(pid).execute(&app.pool).await.unwrap();
}

/// AI 퇴고: 완료(drafted/approved)된 절만 review 잡으로 적재되고(미완성·실패 제외),
/// 워커가 퇴고 잡을 잡으면 reviewing으로 전이(이벤트 발신)하는지 LLM 없이 검증.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn review_enqueues_completed_only_and_worker_marks_reviewing() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "퇴고QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // 완료 절(본문 있음) + 미완성 절(대기) + 실패 절(needs_review)
    let done: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,1,1,'section','완성절','초고 본문',5,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,2,1,'section','대기절','pending')",
    ).bind(pid).bind(chap).execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,3,1,'section','실패절','needs_review')",
    ).bind(pid).bind(chap).execute(&app.pool).await.unwrap();

    // 퇴고 적재: 완성 절 1개만
    let n = ondol_core::book::enqueue_reviews(&app.pool, pid, None, "", "human").await.unwrap();
    assert_eq!(n, 1, "완료된 절만 퇴고 적재");
    let queued: Vec<(i64, String)> = ondol_core::sqlx::query_as(
        "SELECT node_id, kind FROM book_jobs WHERE project_id=$1 AND status='pending'",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(queued, vec![(done, "review".to_string())], "완성 절의 review 잡만 적재");

    // 워커는 모든 비-paused 프로젝트의 잡을 처리하므로, 공유 테스트 DB(D-044)에 남은 다른
    // 프로젝트의 잡이 끼지 않도록 내 프로젝트만 활성으로 둔다.
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id<>$1")
        .bind(pid).execute(&app.pool).await.unwrap();
    // 워커 구동: 죽은 URL이라 퇴고는 실패하지만, reviewing 전이/이벤트는 호출 전에 일어남
    let mut rx = app.state.book_progress.subscribe();
    let _ = ondol_core::book::process_queue(&app.state).await;
    let mut saw_reviewing = false;
    while let Ok(ev) = rx.try_recv() {
        if ev.node_id == done && ev.status == "reviewing" { saw_reviewing = true; }
    }
    assert!(saw_reviewing, "퇴고 시작 시 reviewing 이벤트 발신");
    // 퇴고 실패해도 원문은 보존(본문 그대로)
    let (content,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM book_nodes WHERE id=$1")
        .bind(done).fetch_one(&app.pool).await.unwrap();
    assert_eq!(content, "초고 본문", "퇴고 실패 시 원문 보존");
}

/// 일관성 리포트 페이지·실행 + 기획 AI 초안이 모델 오류에도 안전하게 동작하는지.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn report_and_plan_draft_graceful() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "리포트QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();

    // 리포트 페이지 200
    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/report")).await.status(), 200);
    // 리포트 실행: 모델 호출 실패해도 200(결과에 실패 안내)
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/report/run"), &format!("/studio/{pid}/report"), &[]).await;
    // 응답 본문은 모델 유무에 따라 "분석 실패" 안내 또는 결과 — 어느 쪽이든 200이면 합격
    assert_eq!(res.status(), 200);

    // 기획 AI 초안: 비파괴 — 200 JSON 반환(크래시 X). 모델 호출 실패 시 {"error":"fail"}.
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/plan/draft"), &format!("/studio/{pid}/plan"),
        &[("title", "등대"), ("kind", "fiction"), ("genre", "스릴러"), ("seed", "외딴 섬")]).await;
    assert_eq!(res.status(), 200);
    let body = res.text().await.unwrap();
    assert!(body.contains("\"error\""), "초안 실패는 error JSON: {body}");
    // DB는 건드리지 않아야(비파괴): 시놉시스가 비어 있어야 한다.
    let syn: String = ondol_core::sqlx::query_scalar("SELECT synopsis FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(syn, "", "plan/draft는 DB를 쓰지 않아야 한다");
}

/// 바이블/복선 AI 제안: 비파괴 — 200 JSON, 모델 실패 시 error, 알 수 없는 target 거부, DB 무변경.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn bible_suggest_graceful_and_nondestructive() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "제안QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();

    // 캐릭터 제안: 모델 죽었으니 200 + error(크래시 X)
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/suggest"), &format!("/studio/{pid}/bible"),
        &[("target", "character")]).await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("\"error\""), "실패는 error JSON");

    // 알 수 없는 target 거부
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/suggest"), &format!("/studio/{pid}/bible"),
        &[("target", "bogus")]).await;
    assert!(res.text().await.unwrap().contains("\"error\""), "잘못된 target은 error");

    // 비파괴: 제안만으로 바이블에 행이 생기지 않아야
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_characters WHERE project_id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 0, "suggest는 DB를 쓰지 않아야 한다");
}

/// 안전장치: 집필/퇴고 진행 중(생성 중 절 존재)에는 목차/프로젝트 삭제가 막히고, 한가해지면 허용.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn delete_blocked_while_busy() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "삭제가드QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    ondol_core::sqlx::query("INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title) VALUES ($1,NULL,0,0,'chapter','1장')")
        .bind(pid).execute(&app.pool).await.unwrap();
    // 절을 'generating'(집필 중)으로 → busy
    ondol_core::sqlx::query("INSERT INTO book_nodes (project_id,order_index,depth,kind,title,status) VALUES ($1,1,1,'section','1절','generating')")
        .bind(pid).execute(&app.pool).await.unwrap();

    // 목차 전체 삭제 시도 → busy 차단, 노드 보존
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    assert!(location(&res).contains("err=busy"), "진행 중 목차삭제 차단");
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_nodes WHERE project_id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 2, "차단 시 노드 보존");

    // 프로젝트 삭제 시도 → busy 차단, 프로젝트 보존
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/delete"), "/studio", &[]).await;
    assert!(location(&res).contains("err=busy"));
    let (p,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(p, 1, "차단 시 프로젝트 보존");

    // 한가해지면(절 drafted) 목차 삭제 허용
    ondol_core::sqlx::query("UPDATE book_nodes SET status='drafted' WHERE project_id=$1 AND kind='section'")
        .bind(pid).execute(&app.pool).await.unwrap();
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    assert!(!location(&res).contains("err=busy"), "한가하면 삭제 허용");
}

/// 종료(stop)는 진행·대기 잡을 모두 취소하고 진행 중 절을 되돌려 삭제 교착을 푼다.
/// 기존엔 종료해도 running 잡/generating 절이 남아 영영 삭제 못 하던 문제(사용자 보고).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn stop_unblocks_delete_after_busy() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "종료가드QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title) VALUES ($1,NULL,0,0,'chapter','1장') RETURNING id")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    // 진행 중 절 + 진행 중(running) 잡 → busy
    let sec: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,1,1,'section','1절','generating') RETURNING id")
        .bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query("INSERT INTO book_jobs (project_id,node_id,kind,status) VALUES ($1,$2,'section','running')")
        .bind(pid).bind(sec).execute(&app.pool).await.unwrap();

    // 진행 중 → 삭제 차단
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    assert!(location(&res).contains("err=busy"), "진행 중엔 차단");

    // 종료 → running 잡 제거 + generating→pending
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/write/stop"), &format!("/studio/{pid}/outline"), &[]).await;
    assert_eq!(res.status(), 303);
    let (jobs,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND status IN ('pending','running')")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(jobs, 0, "종료 시 진행·대기 잡 취소");
    let (paused,): (bool,) = ondol_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert!(paused, "종료 시 정지");

    // 종료 후 → 목차 삭제 허용(교착 해소)
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    assert!(!location(&res).contains("err=busy"), "종료 후 삭제 허용");
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_nodes WHERE project_id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 0, "종료 후 목차 삭제됨");
}

/// 발행 확장: 장별 연재(장마다 글) + 위키 발행(색인+장별) + Typst PDF 폴백.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn publish_serial_wiki_and_pdf_fallback() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = app.create_board().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "연재북"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    // 2개 장, 각 1절(본문)
    for (ci, ctitle) in [(0i64, "1장"), (2, "2장")] {
        let chap: i64 = ondol_core::sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,$2,0,'chapter',$3) RETURNING id",
        ).bind(pid).bind(ci).bind(ctitle).fetch_one(&app.pool).await.unwrap();
        ondol_core::sqlx::query(
            "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,$3,1,'section','절','이 장의 본문 내용입니다.',12,'drafted')",
        ).bind(pid).bind(chap).bind(ci + 1).execute(&app.pool).await.unwrap();
    }

    // 장별 연재 → 장마다 초안 글 1개씩(=2개)
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/publish/serial"), &format!("/studio/{pid}/publish"), &[("board", slug.as_str())]).await;
    assert_eq!(res.status(), 303);
    // 공유 테스트 DB라 posts는 누적 → 이번 프로젝트의 serial export로 카운트.
    let (posts,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_exports WHERE project_id=$1 AND format='serial'").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(posts, 2, "장마다 연재 글 1개씩");
    // 만든 글이 초안이고 본문(전문) 포함인지 1건 확인
    let (is_draft, content): (bool, String) = ondol_core::sqlx::query_as(
        "SELECT p.is_draft, p.content FROM posts p JOIN book_exports e ON e.ref=p.id::text WHERE e.project_id=$1 AND e.format='serial' ORDER BY p.id LIMIT 1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert!(is_draft && content.contains("이 장의 본문 내용입니다."), "연재 글=초안+전문");

    // 위키 발행 → 색인(연재북) + 장별 2개
    app.post_form(&admin.client, &format!("/studio/{pid}/publish/wiki"), &format!("/studio/{pid}/publish"), &[]).await;
    let (idx,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM wiki_pages WHERE title='연재북'").fetch_one(&app.pool).await.unwrap();
    assert_eq!(idx, 1, "위키 색인 문서");
    let (chs,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM wiki_pages WHERE title LIKE '연재북: %'").fetch_one(&app.pool).await.unwrap();
    assert_eq!(chs, 2, "장별 위키 문서 2개");
    // 재발행 시 충돌 없이 갱신(개수 유지)
    app.post_form(&admin.client, &format!("/studio/{pid}/publish/wiki"), &format!("/studio/{pid}/publish"), &[]).await;
    let (chs2,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM wiki_pages WHERE title LIKE '연재북: %'").fetch_one(&app.pool).await.unwrap();
    assert_eq!(chs2, 2, "재발행은 갱신(중복 생성 X)");

    // Typst PDF: 미설치 환경 → 인쇄 HTML로 폴백(리다이렉트; 테스트 클라이언트는 리다이렉트 미추적)
    let res = app.cget(&admin.client, &format!("/studio/{pid}/export/pdf")).await;
    assert!(res.status().is_redirection(), "Typst 없으면 폴백 리다이렉트");
    assert!(location(&res).contains("/export/print"), "인쇄 HTML로 폴백");
}

/// 작품 바이블(캐논·캐릭터·세계관·플롯) CRUD + 페이지 렌더 검증.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn bible_crud() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "바이블QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/bible")).await.status(), 200);

    let bible = format!("/studio/{pid}/bible");
    app.post_form(&admin.client, &format!("/studio/{pid}/bible/canon/add"), &bible, &[("statement", "주인공 본명은 서린")]).await;
    app.post_form(&admin.client, &format!("/studio/{pid}/bible/character/add"), &bible, &[("name", "서린"), ("role", "주인공"), ("voice", "존댓말")]).await;
    app.post_form(&admin.client, &format!("/studio/{pid}/bible/lore/add"), &bible, &[("kind", "term"), ("key", "마력의 원천"), ("value", "달빛")]).await;
    app.post_form(&admin.client, &format!("/studio/{pid}/bible/beat/add"), &bible, &[("label", "발단"), ("description", "평범한 일상")]).await;

    let (cn, ch, lo, bt): (i64, i64, i64, i64) = ondol_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_canon WHERE project_id=$1),
                (SELECT COUNT(*) FROM book_characters WHERE project_id=$1),
                (SELECT COUNT(*) FROM book_lore WHERE project_id=$1),
                (SELECT COUNT(*) FROM book_plot_beats WHERE project_id=$1)",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!((cn, ch, lo, bt), (1, 1, 1, 1), "각 항목 1개씩 등록");

    // 페이지에 등록 내용 표시
    let html = app.cget(&admin.client, &bible).await.text().await.unwrap();
    assert!(html.contains("주인공 본명은 서린") && html.contains("서린") && html.contains("마력의 원천") && html.contains("발단"));

    // 캐릭터 삭제
    let cid: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM book_characters WHERE project_id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    app.post_form(&admin.client, &format!("/studio/{pid}/bible/character/{cid}/delete"), &bible, &[]).await;
    let (ch2,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_characters WHERE project_id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(ch2, 0, "캐릭터 삭제됨");
}

/// 대시보드 진행률: 퇴고됨(reviewed) 절도 '완료'로 집계되는지(35/38 → 38/38 회귀 방지).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn dashboard_counts_reviewed_as_done() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "진행률QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // drafted 1 + approved 1 + reviewed 1 = 모두 완성본
    for (oi, st) in [(1, "drafted"), (2, "approved"), (3, "reviewed")] {
        ondol_core::sqlx::query(
            "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,$3,1,'section','절','본문',2,$4)",
        ).bind(pid).bind(chap).bind(oi as i64).bind(st).execute(&app.pool).await.unwrap();
    }
    let html = app.cget(&admin.client, &format!("/studio/{pid}")).await.text().await.unwrap();
    // 진행률 3/3(100%)로 표기되어야 — reviewed가 done에서 빠지면 2/3이 됨
    assert!(html.contains("3 / 3절"), "퇴고됨 포함 3/3 완료여야 함");
    assert!(html.contains("100%"), "100% 완료");
}

/// 복선(threads): CRUD + 노드 삭제 시 FK SET NULL로 dangling 데이터가 남지 않는지 검증.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn threads_crud_and_fk_set_null_on_node_delete() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "복선QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let sec: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,1,1,'section','1절','본문',2,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 페이지 진입
    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/threads")).await.status(), 200);
    // 복선 등록(심은 절 지정)
    app.post_form(&admin.client, &format!("/studio/{pid}/threads/add"), &format!("/studio/{pid}/threads"),
        &[("label", "낡은 편지의 정체"), ("planted_node", &sec.to_string())]).await;
    let (tid, status, planted): (i64, String, Option<i64>) = ondol_core::sqlx::query_as(
        "SELECT id, status, planted_node FROM book_threads WHERE project_id=$1", ).bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status, "open");
    assert_eq!(planted, Some(sec), "심은 절 보존");

    // 회수 처리 → resolved
    app.post_form(&admin.client, &format!("/studio/{pid}/threads/{tid}/resolve"), &format!("/studio/{pid}/threads"),
        &[("resolved_node", &sec.to_string())]).await;
    let (st2,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_threads WHERE id=$1").bind(tid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(st2, "resolved");

    // ★ 핵심: 심은/회수 절을 삭제 → 복선 행은 남되 포인터만 NULL(dangling 방지)
    ondol_core::sqlx::query("DELETE FROM book_nodes WHERE id=$1").bind(sec).execute(&app.pool).await.unwrap();
    let (exists, p2, r2): (i64, Option<i64>, Option<i64>) = ondol_core::sqlx::query_as(
        "SELECT count(*)::bigint, max(planted_node), max(resolved_node) FROM book_threads WHERE id=$1", ).bind(tid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(exists, 1, "노드 삭제돼도 복선 행은 보존");
    assert_eq!(p2, None, "planted_node가 SET NULL");
    assert_eq!(r2, None, "resolved_node가 SET NULL");
}

/// 절별 퇴고: 지정한 절 1개만, 그 절의 directive와 함께 적재. 미완성 절엔 적재 안 됨.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn review_one_section_with_directive() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "절별퇴고QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let done: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,1,1,'section','완성절','본문',2,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    let pending: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,2,1,'section','대기절','pending') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 완성 절: 절별 퇴고 적재(지시 포함)
    let n = ondol_core::book::enqueue_review_one(&app.pool, pid, done, "더 어둡게", "human").await.unwrap();
    assert_eq!(n, 1, "완성 절 1개만 적재");
    let (kind, directive): (String, String) = ondol_core::sqlx::query_as(
        "SELECT kind, directive FROM book_jobs WHERE node_id=$1", ).bind(done).fetch_one(&app.pool).await.unwrap();
    assert_eq!(kind, "review");
    assert_eq!(directive, "더 어둡게", "절별 지시 보존");

    // 미완성(pending) 절: 적재 안 됨
    let n2 = ondol_core::book::enqueue_review_one(&app.pool, pid, pending, "", "human").await.unwrap();
    assert_eq!(n2, 0, "미완성 절은 퇴고 적재 안 됨");
    // 중복 방지: 같은 절 또 호출해도 0
    let n3 = ondol_core::book::enqueue_review_one(&app.pool, pid, done, "다른 지시", "human").await.unwrap();
    assert_eq!(n3, 0, "이미 대기 잡 있으면 중복 적재 안 됨");
}

/// 집필 중 프로세스 중단 후 재시작 시, 고아 상태(running 잡 + generating 노드)가
/// 다음 워커 틱에 즉시 회수되어 재처리되는지 검증.
/// (회수는 진입 시 일괄 — 존재하지 않는 heartbeat 타임아웃을 전제하던 주석을 정정, D-156)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn orphaned_inprogress_recovers_on_next_tick() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "재개QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // 집필 도중 죽은 상태를 모사: 노드 generating + 잡 running(heartbeat_at 은 관찰용일 뿐)
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,1,1,'section','진행중절','generating') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO book_jobs (project_id,node_id,kind,status,heartbeat_at) VALUES ($1,$2,'section','running',now())",
    ).bind(pid).bind(nid).execute(&app.pool).await.unwrap();
    // 다른 프로젝트 잡이 끼지 않도록 격리
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id<>$1")
        .bind(pid).execute(&app.pool).await.unwrap();

    // 재시작 후 첫 워커 틱(= process_queue 1회). 고아 running/generating을 즉시 회수해 재처리.
    let _ = ondol_core::book::process_queue(&app.state).await;

    // 고아 'running' 잡은 더 이상 그대로 남아있지 않다(회수되어 재처리됨 — 죽은 URL이라 다시 pending/failed).
    let (running_left,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_jobs WHERE node_id=$1 AND status='running'",
    ).bind(nid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(running_left, 0, "고아 running 잡이 회수됨(300초 대기 없이)");
    // 노드도 'generating'에 갇혀 있지 않다(재처리 경로로 진입).
    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1")
        .bind(nid).fetch_one(&app.pool).await.unwrap();
    assert_ne!(status, "generating", "노드가 generating에 갇히지 않음 (현재: {status})");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn outline_clear_and_project_delete() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "삭제QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    // 장+절 삽입
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid).fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query("INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title) VALUES ($1,$2,1,1,'section','1절')")
        .bind(pid).bind(chap).execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("UPDATE book_projects SET status='outlined' WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();

    // 목차 비우기 → 노드 0, status planning(프로젝트는 유지)
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    let (nodes,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_nodes WHERE project_id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(nodes, 0, "목차 전체 삭제");
    let (st, cnt): (String, i64) = ondol_core::sqlx::query_as("SELECT status, (SELECT COUNT(*) FROM book_projects WHERE id=$1) FROM book_projects WHERE id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(st, "planning");
    assert_eq!(cnt, 1, "프로젝트는 유지");

    // 프로젝트 삭제 → 행 사라짐(CASCADE)
    app.post_form(&admin.client, &format!("/studio/{pid}/delete"), "/studio", &[]).await;
    let (exists,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_projects WHERE id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(exists, 0, "프로젝트 통째 삭제");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn publish_markdown_and_board() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = app.create_board().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "발행QA북"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    // 장 + 섹션(본문·요약 있음)
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid).fetch_one(&app.pool).await.unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, content, summary, char_count, status)
         VALUES ($1,$2,1,1,'section','첫 절','첫 절 본문입니다.','첫 절 요약',7,'approved')",
    )
    .bind(pid).bind(chap).execute(&app.pool).await.unwrap();

    // 마크다운 다운로드 — 제목/장/절/본문 포함
    let res = app.cget(&admin.client, &format!("/studio/{pid}/export/markdown")).await;
    assert_eq!(res.status(), 200);
    let md = res.text().await.unwrap();
    assert!(md.contains("# 발행QA북"), "제목 헤더");
    assert!(md.contains("## 1장") && md.contains("### 첫 절"), "장/절 헤더");
    assert!(md.contains("첫 절 본문입니다."), "본문 포함");

    // 인쇄용 HTML
    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/export/print")).await.status(), 200);

    // 게시판 발행 — 요약본 초안 글 + md 첨부 생성
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/publish/board"), &format!("/studio/{pid}/publish"), &[("board", slug.as_str())])
        .await;
    assert_eq!(res.status(), 303);
    let post_loc = location(&res);
    let post_id: i64 = post_loc.trim_start_matches("/post/").trim_end_matches("/edit").parse().unwrap();
    // 초안 글 + 요약본 본문(목차 포함)
    let (is_draft, title, content): (bool, String, String) =
        ondol_core::sqlx::query_as("SELECT is_draft, title, content FROM posts WHERE id=$1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert!(is_draft, "초안으로 생성");
    assert_eq!(title, "발행QA북");
    assert!(content.contains("목차"), "요약본에 목차 포함");
    // md 첨부 1건
    let (atts,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM attachments WHERE post_id=$1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(atts, 1, "전문 md 첨부");
    // export 이력 + status published
    let (st,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_projects WHERE id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(st, "published");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn studio_group_member_enters_and_access_is_isolated() {
    let Some(app) = TestApp::spawn().await else { return };
    // 작가 그룹 회원 A (studio 권한 부여)
    let a = app.register().await;
    app.grant_caps(&a.username, &["studio"]).await;
    assert_eq!(app.cget(&a.client, "/studio").await.status(), 200, "권한 부여 시 진입");

    let res = app
        .post_form(&a.client, "/studio", "/studio/new", &[("title", "A의 책"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();

    // 다른 작가 그룹 회원 B는 A의 프로젝트에 접근 불가(본인/관리자만)
    let b = app.register().await;
    app.grant_caps(&b.username, &["studio"]).await;
    assert_ne!(
        app.cget(&b.client, &format!("/studio/{pid}")).await.status(),
        200,
        "타인 프로젝트 접근 차단"
    );
    // 관리자는 접근 가능
    let admin = app.register_admin().await;
    assert_eq!(
        app.cget(&admin.client, &format!("/studio/{pid}")).await.status(),
        200,
        "관리자는 전체 접근"
    );
}

/// 프로젝트 스코프 엔드포인트 **전 범위**가 남의 프로젝트를 막는가 (D-231).
///
/// 위 테스트는 대시보드 한 곳만 봤다. 그런데 인가가 핸들러 본문의 복붙 세 줄이던 시절에는
/// **한 핸들러만 그 세 줄을 빠뜨려도** 조용히 열렸고, 실제로 D-231 리팩터 도중
/// `bible_delete` 가 일괄 변환의 정규식 사각지대에 걸려 가드를 통째로 잃은 채
/// `cargo check` 를 경고 없이 통과했다. 화면별로 한 곳씩 훑는 테스트가 필요한 이유다.
///
/// 읽기는 "200이 아니다"로, 쓰기는 **DB가 안 바뀌었는가**로 확인한다 — 폼 POST 는 인가
/// 실패도 리다이렉트(303)로 답하므로 상태코드만 보면 성공과 구별되지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn another_writer_cannot_reach_any_project_scoped_endpoint() {
    let Some(app) = TestApp::spawn().await else { return };
    let a = app.register().await;
    app.grant_caps(&a.username, &["studio"]).await;
    let res = app
        .post_form(&a.client, "/studio", "/studio/new", &[("title", "A의 책"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    // A 가 캐논 하나를 만들어 둔다 — B 의 삭제 시도가 정말 실패했는지 셀 대상.
    app.post_form(
        &a.client,
        &format!("/studio/{pid}/bible/canon/add"),
        &format!("/studio/{pid}/bible"),
        &[("statement", "A만의 설정")],
    )
    .await;
    // 절도 하나 — 폴링 엔드포인트가 "빈 답"과 "진짜 내용"으로 구별되게 하려면 내용이 있어야 한다.
    app.post_form(
        &a.client,
        &format!("/studio/{pid}/outline/add"),
        &format!("/studio/{pid}/outline"),
        &[("kind", "chapter"), ("title", "A의 1장")],
    )
    .await;
    let ch: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM book_nodes WHERE project_id=$1 AND kind='chapter'")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .expect("A의 장");
    app.post_form(
        &a.client,
        &format!("/studio/{pid}/outline/add"),
        &format!("/studio/{pid}/outline"),
        &[("kind", "section"), ("parent_id", &ch.to_string()), ("title", "A의 1절")],
    )
    .await;
    let canon_id: i64 = ondol_core::sqlx::query_scalar("SELECT id FROM book_canon WHERE project_id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .expect("A의 캐논");

    // B 도 작가 그룹이다 — 막히는 이유가 "권한 없음"이 아니라 "남의 것"이어야 한다.
    let b = app.register().await;
    app.grant_caps(&b.username, &["studio"]).await;

    // ── 읽기: 화면·조각·JSON 을 화면당 하나씩
    for path in [
        format!("/studio/{pid}"),
        format!("/studio/{pid}/plan"),
        format!("/studio/{pid}/bible"),
        format!("/studio/{pid}/threads"),
        format!("/studio/{pid}/outline"),
        format!("/studio/{pid}/report"),
        format!("/studio/{pid}/publish"),
        format!("/studio/{pid}/export/markdown"),
    ] {
        let res = app.cget(&b.client, &path).await;
        assert_ne!(res.status(), 200, "{path} — 남의 프로젝트가 열렸다");
    }
    // 패널 조각은 응답 모양이 달라(403 + 문구) 별도로 본다.
    let panel = app.cget(&b.client, &format!("/studio/{pid}/node/1/panel")).await;
    assert_ne!(panel.status(), 200, "패널 조각이 열렸다");

    // 폴링 엔드포인트 2종은 **일부러 200 을 준다** (D-231) — 리다이렉트를 주면 클라이언트의
    // `r.json()` 이 깨져 폴링이 안 멎기 때문이다. 그래서 상태코드가 아니라 **내용이 비었는가**로
    // 본다: A 에게는 절이 보이고 B 에게는 안 보여야 한다.
    let a_status = app.cget_text(&a.client, &format!("/studio/{pid}/outline/status")).await;
    let b_status = app.cget_text(&b.client, &format!("/studio/{pid}/outline/status")).await;
    assert!(a_status.contains("\"id\""), "A 본인에게는 절이 보여야 한다: {a_status}");
    assert_eq!(b_status.trim(), "[]", "폴링 응답으로 남의 목차가 샜다");
    let b_gen = app.cget_text(&b.client, &format!("/studio/{pid}/outline/gen-status")).await;
    assert!(b_gen.contains("\"none\""), "생성 상태가 샜다: {b_gen}");

    // ── 쓰기: 상태코드가 아니라 결과로 확인한다
    app.post_form(
        &b.client,
        &format!("/studio/{pid}/bible/canon/add"),
        "/studio/new",
        &[("statement", "B가 끼워넣은 설정")],
    )
    .await;
    app.post_form(
        &b.client,
        &format!("/studio/{pid}/bible/canon/{canon_id}/delete"),
        "/studio/new",
        &[],
    )
    .await;
    app.post_form(&b.client, &format!("/studio/{pid}/outline/clear"), "/studio/new", &[]).await;
    app.post_form(&b.client, &format!("/studio/{pid}/delete"), "/studio/new", &[]).await;
    app.post_form(
        &b.client,
        &format!("/studio/{pid}/plan"),
        "/studio/new",
        &[("title", "B가 바꾼 제목"), ("kind", "novel"), ("genre", ""), ("synopsis", "")],
    )
    .await;

    let (canon_n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_canon WHERE project_id=$1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(canon_n, 1, "B의 캐논 추가/삭제가 통했다");
    let title: Option<String> = ondol_core::sqlx::query_scalar("SELECT title FROM book_projects WHERE id=$1")
        .bind(pid)
        .fetch_optional(&app.pool)
        .await
        .unwrap();
    assert_eq!(title.as_deref(), Some("A의 책"), "B가 프로젝트를 지웠거나 제목을 바꿨다");
}

// ── D-105: 목차·본문 라이프사이클 정비 ───────────────────────────────────────

/// 본문 비우기: 삭제가 아니라 "버전 보관 → 비움 → pending" + 하류 stale.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn node_clear_keeps_revision_and_stales_downstream() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "비우기QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let mk = |oi: i64, content: &'static str| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,summary,char_count)
                 VALUES ($1,$2,$3,1,'section','절','drafted',$4,'요약',char_length($4)) RETURNING id",
            ).bind(pid).bind(chap).bind(oi).bind(content).fetch_one(&app.pool).await.unwrap()
        }
    };
    let s1 = mk(1, "본문A").await;
    let s2 = mk(2, "본문B").await;

    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/node/{s1}/clear"), &format!("/studio/{pid}/outline"), &[])
        .await;
    assert_eq!(res.status(), 303);
    let (content, cc, st, rr): (String, i64, String, String) = ondol_core::sqlx::query_as(
        "SELECT content, char_count, status, review_reason FROM book_nodes WHERE id=$1",
    ).bind(s1).fetch_one(&app.pool).await.unwrap();
    assert_eq!((content.as_str(), cc, st.as_str(), rr.as_str()), ("", 0, "pending", ""), "비움 + 재집필 대기");
    let (saved,): (String,) = ondol_core::sqlx::query_as(
        "SELECT content FROM book_node_revisions WHERE node_id=$1 AND reason='st.rev.cleared' ORDER BY id DESC LIMIT 1",
    ).bind(s1).fetch_one(&app.pool).await.unwrap();
    assert_eq!(saved, "본문A", "비우기 전 본문이 버전으로 보관");
    let (s2st,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1")
        .bind(s2).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s2st, "stale", "하류 절은 재검토 표시");
}

/// 순서 이동: 절은 같은 장 안에서 교환 + 이동 지점부터 stale. 경계에선 no-op.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn node_move_swaps_sections_and_marks_stale() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "이동QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let mk = |oi: i64, t: &'static str| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,char_count)
                 VALUES ($1,$2,$3,1,'section',$4,'drafted','본문',2) RETURNING id",
            ).bind(pid).bind(chap).bind(oi).bind(t).fetch_one(&app.pool).await.unwrap()
        }
    };
    let s1 = mk(1, "1절").await;
    let s2 = mk(2, "2절").await;
    let s3 = mk(3, "3절").await;

    // 2절을 위로 → 1절과 교환, 이동 지점 이후 완료 절은 stale
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/outline/node/{s2}/move"), &format!("/studio/{pid}/outline"), &[("dir", "up")])
        .await;
    assert_eq!(res.status(), 303);
    let order: Vec<i64> = ondol_core::sqlx::query_scalar(
        "SELECT id FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(order, vec![s2, s1, s3], "2절이 1절 앞으로");
    let stales: Vec<String> = ondol_core::sqlx::query_scalar(
        "SELECT status FROM book_nodes WHERE id IN ($1,$2,$3)",
    ).bind(s1).bind(s2).bind(s3).fetch_all(&app.pool).await.unwrap();
    assert!(stales.iter().all(|s| s == "stale"), "이동 지점부터 전부 재검토: {stales:?}");

    // 맨 앞 절을 다시 위로 → 경계라 no-op(순서 유지)
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{s2}/move"), &format!("/studio/{pid}/outline"), &[("dir", "up")]).await;
    let order2: Vec<i64> = ondol_core::sqlx::query_scalar(
        "SELECT id FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(order2, vec![s2, s1, s3], "경계 이동은 no-op");
}

/// 중간 삽입(after) + 장 없는 고아 절 그룹에도 절 추가 가능.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn node_add_after_inserts_midway_and_supports_orphans() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "삽입QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,10,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let s1: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title) VALUES ($1,$2,11,1,'section','1절') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    let s2: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title) VALUES ($1,$2,12,1,'section','2절') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 1절 바로 뒤에 삽입 → 1절과 2절 사이, parent는 1절을 따라 chap
    let after = s1.to_string();
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/outline/add"), &format!("/studio/{pid}/outline"),
            &[("kind", "section"), ("after", after.as_str()), ("title", "사이절")])
        .await;
    assert_eq!(res.status(), 303);
    let rows: Vec<(String, Option<i64>)> = ondol_core::sqlx::query_as(
        "SELECT title, parent_id FROM book_nodes WHERE project_id=$1 AND kind='section' ORDER BY order_index",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    let titles: Vec<&str> = rows.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(titles, vec!["1절", "사이절", "2절"], "중간 삽입 위치");
    assert_eq!(rows[1].1, Some(chap), "parent는 기준 절을 따름");
    let _ = s2;

    // 고아 절(장 없음) 뒤에도 삽입 가능 — parent 없음(NULL) 유지
    let res2 = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "고아QA"), ("model_preset", "local")])
        .await;
    let pid2: i64 = location(&res2).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let o1: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,1,'section','고아절') RETURNING id",
    ).bind(pid2).fetch_one(&app.pool).await.unwrap();
    let after2 = o1.to_string();
    app.post_form(&admin.client, &format!("/studio/{pid2}/outline/add"), &format!("/studio/{pid2}/outline"),
        &[("kind", "section"), ("after", after2.as_str()), ("title", "고아뒤")]).await;
    let (cnt, parents): (i64, i64) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*), COUNT(parent_id) FROM book_nodes WHERE project_id=$1 AND kind='section'",
    ).bind(pid2).fetch_one(&app.pool).await.unwrap();
    assert_eq!((cnt, parents), (2, 0), "고아 그룹에 추가돼도 parent 없음 유지");
    // 고아 그룹 목차 화면에도 절 추가 폼이 렌더된다
    let html = app.cget_text(&admin.client, &format!("/studio/{pid2}/outline")).await;
    assert!(html.contains(&format!(r#"name="after" value="{o1}""#)) || html.contains("outline/add"), "고아 그룹 절 추가 폼 노출");
}

/// 절 삭제 시 하류 완료 절 stale — 수정·재생성과 동일한 파급 규칙(비일관 해소).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn node_delete_marks_downstream_stale() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "삭제파급QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let mk = |oi: i64| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,char_count)
                 VALUES ($1,$2,$3,1,'section','절','drafted','본문',2) RETURNING id",
            ).bind(pid).bind(chap).bind(oi).fetch_one(&app.pool).await.unwrap()
        }
    };
    let s1 = mk(1).await;
    let s2 = mk(2).await;
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{s1}/delete"), &format!("/studio/{pid}/outline"), &[]).await;
    let (s2st,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1")
        .bind(s2).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s2st, "stale", "삭제된 절 뒤 완료 절은 재검토 표시");
}

/// 검토 필요 사유 표시 + 절별 집필(regenerate)이 사유를 지우고 재개까지 하는지.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn needs_review_reason_shown_and_regenerate_clears_it() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "사유QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,char_count,review_reason)
         VALUES ($1,$2,1,1,'section','절','needs_review','짧다',2,E'st.rr.quality\x1f@st.rr.q.length') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 목차: humanize된 사유 노출(기본 ko)
    let html = app.cget_text(&admin.client, &format!("/studio/{pid}/outline")).await;
    assert!(html.contains("품질 게이트"), "목차에 사유 표시");
    assert!(html.contains("길이 부족"), "중첩(@) 파라미터 번역");
    // status JSON에도 사유 포함(폴링 갱신용)
    let js = app.cget_text(&admin.client, &format!("/studio/{pid}/outline/status")).await;
    assert!(js.contains("품질 게이트"), "status JSON에 humanize 사유: {js}");
    // 절 화면에도 안내 박스
    let node_html = app.cget_text(&admin.client, &format!("/studio/{pid}/node/{nid}")).await;
    assert!(node_html.contains("품질 게이트"), "절 화면 사유 박스");

    // 검토 정지 상태에서 절별 집필 → 사유 해소 + 재개 + 잡 적재 + 목차 복귀
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/node/{nid}/regenerate"), &format!("/studio/{pid}/outline"), &[("from", "outline")])
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/studio/{pid}/outline"), "목차에서 눌렀으면 목차로 복귀");
    let (st, rr, paused, jobs): (String, String, bool, i64) = ondol_core::sqlx::query_as(
        "SELECT n.status, n.review_reason, p.paused,
                (SELECT COUNT(*) FROM book_jobs WHERE node_id=n.id AND status='pending')
         FROM book_nodes n JOIN book_projects p ON p.id=n.project_id WHERE n.id=$1",
    ).bind(nid).fetch_one(&app.pool).await.unwrap();
    assert_eq!((st.as_str(), rr.as_str(), paused, jobs), ("pending", "", false, 1), "사유 해소 + 재개 + 잡 적재");
    // 뒷정리: 남긴 대기 잡이 뒤 테스트의 워커 틱 예산을 훔치지 않게 일시정지(D-106 서사 순서 처리).
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
        .bind(pid).execute(&app.pool).await.unwrap();
}

/// 검토 게이트: 토글 동작 + 집필 실패(needs_review) 시 자동 일시정지 & 실패 사유 저장.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn review_gate_toggle_and_auto_pause_with_reason() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "게이트QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    // 기본 켬(D-105)
    let (on,): (bool,) = ondol_core::sqlx::query_as("SELECT pause_on_review FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert!(on, "pause_on_review 기본값 켬");
    // 토글 끄기/켜기
    app.post_form(&admin.client, &format!("/studio/{pid}/review-gate"), &format!("/studio/{pid}/plan"), &[("on", "0")]).await;
    let (off,): (bool,) = ondol_core::sqlx::query_as("SELECT pause_on_review FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert!(!off, "토글로 끔");
    app.post_form(&admin.client, &format!("/studio/{pid}/review-gate"), &format!("/studio/{pid}/plan"), &[("on", "1")]).await;

    // 집필 실패 경로: writer 미설정 → 재시도 소진 → needs_review + 사유 + 즉시 자동 정지
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,1,1,'section','절','pending') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    ondol_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();
    for _ in 0..5 {
        let _ = ondol_core::book::process_queue(&app.state).await;
    }
    let (st, rr): (String, String) = ondol_core::sqlx::query_as(
        "SELECT status, review_reason FROM book_nodes WHERE id=$1",
    ).bind(nid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(st, "needs_review");
    assert!(rr.starts_with("st.rr.gen_failed"), "집필 실패 사유 저장: {rr}");
    let (paused,): (bool,) = ondol_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert!(paused, "검토 필요 발생 즉시 자동 정지(연속 실패 3회를 기다리지 않음)");
}

// ── D-106: 큐 정합(서사 순서·재구성) + 완료 보존 초기화 ─────────────────────

/// 워커는 잡 등록순이 아니라 **서사 순서**로 처리한다 — 재적재로 큐 꼬리에 붙은
/// 앞 절이 뒤 절보다 먼저 처리돼야 연속성이 유지된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn worker_processes_jobs_in_narrative_order() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "순서QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let mut secs = Vec::new();
    for oi in 1..=3i64 {
        let s: i64 = ondol_core::sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,$3,1,'section','절','pending') RETURNING id",
        ).bind(pid).bind(chap).bind(oi).fetch_one(&app.pool).await.unwrap();
        secs.push(s);
    }
    // 잡을 **역순으로** 등록(3절→2절→1절) — 등록순 처리라면 3절부터 쓰게 된다.
    for s in secs.iter().rev() {
        ondol_core::sqlx::query("INSERT INTO book_jobs (project_id, node_id, kind) VALUES ($1,$2,'section')")
            .bind(pid).bind(s).execute(&app.pool).await.unwrap();
    }
    ondol_core::sqlx::query("UPDATE book_projects SET status='writing', paused=false WHERE id=$1")
        .bind(pid).execute(&app.pool).await.unwrap();

    // writer 미설정 → 서사 순서상 첫 절(1절)이 재시도 소진까지 먼저 소비되고
    // needs_review → 검토 정지. 2·3절 잡은 손대지 않아야 한다.
    // (advisory lock은 try-lock이라 병렬 러너와 겹치면 한 호출이 빈손으로 돌아올 수 있고,
    //  다른 프로젝트의 잔여 잡이 틱 예산을 먼저 소모할 수도 있다 — 단일 틱 단언 대신
    //  최종 상태까지 루프. 기존 auto_pause류 테스트와 같은 규율.)
    let mut st = String::new();
    for _ in 0..30 {
        let _ = ondol_core::book::process_queue(&app.state).await;
        st = ondol_core::sqlx::query_scalar("SELECT status FROM book_nodes WHERE id=$1")
            .bind(secs[0]).fetch_one(&app.pool).await.unwrap();
        if st == "needs_review" {
            break;
        }
    }
    assert_eq!(st, "needs_review", "서사상 첫 절이 재시도 소진까지 먼저 처리됨");
    let attempts: Vec<(i64, i64)> = ondol_core::sqlx::query_as(
        "SELECT j.node_id, j.attempts FROM book_jobs j JOIN book_nodes n ON n.id=j.node_id
         WHERE j.project_id=$1 ORDER BY n.order_index",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(attempts[0], (secs[0], 3), "첫 절(등록은 마지막)이 재시도를 소진");
    assert_eq!(attempts[1].1, 0, "뒤 절은 검토 정지 전까지 미처리");
    assert_eq!(attempts[2].1, 0, "뒤 절은 검토 정지 전까지 미처리");
}

/// 이어가기(write/start)는 큐를 재구성한다 — 누적이 아니라 교체(잡 id가 갈린다).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn write_start_rebuilds_queue_instead_of_accumulating() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "재구성QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    for oi in 1..=3i64 {
        ondol_core::sqlx::query(
            "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,$3,1,'section','절','pending')",
        ).bind(pid).bind(chap).bind(oi).execute(&app.pool).await.unwrap();
    }
    let n1 = ondol_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();
    assert_eq!(n1, 3);
    let (old_max,): (i64,) = ondol_core::sqlx::query_as("SELECT MAX(id) FROM book_jobs WHERE project_id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    // 다시 눌러도 "남은 절 수"가 그대로 나오고(0이 아니라), 잡은 교체된다.
    let n2 = ondol_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();
    assert_eq!(n2, 3, "재구성이라 두 번째도 남은 절 전체 수");
    let (cnt, new_min): (i64, i64) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*), MIN(id) FROM book_jobs WHERE project_id=$1 AND status='pending'",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(cnt, 3, "누적되지 않음");
    assert!(new_min > old_max, "기존 대기 잡은 삭제되고 새 잡으로 교체");
    // 뒷정리: 남긴 대기 잡이 뒤 테스트의 워커 틱 예산을 훔치지 않게 일시정지(D-106 서사 순서 처리).
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
        .bind(pid).execute(&app.pool).await.unwrap();
}

/// 완료 보존 초기화(D-106): 앞 연속 완료만 보존, 섬은 스냅숏 1건 남기고 리셋,
/// 파생 상태(자동 캐논·복선 회수)와 큐까지 원점.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn project_reset_keeps_prefix_snapshots_islands_and_clears_derived_state() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "초기화QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let mk = |oi: i64, status: &'static str, content: &'static str| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,summary,char_count)
                 VALUES ($1,$2,$3,1,'section','절',$4,$5,'요약',char_length($5)) RETURNING id",
            ).bind(pid).bind(chap).bind(oi).bind(status).bind(content).fetch_one(&app.pool).await.unwrap()
        }
    };
    let s1 = mk(1, "drafted", "본문1").await;   // 보존(prefix)
    let _s2 = mk(2, "approved", "본문2").await;  // 보존(prefix)
    let s3 = mk(3, "pending", "").await;        // 리셋(빈 절)
    let s4 = mk(4, "drafted", "섬본문").await;  // 섬 — 스냅숏 후 리셋
    let s5 = mk(5, "needs_review", "부실본문").await; // 리셋(미완)
    for (nid, n) in [(s1, 2i64), (s4, 2), (s5, 1)] {
        for i in 0..n {
            ondol_core::sqlx::query("INSERT INTO book_node_revisions (node_id, content, source, reason) VALUES ($1,$2,'ai','집필')")
                .bind(nid).bind(format!("v{i}")).execute(&app.pool).await.unwrap();
        }
    }
    // 캐논: 보존 출처 / 섬 출처 / 출처 미상(전부 자동) + 수동(plan)
    for (src, node) in [("writing", Some(s1)), ("writing", Some(s4)), ("writing", None)] {
        ondol_core::sqlx::query("INSERT INTO book_canon (project_id, statement, source, node_id) VALUES ($1,$2,$3,$4)")
            .bind(pid).bind(format!("사실-{src}-{node:?}")).bind(src).bind(node)
            .execute(&app.pool).await.unwrap();
    }
    ondol_core::sqlx::query("INSERT INTO book_canon (project_id, statement, source) VALUES ($1,'수동 설정','plan')")
        .bind(pid).execute(&app.pool).await.unwrap();
    // 복선: 섬이 회수한 것(재오픈 대상) / 보존 절이 회수한 것(유지)
    for (label, node) in [("떡밥A", s4), ("떡밥B", s1)] {
        ondol_core::sqlx::query("INSERT INTO book_threads (project_id, label, status, resolved_node) VALUES ($1,$2,'resolved',$3)")
            .bind(pid).bind(label).bind(node).execute(&app.pool).await.unwrap();
    }
    // 잔여 잡
    ondol_core::sqlx::query("INSERT INTO book_jobs (project_id, node_id, kind) VALUES ($1,$2,'section')")
        .bind(pid).bind(s3).execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();

    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/reset"), &format!("/studio/{pid}/outline"), &[])
        .await;
    assert_eq!(res.status(), 303);

    // 보존 구간은 그대로(본문·이력)
    let (c1, r1): (String, i64) = ondol_core::sqlx::query_as(
        "SELECT content, (SELECT COUNT(*) FROM book_node_revisions WHERE node_id=$1) FROM book_nodes WHERE id=$1",
    ).bind(s1).fetch_one(&app.pool).await.unwrap();
    assert_eq!((c1.as_str(), r1), ("본문1", 2), "prefix 보존");
    // 섬: 비워지되 스냅숏 1건
    let (c4, st4): (String, String) = ondol_core::sqlx::query_as("SELECT content, status FROM book_nodes WHERE id=$1")
        .bind(s4).fetch_one(&app.pool).await.unwrap();
    assert_eq!((c4.as_str(), st4.as_str()), ("", "pending"), "섬 리셋");
    let snaps: Vec<(String, String)> = ondol_core::sqlx::query_as(
        "SELECT reason, content FROM book_node_revisions WHERE node_id=$1",
    ).bind(s4).fetch_all(&app.pool).await.unwrap();
    assert_eq!(snaps.len(), 1, "섬은 스냅숏 1건만");
    assert_eq!(snaps[0], ("st.rev.reset_kept".into(), "섬본문".into()));
    // 미완 리셋 절: 이력 0, 사유 비움
    let (c5, rr5, r5): (String, String, i64) = ondol_core::sqlx::query_as(
        "SELECT content, review_reason, (SELECT COUNT(*) FROM book_node_revisions WHERE node_id=$1) FROM book_nodes WHERE id=$1",
    ).bind(s5).fetch_one(&app.pool).await.unwrap();
    assert_eq!((c5.as_str(), rr5.as_str(), r5), ("", "", 0));
    // 캐논: 보존 출처·수동만 생존
    let canon: Vec<String> = ondol_core::sqlx::query_scalar(
        "SELECT statement FROM book_canon WHERE project_id=$1 ORDER BY id",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(canon.len(), 2, "섬 출처·출처 미상 자동 캐논 삭제: {canon:?}");
    assert!(canon[0].contains("writing") && canon[1] == "수동 설정");
    // 복선: 섬이 회수한 것만 재오픈
    let threads: Vec<(String, String)> = ondol_core::sqlx::query_as(
        "SELECT label, status FROM book_threads WHERE project_id=$1 ORDER BY id",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(threads, vec![("떡밥A".into(), "open".into()), ("떡밥B".into(), "resolved".into())]);
    // 큐 비움 + 프로젝트 재개 가능 상태
    let (jobs, st, paused): (i64, String, bool) = ondol_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_jobs WHERE project_id=$1), status, paused FROM book_projects WHERE id=$1",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!((jobs, st.as_str(), paused), (0, "writing", false), "큐 비움 + prefix 있어 writing 유지");
    // 대시보드에 초기화 카드/현재 상태가 렌더된다(문구는 confirm에 서버 조립)
    let html = app.cget_text(&admin.client, &format!("/studio/{pid}")).await;
    assert!(html.contains("/studio/") && html.contains("reset"), "초기화 카드 렌더");
}

// ── D-107: 장 비평 → 절 정밀 퇴고 + 장별 md + 목표 글자수 ───────────────────

/// 비평 적용: "지적된 절만"은 해당 절에만 자기 지시문으로, "장 전체"는 소견을 전 절에.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn critique_apply_targets_flagged_sections_only() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "비평QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let mk = |oi: i64| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,char_count)
                 VALUES ($1,$2,$3,1,'section','절','drafted','본문',2) RETURNING id",
            ).bind(pid).bind(chap).bind(oi).fetch_one(&app.pool).await.unwrap()
        }
    };
    let s1 = mk(1).await;
    let s2 = mk(2).await;
    let s3 = mk(3).await;
    // 비평(모델 없이 직접 삽입 — run 경로의 LLM 의존 제거): s2만 지적 + 장 소견.
    let findings = format!(
        r#"[{{"node_id":{s2},"title":"절","issue":"전개가 급함","suggestion":"감정 묘사를 추가"}}]"#
    );
    let cid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_critiques (project_id, chapter_id, overall, findings) VALUES ($1,$2,'대사가 설명조',$3) RETURNING id",
    ).bind(pid).bind(chap).bind(&findings).fetch_one(&app.pool).await.unwrap();
    // 목차에 비평 블록 렌더
    let html = app.cget_text(&admin.client, &format!("/studio/{pid}/outline")).await;
    assert!(html.contains("전개가 급함") && html.contains("대사가 설명조"), "비평 표시");

    // 지적된 절만 퇴고 → s2에만 review 잡, 지시문에 지적 내용 포함
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/critique/{cid}/apply"), &format!("/studio/{pid}/outline"), &[("scope", "flagged")])
        .await;
    assert_eq!(res.status(), 303);
    let jobs: Vec<(i64, String)> = ondol_core::sqlx::query_as(
        "SELECT node_id, directive FROM book_jobs WHERE project_id=$1 AND kind='review' AND status='pending'",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(jobs.len(), 1, "지적된 절만: {jobs:?}");
    assert_eq!(jobs[0].0, s2);
    assert!(jobs[0].1.contains("전개가 급함") && jobs[0].1.contains("감정 묘사"), "자기 지적이 지시문으로");
    let _ = (s1, s3);

    // 장 전체 퇴고 → 완료 절 3개 전부, 지시문 = 장 소견 (기존 잡 비우고)
    ondol_core::sqlx::query("DELETE FROM book_jobs WHERE project_id=$1").bind(pid).execute(&app.pool).await.unwrap();
    app.post_form(&admin.client, &format!("/studio/{pid}/critique/{cid}/apply"), &format!("/studio/{pid}/outline"), &[("scope", "chapter")]).await;
    let jobs: Vec<(i64, String)> = ondol_core::sqlx::query_as(
        "SELECT node_id, directive FROM book_jobs WHERE project_id=$1 AND kind='review' AND status='pending'",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(jobs.len(), 3, "장 전체 소견은 전 절에");
    assert!(jobs.iter().all(|(_, d)| d == "대사가 설명조"));

    // 본문 없는 장 비평 → 안내 배너로 거부(LLM 호출 없음)
    let chap2: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,10,0,'chapter','빈장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let c2 = chap2.to_string();
    let res = app
        .post_form(&admin.client, &format!("/studio/{pid}/critique"), &format!("/studio/{pid}/outline"), &[("chapter", c2.as_str())])
        .await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("err=crit_empty"), "빈 장은 비평 거부: {}", location(&res));
    // 뒷정리: 남긴 대기 잡이 뒤 테스트의 워커 틱 예산을 훔치지 않게 일시정지(D-106 서사 순서 처리).
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
        .bind(pid).execute(&app.pool).await.unwrap();
}

/// 목표 글자수 수정(클램프 포함) + 장별 md 내보내기.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn target_chars_edit_and_chapter_markdown_export() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "분량QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','첫장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let sec: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count)
         VALUES ($1,$2,1,1,'section','첫절','절의 본문입니다',8) RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 목표 글자수 수정 — + 삽입 절의 기본 2000자를 바꿀 수 있어야(D-107).
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{sec}"), &format!("/studio/{pid}/outline"),
        &[("title", "첫절"), ("brief", "b"), ("target_chars", "5000")]).await;
    let (tc,): (i64,) = ondol_core::sqlx::query_as("SELECT target_chars FROM book_nodes WHERE id=$1")
        .bind(sec).fetch_one(&app.pool).await.unwrap();
    assert_eq!(tc, 5000);
    // 하한 클램프(300)
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{sec}"), &format!("/studio/{pid}/outline"),
        &[("title", "첫절"), ("brief", "b"), ("target_chars", "50")]).await;
    let (tc,): (i64,) = ondol_core::sqlx::query_as("SELECT target_chars FROM book_nodes WHERE id=$1")
        .bind(sec).fetch_one(&app.pool).await.unwrap();
    assert_eq!(tc, 300, "상식 범위 클램프");
    // 비우면 유지
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{sec}"), &format!("/studio/{pid}/outline"),
        &[("title", "첫절"), ("brief", "b"), ("target_chars", "")]).await;
    let (tc,): (i64,) = ondol_core::sqlx::query_as("SELECT target_chars FROM book_nodes WHERE id=$1")
        .bind(sec).fetch_one(&app.pool).await.unwrap();
    assert_eq!(tc, 300, "빈 입력은 유지");

    // 장별 md: 그 장의 절 본문만 담긴 파일
    let res = app.cget(&admin.client, &format!("/studio/{pid}/export/markdown?chapter={chap}")).await;
    assert_eq!(res.status(), 200);
    let md = res.text().await.unwrap();
    assert!(md.contains("# 첫장") && md.contains("## 첫절") && md.contains("절의 본문입니다"), "장 md: {md}");
    // 존재하지 않는 장이면 목차로
    let res = app.cget(&admin.client, &format!("/studio/{pid}/export/markdown?chapter=999999")).await;
    assert_eq!(res.status(), 303);
}

/// 바이블 수정(D-107 후속): 캐논·캐릭터·세계관·플롯비트 — 삭제만 있고 수정이 없던 공백.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn bible_items_can_be_updated() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "바이블수정QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let bible = format!("/studio/{pid}/bible");

    let canon: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_canon (project_id, statement, source) VALUES ($1,'옛 문장','plan') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let ch: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_characters (project_id, name, role) VALUES ($1,'서린','주인공') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let lore: i64 = ondol_core::sqlx::query_scalar(
        r#"INSERT INTO book_lore (project_id, kind, "key", value) VALUES ($1,'setting','등대','낡음') RETURNING id"#,
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let beat: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_plot_beats (project_id, label, description, order_index) VALUES ($1,'발단','시작',0) RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();

    // 캐논
    app.post_form(&admin.client, &format!("{bible}/canon/{canon}"), &bible, &[("statement", "새 문장")]).await;
    let (s,): (String,) = ondol_core::sqlx::query_as("SELECT statement FROM book_canon WHERE id=$1")
        .bind(canon).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s, "새 문장");
    // 캐릭터(전 필드)
    app.post_form(&admin.client, &format!("{bible}/character/{ch}"), &bible,
        &[("name", "서린2"), ("role", "조연"), ("personality", "냉정"), ("voice", "존댓말"),
          ("motivation", ""), ("flaw", ""), ("arc", ""), ("relationships", ""), ("appearance", "")]).await;
    let (n, r, p): (String, String, String) = ondol_core::sqlx::query_as(
        "SELECT name, role, personality FROM book_characters WHERE id=$1",
    ).bind(ch).fetch_one(&app.pool).await.unwrap();
    assert_eq!((n.as_str(), r.as_str(), p.as_str()), ("서린2", "조연", "냉정"));
    // 세계관(종류 변경 포함)
    app.post_form(&admin.client, &format!("{bible}/lore/{lore}"), &bible,
        &[("kind", "rule"), ("key", "등대의 규칙"), ("value", "밤에만 켠다")]).await;
    let (k, key, v): (String, String, String) = ondol_core::sqlx::query_as(
        r#"SELECT kind, "key", value FROM book_lore WHERE id=$1"#,
    ).bind(lore).fetch_one(&app.pool).await.unwrap();
    assert_eq!((k.as_str(), key.as_str(), v.as_str()), ("rule", "등대의 규칙", "밤에만 켠다"));
    // 플롯 비트
    app.post_form(&admin.client, &format!("{bible}/beat/{beat}"), &bible,
        &[("label", "전개"), ("description", "갈등 심화")]).await;
    let (l2, d2): (String, String) = ondol_core::sqlx::query_as(
        "SELECT label, description FROM book_plot_beats WHERE id=$1",
    ).bind(beat).fetch_one(&app.pool).await.unwrap();
    assert_eq!((l2.as_str(), d2.as_str()), ("전개", "갈등 심화"));

    // 프로젝트 격리: 다른 프로젝트 경로로는 수정 불가(WHERE project_id 바인딩)
    let res2 = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "남의책"), ("model_preset", "local")])
        .await;
    let pid2: i64 = location(&res2).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    app.post_form(&admin.client, &format!("/studio/{pid2}/bible/canon/{canon}"), &format!("/studio/{pid2}/bible"),
        &[("statement", "탈취 시도")]).await;
    let (s,): (String,) = ondol_core::sqlx::query_as("SELECT statement FROM book_canon WHERE id=$1")
        .bind(canon).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s, "새 문장", "다른 프로젝트 경로로는 수정 불가");
    // 화면에 수정 폼(update 엔드포인트) 렌더
    let html = app.cget_text(&admin.client, &bible).await;
    assert!(html.contains(&format!("bible/canon/{canon}\"")) || html.contains(&format!("bible/canon/{canon}")), "행 수정 폼 렌더");
}

// ── D-108 ②: 권(部) 구분자 — 추가·경계 이동·삭제·표시 ──────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn part_divider_add_move_delete_and_display() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "권QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    // 3개 장, 각 장에 본문 있는 절 1개
    let mut chaps = Vec::new();
    let mut secs = Vec::new();
    for (i, t) in ["일장", "이장", "삼장"].iter().enumerate() {
        let c: i64 = ondol_core::sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,$2,0,'chapter',$3) RETURNING id",
        ).bind(pid).bind((i * 2) as i64).bind(t).fetch_one(&app.pool).await.unwrap();
        let s: i64 = ondol_core::sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,char_count)
             VALUES ($1,$2,$3,1,'section','절','drafted','본문이다',4) RETURNING id",
        ).bind(pid).bind(c).bind((i * 2 + 1) as i64).fetch_one(&app.pool).await.unwrap();
        chaps.push(c);
        secs.push(s);
    }

    // "여기부터 새 권": 이장 위에 구분자 → [일장, 절, 📚, 이장, 절, 삼장, 절]
    let before = chaps[1].to_string();
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/add"), &format!("/studio/{pid}/outline"),
        &[("kind", "part"), ("before", before.as_str()), ("title", "이권")]).await;
    let order: Vec<(String, String)> = ondol_core::sqlx::query_as(
        "SELECT kind, title FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    let kinds: Vec<&str> = order.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(kinds, vec!["chapter", "section", "part", "chapter", "section", "chapter", "section"], "이장 위에 구분자");
    let part_id: i64 = ondol_core::sqlx::query_scalar(
        "SELECT id FROM book_nodes WHERE project_id=$1 AND kind='part'",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();

    // 목차 화면: 권 헤더 + "여기부터 새 권" 버튼 렌더
    let html = app.cget_text(&admin.client, &format!("/studio/{pid}/outline")).await;
    assert!(html.contains("이권"), "권 헤더 렌더");
    assert!(html.contains(r#"name="kind" value="part""#), "여기부터 새 권 버튼");

    // 구분자 ↑ = 경계가 장 단위로 이동(일장이 이권 소속으로) — 내용 순서(절)는 불변
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{part_id}/move"), &format!("/studio/{pid}/outline"), &[("dir", "up")]).await;
    let kinds2: Vec<String> = ondol_core::sqlx::query_scalar(
        "SELECT kind FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(kinds2[0], "part", "구분자가 맨 앞으로(일장을 넘어감)");
    // 이동은 구분자만 — 완료 절이 stale로 바뀌지 않아야 한다(내용 순서 불변)…는
    // 현재 mark_downstream_stale이 위치 기준이라 보수적으로 stale이 될 수 있음 — 확인:
    let stale_cnt: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND status='stale'",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(stale_cnt, 0, "권 구분자 이동은 절 순서가 안 바뀌므로 stale 없음");

    // 리더 표지: 권 헤더(📚 이권) + 절 페이지 브레드크럼에 권 표시
    let html = app.cget_text(&admin.client, &format!("/books/{pid}")).await;
    assert!(html.contains("이권"), "리더 표지에 권 헤더");
    let html = app.cget_text(&admin.client, &format!("/books/{pid}/{}", secs[0])).await;
    assert!(html.contains("이권"), "절 브레드크럼/장 표지에 권");

    // md 내보내기: 권 헤딩 포함
    let md = app.cget(&admin.client, &format!("/studio/{pid}/export/markdown")).await.text().await.unwrap();
    assert!(md.contains("# 이권"), "md에 권 헤딩: {md}");

    // 구분자 삭제 = 책갈피만 제거 — 장·절 보존, stale 없음
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{part_id}/delete"), &format!("/studio/{pid}/outline"), &[]).await;
    let (nodes, stale): (i64, i64) = ondol_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1),
                (SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND status='stale')",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!((nodes, stale), (6, 0), "구분자만 사라지고 장·절 보존 + 파급 없음");
}

// ── D-108 ③: 표지·BGM — 업로드/교체/삭제/상속 ──────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn book_media_upload_inherit_replace_delete() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "미디어QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let part: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'part','일권') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,1,0,'chapter','일장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let sec: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status,content,char_count)
         VALUES ($1,$2,2,1,'section','일절','drafted','본문',2) RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    let upload = |node: Option<i64>, kind: &'static str, fname: &'static str, bytes: Vec<u8>| {
        let app = &app;
        let admin = &admin;
        async move {
            // 멀티파트 CSRF는 쿼리스트링으로(D-067 — 본문은 버퍼링하지 않음).
            let csrf = app.csrf(&admin.client, &format!("/studio/{pid}/outline")).await;
            let mut form = reqwest::multipart::Form::new()
                .text("back", "outline")
                .text("kind", kind);
            if let Some(n) = node {
                form = form.text("node_id", n.to_string());
            }
            form = form.part("file", reqwest::multipart::Part::bytes(bytes).file_name(fname));
            admin.client
                .post(format!("{}/studio/{pid}/media?csrf_token={csrf}", app.base))
                .multipart(form)
                .send()
                .await
                .expect("업로드 실패")
        }
    };

    // 권에 BGM, 책 레벨(node 없음)에 BGM — 절 페이지 상속 검증 준비
    let res = upload(Some(part), "audio", "vol_theme.mp3", b"ID3fakeaudio".to_vec()).await;
    assert_eq!(res.status(), 303);
    let res = upload(None, "audio", "book_theme.mp3", b"ID3fakeaudio2".to_vec()).await;
    assert_eq!(res.status(), 303);
    // 장에 표지 이미지(1x1 PNG — 정규화 백스톱이 jpg로 변환)
    let png_1x1: Vec<u8> = vec![
        0x89,0x50,0x4E,0x47,0x0D,0x0A,0x1A,0x0A,0x00,0x00,0x00,0x0D,0x49,0x48,0x44,0x52,
        0x00,0x00,0x00,0x01,0x00,0x00,0x00,0x01,0x08,0x02,0x00,0x00,0x00,0x90,0x77,0x53,
        0xDE,0x00,0x00,0x00,0x0C,0x49,0x44,0x41,0x54,0x08,0xD7,0x63,0xF8,0xCF,0xC0,0x00,
        0x00,0x00,0x03,0x00,0x01,0x9A,0x60,0xE1,0xD5,0x00,0x00,0x00,0x00,0x49,0x45,0x4E,
        0x44,0xAE,0x42,0x60,0x82,
    ];
    let res = upload(Some(chap), "image", "cover.png", png_1x1).await;
    assert_eq!(res.status(), 303);
    // 지원하지 않는 형식은 배너로 거부
    let res = upload(Some(chap), "audio", "bad.wav", b"RIFF".to_vec()).await;
    assert!(location(&res).contains("err=media_type"), "형식 거부: {}", location(&res));

    let cnt: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM book_node_media WHERE project_id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(cnt, 3, "권 BGM + 책 BGM + 장 표지");

    // 절 페이지: 장 표지 배경 + BGM은 절/장에 없으니 권 테마 상속(+상속 표기)
    let html = app.cget_text(&admin.client, &format!("/books/{pid}/{sec}")).await;
    assert!(html.contains("bk-chcover") && html.contains("style=\"background:center/cover"), "장 표지 이미지 배경");
    assert!(html.contains("vol_theme.mp3") && html.contains("<audio"), "권 BGM 상속 재생: 플레이어");
    // 절에 BGM을 직접 걸면 오버라이드
    let res = upload(Some(sec), "audio", "sec_theme.ogg", b"OggSfake".to_vec()).await;
    assert_eq!(res.status(), 303);
    let html = app.cget_text(&admin.client, &format!("/books/{pid}/{sec}")).await;
    assert!(html.contains("sec_theme.ogg"), "절 오버라이드 우선");

    // 교체: 같은 (권, audio)에 재업로드 → 행 1개 유지 + 옛 파일은 삭제 잡큐로
    let (old_stored,): (String,) = ondol_core::sqlx::query_as(
        "SELECT stored_name FROM book_node_media WHERE project_id=$1 AND node_id=$2 AND kind='audio'",
    ).bind(pid).bind(part).fetch_one(&app.pool).await.unwrap();
    upload(Some(part), "audio", "vol_theme2.mp3", b"ID3newaudio".to_vec()).await;
    let (rows, queued): (i64, i64) = ondol_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_node_media WHERE project_id=$1 AND node_id=$2 AND kind='audio'),
                (SELECT COUNT(*) FROM file_delete_jobs WHERE stored_name=$3)",
    ).bind(pid).bind(part).bind(&old_stored).fetch_one(&app.pool).await.unwrap();
    assert_eq!((rows, queued), (1, 1), "교체 모델: 행 1개 + 옛 파일 정리 잡");

    // 장 삭제 → 장 표지 파일도 잡큐로 (서브트리 미디어 정리)
    let (chap_stored,): (String,) = ondol_core::sqlx::query_as(
        "SELECT stored_name FROM book_node_media WHERE project_id=$1 AND node_id=$2 AND kind='image'",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/node/{chap}/delete"), &format!("/studio/{pid}/outline"), &[]).await;
    let queued: i64 = ondol_core::sqlx::query_scalar("SELECT COUNT(*) FROM file_delete_jobs WHERE stored_name=$1")
        .bind(&chap_stored).fetch_one(&app.pool).await.unwrap();
    assert_eq!(queued, 1, "장 삭제 시 표지 파일 정리 잡");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn outline_generate_runs_async_via_job_queue() {
    // D-109: 목차 생성은 가장 긴 LLM 호출 — HTTP 안에서 돌리면 타임아웃이라 잡 큐로.
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "비동기목차QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    let gen_path = format!("/studio/{pid}/outline/generate");
    let outline_path = format!("/studio/{pid}/outline");

    // 테스트 DB는 실행 간 지속되므로(D-044) 지난 실행의 배정을 먼저 걷어낸다.
    ondol_core::sqlx::query("DELETE FROM ai_assignments WHERE purpose IN ('studio','studio_planner')")
        .execute(&app.pool)
        .await
        .unwrap();

    // ① 프리셋 미배정 → 즉시 err=ai 안내(잡을 넣어봐야 실패만 쌓인다), 잡 미적재.
    let res = app.post_form(&admin.client, &gen_path, &outline_path, &[("chapters", "2")]).await;
    assert!(location(&res).contains("err=ai"), "프리셋 없으면 즉시 안내: {}", location(&res));
    let jobs: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND kind='outline'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs, 0, "프리셋 없으면 잡 미적재");

    // 닿지 않는 주소의 프리셋을 studio에 배정(워커 호출이 즉시 실패하도록).
    let name = format!("QA-비동기-{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/ai/preset",
            "/admin/ai",
            &[
                ("name", &name),
                ("provider", "openai_compat"),
                ("model", "qa"),
                ("base_url", "http://127.0.0.1:9/v1"),
                ("key", ""),
                ("context_window", "16000"),
                ("output_tokens", "1000"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let preset_id: i64 =
        ondol_core::sqlx::query_scalar("SELECT id FROM ai_presets WHERE name=$1")
            .bind(&name)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    let pid_s = preset_id.to_string();
    app.post_form(&admin.client, "/admin/ai/assign", "/admin/ai", &[("purpose", "studio"), ("preset_id", &pid_s)])
        .await;

    // ② 생성 요청 → 즉시 목차로 리다이렉트(동기 LLM 호출 없음), 잡이 pending으로 적재.
    let res = app
        .post_form(&admin.client, &gen_path, &outline_path, &[("chapters", "2"), ("parts", "2")])
        .await;
    assert_eq!(location(&res), outline_path, "즉시 리다이렉트(타임아웃 없음)");
    let (status, directive): (String, String) = ondol_core::sqlx::query_as(
        "SELECT status, directive FROM book_jobs WHERE project_id=$1 AND kind='outline'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(status, "pending");
    assert!(directive.contains("\"chapters\":2") && directive.contains("\"parts\":2"), "파라미터가 directive에: {directive}");

    // 페이지에 진행 배너 + gen-status 폴링 엔드포인트.
    let html = app.cget_text(&admin.client, &outline_path).await;
    assert!(html.contains("id=\"gen-banner\""), "진행 배너 표시");
    let st = app.cget_text(&admin.client, &format!("/studio/{pid}/outline/gen-status")).await;
    assert!(st.contains("pending"), "gen-status: {st}");

    // ③ 대기 중 재요청은 중복 적재하지 않는다.
    app.post_form(&admin.client, &gen_path, &outline_path, &[("chapters", "5")]).await;
    let jobs: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND kind='outline'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs, 1, "대기 중 중복 적재 방지");

    // ④ 워커가 처리 — 모델 주소가 닿지 않으므로 재시도 소진 후 failed + 사유 저장.
    for _ in 0..5 {
        let _ = ondol_core::book::process_queue(&app.state).await;
    }
    let (status, last_error): (String, String) = ondol_core::sqlx::query_as(
        "SELECT status, last_error FROM book_jobs WHERE project_id=$1 AND kind='outline'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(status, "failed", "재시도 소진 후 failed");
    assert!(!last_error.is_empty(), "실패 사유 저장");
    let st = app.cget_text(&admin.client, &format!("/studio/{pid}/outline/gen-status")).await;
    assert!(st.contains("failed"), "gen-status 실패 반영: {st}");
    let html = app.cget_text(&admin.client, &outline_path).await;
    assert!(!html.contains("id=\"gen-banner\""), "실패 후 진행 배너 없음");
    assert!(html.contains("목차 생성에 실패"), "실패 배너 표시");

    // 정리: 다른 테스트의 워커 틱을 방해하지 않도록 일시정지 + 닿지 않는 프리셋 배정 회수(관례).
    ondol_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id=$1")
        .bind(pid)
        .execute(&app.pool)
        .await
        .unwrap();
    ondol_core::sqlx::query("DELETE FROM ai_assignments WHERE preset_id=$1")
        .bind(preset_id)
        .execute(&app.pool)
        .await
        .unwrap();
    ondol_core::sqlx::query("DELETE FROM ai_presets WHERE id=$1")
        .bind(preset_id)
        .execute(&app.pool)
        .await
        .unwrap();
}

// ── D-138 회귀: 스튜디오 발행이 위키·게시판 권한을 우회 ──────────────────────
// 발행 경로는 wiki_pages 에 직접 upsert 하고 boards.write_level 을 보지 않아,
// Studio 권한만으로 (1) 잠긴 위키 문서를 이력 없이 덮어쓰고 (2) 쓰기 제한 게시판에 글을
// 넣을 수 있었다. 같은 저장소의 일반 편집·ai::compose 는 두 규칙을 정확히 지키고 있었다.

/// 잠긴 위키 문서는 Studio 권한만으로 덮어쓸 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn studio_publish_cannot_overwrite_locked_wiki_page() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    app.grant_caps(&author.username, &["studio"]).await;

    let res = app
        .post_form(&author.client, "/studio", "/studio/new", &[("title", "잠금테스트책"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();

    // 발행 대상이 될 색인 문서를 미리 만들고 잠근다
    ondol_core::sqlx::query(
        "INSERT INTO wiki_pages (title, content, is_locked, updated_at) VALUES ($1,'원본',true,now())
         ON CONFLICT (title) DO UPDATE SET content='원본', is_locked=true",
    )
    .bind("잠금테스트책")
    .execute(&app.pool)
    .await
    .unwrap();

    let res = app
        .post_form(&author.client, &format!("/studio/{pid}/publish/wiki"), &format!("/studio/{pid}/publish"), &[])
        .await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("error=wiki_denied"), "잠긴 문서는 거부: {}", location(&res));

    let content: String =
        ondol_core::sqlx::query_scalar("SELECT content FROM wiki_pages WHERE title = $1")
            .bind("잠금테스트책")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(content, "원본", "잠긴 문서 본문이 덮어써지면 안 된다");
}

/// 쓰기 레벨이 높은 게시판에는 Studio 권한만으로 발행할 수 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn studio_publish_respects_board_write_level() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    app.grant_caps(&author.username, &["studio"]).await;

    let slug = format!("hi{}", common::uniq());
    ondol_core::sqlx::query(
        "INSERT INTO boards (slug, name, description, write_level) VALUES ($1,$1,'',9)",
    )
    .bind(&slug)
    .execute(&app.pool)
    .await
    .unwrap();

    let res = app
        .post_form(&author.client, "/studio", "/studio/new", &[("title", "레벨테스트책"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();

    let res = app
        .post_form(
            &author.client,
            &format!("/studio/{pid}/publish/board"),
            &format!("/studio/{pid}/publish"),
            &[("board", slug.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("error=board_denied"), "쓰기 레벨 미달은 거부: {}", location(&res));

    let posts: i64 = ondol_core::sqlx::query_scalar(
        "SELECT COUNT(*) FROM posts p JOIN boards b ON b.id = p.board_id WHERE b.slug = $1",
    )
    .bind(&slug)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(posts, 0, "글이 생성되면 안 된다");
}

/// D-138 회귀: 목차 재생성이 집필된 본문을 말없이 파괴하지 않는다.
///
/// `outline_generate`는 워커가 `DELETE FROM book_nodes` 후 새 목차를 넣는 파괴적 조작인데,
/// clear/delete/move/reset 6곳과 달리 **혼자 busy 가드가 없었고** 확인 절차도 없었다.
/// 리비전도 CASCADE 로 함께 사라져 200절짜리 책이 클릭 한 번에 복구 불가로 소실됐다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn outline_regenerate_requires_confirm_when_content_exists() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "본문보호책"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();

    // 집필된 절이 있는 상태를 만든다
    ondol_core::sqlx::query(
        "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, content, char_count, status)
         VALUES ($1, NULL, 0, 1, 'section', '1절', '이미 쓴 원고', 1200, 'done')",
    )
    .bind(pid)
    .execute(&app.pool)
    .await
    .unwrap();

    // 확인 없이 재생성 시도 → 거부되고 본문이 남아 있어야 한다
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/outline/generate"),
            &format!("/studio/{pid}/outline"),
            &[("chapters", "3")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("err=has_content"), "확인 없이는 거부: {}", location(&res));

    let (kept,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_nodes WHERE project_id=$1 AND COALESCE(char_count,0) > 0",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(kept, 1, "집필된 절이 보존돼야 한다");

    // 잡도 적재되지 않았어야 한다(워커가 나중에 지우면 같은 사고)
    let (jobs,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND kind='outline'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs, 0, "거부됐으면 생성 잡도 없어야 한다");
}

/// 잠금은 **풀 밖 커넥션**으로, 그리고 **할 일이 있을 때만** 연다 (D-154).
///
/// 세션 advisory lock 은 잠근 커넥션을 붙잡고 있어야 유지되는데, 이 워커의 한 틱은
/// LLM 왕복이 여러 번 들어가 수 분이 걸린다 — 공유 풀의 커넥션 하나가 그동안 요청 처리에서
/// 빠진다. 여기서는 "언제 커넥션을 여는가"를 잘못된 URL 로 관찰한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn worker_opens_lock_connection_only_when_there_is_work() {
    let Some(app) = TestApp::spawn().await else { return };
    // 잔여 잡이 섞이지 않도록 정리
    ondol_core::sqlx::query("DELETE FROM book_jobs").execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("UPDATE book_nodes SET status='pending' WHERE status IN ('generating','reviewing')")
        .execute(&app.pool)
        .await
        .unwrap();

    // 잠금 전용 커넥션만 이 URL 을 쓴다(나머지 조회는 공유 풀).
    let mut broken = app.state.clone();
    broken.config.database_url = "postgres://nobody:nobody@127.0.0.1:1/none".to_string();

    // 대기 잡이 없으면 커넥션을 열지 않으므로 성공한다.
    assert!(
        ondol_core::book::process_queue(&broken).await.is_ok(),
        "할 일이 없는 틱은 잠금 커넥션을 열지 않는다"
    );

    // 대기 잡이 생기면 잠금 커넥션을 연다 → 죽은 URL 이라 오류로 드러난다.
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "잠금QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,1,1,'section','절') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("INSERT INTO book_jobs (project_id,node_id,kind) VALUES ($1,$2,'section')")
        .bind(pid)
        .bind(nid)
        .execute(&app.pool)
        .await
        .unwrap();
    assert!(
        ondol_core::book::process_queue(&broken).await.is_err(),
        "할 일이 있으면 잠금 커넥션을 연다(그래서 죽은 URL 은 실패한다)"
    );

    // 정상 URL 이면 그대로 처리된다(모델 미설정이라 잡은 실패하지만 틱 자체는 성공).
    let _ = ondol_core::book::process_queue(&app.state).await;
    let (left,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM book_jobs WHERE node_id=$1 AND status='pending'")
            .bind(nid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(left, 0, "정상 경로에서는 잡이 집혀 처리(재시도/실패)된다");
}

/// 워커가 쓰는 중인 절은 저장·재집필을 막고 **이유를 알린다** (D-156).
///
/// 예전에는 `node_edit` 이 그대로 저장했다가 LLM 응답이 도착하면 사람의 수정이 덮여 사라졌고
/// (화면상 "저장했는데 되돌아갔다"), `node_regenerate` 는 이미 도는 잡 때문에 새 잡이 안 들어가
/// **조용히 무효화**됐다(피드백 0). 이웃 핸들러(clear/delete/move)는 전부 가드가 있었다.
#[serial_test::serial] // 워커 상태(잡·노드)를 공유 DB 에서 손대므로 직렬화 (D-156)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editing_a_section_the_worker_is_writing_is_refused_with_notice() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "가드QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,status)
         VALUES ($1,$2,1,1,'section','작업중절','기존 본문','generating') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // ① 저장 거부 + 안내
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/node/{nid}/edit"),
            &format!("/studio/{pid}/node/{nid}"),
            &[("content", "사람이 고친 본문")],
        )
        .await;
    assert_eq!(location(&res), format!("/studio/{pid}/node/{nid}?err=busy"), "진행 중이면 거부");
    let (body,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM book_nodes WHERE id=$1")
        .bind(nid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(body, "기존 본문", "덮어쓰지 않는다(사람 수정이 사라지는 대신 거부)");
    let html = app.cget_text(&admin.client, &format!("/studio/{pid}/node/{nid}?err=busy")).await;
    assert!(!html.contains("st.banner.node_busy"), "카탈로그 키가 그대로 노출되면 안 된다");

    // ② 재집필도 조용히 무효화되지 않고 안내로 끝난다
    ondol_core::sqlx::query("INSERT INTO book_jobs (project_id,node_id,kind,status) VALUES ($1,$2,'section','running')")
        .bind(pid)
        .bind(nid)
        .execute(&app.pool)
        .await
        .unwrap();
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/node/{nid}/regenerate"),
            &format!("/studio/{pid}/node/{nid}"),
            &[],
        )
        .await;
    assert_eq!(location(&res), format!("/studio/{pid}/node/{nid}?err=busy"), "재집필도 안내로");

    // ③ 작업이 끝난 뒤에는 정상 저장된다
    ondol_core::sqlx::query("UPDATE book_nodes SET status='drafted' WHERE id=$1").bind(nid).execute(&app.pool).await.unwrap();
    ondol_core::sqlx::query("UPDATE book_jobs SET status='done' WHERE node_id=$1").bind(nid).execute(&app.pool).await.unwrap();
    app.post_form(
        &admin.client,
        &format!("/studio/{pid}/node/{nid}/edit"),
        &format!("/studio/{pid}/node/{nid}"),
        &[("content", "사람이 고친 본문")],
    )
    .await;
    let (body,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM book_nodes WHERE id=$1")
        .bind(nid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(body, "사람이 고친 본문", "완료 후에는 저장된다");
}

/// 모델 유래 텍스트는 최우선 지시로 승격되지 않고, 캐논은 승인 전까지 주입되지 않는다 (D-158).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial] // 워커 상태(잡)를 공유 DB 에서 손댄다
async fn model_derived_text_stays_out_of_system_prompt_and_canon_needs_approval() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "경계QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let nid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title,content,status)
         VALUES ($1,1,1,'section','절','본문이 있습니다.','drafted') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();

    // ① 비평(모델 산출) 지시는 origin='model' 로 적재된다
    ondol_core::book::enqueue_review_one(&app.pool, pid, nid, "더 어둡게", "model").await.unwrap();
    let (origin,): (String,) = ondol_core::sqlx::query_as(
        "SELECT directive_origin FROM book_jobs WHERE node_id=$1 ORDER BY id DESC LIMIT 1",
    )
    .bind(nid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(origin, "model", "비평 유래 지시는 모델 출처로 기록");

    // ② 자동 승격 캐논은 승인 대기로 들어오고, 승인 전에는 바이블에 '승인' 버튼이 보인다
    let cid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_canon (project_id, statement, source, status) VALUES ($1,'모델이 뽑은 설정','writing','pending') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let html = app.cget_text(&admin.client, &format!("/studio/{pid}/bible")).await;
    assert!(html.contains(&format!("/bible/canon/{cid}/approve")), "승인 버튼 노출");

    // ③ 승인하면 상태가 바뀐다 — 이후 집필·퇴고 프롬프트의 주입 대상이 된다
    app.post_form(
        &admin.client,
        &format!("/studio/{pid}/bible/canon/{cid}/approve"),
        &format!("/studio/{pid}/bible"),
        &[],
    )
    .await;
    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM book_canon WHERE id=$1")
        .bind(cid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(status, "approved");
}

// ── 진행 이벤트의 인스턴스 경계 (D-181) ──

/// 집필하는 인스턴스와 화면이 붙은 인스턴스는 **다를 수 있다**.
///
/// 예전에는 `book_progress` 가 프로세스 안 broadcast 라, 다른 서버에 붙은 사용자에게는
/// 진행이 실시간으로 오지 않았다(폴링 폴백으로 늦게만 보였다). 같은 풀 위에 팬아웃을 둘
/// 만들어 서로 다른 인스턴스를 흉내 내고, 한쪽이 발행한 것을 다른 쪽이 받는지 본다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn progress_events_cross_instance_boundary() {
    let Some(app) = TestApp::spawn().await else { return };
    use ondol_core::book::{ProgressEvent, PROGRESS_CHANNEL};
    use ondol_core::cluster::Fanout;

    let writer: Fanout<ProgressEvent> = Fanout::start(app.pool.clone(), PROGRESS_CHANNEL, 16);
    let viewer: Fanout<ProgressEvent> = Fanout::start(app.pool.clone(), PROGRESS_CHANNEL, 16);
    let mut rx = viewer.subscribe();

    // 이 테스트가 도는 동안 다른 테스트의 워커가 같은 채널로 발신할 수 있으므로,
    // node_id 를 표식으로 써서 **내 이벤트만** 본다.
    let marker = 900_000_000 + (std::process::id() as i64 % 1000);
    let event = ProgressEvent {
        project_id: 1,
        node_id: marker,
        status: "generating".into(),
        char_count: 0,
    };

    // LISTEN 이 붙기 전에 보낸 NOTIFY 는 아무도 못 듣는다 — 받을 때까지 되풀이해 발행한다.
    let got = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            writer.publish(event.clone());
            let deadline = std::time::Duration::from_millis(300);
            if let Ok(Ok(ev)) = tokio::time::timeout(deadline, rx.recv()).await {
                if ev.node_id == marker {
                    return ev;
                }
            }
        }
    })
    .await
    .expect("다른 인스턴스가 발행한 진행 이벤트를 받아야 한다");

    assert_eq!(got.status, "generating");
    assert_eq!(got.project_id, 1);
}

/// 발행한 인스턴스는 **자기 이벤트를 한 번만** 받는다 (D-181).
///
/// PG 는 발행자에게도 알림을 되돌려주므로, `origin` 봉투가 없으면 로컬 전달로 한 번,
/// 리스너로 또 한 번 — 같은 진행이 두 번 도착해 화면이 깜빡인다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publisher_does_not_hear_its_own_echo() {
    let Some(app) = TestApp::spawn().await else { return };
    use ondol_core::book::{ProgressEvent, PROGRESS_CHANNEL};
    use ondol_core::cluster::Fanout;

    let bus: Fanout<ProgressEvent> = Fanout::start(app.pool.clone(), PROGRESS_CHANNEL, 16);
    // 리스너가 붙을 시간을 준다 — 안 붙은 상태면 메아리가 올 리 없어 테스트가 무의미해진다.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let mut rx = bus.subscribe();

    let marker = 800_000_000 + (std::process::id() as i64 % 1000);
    bus.publish(ProgressEvent {
        project_id: 2,
        node_id: marker,
        status: "done".into(),
        char_count: 42,
    });

    let first = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
        .await
        .expect("로컬 전달은 즉시 와야 한다")
        .expect("수신");
    assert_eq!(first.node_id, marker);

    // 두 번째는 오지 않아야 한다 — NOTIFY 왕복보다 넉넉히 기다린 뒤 확인한다.
    let echo = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            match rx.recv().await {
                Ok(ev) if ev.node_id == marker => return ev,
                Ok(_) => continue, // 다른 테스트의 이벤트는 무시
                Err(_) => return ProgressEvent {
                    project_id: -1,
                    node_id: -1,
                    status: String::new(),
                    char_count: -1,
                },
            }
        }
    })
    .await;
    assert!(echo.is_err(), "자기가 보낸 알림이 되돌아와 두 번 도착하면 안 된다");
}
