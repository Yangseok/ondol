//! 포인트 제도 (D-012): 적립/차감은 항상 이 모듈을 통해 수행하고 point_history에 기록한다.

use sea_orm::sea_query::Expr;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::entities::{point_history, users};
use crate::error::Result;

pub const SIGNUP: i64 = 1000;
// 글/댓글/다운로드 포인트는 게시판별 설정(boards.point_*)을 사용한다 (D-019)

pub async fn give(db: &DatabaseConnection, user_id: i64, amount: i64, reason: &str) -> Result<()> {
    // 포인트 변동을 도메인 값 객체로 표현 (D-036) — 0은 변동 없음
    let change = crate::domain::point::Points::new(amount);
    if change.is_zero() {
        return Ok(());
    }
    users::Entity::update_many()
        .col_expr(users::Column::Point, Expr::col(users::Column::Point).add(amount))
        .filter(users::Column::Id.eq(user_id))
        .exec(db)
        .await?;
    point_history::ActiveModel {
        user_id: Set(user_id),
        amount: Set(amount),
        reason: Set(reason.to_string()),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}
