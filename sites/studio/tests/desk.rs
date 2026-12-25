//! 작업대 — 회차 상태, 하루 목표와 기록, 일정표 (D-330).

mod site;

use ondol_core::chrono::{DateTime, Utc};
use ondol_core::chrono_tz;
use ondol_core::sqlx::{self, PgPool};
use ondol_core::{serde_json, tokio, SiteHooks};
use site::common::{self, TestApp};
use site::{book, day, desk, kst, revision, section, writer, KST, ROOT};
use studio_site::daily::{self, DayLog};
use studio_site::StudioSite;

async fn logged(pool: &PgPool, pid: i64) -> Vec<(String, i64, i64)> {
    daily::between(pool, pid, day(1990, 1, 1), day(2090, 1, 1)).await.unwrap().into_iter().map(|DayLog { day, human, ai }| (day.to_string(), human, ai)).collect()
}
fn row(d: &str, human: i64, ai: i64) -> (String, i64, i64) {
    (d.to_string(), human, ai)
}

// ── 하루 기록 ──────────────────────────────────────────────────────────────

/// 사람이 확정한 글만 센다. 버전 이력의 사유마다 무엇이 되는지를 표로 고정한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_delta_counts_only_human_edits() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let at = kst(2001, 3, 5, 10, 0, 0);
    let ten = "가".repeat(10);
    // (이름, [(출처, 사유, 글)], 직접, AI)
    type Case<'a> = (&'a str, Vec<(&'a str, &'a str, String)>, i64, i64);
    let n = |c: usize| "가".repeat(c);
    let cases: Vec<Case> = vec![
        ("빈 회차에 처음 씀", vec![("human", "st.rev.edited", ten.clone())], 10, 0),
        ("늘렸다가 줄임", vec![("human", "st.rev.edited", n(10)), ("human", "st.rev.edited", n(4))], 4, 0),
        ("AI 가 쓴 글을 사람이 고침", vec![("ai", "st.rev.written", n(100)), ("human", "st.rev.edited", n(103))], 3, 0),
        ("AI 결과를 넣음", vec![("human", "st.rev.edited", n(10)), ("human", "st.rev.ai_applied", n(25))], 10, 15),
        ("가져온 원고를 고침", vec![("human", "st.rev.imported", n(500)), ("human", "st.rev.edited", n(501))], 1, 0),
        ("되돌린 것은 세지 않고 다음 글의 바탕이 됨", vec![("human", "st.rev.edited", n(10)), ("human", "st.rev.reverted", n(3)), ("human", "st.rev.edited", n(5))], 12, 0),
        ("충돌·늦은 결과·덮이기 전 초안은 본문이 아니었다", vec![
            ("human", "st.rev.edited", n(10)), ("human", "st.rev.conflict", n(900)), ("ai", "st.rev.late", n(800)), ("human", "st.rev.draft", n(700)), ("human", "st.rev.edited", n(12)),
        ], 12, 0),
        // 비우기의 버전은 지워지기 전 글이다 — 비운 뒤에는 0 자에서 시작한다.
        ("비운 뒤 다시 씀", vec![("human", "st.rev.edited", n(10)), ("human", "st.rev.cleared", n(10)), ("human", "st.rev.edited", n(7))], 17, 0),
        ("초기화 뒤 다시 씀", vec![("human", "st.rev.reset_kept", n(40)), ("human", "st.rev.edited", n(6))], 6, 0),
        ("AI 퇴고본을 고침", vec![("ai_review", "묘사를 줄임", n(50)), ("human", "st.rev.edited", n(48))], -2, 0),
        ("공백과 이모지도 한 글자", vec![("human", "st.rev.edited", "가 나\n😀".into())], 5, 0),
    ];
    for (name, revisions, human, ai) in cases {
        let pid = book(&app, &owner, "writing", None).await;
        let node = section(&app.pool, pid, 1, "", "pending").await;
        for (i, (source, reason, content)) in revisions.iter().enumerate() {
            revision(&app.pool, node, at + ondol_core::chrono::Duration::seconds(i as i64), source, reason, content).await;
        }
        daily::recount(&app.pool, KST, pid, day(2001, 3, 5)).await.unwrap();
        assert_eq!(logged(&app.pool, pid).await, [row("2001-03-05", human, ai)], "{name}");
    }

    // 세지 않는 일만 있던 날과 아무 일도 없던 날에는 줄이 생기지 않는다.
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "", "pending").await;
    revision(&app.pool, node, at, "human", "st.rev.imported", &ten).await;
    daily::recount(&app.pool, KST, pid, day(2001, 3, 5)).await.unwrap();
    assert_eq!(logged(&app.pool, pid).await, []);
    // 하루 동안 줄이기만 하면 음수다. 전날의 글이 바탕이 된다.
    revision(&app.pool, node, kst(2001, 3, 6, 9, 0, 0), "human", "st.rev.edited", "가").await;
    daily::recount(&app.pool, KST, pid, day(2001, 3, 6)).await.unwrap();
    assert_eq!(logged(&app.pool, pid).await, [row("2001-03-06", -9, 0)]);
}

/// 하루는 사이트 시간대의 자정에 바뀐다. 서버(UTC)의 날짜가 아니다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn day_boundary_uses_site_timezone() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "", "pending").await;
    revision(&app.pool, node, kst(2024, 2, 28, 23, 59, 59), "human", "st.rev.edited", "가").await;
    revision(&app.pool, node, kst(2024, 2, 29, 0, 0, 0), "human", "st.rev.edited", "가나다").await;
    revision(&app.pool, node, kst(2024, 2, 29, 23, 59, 59), "human", "st.rev.edited", "가나다라마바사").await;
    revision(&app.pool, node, kst(2024, 3, 1, 0, 0, 0), "human", "st.rev.edited", "가나다라마바사아자차카타파하가").await;
    for d in [day(2024, 2, 28), day(2024, 2, 29), day(2024, 3, 1)] {
        daily::recount(&app.pool, KST, pid, d).await.unwrap();
    }
    assert_eq!(logged(&app.pool, pid).await, [row("2024-02-28", 1, 0), row("2024-02-29", 6, 0), row("2024-03-01", 8, 0)]);

    // 같은 버전을 뉴욕의 하루로 세면 서울의 자정 앞뒤가 같은 날이다.
    let there = book(&app, &owner, "writing", None).await;
    sqlx::query("UPDATE book_nodes SET project_id=$1 WHERE id=$2").bind(there).bind(node).execute(&app.pool).await.unwrap();
    daily::recount(&app.pool, chrono_tz::America::New_York, there, day(2024, 2, 28)).await.unwrap();
    assert_eq!(logged(&app.pool, there).await, [row("2024-02-28", 3, 0)]);
}

/// 하루의 시작과 끝 — 서머타임으로 23·25시간인 날, 자정이 없는 날, 자정이 두 번인 날, 월말·연말·윤년.
#[test]
fn day_bounds_follow_the_wall_clock() {
    use chrono_tz::{Africa::Cairo, America::Havana, America::New_York, Asia::Kolkata, Asia::Seoul, UTC};
    for (tz, d, start, hours) in [
        (Seoul, day(2026, 12, 25), "2026-12-24T15:00:00Z", 24),
        (Seoul, day(2024, 2, 29), "2024-02-28T15:00:00Z", 24),
        (Seoul, day(2027, 1, 1), "2026-12-31T15:00:00Z", 24),
        (UTC, day(2026, 12, 31), "2026-12-31T00:00:00Z", 24),
        (Kolkata, day(2026, 3, 1), "2026-02-28T18:30:00Z", 24),
        (New_York, day(2026, 3, 8), "2026-03-08T05:00:00Z", 23),
        (New_York, day(2026, 11, 1), "2026-11-01T04:00:00Z", 25),
        (Cairo, day(2024, 4, 26), "2024-04-25T22:00:00Z", 23),
        (Havana, day(2024, 11, 3), "2024-11-03T04:00:00Z", 25),
    ] {
        let (from, to) = daily::bounds(tz, d);
        assert_eq!(from, start.parse::<DateTime<Utc>>().unwrap(), "{tz} {d}");
        assert_eq!((to - from).num_hours(), hours, "{tz} {d}");
        assert_eq!(daily::bounds(tz, d.succ_opt().unwrap()).0, to, "{tz} {d}: 다음 날과 이어지지 않는다");
        let second = ondol_core::chrono::Duration::seconds(1);
        assert_eq!([from - second, from, to - second, to].map(|t| daily::day_of(tz, t)), [d.pred_opt().unwrap(), d, d, d.succ_opt().unwrap()], "{tz} {d}");
    }
}

/// 분 단위 훅은 방금 생긴 버전의 날만 다시 센다. 두 번 돌아도 같고, 지난 날의 기록은 그대로다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closed_day_is_not_recomputed() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "", "pending").await;
    revision(&app.pool, node, kst(2002, 5, 31, 23, 59, 30), "human", "st.rev.edited", "가나다라").await;

    let recount_recent = |now: DateTime<Utc>| daily::recount_between(&app.pool, KST, now - ondol_core::chrono::Duration::minutes(3), now);
    // 자정이 지난 뒤 처음 도는 때에도 전날의 마지막 글을 놓치지 않는다. 다시 돌아도 같다.
    for _ in 0..2 {
        recount_recent(kst(2002, 6, 1, 0, 0, 40)).await.unwrap();
        assert_eq!(logged(&app.pool, pid).await, [row("2002-05-31", 4, 0)]);
    }
    // 두 인스턴스가 함께 돌아도 같다.
    let now = kst(2002, 6, 1, 0, 1, 0);
    let (a, b) = tokio::join!(recount_recent(now), recount_recent(now));
    a.and(b).unwrap();
    assert_eq!(logged(&app.pool, pid).await, [row("2002-05-31", 4, 0)]);

    // 초기화가 버전을 지워도 지난 날은 남는다. 오늘 것만 다시 센다.
    sqlx::query("DELETE FROM book_node_revisions WHERE node_id=$1").bind(node).execute(&app.pool).await.unwrap();
    revision(&app.pool, node, kst(2002, 6, 1, 9, 0, 0), "human", "st.rev.edited", "가").await;
    recount_recent(kst(2002, 6, 1, 9, 0, 30)).await.unwrap();
    assert_eq!(logged(&app.pool, pid).await, [row("2002-05-31", 4, 0), row("2002-06-01", 1, 0)]);

    // 오늘의 버전이 사라졌으면 오늘은 0 으로 고친다.
    sqlx::query("DELETE FROM book_node_revisions WHERE node_id=$1").bind(node).execute(&app.pool).await.unwrap();
    daily::recount(&app.pool, KST, pid, day(2002, 6, 1)).await.unwrap();
    assert_eq!(logged(&app.pool, pid).await, [row("2002-05-31", 4, 0), row("2002-06-01", 0, 0)]);
}

/// 서버가 멈춘 동안 확정된 글도 다시 뜨면 센다. 그 앞의 지난 날은 다시 세지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn writing_during_downtime_is_counted_when_the_hook_returns() {
    let Some(app) = desk().await else { return };
    let _one = site::hook_turn(&app.pool).await;
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "", "pending").await;
    let ago = |hours: i64| Utc::now() - ondol_core::chrono::Duration::hours(hours);
    let on = |at| daily::day_of(KST, at).to_string();
    let counted_to = || async { sqlx::query_scalar::<_, DateTime<Utc>>("SELECT counted_to FROM studio_daily_cursor").fetch_one(&app.pool).await.unwrap() };

    StudioSite.minutely(&app.state).await.unwrap();
    assert!((Utc::now() - counted_to().await).num_seconds() < 60, "센 곳까지를 적지 않았다");
    // 80 시간 전에 멈췄다: 50 시간 전의 글은 멈춘 동안, 100 시간 전의 글은 그 전의 것이다.
    sqlx::query("UPDATE studio_daily_cursor SET counted_to=$1").bind(ago(80)).execute(&app.pool).await.unwrap();
    revision(&app.pool, node, ago(100), "human", "st.rev.edited", "가").await;
    revision(&app.pool, node, ago(50), "human", "st.rev.edited", "가나다라").await;
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(logged(&app.pool, pid).await, [row(&on(ago(50)), 3, 0)]);

    // 따라잡은 뒤에는 지난 날을 다시 보지 않는다 — 버전이 지워져도 기록은 남는다.
    sqlx::query("DELETE FROM book_node_revisions WHERE node_id=$1").bind(node).execute(&app.pool).await.unwrap();
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(logged(&app.pool, pid).await, [row(&on(ago(50)), 3, 0)]);

    // 처음 까는 서버는 어제부터 센다.
    let new = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, new, 1, "", "pending").await;
    revision(&app.pool, node, ago(24), "human", "st.rev.edited", "가나").await;
    sqlx::query("DELETE FROM studio_daily_cursor").execute(&app.pool).await.unwrap();
    StudioSite.minutely(&app.state).await.unwrap();
    assert_eq!(logged(&app.pool, new).await, [row(&on(ago(24)), 2, 0)]);
}

/// 코어가 실제로 남기는 버전으로 센다 — 사유 이름이 코어에서 바뀌면 여기서 드러난다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_edits_reach_the_page() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "", "pending").await;
    let edit = format!("/studio/{pid}/node/{node}/edit");
    let page = format!("/desk/{pid}");
    let html = app.cget_text(&owner.client, &page).await;
    assert!(html.contains("오늘 0자 썼습니다"), "{html}");
    for (content, base, origin) in [("가나다라마", "0", ""), ("가나다라마바사", "1", "ai")] {
        let res = app.post_form(&owner.client, &edit, "/studio/new", &[("content", content), ("base_version", base), ("origin", origin)]).await;
        assert!(res.status().is_success() || res.status().is_redirection(), "{}", res.status());
    }
    // 훅을 기다리지 않아도 화면을 열면 지금까지의 글이 보인다.
    let html = app.cget_text(&owner.client, &page).await;
    assert!(html.contains("오늘 5자 썼습니다"), "직접 쓴 글");
    assert!(html.contains("AI 글을 넣어 늘어난 2자"), "AI 글은 따로");
    // 사이트의 훅도 같은 값을 적는다.
    let _one = site::hook_turn(&app.pool).await;
    sqlx::query("DELETE FROM studio_daily_log WHERE project_id=$1").bind(pid).execute(&app.pool).await.unwrap();
    StudioSite.minutely(&app.state).await.unwrap();
    let today = daily::day_of(KST, Utc::now()).to_string();
    assert_eq!(logged(&app.pool, pid).await, [row(&today, 5, 2)]);
}

// ── 회차 상태 ──────────────────────────────────────────────────────────────

const STAGES: [&str; 4] = ["idea", "draft", "revise", "done"];

async fn stored(pool: &PgPool, node: i64) -> Option<String> {
    sqlx::query_scalar("SELECT stage FROM studio_section_stage WHERE node_id=$1").bind(node).fetch_optional(pool).await.unwrap()
}

/// 상태 전이표 — 표시일 뿐이라 어느 상태에서든 어느 상태로든 간다. 코어의 절은 그대로다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_stage_can_follow_every_stage_and_core_does_not_move() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "published", None).await;
    let node = section(&app.pool, pid, 1, "본문", "drafted").await;
    let url = format!("/desk/{pid}/section/{node}/stage");
    let page = format!("/desk/{pid}");
    let core = || async {
        sqlx::query_as::<_, (String, String, i64, DateTime<Utc>)>("SELECT status, content, content_version, updated_at FROM book_nodes WHERE id=$1").bind(node).fetch_one(&app.pool).await.unwrap()
    };
    let before = core().await;
    let read = app.get_text(&format!("/books/{pid}")).await;

    for from in STAGES {
        for to in STAGES {
            for stage in [from, to] {
                assert_eq!(app.post_form(&owner.client, &url, &page, &[("stage", stage)]).await.status(), 303, "{from} → {to}");
            }
            assert_eq!(stored(&app.pool, node).await.as_deref(), Some(to), "{from} → {to}");
        }
    }
    for bad in ["", "DONE", "approved", "done "] {
        assert_eq!(app.post_form(&owner.client, &url, &page, &[("stage", bad)]).await.status(), 400, "{bad:?}");
    }
    assert_eq!(app.post_form(&owner.client, &url, &page, &[]).await.status(), 400, "상태가 빠진 요청");
    assert_eq!(stored(&app.pool, node).await.as_deref(), Some("done"), "거절한 값이 저장됐다");

    assert_eq!(core().await, before, "작가의 표시가 코어의 절을 바꿨다");
    app.post_form(&owner.client, &url, &page, &[("stage", "idea")]).await;
    let titles = |html: &str| html.matches("회차 1").count();
    assert_eq!(titles(&app.get_text(&format!("/books/{pid}")).await), titles(&read), "작가의 표시가 독자 화면을 바꿨다");
}

/// 추출기는 책까지만 본다. 회차 번호는 이 책의 회차인지 다시 확인한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stage_of_another_project_is_refused() {
    let Some(app) = desk().await else { return };
    let (owner, other) = (writer(&app).await, writer(&app).await);
    let (mine, second, theirs) = (book(&app, &owner, "writing", None).await, book(&app, &owner, "writing", None).await, book(&app, &other, "writing", None).await);
    let sibling = section(&app.pool, second, 1, "글", "drafted").await;
    let foreign = section(&app.pool, theirs, 1, "글", "drafted").await;
    let chapter: i64 = sqlx::query_scalar("INSERT INTO book_nodes (project_id, order_index, depth, kind, title) VALUES ($1, 1, 0, 'chapter', '장') RETURNING id").bind(mine).fetch_one(&app.pool).await.unwrap();
    let own = section(&app.pool, mine, 2, "글", "drafted").await;
    let page = format!("/desk/{mine}");
    let post = |path: String| {
        let (app, owner, page) = (&app, &owner, &page);
        async move { app.post_form(&owner.client, &path, page, &[("stage", "done")]).await.status().as_u16() }
    };
    assert_eq!(post(format!("/desk/{mine}/section/{foreign}/stage")).await, 404, "내 책 번호에 남의 회차를 붙였다");
    assert_eq!(post(format!("/desk/{mine}/section/{sibling}/stage")).await, 404, "내 다른 책의 회차");
    assert_eq!(post(format!("/desk/{mine}/section/{chapter}/stage")).await, 404, "회차가 아닌 장");
    assert_eq!(post(format!("/desk/{mine}/section/999999999/stage")).await, 404, "없는 회차");
    assert_eq!(post(format!("/desk/{theirs}/section/{foreign}/stage")).await, 303, "남의 책은 추출기가 돌려보낸다");
    for node in [foreign, sibling, chapter] {
        assert_eq!(stored(&app.pool, node).await, None);
    }
    assert_eq!(post(format!("/desk/{mine}/section/{own}/stage")).await, 303);
    assert_eq!(stored(&app.pool, own).await.as_deref(), Some("done"));
}

/// 화면과 저장 모두 책의 주인만, 저장은 토큰이 있는 POST 만 받는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desk_is_for_the_owner_and_writes_need_a_token() {
    let Some(app) = desk().await else { return };
    let (owner, other, member, admin) = (writer(&app).await, writer(&app).await, app.register().await, app.register_admin().await);
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "글", "drafted").await;
    let gets = [format!("/desk/{pid}"), format!("/desk/{pid}/calendar")];
    let posts = [(format!("/desk/{pid}/section/{node}/stage"), "stage", "done"), (format!("/desk/{pid}/goal"), "chars", "1500")];
    let anonymous = common::new_client();
    for (who, client, to, form) in [("남", &other.client, "/studio", "/studio/new"), ("권한 없는 회원", &member.client, "/", "/profile"), ("비로그인", &anonymous, "/", "/login")] {
        for path in &gets {
            let res = app.cget(client, path).await;
            assert_eq!((res.status().as_u16(), common::location(&res).as_str()), (303, to), "{who} {path}");
        }
        for (path, key, value) in &posts {
            let res = app.post_form(client, path, form, &[(key, value)]).await;
            assert_eq!((res.status().as_u16(), common::location(&res).as_str()), (303, to), "{who} {path}");
        }
    }
    for (path, key, value) in &posts {
        assert_eq!(owner.client.post(app.url(path)).form(&[(key, value)]).send().await.unwrap().status(), 403, "토큰 없이 {path}");
        assert_eq!(app.cget(&owner.client, path).await.status(), 405, "GET 으로 저장 {path}");
    }
    assert_eq!(stored(&app.pool, node).await, None, "막힌 요청이 저장했다");
    let goals: i64 = sqlx::query_scalar("SELECT count(*) FROM studio_goals g JOIN users u ON u.id=g.user_id WHERE u.username = ANY($1)")
        .bind([&owner, &other, &member].map(|u| u.username.clone()).to_vec())
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(goals, 0);
    for client in [&owner.client, &admin.client] {
        for path in &gets {
            assert_eq!(app.cget(client, path).await.status(), 200, "{path}");
        }
    }
}

// ── 화면 ──────────────────────────────────────────────────────────────────

/// 회차 목록: 최신이 위, 정하지 않은 상태는 글이 있으면 초고·없으면 구상, 공개는 독자 화면과 같은 판정.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn episode_list_shows_stage_and_what_readers_see() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "published", Some(3)).await;
    let mut ids = vec![];
    for (i, (content, status)) in [("하나", "approved"), ("둘둘둘", "drafted"), ("셋", "stale"), ("넷", "drafted"), ("", "pending")].into_iter().enumerate() {
        ids.push(section(&app.pool, pid, i as i64 + 1, content, status).await);
    }
    let page = format!("/desk/{pid}");
    let html = app.cget_text(&owner.client, &page).await;
    let rows: Vec<&str> = html.split("<li class=\"dk-ep").skip(1).map(|r| r.split("</li>").next().unwrap()).collect();
    assert_eq!(rows.len(), 5);
    let of = |n: usize| rows[5 - n];
    for (n, chosen, public, chars) in [(1, "draft", true, "2자"), (2, "draft", true, "3자"), (3, "draft", false, "1자"), (4, "draft", false, "1자"), (5, "idea", false, "없음")] {
        let r = of(n);
        assert!(r.contains(&format!("aria-label=\"{n}화 상태\"")), "{n}화가 제자리에 없다: {r}");
        assert!(r.contains(&format!("<option value=\"{chosen}\" selected>")), "{n}화의 기본 상태");
        assert_eq!(r.contains("공개 중"), public, "{n}화 공개");
        assert!(r.contains(chars), "{n}화 글자 수");
    }
    assert!(of(3).contains("재검토") && !of(2).contains("재검토"));
    assert!(html.contains(&format!("href=\"/studio/{pid}/node/{}\"", ids[4])) && html.contains("5화 이어 쓰기"), "글이 없는 첫 회차로 간다");

    // 초안을 남긴 회차가 있으면 거기서 이어 쓴다.
    sqlx::query("INSERT INTO book_node_drafts (node_id, content, base_version) VALUES ($1, '쓰던 글', 0)").bind(ids[1]).execute(&app.pool).await.unwrap();
    assert!(app.cget_text(&owner.client, &page).await.contains("2화 이어 쓰기"));

    // 발행하지 않은 책은 아무것도 공개되지 않았다.
    let hidden = book(&app, &owner, "writing", None).await;
    section(&app.pool, hidden, 1, "글", "approved").await;
    let html = app.cget_text(&owner.client, &format!("/desk/{hidden}")).await;
    let row = html.split("<li class=\"dk-ep").nth(1).unwrap().split("</li>").next().unwrap();
    assert!(row.contains("비공개") && !row.contains("공개 중"));
    // 회차가 없는 책.
    let empty = book(&app, &owner, "planning", None).await;
    let html = app.cget_text(&owner.client, &format!("/desk/{empty}")).await;
    assert!(html.contains("아직 회차가 없습니다") && !html.contains("이어 쓰기"));
}

/// 목표는 사람마다 하나다. 남은 글자 수는 직접 쓴 글로만 셈한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn goal_is_saved_per_writer_and_counts_human_text() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "", "pending").await;
    let (page, url) = (format!("/desk/{pid}"), format!("/desk/{pid}/goal"));
    let save = |v: &'static str| {
        let (app, owner, url, page) = (&app, &owner, &url, &page);
        async move { app.post_form(&owner.client, url, page, &[("chars", v)]).await.status().as_u16() }
    };
    assert!(app.cget_text(&owner.client, &page).await.contains("하루 목표 정하기"));
    for bad in ["", "0", "-1", "1.5", "만", "1000001", "99999999999999999999"] {
        assert_eq!(save(bad).await, 400, "{bad:?}");
    }
    let goals = || async { sqlx::query_scalar::<_, i64>("SELECT daily_chars FROM studio_goals WHERE user_id=$1").bind(app.user_id(&owner.username).await).fetch_all(&app.pool).await.unwrap() };
    assert_eq!(goals().await, [0i64; 0]);
    for ok in ["1", "1000000", "2000"] {
        assert_eq!(save(ok).await, 303, "{ok}");
    }
    assert_eq!(goals().await, [2000]);

    let now = Utc::now();
    revision(&app.pool, node, now, "human", "st.rev.edited", &"가".repeat(1999)).await;
    revision(&app.pool, node, now, "human", "st.rev.ai_applied", &"가".repeat(2999)).await;
    let html = app.cget_text(&owner.client, &page).await;
    assert!(html.contains("aria-valuenow=\"99\"") && html.contains("aria-valuetext=\"1,999자, 목표의 99%\""), "채우지 않았는데 100% 로 보인다");
    assert!(html.contains("목표까지 1자 남았습니다") && html.contains("AI 글을 넣어 늘어난 1,000자"), "AI 글이 목표에 섞였다");
    revision(&app.pool, node, now, "human", "st.rev.edited", &"가".repeat(3000)).await;
    let html = app.cget_text(&owner.client, &page).await;
    assert!(html.contains("aria-valuenow=\"100\"") && html.contains("오늘 목표를 채웠습니다"));
    // 줄인 날.
    revision(&app.pool, node, now, "human", "st.rev.edited", "가").await;
    let html = app.cget_text(&owner.client, &page).await;
    assert!(html.contains("오늘 999자 줄었습니다") && html.contains("aria-valuenow=\"0\"") && html.contains("목표까지 2,999자"), "음수");
    // AI 가 준 짧은 글로 바꿔 줄었으면 "늘어난 −4자"가 아니라 줄었다고 말한다.
    revision(&app.pool, node, now, "human", "st.rev.edited", &"가".repeat(2000)).await;
    revision(&app.pool, node, now, "human", "st.rev.ai_applied", "가").await;
    let html = app.cget_text(&owner.client, &page).await;
    assert!(html.contains("AI 글을 넣어 줄어든 999자") && !html.contains("늘어난 −"), "AI 글로 줄인 날");
}

/// 화면이 부르는 저장은 이동 대신 JSON 으로 답한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetch_gets_json() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "", "pending").await;
    let token = app.csrf(&owner.client, &format!("/desk/{pid}")).await;
    for (path, key, value) in [(format!("/desk/{pid}/section/{node}/stage"), "stage", "revise"), (format!("/desk/{pid}/goal"), "chars", "10")] {
        let res = owner.client.post(app.url(&path)).header("x-requested-with", "fetch").form(&[("csrf_token", token.as_str()), (key, value)]).send().await.unwrap();
        assert_eq!(res.status(), 200);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&res.text().await.unwrap()).unwrap(), serde_json::json!({"ok": true}));
    }
}

/// 지난 이레: 어제부터 이레 전까지. 적힌 것이 없는 날은 0, 오늘과 여드레 전은 나오지 않는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn week_shows_the_seven_days_before_today() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let today = daily::day_of(KST, Utc::now());
    for (ago, human, ai) in [(0, 7777, 0), (1, 2000, 500), (3, -340, 0), (7, 1000, 0), (8, 8888, 0)] {
        sqlx::query("INSERT INTO studio_daily_log (project_id, day, human_chars, ai_applied_chars) VALUES ($1, $2, $3, $4)")
            .bind(pid)
            .bind(today - ondol_core::chrono::Duration::days(ago))
            .bind(human as i64)
            .bind(ai as i64)
            .execute(&app.pool)
            .await
            .unwrap();
    }
    let html = app.cget_text(&owner.client, &format!("/desk/{pid}")).await;
    let table = html.split("<table class=\"dk-log\">").nth(1).unwrap().split("</table>").next().unwrap();
    let rows: Vec<&str> = table.split("<tr>").skip(2).collect();
    assert_eq!(rows.len(), 7);
    assert!(rows[0].contains("2,000자") && rows[0].contains("width:100%") && rows[0].contains("500자") && rows[0].contains("width:25%"), "{}", rows[0]);
    assert!(rows[1].contains(">0자"));
    assert!(rows[2].contains("−340자") && rows[2].contains("width:0%"));
    assert!(rows[6].contains("1,000자") && rows[6].contains("width:50%"));
    assert!(!table.contains("7,777") && !table.contains("8,888"));
}

/// 일정표: 그 달의 날짜와 기록, 공개 범위. 이상한 달은 이번 달로 연다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn calendar_lays_out_the_month() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "published", Some(1)).await;
    let node = section(&app.pool, pid, 1, "글", "approved").await;
    section(&app.pool, pid, 2, "글", "approved").await;
    revision(&app.pool, node, kst(2024, 2, 29, 23, 0, 0), "human", "st.rev.edited", &"가".repeat(1234)).await;
    daily::recount(&app.pool, KST, pid, day(2024, 2, 29)).await.unwrap();
    let open = |q: &str| {
        let (app, owner, url) = (&app, &owner, format!("/desk/{pid}/calendar{q}"));
        async move { app.cget_text(&owner.client, &url).await }
    };
    let html = open("?month=2024-02").await;
    assert!(html.contains("2024년 2월") && html.contains("지금 독자는 1화까지"));
    assert_eq!(html.matches("data-day=\"2024-02-").count(), 29, "윤년");
    assert!(html.contains("month=2024-01") && html.contains("month=2024-03"));
    // 2024-02-01 은 목요일 — 앞에 빈칸 넷.
    let first = html.split("<tbody>").nth(1).unwrap().split("data-day").next().unwrap().matches("<td></td>").count();
    assert_eq!(first, 4);
    assert!(html.split("data-day=\"2024-02-29\"").nth(1).unwrap().split("</td>").next().unwrap().contains("1,234자"));
    let html = open("?month=2024-12").await;
    assert!(html.contains("month=2025-01") && html.contains("이달에는 기록이 없습니다"), "빈 달");

    let now = daily::day_of(KST, Utc::now());
    let title = format!("{}년 {}월", ondol_core::chrono::Datelike::year(&now), ondol_core::chrono::Datelike::month(&now));
    for odd in ["", "?month=", "?month=2024-13", "?month=x", "?month=99999-01", "?month=-1-01", "?month=2024-1-1"] {
        let html = open(odd).await;
        assert!(html.contains(&title), "{odd}");
    }
}

/// 작품 메뉴와 집필 화면에 "작업대"가 나온다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn menu_leads_to_the_desk() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "글", "drafted").await;
    for path in [format!("/studio/{pid}"), format!("/studio/{pid}/node/{node}"), format!("/desk/{pid}"), format!("/desk/{pid}/calendar")] {
        let html = app.cget_text(&owner.client, &path).await;
        let link = html.split(&format!("href=\"/desk/{pid}\"")).nth(1).unwrap_or_else(|| panic!("{path} 에 작업대가 없다")).split("</a>").next().unwrap();
        assert!(link.contains("작업대"), "{path}");
    }
}

// ── 설치 ──────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn init_db_is_idempotent() {
    let Some(app) = desk().await else { return };
    let owner = writer(&app).await;
    let pid = book(&app, &owner, "writing", None).await;
    let node = section(&app.pool, pid, 1, "글", "drafted").await;
    app.post_form(&owner.client, &format!("/desk/{pid}/section/{node}/stage"), &format!("/desk/{pid}"), &[("stage", "revise")]).await;
    studio_site::create_tables(&app.state.db).await.unwrap();
    assert_eq!(stored(&app.pool, node).await.as_deref(), Some("revise"), "다시 기동하면 표시가 사라진다");
    // 책을 지우면 사이트의 기록도 함께 사라진다 — 지우기를 막지 않는다.
    revision(&app.pool, node, Utc::now(), "human", "st.rev.edited", "글글").await;
    daily::recount(&app.pool, KST, pid, daily::day_of(KST, Utc::now())).await.unwrap();
    sqlx::query("DELETE FROM book_projects WHERE id=$1").bind(pid).execute(&app.pool).await.unwrap();
    assert_eq!((stored(&app.pool, node).await, logged(&app.pool, pid).await.len()), (None, 0));
}

/// 화면과 문구의 폴더를 주지 않았으면 기동할 때 무엇이 빠졌는지 말한다.
#[test]
fn missing_overlay_settings_are_named() {
    let of = |templates: Option<String>, words: Option<String>| studio_site::missing_overlays(|k| match k { "SITE_TEMPLATE_DIR" => templates.clone(), "SITE_I18N_DIR" => words.clone(), _ => None });
    let good = |d: &str| Some(format!("{ROOT}/{d}"));
    assert_eq!(of(good("templates"), good("i18n")), [""; 0]);
    assert_eq!(of(None, good("i18n")), ["SITE_TEMPLATE_DIR"]);
    assert_eq!(of(good("templates"), None), ["SITE_I18N_DIR"]);
    assert_eq!(of(Some(String::new()), good("없는폴더")), ["SITE_TEMPLATE_DIR", "SITE_I18N_DIR"]);
}

/// 다른 사이트에는 작업대가 없다.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_sites_have_no_desk() {
    let Some(app) = TestApp::spawn().await else { return };
    let admin = app.register_admin().await;
    let pid = book(&app, &admin, "writing", None).await;
    for path in [format!("/desk/{pid}"), format!("/desk/{pid}/calendar")] {
        assert_eq!(app.cget(&admin.client, &path).await.status(), 404, "{path}");
    }
}

/// 세 언어의 문구가 같은 열쇠와 같은 자리표시를 갖고, 화면이 쓰는 열쇠가 모두 있다.
#[test]
fn wording_exists_in_three_languages() {
    let read = |lang: &str| -> std::collections::BTreeMap<String, String> { serde_json::from_str(&std::fs::read_to_string(format!("{ROOT}/i18n/{lang}.json")).unwrap()).unwrap() };
    let holes = |s: &str| {
        let mut v: Vec<String> = s.split('{').skip(1).map(|x| x.split('}').next().unwrap().to_string()).collect();
        v.sort();
        v
    };
    let ko = read("ko");
    for lang in ["en", "ja"] {
        let other = read(lang);
        assert_eq!(ko.keys().collect::<Vec<_>>(), other.keys().collect::<Vec<_>>(), "{lang}");
        for (k, v) in &ko {
            assert_eq!(holes(v), holes(&other[k]), "{lang} {k}");
        }
    }
    let mut used = std::collections::BTreeSet::new();
    let mut scan = |text: String| {
        for part in text.split("\"dk.").skip(1) {
            used.insert(format!("dk.{}", part.split('"').next().unwrap()));
        }
    };
    for dir in ["templates/desk", "templates/studio", "src"] {
        for file in std::fs::read_dir(format!("{ROOT}/{dir}")).unwrap() {
            scan(std::fs::read_to_string(file.unwrap().path()).unwrap());
        }
    }
    for k in used.iter().filter(|k| !k.ends_with('.')) {
        assert!(ko.contains_key(k), "{k} 문구가 없다");
    }
    assert!(used.len() > 90);
}
