//! rustup 全域候选值目录。
//!
//! 同步任务的 host / target / package 下拉候选项、平台组与组件组分组，
//! 以及通道与压缩格式白名单，统一由服务端下发，避免前端手抄常量与后端漂移。

use std::collections::BTreeSet;

use rsp_common::AppError;
use rsp_infra::entity::{rustup_package_file, rustup_target_matrix};
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QuerySelect};
use serde::{Deserialize, Serialize};

use crate::bundle::{ARCHIVE_FORMATS, COMPONENT_GROUPS, MATRIX_WILDCARD, PLATFORM_GROUPS};
use crate::path::ROLLING_CHANNELS;
use crate::platform::{RustupPlatformView, platform_views};
use utoipa::ToSchema;

/// 分组视图：稳定名称、展示名与组内取值。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupGroupView {
    /// 协议中的稳定名称。
    pub name: String,
    /// 展示名。
    pub label: String,
    /// 组内取值；空数组表示不限制。
    pub values: Vec<String>,
}

/// rustup 候选值目录。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupCatalogView {
    /// 可用 host triple，已剔除通配符 `*`。
    pub hosts: Vec<String>,
    /// 可用 target triple，已剔除通配符 `*`。
    pub targets: Vec<String>,
    /// 目标平台按「架构 / 系统 / ABI」拆解的明细，与 `targets` 一一对应。
    pub platforms: Vec<RustupPlatformView>,
    /// 目标矩阵中的 component 名称。
    pub components: Vec<String>,
    /// 已同步的包名，用于同步任务的组件过滤。
    pub packages: Vec<String>,
    /// 平台组。
    pub platform_groups: Vec<RustupGroupView>,
    /// 组件组。
    pub component_groups: Vec<RustupGroupView>,
    /// 滚动通道。
    pub channels: Vec<String>,
    /// 支持的制品压缩格式。
    pub archive_formats: Vec<String>,
}

/// rustup 候选值目录服务。
#[derive(Debug, Clone)]
pub struct RustupCatalogService {
    db: DatabaseConnection,
}

impl RustupCatalogService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// 汇总全部候选值：矩阵维度、包名、分组、通道与压缩格式。
    pub async fn catalog(&self) -> Result<RustupCatalogView, AppError> {
        let hosts = self
            .matrix_values(rustup_target_matrix::Column::HostTriple)
            .await?;
        let targets = self
            .matrix_values(rustup_target_matrix::Column::TargetTriple)
            .await?;
        let components = self
            .matrix_values(rustup_target_matrix::Column::ComponentName)
            .await?;
        let packages = self.package_names().await?;
        let platforms = platform_views(&targets);
        Ok(RustupCatalogView {
            hosts,
            platforms,
            targets,
            components,
            packages,
            platform_groups: PLATFORM_GROUPS
                .iter()
                .map(|group| RustupGroupView {
                    name: group.name.to_owned(),
                    label: group.label.to_owned(),
                    values: group.hosts.iter().map(|host| (*host).to_owned()).collect(),
                })
                .collect(),
            component_groups: COMPONENT_GROUPS
                .iter()
                .map(|group| RustupGroupView {
                    name: group.name.to_owned(),
                    label: group.label.to_owned(),
                    values: group
                        .components
                        .iter()
                        .map(|component| (*component).to_owned())
                        .collect(),
                })
                .collect(),
            channels: ROLLING_CHANNELS
                .iter()
                .map(|channel| (*channel).to_owned())
                .collect(),
            archive_formats: ARCHIVE_FORMATS
                .iter()
                .map(|format| (*format).to_owned())
                .collect(),
        })
    }

    /// 查询矩阵中某一维度的去重取值，剔除通配符与空值。
    async fn matrix_values(
        &self,
        column: rustup_target_matrix::Column,
    ) -> Result<Vec<String>, AppError> {
        let values = rustup_target_matrix::Entity::find()
            .select_only()
            .column(column)
            .filter(rustup_target_matrix::Column::Available.eq(true))
            .distinct()
            .into_tuple::<String>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(sorted_candidates(values))
    }

    /// 查询已同步的包名，用于同步任务的组件过滤。
    async fn package_names(&self) -> Result<Vec<String>, AppError> {
        let values = rustup_package_file::Entity::find()
            .select_only()
            .column(rustup_package_file::Column::PackageName)
            .filter(rustup_package_file::Column::Available.eq(true))
            .distinct()
            .into_tuple::<String>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(sorted_candidates(values))
    }
}

/// 去空白、剔除通配符、去重并排序。
fn sorted_candidates(values: Vec<String>) -> Vec<String> {
    let values: BTreeSet<String> = values
        .into_iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty() && value != MATRIX_WILDCARD)
        .collect();
    values.into_iter().collect()
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 候选值目录数据库操作失败");
    AppError::new(rsp_common::ErrorCode::InternalError).with_source(error)
}
