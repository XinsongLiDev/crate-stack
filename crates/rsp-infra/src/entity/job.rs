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
    /// 已执行次数：每次成功领取（Pending → Running）加一，用于判断重试是否用尽。
    pub attempts: i32,
    /// 运行租约到期时间：为空或已过期且状态为运行中，说明原进程已崩溃。
    pub lease_expires_at: Option<DateTimeWithTimeZone>,
    /// 运行租约持有者：写入进程级唯一标识，用于只续租或回收本进程持有的任务。
    pub lease_owner: Option<String>,
    /// 创建时间
    pub created_at: DateTimeWithTimeZone,
    /// 更新时间
    pub updated_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
