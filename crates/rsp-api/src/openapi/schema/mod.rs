//! OpenAPI 组件 schema。
//!
//! 组件全部由各域 DTO 上的 `#[derive(ToSchema)]` 派生：字段、可选性与 `serde` 重命名
//! 都直接来自结构体定义，代码是文档的唯一事实来源，不再维护一份手抄的字段清单。
//! 本模块只负责把派生结果注册进 [`Components`]，并递归收集视图引用到的嵌套类型，
//! 保证文档里不出现无法解析的 `$ref`。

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
use rsp_platform::admin::{AdminRoleView, AdminSessionView, AdminUserView};
use rsp_platform::artifact::ArtifactView;
use rsp_platform::dashboard::DashboardView;
use rsp_platform::environment::NetworkEnvironmentView;
use rsp_platform::job::JobView;
use rsp_platform::proxy::{
    ProxyEndpointTestView, ProxyTestView, ProxyUpstreamDiscoveryView, ProxyUpstreamPresetView,
};
use rsp_platform::repository::{
    ProxyBindingView, ProxyRepositoryView, RepositoryConfigView, RepositoryView,
};
use rsp_platform::storage_usage::StorageUsageView;
use rsp_platform::webhook::{WebhookDeliveryView, WebhookEndpointView};
use rsp_rustup::bundle::{
    RustupExportPrecheck, RustupMultiVolumeUploadSessionResponse,
    RustupRepositoryMultiVolumeExportResponse, RustupSnapshotImportResponse,
    RustupVolumeChunkProgressResponse,
};
use rsp_rustup::{
    RustupCachePageView, RustupCacheSummaryView, RustupCatalogView, RustupChannelPointerView,
    RustupExportTaskResult, RustupGroupView, RustupMatrixView, RustupMetadataCheckView,
    RustupPackageFileView, RustupPlatformView, RustupReleaseSyncView, RustupReleaseVersionView,
    RustupSnapshotDeleteView, RustupSnapshotOptionsView, RustupSnapshotView,
    RustupSyncTaskControlView, RustupSyncTaskFileCountsView, RustupSyncTaskFileView,
    RustupSyncTaskLiveView, RustupSyncTaskView, TrimRustupCacheView,
};

/// 构造全部组件。
///
/// 每个视图先把自己的嵌套类型收集进 `nested`，再注册自身；嵌套类型按名称去重，
/// 因此同一类型被多个视图引用时只会出现一次。
pub fn components() -> Components {
    let mut nested: Vec<(String, RefOr<Schema>)> = Vec::new();
    let builder = ComponentsBuilder::new();
    let builder = register::<CargoErrorResponse>(builder, &mut nested);
    let builder = register::<JobView>(builder, &mut nested);
    let builder = register::<RepositoryView>(builder, &mut nested);
    let builder = register::<RepositoryConfigView>(builder, &mut nested);
    let builder = register::<ProxyRepositoryView>(builder, &mut nested);
    let builder = register::<ProxyBindingView>(builder, &mut nested);
    let builder = register::<ProxyEndpointTestView>(builder, &mut nested);
    let builder = register::<ProxyTestView>(builder, &mut nested);
    let builder = register::<ProxyUpstreamDiscoveryView>(builder, &mut nested);
    let builder = register::<ProxyUpstreamPresetView>(builder, &mut nested);
    let builder = register::<AdminSessionView>(builder, &mut nested);
    let builder = register::<AdminRoleView>(builder, &mut nested);
    let builder = register::<AdminUserView>(builder, &mut nested);
    // 权限目录条目只有内部结构体，靠 `#[schema(as = ...)]` 对外暴露稳定组件名。
    let builder = register::<PermissionView>(builder, &mut nested);
    let builder = register::<ArtifactView>(builder, &mut nested);
    let builder = register::<DashboardView>(builder, &mut nested);
    let builder = register::<NetworkEnvironmentView>(builder, &mut nested);
    let builder = register::<MemorySnapshot>(builder, &mut nested);
    let builder = register::<SystemMetricsView>(builder, &mut nested);
    let builder = register::<SystemLogFilesView>(builder, &mut nested);
    let builder = register::<SystemLogTailView>(builder, &mut nested);
    let builder = register::<StorageUsageView>(builder, &mut nested);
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
    let builder = register::<TrimRustupCacheView>(builder, &mut nested);
    let builder = register::<RustupExportTaskResult>(builder, &mut nested);
    let builder = register::<RustupSnapshotImportResponse>(builder, &mut nested);
    let builder = register::<RustupMultiVolumeUploadSessionResponse>(builder, &mut nested);
    let builder = register::<RustupVolumeChunkProgressResponse>(builder, &mut nested);
    let builder = register::<RustupRepositoryMultiVolumeExportResponse>(builder, &mut nested);
    let builder = register::<RustupExportPrecheck>(builder, &mut nested);
    let builder = register::<WebhookEndpointView>(builder, &mut nested);
    let builder = register::<WebhookDeliveryView>(builder, &mut nested);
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
