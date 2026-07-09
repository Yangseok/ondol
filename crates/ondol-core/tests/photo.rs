//! photo 스킨 (D-097) — 폴라로이드 벽·앨범 그리드·라이트박스·다크 전시 모드 렌더 검증.

mod common;
use common::{uniq, TestApp};

async fn photo_board(app: &TestApp, opts: &str) -> String {
    let slug = app.create_board().await;
    ondol_core::sqlx::query("UPDATE boards SET skin = 'photo', skin_opts = $2 WHERE slug = $1")
        .bind(&slug)
        .bind(opts)
        .execute(&app.pool)
        .await
        .unwrap();
    slug
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn photo_wall_album_and_lightbox_render() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register().await;
    let slug = photo_board(&app, "").await;
    let pid = app
        .write_post(&author, &slug, &format!("앨범{}", uniq()), "<p>작가 노트</p>")
        .await;

    // 이미지 첨부 2장 + 비이미지 1개(필터 확인) 직접 삽입
    for (fname, stored) in [("shot1.JPG", "a1.jpg"), ("shot2.png", "a2.png"), ("doc.pdf", "d.pdf")] {
        ondol_core::sqlx::query(
            "INSERT INTO attachments (post_id, filename, stored_name, size, created_at) VALUES ($1,$2,$3,1000, now())",
        )
        .bind(pid)
        .bind(fname)
        .bind(stored)
        .execute(&app.pool)
        .await
        .unwrap();
    }

    // 폴라로이드 벽
    let wall = app.get_text(&format!("/board/{slug}")).await;
    assert!(wall.contains("plw-wall"), "폴라로이드 메이슨리 벽");
    assert!(wall.contains("plw-card"), "폴라로이드 카드");
    assert!(wall.contains("/uploads/a1.jpg"), "대표 썸네일(첫 이미지 첨부)");

    // 앨범 상세: 그리드 + 라이트박스 + 이미지 필터 + 댓글 파셜
    let album = app.get_text(&format!("/post/{pid}")).await;
    assert!(album.contains("pd-grid"), "앨범 사진 그리드");
    assert!(album.contains("class=\"pd-photo\""), "사진 타일");
    assert!(album.contains("/uploads/a1.jpg") && album.contains("/uploads/a2.png"), "이미지 첨부 노출");
    assert!(!album.contains("/uploads/d.pdf"), "비이미지(pdf)는 그리드에서 제외");
    assert!(album.contains("id=\"pdlb\""), "라이트박스 오버레이");
    assert!(album.contains("id=\"comments\""), "댓글 파셜 포함(코어와 공유)");

    // 다크 전시 모드 → 토큰 오버라이드 주입
    assert!(!album.contains("#14110e"), "기본(A)은 테마 연동 — 다크 오버라이드 없음");
    ondol_core::sqlx::query("UPDATE boards SET skin_opts = 'dark' WHERE slug = $1")
        .bind(&slug)
        .execute(&app.pool)
        .await
        .unwrap();
    let dark = app.get_text(&format!("/post/{pid}")).await;
    assert!(dark.contains("#14110e"), "B: 다크룸 — :root 토큰 재정의로 크롬까지 다크");
}
