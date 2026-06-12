use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "boards")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub group_id: Option<i64>,
    /// `|` 로 구분된 카테고리 목록 (예: "잡담|정보|질문"). 빈 문자열이면 카테고리 미사용.
    pub categories: String,
    /// 게시판 스킨: "list"(일반 목록) 또는 "gallery"(썸네일 카드)
    pub skin: String,
    /// 권한 레벨 (D-019): 1=비회원 포함 누구나, 2=일반회원, 10=관리자
    pub list_level: i64,
    pub read_level: i64,
    pub write_level: i64,
    pub comment_level: i64,
    pub download_level: i64,
    /// 게시판별 포인트: 글/댓글은 적립량, 다운로드는 차감량(0이면 무료)
    pub point_write: i64,
    pub point_comment: i64,
    pub point_download: i64,
    /// 부관리자(게시판 관리자) 회원 id — 이 게시판의 글/댓글을 관리할 수 있다
    pub manager_id: Option<i64>,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
