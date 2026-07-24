//! 관리자 조정(삭제·신고 처리) 이벤트 아카이브 — ML 라벨 보존 (D-136, Phase 0).
//! 원본 글/댓글이 하드 삭제돼도 본문 스냅샷 + 조치 종류를 남긴다. target_id에 FK 없음(보존 목적).
use sea_orm::entity::prelude::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize)]
#[sea_orm(table_name = "moderation_events")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub target_kind: String,
    pub target_id: i64,
    pub action: String,
    pub actor_id: Option<i64>,
    pub board_id: Option<i64>,
    pub author_id: Option<i64>,
    pub guest_name: String,
    pub title: String,
    #[sea_orm(column_type = "Text")]
    pub body: String,
    #[sea_orm(column_type = "Text")]
    pub reason: String,
    /// 관리자 검토 결과(D-136): 'pending' | 'confirmed'(실제 스팸) | 'rejected'(오탐). 재학습 라벨.
    pub review: String,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
