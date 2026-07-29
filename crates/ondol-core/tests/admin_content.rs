//! 관리자 콘텐츠/구조 관리 테스트 (D-034) — 게시판·그룹·메뉴·페이지·FAQ·설문·회원 포인트.
//! 전역 설정(site_settings 토글)을 건드리지 않아 병렬 안전. (설정/스팸 토글은 site_settings.rs)

mod common;
use common::{uniq, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_board() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = format!("adm{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/boards/new",
            "/admin/boards/new",
            &[
                ("slug", slug.as_str()),
                ("name", "관리자생성게시판"),
                ("description", "설명"),
                ("group_id", ""),
                ("categories", ""),
                ("skin", "list"),
                ("list_level", "1"),
                ("read_level", "1"),
                ("write_level", "2"),
                ("comment_level", "2"),
                ("download_level", "2"),
                ("point_write", "10"),
                ("point_comment", "5"),
                ("point_download", "0"),
                ("manager", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 1, "게시판이 생성되어야 함");
}

/// 블로그 스킨이 실제로 저장된다 (normalize_skin 화이트리스트 회귀 — 이전엔 list로 깎였음).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_can_set_blog_skin() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = format!("blg{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/boards/new",
            "/admin/boards/new",
            &[
                ("slug", slug.as_str()),
                ("name", "블로그게시판"),
                ("description", ""),
                ("skin", "blog"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (skin,): (String,) = ondol_core::sqlx::query_as("SELECT skin FROM boards WHERE slug = $1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(skin, "blog", "블로그 스킨이 저장되어야 함");
}

/// 설치된 스킨 패키지 id(magazine)는 저장되고, 미설치 id는 list로 강등된다 (D-066).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_can_select_installed_skin() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    // 설치된 스킨(skins/magazine) 선택 → 그대로 저장
    let s1 = format!("mag{}", uniq());
    app.post_form(
        &admin.client,
        "/admin/boards/new",
        "/admin/boards/new",
        &[("slug", s1.as_str()), ("name", "매거진"), ("description", ""), ("skin", "magazine")],
    )
    .await;
    let (skin1,): (String,) = ondol_core::sqlx::query_as("SELECT skin FROM boards WHERE slug = $1")
        .bind(&s1)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(skin1, "magazine", "설치된 스킨 패키지는 저장돼야 함");

    // 미설치 스킨 id → list로 강등
    let s2 = format!("non{}", uniq());
    app.post_form(
        &admin.client,
        "/admin/boards/new",
        "/admin/boards/new",
        &[("slug", s2.as_str()), ("name", "없는스킨"), ("description", ""), ("skin", "nonexistent")],
    )
    .await;
    let (skin2,): (String,) = ondol_core::sqlx::query_as("SELECT skin FROM boards WHERE slug = $1")
        .bind(&s2)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(skin2, "list", "미설치 스킨 id는 list로 강등돼야 함");
}

/// 트리 메뉴: 상위 메뉴의 서브메뉴가 헤더 드롭다운으로 렌더된다 (D-050).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_bulk_deletes_menus() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let tag = format!("m{}", uniq());
    // 메뉴 3개 직접 생성
    let mut ids = Vec::new();
    for i in 0..3 {
        let (id,): (i64,) = ondol_core::sqlx::query_as(
            "INSERT INTO menus (title, url, sort_order) VALUES ($1, '/x', 0) RETURNING id",
        )
        .bind(format!("{tag}-{i}"))
        .fetch_one(&app.pool)
        .await
        .unwrap();
        ids.push(id);
    }
    // 앞의 2개만 선택해 일괄 삭제
    let (a, b) = (ids[0].to_string(), ids[1].to_string());
    let res = app
        .post_form(
            &admin.client,
            "/admin/menus/bulk-delete",
            "/admin/menus",
            &[("ids", a.as_str()), ("ids", b.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM menus WHERE title LIKE $1")
        .bind(format!("{tag}-%"))
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 1, "선택한 2개만 삭제되고 1개 남아야 함");
    // 정리
    ondol_core::sqlx::query("DELETE FROM menus WHERE title LIKE $1")
        .bind(format!("{tag}-%"))
        .execute(&app.pool)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_bulk_deletes_groups() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let tag = format!("g{}", uniq());
    // 게시판그룹 3개 생성
    let mut ids = Vec::new();
    for i in 0..3 {
        let (id,): (i64,) = ondol_core::sqlx::query_as(
            "INSERT INTO board_groups (name, sort_order) VALUES ($1, 0) RETURNING id",
        )
        .bind(format!("{tag}-{i}"))
        .fetch_one(&app.pool)
        .await
        .unwrap();
        ids.push(id);
    }
    // 앞의 2개만 선택해 일괄 삭제
    let (a, b) = (ids[0].to_string(), ids[1].to_string());
    let res = app
        .post_form(
            &admin.client,
            "/admin/groups/bulk-delete",
            "/admin/groups",
            &[("ids", a.as_str()), ("ids", b.as_str())],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM board_groups WHERE name LIKE $1")
            .bind(format!("{tag}-%"))
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 1, "선택한 2개만 삭제되고 1개 남아야 함");
    // 정리
    ondol_core::sqlx::query("DELETE FROM board_groups WHERE name LIKE $1")
        .bind(format!("{tag}-%"))
        .execute(&app.pool)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn board_bulk_delete_enqueues_and_worker_removes_files() {
    // 잡 큐는 전역이고 워커는 잡을 **집어간다**(D-180) — 적재 전에 큐를 잠가야
    // 동시에 도는 다른 테스트 프로세스가 내 잡을 가져가지 않는다.
    let _serialize = common::lock_worker_queue().await;
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let uid = app.user_id(&admin.username).await;
    let slug = app.create_board().await;
    let (board_id,): (i64,) =
        ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug = $1")
            .bind(&slug)
            .fetch_one(&app.pool)
            .await
            .unwrap();

    // 업로드 디렉터리에 실제 파일 생성: 에디터 이미지(본문 참조) + 첨부파일
    let upload = std::path::Path::new(&app.state.config.upload_dir);
    tokio::fs::create_dir_all(upload.join("attach")).await.unwrap();
    tokio::fs::create_dir_all(upload.join("editor")).await.unwrap();
    let img = format!("editor/{}.png", uniq());
    let att = format!("attach/{}.bin", uniq());
    tokio::fs::write(upload.join(&img), b"img").await.unwrap();
    tokio::fs::write(upload.join(&att), b"data").await.unwrap();

    // 에디터 이미지 추적행 + 본문이 그 이미지를 참조하는 글 + 첨부행
    ondol_core::sqlx::query("INSERT INTO editor_images (stored_name, user_id) VALUES ($1, $2)")
        .bind(&img)
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    let (pid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO posts (board_id, user_id, title, content) VALUES ($1, $2, '글', $3) RETURNING id",
    )
    .bind(board_id)
    .bind(uid)
    .bind(format!("<p>본문 <img src=\"/uploads/{img}\"></p>"))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO attachments (post_id, filename, stored_name, size) VALUES ($1, 'f.bin', $2, 4)",
    )
    .bind(pid)
    .bind(&att)
    .execute(&app.pool)
    .await
    .unwrap();

    // 일괄 삭제
    let bid = board_id.to_string();
    let res = app
        .post_form(&admin.client, "/admin/boards/bulk-delete", "/admin/boards", &[("ids", bid.as_str())])
        .await;
    assert_eq!(res.status(), 303);

    // 게시판은 즉시 삭제, 파일은 아직 디스크에 있고 잡큐에 2건 적재
    let (boards_left,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM boards WHERE id = $1")
            .bind(board_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(boards_left, 0, "게시판은 즉시 삭제");
    let (jobs,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM file_delete_jobs WHERE stored_name IN ($1, $2)",
    )
    .bind(&att)
    .bind(&img)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs, 2, "첨부+에디터 이미지 잡 2건 적재");
    assert!(upload.join(&att).exists(), "워커 전엔 파일 잔존");

    // 워커 구동 → 파일 물리 삭제 + 잡 정리
    ondol_core::file_jobs::run(&app.state).await.unwrap();
    assert!(!upload.join(&att).exists(), "첨부파일 삭제됨");
    assert!(!upload.join(&img).exists(), "미참조 에디터 이미지 삭제됨");
    let (jobs_after,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM file_delete_jobs WHERE stored_name IN ($1, $2)",
    )
    .bind(&att)
    .bind(&img)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs_after, 0, "처리된 잡은 제거됨");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_reorders_menus_with_move() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let tag = format!("mv{}", uniq());
    // 전용 부모 아래에 자식 3개 — 형제 집합을 격리(시드/타 테스트 메뉴와 섞이지 않게).
    // 전부 sort_order 0(동일값)으로 시작.
    let (parent,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO menus (title, url, sort_order) VALUES ($1, '/x', 0) RETURNING id",
    )
    .bind(format!("{tag}-parent"))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for i in 0..3 {
        let (id,): (i64,) = ondol_core::sqlx::query_as(
            "INSERT INTO menus (title, url, sort_order, parent_id) VALUES ($1, '/x', 0, $2) RETURNING id",
        )
        .bind(format!("{tag}-{i}"))
        .bind(parent)
        .fetch_one(&app.pool)
        .await
        .unwrap();
        ids.push(id);
    }
    // 초기 순서: id 오름차순(= 0,1,2). 마지막(2)을 위로 한 칸 → 순서가 0,2,1 이 되어야 함
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/menus/{}/move/up", ids[2]),
            "/admin/menus",
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);
    // ids[2]의 sort_order가 ids[1]보다 작아야(앞서야) 함
    let (s2,): (i64,) = ondol_core::sqlx::query_as("SELECT sort_order FROM menus WHERE id = $1")
        .bind(ids[2]).fetch_one(&app.pool).await.unwrap();
    let (s1,): (i64,) = ondol_core::sqlx::query_as("SELECT sort_order FROM menus WHERE id = $1")
        .bind(ids[1]).fetch_one(&app.pool).await.unwrap();
    assert!(s2 < s1, "위로 이동 후 마지막 메뉴가 앞서야 함");

    ondol_core::sqlx::query("DELETE FROM menus WHERE title LIKE $1")
        .bind(format!("{tag}-%")).execute(&app.pool).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nested_menu_renders_as_submenu() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let parent_title = format!("상위{}", uniq());
    let child_title = format!("하위{}", uniq());

    // 상위 메뉴 생성
    app.post_form(
        &admin.client,
        "/admin/menus",
        "/admin/menus",
        &[("title", parent_title.as_str()), ("url", "/p"), ("parent", "")],
    )
    .await;
    let (pid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM menus WHERE title = $1")
        .bind(&parent_title)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    // 하위 메뉴 생성 (상위 지정)
    app.post_form(
        &admin.client,
        "/admin/menus",
        "/admin/menus",
        &[("title", child_title.as_str()), ("url", "/c"), ("parent", pid.to_string().as_str())],
    )
    .await;

    // 헤더에 상위 + 서브메뉴(드롭다운) + 하위 항목이 보인다
    let home = app.get_text("/").await;
    assert!(home.contains(&parent_title), "상위 메뉴 표시");
    assert!(home.contains("submenu"), "서브메뉴 드롭다운 렌더");
    assert!(home.contains(&child_title), "하위 메뉴가 서브메뉴로 표시");

    // DB상 parent_id가 실제로 설정됨
    let (parent_of_child,): (Option<i64>,) =
        ondol_core::sqlx::query_as("SELECT parent_id FROM menus WHERE title = $1")
            .bind(&child_title)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(parent_of_child, Some(pid), "하위 메뉴의 parent_id 설정");

    // 관리 목록도 트리 순서로(상위 다음에 들여쓴 하위) 렌더된다
    let admin_list = app.cget_text(&admin.client, "/admin/menus").await;
    assert!(admin_list.contains("menu-child"), "관리 목록에 하위 행(들여쓰기) 렌더");
    let pp = admin_list.find(&parent_title).expect("상위 위치");
    let cp = admin_list.find(&child_title).expect("하위 위치");
    assert!(pp < cp, "관리 목록에서 하위가 상위 아래에 위치");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_group_and_menu() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;

    let group = format!("그룹{}", uniq());
    let res = app
        .post_form(&admin.client, "/admin/groups", "/admin/groups", &[("name", group.as_str())])
        .await;
    assert_eq!(res.status(), 303);
    let (gcnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM board_groups WHERE name = $1")
            .bind(&group)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(gcnt, 1);

    let menu = format!("메뉴{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/menus",
            "/admin/menus",
            &[("title", menu.as_str()), ("url", "/some")],
        )
        .await;
    assert_eq!(res.status(), 303);
    // 메뉴는 모든 페이지 헤더에 노출
    assert!(app.get_text("/").await.contains(&menu));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_page_visible_publicly() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = format!("pg{}", uniq());
    let title = format!("페이지{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/pages/new",
            "/admin/pages/new",
            &[("slug", slug.as_str()), ("title", title.as_str()), ("content", "<p>내용</p>")],
        )
        .await;
    assert_eq!(res.status(), 303);
    let page = app.get_text(&format!("/page/{slug}")).await;
    assert!(page.contains(&title), "공개 페이지에 제목이 보여야 함");
    assert!(page.contains("og:title"), "페이지에 OpenGraph 메타(SEO)");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_faq_visible_publicly() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let q = format!("자주묻는질문{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/faqs/new",
            "/admin/faqs/new",
            &[("question", q.as_str()), ("answer", "답변입니다")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert!(app.get_text("/faq").await.contains(&q));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn poll_create_and_member_vote() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let q = format!("설문{}", uniq());
    let res = app
        .post_form(
            &admin.client,
            "/admin/polls/new",
            "/admin/polls/new",
            &[("question", q.as_str()), ("items", "사과\n바나나\n포도")],
        )
        .await;
    assert_eq!(res.status(), 303);

    // 생성된 설문/항목 id 조회
    let (poll_id,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM polls WHERE question = $1")
        .bind(&q)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let (item_id,): (i64,) =
        ondol_core::sqlx::query_as("SELECT id FROM poll_items WHERE poll_id = $1 ORDER BY id LIMIT 1")
            .bind(poll_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();

    // 회원이 1표 행사
    let voter = app.register().await;
    let res = app
        .post_form(
            &voter.client,
            &format!("/poll/{poll_id}/vote"),
            "/",
            &[("item_id", &item_id.to_string())],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (votes,): (i64,) = ondol_core::sqlx::query_as("SELECT votes FROM poll_items WHERE id = $1")
        .bind(item_id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(votes, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_adjusts_member_points() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let target = app.register().await; // 1000
    let uid = app.user_id(&target.username).await;

    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/members/{uid}/point"),
            &format!("/admin/members/{uid}"),
            &[("amount", "500"), ("reason", "테스트 지급")],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(app.user_point(&target.username).await, 1500, "관리자 지급 +500");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admin_creates_member() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let uname = format!("created{}", uniq());
    let nick = format!("nick{}", uniq());

    // 신규 회원 등록 → 성공 시 목록으로 리다이렉트
    let res = app
        .post_form(
            &admin.client,
            "/admin/members",
            "/admin/members",
            &[
                ("username", uname.as_str()),
                ("password", "secret1"),
                ("nickname", nick.as_str()),
                ("email", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    let (cnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM users WHERE username = $1")
            .bind(&uname)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 1, "회원이 생성되어야 함");

    // 중복 아이디 → 에러 메시지와 함께 목록 재렌더(200)
    let res = app
        .post_form(
            &admin.client,
            "/admin/members",
            "/admin/members",
            &[
                ("username", uname.as_str()),
                ("password", "secret1"),
                ("nickname", &format!("other{}", uniq())),
                ("email", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), 200);
    assert!(res.text().await.unwrap().contains("이미 사용 중"), "중복 에러 표시");
}
