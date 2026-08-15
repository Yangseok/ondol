//! 관리자 목록 공통 페이지네이션 (D-043, D-159 분해).
//!
//! 계산은 순수 함수 하나(`paginate`)로 모으고 템플릿 `partials/pager.html` 이 그대로 받는다.

use serde::Serialize;

// ----- 관리자 목록 공통 페이지네이션 (D-043) -----

/// 관리자 목록 1쪽당 항목 수
pub const ADMIN_PER_PAGE: i64 = 30;

/// 페이지네이션 계산 결과 (템플릿 partials/pager.html에 그대로 전달)
#[derive(Serialize)]
pub struct Pager {
    pub page: i64,
    pub per_page: i64,
    pub total: i64,
    pub total_pages: i64,
    pub offset: i64,
    pub has_prev: bool,
    pub has_next: bool,
    pub prev: i64,
    pub next: i64,
    /// 현재 페이지 주변 번호 윈도(최대 5개) — 1,2,3,4,5 식 직접 이동용
    pub pages: Vec<i64>,
}

/// page는 1부터. 범위를 벗어나면 보정한다. SQL은 `LIMIT per_page OFFSET offset`로 사용.
pub fn paginate(page: i64, total: i64, per_page: i64) -> Pager {
    let total_pages = ((total + per_page - 1) / per_page).max(1);
    let page = page.clamp(1, total_pages);
    // 현재 페이지 중심 최대 5개 윈도 (끝에 닿으면 반대쪽으로 채워 항상 5개 유지)
    const WINDOW: i64 = 5;
    let end = (page + WINDOW / 2).min(total_pages);
    let start = (end - WINDOW + 1).max(1);
    let end = (start + WINDOW - 1).min(total_pages);
    Pager {
        page,
        per_page,
        total,
        total_pages,
        offset: (page - 1) * per_page,
        has_prev: page > 1,
        has_next: page < total_pages,
        prev: page - 1,
        next: page + 1,
        pages: (start..=end).collect(),
    }
}

/// 검색어 + 페이지네이션이 붙은 관리자 목록 조회 (D-043 후속, D-248).
///
/// 여덟 화면이 **똑같은 여섯 줄**을 반복하고 있었다 — COUNT 조회 → `paginate` → 목록 조회에
/// `.bind(&q).bind(&like).bind(pager.per_page).bind(pager.offset)`. SQL 은 화면마다 다르지만
/// 바인딩 규약과 순서는 하나였고, 그래서 새 화면을 만들 때마다 그 규약을 기억해 다시 써야 했다.
/// 규약을 이 함수 안에 가둔다:
///
/// - `count_sql`: `$1` = 검색어(빈 문자열이면 전체), `$2` = `%검색어%`
/// - `list_sql` : 위에 더해 `$3` = LIMIT, `$4` = OFFSET
///
/// `%` 를 씌우는 것도 여기서 한다 — 호출부가 `like` 를 직접 만들다 보면 한 곳쯤은
/// 이스케이프나 대소문자 처리가 어긋난다.
pub async fn search_page<T>(
    pool: &sqlx::PgPool,
    count_sql: &str,
    list_sql: &str,
    q: &str,
    page: Option<i64>,
) -> crate::error::Result<(Vec<T>, Pager)>
where
    T: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
{
    let like = format!("%{q}%");
    let (total,): (i64,) = sqlx::query_as(count_sql)
        .bind(q)
        .bind(&like)
        .fetch_one(pool)
        .await?;
    let pager = paginate(page.unwrap_or(1), total, ADMIN_PER_PAGE);
    let rows = sqlx::query_as::<_, T>(list_sql)
        .bind(q)
        .bind(&like)
        .bind(pager.per_page)
        .bind(pager.offset)
        .fetch_all(pool)
        .await?;
    Ok((rows, pager))
}

/// 관리자 목록 공용 쿼리 파라미터 (페이지 + 키워드 검색)
#[derive(serde::Deserialize)]
pub struct ListQuery {
    pub page: Option<i64>,
    pub q: Option<String>,
    /// 가입 채널 필터 (D-172) — 회원 목록에서만 쓰이지만, 공용 쿼리라 여기 둔다.
    /// 다른 목록이 무시해도 무해하다(`Option` 이라 없으면 없는 것).
    pub channel: Option<String>,
    /// 가입 제공자 필터 (D-172)
    pub provider: Option<String>,
    /// 채팅 내역(D-213)에서 특정 대화로 좁혀 볼 때 — 신고 큐·대화 목록이 공용으로 쓴다.
    pub conversation_id: Option<i64>,
    /// 업로드 관리의 첨부에서 "이 첨부가 붙은 메시지로" 이동할 때 — 대화 상세가 이 값으로
    /// 그 메시지가 있는 페이지를 계산해 바로 그 자리로 스크롤한다(D-213 후속).
    pub message_id: Option<i64>,
}

#[cfg(test)]
mod pager_tests {
    use super::paginate;

    #[test]
    fn empty_is_single_page() {
        let p = paginate(1, 0, 30);
        assert_eq!((p.total_pages, p.offset, p.has_next, p.has_prev), (1, 0, false, false));
    }

    #[test]
    fn splits_and_clamps() {
        let p = paginate(1, 35, 30);
        assert_eq!((p.total_pages, p.offset, p.has_next), (2, 0, true));
        let p2 = paginate(2, 35, 30);
        assert_eq!((p2.offset, p2.has_prev, p2.has_next), (30, true, false));
        // 범위를 벗어난 page는 보정된다
        assert_eq!(paginate(99, 35, 30).page, 2);
        assert_eq!(paginate(0, 35, 30).page, 1);
    }

    #[test]
    fn number_window_is_at_most_five_and_slides() {
        // 총 10쪽: 3쪽 보면 1..5, 8쪽 보면 6..10, 끝에서도 5개 유지
        assert_eq!(paginate(1, 300, 30).pages, vec![1, 2, 3, 4, 5]);
        assert_eq!(paginate(3, 300, 30).pages, vec![1, 2, 3, 4, 5]);
        assert_eq!(paginate(8, 300, 30).pages, vec![6, 7, 8, 9, 10]);
        assert_eq!(paginate(10, 300, 30).pages, vec![6, 7, 8, 9, 10]);
        // 페이지가 5개 미만이면 있는 만큼만
        assert_eq!(paginate(1, 60, 30).pages, vec![1, 2]);
    }
}
