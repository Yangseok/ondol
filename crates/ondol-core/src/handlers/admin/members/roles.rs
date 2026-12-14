//! 권한 그룹(RBAC) 관리 (D-048/D-049, D-160 분해) — 역할 CRUD + 회원 그룹 배정.
//!
//! **자기가 가진 권한만 부여할 수 있다** (D-059/D-138) — `write_role_caps` 는 액터 보유
//! 권한으로 거르고 기존 상위 권한은 보존한다. 그러지 않으면 역할 편집이 곧 권한상승이다.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::audit::{self, AuditAction, AuditEntry};
use crate::auth::CurrentUser;
use crate::domain::access::Capability;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;


// ----- 회원 메일 발송 -----

#[derive(Serialize)]
struct GroupView {
    id: i64,
    name: String,
    rank: i64,
    is_system: bool,
    member_count: i64,
    caps: Vec<String>, // 권한 라벨
}

/// 권한 (id, 표시명) — 표시명은 카탈로그 `cap.<id>` (D-093, 도메인 label()은 ko 폴백 참고용)
fn all_caps(state: &AppState, lang: &str) -> Vec<(String, String)> {
    state
        .capabilities
        .iter()
        .map(|c| {
            let key = format!("cap.{}", c.as_str());
            (c.as_str().to_string(), crate::i18n::translate(lang, &key))
        })
        .collect()
}

pub async fn roles_page(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Roles>) -> Result<Response> {
    #[derive(sqlx::FromRow)]
    struct GRow {
        id: i64,
        name: String,
        rank: i64,
        is_system: bool,
        member_count: i64,
    }
    let rows: Vec<GRow> = sqlx::query_as(
        r#"SELECT g.id, g.name, g.rank, g.is_system,
                  (SELECT COUNT(*) FROM user_groups ug WHERE ug.group_id = g.id) AS member_count
           FROM member_groups g ORDER BY g.sort_order, g.rank, g.id"#,
    )
    .fetch_all(&state.pool)
    .await?;
    let cap_rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT group_id, capability FROM member_group_caps")
            .fetch_all(&state.pool)
            .await?;
    let groups: Vec<GroupView> = rows
        .into_iter()
        .map(|g| GroupView {
            caps: cap_rows
                .iter()
                .filter(|(gid, _)| *gid == g.id)
                .filter_map(|(_, c)| crate::domain::access::parse(&state.capabilities, c).map(|c| c.as_str().to_string()))
                .collect(),
            id: g.id,
            name: g.name,
            rank: g.rank,
            is_system: g.is_system,
            member_count: g.member_count,
        })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    let ui = crate::handlers::ui_lang(&state, &session).await;
    ctx.insert("groups", &groups);
    ctx.insert("all_caps", &all_caps(&state, &ui));
    Ok(render(&state, "admin/roles.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct RoleForm {
    pub name: String,
    #[serde(default)]
    pub rank: String,
    #[serde(default)]
    pub caps: Vec<String>,
}

/// 그룹의 관리 권한을 기록한다.
///
/// **액터가 보유한 권한만 기록한다** (D-138) — 슈퍼관리자는 예외.
/// 자신에게 없는 권한을 그룹에 심는 것은 지연된 권한상승이다("역할관리" 권한만 가진 스태프가
/// `superadmin` 권한을 가진 그룹을 만들어 두는 식). 그룹 *배정*은 `actor_may_grant_group`이
/// 이미 같은 원칙으로 막고 있었는데, 그룹 *정의* 경로만 비어 있었다.
///
/// 기존 권한 중 액터가 만질 수 없는 것은 **그대로 보존**한다 — 그러지 않으면 권한이 좁은 액터가
/// 그룹을 저장하는 것만으로 상위 권한을 지워버린다(권한상승의 반대 방향).
async fn write_role_caps(
    state: &AppState,
    actor: &CurrentUser,
    group_id: i64,
    caps: &[String],
) -> Result<()> {
    let is_super = actor.has(Capability::SuperAdmin);
    let existing: Vec<String> =
        sqlx::query_scalar("SELECT capability FROM member_group_caps WHERE group_id = $1")
            .bind(group_id)
            .fetch_all(&state.pool)
            .await?;
    // 액터가 보유하지 않은 기존 권한 = 건드릴 수 없는 권한 → 유지 대상
    let preserved: Vec<String> = if is_super {
        Vec::new()
    } else {
        existing
            .into_iter()
            .filter(|c| crate::domain::access::parse(&state.capabilities, c).map(|cap| !actor.has(cap)).unwrap_or(true))
            .collect()
    };

    sqlx::query("DELETE FROM member_group_caps WHERE group_id = $1")
        .bind(group_id)
        .execute(&state.pool)
        .await?;

    let submitted = caps.iter().filter_map(|c| crate::domain::access::parse(&state.capabilities, c));
    let mut to_write: Vec<String> = preserved;
    for c in submitted {
        // 액터가 보유하지 않은 권한은 조용히 버린다(슈퍼관리자는 전부 허용)
        if is_super || actor.has(c) {
            to_write.push(c.as_str().to_string());
        } else {
            tracing::warn!(
                actor = actor.id,
                group = group_id,
                capability = c.as_str(),
                "보유하지 않은 권한을 그룹에 부여하려는 시도 — 무시"
            );
        }
    }
    to_write.sort();
    to_write.dedup();
    let audit_detail = format!("권한: [{}]", to_write.join(", "));
    for cap in &to_write {
        sqlx::query("INSERT INTO member_group_caps (group_id, capability) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(group_id)
            .bind(cap)
            .execute(&state.pool)
            .await?;
    }
    // 감사 (D-138) — 그룹 권한 변경은 위임 관리의 근간이라 변경 결과를 남긴다.
    // 두 호출부(생성/수정)가 공유하도록 여기서 기록한다.
    let gname: String = sqlx::query_scalar("SELECT name FROM member_groups WHERE id = $1")
        .bind(group_id)
        .fetch_optional(&state.pool)
        .await?
        .unwrap_or_default();
    audit::record(
        state,
        actor,
        AuditEntry {
            action: AuditAction::RoleCapsChange,
            target_kind: "group",
            target_id: Some(group_id),
            target_name: &gname,
            detail: &audit_detail,
            ip: "",
        },
    )
    .await;
    Ok(())
}

pub async fn role_create(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: me, .. }: RequireCap<caps::Roles>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<RoleForm>,
) -> Result<Redirect> {
    let name = form.name.trim();
    if name.is_empty() {
        return Ok(Redirect::to("/admin/roles"));
    }
    let rank = form.rank.trim().parse::<i64>().unwrap_or(2).clamp(1, 10);
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO member_groups (name, rank) VALUES ($1, $2)
         ON CONFLICT (name) DO UPDATE SET rank = EXCLUDED.rank RETURNING id",
    )
    .bind(name)
    .bind(rank)
    .fetch_one(&state.pool)
    .await?;
    write_role_caps(&state, &me, id, &form.caps).await?;
    Ok(Redirect::to("/admin/roles"))
}

pub async fn role_update(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: me, .. }: RequireCap<caps::Roles>,
    Path(id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<RoleForm>,
) -> Result<Redirect> {
    let rank = form.rank.trim().parse::<i64>().unwrap_or(2).clamp(1, 10);
    // 시스템 그룹은 이름 변경 불가(권한/순위만)
    sqlx::query("UPDATE member_groups SET rank = $1, name = CASE WHEN is_system THEN name ELSE $2 END WHERE id = $3")
        .bind(rank)
        .bind(form.name.trim())
        .bind(id)
        .execute(&state.pool)
        .await?;
    write_role_caps(&state, &me, id, &form.caps).await?;
    Ok(Redirect::to("/admin/roles"))
}

pub async fn role_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Roles>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    // 외부 앱의 로그인 허용 그룹으로 쓰이는 그룹은 지우지 않는다 (D-304) — 지우면 그 앱의
    // 허용 목록이 비어 "제한 없음"이 된다(직원 전용 앱이 모두에게 열림). FK 도 RESTRICT 로 막는다.
    sqlx::query(
        "DELETE FROM member_groups WHERE id = $1 AND NOT is_system
           AND NOT EXISTS (SELECT 1 FROM api_client_login_groups WHERE group_id = $1)",
    )
        .bind(id)
        .execute(&state.pool)
        .await?;
    Ok(Redirect::to("/admin/roles"))
}

#[derive(Deserialize)]
pub struct MemberGroupsForm {
    #[serde(default)]
    pub groups: Vec<i64>,
}

/// POST /admin/members/{id}/groups — 회원의 그룹 배정 (회원 관리 권한)
pub async fn member_groups_update(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: actor, .. }: RequireCap<caps::Members>,
    Path(id): Path<i64>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<MemberGroupsForm>,
) -> Result<Redirect> {
    // 권한상승 차단: 액터가 부여 가능한 그룹만 변경한다. 부여 불가(상위 권한) 그룹의
    // 기존 배정은 건드리지 않고 보존한다(스코프 밖 임명을 박탈하지도, 신설하지도 못함).
    let existing: Vec<i64> = sqlx::query_scalar("SELECT group_id FROM user_groups WHERE user_id = $1")
        .bind(id)
        .fetch_all(&state.pool)
        .await?;
    let mut final_groups: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for gid in &existing {
        if !actor_may_grant_group(&state, &actor, *gid).await? {
            final_groups.insert(*gid); // 스코프 밖 기존 그룹 보존
        }
    }
    for gid in &form.groups {
        if actor_may_grant_group(&state, &actor, *gid).await? {
            final_groups.insert(*gid);
        }
    }
    sqlx::query("DELETE FROM user_groups WHERE user_id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    for gid in &final_groups {
        sqlx::query("INSERT INTO user_groups (user_id, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(gid)
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to(&format!("/admin/members/{id}")))
}

/// 액터가 부여(배정)해도 되는 그룹인가 — 권한상승 차단(보안).
/// 슈퍼관리자가 아니면, 그룹이 가진 **모든 관리 권한**을 액터도 보유해야 한다.
/// (자신에게 없는 권한을 남에게 주는 것 = 권한상승. 권한 없는 콘텐츠 그룹은 누구나 배정 가능.)
/// 액터가 이 그룹을 **부여해도 되는지** (D-059) — 그룹이 가진 권한을 액터가 전부
/// 보유해야 부여할 수 있다. 역할 화면과 등업 화면이 공유하는 권한상승 차단선이라
/// `pub(super)` 로 열어 둔다 — 두 곳이 각자 판정하면 한쪽만 느슨해진다.
pub(super) async fn actor_may_grant_group(state: &AppState, actor: &CurrentUser, group_id: i64) -> Result<bool> {
    if actor.has(Capability::SuperAdmin) {
        return Ok(true);
    }
    let caps: Vec<String> =
        sqlx::query_scalar("SELECT capability FROM member_group_caps WHERE group_id = $1")
            .bind(group_id)
            .fetch_all(&state.pool)
            .await?;
    Ok(caps
        .iter()
        .all(|c| crate::domain::access::parse(&state.capabilities, c).map(|cap| actor.has(cap)).unwrap_or(true)))
}
