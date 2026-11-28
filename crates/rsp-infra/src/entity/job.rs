//! 表 job 实体：后台任务表。

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "job")]
pub struct Model {
    /// 主键 ID
    #[sea_orm(primary_key)]
    pub id: i64,
    /// 任务类型 code
    #[sea_orm(column_name = "type")]
    pub job_type: i32,
    /// 任务状态 code
    pub status: i32,
    /// 任务标题
    pub title: String,
    /// 进度百分比
    pub progress: i32,
    /// 请求参数 JSON
    pub request_json: Option<String>,
    /// 结果 JSON
    pub result_json: Option<String>,
    /// 失败原因
    pub error_message: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
