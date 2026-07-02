use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "attachments")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub post_id: i64,
    /// 사용자가 올린 원본 파일명
    pub filename: String,
    /// uploads/ 디렉터리에 저장된 무작위 파일명 (uuid.ext)
    pub stored_name: String,
    pub size: i64,
    pub created_at: DateTimeWithTimeZone,
    /// 소프트 삭제 시각(D-069). NULL이면 정상, 값이 있으면 물리 파일은 삭제됨.
    pub deleted_at: Option<DateTimeWithTimeZone>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
