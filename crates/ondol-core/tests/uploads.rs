//! 관리자 업로드 파일 관리 (D-069) — 에디터 이미지 삭제, 첨부 소프트 삭제, 플레이스홀더 폴백.

mod common;
use common::{location, uniq, TestApp};

/// 게시판 글 + 첨부파일 1개를 만들고 (post_id, attachment_id, stored_name)을 반환.
async fn post_with_attachment(app: &TestApp, u: &common::User, slug: &str) -> (i64, i64, String) {
    let csrf = app.csrf(&u.client, &format!("/board/{slug}/write")).await;
    let form = reqwest::multipart::Form::new()
        .text("title", format!("첨부글{}", uniq()))
        .text("content", "본문")
        .text("category", "")
        .part(
            "files",
            reqwest::multipart::Part::bytes(b"hello".to_vec())
                .file_name("doc.txt")
                .mime_str("text/plain")
                .unwrap(),
        );
    let res = u
        .client
        .post(format!("{}/board/{slug}/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .expect("글쓰기");
    assert_eq!(res.status(), 303);
    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();
    let (aid, stored): (i64, String) =
        ondol_core::sqlx::query_as("SELECT id, stored_name FROM attachments WHERE post_id = $1")
            .bind(pid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    (pid, aid, stored)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attachment_soft_delete_keeps_row_blocks_download_shows_marker() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let slug = app.create_board().await;
    let (pid, aid, stored) = post_with_attachment(&app, &admin, &slug).await;
    let path = std::path::Path::new(&app.state.config.upload_dir).join(&stored);
    assert!(path.exists(), "초기엔 파일 존재");

    // 관리자 소프트 삭제
    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/uploads/attachment/{aid}/delete"),
            "/admin/uploads?tab=attach",
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);

    // 행은 남고 deleted_at 채워짐, 파일은 제거
    let (deleted,): (Option<chrono::DateTime<chrono::Utc>>,) =
        ondol_core::sqlx::query_as("SELECT deleted_at FROM attachments WHERE id = $1")
            .bind(aid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(deleted.is_some(), "행은 남고 deleted_at이 채워져야 함");
    assert!(!path.exists(), "물리 파일은 삭제되어야 함");

    // 다운로드는 410, 글 본문엔 '삭제된 파일입니다'
    let dl = app.cget(&admin.client, &format!("/attachment/{aid}")).await;
    assert_eq!(dl.status(), 410, "삭제된 첨부 다운로드는 410");
    let body = app.cget_text(&admin.client, &format!("/post/{pid}")).await;
    assert!(body.contains("삭제된 파일입니다"), "글 첨부 목록에 안내 표기");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editor_image_delete_removes_row_and_file() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let stored = format!("editor/{}.png", uniq());
    let path = std::path::Path::new(&app.state.config.upload_dir).join(&stored);
    tokio::fs::create_dir_all(path.parent().unwrap()).await.unwrap();
    tokio::fs::write(&path, b"PNGDATA").await.unwrap();
    ondol_core::sqlx::query("INSERT INTO editor_images (stored_name) VALUES ($1)")
        .bind(&stored)
        .execute(&app.pool)
        .await
        .unwrap();
    let (id,): (i64,) =
        ondol_core::sqlx::query_as("SELECT id FROM editor_images WHERE stored_name = $1")
            .bind(&stored)
            .fetch_one(&app.pool)
            .await
            .unwrap();

    let res = app
        .post_form(
            &admin.client,
            &format!("/admin/uploads/editor/{id}/delete"),
            "/admin/uploads?tab=editor",
            &[],
        )
        .await;
    assert_eq!(res.status(), 303);

    let (cnt,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM editor_images WHERE id = $1")
            .bind(id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(cnt, 0, "추적 행 삭제");
    assert!(!path.exists(), "물리 파일 삭제");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_upload_serves_placeholder_for_images_only() {
    let Some(app) = TestApp::spawn().await else { return };
    // 없는 이미지 → 200 + SVG 플레이스홀더
    let img = app.get(&format!("/uploads/editor/none-{}.png", uniq())).await;
    assert_eq!(img.status(), 200, "없는 이미지는 플레이스홀더(200)");
    let ct = img.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    assert!(ct.contains("svg"), "SVG로 응답: {ct}");
    // 없는 비이미지 → 404
    let txt = app.get(&format!("/uploads/none-{}.txt", uniq())).await;
    assert_eq!(txt.status(), 404, "없는 비이미지는 404");
}

// ── D-212 잔여: 채팅 첨부·프로필 아바타 탭 ─────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_attachment_delete_removes_row_and_file() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (uid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(&admin.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    // `chat_attachments.path` 는 다른 갈래와 달리 `/uploads/` 접두 URL 로 저장된다(D-212) —
    // 그 모양 그대로 심어서 삭제 핸들러가 접두사를 정말로 떼는지까지 확인한다.
    let rel = format!("chat/attach/{}.jpg", uniq());
    let path = std::path::Path::new(&app.state.config.upload_dir).join(&rel);
    tokio::fs::create_dir_all(path.parent().unwrap()).await.unwrap();
    tokio::fs::write(&path, b"JPEGDATA").await.unwrap();
    let full_path = format!("/uploads/{rel}");
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_attachments (uploader_id, path, mime, size) VALUES ($1,$2,'image/jpeg',8) RETURNING id",
    )
    .bind(uid)
    .bind(&full_path)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let res = app
        .post_form(&admin.client, &format!("/admin/uploads/chat/{id}/delete"), "/admin/uploads?tab=chat", &[])
        .await;
    assert_eq!(res.status(), 303);

    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_attachments WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 0, "추적 행 삭제");
    assert!(!path.exists(), "물리 파일 삭제(접두사를 떼고 지웠다는 뜻)");
}

/// 지금 어느 대화의 아바타로 걸려 있으면 관리자 갤러리에서 지워도 안 지워져야 한다 —
/// D-212 가 앱에 심어 둔 자동 정리 경로를 관리자가 우회해 그 그룹의 화면을 깨면 안 된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_attachment_currently_used_as_an_avatar_is_not_deleted() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (uid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(&admin.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let rel = format!("chat/avatar/{}.jpg", uniq());
    let path = std::path::Path::new(&app.state.config.upload_dir).join(&rel);
    tokio::fs::create_dir_all(path.parent().unwrap()).await.unwrap();
    tokio::fs::write(&path, b"JPEGDATA").await.unwrap();
    let full_path = format!("/uploads/{rel}");
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_attachments (uploader_id, path, mime, size) VALUES ($1,$2,'image/jpeg',8) RETURNING id",
    )
    .bind(uid)
    .bind(&full_path)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("INSERT INTO chat_conversations (kind, title, avatar) VALUES ('group','방',$1)")
        .bind(&full_path)
        .execute(&app.pool)
        .await
        .unwrap();

    let res = app
        .post_form(&admin.client, &format!("/admin/uploads/chat/{id}/delete"), "/admin/uploads?tab=chat", &[])
        .await;
    assert_eq!(res.status(), 303, "지울 수 없어도 에러가 아니라 조용히 넘어간다");

    let (cnt,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_attachments WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(cnt, 1, "행이 남아 있어야 한다");
    assert!(path.exists(), "사용 중인 아바타 파일은 지워지면 안 된다");
}

/// 그룹 아바타로만 쓰인 업로드는 `message_id`가 NULL이라 메시지 경유 join으로는 대화를 찾을
/// 수 없다 — `chat_conversations.avatar = ca.path`로 직접 맞대야 한다(D-213 후속). 이 경로가
/// 빠지면 conversation_id로 필터링해도 안 뜨고, 갤러리에서도 "대화 보기" 링크가 안 걸린다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_avatar_only_attachment_is_still_linked_to_its_conversation() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let (uid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(&admin.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    let path = format!("/uploads/chat/avatar/{}.jpg", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO chat_attachments (uploader_id, path, mime, size) VALUES ($1,$2,'image/jpeg',8)",
    )
    .bind(uid)
    .bind(&path)
    .execute(&app.pool)
    .await
    .unwrap();
    let (conv_id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, avatar) VALUES ('group','아바타방',$1) RETURNING id",
    )
    .bind(&path)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    // conversation_id로 필터링해도 아바타 전용 업로드가 나와야 한다 — 대화 링크(고정 라벨
    // "채팅내역", 대화명이 아니다)로 걸린 conv_id가 그 증거다.
    let filtered = app.cget_text(&admin.client, &format!("/admin/uploads?tab=chat&conversation_id={conv_id}")).await;
    assert!(
        filtered.contains(&format!("/admin/chat/conversations/{conv_id}")),
        "아바타 전용 업로드가 필터 결과에 나와야 한다: {filtered}"
    );

    // 갤러리에서도 "그룹 아바타로 사용 중" 표시와 별개로 대화 링크가 같이 보여야 한다.
    let gallery = app.cget_text(&admin.client, "/admin/uploads?tab=chat").await;
    assert!(
        gallery.contains(&format!("/admin/chat/conversations/{conv_id}")),
        "아바타 전용 업로드에서도 대화 보기 링크가 걸려야 한다: {gallery}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn avatar_clear_removes_file_and_resets_the_column() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let member = app.register().await;
    let (mid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(&member.username)
        .fetch_one(&app.pool)
        .await
        .unwrap();

    // `users.avatar` 는 다른 회원 컬럼과 같은 관례로 접두사 없이 상대 경로만 저장한다.
    let rel = format!("avatar/{}.jpg", uniq());
    let path = std::path::Path::new(&app.state.config.upload_dir).join(&rel);
    tokio::fs::create_dir_all(path.parent().unwrap()).await.unwrap();
    tokio::fs::write(&path, b"JPEGDATA").await.unwrap();
    ondol_core::sqlx::query("UPDATE users SET avatar = $1 WHERE id = $2")
        .bind(&rel)
        .bind(mid)
        .execute(&app.pool)
        .await
        .unwrap();

    let res = app
        .post_form(&admin.client, &format!("/admin/uploads/avatar/{mid}/clear"), "/admin/uploads?tab=avatar", &[])
        .await;
    assert_eq!(res.status(), 303);

    let (avatar,): (String,) = ondol_core::sqlx::query_as("SELECT avatar FROM users WHERE id = $1")
        .bind(mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(avatar, "", "컬럼이 비워져야 한다");
    assert!(!path.exists(), "물리 파일도 지워져야 한다");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn non_admin_cannot_open_uploads_manager() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let res = app.cget(&u.client, "/admin/uploads").await;
    // 권한 없으면 홈으로 리다이렉트(303) — 200 관리 화면이 아님
    assert_ne!(res.status(), 200, "비관리자는 업로드 관리 화면 접근 불가");
}

// ── D-142 회귀: 첨부 Stored XSS 차단 ─────────────────────────────────────────
// `/uploads` 는 ServeDir 로 서빙되고 Content-Type 을 확장자로 정하므로, `.html`/`.svg` 가
// 저장되면 **우리 출처에서 실행되는 문서**가 된다. 익명~일반 회원이 첨부만으로 도달 가능한
// 임의 스크립트 실행 경로였다(1차 보안 점검 H-1). 업로드 차단 + 서빙 헤더 두 겹으로 막는다.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn executable_attachment_is_rejected_at_upload() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let csrf = app.csrf(&u.client, "/board/free/write").await;
    let form = reqwest::multipart::Form::new()
        .text("title", format!("XSS첨부{}", uniq()))
        .text("content", "본문")
        .text("category", "")
        .part(
            "files",
            reqwest::multipart::Part::bytes(b"<script>alert(1)</script>".to_vec())
                .file_name("evil.html")
                .mime_str("text/html")
                .unwrap(),
        )
        .part(
            "files",
            reqwest::multipart::Part::bytes(b"<svg onload=alert(1)>".to_vec())
                .file_name("evil.svg")
                .mime_str("image/svg+xml")
                .unwrap(),
        )
        .part(
            "files",
            reqwest::multipart::Part::bytes(b"ok".to_vec())
                .file_name("fine.txt")
                .mime_str("text/plain")
                .unwrap(),
        );
    let res = u
        .client
        .post(format!("{}/board/free/write?csrf_token={csrf}", app.base))
        .multipart(form)
        .send()
        .await
        .expect("글쓰기");
    assert_eq!(res.status(), 303);
    let pid: i64 = location(&res).trim_start_matches("/post/").parse().unwrap();

    let names: Vec<String> =
        ondol_core::sqlx::query_scalar("SELECT filename FROM attachments WHERE post_id = $1")
            .bind(pid)
            .fetch_all(&app.pool)
            .await
            .unwrap();
    assert!(!names.iter().any(|n| n.ends_with(".html")), "html 첨부가 저장되면 안 된다: {names:?}");
    assert!(!names.iter().any(|n| n.ends_with(".svg")), "svg 첨부가 저장되면 안 된다: {names:?}");
    assert!(names.iter().any(|n| n.ends_with(".txt")), "정상 첨부는 저장돼야 한다: {names:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uploads_are_served_as_attachment_except_media() {
    let Some(app) = TestApp::spawn().await else { return };
    let u = app.register().await;
    let (_pid, _aid, stored) = post_with_attachment(&app, &u, "free").await;

    // 일반 파일(.txt) → 다운로드로 강제되어 브라우저가 문서로 렌더하지 않는다
    let res = app.cget(&u.client, &format!("/uploads/{stored}")).await;
    assert_eq!(res.status(), 200);
    let cd = res
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(cd, "attachment", "일반 업로드는 attachment 여야 한다");
}

/// 다운로드 포인트는 동시 요청에도 잔액 아래로 내려가지 않는다 (D-152).
///
/// 예전에는 "조회해서 확인 → 차감" 두 문장이라, 첨부 2개를 동시에 받으면 둘 다 검사를
/// 통과해 **잔액이 음수가 된 채 파일은 둘 다 나갔다**.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn download_points_never_go_negative_under_concurrency() {
    let Some(app) = TestApp::spawn().await else { return };
    let author = app.register_admin().await;
    let slug = app.create_board_levels(1, 1, 1).await;
    // 다운로드 1회당 100포인트인 게시판
    ondol_core::sqlx::query("UPDATE boards SET point_download = 100 WHERE slug = $1")
        .bind(&slug)
        .execute(&app.pool)
        .await
        .unwrap();
    let (bid,): (i64,) = ondol_core::sqlx::query_as("SELECT id FROM boards WHERE slug=$1")
        .bind(&slug)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let pid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO posts(board_id, user_id, title, content) VALUES($1,$2,'첨부글','본문') RETURNING id",
    )
    .bind(bid)
    .bind(app.user_id(&author.username).await)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    // 실제 파일 2개 + 첨부 행 2개
    let upload = std::path::Path::new(&app.state.config.upload_dir);
    tokio::fs::create_dir_all(upload.join("attach")).await.unwrap();
    let mut att_ids = Vec::new();
    for _ in 0..2 {
        let stored = format!("attach/{}.bin", common::uniq());
        tokio::fs::write(upload.join(&stored), b"payload").await.unwrap();
        let aid: i64 = ondol_core::sqlx::query_scalar(
            "INSERT INTO attachments(post_id, filename, stored_name, size) VALUES($1,'f.bin',$2,7) RETURNING id",
        )
        .bind(pid)
        .bind(&stored)
        .fetch_one(&app.pool)
        .await
        .unwrap();
        att_ids.push(aid);
    }

    // 잔액을 정확히 1회분(100)으로 맞춘 구매자
    let buyer = app.register().await;
    let uid = app.user_id(&buyer.username).await;
    ondol_core::sqlx::query("UPDATE users SET point = 100 WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();

    // 첨부 2개를 동시에 요청 (세션 중복 방어는 첨부 id 가 달라 무력하다)
    let (p1, p2) = (format!("/attachment/{}", att_ids[0]), format!("/attachment/{}", att_ids[1]));
    let (r1, r2) = ondol_core::tokio::join!(
        app.cget(&buyer.client, &p1),
        app.cget(&buyer.client, &p2),
    );
    let ok = [r1.status().as_u16(), r2.status().as_u16()].iter().filter(|s| **s == 200).count();
    assert_eq!(ok, 1, "잔액 100으로는 한 건만 받을 수 있다");

    let (point,): (i64,) = ondol_core::sqlx::query_as("SELECT point FROM users WHERE id=$1")
        .bind(uid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(point, 0, "잔액이 음수로 내려가면 안 된다");

    // 원장도 정확히 1건 — 잔액만 바뀌고 기록이 없으면 사후 대사가 불가능하다.
    let (rows,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM point_history WHERE user_id=$1 AND amount=-100",
    )
    .bind(uid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(rows, 1, "차감 1건 = 원장 1건");
}
