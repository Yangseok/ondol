//! 블로그 스킨 기능 테스트 (D-037) — 카드 목록·요약/대표이미지 자동추출·태그·태그페이지·OG·관련.

mod common;
use common::{location, uniq, TestApp, User};

/// blog 스킨 게시판을 만든다 (slug 반환)
async fn blog_board(app: &TestApp) -> String {
    let slug = app.create_board().await; // write_level 2
    rboard_core::sqlx::query("UPDATE boards SET skin = 'blog' WHERE slug = $1")
        .bind(&slug)
        .execute(&app.pool)
        .await
        .unwrap();
    slug
}

/// 블로그 글 1건 작성 (요약 자동추출용 본문 + 본문 내 이미지 + 태그). post_id 반환.
async fn write_blog_post(app: &TestApp, u: &User, slug: &str, title: &str, tag: &str) -> i64 {
    let csrf = app.csrf(&u.client, &format!("/board/{slug}/write")).await;
    let content = r#"<p>첫 문단 요약용 텍스트입니다.</p><img src="/uploads/editor/cover.png" alt="">"#;
    let form = reqwest::multipart::Form::new()
        .text("title", title.to_string())
        .text("content", content.to_string())
        .text("category", "")
        .text("tags", tag.to_string());
    let res = u
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    location(&res).trim_start_matches("/post/").parse().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blog_post_derives_summary_and_cover() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = blog_board(&app).await;
    let tag = format!("rust{}", uniq());
    let pid = write_blog_post(&app, &author, &slug, &format!("글{}", uniq()), &tag).await;

    // 본문에서 요약/대표이미지가 자동 파생되어 저장됨
    let (summary, cover): (String, String) =
        rboard_core::sqlx::query_as("SELECT summary, cover_image FROM posts WHERE id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(summary, "첫 문단 요약용 텍스트입니다.");
    assert_eq!(cover, "/uploads/editor/cover.png");

    // 태그가 저장됨
    let (cnt,): (i64,) =
        rboard_core::sqlx::query_as("SELECT COUNT(*) FROM post_tags WHERE post_id = $1 AND tag = $2")
            .bind(pid)
            .bind(&tag)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blog_list_shows_card_and_tag_cloud() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = blog_board(&app).await;
    let tag = format!("웹{}", uniq());
    let title = format!("카드글{}", uniq());
    write_blog_post(&app, &author, &slug, &title, &tag).await;

    let list = app.get_text(&format!("/board/{slug}")).await;
    assert!(list.contains("blog-card"), "블로그 카드 레이아웃으로 렌더");
    assert!(list.contains(&title), "카드에 제목");
    assert!(list.contains("첫 문단 요약용"), "카드에 요약 발췌");
    // 변수 출력은 Tera가 /를 &#x2F;로 이스케이프하므로(브라우저는 정상 디코드) 파일명으로 확인
    assert!(list.contains("cover.png"), "카드에 대표이미지");
    assert!(list.contains(&format!("/board/{slug}/tag/{tag}")), "사이드바 태그 클라우드 링크");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blog_article_has_tags_and_og_meta() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = blog_board(&app).await;
    let tag = format!("백엔드{}", uniq());
    let pid = write_blog_post(&app, &author, &slug, &format!("상세글{}", uniq()), &tag).await;

    let view = app.get_text(&format!("/post/{pid}")).await;
    assert!(view.contains("og:title"), "OpenGraph 메타 포함");
    assert!(view.contains("og:image"), "대표이미지 OG 포함");
    assert!(view.contains(&format!("/board/{slug}/tag/{tag}")), "본문 태그 칩 링크");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blog_tag_page_filters_posts() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = blog_board(&app).await;
    let tag = format!("태그{}", uniq());
    let tagged = format!("태그글{}", uniq());
    let pid = write_blog_post(&app, &author, &slug, &tagged, &tag).await;
    // 태그 없는 다른 글
    let other = format!("무태그글{}", uniq());
    write_blog_post(&app, &author, &slug, &other, &format!("다른{}", uniq())).await;

    let page = app.get_text(&format!("/board/{slug}/tag/{tag}")).await;
    assert!(page.contains(&format!("/post/{pid}")), "해당 태그 글이 보임");
    assert!(page.contains(&tagged));
    assert!(!page.contains(&other), "다른 태그 글은 제외");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blog_related_and_prev_next() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = blog_board(&app).await;
    let shared = format!("공유태그{}", uniq());
    let p1 = write_blog_post(&app, &author, &slug, &format!("이전글{}", uniq()), &shared).await;
    let p2 = write_blog_post(&app, &author, &slug, &format!("현재글{}", uniq()), &shared).await;

    let view = app.cget_text(&author.client, &format!("/post/{p2}")).await;
    // 이전 글(p1) 링크 + 관련 글(같은 태그 p1)
    assert!(view.contains(&format!("/post/{p1}")), "이전/관련 글로 p1이 보여야 함");
    assert!(view.contains("관련 글"), "관련 글 섹션");
}
