//! 백그라운드 워커 통합 테스트 (D-103) — maintenance(휴면·탈퇴 유예·토큰/고아 정리)와
//! file_jobs(공유 이미지 보호)의 판단 경로를 실제 DB·디스크로 검증한다.
//! 전역 설정(site_settings)은 건드리지 않고 시드 기본값(dormant 365일/유예 7일)에 맞춰
//! 데이터 시점을 조작한다 — 병렬 안전.

mod common;
use common::{uniq, TestApp};

// **워커 run 을 부르는 테스트**(maintenance·file_jobs)는 서로 직렬화한다.
// 각 TestApp은 업로드 디렉터리가 서로 달라서, 병렬 실행 중 다른 인스턴스의 run이
// 내 고아 행을 먼저 집으면 자기 디렉터리엔 파일이 없어(NotFound=성공, D-082) 행만
// 지우고 파일이 남는다 — 운영에선 단일 업로드 루트라 없는 조합이다.
//
// 인프로세스 뮤텍스로는 부족하다 (D-180): 큐가 claim 방식이 되면서 **동시에 도는 다른
// 테스트 프로세스**(Stop 훅의 cargo test, preflight)가 잡을 아예 가져가 버린다.
// 그래서 DB advisory lock 인 `common::lock_worker_queue()` 를 쓴다 — 잡을 적재하기 전에.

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
    let _serialize = common::lock_worker_queue().await;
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
    let _serialize = common::lock_worker_queue().await;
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
    let _serialize = common::lock_worker_queue().await;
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
    let _serialize = common::lock_worker_queue().await;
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
    let _serialize = common::lock_worker_queue().await;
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
    let _serialize = common::lock_worker_queue().await;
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
    let _serialize = common::lock_worker_queue().await;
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

// ── 잡 큐 병렬 처리 (D-180) ──

/// 두 인스턴스가 같은 큐를 **나눠 집는다** — 같은 잡을 둘 다 집으면 안 된다.
///
/// 예전에는 advisory lock 으로 한 대만 돌아서 인스턴스를 늘려도 처리량이 그대로였다.
/// 여기서는 claim 쿼리를 직접 두 번 돌려 서로 다른 인스턴스를 흉내 낸다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_claims_are_split_between_instances_without_overlap() {
    let Some(app) = TestApp::spawn().await else { return };
    let tag = uniq();

    for i in 0..6 {
        ondol_core::sqlx::query(
            "INSERT INTO mail_queue (to_email, subject, body, status)
             VALUES ($1, $2, 'body', 'pending')",
        )
        .bind(format!("q{tag}-{i}@example.com"))
        .bind(format!("subj{tag}"))
        .execute(&app.pool)
        .await
        .unwrap();
    }

    // 워커가 쓰는 것과 **같은 claim 쿼리**. 두 번 돌리면 두 인스턴스가 각자 집어 가는 셈이다.
    async fn claim(pool: &ondol_core::sqlx::PgPool, subject: &str, n: i64) -> Vec<i64> {
        ondol_core::sqlx::query_scalar::<_, i64>(
            "UPDATE mail_queue SET status = 'sending', claimed_at = now()
              WHERE id IN (
                  SELECT id FROM mail_queue
                   WHERE status = 'pending' AND subject = $2
                   ORDER BY id LIMIT $1 FOR UPDATE SKIP LOCKED
              )
          RETURNING id",
        )
        .bind(n)
        .bind(subject)
        .fetch_all(pool)
        .await
        .unwrap()
    }

    let subject = format!("subj{tag}");
    let a = claim(&app.pool, &subject, 4).await;
    let b = claim(&app.pool, &subject, 4).await;

    assert_eq!(a.len(), 4, "첫 인스턴스가 배치만큼 집는다");
    assert_eq!(b.len(), 2, "남은 것만 두 번째가 집는다 — 이미 집힌 것은 다시 나오지 않는다");
    for id in &a {
        assert!(!b.contains(id), "같은 잡을 둘이 집으면 메일이 두 번 나간다");
    }

    // 모두 claim 되었으므로 세 번째 인스턴스는 빈손이다.
    assert!(claim(&app.pool, &subject, 4).await.is_empty());
}

/// 크래시로 claim 에 갇힌 잡은 회수된다 — 안 하면 그 메일은 영영 나가지 않는다 (D-180).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_claims_are_returned_to_the_queue() {
    let Some(app) = TestApp::spawn().await else { return };
    let tag = uniq();
    let (id,): (i64,) = ondol_core::sqlx::query_as(
        "INSERT INTO mail_queue (to_email, subject, body, status, claimed_at)
         VALUES ($1, 'stale', 'body', 'sending', now() - interval '1 day') RETURNING id",
    )
    .bind(format!("s{tag}@example.com"))
    .fetch_one(&app.pool)
    .await
    .unwrap();

    // **실제 워커를 돌린다.** 회수는 SMTP 설정과 무관하게 일어나야 한다 — "보낼 수 있는가"와
    // "죽은 프로세스가 쥔 잡을 놓아주는가"는 별개의 일이다.
    ondol_core::mail::process_queue(&app.state).await.unwrap();

    let (status,): (String,) = ondol_core::sqlx::query_as("SELECT status FROM mail_queue WHERE id = $1")
        .bind(id)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(status, "pending", "죽은 프로세스가 쥐고 있던 잡은 큐로 돌아와야 한다");
}

// ── 사이트 전용 1분 작업 (D-329) ──

/// 분 단위 훅을 세는 가짜 사이트.
struct MinuteSite {
    act: Act,
    ran: std::sync::atomic::AtomicUsize,
    started: ondol_core::tokio::sync::Notify,
    release: ondol_core::tokio::sync::Notify,
}

#[derive(PartialEq)]
enum Act {
    Finish,
    Hold,
    Fail,
    Panic,
    /// 다른 트랜잭션이 쥔 잠금을 기다리는 SQL.
    Blocked,
}

/// [`Act::Blocked`] 가 기다리는 잠금. 이 시험에서만 쓴다.
const BLOCKED_BY: i64 = 990_329;

impl MinuteSite {
    fn new(act: Act) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self { act, ran: Default::default(), started: Default::default(), release: Default::default() })
    }
    fn ran(&self) -> usize {
        self.ran.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl ondol_core::SiteHooks for MinuteSite {
    async fn minutely(&self, state: &ondol_core::AppState) -> ondol_core::anyhow::Result<()> {
        self.ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.started.notify_one();
        match self.act {
            Act::Finish => {}
            Act::Hold => self.release.notified().await,
            Act::Fail => ondol_core::anyhow::bail!("사이트 작업 실패"),
            Act::Panic => panic!("사이트 작업 안에서 터짐"),
            Act::Blocked => {
                ondol_core::sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(BLOCKED_BY).execute(&state.pool).await?;
            }
        }
        Ok(())
    }
}

/// 한 인스턴스의 훅이 도는 동안 다른 인스턴스는 건너뛰고, 끝나면 다음 분에는 돈다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn minutely_runs_once_when_two_instances_tick() {
    use ondol_core::maintenance::run_site_minutely;
    let _serialize = common::lock_worker_queue().await;
    // 인스턴스마다 풀이 따로다. 세션 잠금은 같은 커넥션에서 다시 잡히므로, 풀을 나눠 써야 남은 잠금이 드러난다.
    let (Some(app), Some(other)) = (TestApp::spawn().await, TestApp::spawn().await) else { return };
    let (first, second) = (MinuteSite::new(Act::Hold), MinuteSite::new(Act::Finish));

    let (state, site) = (app.state.clone(), first.clone());
    let running = tokio::spawn(async move { run_site_minutely(&state, site.as_ref()).await });
    let wait = std::time::Duration::from_secs(10);
    tokio::time::timeout(wait, first.started.notified()).await.expect("사이트의 분 단위 훅이 불리지 않았다");

    run_site_minutely(&other.state, second.as_ref()).await.unwrap();
    assert_eq!((first.ran(), second.ran()), (1, 0), "두 인스턴스가 동시에 돌았다");

    first.release.notify_one();
    tokio::time::timeout(wait, running).await.expect("첫 훅이 끝나지 않았다").unwrap().unwrap();
    run_site_minutely(&other.state, second.as_ref()).await.unwrap();
    assert_eq!((first.ran(), second.ran()), (1, 1), "앞의 것이 끝났는데 다음 분에 돌지 않았다");
}

/// 훅이 실패하거나 패닉해도 잠금이 남지 않아 다음 분에 다시 돈다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn minutely_runs_again_after_failure_and_panic() {
    use ondol_core::maintenance::run_site_minutely;
    let _serialize = common::lock_worker_queue().await;
    let (Some(app), Some(other)) = (TestApp::spawn().await, TestApp::spawn().await) else { return };

    let failing = MinuteSite::new(Act::Fail);
    let err = run_site_minutely(&app.state, failing.as_ref()).await.expect_err("훅의 오류를 삼켰다");
    assert_eq!((err.to_string().as_str(), failing.ran()), ("사이트 작업 실패", 1));
    let next = MinuteSite::new(Act::Finish);
    run_site_minutely(&other.state, next.as_ref()).await.unwrap();
    assert_eq!(next.ran(), 1, "실패한 뒤 다음 분에 돌지 않았다");

    let (state, site) = (app.state.clone(), MinuteSite::new(Act::Panic));
    let died = tokio::spawn(async move { run_site_minutely(&state, site.as_ref()).await }).await;
    assert!(died.is_err_and(|e| e.is_panic()));
    // 롤백은 커넥션이 풀로 돌아가며 끝난다 — 다음 분(60초)보다 훨씬 짧게만 기다린다.
    let next = MinuteSite::new(Act::Finish);
    for _ in 0..50 {
        run_site_minutely(&other.state, next.as_ref()).await.unwrap();
        if next.ran() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(next.ran(), 1, "패닉한 훅의 잠금이 남아 다음 분에 돌지 않았다");
}

/// 훅이 끝나지 않고 멈춰도 제한 시간이 지나면 오류로 끝나고, 잠금이 풀려 다른 인스턴스가 돈다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn minutely_gives_up_on_a_hung_hook() {
    use ondol_core::maintenance::{run_site_minutely, run_site_minutely_within};
    let _serialize = common::lock_worker_queue().await;
    let (Some(app), Some(other)) = (TestApp::spawn().await, TestApp::spawn().await) else { return };
    let (hung, next) = (MinuteSite::new(Act::Hold), MinuteSite::new(Act::Finish));

    let limit = std::time::Duration::from_millis(200);
    let run = run_site_minutely_within(&app.state, hung.as_ref(), limit);
    let done = tokio::time::timeout(std::time::Duration::from_secs(10), run).await.expect("멈춘 훅을 끝내지 않았다");
    let err = done.expect_err("시간을 넘긴 것을 알리지 않았다");
    assert!(err.to_string().contains("끝나지 않아"), "{err}");

    run_site_minutely(&other.state, next.as_ref()).await.unwrap();
    assert_eq!((hung.ran(), next.ran()), (1, 1), "멈춘 훅의 잠금이 남아 다른 인스턴스가 돌지 못했다");
}

/// 훅의 SQL 이 남의 잠금에 막혀도 서버 쪽에서 끊긴다 — 막힘이 이어져도 앱의 풀에서 커넥션이 빠져나가지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_hook_sql_never_drains_the_app_pool() {
    use ondol_core::maintenance::run_site_minutely_within;
    use std::time::Duration;
    let _serialize = common::lock_worker_queue().await;
    let (Some(app), Some(other)) = (TestApp::spawn().await, TestApp::spawn().await) else { return };
    let mut holder = other.pool.begin().await.unwrap();
    ondol_core::sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(BLOCKED_BY).execute(&mut *holder).await.unwrap();

    // 시험의 풀은 다섯 자리다. 한 번에 하나씩 빠지면 여섯 번째에는 남는 것이 없다.
    for n in 1..=6 {
        let run = run_site_minutely_within(&app.state, MinuteSite::new(Act::Blocked).as_ref(), Duration::from_millis(800)).await;
        assert!(run.is_err(), "{n}번째: 막힌 SQL 을 알리지 않았다");
    }
    tokio::time::timeout(Duration::from_secs(5), ondol_core::sqlx::query("SELECT 1").execute(&app.pool))
        .await
        .expect("앱의 풀이 말랐다")
        .unwrap();
    // 막힌 SQL 이 서버에도 남지 않는다.
    let mut waiting = 1_i64;
    for _ in 0..30 {
        waiting = ondol_core::sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks WHERE locktype='advisory' AND NOT granted AND objid = $1::bigint::oid",
        )
        .bind(BLOCKED_BY)
        .fetch_one(&other.pool)
        .await
        .unwrap();
        if waiting == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(waiting, 0, "버린 훅의 SQL 이 서버에서 계속 기다린다");
    holder.rollback().await.unwrap();
}

/// `run()` 이 1분마다 부른다 — 함수만 있고 등록이 빠지면 사이트의 훅은 조용히 돌지 않는다.
#[test]
fn site_minutely_is_registered_every_minute() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/startup.rs")).unwrap();
    let at = src.find("spawn_periodic(\"site-minutely\", 60,").expect("분 단위 작업이 등록되지 않았다");
    assert!(src[at..].lines().take(5).any(|l| l.contains("maintenance::run_site_minutely(")));
}

/// advisory lock 키는 **DB 전역 네임스페이스**다 — 두 워커가 같은 숫자를 쓰면 서로를 막는다.
///
/// 실제로 겹쳐 있었다: 집필 워커와 예매 입장 워커가 둘 다 `727_005` 였다. 집필은 LLM 왕복
/// 때문에 한 틱이 수 분이라, 그동안 대기열 입장이 **통째로 멈췄다**(둘 다 try-lock 이라
/// 조용히 빈손으로 돌아온다 — 로그도 남지 않는다). 소스에서 키를 긁어 유일성을 고정한다 (D-180).
#[test]
fn advisory_lock_keys_are_unique_across_workers() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut seen: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();

    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&src, &mut files);

    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        for line in text.lines() {
            // `const LOCK_...: i64 = 727_00N;` 형태의 **정의만** 본다(주석·설명 제외).
            let Some(rest) = line.trim_start().strip_prefix("const ") else { continue };
            let Some((name, value)) = rest.split_once('=') else { continue };
            let key = value.trim().trim_end_matches(';').trim();
            if !key.starts_with("727") {
                continue;
            }
            let name = name.split(':').next().unwrap().trim().to_string();
            seen.entry(key.to_string())
                .or_default()
                .push(format!("{name}({})", path.file_name().unwrap().to_string_lossy()));
        }
    }

    assert!(seen.len() >= 3, "키를 찾지 못했다면 이 테스트가 무의미해진다 (찾은 키: {seen:?})");
    for (key, owners) in &seen {
        assert_eq!(
            owners.len(),
            1,
            "advisory lock 키 {key} 를 둘 이상이 쓴다 — 서로를 막는다: {owners:?}"
        );
    }
}
