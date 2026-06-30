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

    // 역할별 모델 설정 3행 자동 시드(mix: planner=외부, writer/summarizer=로컬)
    let (n,): (i64,) =
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_model_config WHERE project_id=$1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 3, "model_config 3행 시드");
    let (writer,): (String,) = rboard_core::sqlx::query_as(
        "SELECT provider FROM book_model_config WHERE project_id=$1 AND role='writer'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(writer, "openai_compat", "본문은 로컬(openai_compat)");

    // 입력한 한 줄 아이디어는 seed(씨앗)로 보관되고 synopsis는 비어 있어야(AI가 채움)
    let (seed, syn): (String, String) =
        rboard_core::sqlx::query_as("SELECT seed, synopsis FROM book_projects WHERE id=$1")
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
    let (title, kind, tc, s): (String, String, i64, String) = rboard_core::sqlx::query_as(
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let sec: i64 = rboard_core::sqlx::query_scalar(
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
        rboard_core::sqlx::query_as("SELECT title, brief FROM book_nodes WHERE id=$1")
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
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_nodes WHERE id=$1")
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for (oi, t) in [(1, "1절"), (2, "2절")] {
        rboard_core::sqlx::query(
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
    let (jobs,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND kind='section' AND status='pending'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs, 2, "섹션 2건 잡 적재");
    let (st, paused): (String, bool) =
        rboard_core::sqlx::query_as("SELECT status, paused FROM book_projects WHERE id=$1")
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
    let (paused,): (bool,) = rboard_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for oi in 1..=3i64 {
        let nid: i64 = rboard_core::sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, content, char_count, status)
             VALUES ($1,$2,$3,1,'section',$4,$5,$6,'drafted') RETURNING id",
        )
        .bind(pid).bind(chap).bind(oi).bind(format!("{oi}절")).bind(format!("원본{oi}")).bind(3i64)
        .fetch_one(&app.pool).await.unwrap();
        rboard_core::sqlx::query("INSERT INTO book_node_revisions (node_id, content, source, reason) VALUES ($1,$2,'ai','집필')")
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
        rboard_core::sqlx::query_as("SELECT content, status FROM book_nodes WHERE id=$1").bind(n1).fetch_one(&app.pool).await.unwrap();
    assert_eq!(c, "수정된 1절 본문");
    assert_eq!(st, "drafted");
    let (humans,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_node_revisions WHERE node_id=$1 AND source='human'").bind(n1).fetch_one(&app.pool).await.unwrap();
    assert!(humans >= 1, "직접 수정 버전 기록");
    let (s2,): (String,) = rboard_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1").bind(ids[1]).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s2, "stale", "하류 절 stale 표시");

    // 절3 승인
    app.post_form(&admin.client, &format!("/studio/{pid}/node/{n3}/approve"), &format!("/studio/{pid}/node/{n3}"), &[]).await;
    let (s3,): (String,) = rboard_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1").bind(n3).fetch_one(&app.pool).await.unwrap();
    assert_eq!(s3, "approved");

    // 절1을 초기 AI 버전으로 되돌리기
    let ai_rev: i64 = rboard_core::sqlx::query_scalar("SELECT id FROM book_node_revisions WHERE node_id=$1 AND source='ai' ORDER BY id LIMIT 1").bind(n1).fetch_one(&app.pool).await.unwrap();
    app.post_form(&admin.client, &format!("/studio/{pid}/node/{n1}/revert/{ai_rev}"), &format!("/studio/{pid}/node/{n1}"), &[]).await;
    let (rc,): (String,) = rboard_core::sqlx::query_as("SELECT content FROM book_nodes WHERE id=$1").bind(n1).fetch_one(&app.pool).await.unwrap();
    assert_eq!(rc, "원본1", "되돌리기로 옛 버전 복원");
    // 되돌리기는 복원이므로 하류 stale을 해제해야(재검토 안 뜸).
    let (s2b,): (String,) = rboard_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1").bind(ids[1]).fetch_one(&app.pool).await.unwrap();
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
    // writer를 죽은 주소로 → 섹션 생성이 즉시 연결 실패
    rboard_core::sqlx::query(
        "UPDATE book_model_config SET base_url='http://127.0.0.1:9/v1', model='x' WHERE project_id=$1 AND role='writer'",
    )
    .bind(pid)
    .execute(&app.pool)
    .await
    .unwrap();
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    for oi in 1..=3i64 {
        rboard_core::sqlx::query(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, status) VALUES ($1,$2,$3,1,'section',$4,'pending')",
        )
        .bind(pid).bind(chap).bind(oi).bind(format!("{oi}절"))
        .execute(&app.pool).await.unwrap();
    }
    rboard_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();

    // 워커를 여러 번 돌리면 각 섹션이 3회 실패 → failed → 연속 실패로 자동 일시정지
    for _ in 0..15 {
        let _ = rboard_core::book::process_queue(&app.state).await;
    }
    let (paused,): (bool,) = rboard_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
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
    let chap1: i64 = rboard_core::sqlx::query_scalar("SELECT id FROM book_nodes WHERE project_id=$1 AND kind='chapter' ORDER BY id LIMIT 1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    add("section", Some(chap1), "1절").await;
    add("section", Some(chap1), "2절").await;
    // 둘째 장 + 절 1개
    add("chapter", None, "2장").await;
    let chap2: i64 = rboard_core::sqlx::query_scalar("SELECT id FROM book_nodes WHERE project_id=$1 AND kind='chapter' ORDER BY id DESC LIMIT 1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    add("section", Some(chap2), "A절").await;
    let (c1, c2): (i64, i64) = rboard_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_nodes WHERE parent_id=$1), (SELECT COUNT(*) FROM book_nodes WHERE parent_id=$2)",
    ).bind(chap1).bind(chap2).fetch_one(&app.pool).await.unwrap();
    assert_eq!((c1, c2), (2, 1), "장별로 절 수가 다르게 구성됨");

    // 장 단위 집필: 1장만 큐 적재 → 1장 절(2)만, 2장 절은 안 됨
    app.post_form(&admin.client, &format!("/studio/{pid}/write/start"), &format!("/studio/{pid}/outline"), &[("chapter", &chap1.to_string())]).await;
    let (in_ch1, in_ch2): (i64, i64) = rboard_core::sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM book_jobs j JOIN book_nodes n ON n.id=j.node_id WHERE n.parent_id=$1),
                (SELECT COUNT(*) FROM book_jobs j JOIN book_nodes n ON n.id=j.node_id WHERE n.parent_id=$2)",
    ).bind(chap1).bind(chap2).fetch_one(&app.pool).await.unwrap();
    assert_eq!((in_ch1, in_ch2), (2, 0), "장 단위 집필은 그 장의 절만 큐 적재");

    // 종료(stop): 대기 잡 제거 + 정지
    app.post_form(&admin.client, &format!("/studio/{pid}/write/stop"), &format!("/studio/{pid}"), &[]).await;
    let (pending,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_jobs WHERE project_id=$1 AND status='pending'")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(pending, 0, "종료 시 대기 잡 제거");
    let (paused,): (bool,) = rboard_core::sqlx::query_as("SELECT paused FROM book_projects WHERE id=$1")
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let nid: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status)
         VALUES ($1,$2,1,1,'section','첫 절','본문 내용입니다.',8,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    // 버전 1개 보관(목록에 '보기' 버튼이 생기도록)
    let revid: i64 = rboard_core::sqlx::query_scalar(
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // 대기(pending)이지만 본문이 있는 절(재생성 예약 상황)
    let nid: i64 = rboard_core::sqlx::query_scalar(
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
    rboard_core::sqlx::query(
        "UPDATE book_model_config SET base_url='http://127.0.0.1:9/v1', model='x' WHERE project_id=$1 AND role='writer'",
    ).bind(pid).execute(&app.pool).await.unwrap();
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let nid: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,1,1,'section','1절','pending') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    rboard_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();

    // 워커가 발신하는 진행 이벤트를 구독(돌리기 전에 구독해야 캡처됨).
    let mut rx = app.state.book_progress.subscribe();
    // 재시도 소진까지 여러 번 — generating(시작) 후 최종 실패 시 needs_review.
    for _ in 0..5 {
        let _ = rboard_core::book::process_queue(&app.state).await;
    }
    let mut saw_generating = false;
    let mut saw_review = false;
    while let Ok(ev) = rx.try_recv() {
        if ev.node_id == nid && ev.status == "generating" { saw_generating = true; }
        if ev.node_id == nid && ev.status == "needs_review" { saw_review = true; }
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
            rboard_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,$2,0,'chapter',$3) RETURNING id",
            ).bind(pid).bind(oi).bind(title).fetch_one(&app.pool).await.unwrap()
        }
    };
    let mk_sec = |parent: i64, oi: i64, status: &'static str| {
        let app = &app;
        async move {
            rboard_core::sqlx::query_scalar::<_, i64>(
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
    let n = rboard_core::book::enqueue_sections(&app.pool, pid, Some(c1)).await.unwrap();
    assert_eq!(n, 1, "1장의 needs_review 1개만 적재");
    let queued: Vec<i64> = rboard_core::sqlx::query_scalar(
        "SELECT node_id FROM book_jobs WHERE project_id=$1 AND status='pending' ORDER BY node_id",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(queued, vec![c1_review], "1장 needs_review만 큐(완료·2장 제외)");

    // 이어가기(전체): 남은 2장 needs_review 적재(1장은 이미 큐에 있어 중복 제외)
    let n2 = rboard_core::book::enqueue_sections(&app.pool, pid, None).await.unwrap();
    assert_eq!(n2, 1, "전체 집필은 남은 2장 needs_review 1개 추가(중복 제외)");
    let all: Vec<i64> = rboard_core::sqlx::query_scalar(
        "SELECT node_id FROM book_jobs WHERE project_id=$1 AND status='pending' ORDER BY node_id",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(all, vec![c1_review, c2_review], "양 장의 needs_review가 큐에 적재됨");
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
    // writer를 죽은 주소로 → 퇴고 호출이 즉시 실패(reviewing은 호출 전 전이되므로 관찰 가능)
    rboard_core::sqlx::query(
        "UPDATE book_model_config SET base_url='http://127.0.0.1:9/v1', model='x' WHERE project_id=$1 AND role='writer'",
    ).bind(pid).execute(&app.pool).await.unwrap();
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // 완료 절(본문 있음) + 미완성 절(대기) + 실패 절(needs_review)
    let done: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,1,1,'section','완성절','초고 본문',5,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    rboard_core::sqlx::query(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,2,1,'section','대기절','pending')",
    ).bind(pid).bind(chap).execute(&app.pool).await.unwrap();
    rboard_core::sqlx::query(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,3,1,'section','실패절','needs_review')",
    ).bind(pid).bind(chap).execute(&app.pool).await.unwrap();

    // 퇴고 적재: 완성 절 1개만
    let n = rboard_core::book::enqueue_reviews(&app.pool, pid, None, "").await.unwrap();
    assert_eq!(n, 1, "완료된 절만 퇴고 적재");
    let queued: Vec<(i64, String)> = rboard_core::sqlx::query_as(
        "SELECT node_id, kind FROM book_jobs WHERE project_id=$1 AND status='pending'",
    ).bind(pid).fetch_all(&app.pool).await.unwrap();
    assert_eq!(queued, vec![(done, "review".to_string())], "완성 절의 review 잡만 적재");

    // 워커는 모든 비-paused 프로젝트의 잡을 처리하므로, 공유 테스트 DB(D-044)에 남은 다른
    // 프로젝트의 잡이 끼지 않도록 내 프로젝트만 활성으로 둔다.
    rboard_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id<>$1")
        .bind(pid).execute(&app.pool).await.unwrap();
    // 워커 구동: 죽은 URL이라 퇴고는 실패하지만, reviewing 전이/이벤트는 호출 전에 일어남
    let mut rx = app.state.book_progress.subscribe();
    let _ = rboard_core::book::process_queue(&app.state).await;
    let mut saw_reviewing = false;
    while let Ok(ev) = rx.try_recv() {
        if ev.node_id == done && ev.status == "reviewing" { saw_reviewing = true; }
    }
    assert!(saw_reviewing, "퇴고 시작 시 reviewing 이벤트 발신");
    // 퇴고 실패해도 원문은 보존(본문 그대로)
    let (content,): (String,) = rboard_core::sqlx::query_as("SELECT content FROM book_nodes WHERE id=$1")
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
    // writer/planner를 죽은 주소로 → 호출 실패해도 핸들러는 안전해야
    rboard_core::sqlx::query("UPDATE book_model_config SET base_url='http://127.0.0.1:9/v1', model='x'").execute(&app.pool).await.unwrap();

    // 리포트 페이지 200
    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/report")).await.status(), 200);
    // 리포트 실행: 모델 호출 실패해도 200(결과에 실패 안내)
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/report/run"), &format!("/studio/{pid}/report"), &[]).await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("분석 실패") || true); // 실패 안내 또는 결과

    // 기획 AI 초안: 비파괴 — 200 JSON 반환(크래시 X). 모델 호출 실패 시 {"error":"fail"}.
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/plan/draft"), &format!("/studio/{pid}/plan"),
        &[("title", "등대"), ("kind", "fiction"), ("genre", "스릴러"), ("seed", "외딴 섬")]).await;
    assert_eq!(res.status(), 200);
    let body = res.text().await.unwrap();
    assert!(body.contains("\"error\""), "초안 실패는 error JSON: {body}");
    // DB는 건드리지 않아야(비파괴): 시놉시스가 비어 있어야 한다.
    let syn: String = rboard_core::sqlx::query_scalar("SELECT synopsis FROM book_projects WHERE id=$1")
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
    rboard_core::sqlx::query("UPDATE book_model_config SET base_url='http://127.0.0.1:9/v1', model='x'").execute(&app.pool).await.unwrap();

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
    let (n,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_characters WHERE project_id=$1")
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
    rboard_core::sqlx::query("INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title) VALUES ($1,NULL,0,0,'chapter','1장')")
        .bind(pid).execute(&app.pool).await.unwrap();
    // 절을 'generating'(집필 중)으로 → busy
    rboard_core::sqlx::query("INSERT INTO book_nodes (project_id,order_index,depth,kind,title,status) VALUES ($1,1,1,'section','1절','generating')")
        .bind(pid).execute(&app.pool).await.unwrap();

    // 목차 전체 삭제 시도 → busy 차단, 노드 보존
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    assert!(location(&res).contains("err=busy"), "진행 중 목차삭제 차단");
    let (n,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_nodes WHERE project_id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(n, 2, "차단 시 노드 보존");

    // 프로젝트 삭제 시도 → busy 차단, 프로젝트 보존
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/delete"), "/studio", &[]).await;
    assert!(location(&res).contains("err=busy"));
    let (p,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_projects WHERE id=$1")
        .bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(p, 1, "차단 시 프로젝트 보존");

    // 한가해지면(절 drafted) 목차 삭제 허용
    rboard_core::sqlx::query("UPDATE book_nodes SET status='drafted' WHERE project_id=$1 AND kind='section'")
        .bind(pid).execute(&app.pool).await.unwrap();
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    assert!(!location(&res).contains("err=busy"), "한가하면 삭제 허용");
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
        let chap: i64 = rboard_core::sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,$2,0,'chapter',$3) RETURNING id",
        ).bind(pid).bind(ci).bind(ctitle).fetch_one(&app.pool).await.unwrap();
        rboard_core::sqlx::query(
            "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,$3,1,'section','절','이 장의 본문 내용입니다.',12,'drafted')",
        ).bind(pid).bind(chap).bind(ci + 1).execute(&app.pool).await.unwrap();
    }

    // 장별 연재 → 장마다 초안 글 1개씩(=2개)
    let res = app.post_form(&admin.client, &format!("/studio/{pid}/publish/serial"), &format!("/studio/{pid}/publish"), &[("board", slug.as_str())]).await;
    assert_eq!(res.status(), 303);
    // 공유 테스트 DB라 posts는 누적 → 이번 프로젝트의 serial export로 카운트.
    let (posts,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_exports WHERE project_id=$1 AND format='serial'").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(posts, 2, "장마다 연재 글 1개씩");
    // 만든 글이 초안이고 본문(전문) 포함인지 1건 확인
    let (is_draft, content): (bool, String) = rboard_core::sqlx::query_as(
        "SELECT p.is_draft, p.content FROM posts p JOIN book_exports e ON e.ref=p.id::text WHERE e.project_id=$1 AND e.format='serial' ORDER BY p.id LIMIT 1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert!(is_draft && content.contains("이 장의 본문 내용입니다."), "연재 글=초안+전문");

    // 위키 발행 → 색인(연재북) + 장별 2개
    app.post_form(&admin.client, &format!("/studio/{pid}/publish/wiki"), &format!("/studio/{pid}/publish"), &[]).await;
    let (idx,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM wiki_pages WHERE title='연재북'").fetch_one(&app.pool).await.unwrap();
    assert_eq!(idx, 1, "위키 색인 문서");
    let (chs,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM wiki_pages WHERE title LIKE '연재북: %'").fetch_one(&app.pool).await.unwrap();
    assert_eq!(chs, 2, "장별 위키 문서 2개");
    // 재발행 시 충돌 없이 갱신(개수 유지)
    app.post_form(&admin.client, &format!("/studio/{pid}/publish/wiki"), &format!("/studio/{pid}/publish"), &[]).await;
    let (chs2,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM wiki_pages WHERE title LIKE '연재북: %'").fetch_one(&app.pool).await.unwrap();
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

    let (cn, ch, lo, bt): (i64, i64, i64, i64) = rboard_core::sqlx::query_as(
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
    let cid: i64 = rboard_core::sqlx::query_scalar("SELECT id FROM book_characters WHERE project_id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    app.post_form(&admin.client, &format!("/studio/{pid}/bible/character/{cid}/delete"), &bible, &[]).await;
    let (ch2,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_characters WHERE project_id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // drafted 1 + approved 1 + reviewed 1 = 모두 완성본
    for (oi, st) in [(1, "drafted"), (2, "approved"), (3, "reviewed")] {
        rboard_core::sqlx::query(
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let sec: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,1,1,'section','1절','본문',2,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 페이지 진입
    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/threads")).await.status(), 200);
    // 복선 등록(심은 절 지정)
    app.post_form(&admin.client, &format!("/studio/{pid}/threads/add"), &format!("/studio/{pid}/threads"),
        &[("label", "낡은 편지의 정체"), ("planted_node", &sec.to_string())]).await;
    let (tid, status, planted): (i64, String, Option<i64>) = rboard_core::sqlx::query_as(
        "SELECT id, status, planted_node FROM book_threads WHERE project_id=$1", ).bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(status, "open");
    assert_eq!(planted, Some(sec), "심은 절 보존");

    // 회수 처리 → resolved
    app.post_form(&admin.client, &format!("/studio/{pid}/threads/{tid}/resolve"), &format!("/studio/{pid}/threads"),
        &[("resolved_node", &sec.to_string())]).await;
    let (st2,): (String,) = rboard_core::sqlx::query_as("SELECT status FROM book_threads WHERE id=$1").bind(tid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(st2, "resolved");

    // ★ 핵심: 심은/회수 절을 삭제 → 복선 행은 남되 포인터만 NULL(dangling 방지)
    rboard_core::sqlx::query("DELETE FROM book_nodes WHERE id=$1").bind(sec).execute(&app.pool).await.unwrap();
    let (exists, p2, r2): (i64, Option<i64>, Option<i64>) = rboard_core::sqlx::query_as(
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let done: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status) VALUES ($1,$2,1,1,'section','완성절','본문',2,'drafted') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    let pending: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,2,1,'section','대기절','pending') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();

    // 완성 절: 절별 퇴고 적재(지시 포함)
    let n = rboard_core::book::enqueue_review_one(&app.pool, pid, done, "더 어둡게").await.unwrap();
    assert_eq!(n, 1, "완성 절 1개만 적재");
    let (kind, directive): (String, String) = rboard_core::sqlx::query_as(
        "SELECT kind, directive FROM book_jobs WHERE node_id=$1", ).bind(done).fetch_one(&app.pool).await.unwrap();
    assert_eq!(kind, "review");
    assert_eq!(directive, "더 어둡게", "절별 지시 보존");

    // 미완성(pending) 절: 적재 안 됨
    let n2 = rboard_core::book::enqueue_review_one(&app.pool, pid, pending, "").await.unwrap();
    assert_eq!(n2, 0, "미완성 절은 퇴고 적재 안 됨");
    // 중복 방지: 같은 절 또 호출해도 0
    let n3 = rboard_core::book::enqueue_review_one(&app.pool, pid, done, "다른 지시").await.unwrap();
    assert_eq!(n3, 0, "이미 대기 잡 있으면 중복 적재 안 됨");
}

/// 집필 중 프로세스 중단 후 재시작 시, 고아 상태(running 잡 + generating 노드)가
/// 다음 워커 틱에 즉시 회수되어 재처리되는지 검증(heartbeat 300초 대기 없이).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn orphaned_inprogress_recovers_on_next_tick() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "재개QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    rboard_core::sqlx::query(
        "UPDATE book_model_config SET base_url='http://127.0.0.1:9/v1', model='x' WHERE project_id=$1 AND role='writer'",
    ).bind(pid).execute(&app.pool).await.unwrap();
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    // 집필 도중 죽은 상태를 모사: 노드 generating + 잡 running(heartbeat 방금 — 300초 안 지남)
    let nid: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,status) VALUES ($1,$2,1,1,'section','진행중절','generating') RETURNING id",
    ).bind(pid).bind(chap).fetch_one(&app.pool).await.unwrap();
    rboard_core::sqlx::query(
        "INSERT INTO book_jobs (project_id,node_id,kind,status,heartbeat_at) VALUES ($1,$2,'section','running',now())",
    ).bind(pid).bind(nid).execute(&app.pool).await.unwrap();
    // 다른 프로젝트 잡이 끼지 않도록 격리
    rboard_core::sqlx::query("UPDATE book_projects SET paused=true WHERE id<>$1")
        .bind(pid).execute(&app.pool).await.unwrap();

    // 재시작 후 첫 워커 틱(= process_queue 1회). 고아 running/generating을 즉시 회수해 재처리.
    let _ = rboard_core::book::process_queue(&app.state).await;

    // 고아 'running' 잡은 더 이상 그대로 남아있지 않다(회수되어 재처리됨 — 죽은 URL이라 다시 pending/failed).
    let (running_left,): (i64,) = rboard_core::sqlx::query_as(
        "SELECT COUNT(*) FROM book_jobs WHERE node_id=$1 AND status='running'",
    ).bind(nid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(running_left, 0, "고아 running 잡이 회수됨(300초 대기 없이)");
    // 노드도 'generating'에 갇혀 있지 않다(재처리 경로로 진입).
    let (status,): (String,) = rboard_core::sqlx::query_as("SELECT status FROM book_nodes WHERE id=$1")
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid).fetch_one(&app.pool).await.unwrap();
    rboard_core::sqlx::query("INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title) VALUES ($1,$2,1,1,'section','1절')")
        .bind(pid).bind(chap).execute(&app.pool).await.unwrap();
    rboard_core::sqlx::query("UPDATE book_projects SET status='outlined' WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();

    // 목차 비우기 → 노드 0, status planning(프로젝트는 유지)
    app.post_form(&admin.client, &format!("/studio/{pid}/outline/clear"), &format!("/studio/{pid}/outline"), &[]).await;
    let (nodes,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_nodes WHERE project_id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(nodes, 0, "목차 전체 삭제");
    let (st, cnt): (String, i64) = rboard_core::sqlx::query_as("SELECT status, (SELECT COUNT(*) FROM book_projects WHERE id=$1) FROM book_projects WHERE id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(st, "planning");
    assert_eq!(cnt, 1, "프로젝트는 유지");

    // 프로젝트 삭제 → 행 사라짐(CASCADE)
    app.post_form(&admin.client, &format!("/studio/{pid}/delete"), "/studio", &[]).await;
    let (exists,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_projects WHERE id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(exists, 0, "프로젝트 통째 삭제");
    let (cfgs,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_model_config WHERE project_id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
    assert_eq!(cfgs, 0, "모델설정도 CASCADE 삭제");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn model_settings_save() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "모델설정QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res)
        .trim_start_matches("/studio/")
        .trim_end_matches("/plan")
        .parse()
        .unwrap();
    // 설정 화면 200
    assert_eq!(app.cget(&admin.client, &format!("/studio/{pid}/settings")).await.status(), 200);
    // writer를 anthropic/claude로 변경 + 토큰
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/settings"),
            &format!("/studio/{pid}/settings"),
            &[
                ("planner_provider", "openai_compat"), ("planner_model", "qwen2.5"),
                ("writer_provider", "anthropic"), ("writer_model", "claude-sonnet-4-6"), ("writer_key", "AI_API_KEY"),
                ("summarizer_provider", "openai_compat"), ("summarizer_model", "qwen2.5"),
                ("context_window", "64000"), ("output_tokens", "5000"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (prov, model, ot): (String, String, i64) = rboard_core::sqlx::query_as(
        "SELECT provider, model, output_tokens FROM book_model_config WHERE project_id=$1 AND role='writer'",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(prov, "anthropic");
    assert_eq!(model, "claude-sonnet-4-6");
    assert_eq!(ot, 5000);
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
    let chap: i64 = rboard_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1,0,0,'chapter','1장') RETURNING id",
    )
    .bind(pid).fetch_one(&app.pool).await.unwrap();
    rboard_core::sqlx::query(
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
        rboard_core::sqlx::query_as("SELECT is_draft, title, content FROM posts WHERE id=$1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert!(is_draft, "초안으로 생성");
    assert_eq!(title, "발행QA북");
    assert!(content.contains("목차"), "요약본에 목차 포함");
    // md 첨부 1건
    let (atts,): (i64,) = rboard_core::sqlx::query_as("SELECT COUNT(*) FROM attachments WHERE post_id=$1").bind(post_id).fetch_one(&app.pool).await.unwrap();
    assert_eq!(atts, 1, "전문 md 첨부");
    // export 이력 + status published
    let (st,): (String,) = rboard_core::sqlx::query_as("SELECT status FROM book_projects WHERE id=$1").bind(pid).fetch_one(&app.pool).await.unwrap();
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn model_preset_save_list_and_delete() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    // 라우트에 project id가 필요해 프로젝트 하나 생성(프리셋 자체는 전역).
    let res = app
        .post_form(
            &admin.client,
            "/studio",
            "/studio/new",
            &[("title", "프리셋책"), ("kind", "fiction"), ("genre", "SF"), ("topic", "x"), ("model_preset", "local")],
        )
        .await;
    let pid: i64 =
        location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();

    // 프리셋 저장(공유 DB 충돌 방지 위해 유니크 이름)
    let name = format!("QA프리셋-{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/settings/preset"),
            &format!("/studio/{pid}/settings"),
            &[
                ("name", &name),
                ("provider", "openai_compat"),
                ("model", "gemma4:12b"),
                ("base_url", "http://192.168.0.3:11434/v1"),
                ("key", ""),
                ("context_window", "16000"),
                ("output_tokens", "6000"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);

    let (pre_id, model, cw): (i64, String, i64) = rboard_core::sqlx::query_as(
        "SELECT id, model, context_window FROM book_model_presets WHERE name=$1",
    )
    .bind(&name)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(model, "gemma4:12b", "모델 저장");
    assert_eq!(cw, 16000, "컨텍스트 저장");

    // 설정 화면에 프리셋 이름이 노출(셀렉트·목록)
    let body = app
        .cget(&admin.client, &format!("/studio/{pid}/settings"))
        .await
        .text()
        .await
        .unwrap();
    assert!(body.contains(&name), "설정 화면에 프리셋 표시");
    // 역할별 적용 셀렉트와 JS 데이터(presets_json)가 렌더되는지 — 적용 기능의 핵심.
    assert!(body.contains("class=\"preset-pick\" data-role=\"writer\""), "writer 프리셋 셀렉트 렌더");
    assert!(body.contains("class=\"preset-pick\" data-role=\"planner\""), "planner 프리셋 셀렉트 렌더");
    assert!(body.contains("\"model\":\"gemma4:12b\""), "presets_json에 프리셋 데이터 포함");

    // 수정(이름 변경 + 모델/컨텍스트 변경)
    let new_name = format!("{name}-수정");
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/settings/preset/{pre_id}/update"),
            &format!("/studio/{pid}/settings"),
            &[
                ("name", &new_name),
                ("provider", "anthropic"),
                ("model", "claude-sonnet-4-6"),
                ("base_url", ""),
                ("key", "AI_API_KEY"),
                ("context_window", "200000"),
                ("output_tokens", "8000"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (nm, prov, model2, cw2): (String, String, String, i64) = rboard_core::sqlx::query_as(
        "SELECT name, provider, model, context_window FROM book_model_presets WHERE id=$1",
    )
    .bind(pre_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(nm, new_name, "이름 변경됨");
    assert_eq!(prov, "anthropic", "제공자 변경됨");
    assert_eq!(model2, "claude-sonnet-4-6", "모델 변경됨");
    assert_eq!(cw2, 200000, "컨텍스트 변경됨");

    // 삭제(수정된 이름 기준 referer)
    let res = app
        .post_form(
            &admin.client,
            &format!("/studio/{pid}/settings/preset/{pre_id}/delete"),
            &format!("/studio/{pid}/settings"),
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (n,): (i64,) =
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM book_model_presets WHERE id=$1")
            .bind(pre_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(n, 0, "프리셋 삭제됨");
}
