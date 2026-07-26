use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::application::register_member::{RegisterMemberService, RegisterRequest};
use crate::audit::{self, AuditAction, AuditEntry};
use crate::auth::CurrentUser;
use crate::domain::access::Capability;
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::entities::{
    comments, point_history, posts,
    users,
};
use crate::error::Result;
use crate::{points, AppState};
use crate::handlers::{page_context, render};
use crate::handlers::guard::{caps, RequireCap};

/// 그룹 선택 드롭다운 옵션 — 회원 상세(그룹 배정)와 등업 규칙 화면이 공유한다.
#[derive(Serialize, sqlx::FromRow)]
struct GroupOpt {
    id: i64,
    name: String,
    rank: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct MemberRow {
    id: i64,
    username: String,
    nickname: String,
    email: String,
    is_admin: bool,
    level: i64,
    point: i64,
    is_dormant: bool,
    withdrawing: bool,
    created_at: DateTime<Utc>,
    post_count: i64,
}

#[derive(Deserialize)]
pub struct MemberUpdateForm {
    pub nickname: String,
    pub email: String,
    #[serde(default)]
    pub is_admin: Option<String>,
    // 순위(레벨)는 그룹 배정으로 관리한다 (D-048) — level 필드 폐지
    /// 차단 (D-021)
    #[serde(default)]
    pub is_blocked: Option<String>,
}

#[derive(Deserialize)]
pub struct PointForm {
    pub amount: i64,
    pub reason: String,
}

pub async fn members(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Members>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    members_page(&state, &session, user, &q, params.page.unwrap_or(1), "").await
}

/// 회원 목록 페이지 렌더 (목록 GET + 등록 실패 시 에러 재렌더 공용 — D-053)
async fn members_page(
    state: &AppState,
    session: &Session,
    user: CurrentUser,
    q: &str,
    page: i64,
    error: &str,
) -> Result<Response> {
    // 검색: 아이디/닉네임/이메일 (D-043)
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM users u
         WHERE ($1 = '' OR u.username ILIKE $2 OR u.nickname ILIKE $2 OR u.email ILIKE $2)",
    )
    .bind(q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(page, total, crate::handlers::ADMIN_PER_PAGE);
    let member_list = sqlx::query_as::<_, MemberRow>(
        r#"SELECT u.id, u.username, u.nickname, u.email, u.is_admin, u.level, u.point,
                  u.is_dormant, (u.deleted_at IS NOT NULL) AS withdrawing, u.created_at,
                  (SELECT COUNT(*) FROM posts p WHERE p.user_id = u.id) AS post_count
           FROM users u
           WHERE ($1 = '' OR u.username ILIKE $2 OR u.nickname ILIKE $2 OR u.email ILIKE $2)
           ORDER BY u.id LIMIT $3 OFFSET $4"#,
    )
    .bind(q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(state, session, &Some(user)).await?;
    ctx.insert("pager", &pager);
    ctx.insert("q", q);
    ctx.insert("members", &member_list);
    if !error.is_empty() {
        ctx.insert("error", error);
    }
    Ok(render(state, "admin/members.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct MemberCreateForm {
    pub username: String,
    pub password: String,
    pub nickname: String,
    #[serde(default)]
    pub email: String,
}

/// 관리자 회원 등록 (D-053) — 공개 가입과 동일한 유스케이스를 재사용하되,
/// 이메일 인증 없이(email_verified=true) 즉시 활성 회원으로 만든다.
pub async fn member_create(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Members>,
    Form(form): Form<MemberCreateForm>,
) -> Result<Response> {
    let service = RegisterMemberService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let request = RegisterRequest {
        username: form.username.clone(),
        password: form.password.clone(),
        password2: form.password.clone(),
        nickname: form.nickname.clone(),
        email: form.email.clone(),
        email_verified: true,
    };
    match service.register(request).await? {
        Ok(_) => Ok(Redirect::to("/admin/members").into_response()),
        Err(e) => {
            let lang = crate::handlers::ui_lang(&state, &session).await;
            let msg = crate::i18n::translate(&lang, crate::handlers::user::reg_error_key(&e));
            members_page(&state, &session, user, "", 1, &msg).await
        }
    }
}

#[derive(Deserialize)]
pub struct DetailParams {
    #[serde(default)]
    pub msg: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

pub async fn member_detail(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Members>,
    Path(id): Path<i64>,
    axum::extract::Query(params): axum::extract::Query<DetailParams>,
) -> Result<Response> {
    let Some(member) = users::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/members").into_response());
    };
    let history = point_history::Entity::find()
        .filter(point_history::Column::UserId.eq(id))
        .order_by_desc(point_history::Column::Id)
        .limit(30)
        .all(&state.db)
        .await?;
    let post_cnt = posts::Entity::find()
        .filter(posts::Column::UserId.eq(id))
        .count(&state.db)
        .await?;
    let comment_cnt = comments::Entity::find()
        .filter(comments::Column::UserId.eq(id))
        .count(&state.db)
        .await?;

    // 그룹 배정 (D-048): 전체 그룹 + 이 회원이 속한 그룹 id
    let all_groups: Vec<GroupOpt> = sqlx::query_as(
        "SELECT id, name, rank FROM member_groups ORDER BY sort_order, rank, id",
    )
    .fetch_all(&state.pool)
    .await?;
    let member_group_ids: Vec<i64> =
        sqlx::query_scalar("SELECT group_id FROM user_groups WHERE user_id = $1")
            .bind(id)
            .fetch_all(&state.pool)
            .await?;

    // 등업 진행 현황 + 이력 (D-058)
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let progress = crate::application::promote_member::member_progress(&state, id, &ui).await?;
    #[derive(Serialize, sqlx::FromRow)]
    struct PromoHist {
        kind: String,
        note: String,
        group_name: String,
        created_at: DateTime<Utc>,
    }
    let promo_history: Vec<PromoHist> = sqlx::query_as(
        r#"SELECT h.kind, h.note, COALESCE(g.name, '(삭제된 그룹)') AS group_name, h.created_at
           FROM promotion_history h LEFT JOIN member_groups g ON g.id = h.group_id
           WHERE h.user_id = $1 ORDER BY h.id DESC LIMIT 20"#,
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("member", &member);
    ctx.insert("point_history", &history);
    ctx.insert("member_posts", &post_cnt);
    ctx.insert("member_comments", &comment_cnt);
    ctx.insert("all_groups", &all_groups);
    ctx.insert("member_group_ids", &member_group_ids);
    ctx.insert("promo_progress", &progress);
    ctx.insert("promo_history", &promo_history);
    // 병합 결과 안내 (D-088)
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let message = match params.msg.as_deref() {
        Some("merged") => crate::i18n::translate(&ui, "adm.msg.merged"),
        _ => String::new(),
    };
    let error = match params.error.as_deref() {
        Some(k @ ("merge_self" | "merge_target" | "merge_same" | "merge_staff" | "email_taken")) => {
            crate::i18n::translate(&ui, &format!("adm.err.{k}"))
        }
        _ => String::new(),
    };
    if !message.is_empty() {
        ctx.insert("message", &message);
    }
    if !error.is_empty() {
        ctx.insert("error", &error);
    }
    Ok(render(&state, "admin/member_detail.html", &ctx)?.into_response())
}

pub async fn member_update(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: me, .. }: RequireCap<caps::Members>,
    Path(id): Path<i64>,
    Form(form): Form<MemberUpdateForm>,
) -> Result<Redirect> {
    let Some(member) = users::Entity::find_by_id(id).one(&state.db).await? else {
        return Ok(Redirect::to("/admin/members"));
    };
    let nickname = form.nickname.trim();
    if !nickname.is_empty() {
        // 이메일 유일성 (D-147) — DB 부분 유니크 인덱스와 같은 기준(대소문자 무시, 빈 값 제외).
        // 검사 없이 저장하면 제약 위반이 500 으로 튀어 관리자가 이유를 알 수 없다.
        let email = form.email.trim();
        if !email.is_empty() {
            let taken: Option<(i64,)> = sqlx::query_as(
                "SELECT id FROM users WHERE lower(email) = lower($1) AND id <> $2 LIMIT 1",
            )
            .bind(email)
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
            if taken.is_some() {
                return Ok(Redirect::to(&format!("/admin/members/{id}?error=email_taken")));
            }
        }
        let mut am: users::ActiveModel = member.into();
        am.nickname = Set(nickname.to_string());
        am.email = Set(email.to_string());
        // 순위(레벨)는 그룹 배정으로 관리한다 (D-048) — 직접 입력 폐지
        // 본인의 관리자 권한 해제/차단 불가 (잠금 방지)
        if me.id != id {
            // `is_admin`은 모든 Capability를 함의하므로(=슈퍼관리자) 부여·회수는 슈퍼관리자만 (D-138).
            // 그룹 배정이 `actor_may_grant_group`으로 막고 있는 권한상승을 이 경로가 우회했다 —
            // "회원관리" 권한만 가진 스태프가 부계정을 슈퍼관리자로 올릴 수 있었다.
            if me.has(Capability::SuperAdmin) {
                am.is_admin = Set(form.is_admin.is_some());
            }
            am.is_blocked = Set(form.is_blocked.is_some());
        }
        am.update(&state.db).await?;
    }
    Ok(Redirect::to(&format!("/admin/members/{}", id)))
}

pub async fn member_point(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: me, .. }: RequireCap<caps::Members>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<PointForm>,
) -> Result<Redirect> {
    if let Some(target) = users::Entity::find_by_id(id).one(&state.db).await? {
        // 포인트 사유는 표시 시점 번역 인코딩(D-093): 자유 입력은 pt.admin_adjust의 파라미터로.
        let reason = if form.reason.trim().is_empty() {
            "pt.admin_grant".to_string()
        } else {
            format!("pt.admin_adjust\u{1f}{}", form.reason.trim())
        };
        points::give(&state.db, id, form.amount, &reason).await?;
        // 감사 (D-138) — 금전(포인트) 수동 증감은 행위자와 사유를 남긴다
        let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
        audit::record(
            &state,
            &me,
            AuditEntry {
                action: AuditAction::PointAdjust,
                target_kind: "member",
                target_id: Some(id),
                target_name: &target.username,
                detail: &format!("{:+} / 사유: {}", form.amount, form.reason.trim()),
                ip: &ip,
            },
        )
        .await;
    }
    Ok(Redirect::to(&format!("/admin/members/{}", id)))
}

pub async fn member_toggle_admin(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: me, .. }: RequireCap<caps::Members>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    // `is_admin` 부여는 곧 슈퍼관리자 승격이다 — 슈퍼관리자만 (D-138).
    // 본인 예외(`me.id != id`)는 부계정을 만들면 우회되므로 잠금 방지 용도로만 유효하다.
    if me.id != id && me.has(Capability::SuperAdmin) {
        if let Some(target) = users::Entity::find_by_id(id).one(&state.db).await? {
            let toggled = !target.is_admin;
            let tname = target.username.clone();
            let mut am: users::ActiveModel = target.into();
            am.is_admin = Set(toggled);
            am.update(&state.db).await?;
            // 감사 (D-138) — 되돌리기 어렵고 분쟁 소지가 큰 조작은 행위자를 남긴다
            let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
            audit::record(
                &state,
                &me,
                AuditEntry {
                    action: if toggled { AuditAction::AdminGrant } else { AuditAction::AdminRevoke },
                    target_kind: "member",
                    target_id: Some(id),
                    target_name: &tname,
                    detail: if toggled { "관리자 권한 부여" } else { "관리자 권한 회수" },
                    ip: &ip,
                },
            )
            .await;
        }
    }
    Ok(Redirect::to("/admin/members"))
}

pub async fn member_delete(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { user: me, .. }: RequireCap<caps::Members>,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if me.id != id {
        // 관리자 계정 삭제는 슈퍼관리자만 (D-138) — "회원관리" 권한만으로 상위 권한자를
        // 지울 수 있으면 위임 관리 모델(D-048)이 무너진다(권한상승의 반대 방향 공격).
        let target_is_admin = users::Entity::find_by_id(id)
            .one(&state.db)
            .await?
            .map(|u| u.is_admin)
            .unwrap_or(false);
        if target_is_admin && !me.has(Capability::SuperAdmin) {
            return Ok(Redirect::to(&format!("/admin/members/{id}")));
        }
        let tname = users::Entity::find_by_id(id)
            .one(&state.db)
            .await?
            .map(|u| u.username)
            .unwrap_or_default();
        // 회원의 글/댓글/알림/포인트 내역은 FK ON DELETE CASCADE로 함께 삭제된다.
        users::Entity::delete_by_id(id).exec(&state.db).await?;
        let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
        audit::record(
            &state,
            &me,
            AuditEntry {
                action: AuditAction::MemberDelete,
                target_kind: "member",
                target_id: Some(id),
                target_name: &tname,
                detail: "관리자 강제 삭제(연관 데이터 CASCADE)",
                ip: &ip,
            },
        )
        .await;
    }
    Ok(Redirect::to("/admin/members"))
}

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
fn all_caps(lang: &str) -> Vec<(String, String)> {
    crate::domain::access::ALL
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
                .filter_map(|(_, c)| c.parse::<Capability>().ok().map(|c| c.as_str().to_string()))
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
    ctx.insert("all_caps", &all_caps(&ui));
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
            .filter(|c| c.parse::<Capability>().map(|cap| !actor.has(cap)).unwrap_or(true))
            .collect()
    };

    sqlx::query("DELETE FROM member_group_caps WHERE group_id = $1")
        .bind(group_id)
        .execute(&state.pool)
        .await?;

    let submitted = caps.iter().filter_map(|c| c.parse::<Capability>().ok());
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
    sqlx::query("DELETE FROM member_groups WHERE id = $1 AND NOT is_system")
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
async fn actor_may_grant_group(state: &AppState, actor: &CurrentUser, group_id: i64) -> Result<bool> {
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
        .all(|c| c.parse::<Capability>().map(|cap| actor.has(cap)).unwrap_or(true)))
}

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
        if let Err(e) = crate::application::promote_member::evaluate(&state, uid).await {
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
    use crate::application::merge_member::{merge, MergeError};
    match merge(&state, id, target_id).await? {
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
    crate::application::promote_member::revoke_manual(&state, id, form.group_id).await?;
    Ok(Redirect::to(&format!("/admin/members/{id}")))
}

/// 수동 그룹 부여: 권한상승 차단(표현 계층 책임)만 하고, 기록 규칙(user_groups +
/// history + 알림)은 자동 등업과 공유하는 유스케이스에 위임한다 (D-084 규칙 단일화).
async fn grant_group(state: &AppState, actor: &CurrentUser, user_id: i64, group_id: i64, note: &str) -> Result<()> {
    if !actor_may_grant_group(state, actor, group_id).await? {
        return Ok(());
    }
    crate::application::promote_member::grant_manual(state, user_id, group_id, note).await?;
    Ok(())
}

// ----- FAQ 관리 (D-022) -----


// ── 감사 로그 조회 (D-138) ────────────────────────────────────────────────────

#[derive(Serialize, sqlx::FromRow)]
struct AuditRow {
    id: i64,
    actor_name: String,
    action: String,
    target_kind: String,
    target_id: Option<i64>,
    target_name: String,
    detail: String,
    ip: String,
    created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
pub struct AuditQuery {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub page: Option<i64>,
}

/// GET /admin/audit — 권한·금전 조작 이력.
///
/// 기록만 있고 볼 수 없으면 감사가 아니다 — 목록·조작종류 필터·페이지네이션을 갖춘다.
/// 열람은 `Roles`(권한 관리) 권한 — 감사 대상이 권한·금전이므로 회원관리보다 좁게 잡는다.
pub async fn audit_log(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Roles>,
    axum::extract::Query(q): axum::extract::Query<AuditQuery>,
) -> Result<Response> {
    let action = q.action.unwrap_or_default();
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM admin_audit_log WHERE ($1 = '' OR action = $1)",
    )
    .bind(&action)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(q.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, AuditRow>(
        "SELECT id, actor_name, action, target_kind, target_id, target_name, detail, ip, created_at
         FROM admin_audit_log
         WHERE ($1 = '' OR action = $1)
         ORDER BY id DESC LIMIT $2 OFFSET $3",
    )
    .bind(&action)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("entries", &rows);
    ctx.insert("pager", &pager);
    ctx.insert("action", &action);
    ctx.insert(
        "actions",
        &[
            "admin_grant",
            "admin_revoke",
            "member_delete",
            "member_merge",
            "point_adjust",
            "role_caps_change",
        ],
    );
    Ok(render(&state, "admin/audit.html", &ctx)?.into_response())
}
