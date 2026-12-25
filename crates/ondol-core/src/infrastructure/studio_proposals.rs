//! 설정 제안 카드의 저장과 결정 (D-325).
//!
//! 모델이 낸 제안은 `book_proposals` 에만 쌓인다. 설정 자료 표에 행이 생기는 길은 [`accept`] 하나이고,
//! 그것은 작가가 카드를 눌렀을 때만 불린다. 한 장은 한 번만 들어간다 — 대기 상태를 한 문장으로 거머쥔
//! 요청만 넣는다.
//!
//! 집필이 남긴 대기 캐논(`book_canon.status='pending'`, D-158)도 같은 카드로 다룬다. 번호 앞에 `c` 가 붙는다.

use serde_json::Value;
use sqlx::{PgConnection, PgPool};

use crate::book::{content_key_of, payload_text, ProposalKind, ProposedItem, PromptBible};
use crate::domain::quote::item_key;

/// 카드 번호 — 제안 표의 행이거나, 집필이 남긴 대기 캐논이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardId {
    Proposal(i64),
    PendingCanon(i64),
}

impl CardId {
    /// `"12"` 또는 `"c34"`. 그 밖의 글은 카드가 아니다.
    pub fn parse(s: &str) -> Option<Self> {
        let (digits, canon) = match s.strip_prefix('c') {
            Some(rest) => (rest, true),
            None => (s, false),
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let id: i64 = digits.parse().ok()?;
        Some(if canon { Self::PendingCanon(id) } else { Self::Proposal(id) })
    }
}

impl std::fmt::Display for CardId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Proposal(id) => write!(f, "{id}"),
            Self::PendingCanon(id) => write!(f, "c{id}"),
        }
    }
}

/// 화면에 보일 대기 카드 한 장.
#[derive(Debug)]
pub struct PendingCard {
    pub id: CardId,
    pub kind: String,
    pub payload: Value,
    pub quote: String,
    /// 뽑을 때의 원고에 근거 구절이 있었는가. 대기 캐논은 구절이 없다(`None`).
    pub quote_found: Option<bool>,
    /// 뽑을 때의 본문 판. 대기 캐논은 `None`.
    pub content_version: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// 방금 했다.
    Done,
    /// 이미 같은 결정이 나 있다 — 답을 잃고 다시 보낸 요청이다.
    Already,
    /// 반대 결정이 이미 났다: 버린 카드를 넣으려 했다.
    Dismissed,
    /// 반대 결정이 이미 났다: 넣은 카드를 버리려 했다.
    Accepted,
    /// 같은 내용이 설정 자료에 이미 있다. 카드는 그대로 둔다.
    Duplicate,
    /// 관계 카드의 두 사람 가운데 설정 자료에 없는 인물이 있다 (D-326). 카드는 그대로 둔다 — 인물을 넣고 다시 누르면 된다.
    MissingCharacter,
    NotFound,
}

/// 그 종류의 설정 자료에 있는 이름 전부 — 숨긴 것, 승인 전 캐논도 센다.
async fn bible_names(conn: &mut PgConnection, project_id: i64, kind: ProposalKind) -> sqlx::Result<Vec<String>> {
    let sql = match kind {
        ProposalKind::Canon => "SELECT statement FROM book_canon WHERE project_id=$1",
        ProposalKind::Character => "SELECT name FROM book_characters WHERE project_id=$1",
        ProposalKind::Lore => "SELECT \"key\" FROM book_lore WHERE project_id=$1",
        ProposalKind::Thread => "SELECT label FROM book_threads WHERE project_id=$1",
        ProposalKind::Event => "SELECT title FROM book_events WHERE project_id=$1",
        // 관계는 이름 하나로 가르지 않는다 — [`relation_in_bible`].
        ProposalKind::Relation => return Ok(Vec::new()),
    };
    sqlx::query_scalar(sql).bind(project_id).fetch_all(conn).await
}

/// 같은 것이 설정 자료에 이미 있는가. `node_id` 는 카드를 뽑은 회차다.
async fn in_bible(conn: &mut PgConnection, project_id: i64, kind: ProposalKind, payload: &Value, node_id: i64) -> sqlx::Result<bool> {
    if kind == ProposalKind::Relation {
        return relation_in_bible(conn, project_id, payload, node_id).await;
    }
    let key = item_key(payload_text(payload, kind.title_field()));
    Ok(bible_names(conn, project_id, kind).await?.iter().any(|name| item_key(name) == key))
}

/// 같은 두 사람의 관계가 **그 회차에서 시작하는 것으로** 이미 있거나, 같은 말로 이미 적혀 있는가 (D-326).
///
/// 두 사람이 같다는 것만으로는 "이미 있다"가 아니다 — 회차마다 달라지는 것이 관계다. 숨긴 관계와 숨긴 인물도 센다.
async fn relation_in_bible(conn: &mut PgConnection, project_id: i64, payload: &Value, node_id: i64) -> sqlx::Result<bool> {
    let rows: Vec<(String, String, String, Option<i64>)> = sqlx::query_as(
        "SELECT a.name, b.name, r.label, r.from_node FROM book_relations r
           JOIN book_characters a ON a.id = r.from_character
           JOIN book_characters b ON b.id = r.to_character
          WHERE r.project_id=$1",
    )
    .bind(project_id)
    .fetch_all(conn)
    .await?;
    let key = |name: &str| item_key(payload_text(payload, name));
    let (from, to, label) = (key("from"), key("to"), key("label"));
    Ok(rows.iter().any(|(a, b, said, start)| item_key(a) == from && item_key(b) == to && (*start == Some(node_id) || item_key(said) == label)))
}

/// 한 책의 제안을 쌓는 일과 버리는 일을 한 줄로 세운다 — 트랜잭션이 끝나면 풀린다.
///
/// 두 탭이 같은 제안을 다른 순서로 쌓으면 유일 색인을 서로 기다리다 한쪽이 죽는다. 또 쌓는 쪽이 버린 목록을 읽은 뒤에
/// 다른 탭이 버리면 그 내용이 곧바로 다시 대기로 들어간다. 줄을 세우면 둘 다 없다. 넣기(accept)는 서지 않는다.
async fn queue_up(conn: &mut PgConnection, project_id: i64) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('book_proposals:' || $1::text, 0))").bind(project_id).execute(conn).await?;
    Ok(())
}

/// 작가가 버린 내용들 — (종류, 내용의 열쇠). 이름과 설명이 모두 같아야 같은 내용이다(2026-12-25 사용자 결정).
///
/// 열쇠는 저장해 둔 payload 로 그때그때 만든다. 그래서 규칙이 바뀌기 전에 버린 기록도 새 규칙으로 견준다.
/// `name_key` 를 주면 그 이름의 기록만 읽는다(같은 내용이면 이름의 열쇠도 같다).
async fn dismissed_contents(conn: &mut PgConnection, project_id: i64, name_key: Option<&str>) -> sqlx::Result<Vec<(ProposalKind, String)>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT kind, payload FROM book_proposals WHERE project_id=$1 AND status='dismissed' AND ($2::text IS NULL OR dedupe_key=$2)",
    )
    .bind(project_id)
    .bind(name_key)
    .fetch_all(conn)
    .await?;
    // 아직 받지 않는 종류나 깨진 기록은 아무것도 막지 않는다.
    Ok(rows
        .into_iter()
        .filter_map(|(kind, payload)| {
            let kind = ProposalKind::parse(&kind)?;
            let payload: Value = serde_json::from_str(&payload).ok()?;
            Some((kind, content_key_of(kind, &payload)))
        })
        .collect())
}

/// 모델이 낸 제안을 대기 카드로 쌓고 새로 생긴 장수를 돌려준다. 설정 자료는 건드리지 않는다.
///
/// 카드가 되지 않는 것: 작가가 숨긴 항목과 같은 이름(D-324), 이미 설정 자료에 있는 것, 버린 적이 있는 것,
/// 이미 대기 중인 것. 회차가 지워져 주인을 잃은 대기 카드는 이 회차의 카드로 되살린다.
pub async fn record(
    pool: &PgPool,
    project_id: i64,
    node_id: i64,
    content_version: i64,
    items: Vec<(ProposedItem, bool)>,
    bible: &PromptBible,
) -> sqlx::Result<usize> {
    let mut tx = pool.begin().await?;
    queue_up(&mut tx, project_id).await?;
    // 뽑은 일 자체를 적는다 — 새 카드가 없어도 뽑은 것이다.
    sqlx::query("INSERT INTO book_proposal_runs (node_id, project_id) VALUES ($1,$2) ON CONFLICT (node_id) DO UPDATE SET ran_at=now()")
        .bind(node_id)
        .bind(project_id)
        .execute(&mut *tx)
        .await?;
    // 줄을 선 뒤에 읽는다 — 그 사이에 버린 것이 빠지지 않게.
    let dismissed = dismissed_contents(&mut tx, project_id, None).await?;
    // 모델이 낸 순서(원고에 나온 순서)대로 쌓는다 — 카드는 번호 순서로 보인다. 순서를 맞춰 정렬하지 않아도
    // 위에서 줄을 섰으므로 두 요청이 서로 물지 않는다.
    let mut added = 0;
    for (item, quote_found) in items {
        let (kind, key) = (item.kind, item.key());
        // 숨긴 인물이 낀 관계도 카드로 만들지 않는다 — 받으면 그 인물의 이름이 관계로 다시 드러난다 (D-324).
        let hidden_person = kind == ProposalKind::Relation
            && ["from", "to"].iter().any(|side| bible.hides("character", payload_text(&item.payload, side)));
        if hidden_person
            || bible.without_hidden(kind.as_str(), vec![item.payload.clone()]).is_empty()
            || dismissed.contains(&(kind, item.content_key()))
            || in_bible(&mut tx, project_id, kind, &item.payload, node_id).await?
        {
            continue;
        }
        let stored: Option<i64> = sqlx::query_scalar(
            "INSERT INTO book_proposals (project_id, node_id, kind, payload, dedupe_key, quote, quote_found, content_version)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
             ON CONFLICT (project_id, kind, dedupe_key) WHERE status='pending'
             DO UPDATE SET node_id=EXCLUDED.node_id, payload=EXCLUDED.payload, quote=EXCLUDED.quote,
                           quote_found=EXCLUDED.quote_found, content_version=EXCLUDED.content_version, created_at=now()
                     WHERE book_proposals.node_id IS NULL
             RETURNING id",
        )
        .bind(project_id)
        .bind(node_id)
        .bind(kind.as_str())
        .bind(item.payload.to_string())
        .bind(&key)
        .bind(&item.quote)
        .bind(quote_found)
        .bind(content_version)
        .fetch_optional(&mut *tx)
        .await?;
        added += usize::from(stored.is_some());
    }
    tx.commit().await?;
    Ok(added)
}

/// 그 회차의 대기 카드 — 뽑은 제안 다음에 집필이 남긴 대기 캐논.
pub async fn pending_cards(pool: &PgPool, project_id: i64, node_id: i64) -> sqlx::Result<Vec<PendingCard>> {
    let rows: Vec<(i64, String, String, String, bool, i64)> = sqlx::query_as(
        "SELECT id, kind, payload, quote, quote_found, content_version FROM book_proposals
          WHERE project_id=$1 AND status='pending' AND node_id=$2 ORDER BY id",
    )
    .bind(project_id)
    .bind(node_id)
    .fetch_all(pool)
    .await?;
    let mut cards: Vec<PendingCard> = rows
        .into_iter()
        .map(|(id, kind, payload, quote, found, version)| PendingCard {
            id: CardId::Proposal(id),
            kind,
            // 저장할 때 서버가 만든 JSON 이다. 그래도 깨져 있으면 빈 카드로 둔다 — 지어내지 않는다.
            payload: serde_json::from_str(&payload).unwrap_or(Value::Null),
            quote,
            quote_found: Some(found),
            content_version: Some(version),
        })
        .collect();
    let canon: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, statement FROM book_canon WHERE project_id=$1 AND status='pending' AND source='writing' AND node_id=$2 ORDER BY id",
    )
    .bind(project_id)
    .bind(node_id)
    .fetch_all(pool)
    .await?;
    cards.extend(canon.into_iter().map(|(id, statement)| PendingCard {
        id: CardId::PendingCanon(id),
        kind: ProposalKind::Canon.as_str().to_string(),
        payload: serde_json::json!({ "statement": statement }),
        quote: String::new(),
        quote_found: None,
        content_version: None,
    }));
    Ok(cards)
}

/// 회차마다 남은 카드 수 (회차 번호, 장수).
pub async fn pending_counts(pool: &PgPool, project_id: i64) -> sqlx::Result<Vec<(i64, i64)>> {
    sqlx::query_as(
        "SELECT node_id, count(*) FROM (
             SELECT node_id FROM book_proposals WHERE project_id=$1 AND status='pending' AND node_id IS NOT NULL
             UNION ALL
             SELECT node_id FROM book_canon WHERE project_id=$1 AND status='pending' AND source='writing' AND node_id IS NOT NULL) c
          GROUP BY node_id",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await
}

/// 그 회차에서 설정을 뽑은 적이 있는가 — 화면이 "뽑기"와 "다시 뽑기"를 가른다.
/// 카드가 있는지와는 따로다: 새 카드가 없어도 뽑은 것이고, 집필이 남긴 대기 캐논을 버린 것은 뽑은 것이 아니다.
pub async fn ever_extracted(pool: &PgPool, project_id: i64, node_id: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM book_proposal_runs WHERE project_id=$1 AND node_id=$2)")
        .bind(project_id)
        .bind(node_id)
        .fetch_one(pool)
        .await
}

/// 집필이 뽑은 캐논을 대기로 쌓아도 되는가 — 작가가 버렸거나 이미 카드로 기다리는 사실이면 쌓지 않는다.
/// 회차를 잃은 대기 카드는 세지 않는다 — 어느 화면에도 없는 카드 때문에 빠지면 작가는 그 사실을 볼 길이 없다.
pub async fn canon_already_proposed(pool: &PgPool, project_id: i64, statement: &str) -> sqlx::Result<bool> {
    let key = item_key(statement);
    let waiting: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM book_proposals
                        WHERE project_id=$1 AND kind='canon' AND dedupe_key=$2 AND status='pending' AND node_id IS NOT NULL)",
    )
    .bind(project_id)
    .bind(&key)
    .fetch_one(pool)
    .await?;
    if waiting {
        return Ok(true);
    }
    let mut conn = pool.acquire().await?;
    let payload = serde_json::json!({ "statement": statement });
    Ok(dismissed_contents(&mut conn, project_id, Some(&key)).await?.contains(&(ProposalKind::Canon, content_key_of(ProposalKind::Canon, &payload))))
}

/// 결정이 이미 난 카드가 어떤 상태인가.
async fn proposal_status(conn: &mut PgConnection, project_id: i64, id: i64) -> sqlx::Result<Option<String>> {
    // 회차를 잃은 대기 카드는 화면에 없다 — 없는 카드로 답한다.
    sqlx::query_scalar("SELECT status FROM book_proposals WHERE id=$1 AND project_id=$2 AND (status<>'pending' OR node_id IS NOT NULL)")
        .bind(id)
        .bind(project_id)
        .fetch_optional(conn)
        .await
}

async fn canon_status(conn: &mut PgConnection, project_id: i64, id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT status FROM book_canon WHERE id=$1 AND project_id=$2 AND source='writing'")
        .bind(id)
        .bind(project_id)
        .fetch_optional(conn)
        .await
}

/// 카드 한 장을 설정 자료에 넣는다. 대기 상태를 거머쥔 요청 하나만 넣으므로 동시에 여러 번 와도 행은 하나다.
pub async fn accept(pool: &PgPool, project_id: i64, card: CardId) -> sqlx::Result<Decision> {
    let mut tx = pool.begin().await?;
    let id = match card {
        CardId::Proposal(id) => id,
        CardId::PendingCanon(id) => {
            let done = sqlx::query("UPDATE book_canon SET status='approved' WHERE id=$1 AND project_id=$2 AND status='pending' AND source='writing'")
                .bind(id)
                .bind(project_id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            let decision = match (done, canon_status(&mut tx, project_id, id).await?) {
                (1, _) => Decision::Done,
                (_, Some(_)) => Decision::Already,
                (_, None) => Decision::NotFound,
            };
            tx.commit().await?;
            return Ok(decision);
        }
    };
    let claimed: Option<(String, String, i64)> = sqlx::query_as(
        "UPDATE book_proposals SET status='accepted', decided_at=now()
          WHERE id=$1 AND project_id=$2 AND status='pending' AND node_id IS NOT NULL
          RETURNING kind, payload, node_id",
    )
    .bind(id)
    .bind(project_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((kind, payload, node_id)) = claimed else {
        return Ok(match proposal_status(&mut tx, project_id, id).await?.as_deref() {
            Some("accepted") => Decision::Already,
            Some("dismissed") => Decision::Dismissed,
            _ => Decision::NotFound,
        });
    };
    let (Some(kind), Ok(payload)) = (ProposalKind::parse(&kind), serde_json::from_str::<Value>(&payload)) else {
        // 아직 받지 않는 종류이거나 깨진 카드다. 넣지 않는다(트랜잭션을 버려 대기로 남는다).
        return Ok(Decision::NotFound);
    };
    let field = |name: &str| payload_text(&payload, name).to_string();
    let title = field(kind.title_field());
    if item_key(&title).is_empty() {
        return Ok(Decision::NotFound);
    }
    if in_bible(&mut tx, project_id, kind, &payload, node_id).await? {
        return Ok(Decision::Duplicate);
    }
    match kind {
        // 작가가 읽고 누른 것이다 — 승인된 캐논으로 바로 쓰인다.
        ProposalKind::Canon => {
            sqlx::query("INSERT INTO book_canon (project_id, statement, source, locked, node_id, status) VALUES ($1,$2,'writing',false,$3,'approved')")
                .bind(project_id)
                .bind(&title)
                .bind(node_id)
                .execute(&mut *tx)
                .await?
        }
        ProposalKind::Character => {
            sqlx::query(
                "INSERT INTO book_characters (project_id, name, role, personality, voice, order_index)
                 VALUES ($1,$2,$3,$4,$5,(SELECT COALESCE(max(order_index),0)+1 FROM book_characters WHERE project_id=$1))",
            )
            .bind(project_id)
            .bind(&title)
            .bind(field("role"))
            .bind(field("personality"))
            .bind(field("voice"))
            .execute(&mut *tx)
            .await?
        }
        ProposalKind::Lore => {
            sqlx::query("INSERT INTO book_lore (project_id, kind, \"key\", value) VALUES ($1,'setting',$2,$3)")
                .bind(project_id)
                .bind(&title)
                .bind(field("value"))
                .execute(&mut *tx)
                .await?
        }
        ProposalKind::Thread => {
            sqlx::query("INSERT INTO book_threads (project_id, label, planted_node, status) VALUES ($1,$2,$3,'open')")
                .bind(project_id)
                .bind(&title)
                .bind(node_id)
                .execute(&mut *tx)
                .await?
        }
        // 뽑은 회차부터의 관계다. 두 사람은 이름으로 찾는다 — 없으면 넣지 않고 카드를 남긴다.
        ProposalKind::Relation => {
            let cast: Vec<(i64, String)> = sqlx::query_as("SELECT id, name FROM book_characters WHERE project_id=$1 ORDER BY order_index, id")
                .bind(project_id)
                .fetch_all(&mut *tx)
                .await?;
            let find = |side: &str| cast.iter().find(|(_, name)| item_key(name) == item_key(&field(side))).map(|(id, _)| *id);
            let (Some(from), Some(to)) = (find("from"), find("to")) else {
                return Ok(Decision::MissingCharacter);
            };
            // 이름이 달라도 같은 인물로 읽히면(띄어쓰기만 다른 두 이름) 자기 자신과의 관계다 — 넣지 않는다.
            if from == to {
                return Ok(Decision::NotFound);
            }
            let made = sqlx::query(
                "INSERT INTO book_relations (project_id, from_character, to_character, label, from_start, from_node)
                 VALUES ($1,$2,$3,$4,false,$5)
                 ON CONFLICT (from_character, to_character, from_node) WHERE from_node IS NOT NULL DO NOTHING",
            )
            .bind(project_id)
            .bind(from)
            .bind(to)
            .bind(field("label"))
            .bind(node_id)
            .execute(&mut *tx)
            .await?;
            // 그 사이에 같은 시작의 관계가 생겼다.
            if made.rows_affected() == 0 {
                return Ok(Decision::Duplicate);
            }
            made
        }
        // 뽑은 회차에 나온 사건이다. 이야기 속 차례는 맨 뒤 — 작가가 목록에서 옮긴다.
        ProposalKind::Event => {
            sqlx::query(
                "INSERT INTO book_events (project_id, title, story_time, node_id, story_order)
                 VALUES ($1,$2,$3,$4,(SELECT LEAST(COALESCE(MAX(story_order), -1), 9223372036854775806) + 1
                                        FROM book_events WHERE project_id=$1))",
            )
            .bind(project_id)
            .bind(&title)
            .bind(field("story_time"))
            .bind(node_id)
            .execute(&mut *tx)
            .await?
        }
    };
    tx.commit().await?;
    Ok(Decision::Done)
}

/// 카드 한 장을 버린다. 설정 자료는 그대로다. 버린 내용은 기억해 두어 다시 카드가 되지 않는다.
pub async fn dismiss(pool: &PgPool, project_id: i64, card: CardId) -> sqlx::Result<Decision> {
    let mut tx = pool.begin().await?;
    queue_up(&mut tx, project_id).await?;
    let decision = match card {
        CardId::Proposal(id) => {
            let done = sqlx::query(
                "UPDATE book_proposals SET status='dismissed', decided_at=now()
                  WHERE id=$1 AND project_id=$2 AND status='pending' AND node_id IS NOT NULL",
            )
            .bind(id)
            .bind(project_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            match (done, proposal_status(&mut tx, project_id, id).await?.as_deref()) {
                (1, _) => Decision::Done,
                (_, Some("dismissed")) => Decision::Already,
                (_, Some("accepted")) => Decision::Accepted,
                _ => Decision::NotFound,
            }
        }
        CardId::PendingCanon(id) => {
            // 승인 전이라 프롬프트에 간 적이 없는 문장이다. 지우고, 같은 사실이 다시 쌓이지 않게 적어 둔다.
            let gone: Option<(String, Option<i64>)> = sqlx::query_as(
                "DELETE FROM book_canon WHERE id=$1 AND project_id=$2 AND status='pending' AND source='writing' RETURNING statement, node_id",
            )
            .bind(id)
            .bind(project_id)
            .fetch_optional(&mut *tx)
            .await?;
            match gone {
                Some((statement, node_id)) => {
                    sqlx::query(
                        "INSERT INTO book_proposals (project_id, node_id, kind, payload, dedupe_key, quote_found, content_version, status, decided_at)
                         VALUES ($1,$2,'canon',$3,$4,false,0,'dismissed',now())",
                    )
                    .bind(project_id)
                    .bind(node_id)
                    .bind(serde_json::json!({ "statement": statement }).to_string())
                    .bind(item_key(&statement))
                    .execute(&mut *tx)
                    .await?;
                    Decision::Done
                }
                None if canon_status(&mut tx, project_id, id).await?.is_some() => Decision::Accepted,
                None => Decision::NotFound,
            }
        }
    };
    tx.commit().await?;
    Ok(decision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_id_is_a_number_or_c_number() {
        assert_eq!(CardId::parse("12"), Some(CardId::Proposal(12)));
        assert_eq!(CardId::parse("c34"), Some(CardId::PendingCanon(34)));
        assert_eq!(CardId::parse("0"), Some(CardId::Proposal(0)));
        assert_eq!(CardId::parse("9223372036854775807"), Some(CardId::Proposal(i64::MAX)));
        for bad in ["", "c", "x", "C1", "cc1", "-1", "+1", "c-1", " 1", "1 ", "1.0", "１", "1 OR 1=1", "9223372036854775808", "c9223372036854775808"] {
            assert_eq!(CardId::parse(bad), None, "{bad:?}");
        }
        for id in [CardId::Proposal(7), CardId::PendingCanon(7)] {
            assert_eq!(CardId::parse(&id.to_string()), Some(id));
        }
    }
}
