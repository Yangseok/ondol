use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "posts")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub board_id: i64,
    /// 비회원 글이면 NULL (D-021)
    pub user_id: Option<i64>,
    pub guest_name: String,
    #[serde(skip_serializing)]
    pub guest_password: String,
    pub title: String,
    #[sea_orm(column_type = "Text")]
    pub content: String,
    pub hit: i64,
    pub category: String,
    /// 공지 고정글 (게시판 관리자만 지정, 목록 상단 고정)
    pub is_notice: bool,
    /// 비밀글 (작성자/게시판 관리자만 열람)
    pub is_secret: bool,
    pub likes: i64,
    pub dislikes: i64,
    /// 답변글 (D-022): 최상위 원글 id (원글이면 NULL), 들여쓰기 깊이
    pub reply_root: Option<i64>,
    pub reply_depth: i64,
    /// 임시저장 글 (D-023): 작성자만 보이며 목록/검색/피드에서 제외
    pub is_draft: bool,
    /// 블로그 스킨 (D-037): 요약(발췌), 대표 이미지 URL
    #[sea_orm(column_type = "Text")]
    pub summary: String,
    pub cover_image: String,
    /// 작성 시 실제 지급된 포인트 (D-152) — 삭제 회수의 기준. 비회원/무적립은 0.
    pub points_earned: i64,
    pub created_at: DateTimeWithTimeZone,
    pub updated_at: Option<DateTimeWithTimeZone>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
