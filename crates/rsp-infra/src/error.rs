//! 基础设施错误。

/// 基础设施层错误。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InfraError {
    /// 存储路径非法或越界。
    #[error("存储路径非法: {0}")]
    InvalidPath(String),
    /// 文件读写失败。
    #[error("文件操作失败 {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    /// 资源不存在。
    #[error("资源不存在: {0}")]
    NotFound(String),
    /// 数据库迁移失败。
    #[error("数据库迁移失败: {0}")]
    Migration(String),
}
