//! 채팅 메시지 보존 워커 통합 테스트 (§11-6, D-205).
//!
//! `chat_retention::run`이 shared `file_delete_jobs` 큐(hard 모드)를 건드리므로
//! `tests/workers.rs`와 같은 방식으로 프로세스 밖까지 직렬화한다(`lock_worker_queue`).

mod common;
use common::{uniq, TestApp};

async fn insert_user(app: &TestApp) -> i64 {
    let name = format!("ret{}", uniq());
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO users (username, password_hash, nickname) VALUES ($1, 'x', $1) RETURNING id",
    )
    .bind(&name)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    id
}

/// 대화 하나 + 지정한 나이의 메시지 하나. 반환값은 (conversation_id, message_id).
async fn conversation_with_aged_message(app: &TestApp, uid: i64, age_days: i64, content: &str) -> (i64, i64) {
    let (cid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_conversations (kind, title, created_by) VALUES ('group', '보존테스트', $1) RETURNING id",
    )
    .bind(uid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query("INSERT INTO chat_participants (conversation_id, user_id, role) VALUES ($1,$2,'owner')")
        .bind(cid)
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    let (mid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO chat_messages (conversation_id, sender_id, content, created_at)
         VALUES ($1, $2, $3, now() - ($4 || ' days')::interval) RETURNING id",
    )
    .bind(cid)
    .bind(uid)
    .bind(content)
    .bind(age_days.to_string())
    .fetch_one(&app.pool)
    .await
    .unwrap();
    (cid, mid)
}

/// 기본값(`chat_retention_days=0`, 시드)에서는 아무리 오래된 메시지도 그대로 둔다 —
/// 뼈대는 켜지 않는 한 아무것도 지우지 않는다(D-026).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retention_off_by_default_leaves_old_messages_alone() {
    let _serialize = common::lock_worker_queue().await;
    let Some(app) = TestApp::spawn().await else { return };
    let uid = insert_user(&app).await;
    let (_cid, mid) = conversation_with_aged_message(&app, uid, 400, "아주 오래된 메시지").await;

    ondol_core::chat_retention::run(&app.state).await.unwrap();

    let (content,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM chat_messages WHERE id = $1")
        .bind(mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(content, "아주 오래된 메시지", "무제한(기본값)이면 손대지 않아야 한다");
}

/// anonymize: 문턱을 넘은 메시지는 본문만 비우고, 아직 안 넘은 메시지는 그대로 둔다.
/// 재실행해도 이미 비운 행을 다시 건드리지 않는다(자연스러운 재처리 방지).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anonymize_clears_old_message_bodies_but_spares_recent_ones() {
    let _serialize = common::lock_worker_queue().await;
    let Some(app) = TestApp::spawn().await else { return };
    app.set_setting("chat_retention_days", "30").await;
    app.set_setting("chat_retention_mode", "anonymize").await;
    let uid = insert_user(&app).await;
    let (_c1, old_mid) = conversation_with_aged_message(&app, uid, 40, "지워질 본문").await;
    let (_c2, recent_mid) = conversation_with_aged_message(&app, uid, 1, "남을 본문").await;

    ondol_core::chat_retention::run(&app.state).await.unwrap();

    let (old_content,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM chat_messages WHERE id = $1")
        .bind(old_mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(old_content, "", "문턱을 넘은 메시지는 본문이 비워져야 한다");
    let (recent_content,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM chat_messages WHERE id = $1")
        .bind(recent_mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(recent_content, "남을 본문", "아직 보존 기간 안인 메시지는 그대로여야 한다");

    // 재실행해도 에러 없이 끝나고(이미 비운 행은 content<>'' 조건에서 빠진다) 상태는 그대로.
    ondol_core::chat_retention::run(&app.state).await.unwrap();
    let (still,): (String,) = ondol_core::sqlx::query_as("SELECT content FROM chat_messages WHERE id = $1")
        .bind(recent_mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(still, "남을 본문");

    app.set_setting("chat_retention_days", "0").await; // 복구
    app.set_setting("chat_retention_mode", "anonymize").await;
}

/// hard: 행 자체를 지우고, 첨부는 CASCADE 로 사라지기 전에 파일 삭제 잡큐에 적재한다 —
/// 안 그러면 DB 행은 없어졌는데 디스크 파일은 고아로 남는다(D-101과 같은 이유).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hard_delete_removes_the_row_and_enqueues_its_attachment() {
    let _serialize = common::lock_worker_queue().await;
    let Some(app) = TestApp::spawn().await else { return };
    app.set_setting("chat_retention_days", "30").await;
    app.set_setting("chat_retention_mode", "hard").await;
    let uid = insert_user(&app).await;
    let (_cid, mid) = conversation_with_aged_message(&app, uid, 40, "지워질 메시지").await;
    let stored = format!("chat/{}.jpg", uniq());
    ondol_core::sqlx::query("INSERT INTO chat_attachments (message_id, uploader_id, path, mime) VALUES ($1,$2,$3,'image/jpeg')")
        .bind(mid)
        .bind(uid)
        .bind(format!("/uploads/{stored}"))
        .execute(&app.pool)
        .await
        .unwrap();

    ondol_core::chat_retention::run(&app.state).await.unwrap();

    let (left,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM chat_messages WHERE id = $1")
        .bind(mid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(left, 0, "hard 모드는 행 자체를 지워야 한다");

    let (job_kind,): (String,) = ondol_core::sqlx::query_as(
        "SELECT kind FROM file_delete_jobs WHERE stored_name = $1",
    )
    .bind(&stored)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(job_kind, "attachment", "첨부는 파일 삭제 잡큐에 적재돼야 한다");

    app.set_setting("chat_retention_days", "0").await; // 복구
    app.set_setting("chat_retention_mode", "anonymize").await;
}
