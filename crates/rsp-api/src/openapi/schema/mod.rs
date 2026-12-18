//! OpenAPI 组件 schema。
//!
//! 组件按来源分两类：
//!
//! - `rsp-api`、`rsp-cargo`、`rsp-rustup`、`rsp-infra` 的视图仍派生 `#[derive(ToSchema)]`，
//!   字段、可选性与 `serde` 重命名直接来自结构体定义；
//! - `rsp-platform` 的领域视图不再依赖 `utoipa`，其 schema 由 [`platform`] 模块手写维护，
//!   字段必须与该 crate 中同名结构体的 `serde` 输出一致。
//!
//! 本模块负责把两类组件注册进 [`Components`]，并递归收集派生视图引用到的嵌套类型，
//! 保证文档里不出现无法解析的 `$ref`。

pub(crate) mod platform;

use utoipa::ToSchema;
use utoipa::openapi::{Components, ComponentsBuilder, RefOr, Schema};

use crate::metrics::SystemMetricsView;
use crate::routes::admin_role::PermissionView;
use crate::routes::repository::RepositoryImportResponse;
use crate::routes::rustup_catalog::RustupClientConfigView;
use crate::routes::system::{SystemLogFilesView, SystemLogTailView};
use rsp_cargo::{
    ArtifactImportResponse, CargoBundlePackTaskResult, CargoErrorResponse, CargoExportTaskResult,
    CargoIndexRebuildResponse, CargoRepositoryImportSetResponse, CargoUserResponse,
    ChunkUploadPartResponse, ChunkUploadSessionResponse, CrateVersionView, LocalScanConfigResponse,
    LocalScanResponse,
};
use rsp_infra::MemorySnapshot;
use rsp_rustup::bundle::{
    RustupExportPrecheck, RustupMultiVolumeUploadSessionResponse,
    RustupRepositoryMultiVolumeExportResponse, RustupSnapshotImportResponse,
    RustupVolumeChunkProgressResponse,
};
use rsp_rustup::{
    RustupCacheDiscoveryPageView, RustupCacheDiscoverySummaryView, RustupCachePageView,
    RustupCacheSummaryView, RustupCatalogView, RustupChannelPointerView, RustupExportTaskResult,
    RustupGroupView, RustupMatrixView, RustupMetadataCheckView, RustupPackageFileView,
    RustupPlatformView, RustupReleaseSyncView, RustupReleaseVersionView, RustupSnapshotDeleteView,
    RustupSnapshotOptionsView, RustupSnapshotView, RustupSyncTaskControlView,
    RustupSyncTaskFileCountsView, RustupSyncTaskFileView, RustupSyncTaskLiveView,
    RustupSyncTaskView, TrimRustupCacheView,
};

/// 构造全部组件。
///
/// 每个视图先把自己的嵌套类型收集进 `nested`，再注册自身；嵌套类型按名称去重，
/// 因此同一类型被多个视图引用时只会出现一次。
pub fn components() -> Components {
    let mut nested: Vec<(String, RefOr<Schema>)> = Vec::new();
    let builder = ComponentsBuilder::new();
    let builder = register::<CargoErrorResponse>(builder, &mut nested);
    let builder = builder.schema("JobView", platform::job_view());
    let builder = builder.schema("RepositoryView", platform::repository_view());
    let builder = builder.schema("RepositoryConfigView", platform::repository_config_view());
    let builder = builder.schema("ProxyRepositoryView", platform::proxy_repository_view());
    let builder = builder.schema("ProxyBindingView", platform::proxy_binding_view());
    let builder = builder.schema(
        "ProxyEndpointTestView",
        platform::proxy_endpoint_test_view(),
    );
    let builder = builder.schema("ProxyTestView", platform::proxy_test_view());
    let builder = builder.schema(
        "ProxyUpstreamDiscoveryView",
        platform::proxy_upstream_discovery_view(),
    );
    // 上游发现结果里的端点条目同样作为独立组件暴露。
    let builder = builder.schema(
        "ProxyUpstreamEndpointView",
        platform::proxy_upstream_endpoint_view(),
    );
    let builder = builder.schema(
        "ProxyUpstreamPresetView",
        platform::proxy_upstream_preset_view(),
    );
    let builder = builder.schema("AdminSessionView", platform::admin_session_view());
    let builder = builder.schema("AdminRoleView", platform::admin_role_view());
    let builder = builder.schema("AdminUserView", platform::admin_user_view());
    // 权限目录条目只有内部结构体，靠 `#[schema(as = ...)]` 对外暴露稳定组件名。
    let builder = register::<PermissionView>(builder, &mut nested);
    let builder = builder.schema("ArtifactView", platform::artifact_view());
    let builder = builder.schema("DashboardView", platform::dashboard_view());
    let builder = builder.schema(
        "NetworkEnvironmentView",
        platform::network_environment_view(),
    );
    let builder = register::<MemorySnapshot>(builder, &mut nested);
    let builder = register::<SystemMetricsView>(builder, &mut nested);
    let builder = register::<SystemLogFilesView>(builder, &mut nested);
    let builder = register::<SystemLogTailView>(builder, &mut nested);
    let builder = builder.schema("StorageUsageView", platform::storage_usage_view());
    let builder = builder.schema("StorageFilesystemView", platform::storage_filesystem_view());
    let builder = builder.schema("StorageUsageEntry", platform::storage_usage_entry());
    let builder = register::<CargoUserResponse>(builder, &mut nested);
    let builder = register::<CrateVersionView>(builder, &mut nested);
    let builder = register::<CargoIndexRebuildResponse>(builder, &mut nested);
    let builder = register::<ChunkUploadSessionResponse>(builder, &mut nested);
    let builder = register::<ChunkUploadPartResponse>(builder, &mut nested);
    let builder = register::<ArtifactImportResponse>(builder, &mut nested);
    let builder = register::<CargoRepositoryImportSetResponse>(builder, &mut nested);
    let builder = register::<RepositoryImportResponse>(builder, &mut nested);
    let builder = register::<CargoExportTaskResult>(builder, &mut nested);
    let builder = register::<CargoBundlePackTaskResult>(builder, &mut nested);
    let builder = register::<LocalScanConfigResponse>(builder, &mut nested);
    let builder = register::<LocalScanResponse>(builder, &mut nested);
    let builder = register::<RustupSnapshotView>(builder, &mut nested);
    let builder = register::<RustupPackageFileView>(builder, &mut nested);
    let builder = register::<RustupMatrixView>(builder, &mut nested);
    let builder = register::<RustupSnapshotOptionsView>(builder, &mut nested);
    let builder = register::<RustupGroupView>(builder, &mut nested);
    let builder = register::<RustupPlatformView>(builder, &mut nested);
    let builder = register::<RustupCatalogView>(builder, &mut nested);
    let builder = register::<RustupClientConfigView>(builder, &mut nested);
    let builder = register::<RustupSnapshotDeleteView>(builder, &mut nested);
    let builder = register::<RustupReleaseVersionView>(builder, &mut nested);
    let builder = register::<RustupReleaseSyncView>(builder, &mut nested);
    let builder = register::<RustupChannelPointerView>(builder, &mut nested);
    let builder = register::<RustupSyncTaskView>(builder, &mut nested);
    let builder = register::<RustupSyncTaskFileView>(builder, &mut nested);
    let builder = register::<RustupSyncTaskFileCountsView>(builder, &mut nested);
    let builder = register::<RustupSyncTaskLiveView>(builder, &mut nested);
    let builder = register::<RustupSyncTaskControlView>(builder, &mut nested);
    let builder = register::<RustupMetadataCheckView>(builder, &mut nested);
    let builder = register::<RustupCachePageView>(builder, &mut nested);
    let builder = register::<RustupCacheSummaryView>(builder, &mut nested);
    let builder = register::<RustupCacheDiscoveryPageView>(builder, &mut nested);
    let builder = register::<RustupCacheDiscoverySummaryView>(builder, &mut nested);
    let builder = register::<TrimRustupCacheView>(builder, &mut nested);
    let builder = register::<RustupExportTaskResult>(builder, &mut nested);
    let builder = register::<RustupSnapshotImportResponse>(builder, &mut nested);
    let builder = register::<RustupMultiVolumeUploadSessionResponse>(builder, &mut nested);
    let builder = register::<RustupVolumeChunkProgressResponse>(builder, &mut nested);
    let builder = register::<RustupRepositoryMultiVolumeExportResponse>(builder, &mut nested);
    let builder = register::<RustupExportPrecheck>(builder, &mut nested);
    let builder = builder.schema("WebhookEndpointView", platform::webhook_endpoint_view());
    let builder = builder.schema("WebhookDeliveryView", platform::webhook_delivery_view());
    builder.schemas_from_iter(nested).build()
}

/// 注册一个视图，同时收集它引用到的嵌套类型。
fn register<T: ToSchema>(
    builder: ComponentsBuilder,
    nested: &mut Vec<(String, RefOr<Schema>)>,
) -> ComponentsBuilder {
    T::schemas(nested);
    builder.schema_from::<T>()
}
