//! 위키 기능 테스트 (D-038) — 생성/조회, 위키링크(빨강/파랑), 편집 이력, 되돌리기, 권한.

mod common;
use common::{location, new_client, uniq, TestApp, User};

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
    let u = app.register().await; // 회원(레벨2) — 기본 wiki_edit_level=2
    let title = format!("Doc{}", uniq());
    save(&app, &u, &title, "<p>위키 첫 문서 내용</p>").await;

    let view = app.get_text(&format!("/wiki/{title}")).await;
    assert!(view.contains("위키 첫 문서 내용"));

    // 문서 + 리비전 1건 저장됨
    let (revs,): (i64,) = rboard_core::sqlx::query_as(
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
    let u = app.register().await;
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
    let u = app.register().await;
    let title = format!("Hist{}", uniq());
    save(&app, &u, &title, "<p>첫번째내용</p>").await;
    save(&app, &u, &title, "<p>둘째내용</p>").await;

    // 이력에 2판
    let hist = app.cget_text(&u.client, &format!("/wiki/{title}/history")).await;
    assert!(hist.contains("r"), "리비전 목록");
    let (cnt,): (i64,) = rboard_core::sqlx::query_as(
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
    let (rev1,): (i64,) = rboard_core::sqlx::query_as(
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
    let (cnt2,): (i64,) = rboard_core::sqlx::query_as(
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
