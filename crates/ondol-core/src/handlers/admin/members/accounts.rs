//! 회원 계정 관리 (D-053/D-061, D-160 분해) — 목록·등록·상세·수정·포인트·차단·삭제.
//!
//! 슈퍼관리자 승격(`is_admin`)은 **SuperAdmin 전용**이다 (D-138) — `Members` 권한만 가진
//! 스태프가 자기를 올리는 권한상승 경로가 토글·수정·삭제 세 곳에 있었다.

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

use crate::audit::{self, AuditAction, AuditEntry};
use crate::auth::CurrentUser;
use crate::domain::access::Capability;
use crate::entities::{comments, point_history, posts, users};
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::{points, AppState};

use super::{GroupOpt, MemberRow, MemberUpdateForm, PointForm};

use crate::application::register_member::{RegisterMemberService, RegisterRequest};
use crate::infrastructure::member_repository::SeaOrmMemberRepository;

pub async fn members(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Members>,
    axum::extract::Query(params): axum::extract::Query<crate::handlers::ListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    // 가입 경로 필터 (D-172) — 빈 값이면 전체.
    let filter = SignupFilter {
        channel: params.channel.unwrap_or_default().trim().to_string(),
        provider: params.provider.unwrap_or_default().trim().to_string(),
    };
    members_page(&state, &session, user, &q, &filter, params.page.unwrap_or(1), "").await
}

/// 가입 경로 필터 — 둘 다 빈 문자열이면 조건이 걸리지 않는다(SQL 에서 `$n = ''` 로 흡수).
#[derive(Default)]
pub(super) struct SignupFilter {
    pub channel: String,
    pub provider: String,
}

/// 회원 목록 페이지 렌더 (목록 GET + 등록 실패 시 에러 재렌더 공용 — D-053)
async fn members_page(
    state: &AppState,
    session: &Session,
    user: CurrentUser,
    q: &str,
    filter: &SignupFilter,
    page: i64,
    error: &str,
) -> Result<Response> {
    // 검색: 아이디/닉네임/이메일 (D-043)
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM users u
         WHERE ($1 = '' OR u.username ILIKE $2 OR u.nickname ILIKE $2 OR u.email ILIKE $2)
           AND ($3 = '' OR u.signup_channel = $3)
           AND ($4 = '' OR u.signup_provider = $4)",
    )
    .bind(q)
    .bind(&like)
    .bind(&filter.channel)
    .bind(&filter.provider)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(page, total, crate::handlers::ADMIN_PER_PAGE);
    let member_list = sqlx::query_as::<_, MemberRow>(
        r#"SELECT u.id, u.username, u.nickname, u.email, u.is_admin, u.level, u.point,
                  u.is_dormant, (u.deleted_at IS NOT NULL) AS withdrawing, u.created_at,
                  u.signup_channel, u.signup_provider,
                  (SELECT COUNT(*) FROM posts p WHERE p.user_id = u.id) AS post_count
           FROM users u
           WHERE ($1 = '' OR u.username ILIKE $2 OR u.nickname ILIKE $2 OR u.email ILIKE $2)
             AND ($5 = '' OR u.signup_channel = $5)
             AND ($6 = '' OR u.signup_provider = $6)
           ORDER BY u.id LIMIT $3 OFFSET $4"#,
    )
    .bind(q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .bind(&filter.channel)
    .bind(&filter.provider)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(state, session, &Some(user)).await?;
    ctx.insert("pager", &pager);
    ctx.insert("q", q);
    ctx.insert("members", &member_list);
    ctx.insert("filter_channel", &filter.channel);
    ctx.insert("filter_provider", &filter.provider);
    // 필터 선택지는 **실제로 존재하는 값**만 보여준다 — 파생 사이트가 제공자를 더하면
    // 코드 수정 없이 목록에 나타난다(D-164 확장을 관리 화면이 따라간다).
    let channels: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT signup_channel FROM users ORDER BY 1",
    )
    .fetch_all(&state.pool)
    .await?;
    let providers: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT signup_provider FROM users ORDER BY 1",
    )
    .fetch_all(&state.pool)
    .await?;
    ctx.insert("signup_channels", &channels);
    ctx.insert("signup_providers", &providers);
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
            members_page(&state, &session, user, "", &SignupFilter::default(), 1, &msg).await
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
    let progress = state.promotions().member_progress(id, &ui).await?;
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
        Some(k @ ("merge_self" | "merge_target" | "merge_same" | "merge_staff" | "email_taken" | "email_self")) => {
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
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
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
        // 관리자 경로의 이메일 변경은 확인 링크 없이 즉시 반영한다 (D-306) — 관리자의 변경이 곧 보증이다
        // (오타 정정·메일함 분실 지원). 대신 **자기 이메일은 여기서 못 바꾼다**: 회원과 같은 확인 절차
        // (/profile)를 거치게 해, "관리 화면으로 내 이메일을 남의 주소로" 하는 우회를 막는다.
        let old_email = member.email.clone();
        let email_changed = old_email.trim() != email;
        if email_changed && me.id == id {
            return Ok(Redirect::to(&format!("/admin/members/{id}?error=email_self")));
        }
        let target_name = member.username.clone();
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
        if email_changed {
            // 회원이 걸어 둔 확인 대기도 버린다 — 관리자가 정한 주소를 옛 요청 링크가 뒤엎지 않게.
            sqlx::query("DELETE FROM email_tokens WHERE user_id = $1 AND new_email IS NOT NULL")
                .bind(id)
                .execute(&state.pool)
                .await?;
            let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
            audit::record(
                &state,
                &me,
                AuditEntry {
                    action: AuditAction::MemberEmailChange,
                    target_kind: "member",
                    target_id: Some(id),
                    target_name: &target_name,
                    detail: &format!("{} -> {}", old_email.trim(), email),
                    ip: &ip,
                },
            )
            .await;
        }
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
