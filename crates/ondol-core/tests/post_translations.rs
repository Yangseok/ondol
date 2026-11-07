//! 게시글 다국어 (D-290) — 번역 저장 · 언어별 표시 · 원문 폴백 · 권한.

mod common;
use common::{location, new_client, TestApp};

/// 글쓴이가 영어 번역을 저장하면 영어 화면의 목록·본문·검색이 번역을 보이고,
/// 한국어(기본) 화면은 원문 그대로다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn translation_shows_in_its_language_only() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board().await;
    let author = app.register().await;
    let pid = app.write_post(&author, &slug, "원문제목", "<p>원문본문</p>").await;

    let res = app
        .post_form(
            &author.client,
            &format!("/post/{pid}/translate"),
            &format!("/post/{pid}/translate?lang=en"),
            &[
                ("lang", "en"),
                ("title", "English Title"),
                ("summary", "Short summary"),
                ("content", "<p>English body</p><script>alert(1)</script>"),
            ],
        )
        .await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/post/{pid}/translate?lang=en&saved=1"));

    // 기본 언어: 원문
    let ko = app.cget_text(&author.client, &format!("/post/{pid}")).await;
    assert!(ko.contains("원문제목") && ko.contains("원문본문"));
    assert!(!ko.contains("English Title"));

    // 영어로 전환한 손님: 본문·목록·검색 모두 번역
    let guest = new_client();
    guest.get(app.url("/lang/en")).send().await.unwrap();
    let view = app.cget_text(&guest, &format!("/post/{pid}")).await;
    assert!(view.contains("English Title") && view.contains("English body"));
    assert!(view.contains(r#"lang="en""#), "본문 언어 표시");
    assert!(!view.contains("alert(1)"), "번역 본문도 정화한다");
    let list = app.cget_text(&guest, &format!("/board/{slug}")).await;
    assert!(list.contains("English Title"), "목록 제목도 번역");
    let found = app.cget_text(&guest, "/search?q=English%20body").await;
    assert!(found.contains(&format!("/post/{pid}")), "번역문으로도 검색된다");

    // 일본어 번역은 없음 → 원문 폴백
    guest.get(app.url("/lang/ja")).send().await.unwrap();
    let ja = app.cget_text(&guest, &format!("/post/{pid}")).await;
    assert!(ja.contains("원문제목"));
}

/// 칸을 모두 비우고 저장하면 번역이 지워지고 원문으로 돌아간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blank_translation_is_removed() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board().await;
    let author = app.register().await;
    let pid = app.write_post(&author, &slug, "원문", "<p>본문</p>").await;
    let page = format!("/post/{pid}/translate?lang=en");
    let path = format!("/post/{pid}/translate");
    app.post_form(&author.client, &path, &page, &[("lang", "en"), ("title", "T"), ("content", "<p>B</p>")])
        .await;
    app.post_form(&author.client, &path, &page, &[("lang", "en"), ("title", " "), ("content", "<p><br></p>")])
        .await;
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM post_translations WHERE post_id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

/// 원문을 고칠 수 없는 사람은 번역도 못 고친다. 기본 언어는 번역 대상이 아니다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_editors_translate_and_not_into_the_default_language() {
    let Some(app) = TestApp::spawn().await else { return };
    let slug = app.create_board().await;
    let author = app.register().await;
    let other = app.register().await;
    let pid = app.write_post(&author, &slug, "원문", "<p>본문</p>").await;
    let path = format!("/post/{pid}/translate");

    let res = app.cget(&other.client, &path).await;
    assert_eq!(location(&res), format!("/post/{pid}"), "남의 글 번역 화면은 막힌다");
    app.post_form(&other.client, &path, &format!("/post/{pid}"), &[("lang", "en"), ("title", "Hack")])
        .await;
    // 기본 언어(ko)로 저장 시도
    app.post_form(&author.client, &path, &format!("{path}?lang=en"), &[("lang", "ko"), ("title", "X")])
        .await;
    let (n,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM post_translations WHERE post_id = $1")
        .bind(pid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}
