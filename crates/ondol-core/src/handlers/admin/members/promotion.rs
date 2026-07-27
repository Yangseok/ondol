//! 자동 등업 관리 (D-058, D-160 분해) — 규칙 CRUD·재평가·수동 승급/강등·계정 병합.
//!
//! 판정은 순수 도메인(`domain::promotion`), 적용은 유스케이스(`state.promotions()`)가 한다.
//! 여기는 폼을 받아 넘기고 감사 기록을 남기는 얇은 컨트롤러다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::audit::{self, AuditAction, AuditEntry};
use crate::auth::CurrentUser;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

use super::roles::actor_may_grant_group;
use super::GroupOpt;

// ----- 자동 등업 관리 (D-058) -----

/// GET /admin/promotions — 규칙 목록 + 승인 대기 큐(auto=false) + 그룹 드롭다운.
pub async fn promotions_page(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Members>) -> Result<Response> {
    #[derive(Serialize, sqlx::FromRow)]
    struct RuleRow {
        id: i64,
        target_group_id: i64,
        group_name: String,
        target_rank: i64,
        min_points: i64,
        min_posts: i64,
        min_comments: i64,
        min_days: i64,
        is_active: bool,
        auto: bool,
    }
    let rules: Vec<RuleRow> = sqlx::query_as(
        r#"SELECT pr.id, pr.target_group_id, g.name AS group_name, g.rank AS target_rank,
                  pr.min_points, pr.min_posts, pr.min_comments, pr.min_days, pr.is_active, pr.auto
           FROM promotion_rules pr JOIN member_groups g ON g.id = pr.target_group_id
           ORDER BY g.rank, pr.sort_order, pr.id"#,
    )
    .fetch_all(&state.pool)
    .await?;

    // 규칙이 아직 없는 그룹만 "규칙 추가" 드롭다운에 (그룹당 규칙 1개, UNIQUE)
    let group_opts: Vec<GroupOpt> = sqlx::query_as(
        r#"SELECT id, name, rank FROM member_groups
           WHERE id NOT IN (SELECT target_group_id FROM promotion_rules)
           ORDER BY rank, sort_order, id"#,
    )
    .fetch_all(&state.pool)
    .await?;

    // 승인 대기 큐: auto=false 규칙의 4조건을 충족하지만 아직 해당 등급 미만인 회원
    #[derive(Serialize, sqlx::FromRow)]
    struct Pending {
        user_id: i64,
        username: String,
        nickname: String,
        group_id: i64,
        group_name: String,
    }
    let pending: Vec<Pending> = sqlx::query_as(
        r#"SELECT u.id AS user_id, u.username, u.nickname,
                  g.id AS group_id, g.name AS group_name
           FROM promotion_rules pr
           JOIN member_groups g ON g.id = pr.target_group_id
           JOIN users u ON TRUE
           WHERE pr.is_active AND NOT pr.auto
             AND u.point >= pr.min_points
             AND (SELECT COUNT(*) FROM posts p WHERE p.user_id = u.id) >= pr.min_posts
             AND (SELECT COUNT(*) FROM comments c WHERE c.user_id = u.id) >= pr.min_comments
             AND GREATEST(0, EXTRACT(DAY FROM (now() - u.created_at))) >= pr.min_days
             AND g.rank > COALESCE((SELECT MAX(g2.rank) FROM user_groups ug
                   JOIN member_groups g2 ON g2.id = ug.group_id WHERE ug.user_id = u.id), 1)
           ORDER BY g.rank DESC, u.id
           LIMIT 200"#,
    )
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("rules", &rules);
    ctx.insert("group_opts", &group_opts);
    ctx.insert("pending", &pending);
    Ok(render(&state, "admin/promotions.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct PromotionForm {
    #[serde(default)]
    pub target_group_id: String,
    #[serde(default)]
    pub min_points: String,
    #[serde(default)]
    pub min_posts: String,
    #[serde(default)]
    pub min_comments: String,
    #[serde(default)]
    pub min_days: String,
    #[serde(default)]
    pub auto: Option<String>,
    #[serde(default)]
    pub is_active: Option<String>,
}

fn parse_nonneg(s: &str) -> i64 {
    s.trim().parse::<i64>().unwrap_or(0).max(0)
}

/// POST /admin/promotions — 규칙 생성/수정(그룹당 1개, target_group_id 기준 upsert).
pub async fn promotion_save(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: actor, .. }: RequireCap<caps::Members>,
    Form(form): Form<PromotionForm>,
) -> Result<Redirect> {
    let Some(gid) = form.target_group_id.trim().parse::<i64>().ok() else {
        return Ok(Redirect::to("/admin/promotions"));
    };
    // 권한상승 차단: 자동 부여될 대상 그룹을 액터가 부여할 수 있어야 규칙 생성 허용
    if !actor_may_grant_group(&state, &actor, gid).await? {
        return Ok(Redirect::to("/admin/promotions"));
    }
    sqlx::query(
        r#"INSERT INTO promotion_rules (target_group_id, min_points, min_posts, min_comments, min_days, auto, is_active)
           VALUES ($1, $2, $3, $4, $5, $6, $7)
           ON CONFLICT (target_group_id) DO UPDATE SET
             min_points = EXCLUDED.min_points, min_posts = EXCLUDED.min_posts,
             min_comments = EXCLUDED.min_comments, min_days = EXCLUDED.min_days,
             auto = EXCLUDED.auto, is_active = EXCLUDED.is_active"#,
    )
    .bind(gid)
    .bind(parse_nonneg(&form.min_points))
    .bind(parse_nonneg(&form.min_posts))
    .bind(parse_nonneg(&form.min_comments))
    .bind(parse_nonneg(&form.min_days))
    .bind(form.auto.is_some())
    .bind(form.is_active.is_some())
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/promotions"))
}

/// POST /admin/promotions/{id}/delete
pub async fn promotion_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Members>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    sqlx::query("DELETE FROM promotion_rules WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/promotions"))
}

/// POST /admin/promotions/reevaluate — 전체 회원 재평가(규칙 변경 후 소급 적용).
pub async fn promotion_reevaluate(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Members>,
) -> Result<Redirect> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM users WHERE deleted_at IS NULL")
        .fetch_all(&state.pool)
        .await?;
    for uid in ids {
        if let Err(e) = state.promotions().evaluate(uid).await {
            tracing::warn!("[promotion] 재평가 실패(user {}): {}", uid, e.message);
        }
    }
    Ok(Redirect::to("/admin/promotions"))
}

#[derive(Deserialize)]
pub struct ManualGroupForm {
    pub group_id: i64,
}

/// POST /admin/promotions/approve — 승인 큐에서 수동 승급(관리자 확인).
pub async fn promotion_approve(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: actor, .. }: RequireCap<caps::Members>,
    Path(user_id): Path<i64>,
    Form(form): Form<ManualGroupForm>,
) -> Result<Redirect> {
    grant_group(&state, &actor, user_id, form.group_id, "관리자 승인 등업").await?;
    Ok(Redirect::to("/admin/promotions"))
}

/// 회원 상세에서 수동 승급. POST /admin/members/{id}/promote
pub async fn member_promote(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: actor, .. }: RequireCap<caps::Members>,
    Path(id): Path<i64>,
    Form(form): Form<ManualGroupForm>,
) -> Result<Redirect> {
    grant_group(&state, &actor, id, form.group_id, "관리자 수동 등업").await?;
    Ok(Redirect::to(&format!("/admin/members/{id}")))
}

#[derive(Deserialize)]
pub struct MergeForm {
    /// 존속(흡수) 계정의 아이디
    pub target: String,
}

/// 계정 병합 (D-088, Discourse Transfer & Delete 대응). POST /admin/members/{id}/merge
/// {id}(중복 계정)의 글·댓글·포인트·소셜 연결을 target 아이디 계정으로 이관 후 {id} 삭제.
pub async fn member_merge(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: actor, .. }: RequireCap<caps::Members>,
    Path(id): Path<i64>,
    Form(form): Form<MergeForm>,
) -> Result<Redirect> {
    let back = |key: &str| Redirect::to(&format!("/admin/members/{id}?error={key}"));
    if id == actor.id {
        return Ok(back("merge_self")); // 본인 계정을 병합(삭제) 대상으로 지정 불가
    }
    let target: Option<(i64,)> = sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(form.target.trim())
        .fetch_optional(&state.pool)
        .await?;
    let Some((target_id,)) = target else {
        return Ok(back("merge_target"));
    };
    use crate::application::merge_member::MergeError;
    match state.merges().merge(id, target_id).await? {
        Ok(summary) => {
            tracing::info!(
                "[merge] {}(#{id}) → #{target_id}: 글 {} 댓글 {} 포인트 {} (by {})",
                summary.source_username, summary.posts, summary.comments, summary.points, actor.username
            );
            // 감사 (D-138) — 병합은 원 계정이 사라지므로 되돌릴 수 없다
            audit::record(
                &state,
                &actor,
                AuditEntry {
                    action: AuditAction::MemberMerge,
                    target_kind: "member",
                    target_id: Some(target_id),
                    target_name: &summary.source_username,
                    detail: &format!(
                        "#{id}({}) → #{target_id} / 글 {} 댓글 {} 포인트 {}",
                        summary.source_username, summary.posts, summary.comments, summary.points
                    ),
                    ip: "",
                },
            )
            .await;
            Ok(Redirect::to(&format!("/admin/members/{target_id}?msg=merged")))
        }
        Err(MergeError::SameAccount) => Ok(back("merge_same")),
        Err(MergeError::NotFound) => Ok(back("merge_target")),
        Err(MergeError::SourceIsStaff) => Ok(back("merge_staff")),
    }
}

/// 회원 상세에서 수동 강등. POST /admin/members/{id}/demote
pub async fn member_demote(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: actor, .. }: RequireCap<caps::Members>,
    Path(id): Path<i64>,
    Form(form): Form<ManualGroupForm>,
) -> Result<Redirect> {
    // 스코프 밖(상위 권한) 그룹은 강등으로 박탈할 수 없다(권한상승/사보타주 차단)
    if !actor_may_grant_group(&state, &actor, form.group_id).await? {
        return Ok(Redirect::to(&format!("/admin/members/{id}")));
    }
    // 시스템 그룹이라도 회원에서 제거는 허용(그룹 자체 삭제와 다름) — 기록 규칙은 유스케이스에
    state.promotions().revoke_manual(id, form.group_id).await?;
    Ok(Redirect::to(&format!("/admin/members/{id}")))
}

/// 수동 그룹 부여: 권한상승 차단(표현 계층 책임)만 하고, 기록 규칙(user_groups +
/// history + 알림)은 자동 등업과 공유하는 유스케이스에 위임한다 (D-084 규칙 단일화).
async fn grant_group(state: &AppState, actor: &CurrentUser, user_id: i64, group_id: i64, note: &str) -> Result<()> {
    if !actor_may_grant_group(state, actor, group_id).await? {
        return Ok(());
    }
    state.promotions().grant_manual(user_id, group_id, note).await?;
    Ok(())
}

// ----- FAQ 관리 (D-022) -----
