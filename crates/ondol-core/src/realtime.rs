//! 실시간 팬아웃 (D-169, 기획 D-137 §5-D) — 채팅 이벤트를 **인스턴스 경계 너머로** 나른다.
//!
//! WS 루프는 [`RealtimeBus`] 트레이트만 의존한다. 배포 형태가 바뀌어도(단일 → 다중 인스턴스,
//! PG → Redis) 소켓 코드는 그대로다 — `ReservationStore`(D-104)와 같은 PSA 패턴이다.
//!
//! **기본은 PG LISTEN/NOTIFY**다. PostgreSQL 은 어차피 필수 의존이고 `sqlx` 에 `PgListener` 가
//! 이미 있어 **새 의존이 0** 이다. 실시간을 Redis(선택 feature, D-104)에 묶으면 채팅을 쓰는
//! 파생 사이트마다 Redis 가 필수가 되어 뼈대 성격(D-026)에 역행한다.
//!
//! 전달은 **보장되지 않는다**(fire-and-forget). 메시지 자체는 `chat_messages` 에 영속하므로
//! 재연결 시 클라이언트가 다시 조회하면 메워진다 — 소켓은 "빠른 길"이지 "유일한 길"이 아니다.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// LISTEN/NOTIFY 채널 이름 — 채널은 하나이고, 대상 선별은 앱 계층이 한다
/// (payload 의 `conversation_id` 로 그 대화 참여자에게만 로컬 전송).
pub const CHAT_CHANNEL: &str = "chat_events";

/// 브로드캐스트 버퍼 — 느린 소켓 하나가 전체를 막지 않도록 유한하다.
/// 넘치면 그 구독자만 `Lagged` 를 받고 재조회로 복구한다.
const CHANNEL_CAPACITY: usize = 1024;

/// 클라이언트로 나가는 실시간 이벤트 (D-137 §5-D).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    Message {
        conversation_id: i64,
        id: i64,
        sender_id: Option<i64>,
        sender_name: String,
        content: String,
        created_at: DateTime<Utc>,
    },
    /// 소프트 삭제 (§11-4 2-2) — 화면이 그 자리를 "삭제된 메시지"로 바꾼다.
    /// 본문은 싣지 않는다: 삭제를 알리는 이벤트가 본문을 나르면 삭제가 아니다.
    MessageDeleted {
        conversation_id: i64,
        id: i64,
        deleted_by: i64,
    },
    Read {
        conversation_id: i64,
        user_id: i64,
        up_to_message_id: i64,
    },
    Typing {
        conversation_id: i64,
        user_id: i64,
    },
    Participant {
        conversation_id: i64,
        /// "joined" | "left"
        action: String,
        user_id: i64,
    },
    /// 제목·아바타 변경 (§11-4 2-3) — **바꾼 기기 말고 나머지가 알 길이 이것뿐이다.**
    /// 바꾼 기기는 자기 요청의 응답으로 이미 캐시를 고친다.
    ///
    /// 부분 갱신(보낸 필드만)이지만 이벤트는 **갱신 후의 두 값을 모두** 싣는다:
    /// 받는 쪽이 "안 보낸 필드"를 알 수 없으므로 `Option` 으로 보내면 "안 바뀜"과
    /// "빈 값으로 바뀜"을 구분하지 못한다.
    ConversationUpdated {
        conversation_id: i64,
        title: String,
        avatar: String,
    },
    /// 친구(연결) 요청 도착 (§11-2/§16-3-F) — **대화가 아니라 특정 회원 앞으로** 간다.
    /// 그래서 `conversation_id()` 가 아니라 [`ChatEvent::target_user_id`] 로 대상을 가른다.
    FriendRequest {
        target_user_id: i64,
        from_user_id: i64,
        from_name: String,
    },
    /// 내가 보낸 요청이 수락됨(명시적 수락 또는 교차 요청 즉시 성립 둘 다) — 요청을 보냈던
    /// 쪽에 알린다. `from_*` 는 **수락한 사람**이다.
    FriendAccepted {
        target_user_id: i64,
        from_user_id: i64,
        from_name: String,
    },
}

impl ChatEvent {
    /// 대화 단위로 도착하는 이벤트만 `Some` — [`Self::target_user_id`] 가 있는 이벤트는
    /// 대화가 없으므로 `None` 이다(ws_loop 는 먼저 `target_user_id` 를 본다).
    pub fn conversation_id(&self) -> Option<i64> {
        match self {
            ChatEvent::Message { conversation_id, .. }
            | ChatEvent::MessageDeleted { conversation_id, .. }
            | ChatEvent::Read { conversation_id, .. }
            | ChatEvent::Typing { conversation_id, .. }
            | ChatEvent::Participant { conversation_id, .. }
            | ChatEvent::ConversationUpdated { conversation_id, .. } => Some(*conversation_id),
            ChatEvent::FriendRequest { .. } | ChatEvent::FriendAccepted { .. } => None,
        }
    }

    /// 참여자 명단이 아니라 **회원 id 하나**로 대상을 정하는 이벤트만 `Some`.
    pub fn target_user_id(&self) -> Option<i64> {
        match self {
            ChatEvent::FriendRequest { target_user_id, .. }
            | ChatEvent::FriendAccepted { target_user_id, .. } => Some(*target_user_id),
            _ => None,
        }
    }
}

/// 인스턴스 경계를 넘는 봉투 — `origin` 으로 **자기가 보낸 것**을 걸러낸다.
///
/// PG 도 Redis 도 발행자 자신에게 되돌려주므로, 이게 없으면 같은 이벤트가 로컬에서 한 번,
/// 리스너에서 또 한 번 — 두 번 도착한다.
#[derive(Debug, Serialize, Deserialize)]
struct Envelope {
    origin: String,
    event: ChatEvent,
}

/// 실시간 팬아웃 포트.
pub trait RealtimeBus: Send + Sync {
    /// 이벤트 발행 — 로컬 구독자에게 즉시, 다른 인스턴스에는 최선 노력으로.
    fn publish(&self, event: ChatEvent);
    /// WS 루프용 구독자.
    fn subscribe(&self) -> broadcast::Receiver<ChatEvent>;
}

/// 단일 인스턴스용 — 프로세스 안에서만 나른다.
///
/// 다중 인스턴스에서 이걸 쓰면 **다른 서버에 붙은 상대에게 메시지가 안 간다**(폴링·재조회로만
/// 보인다). 그래서 기본값은 [`PgListenNotifyBus`] 이고, 이건 PG 리스너를 못 띄웠을 때의
/// 폴백이자 테스트용이다.
pub struct LocalBus {
    tx: broadcast::Sender<ChatEvent>,
}

impl Default for LocalBus {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(CHANNEL_CAPACITY);
        Self { tx }
    }
}

impl RealtimeBus for LocalBus {
    fn publish(&self, event: ChatEvent) {
        // 구독자가 없으면 Err 이다 — 아무도 안 듣는 것은 오류가 아니다.
        let _ = self.tx.send(event);
    }
    fn subscribe(&self) -> broadcast::Receiver<ChatEvent> {
        self.tx.subscribe()
    }
}

/// 기본 구현 — PG `LISTEN/NOTIFY` 로 인스턴스 간 팬아웃 (새 의존 0).
pub struct PgListenNotifyBus {
    tx: broadcast::Sender<ChatEvent>,
    pool: sqlx::PgPool,
    origin: String,
}

/// `pg_notify` 페이로드 상한(8000바이트)에 여유를 둔 실사용 한계.
/// 넘으면 본문을 잘라 보낸다 — 수신 측은 어차피 원본을 다시 조회할 수 있다.
const NOTIFY_SAFE_BYTES: usize = 7000;

impl PgListenNotifyBus {
    /// 리스너 태스크를 띄우고 버스를 만든다. 리스너가 죽으면 로컬 전달만 남으므로
    /// **끊기면 다시 붙는다**(지수 백오프 대신 고정 간격 — 재연결 폭주보다 단순함이 낫다).
    pub fn start(pool: sqlx::PgPool) -> Self {
        let (tx, _) = broadcast::channel(CHANNEL_CAPACITY);
        let origin = uuid::Uuid::new_v4().simple().to_string();
        let bus = Self { tx: tx.clone(), pool: pool.clone(), origin: origin.clone() };
        tokio::spawn(async move {
            loop {
                match Self::listen_loop(&pool, &tx, &origin).await {
                    Ok(()) => tracing::warn!(
                        target: "ondol_core::worker",
                        "[chat-realtime] LISTEN 연결이 종료됨 — 재연결"
                    ),
                    Err(e) => tracing::error!(
                        target: "ondol_core::worker",
                        "[chat-realtime] LISTEN 실패: {e} — 5초 후 재연결"
                    ),
                }
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
        bus
    }

    async fn listen_loop(
        pool: &sqlx::PgPool,
        tx: &broadcast::Sender<ChatEvent>,
        origin: &str,
    ) -> anyhow::Result<()> {
        let mut listener = sqlx::postgres::PgListener::connect_with(pool).await?;
        listener.listen(CHAT_CHANNEL).await?;
        tracing::info!(
            target: "ondol_core::worker",
            "[chat-realtime] LISTEN {CHAT_CHANNEL} 시작 (origin={origin})"
        );
        loop {
            let notification = listener.recv().await?;
            let Ok(env) = serde_json::from_str::<Envelope>(notification.payload()) else {
                tracing::warn!(
                    target: "ondol_core::worker",
                    "[chat-realtime] 해석할 수 없는 payload — 건너뜀"
                );
                continue;
            };
            // 내가 보낸 것은 이미 로컬로 전달했다.
            if env.origin == origin {
                continue;
            }
            let _ = tx.send(env.event);
        }
    }
}

impl RealtimeBus for PgListenNotifyBus {
    fn publish(&self, event: ChatEvent) {
        let _ = self.tx.send(event.clone());
        let pool = self.pool.clone();
        let origin = self.origin.clone();
        // 타 인스턴스 전달은 최선 노력 — 실패해도 이 요청을 실패시키지 않는다
        // (메시지는 이미 DB 에 있고, 상대는 재조회로 본다). 다만 조용히 삼키지는 않는다 (D-102).
        tokio::spawn(async move {
            let payload = match serde_json::to_string(&Envelope { origin, event }) {
                Ok(p) if p.len() <= NOTIFY_SAFE_BYTES => p,
                Ok(_) => {
                    // 긴 본문은 봉투가 상한을 넘는다 — 이럴 때 NOTIFY 는 통째로 실패하므로
                    // 보내지 않고 로그만 남긴다(수신 측은 재조회로 메운다).
                    tracing::debug!(
                        target: "ondol_core::worker",
                        "[chat-realtime] payload 가 NOTIFY 상한 초과 — 타 인스턴스 전달 생략"
                    );
                    return;
                }
                Err(e) => {
                    tracing::warn!(target: "ondol_core::worker", "[chat-realtime] 직렬화 실패: {e}");
                    return;
                }
            };
            if let Err(e) = sqlx::query("SELECT pg_notify($1, $2)")
                .bind(CHAT_CHANNEL)
                .bind(payload)
                .execute(&pool)
                .await
            {
                tracing::warn!(target: "ondol_core::worker", "[chat-realtime] pg_notify 실패: {e}");
            }
        });
    }

    fn subscribe(&self) -> broadcast::Receiver<ChatEvent> {
        self.tx.subscribe()
    }
}

/// 선택 구현 — Redis pub/sub (feature `redis`). 초당 수천 건 이상 지속되는 배포용.
#[cfg(feature = "redis")]
pub struct RedisPubSubBus {
    tx: broadcast::Sender<ChatEvent>,
    client: redis::Client,
    origin: String,
}

#[cfg(feature = "redis")]
impl RedisPubSubBus {
    pub async fn start(url: &str) -> anyhow::Result<Self> {
        let client = redis::Client::open(url)?;
        // 기동 시점에 한 번 붙어본다 — 설정이 틀렸으면 조용히 강등되지 말고 여기서 드러나야 한다.
        let _ = client.get_multiplexed_async_connection().await?;
        let (tx, _) = broadcast::channel(CHANNEL_CAPACITY);
        let origin = uuid::Uuid::new_v4().simple().to_string();
        let bus = Self { tx: tx.clone(), client: client.clone(), origin: origin.clone() };
        tokio::spawn(async move {
            loop {
                match Self::subscribe_loop(&client, &tx, &origin).await {
                    Ok(()) => tracing::warn!(
                        target: "ondol_core::worker",
                        "[chat-realtime] Redis 구독 종료 — 재연결"
                    ),
                    Err(e) => tracing::error!(
                        target: "ondol_core::worker",
                        "[chat-realtime] Redis 구독 실패: {e} — 5초 후 재연결"
                    ),
                }
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
        Ok(bus)
    }

    async fn subscribe_loop(
        client: &redis::Client,
        tx: &broadcast::Sender<ChatEvent>,
        origin: &str,
    ) -> anyhow::Result<()> {
        use futures_util::StreamExt;
        let mut pubsub = client.get_async_pubsub().await?;
        pubsub.subscribe(CHAT_CHANNEL).await?;
        tracing::info!(
            target: "ondol_core::worker",
            "[chat-realtime] Redis SUBSCRIBE {CHAT_CHANNEL} 시작 (origin={origin})"
        );
        let mut stream = pubsub.on_message();
        while let Some(msg) = stream.next().await {
            let Ok(payload) = msg.get_payload::<String>() else { continue };
            let Ok(env) = serde_json::from_str::<Envelope>(&payload) else { continue };
            if env.origin == origin {
                continue;
            }
            let _ = tx.send(env.event);
        }
        Ok(())
    }
}

#[cfg(feature = "redis")]
impl RealtimeBus for RedisPubSubBus {
    fn publish(&self, event: ChatEvent) {
        let _ = self.tx.send(event.clone());
        let client = self.client.clone();
        let origin = self.origin.clone();
        tokio::spawn(async move {
            let Ok(payload) = serde_json::to_string(&Envelope { origin, event }) else { return };
            match client.get_multiplexed_async_connection().await {
                Ok(mut conn) => {
                    use redis::AsyncCommands;
                    if let Err(e) = conn.publish::<_, _, ()>(CHAT_CHANNEL, payload).await {
                        tracing::warn!(
                            target: "ondol_core::worker",
                            "[chat-realtime] Redis publish 실패: {e}"
                        );
                    }
                }
                Err(e) => tracing::warn!(
                    target: "ondol_core::worker",
                    "[chat-realtime] Redis 연결 실패: {e}"
                ),
            }
        });
    }

    fn subscribe(&self) -> broadcast::Receiver<ChatEvent> {
        self.tx.subscribe()
    }
}

/// 배포 형태에 맞는 버스를 고른다 — 설정은 **기존 `REDIS_URL` 하나를 재사용**한다(새 설정 없음).
///
/// - `REDIS_URL` 없음 → [`PgListenNotifyBus`] (기본)
/// - `REDIS_URL` 있음 + feature `redis` → [`RedisPubSubBus`]
/// - `REDIS_URL` 있음 + feature 없음 → **기동 실패**. 조용히 PG 로 강등하면 운영자는
///   Redis 를 쓰는 줄 알지만 실제로는 아니다 — `reserve::from_config` 와 같은 정책이다.
pub async fn from_config(
    config: &crate::config::Config,
    pool: &sqlx::PgPool,
) -> anyhow::Result<Arc<dyn RealtimeBus>> {
    if config.redis_url.is_empty() {
        return Ok(Arc::new(PgListenNotifyBus::start(pool.clone())));
    }
    #[cfg(feature = "redis")]
    {
        let bus = RedisPubSubBus::start(&config.redis_url).await?;
        tracing::info!("[chat-realtime] Redis 버스 연결: {}", config.redis_url);
        Ok(Arc::new(bus))
    }
    #[cfg(not(feature = "redis"))]
    {
        anyhow::bail!(
            "REDIS_URL이 설정됐지만 redis feature 없이 빌드됐습니다 — \
             `--features ondol-core/redis`로 빌드하거나 REDIS_URL을 제거하세요"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ChatEvent {
        ChatEvent::Message {
            conversation_id: 7,
            id: 42,
            sender_id: Some(3),
            sender_name: "밤톨".into(),
            content: "안녕".into(),
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn local_bus_delivers_to_subscribers() {
        let bus = LocalBus::new();
        let mut rx = bus.subscribe();
        bus.publish(sample());
        let got = rx.recv().await.unwrap();
        assert_eq!(got.conversation_id(), Some(7));
    }

    #[test]
    fn publish_without_subscribers_is_not_an_error() {
        // 아무도 안 듣는 방에 이벤트를 쏘는 일은 흔하다(모두 오프라인) — 패닉/오류가 되면 안 된다.
        LocalBus::new().publish(sample());
    }

    #[test]
    fn events_round_trip_as_tagged_json() {
        let json = serde_json::to_string(&sample()).unwrap();
        assert!(json.contains("\"type\":\"message\""), "클라이언트 계약: type 태그 — {json}");
        let back: ChatEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back.conversation_id(), Some(7));
    }

    #[test]
    fn envelope_carries_origin_so_self_echo_can_be_dropped() {
        let env = Envelope { origin: "abc".into(), event: sample() };
        let raw = serde_json::to_string(&env).unwrap();
        let back: Envelope = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.origin, "abc");
        assert_eq!(back.event.conversation_id(), Some(7));
    }

    #[test]
    fn read_and_participant_events_expose_conversation() {
        let read = ChatEvent::Read { conversation_id: 9, user_id: 1, up_to_message_id: 5 };
        assert_eq!(read.conversation_id(), Some(9));
        let joined =
            ChatEvent::Participant { conversation_id: 11, action: "joined".into(), user_id: 2 };
        assert_eq!(joined.conversation_id(), Some(11));
        assert_eq!(read.target_user_id(), None, "대화 이벤트는 회원 대상이 아니다");
    }

    #[test]
    fn friend_events_target_a_user_not_a_conversation() {
        let req = ChatEvent::FriendRequest { target_user_id: 5, from_user_id: 1, from_name: "밤톨".into() };
        assert_eq!(req.target_user_id(), Some(5), "대화가 아니라 회원 앞으로 가야 한다");
        assert_eq!(req.conversation_id(), None, "대화 소속이 없다");

        let accepted =
            ChatEvent::FriendAccepted { target_user_id: 1, from_user_id: 5, from_name: "달래".into() };
        assert_eq!(accepted.target_user_id(), Some(1));
        assert_eq!(accepted.conversation_id(), None);
    }

    #[test]
    fn friend_request_round_trips_as_tagged_json() {
        let event = ChatEvent::FriendRequest { target_user_id: 5, from_user_id: 1, from_name: "밤톨".into() };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"type\":\"friend_request\""), "클라이언트 계약: type 태그 — {json}");
        let back: ChatEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back.target_user_id(), Some(5));
    }
}
