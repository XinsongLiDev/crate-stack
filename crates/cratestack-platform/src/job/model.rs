//! 任务域模型：任务类型、任务状态与响应 DTO。
//!
//! 稳定 `int code` 见 `docs/protocols/enums.md`，字段。

use cratestack_common::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};

/// 任务类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[non_exhaustive]
pub enum JobType {
    /// rustup 同步。
    RustupSync = 1,
    /// Cargo 代理预取。
    CargoProxyPrefetch = 2,
    /// 导入。
    Import = 3,
    /// 导出。
    Export = 4,
    /// 本地导入收件箱扫描。
    LocalImportScan = 5,
    /// 元数据重建。
    MetadataRebuild = 6,
    /// 存储对账。
    StorageReconcile = 7,
    /// Cargo 仓库导出。
    CargoExport = 8,
    /// rustup 仓库导入。
    RustupImport = 9,
    /// Cargo 散装 crate 批量导入。
    CargoCrateImport = 10,
    /// Cargo 仓库包打包。
    CargoBundlePack = 11,
}

impl JobType {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 按稳定协议值解析。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::RustupSync),
            2 => Ok(Self::CargoProxyPrefetch),
            3 => Ok(Self::Import),
            4 => Ok(Self::Export),
            5 => Ok(Self::LocalImportScan),
            6 => Ok(Self::MetadataRebuild),
            7 => Ok(Self::StorageReconcile),
            8 => Ok(Self::CargoExport),
            9 => Ok(Self::RustupImport),
            10 => Ok(Self::CargoCrateImport),
            11 => Ok(Self::CargoBundlePack),
            _ => Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!("未知任务类型 code: {code}"),
            )),
        }
    }

    /// 任务类型名称，用于默认标题。
    pub const fn label(self) -> &'static str {
        match self {
            Self::RustupSync => "rustup 同步",
            Self::CargoProxyPrefetch => "Cargo 代理预取",
            Self::Import => "仓库导入",
            Self::Export => "仓库导出",
            Self::LocalImportScan => "导入收件箱扫描",
            Self::MetadataRebuild => "元数据重建",
            Self::StorageReconcile => "存储对账",
            Self::CargoExport => "Cargo 仓库导出",
            Self::RustupImport => "rustup 仓库导入",
            Self::CargoCrateImport => "Cargo 散装 crate 导入",
            Self::CargoBundlePack => "Cargo 仓库包打包",
        }
    }
}

/// 任务状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
#[non_exhaustive]
pub enum JobStatus {
    /// 等待执行。
    Pending = 1,
    /// 执行中。
    Running = 2,
    /// 成功。
    Success = 3,
    /// 失败。
    Failed = 4,
    /// 已取消。
    Canceled = 5,
}

impl JobStatus {
    /// 稳定协议值。
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// 按稳定协议值解析。
    pub fn from_code(code: i32) -> Result<Self, AppError> {
        match code {
            1 => Ok(Self::Pending),
            2 => Ok(Self::Running),
            3 => Ok(Self::Success),
            4 => Ok(Self::Failed),
            5 => Ok(Self::Canceled),
            _ => Err(AppError::with_message(
                ErrorCode::ValidationFailed,
                format!("未知任务状态 code: {code}"),
            )),
        }
    }

    /// 是否为终态。
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Success | Self::Failed | Self::Canceled)
    }
}

/// 任务视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: i64,
    /// 任务类型，JSON 字段名为 `type`。
    #[serde(rename = "type")]
    pub job_type: i32,
    pub status: i32,
    pub title: String,
    pub progress: i32,
    pub request_json: Option<String>,
    pub result_json: Option<String>,
    pub error_message: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl JobView {
    /// 由实体模型构造视图。
    pub fn from_model(model: &cratestack_infra::entity::job::Model) -> Self {
        Self {
            id: model.id,
            job_type: model.job_type,
            status: model.status,
            title: model.title.clone(),
            progress: model.progress,
            request_json: model.request_json.clone(),
            result_json: model.result_json.clone(),
            error_message: model.error_message.clone(),
            created_at: model.created_at.with_timezone(&chrono::Utc),
            updated_at: model.updated_at.with_timezone(&chrono::Utc),
        }
    }
}
