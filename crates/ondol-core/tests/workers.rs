//! 백그라운드 워커 통합 테스트 (D-103) — maintenance(휴면·탈퇴 유예·토큰/고아 정리)와
//! file_jobs(공유 이미지 보호)의 판단 경로를 실제 DB·디스크로 검증한다.
//! 전역 설정(site_settings)은 건드리지 않고 시드 기본값(dormant 365일/유예 7일)에 맞춰
//! 데이터 시점을 조작한다 — 병렬 안전.

mod common;
use common::{uniq, TestApp};

/// **워커 run 을 부르는 테스트**(maintenance·file_jobs)는 이 바이너리 안에서 직렬화한다.
/// 각 TestApp은 업로드 디렉터리가 서로 달라서, 병렬 실행 중 다른 인스턴스의 run이
/// 내 고아 행을 먼저 집으면 자기 디렉터리엔 파일이 없어(NotFound=성공, D-082) 행만
/// 지우고 파일이 남는다 — 운영에선 advisory lock+단일 업로드 루트라 없는 조합이다.
/// (다른 테스트 바이너리는 cargo가 순차 실행하므로 무간섭 — D-034와 같은 패턴)
static MAINT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 최소 필드 회원 생성(가입 흐름 불필요한 워커 테스트용).
async fn insert_user(app: &TestApp, prefix: &str) -> i64 {
    let name = format!("{prefix}{}", uniq());
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO users (username, password_hash, nickname) VALUES ($1, 'x', $1) RETURNING id",
    )
    .bind(&name)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn maintenance_marks_long_inactive_member_dormant() {
    let _serialize = MAINT_LOCK.lock().await;
    let Some(app) = TestApp::spawn().await else { return };
    let uid = insert_user(&app, "dorm").await;
    // 시드 기본 dormant_days=365 — 400일 전 로그인은 휴면, 어제 로그인은 유지
    ondol_core::sqlx::query(
        "UPDATE users SET last_login_at = now() - interval '400 days' WHERE id = $1",
    )
    .bind(uid)
    .execute(&app.pool)
    .await
    .unwrap();
    let active = insert_user(&app, "act").await;
    ondol_core::sqlx::query("UPDATE users SET last_login_at = now() - interval '1 day' WHERE id = $1")
        .bind(active)
        .execute(&app.pool)
        .await
        .unwrap();

    ondol_core::maintenance::run(&app.state).await.unwrap();

    let (dormant,): (bool,) =
        ondol_core::sqlx::query_as("SELECT is_dormant FROM users WHERE id = $1")
            .bind(uid)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(dormant, "365일 초과 미접속은 휴면 전환");
    let (still_active,): (bool,) =
        ondol_core::sqlx::query_as("SELECT is_dormant FROM users WHERE id = $1")
            .bind(active)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(!still_active, "최근 접속 회원은 휴면 아님");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn maintenance_purges_member_after_withdraw_grace_and_enqueues_files() {
    let _serialize = MAINT_LOCK.lock().await;
    let Some(app) = TestApp::spawn().await else { return };
    let uid = insert_user(&app, "wd").await;
    // 탈퇴 회원의 글+첨부 — 영구 삭제 시 파일이 잡큐로 가는지 본다
    let slug = format!("wdb{}", uniq());
    let (bid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO boards (slug, name) VALUES ($1, 'w') RETURNING id",
    )
    .bind(&slug)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let (pid,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO posts (board_id, user_id, title, content) VALUES ($1, $2, 't', 'c') RETURNING id",
    )
    .bind(bid)
    .bind(uid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let stored = format!("attach/{}.bin", uniq());
    ondol_core::sqlx::query(
        "INSERT INTO attachments (post_id, filename, stored_name, size) VALUES ($1, 'f.bin', $2, 1)",
    )
    .bind(pid)
    .bind(&stored)
    .execute(&app.pool)
    .await
    .unwrap();
    // 시드 기본 withdraw_grace_days=7 — 8일 전 탈퇴는 만료, 유예 중 회원은 보존
    ondol_core::sqlx::query("UPDATE users SET deleted_at = now() - interval '8 days' WHERE id = $1")
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    let grace = insert_user(&app, "gr").await;
    ondol_core::sqlx::query("UPDATE users SET deleted_at = now() - interval '1 day' WHERE id = $1")
        .bind(grace)
        .execute(&app.pool)
        .await
        .unwrap();

    ondol_core::maintenance::run(&app.state).await.unwrap();

    let (gone,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM users WHERE id = $1")
        .bind(uid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(gone, 0, "유예 만료 회원은 영구 삭제");
    let (kept,): (i64,) = ondol_core::sqlx::query_as("SELECT COUNT(*) FROM users WHERE id = $1")
        .bind(grace)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(kept, 1, "유예 기간 중 회원은 보존(복원 가능)");
    // 첨부는 직접 삭제가 아니라 잡큐 경유 (D-101 단일 삭제 경로). 같은 바이너리의 다른
    // 테스트가 maintenance::run을 병렬 호출하면 중복 적재될 수 있어(운영은 advisory lock이
    // 직렬화, 삭제는 멱등이라 무해) 적재 여부만 본다.
    let (jobs,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM file_delete_jobs WHERE stored_name = $1",
    )
    .bind(&stored)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(jobs >= 1, "첨부파일은 삭제 잡큐에 적재");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn maintenance_cleans_expired_and_used_tokens() {
    let _serialize = MAINT_LOCK.lock().await;
    let Some(app) = TestApp::spawn().await else { return };
    let uid = insert_user(&app, "tok").await;
    let expired = format!("exp{}", uniq());
    let used = format!("use{}", uniq());
    let valid = format!("val{}", uniq());
    for (token, offset, is_used) in [
        (&expired, "- interval '1 hour'", false),
        (&used, "+ interval '1 hour'", true),
        (&valid, "+ interval '1 hour'", false),
    ] {
        ondol_core::sqlx::query(&format!(
            "INSERT INTO password_resets (token, user_id, expires_at, used) VALUES ($1, $2, now() {offset}, $3)"
        ))
        .bind(token)
        .bind(uid)
        .bind(is_used)
        .execute(&app.pool)
        .await
        .unwrap();
    }

    ondol_core::maintenance::run(&app.state).await.unwrap();

    let count = |t: String| {
        let pool = app.pool.clone();
        async move {
            let (n,): (i64,) =
                ondol_core::sqlx::query_as("SELECT COUNT(*) FROM password_resets WHERE token = $1")
                    .bind(t)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            n
        }
    };
    assert_eq!(count(expired).await, 0, "만료 토큰 제거");
    assert_eq!(count(used).await, 0, "사용된 토큰 제거");
    assert_eq!(count(valid).await, 1, "유효 토큰 보존");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn maintenance_removes_orphan_editor_image_but_keeps_referenced() {
    let _serialize = MAINT_LOCK.lock().await;
    let Some(app) = TestApp::spawn().await else { return };
    let uid = insert_user(&app, "img").await;
    let upload = std::path::Path::new(&app.state.config.upload_dir);
    tokio::fs::create_dir_all(upload.join("editor")).await.unwrap();

    // 고아: 24시간 넘게 어떤 본문에서도 참조 안 됨 → 파일+행 삭제
    let orphan = format!("editor/{}.png", uniq());
    // 참조됨: 글 본문이 쓰고 있음 → 오래됐어도 보존
    let referenced = format!("editor/{}.png", uniq());
    for name in [&orphan, &referenced] {
        tokio::fs::write(upload.join(name), b"img").await.unwrap();
        ondol_core::sqlx::query(
            "INSERT INTO editor_images (stored_name, user_id, created_at)
             VALUES ($1, $2, now() - interval '25 hours')",
        )
        .bind(name)
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    }
    let slug = format!("imb{}", uniq());
    let (bid,): (i64,) =
        ondol_core::sqlx::query_as("INSERT INTO boards (slug, name) VALUES ($1, 'i') RETURNING id")
            .bind(&slug)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO posts (board_id, user_id, title, content) VALUES ($1, $2, 't', $3)",
    )
    .bind(bid)
    .bind(uid)
    .bind(format!("<img src=\"/uploads/{referenced}\">"))
    .execute(&app.pool)
    .await
    .unwrap();

    ondol_core::maintenance::run(&app.state).await.unwrap();

    assert!(!upload.join(&orphan).exists(), "고아 이미지는 파일 삭제");
    assert!(upload.join(&referenced).exists(), "본문 참조 이미지는 보존");
    let (rows,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM editor_images WHERE stored_name = $1",
    )
    .bind(&orphan)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(rows, 0, "고아 추적 행도 정리");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_jobs_worker_protects_shared_editor_image() {
    let _serialize = MAINT_LOCK.lock().await;
    let Some(app) = TestApp::spawn().await else { return };
    let uid = insert_user(&app, "shr").await;
    let upload = std::path::Path::new(&app.state.config.upload_dir);
    tokio::fs::create_dir_all(upload.join("editor")).await.unwrap();
    let shared = format!("editor/{}.png", uniq());
    tokio::fs::write(upload.join(&shared), b"img").await.unwrap();
    ondol_core::sqlx::query("INSERT INTO editor_images (stored_name, user_id) VALUES ($1, $2)")
        .bind(&shared)
        .bind(uid)
        .execute(&app.pool)
        .await
        .unwrap();
    // 다른 게시판의 살아있는 글이 같은 이미지를 참조(복사로 공유된 상황)
    let slug = format!("shb{}", uniq());
    let (bid,): (i64,) =
        ondol_core::sqlx::query_as("INSERT INTO boards (slug, name) VALUES ($1, 's') RETURNING id")
            .bind(&slug)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO posts (board_id, user_id, title, content) VALUES ($1, $2, 't', $3)",
    )
    .bind(bid)
    .bind(uid)
    .bind(format!("<img src=\"/uploads/{shared}\">"))
    .execute(&app.pool)
    .await
    .unwrap();
    // 삭제된 다른 게시판에서 적재된 잡이라고 가정
    ondol_core::sqlx::query("INSERT INTO file_delete_jobs (stored_name, kind) VALUES ($1, 'editor')")
        .bind(&shared)
        .execute(&app.pool)
        .await
        .unwrap();

    ondol_core::file_jobs::run(&app.state).await.unwrap();

    assert!(upload.join(&shared).exists(), "참조 중인 공유 이미지는 삭제하지 않는다");
    let (jobs,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM file_delete_jobs WHERE stored_name = $1",
    )
    .bind(&shared)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(jobs, 0, "판정이 끝난 잡은 제거(다음 주기에 재검사하지 않음)");
    let (tracked,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM editor_images WHERE stored_name = $1",
    )
    .bind(&shared)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(tracked, 1, "추적 행 보존(이후 고아가 되면 D-028 정리가 처리)");
}

/// 영구 실패하는 잡이 배치 창을 막지 않는다 (D-150).
///
/// 예전에는 시도 횟수도 데드레터도 없어, 퍼미션·마운트 문제로 계속 실패하는 잡이 낮은 id 에
/// 쌓이면 `ORDER BY id LIMIT 200` 창을 영구 점유하고 **뒤의 정상 잡이 전부 굶었다**.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_jobs_dead_letter_after_max_attempts_and_do_not_block_others() {
    let _serialize = MAINT_LOCK.lock().await;
    let Some(app) = TestApp::spawn().await else { return };
    let upload = std::path::Path::new(&app.state.config.upload_dir);
    tokio::fs::create_dir_all(upload.join("attach")).await.unwrap();

    // 삭제가 반드시 실패하는 대상 — 같은 이름의 **디렉터리**(remove_file 는 디렉터리를 못 지운다).
    let doomed = format!("attach/{}.bin", uniq());
    tokio::fs::create_dir_all(upload.join(&doomed)).await.unwrap();
    tokio::fs::write(upload.join(&doomed).join("inner"), b"x").await.unwrap();
    let doomed_id: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO file_delete_jobs (stored_name, kind) VALUES ($1, 'attachment') RETURNING id",
    )
    .bind(&doomed)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    // 실패 잡보다 **뒤에** 적재된 정상 잡 — 같은 배치에서 처리돼야 한다.
    let ok_name = format!("attach/{}.bin", uniq());
    tokio::fs::write(upload.join(&ok_name), b"data").await.unwrap();
    ondol_core::sqlx::query("INSERT INTO file_delete_jobs (stored_name, kind) VALUES ($1, 'attachment')")
        .bind(&ok_name)
        .execute(&app.pool)
        .await
        .unwrap();

    ondol_core::file_jobs::run(&app.state).await.unwrap();
    assert!(!upload.join(&ok_name).exists(), "실패 잡 뒤의 정상 잡도 같은 배치에서 처리된다");
    let (attempts, status): (i64, String) = ondol_core::sqlx::query_as(
        "SELECT attempts, status FROM file_delete_jobs WHERE id=$1",
    )
    .bind(doomed_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!((attempts, status.as_str()), (1, "pending"), "첫 실패는 재시도 대기");

    // 상한까지 반복하면 데드레터로 내려가 대기 조회에서 빠진다.
    for _ in 0..4 {
        ondol_core::file_jobs::run(&app.state).await.unwrap();
    }
    let (attempts, status): (i64, String) = ondol_core::sqlx::query_as(
        "SELECT attempts, status FROM file_delete_jobs WHERE id=$1",
    )
    .bind(doomed_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!((attempts, status.as_str()), (5, "failed"), "상한 도달 시 데드레터");
    let (pending,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM file_delete_jobs WHERE id=$1 AND status='pending'",
    )
    .bind(doomed_id)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(pending, 0, "데드레터는 배치 창을 더 이상 점유하지 않는다");

    let _ = tokio::fs::remove_dir_all(upload.join(&doomed)).await;
}

/// 로그성 테이블은 보존기간이 지나면 정리된다 (D-157).
///
/// 예전에는 이 8개 테이블에 **삭제 문이 한 건도 없어** 방문·API 호출·차단·검색마다
/// 한 행씩 영구히 쌓였다(공격받을수록 빨리 커지는 것도 있다).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn maintenance_purges_logs_past_retention() {
    let _serialize = MAINT_LOCK.lock().await;
    let Some(app) = TestApp::spawn().await else { return };

    // 오래된 행(200일 전)과 최근 행을 각각 심는다.
    ondol_core::sqlx::query(
        "INSERT INTO visitor_log(visit_date, visitor_key) VALUES (CURRENT_DATE - 200, $1), (CURRENT_DATE, $2)",
    )
    .bind(format!("old{}", uniq()))
    .bind(format!("new{}", uniq()))
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO search_log(keyword, created_at) VALUES ('오래된검색', now() - interval '200 days'), ('최근검색', now())",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    // 실패한 웹훅은 **지우지 않는다**(원인 추적이 남아야 한다).
    let wid: i64 = ondol_core::sqlx::query_scalar(
        "INSERT INTO api_webhooks(client_id, url, secret) SELECT id, 'http://x', 's' FROM api_clients LIMIT 1 RETURNING id",
    )
    .fetch_optional(&app.pool)
    .await
    .unwrap()
    .unwrap_or(0);
    if wid > 0 {
        ondol_core::sqlx::query(
            "INSERT INTO api_webhook_deliveries(webhook_id, event_type, event_id, payload, status, created_at)
             VALUES ($1,'t','e1','{}','delivered', now() - interval '200 days'),
                    ($1,'t','e2','{}','failed', now() - interval '200 days')",
        )
        .bind(wid)
        .execute(&app.pool)
        .await
        .unwrap();
    }

    ondol_core::maintenance::run(&app.state).await.unwrap();

    let (old_visits,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM visitor_log WHERE visit_date < CURRENT_DATE - 100",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(old_visits, 0, "보존기간 지난 방문로그는 정리된다");
    let (recent,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM visitor_log WHERE visit_date = CURRENT_DATE",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(recent >= 1, "최근 행은 남는다");
    let (old_search,): (i64,) = ondol_core::sqlx::query_as(
        "SELECT COUNT(*) FROM search_log WHERE created_at < now() - interval '100 days'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(old_search, 0, "오래된 검색로그 정리");

    if wid > 0 {
        let (delivered, failed): (i64, i64) = ondol_core::sqlx::query_as(
            "SELECT COUNT(*) FILTER (WHERE status='delivered'), COUNT(*) FILTER (WHERE status='failed')
             FROM api_webhook_deliveries WHERE webhook_id=$1",
        )
        .bind(wid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
        assert_eq!(delivered, 0, "성공한 배달 이력은 정리");
        assert_eq!(failed, 1, "실패 이력은 남긴다(원인 추적)");
    }

    // 0 = 보존(정리 안 함) 탈출구가 동작하는지.
    ondol_core::sqlx::query(
        "INSERT INTO site_settings(key, value) VALUES ('retain_search_log_days','0')
         ON CONFLICT (key) DO UPDATE SET value='0'",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::sqlx::query(
        "INSERT INTO search_log(keyword, created_at) VALUES ('보존대상', now() - interval '200 days')",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    ondol_core::maintenance::run(&app.state).await.unwrap();
    let (kept,): (i64,) =
        ondol_core::sqlx::query_as("SELECT COUNT(*) FROM search_log WHERE keyword='보존대상'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(kept, 1, "0이면 정리하지 않는다(규제 환경 탈출구)");
    ondol_core::sqlx::query("DELETE FROM site_settings WHERE key='retain_search_log_days'")
        .execute(&app.pool)
        .await
        .unwrap();
    ondol_core::sqlx::query("DELETE FROM search_log WHERE keyword='보존대상'")
        .execute(&app.pool)
        .await
        .unwrap();
}
