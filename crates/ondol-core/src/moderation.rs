//! 조정(moderation) 이벤트 아카이브 — ML 분류·탐지 Phase 0 라벨 보존 (D-136).
//!
//! 글/댓글은 하드 삭제되므로, 삭제 직전 본문 스냅샷과 "누가·왜 지웠는지"를
//! [`entities::moderation_events`]에 남긴다. 이 기록이 나중에 스팸/악성 분류기의 학습 라벨이 된다.
//!
//! - **순수 규칙**(아래 함수들)은 DB 무의존 → 단위 테스트 대상 (D-035/D-103).
//! - **아카이브 쓰기**는 best-effort: 실패해도 삭제 흐름을 막지 않고 로그만 남긴다 (D-102).
use crate::entities::moderation_events;
use sea_orm::{ActiveValue::NotSet, DatabaseConnection, EntityTrait, Set};

// ----- 순수 규칙 (DB 무의존, TDD 대상) -----

/// 삭제 조치의 종류를 판정한다. 작성자 본인 삭제는 라벨 가치가 낮고(그냥 자기 글 회수),
/// 관리자/부관리자 삭제는 "악성 판정"이라는 강한 라벨이다.
pub fn delete_action(actor_is_author: bool) -> &'static str {
    if actor_is_author {
        "author_delete"
    } else {
        "admin_delete"
    }
}

/// 신고 처리 결과를 라벨 문자열로. 스팸 확정만 부정 라벨, 기각은 오신고(정상 쪽 신호).
pub fn report_resolution_action(is_spam: bool) -> &'static str {
    if is_spam {
        "report_spam"
    } else {
        "report_dismiss"
    }
}

/// 이 action이 "악성" 부정 라벨인지. 학습 데이터 추출 시 정답(spam=1) 판정에 쓴다.
///
/// **아직 호출부가 없다** (D-136 Phase 0). 라벨을 *쌓는* 단계까지만 구현했고, 그걸 읽어
/// 학습 데이터를 뽑는 추출기는 Phase 3다. 규칙을 지금 고정해 두는 이유는 `delete_action`·
/// `report_resolution_action` 이 만드는 문자열 집합과 **어긋나면 아카이브가 통째로 무의미**해지기
/// 때문이다 — 그 정합은 아래 테스트가 지킨다. 예전에는 `pub` 이라 dead_code 가 가려져 있었다 (D-161).
#[allow(dead_code)]
pub fn is_negative_label(action: &str) -> bool {
    matches!(action, "admin_delete" | "report_spam")
}

/// reports.resolution 컬럼 값. 미처리는 'pending'.
pub fn resolution_value(is_spam: bool) -> &'static str {
    if is_spam {
        "spam"
    } else {
        "dismissed"
    }
}

/// 채팅 신고 처리 결과 → `chat_reports.status` (§16-2). 게시판 신고(`resolution_value`)와
/// 값 집합이 달라(open/actioned/dismissed vs open/spam/dismissed) 그대로 재사용할 수 없다.
pub fn chat_report_status_value(is_spam: bool) -> &'static str {
    if is_spam {
        "actioned"
    } else {
        "dismissed"
    }
}

/// 자동 태깅 예측을 **채택할지** 판정한다 (D-136 F, 순수 — D-143 에서 추출).
///
/// 세 조건이 함께 걸린다:
/// 1. 확률이 임계값 이상일 것 — 근거 없는 추측으로 카테고리를 오염시키지 않는다
/// 2. 게시판이 실제로 가진 카테고리일 것 — 데모 라벨로 학습된 모델이 엉뚱한 값을 넣지 못하게
/// 3. (호출부) 사용자가 카테고리를 고르지 않았을 것 — **수동 선택은 절대 덮지 않는다**
///
/// 이 판정이 느슨해지면 사용자의 선택을 모델이 밀어내거나, 존재하지 않는 카테고리가 저장된다.
pub fn autotag_accepts(label: &str, prob: f32, allowed: &[String], min_prob: f32) -> bool {
    prob >= min_prob && allowed.iter().any(|c| c == label)
}

/// 자동 태깅 채택 임계 확률 — 낮추면 오분류가 늘고 높이면 대부분 미채택이 된다.
pub const AUTOTAG_MIN_PROB: f32 = 0.5;

// ----- 아카이브 쓰기 (best-effort) -----

/// 조정 이벤트 하나를 기록한다. 실패는 로그만 남기고 삼킨다(삭제 흐름을 막지 않음).
#[allow(clippy::too_many_arguments)]
pub async fn record(
    db: &DatabaseConnection,
    target_kind: &str,
    target_id: i64,
    action: &str,
    actor_id: Option<i64>,
    board_id: Option<i64>,
    author_id: Option<i64>,
    guest_name: &str,
    title: &str,
    body: &str,
    reason: &str,
) {
    let am = moderation_events::ActiveModel {
        id: NotSet,
        target_kind: Set(target_kind.to_string()),
        target_id: Set(target_id),
        action: Set(action.to_string()),
        actor_id: Set(actor_id),
        board_id: Set(board_id),
        author_id: Set(author_id),
        guest_name: Set(guest_name.to_string()),
        title: Set(title.to_string()),
        body: Set(body.to_string()),
        reason: Set(reason.to_string()),
        review: NotSet, // DB default 'pending'
        created_at: NotSet, // DB default now()
    };
    if let Err(e) = moderation_events::Entity::insert(am).exec(db).await {
        tracing::warn!(target: "moderation", "조정 이벤트 기록 실패({target_kind}#{target_id}, {action}): {e}");
    }
}

// ----- LLM 제로샷 판정 + 기록 (Phase 2, D-136) -----

/// 스팸 모델 파일을 프로세스 1회만 로드해 캐시. `text`=해싱(spam.json), `emb`=임베딩(spam_embed.json).
fn load_model_cached(
    dir: &str,
    file: &'static str,
) -> Option<crate::domain::classify::LinearModel> {
    let path = std::path::Path::new(dir).join(file);
    let m = crate::domain::classify::LinearModel::load(&path);
    match &m {
        Some(_) => tracing::info!(target: "moderation", "분류 모델 로드: {}", path.display()),
        None => tracing::debug!(target: "moderation", "분류 모델 없음: {}", path.display()),
    }
    m
}

fn hashing_model(dir: &str) -> Option<&'static crate::domain::classify::LinearModel> {
    static M: std::sync::OnceLock<Option<crate::domain::classify::LinearModel>> =
        std::sync::OnceLock::new();
    M.get_or_init(|| load_model_cached(dir, "spam.json")).as_ref()
}

fn embedding_model(dir: &str) -> Option<&'static crate::domain::classify::LinearModel> {
    static M: std::sync::OnceLock<Option<crate::domain::classify::LinearModel>> =
        std::sync::OnceLock::new();
    M.get_or_init(|| load_model_cached(dir, "spam_embed.json")).as_ref()
}

fn signup_risk_model(dir: &str) -> Option<&'static crate::domain::classify::LinearModel> {
    static M: std::sync::OnceLock<Option<crate::domain::classify::LinearModel>> =
        std::sync::OnceLock::new();
    M.get_or_init(|| load_model_cached(dir, "signup_risk.json")).as_ref()
}

#[cfg(feature = "shop")]
fn order_risk_model(dir: &str) -> Option<&'static crate::domain::classify::LinearModel> {
    static M: std::sync::OnceLock<Option<crate::domain::classify::LinearModel>> =
        std::sync::OnceLock::new();
    M.get_or_init(|| load_model_cached(dir, "order_risk.json")).as_ref()
}

/// 자동 태깅 다중 클래스 모델(autotag.json) 1회 로드 캐시.
fn autotag_model(dir: &str) -> Option<&'static crate::domain::classify::MultiClassTextModel> {
    static M: std::sync::OnceLock<Option<crate::domain::classify::MultiClassTextModel>> =
        std::sync::OnceLock::new();
    M.get_or_init(|| {
        let path = std::path::Path::new(dir).join("autotag.json");
        let m = crate::domain::classify::MultiClassTextModel::load(&path);
        match &m {
            Some(_) => tracing::info!(target: "moderation", "자동 태깅 모델 로드: {}", path.display()),
            None => tracing::debug!(target: "moderation", "자동 태깅 모델 없음: {}", path.display()),
        }
        m
    })
    .as_ref()
}

/// 글의 카테고리를 추천한다(자동 태깅). site_setting `autotag`='on' + `autotag.json` 있고,
/// 예측 라벨이 게시판 카테고리(`allowed`)에 있고 확률 ≥ 0.5일 때만 Some. 그 외 None(수동 유지).
pub async fn suggest_tag(
    state: &crate::AppState,
    title: &str,
    body: &str,
    allowed: &[String],
) -> Option<String> {
    if crate::handlers::setting_value(state, "autotag", "off")
        .await
        .unwrap_or_default()
        != "on"
    {
        return None;
    }
    let model = autotag_model(&state.config.ml_model_dir)?;
    let (label, p) = model.predict_top(&format!("{title}\n{body}"))?;
    if autotag_accepts(&label, p, allowed, AUTOTAG_MIN_PROB) {
        Some(label)
    } else {
        None
    }
}

/// 표 계열 위험 판정(가입·주문)이 켜져 있는지. site_setting `risk_scoring`='on'(기본 off).
async fn risk_scoring_on(state: &crate::AppState) -> bool {
    crate::handlers::setting_value(state, "risk_scoring", "off")
        .await
        .unwrap_or_default()
        == "on"
}

/// 가입 위험(어뷰저) 점수를 매겨 **기록만** 한다(차단·삭제 없음). 표 계열 라이브 배선(D-136).
/// `risk_scoring`='on' + `models/signup_risk.json`이 있을 때만. 플래그 시 target_kind='member'.
pub async fn score_signup_and_record(
    state: &crate::AppState,
    user_id: i64,
    username: &str,
    email: &str,
    signup_ip: &str,
) {
    if !risk_scoring_on(state).await {
        return;
    }
    let Some(model) = signup_risk_model(&state.config.ml_model_dir) else {
        return;
    };
    let mut feats = crate::domain::classify::signup_features(username, email);
    // ip_reuse: 같은 IP에서 가입한 다른 계정 수(D-136 B). 빈 IP는 0.
    let ip_reuse: i64 = if signup_ip.is_empty() {
        0
    } else {
        sqlx::query_as::<_, (i64,)>(
            "SELECT COUNT(*) FROM users WHERE signup_ip = $1 AND id <> $2",
        )
        .bind(signup_ip)
        .bind(user_id)
        .fetch_one(&state.pool)
        .await
        .map(|(n,)| n)
        .unwrap_or(0)
    };
    feats.set("ip_reuse", ip_reuse as f64);
    let p = model.score_tabular(&feats);
    if p >= model.threshold {
        record(
            &state.db, "member", user_id, "ml_risk", None, None, Some(user_id),
            "", username, email, &format!("risk score={p:.2}"),
        )
        .await;
    }
}

/// 이상 주문(사기 의심) 점수를 매겨 **기록만** 한다. `risk_scoring`='on' + `models/order_risk.json` 시.
/// 주문 시점 값을 조회해 특징 구성 → 플래그 시 target_kind='order', action='ml_risk'.
#[cfg(feature = "shop")]
pub async fn score_order_and_record(state: &crate::AppState, order_id: i64, user_id: i64) {
    if !risk_scoring_on(state).await {
        return;
    }
    let Some(model) = order_risk_model(&state.config.ml_model_dir) else {
        return;
    };
    // 주문 시점에 계산 가능한 값들 조회(총액·계정나이·품목수·이전주문수).
    let row: Option<(i64, f64, i64, i64)> = sqlx::query_as(
        r#"SELECT o.total,
                  EXTRACT(EPOCH FROM (now() - u.created_at)) / 86400.0 AS age_days,
                  (SELECT COUNT(*) FROM shop_order_items i WHERE i.order_id = o.id) AS items,
                  (SELECT COUNT(*) FROM shop_orders p WHERE p.user_id = o.user_id AND p.id < o.id) AS prior
           FROM shop_orders o JOIN users u ON u.id = o.user_id
           WHERE o.id = $1"#,
    )
    .bind(order_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((total, age_days, items, prior)) = row else {
        return;
    };
    let feats = crate::domain::classify::order_features(
        total as f64,
        age_days,
        items as f64,
        prior as f64,
    );
    let p = model.score_tabular(&feats);
    if p >= model.threshold {
        let body = format!("₩{total} · {items} items · account {age_days:.0}d · {prior} prior");
        record(
            &state.db, "order", order_id, "ml_risk", None, None, Some(user_id),
            "", "", &body, &format!("risk score={p:.2}"),
        )
        .await;
    }
}

/// 임베딩 경로: embedder 프리셋으로 텍스트를 벡터화 → 임베딩 모델로 점수. 전제 없으면 None.
async fn embedding_score(state: &crate::AppState, text: &str) -> Option<(f64, f64)> {
    let model = embedding_model(&state.config.ml_model_dir)?;
    let preset = crate::ai::resolve_preset(&state.pool, &state.config.app_secret, "embedder")
        .await
        .ok()??;
    let vec = crate::ai::embed(
        &state.http,
        state.config.ai_timeout(),
        &preset.base_url,
        &preset.model,
        &preset.api_key,
        text,
    )
    .await?;
    Some((model.score_vector(&vec), model.threshold))
}

/// LLM 제로샷 경로: classify 프리셋으로 spam/ham 판정. 전제 없으면 None.
async fn llm_score(state: &crate::AppState, text: &str) -> Option<crate::domain::classify::Verdict> {
    let writer = match crate::ai::resolve_writer(
        &state.pool,
        &state.config.app_secret,
        "classify",
        &state.http,
        state.config.ai_timeout(),
    )
    .await
    {
        Ok(Some(w)) if w.is_enabled() => w,
        Ok(_) => return None,
        Err(e) => {
            tracing::warn!(target: "moderation", "classify 프리셋 해석 실패: {e}");
            return None;
        }
    };
    let system = crate::domain::classify::spam_system_prompt();
    match writer.generate(system, text, 8).await {
        Ok(raw) => Some(crate::domain::classify::parse_spam_verdict(&raw)),
        Err(e) => {
            tracing::warn!(target: "moderation", "classify 생성 실패: {e}");
            None
        }
    }
}

/// 텍스트 스팸 점수만 매긴다 — 기록은 호출부가 한다 (D-136 Phase 2, §16-2 확장의 공유 지점).
/// 방식은 관리자가 고른다(site_settings `classify_method`, 기본 off): off | hashing | embedding | llm.
/// 방식이 꺼져 있거나 전제(모델 파일·프리셋)가 없으면 `None`(= 조용히 skip, 기본 OFF, D-026).
async fn score_text(state: &crate::AppState, text: &str) -> Option<(bool, &'static str, String)> {
    use crate::domain::classify::ClassifyMethod;
    let method = ClassifyMethod::parse(
        &crate::handlers::setting_value(state, "classify_method", "off")
            .await
            .unwrap_or_default(),
    );
    match method {
        ClassifyMethod::Off => None,
        ClassifyMethod::Hashing => {
            let model = hashing_model(&state.config.ml_model_dir)?;
            let p = model.score_text(text);
            Some((p >= model.threshold, "ml_spam", format!("hashing score={p:.2}")))
        }
        ClassifyMethod::Embedding => {
            let (p, thr) = embedding_score(state, text).await?;
            Some((p >= thr, "ml_spam", format!("embedding score={p:.2}")))
        }
        ClassifyMethod::Llm => {
            let v = llm_score(state, text).await?;
            Some((v.is_flagged(), "llm_spam", format!("llm score={:.2}", v.score)))
        }
    }
}

/// 새 글/댓글의 스팸 여부를 판정해 **기록만** 한다(차단·삭제 없음).
/// - 플래그된 경우에만 조정 이벤트로 남긴다(clean 전량 기록은 검토 큐 오염).
/// - best-effort: 실패는 로그만. 호출 측은 `tokio::spawn`으로 요청 흐름을 막지 않는다.
#[allow(clippy::too_many_arguments)]
pub async fn classify_and_record(
    state: &crate::AppState,
    target_kind: &str,
    target_id: i64,
    board_id: Option<i64>,
    author_id: Option<i64>,
    guest_name: &str,
    title: &str,
    body: &str,
) {
    let text = format!("{title}\n{body}");
    let Some((flagged, action, detail)) = score_text(state, &text).await else {
        return;
    };
    if flagged {
        record(
            &state.db, target_kind, target_id, action, None, board_id, author_id,
            guest_name, title, body, &detail,
        )
        .await;
    }
}

/// 새 채팅 메시지의 스팸 여부를 판정한다. 플래그되면 [`flag_chat_message`]로 기록 + 신고
/// 큐 등재까지 이어간다 (§16-2, D-136 연결).
///
/// best-effort: 실패는 로그만. 호출 측은 `tokio::spawn`으로 전송 흐름을 막지 않는다.
pub async fn classify_chat_message_and_record(
    state: &crate::AppState,
    conversation_id: i64,
    message_id: i64,
    sender_id: i64,
    content: &str,
) {
    let Some((flagged, action, detail)) = score_text(state, content).await else {
        return;
    };
    if flagged {
        flag_chat_message(state, conversation_id, message_id, sender_id, content, action, &detail).await;
    }
}

/// 플래그된 채팅 메시지의 기록 + **신고 큐 등재**. 판정(`score_text`, 모델 로딩이 필요해
/// 통합 테스트로 결정적으로 재현하기 어렵다)과 분리해 이 함수만 직접 테스트할 수 있게 한다 —
/// 판정 자체의 정확성은 `domain::classify` 단위 테스트의 몫이다.
///
/// 게시판과 다른 점: 채팅은 열람 자체가 프라이버시 경계라(D-198) 관리자가 내용을 볼 방법이
/// 스냅샷 기반 신고 큐(`/admin/chat/reports`)뿐이다 — `moderation_events`에만 남기면 아무도
/// 못 본다. 사람 신고(`ChatModerationService::report`)와 달리 신고한 사람이 없으므로
/// 참여자 검사·중복 검사는 적용하지 않는다 — `chat_reports.reporter_id = NULL`이 "시스템이
/// 등재했다"는 뜻이다(`moderation_events.actor_id`도 같은 관례).
#[allow(clippy::too_many_arguments)]
pub async fn flag_chat_message(
    state: &crate::AppState,
    conversation_id: i64,
    message_id: i64,
    sender_id: i64,
    content: &str,
    action: &str,
    detail: &str,
) {
    record(
        &state.db, "chat_message", message_id, action, None, None, Some(sender_id), "", "", content, detail,
    )
    .await;

    use crate::application::moderation_chat::ChatModerationRepository;
    use crate::infrastructure::moderation_chat_repository::chat_moderation_repository;
    let repo = chat_moderation_repository(state.pool.clone());
    let snapshot = match repo
        .snapshot_around(conversation_id, Some(message_id), crate::domain::chat::REPORT_SNAPSHOT_CONTEXT)
        .await
    {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(target: "moderation", "채팅 신고 자동 등재 — 스냅샷 조회 실패: {e:?}");
            return;
        }
    };
    let snapshot_json = serde_json::to_value(&snapshot).unwrap_or(serde_json::json!([]));
    let result = sqlx::query(
        "INSERT INTO chat_reports (reporter_id, reported_user_id, conversation_id, message_id, reason, detail, snapshot)
         VALUES (NULL, $1, $2, $3, 'spam', $4, $5)",
    )
    .bind(sender_id)
    .bind(conversation_id)
    .bind(message_id)
    .bind(detail)
    .bind(snapshot_json)
    .execute(&state.pool)
    .await;
    if let Err(e) = result {
        tracing::warn!(target: "moderation", "채팅 신고 자동 등재 실패: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_delete_is_negative_label() {
        assert_eq!(delete_action(false), "admin_delete");
        assert!(is_negative_label(delete_action(false)));
    }

    #[test]
    fn author_self_delete_is_not_a_spam_label() {
        assert_eq!(delete_action(true), "author_delete");
        assert!(!is_negative_label(delete_action(true)));
    }

    #[test]
    fn report_spam_is_negative_dismiss_is_not() {
        assert_eq!(report_resolution_action(true), "report_spam");
        assert_eq!(report_resolution_action(false), "report_dismiss");
        assert!(is_negative_label("report_spam"));
        assert!(!is_negative_label("report_dismiss"));
    }

    #[test]
    fn resolution_column_values() {
        assert_eq!(resolution_value(true), "spam");
        assert_eq!(resolution_value(false), "dismissed");
    }

    #[test]
    fn chat_report_status_column_values() {
        assert_eq!(chat_report_status_value(true), "actioned");
        assert_eq!(chat_report_status_value(false), "dismissed");
    }

    // ── 자동 태깅 채택 규칙 (D-136 F / D-143) ─────────────────────────────
    // D-136 이 ~380줄을 추가하는 동안 이 영역에 테스트가 없었다. 채택 규칙이 느슨해지면
    // 모델이 사용자의 선택을 밀어내거나 존재하지 않는 카테고리를 저장한다.

    fn cats() -> Vec<String> {
        vec!["질문".into(), "후기".into(), "공지".into()]
    }

    #[test]
    fn autotag_accepts_confident_and_known_label() {
        assert!(autotag_accepts("질문", 0.9, &cats(), AUTOTAG_MIN_PROB));
        assert!(autotag_accepts("질문", AUTOTAG_MIN_PROB, &cats(), AUTOTAG_MIN_PROB), "임계값과 같으면 채택");
    }

    #[test]
    fn autotag_rejects_low_confidence() {
        assert!(!autotag_accepts("질문", 0.49, &cats(), AUTOTAG_MIN_PROB));
    }

    #[test]
    fn autotag_rejects_label_the_board_does_not_have() {
        // 데모 라벨로 학습된 모델이 게시판에 없는 카테고리를 넣지 못하게 한다
        assert!(!autotag_accepts("잡담", 0.99, &cats(), AUTOTAG_MIN_PROB));
    }

    #[test]
    fn autotag_rejects_everything_when_board_has_no_categories() {
        assert!(!autotag_accepts("질문", 1.0, &[], AUTOTAG_MIN_PROB));
    }

    // ── 라벨 규칙의 상호 정합 ─────────────────────────────────────────────

    #[test]
    fn every_delete_and_report_action_has_a_defined_polarity() {
        // `is_negative_label` 이 판정하는 집합과 생성되는 action 문자열이 어긋나면
        // 학습 라벨이 조용히 빠진다(정답이 없는 이벤트가 쌓인다).
        assert!(is_negative_label(delete_action(false)), "관리자 삭제는 부정 라벨");
        assert!(!is_negative_label(delete_action(true)), "본인 삭제는 부정 라벨 아님");
        assert!(is_negative_label(report_resolution_action(true)), "스팸 확정은 부정 라벨");
        assert!(!is_negative_label(report_resolution_action(false)), "기각은 부정 라벨 아님");
    }

    #[test]
    fn resolution_value_pairs_with_report_action() {
        // 같은 판정(is_spam)에서 나온 두 값이 서로 다른 방향을 가리키면 검토 화면과
        // 재학습 SQL 이 어긋난다.
        for is_spam in [true, false] {
            let action = report_resolution_action(is_spam);
            let value = resolution_value(is_spam);
            assert_eq!(
                is_negative_label(action),
                value == "spam",
                "is_spam={is_spam} 에서 action({action})과 resolution({value})의 방향이 달라졌다"
            );
        }
    }

    #[test]
    fn chat_report_status_pairs_with_report_action() {
        for is_spam in [true, false] {
            let action = report_resolution_action(is_spam);
            let value = chat_report_status_value(is_spam);
            assert_eq!(
                is_negative_label(action),
                value == "actioned",
                "is_spam={is_spam} 에서 action({action})과 chat 상태({value})의 방향이 달라졌다"
            );
        }
    }
}
