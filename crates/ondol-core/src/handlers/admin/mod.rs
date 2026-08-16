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
pub async fn installed_skins(state: &AppState) -> Vec<(String, String)> {
    installed_packages(&state.config.skins_dir, "skin.toml", Some("templates/board.html")).await
}

/// 설치된 테마 패키지 목록 (D-066): `themes_dir` 하위에서 `theme.toml`을 가진 디렉터리.
/// 반환 `(id, 표시이름)` — `theme.toml`의 `name = "..."` 있으면 사용, 없으면 id.
pub async fn installed_themes(state: &AppState) -> Vec<(String, String)> {
    installed_packages(&state.config.themes_dir, "theme.toml", None).await
}

/// 패키지 디렉터리 스캔 공통 골격 — manifest(`*.toml`)의 `name = "..."`을 표시이름으로,
/// `required`가 있으면 그 파일이 존재하는 디렉터리만 인정. 요청 경로에서 호출되므로
/// 비동기 fs 사용 (블로킹 I/O 회피, D-090 후속).
async fn installed_packages(
    base_dir: &str,
    manifest: &str,
    required: Option<&str>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(base_dir).await else {
        return out;
    };
    while let Ok(Some(e)) = entries.next_entry().await {
        let dir = e.path();
        let marker = dir.join(required.unwrap_or(manifest));
        let ok = tokio::fs::metadata(&marker).await.map(|m| m.is_file()).unwrap_or(false);
        if !ok {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let name = tokio::fs::read_to_string(dir.join(manifest))
            .await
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


mod content;
mod geo;
#[cfg(feature = "shop")]
mod payments;
mod members;
mod overview;
mod settings;
#[cfg(feature = "shop")]
mod shop;
/// SNS 마케팅 발행 (D-253) — 캘린더·작성·전달 상세·채널 계정
mod social;
mod structure;
pub use content::*;
#[cfg(feature = "shop")]
pub use payments::*;
pub use geo::*;
pub use members::*;
pub use overview::*;
pub use settings::*;
#[cfg(feature = "shop")]
pub use shop::*;
pub use structure::*;


/// 관리자 라우트 — `core_router()`가 merge한다 (라우트 분산).
/// 관리자 화면 중 담당 핸들러가 다른 모듈에 있는 것들은 그 모듈의 `routes()`에 있다:
/// wiki 승인 큐(wiki.rs), AI 모델/작성기(ai.rs), 테마·스킨(appearance.rs),
/// 업로드 관리(files.rs), API 오버사이트(api/mod.rs).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    let r = axum::Router::new()
        .route("/admin", get(dashboard))
        .route("/admin/visitors", get(visitors_page))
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
        // 감사 로그 (D-138) — 권한·금전 조작 이력 열람
        .route("/admin/audit", get(audit_log))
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
        // 수정 라우트 (D-165) — 지우고 다시 만드는 것만이 유일한 방법이었다
        .route("/admin/polls/{id}/edit", post(poll_edit))
        .route("/admin/polls/items/{id}/edit", post(poll_item_edit))
        .route("/admin/polls/{id}/delete", post(poll_delete))
        // SNS 마케팅 발행 (D-253) — 홈은 목록이 아니라 캘린더다(§4-1).
        // 채널 계정만 Settings 권한: 작성자는 자격증명을 볼 수 없다(§4-3).
        .route("/admin/social", get(social::calendar))
        .route("/admin/social/list", get(social::list))
        .route("/admin/social/new", get(social::new_form).post(social::create))
        .route("/admin/social/preview", post(social::preview))
        .route("/admin/social/ai", post(social::ai_draft))
        .route("/admin/social/accounts", get(social::accounts_page).post(social::account_create))
        .route("/admin/social/accounts/{id}/delete", post(social::account_delete))
        .route("/admin/social/accounts/{id}/toggle", post(social::account_toggle))
        .route("/admin/social/accounts/{id}/test", post(social::account_test))
        // 자동화 규칙 (D-258, Phase 2) — {id} 와일드카드보다 위에 둔다.
        .route("/admin/social/rules", get(social::rules_page).post(social::rule_create))
        .route("/admin/social/rules/{id}/toggle", post(social::rule_toggle))
        .route("/admin/social/rules/{id}/delete", post(social::rule_delete))
        // 승인 흐름 + 캠페인 (D-259, Phase 2.5) — 역시 {id} 와일드카드보다 위.
        .route("/admin/social/review", get(social::review_page))
        .route("/admin/social/review/{id}/approve", post(social::review_approve))
        .route("/admin/social/review/{id}/edit_approve", post(social::review_edit_approve))
        .route("/admin/social/review/{id}/reject", post(social::review_reject))
        .route("/admin/social/campaigns", get(social::campaigns_page).post(social::campaign_create))
        .route("/admin/social/campaigns/{id}/archive", post(social::campaign_archive))
        .route("/admin/social/queue", get(social::queue_page))
        .route("/admin/social/queue/slots", post(social::slot_create))
        .route("/admin/social/queue/slots/{id}/toggle", post(social::slot_toggle))
        .route("/admin/social/queue/slots/{id}/delete", post(social::slot_delete))
        .route("/admin/social/queue/evergreen/{id}/add", post(social::evergreen_add))
        .route("/admin/social/queue/evergreen/{id}/remove", post(social::evergreen_remove))
        .route("/admin/social/queue/manual/{id}/complete", post(social::manual_complete))
        .route("/admin/social/{id}", get(social::detail))
        .route("/admin/social/{id}/retry", post(social::retry))
        .route("/admin/social/{id}/cancel", post(social::cancel))
        .route("/admin/social/{id}/delete", post(social::delete))
        .route("/admin/promo", get(promo_list))
        .route("/admin/promo/popup/new", get(popup_new_form).post(popup_create))
        .route("/admin/promo/popup/{id}/toggle", post(popup_toggle))
        .route("/admin/promo/popup/{id}/edit", post(popup_edit))
        .route("/admin/promo/popup/{id}/delete", post(popup_delete))
        .route("/admin/promo/popup/bulk-delete", post(popups_bulk_delete))
        .route("/admin/promo/banner/new", get(banner_new_form).post(banner_create))
        .route("/admin/promo/banner/{id}/edit", post(banner_edit))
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
        .route("/admin/moderation", get(moderation_list))
        .route("/admin/moderation/{id}/review", post(moderation_review))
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
        // GEO — AI 크롤러 정책 + llms.txt + sameAs + 점검기 (D-110)
        .route("/admin/geo", get(geo_page))
        .route("/admin/geo/bots", post(geo_bots_update))
        .route("/admin/geo/llms", post(geo_llms_update))
        .route("/admin/geo/sameas", post(geo_sameas_update))
        .route("/admin/geo/audit", post(geo_audit));

    // 선택 도메인 관리 화면 (D-163) — 기능이 꺼지면 **라우트 자체가 없다**.
    #[cfg(feature = "shop")]
    let r = r
        .route("/admin/shop/products/bulk-delete", post(shop_products_bulk_delete))
        .route("/admin/shop/products", get(shop_products))
        .route("/admin/shop/products/new", get(shop_product_new_form).post(shop_product_create))
        .route("/admin/shop/products/{id}/edit", get(shop_product_edit_form).post(shop_product_edit))
        .route("/admin/shop/products/{id}/delete", post(shop_product_delete))
        .route("/admin/shop/products/{id}/options", post(shop_option_create))
        .route("/admin/shop/options/{id}/edit", post(shop_option_edit))
        .route("/admin/shop/options/{id}/delete", post(shop_option_delete))
        .route("/admin/shop/categories", post(shop_category_create))
        .route("/admin/shop/categories/{id}/edit", post(shop_category_edit))
        .route("/admin/shop/categories/{id}/delete", post(shop_category_delete))
        .route("/admin/shop/orders", get(shop_orders))
        .route("/admin/payments", get(payments_form).post(payments_update))
        .route("/admin/shop/orders/{id}/status", post(shop_order_status));
    r
}

/// 채팅 신고 큐 (§16-2) — `feature = "chat"`에서만 존재.
/// `core_router()`가 `routes()`의 결과에 이 `Router`를 merge한다.
#[cfg(feature = "chat")]
pub fn chat_routes() -> axum::Router<crate::AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/admin/chat/reports", get(chat_reports_list))
        .route("/admin/chat/reports/{id}", get(chat_report_detail))
        .route("/admin/chat/reports/{id}/resolve", post(chat_report_resolve))
        // 채팅 내역 열람 (D-213, D-198 번복) — 신고 큐와 같은 기준으로 feature 게이팅.
        .route("/admin/chat/conversations", get(chat_conversations_list))
        .route("/admin/chat/conversations/{id}", get(chat_conversation_detail))
}
