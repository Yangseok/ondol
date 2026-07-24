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
        created_at: NotSet, // DB default now()
    };
    if let Err(e) = moderation_events::Entity::insert(am).exec(db).await {
        tracing::warn!(target: "moderation", "조정 이벤트 기록 실패({target_kind}#{target_id}, {action}): {e}");
    }
}

// ----- LLM 제로샷 판정 + 기록 (Phase 2, D-136) -----

/// 학습된 로컬 스팸 모델(Phase 3)을 프로세스 1회만 로드해 캐시. 모델 파일 없으면 None.
fn local_spam_model(model_dir: &str) -> Option<&'static crate::domain::classify::LinearModel> {
    static MODEL: std::sync::OnceLock<Option<crate::domain::classify::LinearModel>> =
        std::sync::OnceLock::new();
    MODEL
        .get_or_init(|| {
            let path = std::path::Path::new(model_dir).join("spam.json");
            let m = crate::domain::classify::LinearModel::load(&path);
            match &m {
                Some(_) => tracing::info!(target: "moderation", "로컬 스팸 분류 모델 로드: {}", path.display()),
                None => tracing::debug!(target: "moderation", "로컬 스팸 모델 없음({}) — LLM 폴백", path.display()),
            }
            m
        })
        .as_ref()
}

/// 새 글/댓글의 스팸 여부를 판정해 **기록만** 한다(차단·삭제 없음). 우선순위:
/// 1) 로컬 학습 모델(Phase 3, `models/spam.json`) — 무료·즉시·오프라인. 있으면 이걸로 종결.
/// 2) 없으면 용도('classify')에 배정된 LLM 제로샷(Phase 2)으로 폴백.
/// - 둘 다 없으면 조용히 skip(기본 OFF, 뼈대 성격 D-026).
/// - 플래그된 경우에만 조정 이벤트로 남긴다(clean 전량 기록은 볼륨 폭증 → 관리자 검토 큐 오염).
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
    // (1) 로컬 학습 모델 우선.
    if let Some(model) = local_spam_model(&state.config.ml_model_dir) {
        let text = format!("{title}\n{body}");
        let p = model.score_text(&text);
        if p >= model.threshold {
            record(
                &state.db, target_kind, target_id, "ml_spam", None, board_id, author_id,
                guest_name, title, body, &format!("linear score={p:.2}"),
            )
            .await;
        }
        return; // 로컬 모델이 있으면 그것으로 종결(LLM 폴백 안 함).
    }

    // (2) 로컬 모델 없음 → LLM 제로샷 폴백.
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
        Ok(_) => return, // 미배정/비활성 → skip(기본 OFF)
        Err(e) => {
            tracing::warn!(target: "moderation", "classify 프리셋 해석 실패: {e}");
            return;
        }
    };

    let text = format!("{title}\n{body}");
    let system = crate::domain::classify::spam_system_prompt();
    let raw = match writer.generate(system, &text, 8).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(target: "moderation", "classify 생성 실패({target_kind}#{target_id}): {e}");
            return;
        }
    };
    let verdict = crate::domain::classify::parse_spam_verdict(&raw);
    if verdict.is_flagged() {
        record(
            &state.db,
            target_kind,
            target_id,
            "llm_spam",
            None,
            board_id,
            author_id,
            guest_name,
            title,
            body,
            &format!("llm score={:.2}", verdict.score),
        )
        .await;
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
}
