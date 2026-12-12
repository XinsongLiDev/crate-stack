//! 通用响应外壳与仓库视图的 schema。

use super::*;

/// Cargo 原生错误响应。
pub(super) fn cargo_error_response() -> RefOr<Schema> {
    obj(
        &[("errors", array(obj(&[("detail", string())], &["detail"])))],
        &["errors"],
    )
}

/// 任务视图。
pub(super) fn job_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("type", integer()),
            ("status", integer()),
            ("title", string()),
            ("progress", integer()),
            ("requestJson", string()),
            ("resultJson", string()),
            ("errorMessage", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "type",
            "status",
            "title",
            "progress",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 仓库视图。
pub(super) fn repository_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("code", string()),
            ("name", string()),
            ("kind", integer()),
            ("description", string()),
            ("enabled", boolean()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "code",
            "name",
            "kind",
            "enabled",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 仓库配置视图。
pub(super) fn repository_config_view() -> RefOr<Schema> {
    obj(
        &[
            ("repository", reference("RepositoryView")),
            ("proxyMembers", array(reference("ProxyBindingView"))),
            (
                "availableProxyRepositories",
                array(reference("ProxyRepositoryView")),
            ),
        ],
        &["repository", "proxyMembers", "availableProxyRepositories"],
    )
}

/// 制品视图。
pub(super) fn artifact_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("kind", integer()),
            ("source", integer()),
            ("packageName", string()),
            ("packageVersion", string()),
            ("fileName", string()),
            ("sizeBytes", int64()),
            ("sha256", string()),
            ("contentType", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "kind",
            "source",
            "fileName",
            "sizeBytes",
            "sha256",
            "createdAt",
            "updatedAt",
        ],
    )
}
