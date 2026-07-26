use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "comments")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub post_id: i64,
    /// 비회원 댓글이면 NULL (D-021)
    pub user_id: Option<i64>,
    pub guest_name: String,
    #[serde(skip_serializing)]
    pub guest_password: String,
    #[sea_orm(column_type = "Text")]
    pub content: String,
    /// 대댓글: 부모 댓글 id (최상위 댓글은 NULL)
    pub parent_id: Option<i64>,
    /// 댓글 좋아요 수 / 비밀댓글 (D-022)
    pub likes: i64,
    pub is_secret: bool,
    pub depth: i64,
    /// 작성 시 실제 지급된 포인트 (D-152) — 삭제 회수의 기준. 비회원/무적립은 0.
    pub points_earned: i64,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
