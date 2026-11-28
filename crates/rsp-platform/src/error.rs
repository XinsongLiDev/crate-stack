//! 平台域错误。

/// 平台域错误。
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// 仓库编码已存在。
    #[error("仓库编码已存在: {0}")]
    RepositoryCodeConflict(String),
    /// 仓库不存在。
    #[error("仓库不存在: {0}")]
    RepositoryNotFound(String),
}
