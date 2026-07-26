//! 포인트 제도 (D-012): 적립/차감은 항상 이 모듈을 통해 수행하고 point_history에 기록한다.

use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
    TransactionTrait,
};

use crate::entities::{point_history, users};
use crate::error::Result;

pub const SIGNUP: i64 = 1000;
// 글/댓글/다운로드 포인트는 게시판별 설정(boards.point_*)을 사용한다 (D-019)

/// 포인트 적립(+)/회수(−) — **잔액과 원장을 한 트랜잭션으로** 쓴다 (D-152).
///
/// 예전에는 두 문장이 각각 커밋돼, 사이에서 실패하면 잔액은 바뀌었는데 원장에 기록이 없었다.
/// 포인트는 사용자와 다투게 되는 값이라 "얼마가 왜 바뀌었는지" 없는 잔액 변동은
/// 사후 대사를 불가능하게 만든다 — 둘은 항상 함께 남거나 함께 없어야 한다.
pub async fn give(db: &DatabaseConnection, user_id: i64, amount: i64, reason: &str) -> Result<()> {
    // 포인트 변동을 도메인 값 객체로 표현 (D-036) — 0은 변동 없음
    let change = crate::domain::point::Points::new(amount);
    if change.is_zero() {
        return Ok(());
    }
    let tx = db.begin().await?;
    users::Entity::update_many()
        .col_expr(users::Column::Point, Expr::col(users::Column::Point).add(amount))
        .filter(users::Column::Id.eq(user_id))
        .exec(&tx)
        .await?;
    point_history::ActiveModel {
        user_id: Set(user_id),
        amount: Set(amount),
        reason: Set(reason.to_string()),
        ..Default::default()
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 잔액이 충분할 때만 차감한다 — 부족하면 `Ok(false)`(아무것도 쓰지 않음) (D-152).
///
/// "조회해서 확인하고 → 차감"은 두 요청이 같은 잔액을 보고 통과할 수 있다(TOCTOU).
/// 첨부 2개를 동시에 받으면 둘 다 검사를 통과해 **잔액이 음수**가 되고 파일은 둘 다 나갔다.
/// 검사와 차감을 **한 UPDATE 의 WHERE 로 합쳐** DB 가 승자를 정하게 한다.
pub async fn spend(
    db: &DatabaseConnection,
    user_id: i64,
    amount: i64,
    reason: &str,
) -> Result<bool> {
    if amount <= 0 {
        return Ok(true); // 차감할 것이 없으면 성공(호출부의 분기를 줄인다)
    }
    let tx = db.begin().await?;
    let res = users::Entity::update_many()
        .col_expr(users::Column::Point, Expr::col(users::Column::Point).sub(amount))
        .filter(users::Column::Id.eq(user_id))
        .filter(users::Column::Point.gte(amount))
        .exec(&tx)
        .await?;
    if res.rows_affected == 0 {
        tx.rollback().await?;
        return Ok(false);
    }
    point_history::ActiveModel {
        user_id: Set(user_id),
        amount: Set(-amount),
        reason: Set(reason.to_string()),
        ..Default::default()
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}
