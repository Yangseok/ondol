//! `studio` 기능이 켜져 있을 때만 도는 테스트 (D-163).
#![cfg(feature = "studio")]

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
        "INSERT INTO book_nodes(project_id, order_index, depth, kind, title, content, char_count, status)
         VALUES($1, 1, 0, 'section', '첫 절', '누구나 읽는 본문입니다.', 12, 'drafted') RETURNING id",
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

/// 발행 = 원고 전부 공개가 아니다 (D-149).
///
/// 예전에는 `status='published'` 하나로 **본문 있는 절 전부**가 익명 방문자에게 열렸다 —
/// 품질 게이트에 걸린 절(needs_review)·목차 변경으로 어긋난 절(stale)·반만 쓴 절까지.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn published_book_hides_unfinished_sections_and_respects_upto() {
    let Some(app) = TestApp::spawn().await else { return };
    let title = format!("연재책{}", common::uniq());
    let pid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_projects(title, status) VALUES($1, 'published') RETURNING id",
    )
    .bind(&title)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let mk = |oi: i64, t: &'static str, status: &'static str| {
        let app = &app;
        async move {
            ondol_core::sqlx::query_scalar::<_, i64>(
                "INSERT INTO book_nodes(project_id, order_index, depth, kind, title, content, char_count, status)
                 VALUES($1, $2, 0, 'section', $3, '본문이 있습니다.', 8, $4) RETURNING id",
            )
            .bind(pid).bind(oi).bind(t).bind(status)
            .fetch_one(&app.pool).await.unwrap()
        }
    };
    let s1 = mk(1, "1화", "drafted").await;
    let s2 = mk(2, "2화", "approved").await;
    let bad = mk(3, "3화", "needs_review").await; // 품질 게이트 탈락
    let after = mk(4, "4화", "drafted").await; // 구멍 뒤 — 건너뛰지 않는다

    let guest = new_client();
    let html = guest
        .get(format!("{}/books/{pid}", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains(&format!("/books/{pid}/{s1}")), "완성 절은 공개");
    assert!(!html.contains(&format!("/books/{pid}/{bad}")), "검토 필요 절은 비공개");
    assert!(!html.contains(&format!("/books/{pid}/{after}")), "미완성 절 뒤는 이어서 비공개");
    for hidden in [bad, after] {
        let res = guest.get(format!("{}/books/{pid}/{hidden}", app.base)).send().await.unwrap();
        assert_eq!(res.status(), 404, "감춘 절의 본문 직접 접근도 404");
    }

    // 연재 경계: 1화만 공개
    ondol_core::sqlx::query("UPDATE book_projects SET published_upto=1 WHERE id=$1")
        .bind(pid).execute(&app.pool).await.unwrap();
    let html = guest
        .get(format!("{}/books/{pid}", app.base)).send().await.unwrap().text().await.unwrap();
    assert!(html.contains(&format!("/books/{pid}/{s1}")), "경계 안 절은 공개");
    assert!(!html.contains(&format!("/books/{pid}/{s2}")), "경계 밖 절은 비공개");
    assert_eq!(
        guest.get(format!("{}/books/{pid}/{s2}", app.base)).send().await.unwrap().status(),
        404,
        "경계 밖 절 본문도 404"
    );

    // 비공개로 되돌리면 책 자체가 사라진다(예전에는 되돌릴 수단이 없었다).
    ondol_core::sqlx::query("UPDATE book_projects SET status='drafted' WHERE id=$1")
        .bind(pid).execute(&app.pool).await.unwrap();
    assert_eq!(
        guest.get(format!("{}/books/{pid}", app.base)).send().await.unwrap().status(),
        404,
        "비공개 전환 후 표지 404"
    );
}

/// AI 퇴고를 마친 절(`reviewed`)도 완성된 절이다 — 그 절과 뒤 절이 독자에게 보인다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[serial_test::serial]
async fn reviewed_sections_stay_visible_to_readers() {
    let Some(app) = TestApp::spawn().await else { return };
    let pid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO book_projects(title, status) VALUES($1, 'published') RETURNING id",
    )
    .bind(format!("퇴고책{}", common::uniq()))
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let guest = new_client();
    let mut ids = Vec::new();
    for (oi, status) in [(1i64, "drafted"), (2, "reviewed"), (3, "approved")] {
        let nid: i64 = ondol_core::sqlx::query_scalar(
            "INSERT INTO book_nodes(project_id, order_index, depth, kind, title, content, char_count, status)
             VALUES($1, $2, 0, 'section', '절', '본문이 있습니다.', 8, $3) RETURNING id",
        )
        .bind(pid).bind(oi).bind(status)
        .fetch_one(&app.pool).await.unwrap();
        ids.push((nid, status));
    }
    for (nid, status) in ids {
        let res = guest.get(format!("{}/books/{pid}/{nid}", app.base)).send().await.unwrap();
        assert_eq!(res.status(), 200, "{status} 절이 독자에게서 사라졌다");
    }
}
