//! 예약 공개 (D-331). 앞의 아홉 시험이 `src/release.rs` 에 적은 다섯 약속(I1~I5)을 지킨다.

mod site;

use ondol_core::chrono::{DateTime, Duration, Utc};
use ondol_core::serde_json::{self, Value};
use ondol_core::sqlx::{self, PgPool};
use ondol_core::{tokio, SiteHooks};
use site::common::{self, uniq, TestApp, User};
use site::{book, desk, section, writer, KST};
use studio_site::release::{self, Refusal};
use studio_site::StudioSite;

/// 회차의 상태가 `statuses` 인 책. 빈 상태는 글 없는 회차다.
async fn serial(app: &TestApp, owner: &User, upto: Option<i64>, statuses: &[&str]) -> (i64, Vec<i64>) {
    let pid = book(app, owner, "published", upto).await;
    let mut ids = vec![];
    for (i, status) in (1..).zip(statuses) {
        let (text, status) = if status.is_empty() { (String::new(), "pending") } else { (format!("{i}화의 본문"), *status) };
        ids.push(section(&app.pool, pid, i, &text, status).await);
    }
    (pid, ids)
}

/// 확인을 거치지 않고 예약을 넣는다. 때가 지난 예약은 화면으로 만들 수 없다.
async fn plan(pool: &PgPool, pid: i64, node: i64, at: DateTime<Utc>) -> i64 {
    sqlx::query_scalar("INSERT INTO studio_releases (project_id, node_id, publish_at) VALUES ($1, $2, $3) RETURNING id").bind(pid).bind(node).bind(at).fetch_one(pool).await.unwrap()
}
async fn state(pool: &PgPool, id: i64) -> (String, String) {
    sqlx::query_as("SELECT status, reason FROM studio_releases WHERE id=$1").bind(id).fetch_one(pool).await.unwrap()
}
async fn boundary(pool: &PgPool, pid: i64) -> (String, Option<i64>) {
    sqlx::query_as("SELECT status, published_upto FROM book_projects WHERE id=$1").bind(pid).fetch_one(pool).await.unwrap()
}
fn ago(minutes: i64) -> DateTime<Utc> {
    Utc::now() - Duration::minutes(minutes)
}
fn published(upto: i64) -> (String, Option<i64>) {
    ("published".into(), Some(upto))
}
fn ended(status: &str, reason: &str) -> (String, String) {
    (status.into(), reason.into())
}

/// 공개 API 의 토큰.
async fn api_token(app: &TestApp) -> String {
    let client: i64 = sqlx::query_scalar("INSERT INTO api_clients (client_id, secret_hash, name, scopes, is_active) VALUES ($1, '', '예약QA', 'book:read', true) RETURNING id")
        .bind(format!("c{}", uniq()))
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let token = format!("rbt_{}", uniq());
    sqlx::query("INSERT INTO api_tokens (token_hash, client_id, scopes, expires_at) VALUES ($1, $2, 'book:read', now() + interval '1 hour')")
        .bind(ondol_core::handlers::api::sha256_hex(&token))
        .bind(client)
        .execute(&app.pool)
        .await
        .unwrap();
    token
}

/// 손님이 읽을 수 있는 회차의 번호 — 독자 화면과 공개 API 가 같아야 한다.
async fn guests_read(app: &TestApp, token: &str, pid: i64, ids: &[i64]) -> Vec<usize> {
    let api = |path: String| {
        let req = common::new_client().get(app.url(&path)).bearer_auth(token);
        async move {
            let res = req.send().await.unwrap();
            (res.status().as_u16(), res.text().await.unwrap())
        }
    };
    let (status, tree) = api(format!("/api/v1/books/{pid}")).await;
    let tree: Value = if status == 200 { serde_json::from_str(&tree).unwrap() } else { Value::Null };
    let mut open = vec![];
    for (no, id) in (1..).zip(ids) {
        let text = format!("{no}화의 본문");
        let page = app.get(&format!("/books/{pid}/{id}")).await;
        let web = page.status() == 200 && page.text().await.unwrap().contains(&text);
        let (code, body) = api(format!("/api/v1/books/{pid}/nodes/{id}")).await;
        let listed = tree["nodes"].as_array().is_some_and(|n| n.iter().any(|n| n["id"] == *id && n["has_content"] == true));
        assert_eq!((code == 200 && body.contains(&text), listed), (web, web), "{no}화: 화면과 공개 API 가 다르다");
        if web {
            open.push(no);
        }
    }
    open
}

// ── 먼저 쓴 시험 ─────────────────────────────────────────────────────────────

/// I1. 정한 때 전에는 훅이 돌아도 어디에서도 보이지 않고, 때가 되면 앞에서부터 그 회차까지 보인다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_is_invisible_before_time_on_web_and_api() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let (owner, token) = (writer(&app).await, api_token(&app).await);
    let (pid, ids) = serial(&app, &owner, Some(1), &["approved", "drafted", "reviewed", "approved"]).await;
    let soon = release::schedule(&app.pool, pid, ids[2], Utc::now() + Duration::minutes(1), Utc::now()).await.unwrap();
    assert_eq!(soon, Ok(3));
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(guests_read(&app, &token, pid, &ids).await, [1], "정한 때 전에 열렸다");
    // 차례에는 제목이 보인다 — 예약은 본문을 가리지 제목을 가리지 않는다.
    let page = app.get_text(&format!("/books/{pid}")).await;
    assert!(page.contains("회차 3") && !page.contains("3화의 본문"), "차례: {page}");

    sqlx::query("UPDATE studio_releases SET publish_at = now() WHERE project_id=$1").bind(pid).execute(&app.pool).await.unwrap();
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(guests_read(&app, &token, pid, &ids).await, [1, 2, 3], "때가 됐는데 열리지 않았거나 4화까지 열렸다");

    // 비공개인 책은 그때 책도 함께 열린다. 남아 있던 옛 범위만큼 넓어지지 않는다.
    let (pid, ids) = serial(&app, &owner, Some(4), &["approved"; 4]).await;
    sqlx::query("UPDATE book_projects SET status='drafted' WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();
    plan(&app.pool, pid, ids[1], ago(0)).await;
    assert_eq!(guests_read(&app, &token, pid, &ids).await, [0usize; 0]);
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(guests_read(&app, &token, pid, &ids).await, [1, 2]);
}

/// I2. 여럿이 함께 돌아도 예약 하나는 한 번만 실행된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_ticks_in_parallel_publish_once() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    // 실행될 때마다 한 줄을 남긴다.
    let mark = format!("studio_fault_{}", uniq());
    for sql in [
        format!("CREATE TABLE {mark} (id BIGINT)"),
        format!("CREATE FUNCTION {mark}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN INSERT INTO {mark} VALUES (NEW.id); RETURN NEW; END $$"),
        format!("CREATE TRIGGER {mark} AFTER UPDATE ON studio_releases FOR EACH ROW WHEN (NEW.status <> 'pending') EXECUTE FUNCTION {mark}()"),
    ] {
        sqlx::query(&sql).execute(&app.pool).await.unwrap();
    }
    let mut expected = vec![];
    let mut books = vec![];
    for _ in 0..6 {
        let (pid, ids) = serial(&app, &owner, Some(0), &["approved"; 3]).await;
        expected.push(plan(&app.pool, pid, ids[0], ago(2)).await);
        expected.push(plan(&app.pool, pid, ids[1], ago(1)).await);
        books.push(pid);
    }
    let ticks = (0..5).map(|_| {
        let pool = app.pool.clone();
        tokio::spawn(async move { release::run_due(&pool).await })
    });
    for tick in ticks.collect::<Vec<_>>() {
        tick.await.unwrap().unwrap();
    }
    release::run_due(&app.pool).await.unwrap();
    let mut ran: Vec<i64> = sqlx::query_scalar(&format!("SELECT id FROM {mark}")).fetch_all(&app.pool).await.unwrap();
    sqlx::query(&format!("DROP FUNCTION {mark} CASCADE")).execute(&app.pool).await.unwrap();
    sqlx::query(&format!("DROP TABLE {mark}")).execute(&app.pool).await.unwrap();
    ran.retain(|id| expected.contains(id));
    ran.sort();
    assert_eq!(ran, expected);
    for pid in books {
        assert_eq!(boundary(&app.pool, pid).await, published(2));
    }
}

/// I2. 공개한 뒤 완료를 적기 전에 죽으면 공개도 없던 일이 된다. 다른 책의 예약은 그대로 실행된다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crash_before_commit_leaves_release_pending() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let (pid, ids) = serial(&app, &owner, Some(1), &["approved"; 2]).await;
    let (other, theirs) = serial(&app, &owner, Some(1), &["approved"; 2]).await;
    let id = plan(&app.pool, pid, ids[1], ago(5)).await;
    let fine = plan(&app.pool, other, theirs[1], ago(1)).await;

    // 책의 줄을 기다리는 사이에 끊긴다.
    let mut busy = app.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM book_projects WHERE id=$1 FOR UPDATE").bind(pid).execute(&mut *busy).await.unwrap();
    let cut = tokio::time::timeout(std::time::Duration::from_millis(700), release::run_due(&app.pool)).await;
    assert!(cut.is_err(), "기다리지 않았다");
    busy.rollback().await.unwrap();
    assert_eq!((state(&app.pool, id).await, boundary(&app.pool, pid).await), (ended("pending", ""), published(1)));

    // 책을 공개한 다음, 완료를 적는 순간에 실패한다.
    let mark = format!("studio_fault_{}", uniq());
    sqlx::query(&format!("CREATE FUNCTION {mark}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION '시험이 끊었다'; END $$")).execute(&app.pool).await.unwrap();
    sqlx::query(&format!("CREATE TRIGGER {mark} BEFORE UPDATE ON studio_releases FOR EACH ROW WHEN (NEW.id = {id}) EXECUTE FUNCTION {mark}()")).execute(&app.pool).await.unwrap();
    let failed = release::run_due(&app.pool).await;
    sqlx::query(&format!("DROP FUNCTION {mark} CASCADE")).execute(&app.pool).await.unwrap();
    assert!(failed.unwrap_err().to_string().contains(&format!("예약 {id}")), "실패를 알리지 않았다");
    assert_eq!((state(&app.pool, id).await, boundary(&app.pool, pid).await), (ended("pending", ""), published(1)), "반만 저장됐다");
    assert_eq!((state(&app.pool, fine).await, boundary(&app.pool, other).await), (ended("done", ""), published(2)), "남의 실패에 막혔다");

    release::run_due(&app.pool).await.unwrap();
    assert_eq!((state(&app.pool, id).await, boundary(&app.pool, pid).await), (ended("done", ""), published(2)));
}

/// I3. 예약한 뒤 작가가 더 넓게 공개했으면 줄이지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_never_lowers_boundary() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    for (upto, after) in [(Some(4), Some(4)), (Some(9), Some(9)), (Some(2), Some(2)), (Some(1), Some(2)), (None, None)] {
        let (pid, ids) = serial(&app, &owner, upto, &["approved"; 5]).await;
        let id = plan(&app.pool, pid, ids[1], ago(1)).await;
        release::run_due(&app.pool).await.unwrap();
        assert_eq!((state(&app.pool, id).await, boundary(&app.pool, pid).await), (ended("done", ""), ("published".to_string(), after)), "{upto:?}");
    }
}

/// I4. 그때 공개할 수 없으면 까닭을 남기고 끝낸다. 나중에 글을 정리해도 저절로 열리지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_release_is_not_published_later_by_itself() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let cases: [(&[&str], usize, &str); 6] = [
        (&["approved", "stale", "approved"], 3, "2:stale"),
        (&["approved", "needs_review", "approved"], 2, "self:needs_review"),
        (&["approved", "", "approved"], 3, "2:empty"),
        (&["approved", ""], 2, "self:empty"),
        (&["approved", "generating"], 2, "self:generating"),
        (&["stale", "approved"], 2, "1:stale"),
    ];
    for (statuses, no, reason) in cases {
        let (pid, ids) = serial(&app, &owner, Some(1), statuses).await;
        let id = plan(&app.pool, pid, ids[no - 1], ago(1)).await;
        release::run_due(&app.pool).await.unwrap();
        assert_eq!((state(&app.pool, id).await, boundary(&app.pool, pid).await), (ended("blocked", reason), published(1)), "{statuses:?}");
        sqlx::query("UPDATE book_nodes SET status='approved', content='글' WHERE project_id=$1").bind(pid).execute(&app.pool).await.unwrap();
        release::run_due(&app.pool).await.unwrap();
        StudioSite.minutely(&app.state).await.unwrap();
        assert_eq!((state(&app.pool, id).await, boundary(&app.pool, pid).await), (ended("blocked", reason), published(1)), "{statuses:?}: 저절로 열렸다");
        // 다시 예약하면 열린다.
        assert_eq!(release::schedule(&app.pool, pid, ids[no - 1], Utc::now() + Duration::seconds(1), Utc::now()).await.unwrap(), Ok(no as i64));
    }
}

/// I5. 예약은 회차를 가리킨다. 목차를 바꾸면 실행할 때의 자리로 연다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_after_reorder_uses_new_position() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let (owner, token) = (writer(&app).await, api_token(&app).await);
    let order = |ids: Vec<i64>| {
        let pool = app.pool.clone();
        async move {
            for (i, id) in (1i64..).zip(ids) {
                sqlx::query("UPDATE book_nodes SET order_index=$2 WHERE id=$1").bind(id).bind(i).execute(&pool).await.unwrap();
            }
        }
    };
    // 3화가 2화 자리로 왔다 — 2화까지만 열린다.
    let (pid, s) = serial(&app, &owner, Some(1), &["approved"; 4]).await;
    let id = plan(&app.pool, pid, s[2], ago(1)).await;
    order(vec![s[0], s[2], s[1], s[3]]).await;
    release::run_due(&app.pool).await.unwrap();
    assert_eq!((state(&app.pool, id).await, boundary(&app.pool, pid).await), (ended("done", ""), published(2)));
    assert_eq!(guests_read(&app, &token, pid, &s).await, [1, 3]);

    // 2화와 3화의 자리가 바뀌어, 2화를 열면 다음 주에 예약한 3화가 먼저 열린다. 열지 않고 알린다.
    let (pid, s) = serial(&app, &owner, Some(1), &["approved"; 4]).await;
    let first = plan(&app.pool, pid, s[1], ago(1)).await;
    let later = plan(&app.pool, pid, s[2], Utc::now() + Duration::days(7)).await;
    order(vec![s[0], s[2], s[1], s[3]]).await;
    release::run_due(&app.pool).await.unwrap();
    assert_eq!((state(&app.pool, first).await, state(&app.pool, later).await), (ended("blocked", "2:order"), ended("pending", "")));
    assert_eq!(boundary(&app.pool, pid).await, published(1));
}

/// 완성하는 대로 모두 공개하는 책은 예약이 뜻을 갖지 못한다. 회차 수를 먼저 정해야 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduling_on_unlimited_public_book_requires_boundary() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, ids) = serial(&app, &owner, None, &["approved", "", ""]).await;
    let tomorrow = Utc::now() + Duration::days(1);
    assert_eq!(release::schedule(&app.pool, pid, ids[2], tomorrow, Utc::now()).await.unwrap(), Err(Refusal::Unlimited));
    let html = app.cget_text(&owner.client, &format!("/desk/{pid}/calendar?reserve=1")).await;
    assert!(html.contains("공개할 회차 수를 먼저 정해") && html.contains(&format!("href=\"/studio/{pid}/publish\"")), "어디서 고치는지 알리지 않는다");
    sqlx::query("UPDATE book_projects SET published_upto=1 WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();
    assert_eq!(release::schedule(&app.pool, pid, ids[2], tomorrow, Utc::now()).await.unwrap(), Ok(3));
    // 발행하지 않은 책은 범위를 정하지 않았어도 예약할 수 있다 — 지금 보이는 회차가 없다.
    let quiet = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, quiet, 1, "글", "drafted").await;
    assert_eq!(release::schedule(&app.pool, quiet, node, tomorrow, Utc::now()).await.unwrap(), Ok(1));
}

/// 지난 때는 받지 않는다. 정각도 지난 때다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn past_time_is_refused() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, ids) = serial(&app, &owner, Some(0), &["approved"; 2]).await;
    let now = site::kst(2031, 1, 1, 0, 0, 0);
    let second = Duration::seconds(1);
    for (at, expected) in [(now - second, Err(Refusal::Past)), (now, Err(Refusal::Past)), (now + second, Ok(1))] {
        assert_eq!(release::schedule(&app.pool, pid, ids[0], at, now).await.unwrap(), expected, "{at}");
    }
    // 화면이 보내는 시각은 사이트의 시간대로 읽는다.
    let wall = |at: DateTime<Utc>| at.with_timezone(&KST).format("%Y-%m-%dT%H:%M").to_string();
    let (code, body) = reserve(&app, &owner, pid, ids[1], &wall(ago(1))).await;
    assert_eq!((code, body["why"].as_str()), (422, Some("past")), "{body}");
    let noon = site::kst(2032, 7, 1, 12, 0, 0);
    assert_eq!(reserve(&app, &owner, pid, ids[1], "2032-07-01T12:00").await.0, 200);
    let stored: DateTime<Utc> = sqlx::query_scalar("SELECT publish_at FROM studio_releases WHERE node_id=$1").bind(ids[1]).fetch_one(&app.pool).await.unwrap();
    assert_eq!(stored, noon);
    for odd in ["", "내일", "2032-07-01", "2032-02-30T10:00", "2032-07-01T25:00", "12032-07-01T10:00", "2032-07-01T12:00:00Z"] {
        let (code, body) = reserve(&app, &owner, pid, ids[1], odd).await;
        assert_eq!((code, body["why"].as_str()), (422, Some("time")), "{odd:?}: {body}");
    }
}

// ── 화면으로 거는 예약 ───────────────────────────────────────────────────────

async fn send(app: &TestApp, u: &User, pid: i64, path: &str, fields: &[(&str, &str)]) -> (u16, Value) {
    let token = app.csrf(&u.client, &format!("/desk/{pid}")).await;
    let mut form = vec![("csrf_token", token.as_str())];
    form.extend(fields);
    let res = u.client.post(app.url(path)).header("x-requested-with", "fetch").header("accept", "application/json").form(&form).send().await.unwrap();
    let code = res.status().as_u16();
    (code, serde_json::from_str(&res.text().await.unwrap()).unwrap_or_default())
}
async fn reserve(app: &TestApp, u: &User, pid: i64, node: i64, at: &str) -> (u16, Value) {
    send(app, u, pid, &format!("/desk/{pid}/release"), &[("node", &node.to_string()), ("publish_at", at)]).await
}
/// 대기 중인 예약 (회차, 서울 시각).
async fn waiting(pool: &PgPool, pid: i64) -> Vec<(i64, String)> {
    let rows: Vec<(i64, DateTime<Utc>)> = sqlx::query_as("SELECT node_id, publish_at FROM studio_releases WHERE project_id=$1 AND status='pending' ORDER BY publish_at").bind(pid).fetch_all(pool).await.unwrap();
    rows.into_iter().map(|(n, at)| (n, at.with_timezone(&KST).format("%Y-%m-%dT%H:%M").to_string())).collect()
}

/// 앞뒤가 어긋나는 예약은 어느 쪽을 나중에 걸어도 거절한다. 거절은 아무것도 바꾸지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_order_releases_are_refused_from_both_sides() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(1), &["approved"; 5]).await;
    let (code, body) = reserve(&app, &owner, pid, s[2], "2040-12-30T20:00").await;
    assert_eq!((code, body["say"].as_str()), (200, Some("3화를 12월 30일(일) 20:00에 공개합니다.")), "{body}");
    let (code, body) = reserve(&app, &owner, pid, s[3], "2040-12-28T20:00").await;
    assert_eq!((code, body["why"].as_str()), (422, Some("ahead")));
    assert_eq!(body["error"], "앞의 3화가 더 늦은 12월 30일(일) 20:00에 예약되어 있습니다. 그보다 뒤로 정해 주세요.");
    for at in ["2040-12-30T20:00", "2040-12-31T09:00"] {
        let (code, body) = reserve(&app, &owner, pid, s[1], at).await;
        assert_eq!((code, body["why"].as_str()), (422, Some("behind")), "{at}");
        assert_eq!(body["error"], "뒤의 3화가 12월 30일(일) 20:00에 예약되어 있어 그때 함께 공개됩니다. 그보다 앞으로 정해 주세요.");
    }
    assert_eq!(reserve(&app, &owner, pid, s[0], "2040-12-29T20:00").await.1["why"], "inside");
    assert_eq!(waiting(&app.pool, pid).await, [(s[2], "2040-12-30T20:00".to_string())]);

    // 제대로 된 순서는 받고, 같은 회차를 다시 걸면 때만 바뀐다.
    assert_eq!(reserve(&app, &owner, pid, s[1], "2040-12-29T20:00").await.0, 200);
    assert_eq!(reserve(&app, &owner, pid, s[3], "2040-12-30T20:00").await.0, 200, "같은 때에 함께 여는 뒤 회차");
    assert_eq!(reserve(&app, &owner, pid, s[2], "2040-12-29T20:01").await.0, 200);
    assert_eq!(waiting(&app.pool, pid).await, [(s[1], "2040-12-29T20:00".to_string()), (s[2], "2040-12-29T20:01".into()), (s[3], "2040-12-30T20:00".into())]);
}

/// 서로 어긋나는 두 예약이 함께 들어와도 하나만 남는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conflicting_requests_at_once_keep_only_one() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    for round in 0..8 {
        let (pid, s) = serial(&app, &owner, Some(0), &["approved"; 2]).await;
        let now = Utc::now();
        let (a, b) = tokio::join!(
            release::schedule(&app.pool, pid, s[0], now + Duration::days(2), now),
            release::schedule(&app.pool, pid, s[1], now + Duration::days(1), now),
        );
        assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|r| r.is_ok()).count(), 1, "{round}");
        assert_eq!(waiting(&app.pool, pid).await.len(), 1);
    }
}

/// 예약·취소·실행과 목차에서 지우기가 겹쳐도 서로 기다리다 멈추지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn releases_and_outline_edits_do_not_deadlock() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let token = app.csrf(&owner.client, "/studio/new").await;
    for round in 0..6 {
        let (pid, s) = serial(&app, &owner, Some(1), &["approved"; 5]).await;
        plan(&app.pool, pid, s[2], ago(1)).await;
        plan(&app.pool, pid, s[3], ago(1)).await;
        let delete = |node: i64| owner.client.post(app.url(&format!("/studio/{pid}/outline/node/{node}/delete"))).form(&[("csrf_token", token.as_str())]).send();
        let now = Utc::now();
        let (run, set, gone, front) = tokio::join!(
            release::run_due(&app.pool),
            release::schedule(&app.pool, pid, s[4], now + Duration::days(1), now),
            delete(s[3]),
            delete(s[0]),
        );
        run.unwrap();
        set.unwrap().unwrap();
        for res in [gone.unwrap(), front.unwrap()] {
            assert!(res.status() == 303 && !common::location(&res).contains("err="), "{round}: {}", common::location(&res));
        }
        // 어느 순서로 끝났든 아직 때가 안 된 마지막 회차는 열리지 않았다.
        assert_ne!(app.get(&format!("/books/{pid}/{}", s[4])).await.status(), 200, "{round}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn releases_belong_to_the_book_and_need_a_token() {
    let Some(app) = desk().await else { return };
    let (owner, other, member) = (writer(&app).await, writer(&app).await, app.register().await);
    let (mine, s) = serial(&app, &owner, Some(0), &["approved"; 2]).await;
    let (second, sibling) = serial(&app, &owner, Some(0), &["approved"]).await;
    let (theirs, foreign) = serial(&app, &other, Some(0), &["approved"; 2]).await;
    let at = "2041-01-01T20:00";
    let chapter: i64 = sqlx::query_scalar("INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1, 9, 0, 'chapter', '장') RETURNING id").bind(mine).fetch_one(&app.pool).await.unwrap();
    for node in [foreign[0], sibling[0], chapter, 999_999_999] {
        let (code, body) = reserve(&app, &owner, mine, node, at).await;
        assert_eq!((code, body["why"].as_str()), (422, Some("node")), "{node}");
    }
    let hers = plan(&app.pool, theirs, foreign[0], Utc::now() + Duration::days(1)).await;
    let next_door = plan(&app.pool, second, sibling[0], Utc::now() + Duration::days(1)).await;
    let own = plan(&app.pool, mine, s[0], Utc::now() + Duration::days(1)).await;
    for id in [hers, next_door, 999_999_999] {
        assert_eq!(send(&app, &owner, mine, &format!("/desk/{mine}/release/{id}/cancel"), &[]).await.0, 409, "남의 예약을 내 책 번호로 취소했다");
    }

    let reads = [format!("/desk/{theirs}/calendar?reserve=1"), format!("/desk/{theirs}/release/affected?public=1")];
    for path in &reads {
        let res = app.cget(&owner.client, path).await;
        assert_eq!((res.status().as_u16(), common::location(&res).as_str()), (303, "/studio"), "{path}");
    }
    let writes = [format!("/desk/{mine}/release"), format!("/desk/{mine}/release/{own}/cancel")];
    let fields = [("node", s[1].to_string()), ("publish_at", at.to_string())];
    for path in &writes {
        assert_eq!(owner.client.post(app.url(path)).form(&fields).send().await.unwrap().status(), 403, "토큰 없이 {path}");
        assert_eq!(app.cget(&owner.client, path).await.status(), 405, "GET 으로 {path}");
        for (client, form, to) in [(&other.client, "/studio/new", "/studio"), (&member.client, "/profile", "/")] {
            let res = app.post_form(client, path, form, &[("node", &fields[0].1), ("publish_at", at)]).await;
            assert_eq!((res.status().as_u16(), common::location(&res).as_str()), (303, to), "{path}");
        }
    }
    for id in [hers, next_door, own] {
        assert_eq!(state(&app.pool, id).await.0, "pending");
    }
    assert_eq!(waiting(&app.pool, mine).await.len(), 1);

    assert_eq!(send(&app, &owner, mine, &writes[1], &[]).await, (200, serde_json::json!({"ok": true, "say": "1화 예약을 취소했습니다."})));
    assert_eq!(state(&app.pool, own).await.0, "canceled");
    assert_eq!(send(&app, &owner, mine, &writes[1], &[]).await.0, 409, "이미 취소한 예약");
    // 취소한 예약은 때가 지나도 실행되지 않는다.
    let _one = site::hook_turn(&app.pool).await;
    sqlx::query("UPDATE studio_releases SET publish_at = now() - interval '1 hour' WHERE id=$1").bind(own).execute(&app.pool).await.unwrap();
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!((state(&app.pool, own).await.0.as_str(), boundary(&app.pool, mine).await), ("canceled", published(0)));
}

/// 예약 패널은 고른 회차와 때로 무슨 일이 일어나는지 먼저 말한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn panel_tells_what_will_happen() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(1), &["approved", "approved", "stale", "approved", ""]).await;
    let panel = |q: String| {
        let (app, owner) = (&app, &owner);
        async move {
            let html = app.cget_text(&owner.client, &format!("/desk/{pid}/calendar?{q}")).await;
            html.split("id=\"dk-rel\"").nth(1).unwrap_or_default().split("</dialog>").next().unwrap().to_string()
        }
    };
    let html = panel("reserve=1".into()).await;
    assert!(html.contains(&format!("<option value=\"{}\" selected>2화", s[1])), "예약하지 않은 첫 회차: {html}");
    assert!(!html.contains(&format!("value=\"{}\"", s[0])), "이미 공개된 회차를 고르게 했다");
    // 기본 시각은 오늘 20시, 그때가 지났으면 다음 정시다 — 20시 뒤에 돌려도 통과해야 한다.
    assert!(html.contains(":00\"") && html.contains("(한국 시간)") && !html.contains("함께 공개"), "{html}");
    let html = panel(format!("reserve=1&node={}&at=2040-12-30T20:00", s[3])).await;
    assert!(html.contains("2~4화가 함께 공개됩니다.") && html.contains("이대로면 예약이 막힙니다.") && html.contains("3화: 재검토"), "{html}");
    let html = panel(format!("reserve=1&node={}&at=2040-12-30T20:00", s[4])).await;
    assert!(html.contains("5화: 아직 글이 없음"));
    let html = panel(format!("reserve=1&node={}&at=2001-01-01T20:00", s[3])).await;
    assert!(html.contains("이미 지난 때입니다") && html.contains("value=\"2001-01-01T20:00\"") && !html.contains("함께 공개"));

    // 앞선 예약이 먼저 여는 회차는 빼고 말한다. 걸어 둔 회차를 고르면 그 예약이 나온다.
    assert_eq!(reserve(&app, &owner, pid, s[1], "2040-12-28T09:30").await.0, 200);
    assert!(panel(format!("reserve=1&node={}&at=2040-12-30T20:00", s[3])).await.contains("3~4화가 함께 공개됩니다."));
    let html = panel(format!("reserve=1&node={}", s[1])).await;
    assert!(html.contains("value=\"2040-12-28T09:30\"") && html.contains("예약 바꾸기") && html.contains("예약 취소"));
    assert!(panel("reserve=1".into()).await.contains(&format!("<option value=\"{}\" selected>3화", s[2])));

    // 스크립트 없이 보낸 폼: 되면 그 달의 일정표로, 안 되면 까닭과 적은 값을 그대로 보인다.
    let form = |at: &'static str| {
        let (app, owner, node) = (&app, &owner, s[3].to_string());
        async move { app.post_form(&owner.client, &format!("/desk/{pid}/release"), &format!("/desk/{pid}"), &[("node", &node), ("publish_at", at)]).await }
    };
    let res = form("2040-12-01T20:00").await;
    assert_eq!(res.status(), 422);
    let html = res.text().await.unwrap();
    assert!(html.contains("앞의 2화가 더 늦은") && html.contains("value=\"2040-12-01T20:00\""));
    let res = form("2041-01-02T20:00").await;
    assert_eq!((res.status().as_u16(), common::location(&res)), (303, format!("/desk/{pid}/calendar?month=2041-01")));
}

/// 일정표와 회차 목록: 공개함·막힘·예약, 막힌 까닭과 지금의 상태.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn calendar_and_list_show_releases() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(1), &["approved", "stale", "approved", "approved", "approved"]).await;
    let put = |node: i64, at: DateTime<Utc>, status: &'static str, reason: &'static str| {
        let pool = app.pool.clone();
        async move { sqlx::query("INSERT INTO studio_releases (project_id, node_id, publish_at, status, reason, done_at) VALUES ($1, $2, $3, $4, $5, $3)").bind(pid).bind(node).bind(at).bind(status).bind(reason).execute(&pool).await.unwrap() }
    };
    put(s[0], site::kst(2024, 2, 1, 20, 0, 0), "done", "").await;
    put(s[1], site::kst(2024, 2, 8, 20, 0, 0), "blocked", "self:stale").await;
    put(s[2], site::kst(2024, 2, 9, 20, 0, 0), "blocked", "2:stale").await;
    put(s[4], site::kst(2024, 2, 10, 20, 0, 0), "canceled", "").await;
    assert_eq!(reserve(&app, &owner, pid, s[3], "2040-12-30T20:00").await.0, 200);
    let calendar = |month: &'static str| {
        let (app, owner) = (&app, &owner);
        async move { app.cget_text(&owner.client, &format!("/desk/{pid}/calendar?month={month}")).await }
    };
    let html = calendar("2024-02").await;
    let cell = |html: &str, day: &str| html.split(&format!("data-day=\"{day}\"")).nth(1).unwrap().split("</td>").next().unwrap().to_string();
    assert!(cell(&html, "2024-02-01").contains("1화 공개함"));
    assert!(cell(&html, "2024-02-08").contains("20:00 2화 막힘"));
    assert!(!cell(&html, "2024-02-10").contains("화"), "취소한 예약이 보인다");
    let notices: Vec<&str> = html.split("class=\"dk-note bad\"").skip(1).map(|n| n.split("</div>").next().unwrap()).collect();
    assert_eq!(notices.len(), 2);
    assert!(notices[1].contains("3화가 2월 9일(금) 20:00에 공개되지 않았습니다.") && notices[1].contains("앞의 2화가 ‘재검토’ 상태여서") && notices[1].contains("지금은 2화가 ‘재검토’ 상태입니다.") && notices[1].contains("저절로 공개되지 않습니다"), "{}", notices[1]);
    assert!(notices[0].contains("이 회차가 ‘재검토’ 상태여서"));
    sqlx::query("UPDATE book_nodes SET status='approved' WHERE id=$1").bind(s[1]).execute(&app.pool).await.unwrap();
    assert!(calendar("2024-02").await.contains("지금은 정리되었습니다."));

    let html = calendar("2040-12").await;
    assert!(cell(&html, "2040-12-30").contains("20:00 2~4화 공개"));
    assert_eq!(html.matches("class=\"dk-note bad\"").count(), 2, "막힌 예약은 어느 달에서도 알린다");
    let ago_link = html.matches("reserve=1&amp;at=").count();
    assert!(ago_link >= 31, "앞날을 눌러 예약한다: {ago_link}");
    assert!(!calendar("2024-02").await.contains("reserve=1&amp;at=2024-02"), "지난 날을 누르게 했다");

    let html = app.cget_text(&owner.client, &format!("/desk/{pid}")).await;
    let shown: Vec<String> = html.split("<li class=\"dk-ep").skip(1).map(|r| r.split("class=\"p").nth(1).unwrap().split('>').nth(1).unwrap().split('<').next().unwrap().replace("&#x2F;", "/")).collect();
    assert_eq!(shown, ["비공개", "12/30 20:00", "예약 막힘", "예약 막힘", "공개 중"]);

    // 다시 예약하거나 직접 공개하면 알림이 사라진다.
    assert_eq!(reserve(&app, &owner, pid, s[2], "2040-12-29T20:00").await.0, 200);
    assert_eq!(calendar("2024-02").await.matches("class=\"dk-note bad\"").count(), 1);
    sqlx::query("UPDATE book_projects SET published_upto=2 WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();
    assert_eq!(calendar("2024-02").await.matches("class=\"dk-note bad\"").count(), 0);
}

/// 발행 화면에서 직접 바꿀 때, 걸어 둔 예약과 부딪치면 먼저 묻는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publish_page_asks_about_waiting_releases() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(1), &["approved"; 4]).await;
    let page = app.cget_text(&owner.client, &format!("/studio/{pid}/publish")).await;
    assert!(page.contains("id=\"dk-pub\"") && page.contains("/desk/publish.js"), "발행 화면에 자리가 없다");
    let ask = |q: &'static str| {
        let (app, owner) = (&app, &owner);
        async move { serde_json::from_str::<Value>(&app.cget_text(&owner.client, &format!("/desk/{pid}/release/affected?{q}")).await).unwrap()["text"].clone() }
    };
    for q in ["public=1&upto=", "public=1&upto=4", "upto=1"] {
        assert_eq!(ask(q).await, Value::Null, "예약이 없는데 묻는다: {q}");
    }
    assert_eq!(reserve(&app, &owner, pid, s[2], "2040-12-30T20:00").await.0, 200);
    for (q, asks) in [("public=1&upto=2", false), ("public=1&upto=3", true), ("public=1&upto=4", true), ("public=1&upto=", true), ("upto=1", true), ("upto=", true)] {
        let text = ask(q).await;
        assert_eq!(text.is_string(), asks, "{q}: {text}");
        assert!(!asks || text.as_str().unwrap().contains("3화(12월 30일(일) 20:00)"), "{text}");
    }
    assert!(ask("public=1&upto=").await.as_str().unwrap().contains("지금 바로 공개") && ask("upto=1").await.as_str().unwrap().contains("다시 공개"));
}

/// 하루 기록이 실패해도 예약은 실행되고, 예약이 막혀 있어도 하루 기록은 적힌다. 오류는 둘 다 알린다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_failing_job_does_not_stop_the_other() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(1), &["approved"; 3]).await;
    // 다른 시험의 예약은 건드리지 않게 조건을 붙인다.
    let fault = |table: &'static str, name: String, only: String| {
        let pool = app.pool.clone();
        async move {
            sqlx::query(&format!("CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION '고장 {table}'; END $$")).execute(&pool).await.unwrap();
            sqlx::query(&format!("CREATE TRIGGER {name} BEFORE UPDATE OR INSERT ON {table} FOR EACH ROW {only} EXECUTE FUNCTION {name}()")).execute(&pool).await.unwrap();
        }
    };
    let id = plan(&app.pool, pid, s[1], ago(1)).await;
    let (a, b) = (format!("studio_fault_a{}", uniq()), format!("studio_fault_b{}", uniq()));
    fault("studio_daily_cursor", a.clone(), String::new()).await;
    let first = StudioSite.minutely(&app.state).await;
    sqlx::query(&format!("DROP FUNCTION {a} CASCADE")).execute(&app.pool).await.unwrap();
    assert!(first.unwrap_err().to_string().contains("고장 studio_daily_cursor"));
    assert_eq!(state(&app.pool, id).await.0, "done", "하루 기록의 실패가 예약을 막았다");

    let id = plan(&app.pool, pid, s[2], ago(1)).await;
    let before = Utc::now();
    fault("studio_releases", b.clone(), format!("WHEN (NEW.id = {id})")).await;
    let second = StudioSite.minutely(&app.state).await;
    sqlx::query(&format!("DROP FUNCTION {b} CASCADE")).execute(&app.pool).await.unwrap();
    assert!(second.unwrap_err().to_string().contains("고장 studio_releases"));
    let counted: DateTime<Utc> = sqlx::query_scalar("SELECT counted_to FROM studio_daily_cursor").fetch_one(&app.pool).await.unwrap();
    assert!(counted >= before - Duration::seconds(1), "예약의 실패가 하루 기록을 막았다");
    assert_eq!(state(&app.pool, id).await.0, "pending");
    release::run_due(&app.pool).await.unwrap();
}

/// 다른 인스턴스가 쥐고 있는 예약은 기다리지 않고 지나간다. 거꾸로, 실행 중인 예약을 바꾸려는 쪽은 책을 잠그기 전에
/// 기다린다 — 책을 먼저 잠그면 실행하는 쪽과 서로 기다리며 멈춘다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_release_holds_up_neither_others_nor_the_book() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(1), &["approved"; 2]).await;
    let (other, theirs) = serial(&app, &owner, Some(1), &["approved"; 2]).await;
    let held = plan(&app.pool, pid, s[1], ago(5)).await;
    let free = plan(&app.pool, other, theirs[1], ago(1)).await;
    let mut running = app.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM studio_releases WHERE id=$1 FOR UPDATE").bind(held).execute(&mut *running).await.unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(5), release::run_due(&app.pool)).await.expect("쥐고 있는 예약을 기다렸다").unwrap();
    assert_eq!((state(&app.pool, held).await.0.as_str(), state(&app.pool, free).await.0.as_str()), ("pending", "done"));

    let pool = app.pool.clone();
    let node = s[1];
    let change = tokio::spawn(async move { release::schedule(&pool, pid, node, Utc::now() + Duration::hours(1), Utc::now()).await });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!change.is_finished(), "실행 중인 예약을 기다리지 않았다");
    sqlx::query("SELECT id FROM book_projects WHERE id=$1 FOR UPDATE NOWAIT").bind(pid).execute(&mut *running).await.expect("책을 먼저 잠갔다");
    running.rollback().await.unwrap();
    assert_eq!(change.await.unwrap().unwrap(), Ok(2));
}

/// 한 번에 실행하는 수에는 끝이 있고, 남은 것은 다음에 한다. 회차나 책을 지우면 예약도 사라진다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tick_is_bounded_and_deleted_books_leave_nothing() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    release::run_due(&app.pool).await.unwrap();
    let owner = writer(&app).await;
    let mut books = vec![];
    for i in 0..23 {
        let (pid, s) = serial(&app, &owner, Some(0), &["approved"]).await;
        plan(&app.pool, pid, s[0], ago(100 - i)).await;
        books.push(pid);
    }
    let left = || async { sqlx::query_scalar::<_, i64>("SELECT count(*) FROM studio_releases WHERE project_id = ANY($1) AND status='pending'").bind(&books).fetch_one(&app.pool).await.unwrap() };
    release::run_due(&app.pool).await.unwrap();
    assert_eq!(left().await, 3);
    assert_eq!(boundary(&app.pool, books[22]).await, published(0), "먼저 정한 것부터 한다");
    release::run_due(&app.pool).await.unwrap();
    assert_eq!(left().await, 0);
    sqlx::query("DELETE FROM book_projects WHERE id = ANY($1)").bind(&books).execute(&app.pool).await.unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM studio_releases WHERE project_id = ANY($1)").bind(&books).fetch_one(&app.pool).await.unwrap();
    assert_eq!(rows, 0);
}

/// 회차를 바꾸는 화면은 제목이 이미 보인다는 것을 말한다 (D-332).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn panel_says_titles_are_already_visible() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, _) = serial(&app, &owner, Some(1), &["approved"; 2]).await;
    let html = app.cget_text(&owner.client, &format!("/desk/{pid}/calendar?reserve=1")).await;
    let panel = html.split("id=\"dk-rel\"").nth(1).unwrap().split("</dialog>").next().unwrap();
    assert!(panel.contains("회차 제목은 지금도 책의 차례에 보입니다."), "{panel}");
    // 비공개인 책은 제목도 보이지 않는다.
    sqlx::query("UPDATE book_projects SET status='drafted' WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();
    assert!(!app.cget_text(&owner.client, &format!("/desk/{pid}/calendar?reserve=1")).await.contains("회차 제목은 지금도"));
}

/// 스크립트 없이 보낸 시각이 글자 수로 자를 수 없는 모양이어도 서버 오류가 나지 않는다 (D-332).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn odd_spaces_in_the_time_do_not_break_the_redirect() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(0), &["approved"; 2]).await;
    // 전각 공백은 세 바이트라 이 글은 16바이트이고, 7번째 바이트가 그 안에 있다.
    let typed = "2032-\u{3000}2-3T4:05";
    assert!(typed.len() == 16 && !typed.is_char_boundary(7));
    for (at, node, month) in [(typed, s[0], "2032-02"), ("2032-03-01T00:00", s[1], "2032-03")] {
        let res = app.post_form(&owner.client, &format!("/desk/{pid}/release"), &format!("/desk/{pid}"), &[("node", &node.to_string()), ("publish_at", at)]).await;
        assert_eq!((res.status().as_u16(), common::location(&res)), (303, format!("/desk/{pid}/calendar?month={month}")), "{at}");
    }
}

/// 완료 보존 초기화로 비공개가 된 책은 예약이 다시 공개하지 않는다 — 걸어 둔 예약을 취소한다 (D-332).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resetting_a_public_book_cancels_its_releases() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let reset = |pid: i64| {
        let (app, owner) = (&app, &owner);
        async move {
            let res = app.post_form(&owner.client, &format!("/studio/{pid}/reset"), &format!("/studio/{pid}"), &[]).await;
            assert_eq!((res.status().as_u16(), common::location(&res)), (303, format!("/studio/{pid}")));
        }
    };
    let tomorrow = || Utc::now() + Duration::days(1);
    let add = |pid: i64, node: i64| release::schedule(&app.pool, pid, node, tomorrow(), Utc::now());

    // 2화는 완성돼 있어 초기화 뒤에도 남는다. 예약이 살아 있으면 비공개로 돌린 책이 그때 다시 열린다.
    let (pid, s) = serial(&app, &owner, Some(1), &["approved", "approved", ""]).await;
    add(pid, s[1]).await.unwrap().unwrap();
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(all_releases(&app.pool, pid).await, [(s[1], "pending".to_string())], "초기화하기 전에 취소했다");
    reset(pid).await;
    assert_eq!(boundary(&app.pool, pid).await.0, "writing");
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(all_releases(&app.pool, pid).await, [(s[1], "canceled".to_string())]);

    // 다음 분이 오기 전에 때가 된 예약도 열지 않는다.
    let (pid, s) = serial(&app, &owner, Some(1), &["approved", "approved", ""]).await;
    add(pid, s[1]).await.unwrap().unwrap();
    reset(pid).await;
    sqlx::query("UPDATE studio_releases SET publish_at = now() WHERE project_id=$1").bind(pid).execute(&app.pool).await.unwrap();
    release::run_due(&app.pool).await.unwrap();
    assert_eq!((all_releases(&app.pool, pid).await, boundary(&app.pool, pid).await), (vec![(s[1], "canceled".to_string())], ("writing".to_string(), Some(1))));

    // 초기화한 뒤에 걸거나 바꾼 예약은 산다 — 비공개 책의 예약은 작가가 정한 대로 책을 연다.
    let (again, a) = serial(&app, &owner, Some(1), &["approved", "approved", ""]).await;
    add(again, a[1]).await.unwrap().unwrap();
    reset(again).await;
    for (pid, node) in [(pid, s[1]), (again, a[1])] {
        add(pid, node).await.unwrap().unwrap();
    }
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!((waiting(&app.pool, pid).await.len(), waiting(&app.pool, again).await.len()), (1, 1));

    // 처음부터 비공개이던 책과, 발행 화면에서 비공개로 바꾼 책(그 화면이 예약이 남는다고 말한다)의 예약은 그대로다.
    let (private, p) = serial(&app, &owner, Some(1), &["approved", "approved", ""]).await;
    sqlx::query("UPDATE book_projects SET status='writing' WHERE id=$1").bind(private).execute(&app.pool).await.unwrap();
    add(private, p[1]).await.unwrap().unwrap();
    reset(private).await;
    let (closed, c) = serial(&app, &owner, Some(1), &["approved", "approved"]).await;
    add(closed, c[1]).await.unwrap().unwrap();
    app.post_form(&owner.client, &format!("/studio/{closed}/publish/reader"), &format!("/studio/{closed}/publish"), &[("upto", "1")]).await;
    assert_eq!(boundary(&app.pool, closed).await.0, "drafted");
    for _ in 0..2 {
        StudioSite.minutely(&app.state).await.unwrap();
    }
    assert_eq!((waiting(&app.pool, private).await.len(), waiting(&app.pool, closed).await.len()), (1, 1));
}
async fn all_releases(pool: &PgPool, pid: i64) -> Vec<(i64, String)> {
    sqlx::query_as("SELECT node_id, status FROM studio_releases WHERE project_id=$1 ORDER BY id").bind(pid).fetch_all(pool).await.unwrap()
}

/// 예약을 실행하는 바로 그때 초기화가 끝나도 책을 다시 열지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reset_that_lands_during_the_run_still_cancels() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let (pid, s) = serial(&app, &owner, Some(1), &["approved", "approved"]).await;
    release::schedule(&app.pool, pid, s[1], Utc::now() + Duration::days(1), Utc::now()).await.unwrap().unwrap();
    sqlx::query("UPDATE studio_releases SET publish_at = now() WHERE project_id=$1").bind(pid).execute(&app.pool).await.unwrap();
    // 초기화가 책 행을 쥔 채 아직 커밋하지 않았다.
    let mut reset = app.pool.begin().await.unwrap();
    let me: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut *reset).await.unwrap();
    sqlx::query("UPDATE book_projects SET status='writing' WHERE id=$1").bind(pid).execute(&mut *reset).await.unwrap();
    let pool = app.pool.clone();
    let run = tokio::spawn(async move { release::run_due(&pool).await });
    let mut waited = false;
    for _ in 0..100 {
        waited = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))").bind(me).fetch_one(&app.pool).await.unwrap();
        if waited {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(waited, "실행이 초기화를 기다리지 않았다");
    reset.commit().await.unwrap();
    run.await.unwrap().unwrap();
    assert_eq!((all_releases(&app.pool, pid).await, boundary(&app.pool, pid).await), (vec![(s[1], "canceled".to_string())], ("writing".to_string(), Some(1))));
}
