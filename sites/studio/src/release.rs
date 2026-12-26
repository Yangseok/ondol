//! 예약 공개 (D-331) — 회차 하나를 정한 때에 독자에게 연다.
//!
//! 지키는 것: 정한 때 전에는 본문이 어디에서도 보이지 않는다(I1) — 제목은 차례와 공개 API 에 보인다. 예약 하나는 한 번만 실행된다(I2). 공개 범위를 줄이지
//! 않는다(I3). 그때 공개할 수 없으면 까닭을 남기고 끝낸다 — 나중에 저절로 열리지 않는다(I4). 예약은 회차를
//! 가리키고, 몇 번째인지는 실행할 때 다시 센다(I5).
//!
//! 코어의 공개 범위는 앞에서부터 센 회차 수다. 그래서 뒤 회차를 열면 사이의 회차도 함께 열린다.

use ondol_core::anyhow;
use ondol_core::book::{is_publishable_status, readable_for_viewer, ReaderSection};
use ondol_core::chrono::{DateTime, Utc};
use ondol_core::sqlx::{self, PgConnection, PgPool};

/// 한 번 도는 데 실행하는 예약의 상한. 남은 것은 다음 분에 한다.
const PER_TICK: usize = 20;

/// 책의 공개 범위에 드는 회차 수. `None` 은 제한 없음(완성한 회차를 모두 바로 공개).
pub fn covered(status: &str, upto: Option<i64>) -> Option<i64> {
    if status == "published" {
        upto.map(|n| n.max(0))
    } else {
        Some(0)
    }
}

/// 대기 중인 예약 — (회차, 공개할 때).
pub type Pending = (i64, DateTime<Utc>);

/// 예약을 받지 않는 까닭. 수는 회차 번호다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 이 책의 회차가 아니다.
    Unknown,
    /// 제한 없이 공개하는 책 — 완성하는 대로 보이므로 예약이 뜻을 갖지 못한다.
    Unlimited,
    /// 이미 공개 범위 안이다.
    Inside,
    Past,
    /// 앞 회차가 더 늦은 때에 예약되어 있다.
    AheadLater(i64, DateTime<Utc>),
    /// 뒤 회차가 같거나 이른 때에 예약되어 있어 그때 함께 열린다.
    BehindSooner(i64, DateTime<Utc>),
}

/// 회차 번호(1부터).
fn number(order: &[i64], node: i64) -> Option<i64> {
    order.iter().position(|id| *id == node).map(|i| i as i64 + 1)
}

/// 이 예약을 받아도 되는가. 되면 회차 번호를 준다. `pending` 에 같은 회차의 예약이 있으면 바꾸는 것으로 본다.
pub fn check(order: &[i64], covered: Option<i64>, pending: &[Pending], node: i64, at: DateTime<Utc>, now: DateTime<Utc>) -> Result<i64, Refusal> {
    let no = number(order, node).ok_or(Refusal::Unknown)?;
    match covered {
        None => return Err(Refusal::Unlimited),
        Some(end) if no <= end => return Err(Refusal::Inside),
        Some(_) => {}
    }
    if at <= now {
        return Err(Refusal::Past);
    }
    let others = || pending.iter().filter(|(id, _)| *id != node).filter_map(|(id, t)| number(order, *id).map(|n| (n, *t)));
    if let Some((n, t)) = others().filter(|(n, t)| *n < no && *t > at).max_by_key(|(_, t)| *t) {
        return Err(Refusal::AheadLater(n, t));
    }
    if let Some((n, t)) = others().filter(|(n, t)| *n > no && *t <= at).min_by_key(|(_, t)| *t) {
        return Err(Refusal::BehindSooner(n, t));
    }
    Ok(no)
}

/// `no` 화의 예약이 실행될 때 함께 열리는 첫 회차. 앞선 예약이 먼저 여는 회차는 뺀다.
pub fn opens_from(order: &[i64], covered: i64, pending: &[Pending], no: i64, at: DateTime<Utc>) -> i64 {
    pending.iter().filter(|(_, t)| *t <= at).filter_map(|(id, _)| number(order, *id)).filter(|n| *n < no).fold(covered, i64::max) + 1
}

/// `no` 화까지 가운데 독자에게 보일 수 없는 회차와 그 까닭 — 절의 상태, 글이 없으면 `empty`.
pub fn not_ready(sections: &[ReaderSection], no: i64) -> Vec<(i64, &str)> {
    (1..)
        .zip(sections)
        .take_while(|(n, _)| *n <= no)
        .filter(|(_, s)| !(s.has_body && is_publishable_status(&s.status)))
        .map(|(n, s)| (n, if s.has_body || s.status == "generating" { s.status.as_str() } else { "empty" }))
        .collect()
}

/// 실행할 때의 판정.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 새 공개 범위. `None` 은 제한 없이 공개 중이라 바꿀 것이 없다는 뜻이다.
    Open(Option<i64>),
    /// 까닭: `앞 회차 번호:상태`, `self:상태`(이 회차), `앞 회차 번호:order`(그 회차의 예약이 아직 남았다).
    Blocked(String),
}

/// 지금 이 회차를 열 수 있는가. `later` 는 아직 때가 되지 않은 다른 예약의 회차들이다.
pub fn judge(sections: &[ReaderSection], status: &str, upto: Option<i64>, later: &[i64], node: i64) -> Verdict {
    let order: Vec<i64> = sections.iter().map(|s| s.id).collect();
    let Some(no) = number(&order, node) else { return Verdict::Blocked("self:gone".into()) };
    let now = covered(status, upto);
    // 목차를 바꿔 순서가 뒤집혔으면, 이 회차를 여는 것이 앞 회차를 정한 때보다 먼저 연다.
    if let Some(end) = now {
        if let Some(n) = later.iter().filter_map(|id| number(&order, *id)).filter(|n| *n > end && *n < no).min() {
            return Verdict::Blocked(format!("{n}:order"));
        }
    }
    if !readable_for_viewer(sections, false, None).contains(&node) {
        let (n, why) = not_ready(sections, no).into_iter().next().unwrap_or((no, "empty"));
        return Verdict::Blocked(if n == no { format!("self:{why}") } else { format!("{n}:{why}") });
    }
    // 비공개인 책에 남아 있는 옛 범위는 쓰지 않는다 — 예약한 것보다 넓게 열린다.
    Verdict::Open(now.map(|end| end.max(no)))
}

/// 책의 회차, 독자 화면과 같은 순서로.
async fn reader_sections(conn: &mut PgConnection, project_id: i64) -> sqlx::Result<Vec<ReaderSection>> {
    let rows: Vec<(i64, bool, String)> = sqlx::query_as(
        "SELECT id, content <> '', status FROM book_nodes WHERE project_id = $1 AND kind = 'section' ORDER BY order_index, id",
    )
    .bind(project_id)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|(id, has_body, status)| ReaderSection { id, has_body, status }).collect())
}

/// 때가 된 예약을 실행한다. 하나마다 트랜잭션 하나이고, 공개와 완료 기록이 그 안에 함께 있다 — 중간에 죽으면
/// 둘 다 없던 일이 되어 다음 분에 다시 하고, 둘이 함께 돌면 잠근 쪽만 한다.
///
/// 한 책에서 난 오류가 다른 책의 예약을 막지 않는다. 오류는 모아서 돌려준다.
pub async fn run_due(pool: &PgPool) -> anyhow::Result<()> {
    let mut tried: Vec<i64> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    follow_books(pool).await?;
    while tried.len() < PER_TICK {
        let mut tx = pool.begin().await?;
        let due: Option<(i64, i64, i64, bool)> = sqlx::query_as(
            "SELECT id, project_id, node_id, book_public FROM studio_releases
              WHERE status = 'pending' AND publish_at <= now() AND id <> ALL($1)
              ORDER BY publish_at, id LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .bind(&tried)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((id, project_id, node_id, was_public)) = due else { break };
        tried.push(id);
        let done = async {
            run_one(&mut tx, id, project_id, node_id, was_public).await?;
            tx.commit().await
        };
        if let Err(e) = done.await {
            failed.push(format!("예약 {id}: {e}"));
        }
    }
    anyhow::ensure!(failed.is_empty(), "예약 공개 실패 — {}", failed.join("; "));
    Ok(())
}

/// 예약마다 그 책이 공개 중인지 적어 둔다. 공개 중이던 책이 다시 "쓰는 중"이 됐으면 완료 보존 초기화가 비공개로
/// 되돌린 것이다(D-332) — 그대로 두면 정한 때에 책이 다시 열리므로 예약을 취소한다. 발행 화면에서 비공개로 바꾼
/// 책은 `drafted` 라 여기 걸리지 않는다. 그 화면은 예약이 남는다고 말한다.
async fn follow_books(pool: &PgPool) -> sqlx::Result<()> {
    // 목차 편집은 회차와 책을 쥐고 예약을 기다린다. 잠긴 예약은 기다리지 않고 다음 분에 본다.
    sqlx::query(
        "WITH seen AS (
            SELECT r.id, r.book_public, p.status FROM studio_releases r JOIN book_projects p ON p.id = r.project_id
             WHERE r.status = 'pending' AND r.book_public <> (p.status = 'published')
             FOR UPDATE OF r SKIP LOCKED)
         UPDATE studio_releases r
            SET book_public = (s.status = 'published'),
                status = CASE WHEN s.book_public AND s.status IN ('outlined', 'writing') THEN 'canceled' ELSE r.status END,
                done_at = CASE WHEN s.book_public AND s.status IN ('outlined', 'writing') THEN now() END
           FROM seen s WHERE r.id = s.id",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn run_one(tx: &mut PgConnection, id: i64, project_id: i64, node_id: i64, was_public: bool) -> sqlx::Result<()> {
    // 목차 편집은 순서를 바꾼 뒤 이 행을 잠그고 범위를 다시 센다. 여기서 먼저 잠근 다음 순서를 읽어야 서로 어긋나지 않는다.
    let (status, upto): (String, Option<i64>) =
        sqlx::query_as("SELECT status, published_upto FROM book_projects WHERE id = $1 FOR NO KEY UPDATE").bind(project_id).fetch_one(&mut *tx).await?;
    let sections = reader_sections(&mut *tx, project_id).await?;
    let later: Vec<i64> = sqlx::query_scalar("SELECT node_id FROM studio_releases WHERE project_id = $1 AND status = 'pending' AND publish_at > now()")
        .bind(project_id)
        .fetch_all(&mut *tx)
        .await?;
    let (state, reason) = match judge(&sections, &status, upto, &later, node_id) {
        // 위에서 본 뒤에 초기화가 끝났다.
        _ if was_public && matches!(status.as_str(), "outlined" | "writing") => ("canceled", String::new()),
        Verdict::Open(new) => {
            if new.is_some() && (new != upto || status != "published") {
                sqlx::query("UPDATE book_projects SET status = 'published', published_upto = $2 WHERE id = $1").bind(project_id).bind(new).execute(&mut *tx).await?;
            }
            ("done", String::new())
        }
        Verdict::Blocked(why) => ("blocked", why),
    };
    sqlx::query("UPDATE studio_releases SET status = $2, reason = $3, done_at = now() WHERE id = $1").bind(id).bind(state).bind(reason).execute(tx).await?;
    Ok(())
}

/// 예약에 쓰는 책의 지금 모습.
pub struct Plan {
    pub sections: Vec<ReaderSection>,
    pub covered: Option<i64>,
    pub pending: Vec<Pending>,
}

impl Plan {
    pub async fn load(conn: &mut PgConnection, project_id: i64) -> sqlx::Result<Self> {
        let (status, upto): (String, Option<i64>) =
            sqlx::query_as("SELECT status, published_upto FROM book_projects WHERE id = $1").bind(project_id).fetch_one(&mut *conn).await?;
        let pending = sqlx::query_as("SELECT node_id, publish_at FROM studio_releases WHERE project_id = $1 AND status = 'pending' ORDER BY publish_at, id")
            .bind(project_id)
            .fetch_all(&mut *conn)
            .await?;
        Ok(Self { sections: reader_sections(conn, project_id).await?, covered: covered(&status, upto), pending })
    }

    pub fn order(&self) -> Vec<i64> {
        self.sections.iter().map(|s| s.id).collect()
    }

    pub fn number(&self, node: i64) -> Option<i64> {
        number(&self.order(), node)
    }

    pub fn check(&self, node: i64, at: DateTime<Utc>, now: DateTime<Utc>) -> Result<i64, Refusal> {
        check(&self.order(), self.covered, &self.pending, node, at, now)
    }

    /// 이 예약이 여는 첫 회차.
    pub fn opens_from(&self, node: i64, no: i64, at: DateTime<Utc>) -> i64 {
        let others: Vec<Pending> = self.pending.iter().filter(|(id, _)| *id != node).copied().collect();
        opens_from(&self.order(), self.covered.unwrap_or(0), &others, no, at)
    }
}

/// 예약을 걸거나 바꾼다. 받으면 회차 번호를 준다.
pub async fn schedule(pool: &PgPool, project_id: i64, node: i64, at: DateTime<Utc>, now: DateTime<Utc>) -> sqlx::Result<Result<i64, Refusal>> {
    let mut tx = pool.begin().await?;
    // 회차 → 예약 → 책 순서로 잠근다. 목차 삭제와 예약 실행이 잠그는 순서와 같아 서로 기다리며 멈추지 않는다.
    let own: Option<i64> = sqlx::query_scalar("SELECT id FROM book_nodes WHERE id = $1 AND project_id = $2 AND kind = 'section' FOR KEY SHARE")
        .bind(node)
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await?;
    if own.is_none() {
        return Ok(Err(Refusal::Unknown));
    }
    sqlx::query("SELECT id FROM studio_releases WHERE project_id = $1 AND status = 'pending' ORDER BY id FOR UPDATE").bind(project_id).execute(&mut *tx).await?;
    // 같은 책의 예약을 한 줄로 세운다 — 둘이 함께 확인을 지나면 앞뒤가 뒤집힌 예약이 남는다.
    sqlx::query("SELECT id FROM book_projects WHERE id = $1 FOR NO KEY UPDATE").bind(project_id).execute(&mut *tx).await?;
    let no = match Plan::load(&mut tx, project_id).await?.check(node, at, now) {
        Ok(no) => no,
        Err(why) => return Ok(Err(why)),
    };
    sqlx::query(
        "INSERT INTO studio_releases (project_id, node_id, publish_at, book_public)
         SELECT id, $2, $3, status = 'published' FROM book_projects WHERE id = $1
         ON CONFLICT (node_id) WHERE status = 'pending' DO UPDATE SET publish_at = EXCLUDED.publish_at, book_public = EXCLUDED.book_public",
    )
    .bind(project_id)
    .bind(node)
    .bind(at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Ok(no))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ondol_core::chrono::{Duration, TimeZone};

    fn t(minute: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 25, 0, 0, 0).unwrap() + Duration::minutes(minute)
    }
    fn book(statuses: &str) -> Vec<ReaderSection> {
        // d=초안, s=재검토, r=퇴고 중, e=글 없음, g=생성 중
        (1..)
            .zip(statuses.chars())
            .map(|(id, c)| {
                let (has_body, status) = match c {
                    'd' => (true, "drafted"),
                    's' => (true, "stale"),
                    'r' => (true, "reviewing"),
                    'g' => (false, "generating"),
                    _ => (false, "pending"),
                };
                ReaderSection { id, has_body, status: status.into() }
            })
            .collect()
    }

    #[test]
    fn check_refuses_what_would_open_too_early() {
        let order = [10, 20, 30, 40];
        let now = t(0);
        // (공개 범위, 걸려 있는 예약, 회차, 때, 결과)
        for (covered, pending, node, at, expected) in [
            (Some(1), vec![], 20, t(1), Ok(2)),
            (Some(1), vec![], 40, t(1), Ok(4)),
            (Some(1), vec![], 10, t(1), Err(Refusal::Inside)),
            (Some(9), vec![], 40, t(1), Err(Refusal::Inside)),
            (None, vec![], 40, t(1), Err(Refusal::Unlimited)),
            (Some(0), vec![], 99, t(1), Err(Refusal::Unknown)),
            // 시각 경계: 1초 전, 정각, 1초 뒤
            (Some(0), vec![], 10, now - Duration::seconds(1), Err(Refusal::Past)),
            (Some(0), vec![], 10, now, Err(Refusal::Past)),
            (Some(0), vec![], 10, now + Duration::seconds(1), Ok(1)),
            // 앞 회차가 더 늦으면 거절, 같으면 받는다.
            (Some(0), vec![(10, t(10))], 20, t(9), Err(Refusal::AheadLater(1, t(10)))),
            (Some(0), vec![(10, t(10))], 20, t(10), Ok(2)),
            (Some(0), vec![(10, t(10)), (20, t(30))], 40, t(5), Err(Refusal::AheadLater(2, t(30)))),
            // 뒤 회차가 같거나 이르면 거절한다.
            (Some(0), vec![(30, t(10))], 20, t(11), Err(Refusal::BehindSooner(3, t(10)))),
            (Some(0), vec![(30, t(10))], 20, t(10), Err(Refusal::BehindSooner(3, t(10)))),
            (Some(0), vec![(30, t(10))], 20, t(9), Ok(2)),
            // 자기 예약을 바꿀 때는 자기 것과 견주지 않는다.
            (Some(0), vec![(20, t(10))], 20, t(3), Ok(2)),
            // 목차에서 사라진 회차의 예약은 견주지 않는다.
            (Some(0), vec![(99, t(10))], 20, t(3), Ok(2)),
        ] {
            assert_eq!(check(&order, covered, &pending, node, at, now), expected, "{covered:?} {pending:?} {node} {at}");
        }
    }

    #[test]
    fn opens_from_skips_what_earlier_releases_open() {
        let order = [10, 20, 30, 40, 50];
        assert_eq!(opens_from(&order, 1, &[], 4, t(9)), 2);
        assert_eq!(opens_from(&order, 1, &[(20, t(5))], 4, t(9)), 3);
        assert_eq!(opens_from(&order, 1, &[(20, t(9))], 4, t(9)), 3);
        assert_eq!(opens_from(&order, 1, &[(20, t(10)), (50, t(3))], 4, t(9)), 2);
        assert_eq!(opens_from(&order, 3, &[], 4, t(9)), 4);
    }

    #[test]
    fn judge_opens_or_says_why() {
        let blocked = |s: &str| Verdict::Blocked(s.into());
        for (text, status, upto, later, node, expected) in [
            ("ddd", "published", Some(1), vec![], 2, Verdict::Open(Some(2))),
            ("ddd", "published", Some(1), vec![], 3, Verdict::Open(Some(3))),
            // 줄이지 않는다 (I3).
            ("ddd", "published", Some(3), vec![], 1, Verdict::Open(Some(3))),
            ("ddd", "published", Some(9), vec![], 1, Verdict::Open(Some(9))),
            ("ddd", "published", None, vec![], 2, Verdict::Open(None)),
            // 비공개인 책은 예약한 회차까지만 — 남은 옛 범위로 넓어지지 않는다.
            ("ddd", "drafted", None, vec![], 2, Verdict::Open(Some(2))),
            ("ddd", "drafted", Some(3), vec![], 1, Verdict::Open(Some(1))),
            ("drd", "published", Some(1), vec![], 3, Verdict::Open(Some(3))),
            // 공개할 수 없다 (I4).
            ("dsd", "published", Some(1), vec![], 3, blocked("2:stale")),
            ("dsd", "published", Some(1), vec![], 2, blocked("self:stale")),
            ("de", "published", Some(1), vec![], 2, blocked("self:empty")),
            ("dg", "published", Some(1), vec![], 2, blocked("self:generating")),
            ("sd", "published", Some(1), vec![], 2, blocked("1:stale")),
            ("ddd", "published", Some(1), vec![], 9, blocked("self:gone")),
            // 앞 회차의 예약이 아직 남았다. 이미 공개된 회차나 뒤 회차의 예약은 막지 않는다.
            ("ddd", "published", Some(1), vec![2], 3, blocked("2:order")),
            ("ddd", "published", Some(1), vec![1], 3, Verdict::Open(Some(3))),
            ("ddd", "published", Some(1), vec![3], 2, Verdict::Open(Some(2))),
        ] {
            assert_eq!(judge(&book(text), status, upto, &later, node), expected, "{text} {status} {upto:?} {later:?} {node}");
        }
    }

    /// 작은 책의 모든 경우: 열리면 그 회차가 독자에게 보이고, 범위는 줄지 않고, 아직 때가 아닌 회차는 열리지 않는다.
    #[test]
    fn judge_keeps_the_promises_in_every_small_book() {
        let mut opened = 0;
        for code in 0..4_u32.pow(4) {
            let text: String = (0..4).map(|i| ['d', 's', 'e', 'r'][(code / 4_u32.pow(i) % 4) as usize]).collect();
            let sections = book(&text);
            for status in ["published", "drafted"] {
                for upto in [None, Some(0), Some(1), Some(2), Some(4), Some(7)] {
                    for later in 0..16_u32 {
                        let later: Vec<i64> = (1..=4).filter(|n| later & (1 << (n - 1)) != 0).collect();
                        for node in (1..=4).filter(|n| !later.contains(n)) {
                            let case = format!("{text} {status} {upto:?} {later:?} {node}");
                            let before = if status == "published" { readable_for_viewer(&sections, false, upto) } else { vec![] };
                            let Verdict::Open(new) = judge(&sections, status, upto, &later, node) else { continue };
                            opened += 1;
                            let after = readable_for_viewer(&sections, false, new);
                            assert!(after.contains(&node), "{case}: 열었다면서 보이지 않는다");
                            assert!(before.iter().all(|id| after.contains(id)), "{case}: 보이던 회차가 사라졌다");
                            assert!(later.iter().all(|id| !after.contains(id) || before.contains(id) || covered(status, upto).is_some_and(|end| *id <= end)), "{case}: 때가 안 된 회차가 열렸다");
                        }
                    }
                }
            }
        }
        assert!(opened > 1000, "{opened}");
    }
}
