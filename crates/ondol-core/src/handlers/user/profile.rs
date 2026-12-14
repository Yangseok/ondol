//! 프로필 (D-162 분해) — 공개 프로필·내 정보 수정·탈퇴·아바타.
//!
//! 공개 프로필(`/user/{id}`, D-133)과 내 프로필은 **보이는 범위가 다르다** —
//! 공개는 게시판 목록 노출 규칙(D-019)을 그대로 따른 글 목록까지, 내 것은 포인트 이력까지.

use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::current_user;
use crate::entities::{point_history, users};
use crate::error::Result;
use crate::handlers::guard;
use crate::handlers::{page_context, render, setting_value, ui_lang};
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::AppState;

use super::{DeleteForm, ProfileForm};
use crate::application::manage_member::{
    UpdateProfileRequest, UpdateProfileService, WithdrawProof, WithdrawService,
};

/// 공개 회원 프로필 (D-133) — `/user/{id}` : 그 회원이 쓴 **공개** 글을 모아 보여준다.
/// 게시판 목록 노출 규칙(D-019)과 같은 기준(방문자 등급 ≥ 게시판 목록등급, 비밀·임시 제외).
/// 노출 판정은 순수 도메인(`domain::profile::is_public_post`)이 단일 소스이며 SQL이 이를 반영한다.
pub async fn public_profile(
    State(state): State<AppState>,
    session: Session,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Response> {
    let viewer = current_user(&state.db, &session).await?;
    let viewer_level = crate::auth::level_of(&viewer);

    let Some(target) = users::Entity::find_by_id(id).one(&state.db).await? else {
        let ui = ui_lang(&state, &session).await;
        return Err(crate::error::AppError::not_found(crate::i18n::translate(
            &ui,
            "profile_public.not_found_member",
        )));
    };

    // 그 회원의 공개 글 — 방문자 등급이 게시판 목록등급 이상 + 비밀/임시 제외 (도메인 규칙과 동일).
    #[derive(serde::Serialize, sqlx::FromRow)]
    struct ProfilePostRow {
        id: i64,
        title: String,
        board_slug: String,
        board_name: String,
        category: String,
        likes: i64,
        comment_count: i64,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let lang = crate::handlers::ui_lang(&state, &session).await;
    let posts = sqlx::query_as::<_, ProfilePostRow>(&format!(
        r#"SELECT p.id, p.title, b.slug AS board_slug, {bname} AS board_name, p.category, p.likes,
                  (SELECT COUNT(*) FROM comments c WHERE c.post_id = p.id) AS comment_count,
                  p.created_at
           FROM posts p JOIN boards b ON b.id = p.board_id{bjoin}
           WHERE p.user_id = $1 AND b.list_level <= $2 AND b.audience = 'site'
             AND NOT p.is_secret AND NOT p.is_draft
           ORDER BY p.id DESC LIMIT 100"#,
        bname = crate::handlers::localize::BOARD_NAME,
        bjoin = crate::handlers::localize::board_join(3)
    ))
    .bind(target.id)
    .bind(viewer_level)
    .bind(&lang)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &viewer).await?;
    #[derive(serde::Serialize)]
    struct ProfileUser {
        id: i64,
        nickname: String,
        avatar: Option<String>,
        created_at: chrono::DateTime<chrono::FixedOffset>,
        level: i64,
    }
    ctx.insert(
        "profile",
        &ProfileUser {
            id: target.id,
            nickname: target.nickname.clone(),
            avatar: if target.avatar.is_empty() { None } else { Some(target.avatar.clone()) },
            created_at: target.created_at,
            level: target.level,
        },
    );
    ctx.insert("post_count", &posts.len());
    ctx.insert("profile_posts", &posts);
    // 등급 라벨 (D-046)
    ctx.insert("level_label", &crate::permissions::level_label(target.level));
    Ok(render(&state, "profile_public.html", &ctx)?.into_response())
}

async fn profile_page(state: &AppState, session: &Session, me: users::Model, error: &str, message: &str) -> Result<Response> {
    let history = point_history::Entity::find()
        .filter(point_history::Column::UserId.eq(me.id))
        .order_by_desc(point_history::Column::Id)
        .limit(20)
        .all(&state.db)
        .await?;
    let cu = current_user_view(&me);
    // 다음 등급까지 진행 현황 (D-058)
    let ui = ui_lang(state, session).await;
    let promo_progress = state.promotions().member_progress(me.id, &ui).await?;
    // 소셜 로그인 연결 현황 (D-087 #3): 연결 목록 + 아직 연결 안 한 활성 제공자
    #[derive(serde::Serialize, sqlx::FromRow)]
    struct IdentityRow {
        provider: String,
        email: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    #[derive(serde::Serialize)]
    struct IdentityView {
        provider: String,
        label: String,
        email: String,
        created_at: chrono::DateTime<chrono::Utc>,
    }
    let identities: Vec<IdentityView> = sqlx::query_as::<_, IdentityRow>(
        "SELECT provider, email, created_at FROM user_identities WHERE user_id = $1 ORDER BY id",
    )
    .bind(me.id)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|i| IdentityView {
        label: crate::handlers::social::provider_label(state, &i.provider)
            .map(str::to_string)
            .unwrap_or_else(|| i.provider.clone()),
        provider: i.provider,
        email: i.email,
        created_at: i.created_at,
    })
    .collect();
    let linkable: Vec<(String, &'static str)> = crate::handlers::social::enabled_providers(state)
        .into_iter()
        .filter(|(id, _)| !identities.iter().any(|i| &i.provider == id))
        .collect();

    let mut ctx = page_context(state, session, &Some(cu)).await?;
    ctx.insert("me", &me);
    ctx.insert("point_history", &history);
    ctx.insert("promo_progress", &promo_progress);
    ctx.insert("social_identities", &identities);
    // 탈퇴 폼이 **이 계정이 실제로 가진 수단만** 보여주도록 (D-175).
    // 소셜 가입 회원에게 비밀번호 칸을 내밀면, 그들은 알 수 없는 값을 요구받는 셈이다.
    let has_local_password: bool = sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>(
        "SELECT password_set_at FROM users WHERE id = $1",
    )
    .bind(me.id)
    .fetch_optional(&state.pool)
    .await?
    .flatten()
    .is_some();
    ctx.insert("has_local_password", &has_local_password);
    // 소셜 재인증을 막 마치고 돌아왔는가 — 표식은 세션에 있고 여기서는 **소비하지 않는다**
    // (실제 소비는 탈퇴 POST 에서 한다. 화면 렌더가 증빙을 태우면 새로고침 한 번에 사라진다).
    ctx.insert(
        "reauth_ok",
        &session
            .get::<(i64, String, String, i64)>(crate::handlers::social::REAUTH_KEY)
            .await
            .unwrap_or(None)
            .is_some_and(|(uid, _, _, _)| uid == me.id),
    );
    ctx.insert("social_linkable", &linkable);
    // 확인 대기 중인 새 이메일 (D-306) — 링크를 누르기 전까지 me.email 은 기존 주소다.
    ctx.insert("pending_email", &super::email_change::pending_email(state, me.id).await?);
    if !error.is_empty() {
        ctx.insert("error", error);
    }
    if !message.is_empty() {
        ctx.insert("message", message);
    }
    Ok(render(state, "profile.html", &ctx)?.into_response())
}

fn current_user_view(u: &users::Model) -> crate::auth::CurrentUser {
    crate::auth::CurrentUser {
        id: u.id,
        username: u.username.clone(),
        nickname: u.nickname.clone(),
        is_admin: u.is_admin,
        level: if u.is_admin { 10 } else { u.level.clamp(1, 10) },
        caps: Vec::new(), // 표시용(프로필 등) — 권한 검사는 current_user() 경유
        managed_boards: Vec::new(),
    }
}

#[derive(Deserialize)]
pub struct ProfileParams {
    pub error: Option<String>,
    pub msg: Option<String>,
}

pub async fn profile_form(
    State(state): State<AppState>,
    session: Session,
    guard::Member(u): guard::Member,
    axum::extract::Query(params): axum::extract::Query<ProfileParams>,
) -> Result<Response> {
    let me = users::Entity::find_by_id(u.id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
    // 아바타 업로드 실패 사유 표시 — 문구는 카탈로그 키(profile.err/msg.*, D-093)
    let ui = ui_lang(&state, &session).await;
    let error = match params.error.as_deref() {
        Some(
            k @ ("avatar_type" | "avatar_size" | "avatar_none" | "social_last" | "social_taken" | "email_wait"
            | "email_no_pending"),
        ) => {
            crate::i18n::translate(&ui, &format!("profile.err.{k}"))
        }
        _ => String::new(),
    };
    let message = match params.msg.as_deref() {
        Some(
            k @ ("avatar" | "social_linked" | "social_joined" | "social_unlinked" | "social_already" | "email_resent"
            | "email_cancelled" | "email_changed"),
        ) => {
            crate::i18n::translate(&ui, &format!("profile.msg.{k}"))
        }
        _ => String::new(),
    };
    profile_page(&state, &session, me, &error, &message).await
}

pub async fn profile_update(
    State(state): State<AppState>,
    session: Session,
    guard::Member(u): guard::Member,
    Form(form): Form<ProfileForm>,
) -> Result<Response> {

    // 검증/중복/갱신은 유스케이스에 위임 (DDD, D-036)
    let service = UpdateProfileService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let result = service
        .update(UpdateProfileRequest {
            user_id: u.id,
            current_password: form.current_password.clone(),
            nickname: form.nickname.clone(),
            email: form.email.clone(),
            new_password: form.new_password.clone(),
            new_password2: form.new_password2.clone(),
        })
        .await?;

    // 비밀번호를 바꿨으면 받아 둔 재인증도 낡은 증거가 된다 (D-176) — 그 자리에서 버린다.
    // 다른 기기의 변경은 `take_reauth` 가 DB 상태로 잡지만, 같은 세션이면 바뀐 즉시 지우는 편이
    // 정직하다(화면이 "본인 확인됨"을 계속 보여주다 제출 순간 거부되는 것보다 낫다).
    if result.is_ok() && !form.new_password.is_empty() {
        crate::handlers::social::drop_reauth(&session).await?;
    }

    // 렌더용으로 (성공 시 갱신된) 회원 정보를 읽는다
    let me = users::Entity::find_by_id(u.id)
        .one(&state.db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
    let ui = ui_lang(&state, &session).await;
    match result {
        Ok(updated) => {
            let mut msg = crate::i18n::translate(&ui, "profile.msg.updated");
            // 새 이메일은 아직 저장되지 않았다 (D-306) — 확인 메일을 보내고 그 사실을 알린다.
            if let Some(new_email) = updated.verify_email {
                super::email_change::start_email_change(&state, me.id, &me.nickname, &new_email, &ui).await?;
                msg.push(' ');
                msg.push_str(&crate::i18n::translate(&ui, "profile.msg.email_pending").replace("{email}", &new_email));
            }
            profile_page(&state, &session, me, "", &msg).await
        }
        Err(e) => {
            profile_page(&state, &session, me, &crate::i18n::translate(&ui, profile_error_key(&e)), "").await
        }
    }
}

/// 도메인 계정 오류 → 프로필 화면 안내 문구
fn profile_error_key(e: &crate::domain::member::AccountError) -> &'static str {
    use crate::domain::member::AccountError::*;
    match e {
        WrongPassword => "profile.err.wrong_password",
        NoReauthMethod => "profile.err.no_reauth",
        EmptyNickname => "auth.err.nickname_empty",
        DuplicateNickname => "profile.err.duplicate_nickname",
        ShortNewPassword => "profile.err.new_password_short",
        NewPasswordMismatch => "profile.err.new_password_mismatch",
        InvalidEmail => "profile.err.email_invalid",
        EmailTaken => "profile.err.email_taken",
    }
}

pub async fn profile_delete(
    State(state): State<AppState>,
    session: Session,
    guard::Member(u): guard::Member,
    Form(form): Form<DeleteForm>,
) -> Result<Response> {
    // 탈퇴 유예 (D-023): grace > 0이면 소프트 삭제(유예 중 로그인하면 철회), 0이면 즉시 삭제
    let grace: i64 = setting_value(&state, "withdraw_grace_days", "7")
        .await?
        .parse()
        .unwrap_or(7);

    // 재인증 증빙을 고른다 (D-175) — 소셜 전용 계정은 비밀번호를 낼 수 없다.
    // 소셜 증빙은 **콜백이 identity 소유를 확인하고 세션에 남긴 표식**이 있어야만 성립한다.
    let proof = if form.method == "social" {
        match crate::handlers::social::take_reauth(&state, &session, u.id).await? {
            true => WithdrawProof::Social,
            // 표식이 없거나 남의 것이면 비밀번호 경로로 떨어뜨린다(빈 비밀번호 → 실패).
            false => WithdrawProof::Password(String::new()),
        }
    } else {
        WithdrawProof::Password(form.password.clone())
    };

    // 재인증 + 소프트/하드 삭제는 유스케이스에 위임 (DDD, D-036)
    let service = WithdrawService::new(SeaOrmMemberRepository::new(state.db.clone()));
    match service.withdraw(u.id, proof, grace).await? {
        Ok(()) => {
            session.flush().await?;
            Ok(Redirect::to("/").into_response())
        }
        Err(e) => {
            let me = users::Entity::find_by_id(u.id)
                .one(&state.db)
                .await?
                .ok_or_else(|| anyhow::anyhow!("회원 정보가 없습니다"))?;
            let ui = ui_lang(&state, &session).await;
            // 재인증 수단이 아예 없는 계정에는 "비밀번호가 틀렸다"고 하면 안 된다 —
            // 있지도 않은 비밀번호를 계속 찾게 된다. 비밀번호 설정을 안내한다.
            let key = match e {
                crate::domain::member::AccountError::NoReauthMethod => "profile.err.no_reauth",
                _ => "profile.err.withdraw_password",
            };
            profile_page(&state, &session, me, &crate::i18n::translate(&ui, key), "").await
        }
    }
}

// ----- 프로필 이미지 업로드 (D-020) -----

pub async fn avatar_upload(
    State(state): State<AppState>,
    _session: Session,
    guard::Member(u): guard::Member,
    mut multipart: axum::extract::Multipart,
) -> Result<Redirect> {
    let mut data: Option<(String, axum::body::Bytes)> = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.name() == Some("avatar") {
            let name = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    data = Some((name, bytes));
                }
            }
        }
    }
    let Some((filename, bytes)) = data else {
        return Ok(Redirect::to("/profile?error=avatar_none"));
    };
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if !["jpg", "jpeg", "png", "gif", "webp"].contains(&ext.as_str()) {
        return Ok(Redirect::to("/profile?error=avatar_type"));
    }
    if bytes.len() > 8 * 1024 * 1024 {
        return Ok(Redirect::to("/profile?error=avatar_size"));
    }
    // 용도별 하위 폴더 (D-027): 프로필 이미지는 avatar/. 과거 루트 저장 파일도 상대경로라 호환
    let stored = format!("avatar/{}.{}", uuid::Uuid::new_v4(), ext);
    state.files.save(&stored, &bytes).await?;

    if let Some(me) = users::Entity::find_by_id(u.id).one(&state.db).await? {
        let old = me.avatar.clone();
        let mut am: users::ActiveModel = me.into();
        am.avatar = Set(stored);
        am.update(&state.db).await?;
        if !old.is_empty() {
            let _ = state.files.delete(&old).await;
        }
    }
    Ok(Redirect::to("/profile?msg=avatar"))
}
