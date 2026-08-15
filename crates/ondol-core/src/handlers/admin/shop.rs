use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::application::order_status::{ChangeOrderStatusService, ChangeStatusRequest};
use crate::infrastructure::order_repository::SeaOrmOrderRepository;
use crate::error::Result;
use crate::AppState;
use crate::handlers::{page_context, render};
use super::{IdsForm};
use crate::handlers::guard::{caps, RequireCap};

/// POST /admin/shop/products/bulk-delete (이미지 파일 정리 — 개별 삭제와 동일)
pub async fn shop_products_bulk_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    axum_extra::extract::Form(form): axum_extra::extract::Form<IdsForm>,
) -> Result<Redirect> {
    if !form.ids.is_empty() {
        let images: Vec<(String,)> =
            sqlx::query_as("SELECT image FROM shop_products WHERE id = ANY($1)")
                .bind(&form.ids)
                .fetch_all(&state.pool)
                .await?;
        sqlx::query("DELETE FROM shop_products WHERE id = ANY($1)")
            .bind(&form.ids)
            .execute(&state.pool)
            .await?;
        for (image,) in images {
            if !image.is_empty() {
                let _ = state.files.delete(&image).await;
            }
        }
    }
    Ok(Redirect::to("/admin/shop/products"))
}

// ----- 회원 관리 -----

#[derive(Serialize, sqlx::FromRow)]
struct ShopProductRow {
    id: i64,
    name: String,
    price: i64,
    stock: i64,
    image: String,
    is_active: bool,
    category_name: Option<String>,
    order_count: i64,
}

/// 저장이 거부된 뒤 폼으로 돌아올 때의 사유 (D-247). 공용 `ListQuery` 에 넣지 않는 이유는
/// 이 값이 목록 필터가 아니라 **직전 요청의 결과**여서다 — 성격이 다른 것을 한 구조체에 쌓지 않는다.
#[derive(serde::Deserialize)]
pub struct ErrorQuery {
    pub error: Option<String>,
}

/// GET /admin/shop/products — 상품 목록 + 카테고리 관리 + 등록 폼
/// 상품 목록 검색 파라미터: 페이지 + 상품명 검색 + 카테고리 필터 (D-061)
#[derive(serde::Deserialize)]
pub struct ProductListQuery {
    pub page: Option<i64>,
    pub q: Option<String>,
    /// 카테고리 id (빈 값=전체) — 빈 문자열 파싱 오류를 피하려 String으로 받는다
    pub cat: Option<String>,
    /// 저장 거부 사유 (D-247: `number` = 가격/재고를 읽을 수 없었다)
    pub error: Option<String>,
}

/// GET /admin/shop/products — 상품 목록(페이지네이션 + 상품명 검색 + 카테고리 필터). 등록은 /new로 분리.
pub async fn shop_products(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Shop>,
    axum::extract::Query(params): axum::extract::Query<ProductListQuery>,
) -> Result<Response> {
    let q = params.q.unwrap_or_default().trim().to_string();
    let like = format!("%{q}%");
    let cat: Option<i64> = params.cat.as_deref().and_then(|s| s.trim().parse().ok());

    let (total,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM shop_products p
         WHERE ($1 = '' OR p.name ILIKE $2) AND ($3::bigint IS NULL OR p.category_id = $3)",
    )
    .bind(&q)
    .bind(&like)
    .bind(cat)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    let products = sqlx::query_as::<_, ShopProductRow>(
        r#"SELECT p.id, p.name, p.price, p.stock, p.image, p.is_active, c.name AS category_name,
                  (SELECT COUNT(*) FROM shop_order_items i WHERE i.product_id = p.id) AS order_count
           FROM shop_products p LEFT JOIN shop_categories c ON c.id = p.category_id
           WHERE ($1 = '' OR p.name ILIKE $2) AND ($3::bigint IS NULL OR p.category_id = $3)
           ORDER BY p.id DESC LIMIT $4 OFFSET $5"#,
    )
    .bind(&q)
    .bind(&like)
    .bind(cat)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    let categories: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, name, sort_order FROM shop_categories ORDER BY sort_order, id")
            .fetch_all(&state.pool)
            .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("products", &products);
    ctx.insert("categories", &categories);
    ctx.insert("pager", &pager);
    ctx.insert("q", &q);
    ctx.insert("cat", &cat);
    ctx.insert("cat_str", &cat.map(|c| c.to_string()).unwrap_or_default());
    if params.error.as_deref() == Some("number") {
        let ui = crate::handlers::ui_lang(&state, &session).await;
        ctx.insert("error", &crate::i18n::translate(&ui, "adm.err.bad_number"));
    }
    Ok(render(&state, "admin/shop_products.html", &ctx)?.into_response())
}

/// GET /admin/shop/products/new — 새 상품 등록 폼(목록과 분리)
pub async fn shop_product_new_form(State(state): State<AppState>, session: Session, RequireCap { user, .. }: RequireCap<caps::Shop>) -> Result<Response> {
    let categories: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, name, sort_order FROM shop_categories ORDER BY sort_order, id")
            .fetch_all(&state.pool)
            .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("categories", &categories);
    Ok(render(&state, "admin/shop_product_new.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ShopCategoryForm {
    pub name: String,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

pub async fn shop_category_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Form(form): Form<ShopCategoryForm>,
) -> Result<Redirect> {
    if !form.name.trim().is_empty() {
        sqlx::query("INSERT INTO shop_categories (name, sort_order) VALUES ($1, $2)")
            .bind(form.name.trim())
            .bind(form.sort_order.unwrap_or(0))
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/shop/products"))
}

pub async fn shop_category_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    // 소속 상품은 category_id가 NULL로 남는다 (ON DELETE SET NULL)
    sqlx::query("DELETE FROM shop_categories WHERE id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to("/admin/shop/products"))
}

/// 상품 등록/수정 멀티파트 폼 파싱 (CSRF는 쿼리 스트링 — D-016)
struct ShopProductInput {
    name: String,
    category_id: Option<i64>,
    /// `None` = **읽을 수 없는 입력**(미입력 아님). 0 으로 대신하지 않는 이유는 D-247 참고 —
    /// 조용한 0원 저장을 막기 위해 호출부가 거부할 수 있어야 한다.
    price: Option<i64>,
    stock: Option<i64>,
    summary: String,
    content: String,
    is_active: bool,
    image: Option<(String, axum::body::Bytes)>,
}

async fn parse_product_multipart(mut multipart: axum::extract::Multipart) -> ShopProductInput {
    let mut input = ShopProductInput {
        name: String::new(),
        category_id: None,
        // 필드가 아예 오지 않아도 None — 폼은 둘 다 required 라, 없는 요청은 정상 경로가 아니다.
        price: None,
        stock: None,
        summary: String::new(),
        content: String::new(),
        is_active: false,
        image: None,
    };
    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "image" {
            let filename = field.file_name().unwrap_or("").to_string();
            if let Ok(bytes) = field.bytes().await {
                if !bytes.is_empty() {
                    input.image = Some((filename, bytes));
                }
            }
            continue;
        }
        let Ok(value) = field.text().await else { continue };
        match name.as_str() {
            "name" => input.name = value.trim().to_string(),
            "category_id" => input.category_id = value.parse().ok().filter(|v| *v > 0),
            // 화면에 보이는 그대로(`10,000`) 들어와도 읽는다. 못 읽으면 None → 저장 거부 (D-247)
            "price" => input.price = crate::domain::shop::parse_amount(&value),
            "stock" => input.stock = crate::domain::shop::parse_amount(&value),
            "summary" => input.summary = value.trim().to_string(),
            "content" => input.content = crate::handlers::post::sanitize_html(&value),
            "is_active" => input.is_active = value == "1",
            _ => {}
        }
    }
    input
}

/// 상품 이미지를 uploads/shop/ 에 저장하고 상대 경로를 돌려준다 (이미지가 아니면 None)
async fn save_product_image(
    state: &AppState,
    image: &Option<(String, axum::body::Bytes)>,
) -> Result<Option<String>> {
    let Some((filename, bytes)) = image else { return Ok(None) };
    let ext = filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if !["jpg", "jpeg", "png", "gif", "webp"].contains(&ext.as_str()) || bytes.len() > 8 * 1024 * 1024 {
        return Ok(None);
    }
    let stored = format!("shop/{}.{}", uuid::Uuid::new_v4(), ext);
    state.files.save(&stored, bytes).await?;
    Ok(Some(stored))
}

/// POST /admin/shop/products — 상품 등록
pub async fn shop_product_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    multipart: axum::extract::Multipart,
) -> Result<Redirect> {
    let input = parse_product_multipart(multipart).await;
    if input.name.is_empty() {
        return Ok(Redirect::to("/admin/shop/products"));
    }
    // 숫자를 못 읽었으면 **저장하지 않는다**. 0 으로 대신 넣으면 0원 상품이 조용히 등록된다 (D-247).
    let (Some(price), Some(stock)) = (input.price, input.stock) else {
        return Ok(Redirect::to("/admin/shop/products?error=number"));
    };
    let image = save_product_image(&state, &input.image).await?.unwrap_or_default();
    sqlx::query(
        r#"INSERT INTO shop_products (category_id, name, price, stock, summary, content, image, is_active)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(input.category_id)
    .bind(&input.name)
    .bind(price)
    .bind(stock)
    .bind(&input.summary)
    .bind(&input.content)
    .bind(&image)
    .bind(input.is_active)
    .execute(&state.pool)
    .await?;
    Ok(Redirect::to("/admin/shop/products"))
}

/// GET /admin/shop/products/{id}/edit — 수정 폼
pub async fn shop_product_edit_form(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
    axum::extract::Query(params): axum::extract::Query<ErrorQuery>,
) -> Result<Response> {
    #[derive(Serialize, sqlx::FromRow)]
    struct Edit {
        id: i64,
        category_id: Option<i64>,
        name: String,
        price: i64,
        stock: i64,
        summary: String,
        content: String,
        image: String,
        is_active: bool,
    }
    let Some(product) = sqlx::query_as::<_, Edit>(
        "SELECT id, category_id, name, price, stock, summary, content, image, is_active FROM shop_products WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    else {
        return Ok(Redirect::to("/admin/shop/products").into_response());
    };
    let categories: Vec<(i64, String, i64)> =
        sqlx::query_as("SELECT id, name, sort_order FROM shop_categories ORDER BY sort_order, id")
            .fetch_all(&state.pool)
            .await?;
    // 옵션 (D-033): 옵션이 1개라도 있으면 재고는 옵션 단위로 관리된다
    #[derive(Serialize, sqlx::FromRow)]
    struct OptRow {
        id: i64,
        name: String,
        extra_price: i64,
        stock: i64,
        sort_order: i64,
    }
    let options = sqlx::query_as::<_, OptRow>(
        "SELECT id, name, extra_price, stock, sort_order FROM shop_product_options WHERE product_id = $1 AND is_active ORDER BY sort_order, id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("product", &product);
    ctx.insert("categories", &categories);
    ctx.insert("options", &options);
    if params.error.as_deref() == Some("number") {
        let ui = crate::handlers::ui_lang(&state, &session).await;
        ctx.insert("error", &crate::i18n::translate(&ui, "adm.err.bad_number"));
    }
    Ok(render(&state, "admin/shop_product_edit.html", &ctx)?.into_response())
}

/// POST /admin/shop/products/{id}/edit — 상품 수정 (새 이미지 업로드 시 기존 파일 삭제)
pub async fn shop_product_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
    multipart: axum::extract::Multipart,
) -> Result<Redirect> {
    let input = parse_product_multipart(multipart).await;
    if input.name.is_empty() {
        return Ok(Redirect::to("/admin/shop/products"));
    }
    // 수정에서는 더 위험하다 — 0 으로 덮어쓰면 **팔리던 상품의 가격이 파괴**된다 (D-247).
    let (Some(price), Some(stock)) = (input.price, input.stock) else {
        return Ok(Redirect::to(&format!("/admin/shop/products/{id}/edit?error=number")));
    };
    sqlx::query(
        r#"UPDATE shop_products SET category_id = $1, name = $2, price = $3, stock = $4,
           summary = $5, content = $6, is_active = $7 WHERE id = $8"#,
    )
    .bind(input.category_id)
    .bind(&input.name)
    .bind(price)
    .bind(stock)
    .bind(&input.summary)
    .bind(&input.content)
    .bind(input.is_active)
    .bind(id)
    .execute(&state.pool)
    .await?;
    if let Some(new_image) = save_product_image(&state, &input.image).await? {
        let old: Option<(String,)> = sqlx::query_as("SELECT image FROM shop_products WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
        sqlx::query("UPDATE shop_products SET image = $1 WHERE id = $2")
            .bind(&new_image)
            .bind(id)
            .execute(&state.pool)
            .await?;
        if let Some((old_path,)) = old {
            if !old_path.is_empty() {
                let _ = state.files.delete(&old_path).await;
            }
        }
    }
    Ok(Redirect::to("/admin/shop/products"))
}

/// POST /admin/shop/products/{id}/delete — 주문 이력은 스냅샷(product_name/price)이라 보존된다
pub async fn shop_product_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let old: Option<(String,)> = sqlx::query_as("SELECT image FROM shop_products WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
    sqlx::query("DELETE FROM shop_products WHERE id = $1").bind(id).execute(&state.pool).await?;
    if let Some((image,)) = old {
        if !image.is_empty() {
            let _ = state.files.delete(&image).await;
        }
    }
    Ok(Redirect::to("/admin/shop/products"))
}

/// GET /admin/shop/orders — 주문 목록
#[derive(Deserialize)]
pub struct ShopOrdersParams {
    pub status: Option<String>,
    pub q: Option<String>,
    pub page: Option<i64>,
}

pub async fn shop_orders(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Shop>,
    axum::extract::Query(params): axum::extract::Query<ShopOrdersParams>,
) -> Result<Response> {
    let filter = params.status.unwrap_or_default();
    // 검색: 주문번호/주문자/입금자 (D-043)
    let q = params.q.unwrap_or_default();
    let q = q.trim().to_string();
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(
        r#"SELECT COUNT(*) FROM shop_orders o
           WHERE ($1 = '' OR o.status = $1)
             AND ($2 = '' OR o.order_no ILIKE $3 OR o.orderer_name ILIKE $3 OR o.depositor_name ILIKE $3)"#,
    )
    .bind(&filter)
    .bind(&q)
    .bind(&like)
    .fetch_one(&state.pool)
    .await?;
    let pager = crate::handlers::paginate(params.page.unwrap_or(1), total, crate::handlers::ADMIN_PER_PAGE);
    #[derive(Serialize, sqlx::FromRow)]
    struct Row {
        id: i64,
        order_no: String,
        orderer_name: String,
        depositor_name: String,
        phone: String,
        total: i64,
        status: String,
        courier: String,
        tracking_no: String,
        created_at: DateTime<Utc>,
        username: Option<String>,
        item_count: i64,
    }
    let mut rows = sqlx::query_as::<_, Row>(
        r#"SELECT o.id, o.order_no, o.orderer_name, o.depositor_name, o.phone, o.total, o.status,
                  o.courier, o.tracking_no, o.created_at, u.username,
                  (SELECT COUNT(*) FROM shop_order_items i WHERE i.order_id = o.id) AS item_count
           FROM shop_orders o LEFT JOIN users u ON u.id = o.user_id
           WHERE ($1 = '' OR o.status = $1)
             AND ($2 = '' OR o.order_no ILIKE $3 OR o.orderer_name ILIKE $3 OR o.depositor_name ILIKE $3)
           ORDER BY o.id DESC LIMIT $4 OFFSET $5"#,
    )
    .bind(&filter)
    .bind(&q)
    .bind(&like)
    .bind(pager.per_page)
    .bind(pager.offset)
    .fetch_all(&state.pool)
    .await?;
    #[derive(Serialize)]
    struct View {
        #[serde(flatten)]
        row: Row,
        status_label: String,
    }
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let views: Vec<View> = rows
        .drain(..)
        .map(|r| View { status_label: crate::handlers::shop::status_label(&ui, &r.status), row: r })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("orders", &views);
    let statuses: Vec<(String, String)> = crate::handlers::shop::STATUS_IDS
        .iter()
        .map(|s| (s.to_string(), crate::handlers::shop::status_label(&ui, s)))
        .collect();
    ctx.insert("statuses", &statuses);
    ctx.insert("status_filter", &filter);
    ctx.insert("q", &q);
    ctx.insert("pager", &pager);
    Ok(render(&state, "admin/shop_orders.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct OrderStatusForm {
    pub status: String,
    #[serde(default)]
    pub courier: String,
    #[serde(default)]
    pub tracking_no: String,
}

/// POST /admin/shop/orders/{id}/status — 상태 변경
/// 입금확인(→paid) 시 구매 포인트 적립(shop_point_rate %), 취소 시 재고 복원 + 적립 회수
pub async fn shop_order_status(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
    Form(form): Form<OrderStatusForm>,
) -> Result<Redirect> {
    // 적립률 설정을 읽어 유스케이스에 위임 (DDD, D-036)
    // 상태 전이 규칙(입금확인 적립·취소 재고복원/적립회수·취소 종결)은 도메인이 책임진다.
    let point_rate: i64 = crate::handlers::setting_value(&state, "shop_point_rate", "1")
        .await?
        .parse()
        .unwrap_or(1);
    let service = ChangeOrderStatusService::new(SeaOrmOrderRepository::new(state.clone()));
    service
        .change(ChangeStatusRequest {
            order_id: id,
            new_status: form.status.clone(),
            courier: form.courier.clone(),
            tracking_no: form.tracking_no.clone(),
            point_rate,
        })
        .await?;
    Ok(Redirect::to("/admin/shop/orders"))
}

// ----- 상품 옵션 관리 (D-033) -----

#[derive(Deserialize)]
pub struct ShopOptionForm {
    pub name: String,
    #[serde(default)]
    pub extra_price: Option<i64>,
    #[serde(default)]
    pub stock: Option<i64>,
    #[serde(default)]
    pub sort_order: Option<i64>,
}

/// POST /admin/shop/products/{id}/options — 옵션 추가
pub async fn shop_option_create(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(product_id): Path<i64>,
    Form(form): Form<ShopOptionForm>,
) -> Result<Redirect> {
    if !form.name.trim().is_empty() {
        sqlx::query(
            "INSERT INTO shop_product_options (product_id, name, extra_price, stock, sort_order) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(product_id)
        .bind(form.name.trim())
        .bind(form.extra_price.unwrap_or(0))
        .bind(form.stock.unwrap_or(0).max(0))
        .bind(form.sort_order.unwrap_or(0))
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/admin/shop/products/{product_id}/edit")))
}

/// POST /admin/shop/options/{id}/edit — 옵션 수정 (이름/추가금/재고/순서)
pub async fn shop_option_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
    Form(form): Form<ShopOptionForm>,
) -> Result<Redirect> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT product_id FROM shop_product_options WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
    let Some((product_id,)) = row else {
        return Ok(Redirect::to("/admin/shop/products"));
    };
    if !form.name.trim().is_empty() {
        sqlx::query(
            "UPDATE shop_product_options SET name = $1, extra_price = $2, stock = $3, sort_order = $4 WHERE id = $5",
        )
        .bind(form.name.trim())
        .bind(form.extra_price.unwrap_or(0))
        .bind(form.stock.unwrap_or(0).max(0))
        .bind(form.sort_order.unwrap_or(0))
        .bind(id)
        .execute(&state.pool)
        .await?;
    }
    Ok(Redirect::to(&format!("/admin/shop/products/{product_id}/edit")))
}

/// POST /admin/shop/options/{id}/delete — 장바구니의 해당 옵션 항목은 CASCADE 삭제,
/// 주문 이력은 option_name 스냅샷이라 보존된다
pub async fn shop_option_delete(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
) -> Result<Redirect> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT product_id FROM shop_product_options WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
    // 주문 이력이 있으면 **지우지 않고 비활성화**한다 (D-141).
    //
    // `shop_order_items.option_id` 는 ON DELETE SET NULL 이라, 실제로 지우면 과거 주문의 옵션
    // 연결이 끊겨 **취소 시 옵션 재고로 되돌릴 대상이 사라진다**. 이력이 없는 옵션은 남길 이유가
    // 없으므로 그대로 삭제해 잔재를 만들지 않는다.
    let (ordered,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM shop_order_items WHERE option_id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await?;
    if ordered > 0 {
        sqlx::query("UPDATE shop_product_options SET is_active = false WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
        tracing::info!(option = id, ordered, "주문 이력이 있어 옵션을 비활성화(소프트삭제)했다");
    } else {
        sqlx::query("DELETE FROM shop_product_options WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    // 장바구니에 담긴 해당 옵션은 정리한다 — 비활성 옵션은 주문할 수 없으므로 남겨두면
    // 사용자가 "왜 결제가 안 되는지" 모르는 상태가 된다(주문 시점 차단은 place_tx 가 이미 한다).
    sqlx::query("DELETE FROM shop_cart WHERE option_id = $1").bind(id).execute(&state.pool).await?;
    Ok(Redirect::to(&match row {
        Some((pid,)) => format!("/admin/shop/products/{pid}/edit"),
        None => "/admin/shop/products".to_string(),
    }))
}

/// POST /admin/shop/categories/{id}/edit — 카테고리 수정 (D-165).
/// 수정 라우트가 없어 이름 오타를 고치려면 삭제해야 했고, 삭제는 상품 연결을 끊는다.
pub async fn shop_category_edit(
    State(state): State<AppState>,
    _session: Session,
    _: RequireCap<caps::Shop>,
    Path(id): Path<i64>,
    Form(form): Form<ShopCategoryForm>,
) -> Result<Redirect> {
    if !form.name.trim().is_empty() {
        sqlx::query("UPDATE shop_categories SET name = $2, sort_order = $3 WHERE id = $1")
            .bind(id)
            .bind(form.name.trim())
            .bind(form.sort_order.unwrap_or(0))
            .execute(&state.pool)
            .await?;
    }
    Ok(Redirect::to("/admin/shop/products"))
}

#[cfg(test)]
mod tests {
    use super::super::overview::parse_user_agent;

    #[test]
    fn classifies_chrome_on_windows() {
        let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                  (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
        let (browser, os, device) = parse_user_agent(ua);
        assert_eq!(browser, "Chrome");
        assert_eq!(os, "Windows");
        assert_eq!(device, "ua.desktop");
    }

    #[test]
    fn classifies_bot() {
        let (browser, _, device) = parse_user_agent("Googlebot/2.1 (+http://www.google.com/bot.html)");
        assert_eq!(browser, "ua.bot");
        assert_eq!(device, "ua.bot");
    }

    #[test]
    fn empty_ua_has_no_browser() {
        let (browser, os, _) = parse_user_agent("");
        assert_eq!(browser, "ua.none");
        assert_eq!(os, "ua.other");
    }
}
