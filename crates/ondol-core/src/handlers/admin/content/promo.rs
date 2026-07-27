//! 팝업·배너 관리 (D-023, D-160 분해).

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter,
};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::domain::access::Capability;
use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::{page_context, render};
use crate::AppState;

bulk_delete_handler!(popups_bulk_delete, crate::entities::popups::Entity, crate::entities::popups::Column, Capability::Promo, "/admin/promo");
bulk_delete_handler!(banners_bulk_delete, crate::entities::banners::Entity, crate::entities::banners::Column, Capability::Promo, "/admin/promo");

// ----- 팝업/배너 관리 (D-023) -----

#[derive(Deserialize)]
pub struct PopupForm {
    pub title: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Deserialize)]
pub struct BannerForm {
    pub title: String,
    pub image_url: String,
    #[serde(default)]
    pub link_url: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

/// 팝업/배너 목록 파라미터: 두 리스트 각각 검색(pq/bq) + 페이지(pp/bp)
#[derive(serde::Deserialize)]
pub struct PromoListQuery {
    pub pq: Option<String>,
    pub pp: Option<i64>,
    pub bq: Option<String>,
    pub bp: Option<i64>,
}

/// GET /admin/promo — 팝업·배너 목록(각각 제목 검색 + 페이지네이션). 등록은 /new로 분리.
pub async fn promo_list(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Promo>,
    axum::extract::Query(params): axum::extract::Query<PromoListQuery>,
) -> Result<Response> {
    let pq = params.pq.unwrap_or_default().trim().to_string();
    let bq = params.bq.unwrap_or_default().trim().to_string();
    let plike = format!("%{pq}%");
    let blike = format!("%{bq}%");

    // 팝업
    #[derive(Serialize, sqlx::FromRow)]
    struct PopupRow {
        id: i64,
        title: String,
        is_active: bool,
    }
    let (ptotal,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM popups WHERE ($1 = '' OR title ILIKE $2)")
            .bind(&pq)
            .bind(&plike)
            .fetch_one(&state.pool)
            .await?;
    let popup_pager = crate::handlers::paginate(params.pp.unwrap_or(1), ptotal, crate::handlers::ADMIN_PER_PAGE);
    let popup_list = sqlx::query_as::<_, PopupRow>(
        "SELECT id, title, is_active FROM popups WHERE ($1 = '' OR title ILIKE $2)
         ORDER BY id DESC LIMIT $3 OFFSET $4",
    )
    .bind(&pq)
    .bind(&plike)
    .bind(popup_pager.per_page)
    .bind(popup_pager.offset)
    .fetch_all(&state.pool)
    .await?;

    // 배너
    #[derive(Serialize, sqlx::FromRow)]
    struct BannerRow {
        id: i64,
        title: String,
        image_url: String,
        link_url: String,
        sort_order: i64,
    }
    let (btotal,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM banners WHERE ($1 = '' OR title ILIKE $2)")
            .bind(&bq)
            .bind(&blike)
            .fetch_one(&state.pool)
            .await?;
    let banner_pager = crate::handlers::paginate(params.bp.unwrap_or(1), btotal, crate::handlers::ADMIN_PER_PAGE);
    let banner_list = sqlx::query_as::<_, BannerRow>(
        "SELECT id, title, image_url, link_url, sort_order FROM banners WHERE ($1 = '' OR title ILIKE $2)
         ORDER BY sort_order, id LIMIT $3 OFFSET $4",
    )
    .bind(&bq)
    .bind(&blike)
    .bind(banner_pager.per_page)
    .bind(banner_pager.offset)
    .fetch_all(&state.pool)
    .await?;

    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("popup_list", &popup_list);
    ctx.insert("banner_list", &banner_list);
    ctx.insert("popup_pager", &popup_pager);
    ctx.insert("banner_pager", &banner_pager);
    ctx.insert("pq", &pq);
    ctx.insert("bq", &bq);
    ctx.insert("pp", &popup_pager.page);
    ctx.insert("bp", &banner_pager.page);
    Ok(render(&state, "admin/promo.html", &ctx)?.into_response())
}

/// GET /admin/promo/popup/new — 새 팝업 등록 폼
pub async fn popup_new_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Promo>) -> Result<Response> {
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/popup_new.html", &ctx)?.into_response())
}

/// GET /admin/promo/banner/new — 새 배너 등록 폼
pub async fn banner_new_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Promo>) -> Result<Response> {
    let ctx = page_context(&state, &session, &Some(user)).await?;
    Ok(render(&state, "admin/banner_new.html", &ctx)?.into_response())
}

pub async fn popup_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Form(form): Form<PopupForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    if !title.is_empty() {
        crate::entities::popups::ActiveModel {
            title: Set(title.to_string()),
            content: Set(crate::handlers::post::sanitize_html(form.content.trim())),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn popup_toggle(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    if let Some(p) = crate::entities::popups::Entity::find_by_id(id).one(&state.db).await? {
        let toggled = !p.is_active;
        let mut am: crate::entities::popups::ActiveModel = p.into();
        am.is_active = Set(toggled);
        am.update(&state.db).await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn popup_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    crate::entities::popups::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/promo"))
}

pub async fn banner_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Form(form): Form<BannerForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    let image = form.image_url.trim();
    if !title.is_empty() && !image.is_empty() {
        crate::entities::banners::ActiveModel {
            title: Set(title.to_string()),
            image_url: Set(image.to_string()),
            link_url: Set(form.link_url.trim().to_string()),
            sort_order: Set(form.sort_order.unwrap_or(0)),
            is_active: Set(true),
            ..Default::default()
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

pub async fn banner_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    crate::entities::banners::Entity::delete_by_id(id).exec(&state.db).await?;
    Ok(Redirect::to("/admin/promo"))
}

/// POST /admin/promo/popup/{id}/edit — 팝업 수정 (D-165).
///
/// 예전에는 수정 라우트가 없어 **지우고 다시 만드는 것이 유일한 방법**이었다.
/// 오타 하나 고치자고 삭제를 거치면 되돌릴 수 없는 실수의 여지가 생긴다.
pub async fn popup_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
    Form(form): Form<PopupForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    if !title.is_empty() {
        sqlx::query("UPDATE popups SET title = $2, content = $3 WHERE id = $1")
            .bind(id)
            .bind(title)
            .bind(form.content.trim())
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}

/// POST /admin/promo/banner/{id}/edit — 배너 수정 (D-165).
pub async fn banner_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Promo>,
    Path(id): Path<i64>,
    Form(form): Form<BannerForm>,
) -> Result<Redirect> {
    let title = form.title.trim();
    if !title.is_empty() {
        sqlx::query(
            "UPDATE banners SET title = $2, image_url = $3, link_url = $4, sort_order = $5 WHERE id = $1",
        )
        .bind(id)
        .bind(title)
        .bind(form.image_url.trim())
        .bind(form.link_url.trim())
        .bind(form.sort_order.unwrap_or(0))
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to("/admin/promo"))
}
