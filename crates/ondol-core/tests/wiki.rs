//! `wiki` 기능이 켜져 있을 때만 도는 테스트 (D-163).
#![cfg(feature = "wiki")]

//! 위키 기능 테스트 (D-038) — 생성/조회, 위키링크(빨강/파랑), 편집 이력, 되돌리기, 권한.

mod common;
use common::{location, new_client, uniq, TestApp, User};
use ondol_core::tokio::sync::Mutex;

// 승인 설정(wiki_require_approval)은 전역이라, 그 설정에 영향받는 비관리자 편집 테스트들을 직렬화한다.
static APPROVAL_GATE: Mutex<()> = Mutex::const_new(());

/// 위키 문서를 저장한다(생성/수정). 성공 시 303.
async fn save(app: &TestApp, u: &User, title: &str, content: &str) {
    let csrf = app.csrf(&u.client, &format!("/wiki/{title}/edit")).await;
    let res = u
        .client
        .post(format!("{}/wiki/{title}/edit", app.base))
        .form(&[("csrf_token", csrf.as_str()), ("content", content), ("comment", "편집")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303, "위키 저장 성공 시 문서로 리다이렉트");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_edit_and_view() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await; // 새 문서 작성은 작성레벨(기본 우수회원) 이상 — 관리자로 생성
    let title = format!("Doc{}", uniq());
    save(&app, &u, &title, "<p>위키 첫 문서 내용</p>").await;

    let view = app.get_text(&format!("/wiki/{title}")).await;
    assert!(view.contains("위키 첫 문서 내용"));

    // 문서 + 리비전 1건 저장됨
    let (revs,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM wiki_revisions r JOIN wiki_pages p ON p.id=r.page_id WHERE p.title=$1",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(revs, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wiki_links_show_red_then_blue() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await;
    let a = format!("Alpha{}", uniq());
    let b = format!("Beta{}", uniq());
    save(&app, &u, &a, &format!("<p>본문 [[{b}]] 참조</p>")).await;

    // B가 없으면 빨간 링크(new)
    let view = app.get_text(&format!("/wiki/{a}")).await;
    assert!(view.contains("wiki-link new"), "없는 문서는 빨간 링크");

    // B를 만들면 파란 링크
    save(&app, &u, &b, "<p>베타 문서</p>").await;
    let view2 = app.get_text(&format!("/wiki/{a}")).await;
    assert!(!view2.contains("wiki-link new"), "존재하면 일반(파란) 링크");
    assert!(view2.contains(r#"class="wiki-link">"#));

    // B 문서에서 백링크로 A가 보임
    let bview = app.get_text(&format!("/wiki/{b}")).await;
    assert!(bview.contains("이 문서를 가리키는 문서"));
    assert!(bview.contains(&a));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn history_and_revert() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await;
    let title = format!("Hist{}", uniq());
    save(&app, &u, &title, "<p>첫번째내용</p>").await;
    save(&app, &u, &title, "<p>둘째내용</p>").await;

    // 이력에 2판
    let hist = app.cget_text(&u.client, &format!("/wiki/{title}/history")).await;
    assert!(hist.contains("r"), "리비전 목록");
    let (cnt,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM wiki_revisions r JOIN wiki_pages p ON p.id=r.page_id WHERE p.title=$1",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(cnt, 2);

    // 현재는 둘째내용
    assert!(app.get_text(&format!("/wiki/{title}")).await.contains("둘째내용"));

    // 첫 리비전으로 되돌리기
    let (rev1,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT r.id FROM wiki_revisions r JOIN wiki_pages p ON p.id=r.page_id WHERE p.title=$1 ORDER BY r.id ASC LIMIT 1",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let res = u
        .client
        .post(format!("{}/wiki/{title}/revert/{rev1}", app.base))
        .form(&[("csrf_token", app.csrf(&u.client, &format!("/wiki/{title}/edit")).await.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);

    // 되돌린 뒤 첫번째내용으로 복귀 + 리비전 3건
    assert!(app.get_text(&format!("/wiki/{title}")).await.contains("첫번째내용"));
    let (cnt2,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM wiki_revisions r JOIN wiki_pages p ON p.id=r.page_id WHERE p.title=$1",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(cnt2, 3, "되돌리기도 새 리비전을 만든다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anonymous_cannot_edit() {
    let Some(app) = TestApp::spawn().await else { return };
    let c = new_client();
    let res = app.cget(&c, &format!("/wiki/Anything{}/edit", uniq())).await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/login");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_page_offers_creation() {
    let Some(app) = TestApp::spawn().await else { return };
    let view = app.get_text(&format!("/wiki/NoSuch{}", uniq())).await;
    assert!(view.contains("아직 작성되지 않은"), "없는 문서는 생성 안내");
}

/// 승인 워크플로: 비관리자 편집은 대기 → 관리자 승인 후 반영 (D-047).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approval_workflow_holds_edit_until_approved() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = APPROVAL_GATE.lock().await;
    app.set_setting("wiki_require_approval", "1").await;

    let admin = app.register_admin().await;
    let title = format!("Appr{}", uniq());
    save(&app, &admin, &title, "<p>원본내용</p>").await;

    // 회원 편집 → 승인 대기(라이브 본문 미반영)
    let m = app.register().await;
    let csrf = app.csrf(&m.client, &format!("/wiki/{title}/edit")).await;
    let res = m
        .client
        .post(format!("{}/wiki/{title}/edit", app.base))
        .form(&[("csrf_token", csrf.as_str()), ("content", "<p>대기수정</p>"), ("comment", "x")])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert!(location(&res).contains("pending=1"), "대기 접수: {}", location(&res));
    let live = app.get_text(&format!("/wiki/{title}")).await;
    assert!(live.contains("원본내용") && !live.contains("대기수정"), "승인 전엔 라이브 미반영");

    // 관리자 큐 → 승인
    let (rid,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT r.id FROM wiki_revisions r JOIN wiki_pages p ON p.id=r.page_id WHERE p.title=$1 AND r.pending ORDER BY r.id DESC LIMIT 1",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let csrf2 = app.csrf(&admin.client, "/admin/wiki").await;
    let ap = admin
        .client
        .post(format!("{}/admin/wiki/rev/{rid}/approve", app.base))
        .form(&[("csrf_token", csrf2.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(ap.status(), 303);
    assert!(app.get_text(&format!("/wiki/{title}")).await.contains("대기수정"), "승인 후 반영");

    app.set_setting("wiki_require_approval", "0").await; // 복구
}

/// 위키 진입점: 헤더 메뉴에 위키 링크가 시드된다 (D-045).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wiki_link_in_header_menu() {
    let Some(app) = TestApp::spawn().await else { return };
    let home = app.get_text("/").await;
    assert!(home.contains("위키"), "헤더 메뉴에 위키 진입점이 있어야 함");
}

/// 작성 동선: 작성 권한 사용자(우수회원)는 인덱스 "새 문서 작성" 버튼 + "문서 등록" 화면을 본다 (D-045/D-047).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn creation_affordances_for_eligible_users() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_level(5).await; // 우수회원 = 기본 작성 레벨
    let idx = app.cget_text(&u.client, "/wiki").await;
    assert!(idx.contains("새 문서"), "작성 권한자는 인덱스에 '새 문서' 버튼 (D-055: 검색/작성 분리)");

    let title = format!("New{}", uniq());
    let edit = app.cget_text(&u.client, &format!("/wiki/{title}/edit")).await;
    assert!(edit.contains("새 문서 작성"), "신규 문서는 '새 문서 작성' 화면");
    assert!(edit.contains("문서 등록"), "신규 문서 제출 버튼은 '문서 등록'");
}

/// 작성 권한 분리: 일반 회원(레벨2)은 새 문서를 만들 수 없다 (D-047).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plain_member_cannot_create() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await; // 레벨2 < 작성레벨5
    let idx = app.cget_text(&u.client, "/wiki").await;
    assert!(!idx.contains("새 문서 작성"), "작성 버튼 미노출");
    let res = app.cget(&u.client, &format!("/wiki/Nope{}/edit", uniq())).await;
    assert_eq!(res.status(), 303, "신규 작성 시도는 차단(리다이렉트)");
}

/// 편집 권한: 회원(레벨2)은 기존 문서는 편집할 수 있다 (작성/편집 분리, D-047).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_can_edit_existing() {
    let Some(app) = TestApp::spawn().await else { return };
    let _g = APPROVAL_GATE.lock().await; // 승인 OFF 상태를 보장
    let admin = app.register_admin().await;
    let title = format!("Edit{}", uniq());
    save(&app, &admin, &title, "<p>원본</p>").await;

    let m = app.register().await; // 레벨2
    let edit = app.cget(&m.client, &format!("/wiki/{title}/edit")).await;
    assert_eq!(edit.status(), 200, "기존 문서 편집 화면 접근 가능");
    save(&app, &m, &title, "<p>회원이 고침</p>").await;
    assert!(app.get_text(&format!("/wiki/{title}")).await.contains("회원이 고침"));
}

/// 문서 잠금: 잠긴 문서는 관리자만 편집 (D-047).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locked_page_blocks_non_admin() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let title = format!("Lock{}", uniq());
    save(&app, &admin, &title, "<p>보호 대상</p>").await;
    // 관리자가 잠금
    let csrf = app.csrf(&admin.client, &format!("/wiki/{title}")).await;
    let res = admin
        .client
        .post(format!("{}/wiki/{title}/lock", app.base))
        .form(&[("csrf_token", csrf.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);

    // 회원은 편집 폼 접근 시 잠금 안내로 리다이렉트
    let m = app.register().await;
    let r = app.cget(&m.client, &format!("/wiki/{title}/edit")).await;
    assert_eq!(r.status(), 303);
    assert!(location(&r).contains("error=locked"), "잠금 안내로 이동: {}", location(&r));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wiki_appears_in_global_search() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await;
    let token = uniq();
    let title = format!("Searchable{token}");
    save(&app, &u, &title, "<p>위키 본문</p>").await;

    // 통합검색이 위키 문서를 포함 (D-055) — 익명도 위키는 공개 읽기
    let html = app.get_text(&format!("/search?q=Searchable{token}")).await;
    assert!(html.contains("위키 문서"), "검색 결과에 위키 섹션 표시");
    assert!(html.contains(&format!("/wiki/{title}")), "위키 문서로 링크");

    // 위키 전용 검색 (D-056) — /wiki?q= 는 위키만 검색
    let widx = app.get_text(&format!("/wiki?q=Searchable{token}")).await;
    assert!(widx.contains("위키 검색 결과"), "위키 페이지에 전용 검색 결과");
    assert!(widx.contains(&format!("/wiki/{title}")), "검색 결과에 문서 링크");
    // 결과 없으면 안내
    let none = app.get_text(&format!("/wiki?q=NoSuchDoc{}", uniq())).await;
    assert!(none.contains("일치하는 위키 문서가 없습니다"), "빈 결과 안내");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_doc_editor_has_title_field_and_creates() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register_admin().await;

    // 새 문서 에디터에 제목 입력란이 있다 (D-056: 제목을 에디터에서 입력)
    let form = app.cget_text(&u.client, "/wiki/new").await;
    assert!(form.contains("문서 제목"), "새 문서 에디터에 제목 입력란");
    assert!(form.contains("name=\"title\""), "제목 입력 필드");

    // 제목+내용을 함께 제출하면 생성 후 문서로 이동
    let title = format!("Created{}", uniq());
    let csrf = app.csrf(&u.client, "/wiki/new").await;
    let res = u
        .client
        .post(format!("{}/wiki/new", app.base))
        .form(&[
            ("csrf_token", csrf.as_str()),
            ("title", title.as_str()),
            ("content", "<p>에디터에서 작성</p>"),
            ("comment", "최초"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/wiki/{title}"), "생성된 문서로 이동");
    assert!(app.get_text(&format!("/wiki/{title}")).await.contains("에디터에서 작성"));
}
