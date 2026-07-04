use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, EntityTrait,
};
use serde::Deserialize;
use tower_sessions::Session;

use crate::auth::{current_user, CurrentUser};
use crate::entities::site_settings;
use crate::error::Result;
use crate::AppState;

// 테마는 전부 패키지(themes/<id>/) — 내장 색상 테마(default/dark/forest)도 패키지로 이관됨 (D-066).
// 활성/검증/목록은 installed_themes()를 단일 기준으로 쓴다.

/// 특정 관리 권한 보유자만 통과 (D-048). 슈퍼관리자/is_admin은 모든 권한.
pub async fn require_cap(
    state: &AppState,
    session: &Session,
    cap: crate::domain::access::Capability,
) -> Result<Option<CurrentUser>> {
    let user = current_user(&state.db, session).await?;
    match user {
        Some(u) if u.has(cap) => Ok(Some(u)),
        _ => Ok(None),
    }
}

/// 설치된 스킨 패키지 목록 (D-066): `skins_dir` 하위에서 `templates/board.html`을 가진 디렉터리.
/// 반환 `(id, 표시이름)` — `skin.toml`의 `name = "..."` 있으면 사용, 없으면 id.
pub fn installed_skins(state: &AppState) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&state.config.skins_dir) else {
        return out;
    };
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.join("templates").join("board.html").is_file() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let name = std::fs::read_to_string(dir.join("skin.toml"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("name") && l.contains('='))
                    .and_then(|l| l.split('=').nth(1))
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push((id, name));
    }
    out.sort();
    out
}

/// 설치된 테마 패키지 목록 (D-066): `themes_dir` 하위에서 `theme.toml`을 가진 디렉터리.
/// 반환 `(id, 표시이름)` — `theme.toml`의 `name = "..."` 있으면 사용, 없으면 id.
pub fn installed_themes(state: &AppState) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&state.config.themes_dir) else {
        return out;
    };
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.join("theme.toml").is_file() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let name = std::fs::read_to_string(dir.join("theme.toml"))
            .ok()
            .and_then(|t| {
                t.lines()
                    .map(str::trim)
                    .find(|l| l.starts_with("name") && l.contains('='))
                    .and_then(|l| l.split('=').nth(1))
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push((id, name));
    }
    out.sort();
    out
}

/// 체크박스 일괄 삭제 공용 폼 (ids 다중값)
#[derive(Deserialize)]
pub struct IdsForm {
    #[serde(default)]
    pub ids: Vec<i64>,
}

/// 관리자 목록의 체크박스 일괄 삭제 핸들러를 생성한다.
/// 권한 확인 → 선택 id를 `delete_many` → 목록으로 복귀하는 동일 골격을 한 줄로 선언한다.
/// (파일/추가 정리가 필요한 boards·posts·shop_products는 전용 핸들러를 유지한다.)
macro_rules! bulk_delete_handler {
    ($name:ident, $entity:ty, $col:ty, $cap:expr, $redirect:literal) => {
        pub async fn $name(
            State(state): State<AppState>,
            session: Session,
            axum_extra::extract::Form(form): axum_extra::extract::Form<$crate::handlers::admin::IdsForm>,
        ) -> $crate::error::Result<Redirect> {
            if $crate::handlers::admin::require_cap(&state, &session, $cap)
                .await?
                .is_none()
            {
                return Ok(Redirect::to("/"));
            }
            if !form.ids.is_empty() {
                <$entity>::delete_many()
                    .filter(<$col>::Id.is_in(form.ids))
                    .exec(&state.db)
                    .await?;
            }
            Ok(Redirect::to($redirect))
        }
    };
}

/// site_settings 단일 키 upsert (관리 화면 공용)
pub(super) async fn upsert_setting(state: &AppState, key: &str, value: &str) -> Result<()> {
    match site_settings::Entity::find_by_id(key.to_string()).one(&state.db).await? {
        Some(row) => {
            let mut am: site_settings::ActiveModel = row.into();
            am.value = Set(value.to_string());
            am.update(&state.db).await?;
        }
        None => {
            site_settings::ActiveModel {
                key: Set(key.to_string()),
                value: Set(value.to_string()),
            }
            .insert(&state.db)
            .await?;
        }
    }
    Ok(())
}


mod overview;
mod structure;
mod members;
mod content;
mod settings;
mod shop;
pub use overview::*;
pub use structure::*;
pub use members::*;
pub use content::*;
pub use settings::*;
pub use shop::*;


/// 관리자 라우트 — `core_router()`가 merge한다 (라우트 분산).
/// 관리자 화면 중 담당 핸들러가 다른 모듈에 있는 것들은 그 모듈의 `routes()`에 있다:
/// wiki 승인 큐(wiki.rs), AI 모델/작성기(ai.rs), 테마·스킨(appearance.rs),
/// 업로드 관리(files.rs), API 오버사이트(api/mod.rs).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/admin", get(dashboard))
        .route("/admin/visitors", get(visitors_page))
        // 상점 관리 (D-032)
        .route("/admin/shop/products/bulk-delete", post(shop_products_bulk_delete))
        .route("/admin/shop/products", get(shop_products))
        .route("/admin/shop/products/new", get(shop_product_new_form).post(shop_product_create))
        .route("/admin/shop/products/{id}/edit", get(shop_product_edit_form).post(shop_product_edit))
        .route("/admin/shop/products/{id}/delete", post(shop_product_delete))
        .route("/admin/shop/products/{id}/options", post(shop_option_create))
        .route("/admin/shop/options/{id}/edit", post(shop_option_edit))
        .route("/admin/shop/options/{id}/delete", post(shop_option_delete))
        .route("/admin/shop/categories", post(shop_category_create))
        .route("/admin/shop/categories/{id}/delete", post(shop_category_delete))
        .route("/admin/shop/orders", get(shop_orders))
        .route("/admin/shop/orders/{id}/status", post(shop_order_status))
        // 게시판/그룹/메뉴
        .route("/admin/boards", get(boards))
        .route("/admin/boards/bulk-delete", post(boards_bulk_delete))
        .route("/admin/boards/new", get(board_new_form).post(board_create))
        .route("/admin/boards/{id}/edit", get(board_edit_form).post(board_edit))
        .route("/admin/boards/{id}/delete", post(board_delete))
        .route("/admin/groups", get(groups).post(group_create))
        .route("/admin/groups/{id}/edit", post(group_edit))
        .route("/admin/groups/{id}/delete", post(group_delete))
        .route("/admin/groups/bulk-delete", post(groups_bulk_delete))
        .route("/admin/menus", get(menus_page).post(menu_create))
        .route("/admin/menus/{id}/edit", post(menu_edit))
        .route("/admin/menus/{id}/delete", post(menu_delete))
        .route("/admin/menus/{id}/move/{dir}", post(menu_move))
        .route("/admin/menus/bulk-delete", post(menus_bulk_delete))
        // 회원
        .route("/admin/members", get(members).post(member_create))
        .route("/admin/members/{id}", get(member_detail).post(member_update))
        .route("/admin/members/{id}/point", post(member_point))
        .route("/admin/members/{id}/toggle-admin", post(member_toggle_admin))
        .route("/admin/members/{id}/delete", post(member_delete))
        .route("/admin/members/{id}/merge", post(member_merge))
        // 페이지/FAQ/설문/팝업·배너
        .route("/admin/pages", get(pages_list))
        .route("/admin/pages/new", get(page_new_form).post(page_create))
        .route("/admin/pages/{id}/edit", get(page_edit_form).post(page_edit))
        .route("/admin/pages/{id}/delete", post(page_delete))
        .route("/admin/pages/bulk-delete", post(pages_bulk_delete))
        .route("/admin/faqs", get(faqs_list))
        .route("/admin/faqs/new", get(faq_new_form).post(faq_create))
        .route("/admin/faqs/{id}/edit", get(faq_edit_form).post(faq_edit))
        .route("/admin/faqs/{id}/delete", post(faq_delete))
        .route("/admin/faqs/bulk-delete", post(faqs_bulk_delete))
        .route("/admin/polls", get(polls_list))
        .route("/admin/polls/new", get(poll_new_form).post(poll_create))
        .route("/admin/polls/bulk-delete", post(polls_bulk_delete))
        .route("/admin/polls/{id}/toggle", post(poll_toggle))
        .route("/admin/polls/{id}/delete", post(poll_delete))
        .route("/admin/promo", get(promo_list))
        .route("/admin/promo/popup/new", get(popup_new_form).post(popup_create))
        .route("/admin/promo/popup/{id}/toggle", post(popup_toggle))
        .route("/admin/promo/popup/{id}/delete", post(popup_delete))
        .route("/admin/promo/popup/bulk-delete", post(popups_bulk_delete))
        .route("/admin/promo/banner/new", get(banner_new_form).post(banner_create))
        .route("/admin/promo/banner/{id}/delete", post(banner_delete))
        .route("/admin/promo/banner/bulk-delete", post(banners_bulk_delete))
        // 글 일괄 관리
        .route("/admin/posts", get(posts_manage).post(posts_bulk_delete))
        // 문의/신고/WAF
        .route("/admin/inquiries", get(inquiries_list))
        .route("/admin/inquiries/bulk-delete", post(inquiries_bulk_delete))
        .route("/admin/inquiries/{id}/answer", post(inquiry_answer))
        .route("/admin/inquiries/{id}/delete", post(inquiry_delete))
        .route("/admin/reports", get(reports_list))
        .route("/admin/reports/bulk-delete", post(reports_bulk_delete))
        .route("/admin/reports/{id}/resolve", post(report_resolve))
        .route("/admin/reports/{id}/delete", post(report_delete))
        .route("/admin/waf", get(waf_page).post(waf_update))
        // 그룹/권한 (D-048) + 자동 등업 (D-058)
        .route("/admin/roles", get(roles_page).post(role_create))
        .route("/admin/roles/{id}/edit", post(role_update))
        .route("/admin/roles/{id}/delete", post(role_delete))
        .route("/admin/members/{id}/groups", post(member_groups_update))
        .route("/admin/promotions", get(promotions_page).post(promotion_save))
        .route("/admin/promotions/{id}/delete", post(promotion_delete))
        .route("/admin/promotions/reevaluate", post(promotion_reevaluate))
        .route("/admin/promotions/approve/{user_id}", post(promotion_approve))
        .route("/admin/members/{id}/promote", post(member_promote))
        .route("/admin/members/{id}/demote", post(member_demote))
        // 메일/설정
        .route("/admin/mail", get(mail_form).post(mail_send))
        .route("/admin/mail/templates", get(mail_templates_page))
        .route("/admin/mail/templates/{scenario}", post(mail_template_save))
        .route("/admin/settings", get(settings_form).post(settings_update))
}
