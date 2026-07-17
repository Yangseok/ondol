//! 책 리더 (D-108 1단계) — 서재(/books)·표지·절 읽기, 접근 격리(작가/관리자만).

mod common;
use common::{location, new_client, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn reader_flow_and_access_isolation() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let res = app
        .post_form(&admin.client, "/studio", "/studio/new", &[("title", "리더QA"), ("model_preset", "local")])
        .await;
    let pid: i64 = location(&res).trim_start_matches("/studio/").trim_end_matches("/plan").parse().unwrap();
    let chap: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes (project_id,order_index,depth,kind,title) VALUES ($1,0,0,'chapter','서장') RETURNING id",
    ).bind(pid).fetch_one(&app.pool).await.unwrap();
    let mk = |oi: i64, t: &'static str, content: &'static str| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes (project_id,parent_id,order_index,depth,kind,title,content,char_count,status)
                 VALUES ($1,$2,$3,1,'section',$4,$5,char_length($5), CASE WHEN $5='' THEN 'pending' ELSE 'drafted' END) RETURNING id",
            ).bind(pid).bind(chap).bind(oi).bind(t).bind(content).fetch_one(&app.pool).await.unwrap()
        }
    };
    let s1 = mk(1, "첫 만남", "첫 절 본문입니다.\n\n둘째 문단도 있습니다.").await;
    let s2 = mk(2, "재회", "둘째 절 본문.").await;
    let s3 = mk(3, "약속", "").await; // 미작성 — 읽기 불가

    // 서재: 작가에게 책 카드가 보인다
    let html = app.cget_text(&admin.client, "/books").await;
    assert!(html.contains("리더QA"), "서재에 내 책: {}", &html[..300.min(html.len())]);

    // 표지: 진행(읽을 수 있는 절 2/3) + 절 링크 + 미작성 절은 회색(아직 없음)
    let html = app.cget_text(&admin.client, &format!("/books/{pid}")).await;
    assert!(html.contains("리더QA"));
    assert!(html.contains("<b>2 / 3</b>"), "읽을 수 있는 절 수");
    assert!(html.contains(&format!("/books/{pid}/{s1}")), "읽기 가능 절 링크");
    assert!(!html.contains(&format!("/books/{pid}/{s3}")), "미작성 절은 링크 없음");

    // 절 읽기: 본문(문단 분리) + 장의 첫 절이라 장 표지 + 다음 절 링크
    let html = app.cget_text(&admin.client, &format!("/books/{pid}/{s1}")).await;
    assert!(html.contains("첫 절 본문입니다.") && html.contains("<p>둘째 문단도 있습니다.</p>"), "문단 렌더");
    assert!(html.contains(r#"<div class="bk-chcover">"#), "장 첫 절엔 장 표지");
    assert!(html.contains(&format!("/books/{pid}/{s2}")), "다음 절 링크");

    // 마지막 읽기 가능 절: 이전 링크 + 다음은 비활성(링크 없음), 장 표지 없음
    let html = app.cget_text(&admin.client, &format!("/books/{pid}/{s2}")).await;
    assert!(html.contains(&format!("/books/{pid}/{s1}")), "이전 절 링크");
    assert!(!html.contains(&format!("/books/{pid}/{s3}")), "미작성 절로는 못 감");
    assert!(!html.contains(r#"<div class="bk-chcover">"#), "둘째 절엔 장 표지 없음");

    // 미작성 절 직접 접근: 작가는 표지로 복귀
    let res = app.cget(&admin.client, &format!("/books/{pid}/{s3}")).await;
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), format!("/books/{pid}"));

    // 접근 격리 — 비로그인: 빈 서재 + 책/절 404 (1단계엔 공개 기능 없음)
    let guest = new_client();
    let res = guest.get(format!("{}/books", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert!(!res.text().await.unwrap().contains("리더QA"), "비로그인 서재는 빈 상태");
    assert_eq!(guest.get(format!("{}/books/{pid}", app.base)).send().await.unwrap().status(), 404);
    assert_eq!(guest.get(format!("{}/books/{pid}/{s1}", app.base)).send().await.unwrap().status(), 404);

    // 접근 격리 — 무관한 일반 회원도 동일
    let other = app.register().await;
    let html = app.cget_text(&other.client, "/books").await;
    assert!(!html.contains("리더QA"), "남의 책은 서재에 안 보임");
    assert_eq!(app.cget(&other.client, &format!("/books/{pid}")).await.status(), 404);
}

/// 공개 리더 (D-108 2단계, D-112): 발행(published)된 책은 비로그인 방문자도
/// 서가·표지·절 본문을 볼 수 있다. (미발행 책의 404 격리는 위 테스트가 검증)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn published_book_is_public_to_guests() {
    let Some(app) = TestApp::spawn().await else { return };
    let title = format!("공개책{}", common::uniq());
    let pid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_projects(title, status) VALUES($1, 'published') RETURNING id",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let sid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_nodes(project_id, order_index, depth, kind, title, content, char_count)
         VALUES($1, 1, 0, 'section', '첫 절', '누구나 읽는 본문입니다.', 12) RETURNING id",
    )
    .bind(pid)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let guest = new_client();
    // 서가: 발행 책이 보인다
    let html = guest.get(format!("{}/books", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains(&title), "비로그인 서가에 발행 책 노출");
    // 표지: 200 + 읽기 가능 절 링크
    let res = guest.get(format!("{}/books/{pid}", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 200, "발행 책 표지는 공개");
    let html = res.text().await.unwrap();
    assert!(html.contains(&format!("/books/{pid}/{sid}")), "절 링크 노출");
    // 본문: 200 + 내용
    let res = guest.get(format!("{}/books/{pid}/{sid}", app.base)).send().await.unwrap();
    assert_eq!(res.status(), 200, "발행 책 절은 공개");
    assert!(res.text().await.unwrap().contains("누구나 읽는 본문"), "본문 렌더");
}
