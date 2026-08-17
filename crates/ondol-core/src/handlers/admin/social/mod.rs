//! SNS 마케팅 발행 관리 화면 (D-253) — 설계는 `docs/SOCIAL-PUBLISHING.md`.
//!
//! 화면 구성이 §4의 작업 구조를 따른다. 특히 **홈이 목록이 아니라 캘린더**인 것이 핵심이다:
//! 마케터의 질문은 "무엇이 있나"가 아니라 "언제가 비었나"이고, 공백과 중복 발행은
//! 목록에서는 보이지 않는다.
//!
//! 권한은 두 갈래다(§4-3). 작성·발행은 `Promo`, **채널 자격증명 관리만 `Settings`** —
//! 외주 마케터에게 회사 SNS 계정 비밀번호를 알려주는 상황을 구조로 없앤다.
//!
//! # 파일 구성 (D-263)
//!
//! 한 파일 1,809줄에 일곱 관심사가 섞여 있었다(섹션 주석의 번호가 ④·⑤에서 중복될 만큼).
//! **화면 단위**로 갈랐다 — 각 파일이 한 URL 묶음을 온전히 갖는다:
//!
//! | 파일 | 화면 |
//! |---|---|
//! | [`calendar`] | `/admin/social` 주간·월간 캘린더 |
//! | [`posts`] | `/admin/social/list`·`/{id}` 목록·상세·재시도·취소·삭제 |
//! | [`compose`] | `/admin/social/new`·`/preview`·`/ai` 작성·미리보기·AI 초안 |
//! | [`accounts`] | `/admin/social/accounts` 채널 자격증명 (`Settings`) |
//! | [`rules`] | `/admin/social/rules` 자동화 규칙 |
//! | [`review`] | `/admin/social/review` 승인 흐름 (`SocialApprove`) |
//! | [`campaigns`] | `/admin/social/campaigns` 캠페인 |
//! | [`queue`] | `/admin/social/queue` 슬롯 큐·재활용·반자동 브리지 |
//!
//! 발행 판정(문구 확정·승인 게이트·전달 생성 시점)은 핸들러가 아니라
//! [`crate::application::social_publish`] 에 있고, 여기서는 `state.social()` 로 부른다 (D-159).
//! 단순 CRUD(계정·규칙·캠페인·슬롯)와 읽기 전용 목록은 유스케이스가 아니라서 직결로 남긴다.

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::AppState;

mod accounts;
mod calendar;
mod campaigns;
mod compose;
mod posts;
mod queue;
mod review;
mod rules;

/// 목록·캘린더·상세가 공유하는 발행 글 한 행.
#[derive(Serialize, sqlx::FromRow)]
pub(super) struct PostRow {
    id: i64,
    body: String,
    link_url: String,
    status: String,
    scheduled_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    /// 채널 라벨을 쉼표로 이어 붙인 것 — 목록/캘린더에서 "어디로 나가나"를 한눈에.
    channels: Option<String>,
    /// 실패한 전달 수. 0보다 크면 캘린더 칸에 빨간 점이 뜬다.
    failed: i64,
}

/// 목록·캘린더가 공유하는 조회 컬럼 — 두 화면이 같은 사실을 보여줘야 한다.
const POST_COLUMNS: &str = r#"p.id, p.body, p.link_url, p.status, p.scheduled_at, p.created_at,
                  (SELECT string_agg(a.label, ', ' ORDER BY a.id)
                     FROM social_deliveries d JOIN social_accounts a ON a.id = d.account_id
                    WHERE d.post_id = p.id) AS channels,
                  (SELECT COUNT(*) FROM social_deliveries d
                    WHERE d.post_id = p.id AND d.status = 'failed') AS failed"#;

/// 알림/성공 플래시만 있는 화면들이 공유하는 쿼리 파라미터.
#[derive(Deserialize)]
pub struct FlashQuery {
    pub error: Option<String>,
    pub ok: Option<String>,
}

/// 컨텍스트에 이미 들어 있는 UI 언어를 꺼낸다(page_context 가 넣어 준다).
fn lang_of(ctx: &tera::Context) -> String {
    ctx.get("lang")
        .and_then(|v| v.as_str())
        .unwrap_or(crate::i18n::DEFAULT_LANG)
        .to_string()
}

/// 사이트 시간대의 "오늘".
fn today_local(state: &AppState) -> NaiveDate {
    Utc::now().with_timezone(&state.config.timezone()).date_naive()
}

/// 사이트 시간대의 `YYYY-MM-DDTHH:MM` → UTC.
fn parse_local(state: &AppState, s: &str) -> Option<DateTime<Utc>> {
    let naive = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()?;
    state
        .config
        .timezone()
        .from_local_datetime(&naive)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc))
}

/// 플래시 키 화이트리스트 — 쿼리스트링이 그대로 i18n 키가 되면 임의 키 조회가 열린다.
fn flash_error<'a>(raw: Option<&'a str>, allowed: &[&str]) -> Option<&'a str> {
    raw.filter(|e| allowed.contains(e))
}

/// SNS 마케팅 라우트 — `admin::routes()` 가 merge 한다 (라우트 분산, D-080).
///
/// **`{id}` 와일드카드는 반드시 맨 뒤**다. 위에 두면 `/admin/social/rules` 같은 고정 경로가
/// id 로 먹혀 404 가 아니라 "그런 글 없음"으로 잘못 답한다.
pub fn routes() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        // 홈은 목록이 아니라 캘린더다(§4-1).
        .route("/admin/social", get(calendar::calendar))
        .route("/admin/social/list", get(posts::list))
        .route("/admin/social/new", get(compose::new_form).post(compose::create))
        .route("/admin/social/preview", post(compose::preview))
        .route("/admin/social/ai", post(compose::ai_draft))
        // 채널 계정만 Settings 권한: 작성자는 자격증명을 볼 수 없다(§4-3).
        .route("/admin/social/accounts", get(accounts::page).post(accounts::create))
        .route("/admin/social/accounts/{id}/delete", post(accounts::delete))
        .route("/admin/social/accounts/{id}/toggle", post(accounts::toggle))
        .route("/admin/social/accounts/{id}/test", post(accounts::test))
        // 자동화 규칙 (D-258, Phase 2)
        .route("/admin/social/rules", get(rules::page).post(rules::create))
        .route("/admin/social/rules/{id}/toggle", post(rules::toggle))
        .route("/admin/social/rules/{id}/delete", post(rules::delete))
        // 승인 흐름 + 캠페인 (D-259, Phase 2.5)
        .route("/admin/social/review", get(review::page))
        .route("/admin/social/review/{id}/approve", post(review::approve))
        .route("/admin/social/review/{id}/edit_approve", post(review::edit_approve))
        .route("/admin/social/review/{id}/reject", post(review::reject))
        .route("/admin/social/campaigns", get(campaigns::page).post(campaigns::create))
        .route("/admin/social/campaigns/{id}/archive", post(campaigns::archive))
        // 슬롯 큐 + 재활용 + 반자동 브리지 (D-260, Phase 3)
        .route("/admin/social/queue", get(queue::page))
        .route("/admin/social/queue/slots", post(queue::slot_create))
        .route("/admin/social/queue/slots/{id}/toggle", post(queue::slot_toggle))
        .route("/admin/social/queue/slots/{id}/delete", post(queue::slot_delete))
        .route("/admin/social/queue/evergreen/{id}/add", post(queue::evergreen_add))
        .route("/admin/social/queue/evergreen/{id}/remove", post(queue::evergreen_remove))
        .route("/admin/social/queue/manual/{id}/complete", post(queue::manual_complete))
        // ── 여기부터 {id} 와일드카드 ──
        .route("/admin/social/{id}", get(posts::detail))
        .route("/admin/social/{id}/retry", post(posts::retry))
        .route("/admin/social/{id}/cancel", post(posts::cancel))
        .route("/admin/social/{id}/delete", post(posts::delete))
}
