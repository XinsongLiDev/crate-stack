//! OpenAPI 组件 schema。
//!
//! 所有视图与请求 DTO 均派生 `#[derive(ToSchema)]`，字段、可选性与 `serde` 重命名直接来自
//! 结构体定义；只有没有对应 Rust 结构的健康检查响应在路由里手写 schema。
//!
//! 本模块负责把组件注册进 [`Components`]，并递归收集派生类型引用到的嵌套类型，
//! 保证文档里不出现无法解析的 `$ref`。

use utoipa::ToSchema;
use utoipa::openapi::{Components, ComponentsBuilder, RefOr, Schema};

use crate::metrics::SystemMetricsView;
use crate::routes::admin_role::PermissionView;
use crate::routes::repository::RepositoryImportResponse;
use crate::routes::rustup_catalog::RustupClientConfigView;
use crate::routes::system::{SystemLogFilesView, SystemLogTailView};
use cratestack_cargo::{
    ArtifactImportResponse, CargoBundlePackTaskResult, CargoErrorResponse, CargoExportTaskResult,
    CargoIndexRebuildResponse, CargoOwnerMutationRequest, CargoRepositoryImportSetResponse,
    CargoUserCreateRequest, CargoUserResponse, CargoUserUpdateRequest, ChunkUploadPartResponse,
    ChunkUploadSessionResponse, CrateVersionView, CreateCargoExportTaskRequest,
    CreateChunkUploadRequest, CreateLocalScanTaskRequest, LocalScanConfigResponse,
    LocalScanRequest, LocalScanResponse,
};
use cratestack_infra::MemorySnapshot;
use cratestack_platform::proxy::{
    CreateBindingRequest, CreateProxyRepositoryRequest, DiscoverProxyUpstreamRequest,
    ProxyBindingView, ProxyEndpointTestView, ProxyRepositoryView, ProxyTestView,
    ProxyUpstreamDiscoveryView, ProxyUpstreamEndpointView, ProxyUpstreamPresetView,
    UpdateBindingRequest, UpdateProxyRepositoryRequest,
};
use cratestack_platform::repository::{
    CreateRepositoryRequest, ProxyMemberRequest, RepositoryConfigRequest, RepositoryConfigView,
    RepositoryView,
};
use cratestack_platform::{
    AdminRoleCreateRequest, AdminRoleUpdateRequest, AdminRoleView, AdminSessionRequest,
    AdminSessionView, AdminUserCreateRequest, AdminUserUpdateRequest, AdminUserView, ArtifactView,
    CreateWebhookRequest, DashboardView, JobView, NetworkEnvironmentView, StorageFilesystemView,
    StorageUsageEntry, StorageUsageView, UpdateWebhookRequest, WebhookDeliveryView,
    WebhookEndpointView,
};
use cratestack_rustup::bundle::{
    RustupExportPrecheck, RustupMultiVolumeUploadSessionRequest,
    RustupMultiVolumeUploadSessionResponse, RustupRepositoryExportSelection,
    RustupRepositoryImportSelection, RustupRepositoryMultiVolumeExportResponse,
    RustupRepositoryV2MultiVolumeManifest, RustupSnapshotImportResponse,
    RustupVolumeChunkProgressResponse,
};
use cratestack_rustup::export_task::CreateRustupExportTaskRequest;
use cratestack_rustup::{
    CreateRustupSyncTaskRequest, PromoteRustupChannelRequest, PullRustupCacheRequest,
    PullRustupSnapshotMissingRequest, RustupCacheDiscoveryPageView,
    RustupCacheDiscoverySummaryView, RustupCachePageView, RustupCacheSummaryView,
    RustupCatalogView, RustupChannelPointerView, RustupExportTaskResult, RustupGroupView,
    RustupMatrixView, RustupMetadataCheckRequest, RustupMetadataCheckView, RustupPlatformView,
    RustupReleaseSyncView, RustupReleaseVersionView, RustupSnapshotDeleteView,
    RustupSnapshotFilesPageView, RustupSnapshotFilesSummaryView, RustupSnapshotOptionsView,
    RustupSnapshotSupplementFileView, RustupSnapshotSupplementPreviewView, RustupSnapshotView,
    RustupSyncTaskControlView, RustupSyncTaskFileCountsView, RustupSyncTaskFileView,
    RustupSyncTaskLiveView, RustupSyncTaskView, RustupVersionPlatformView,
    RustupVersionPlatformsView, TrimRustupCacheRequest, TrimRustupCacheView,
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
    let builder = register::<ProxyUpstreamEndpointView>(builder, &mut nested);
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
    let builder = register::<StorageFilesystemView>(builder, &mut nested);
    let builder = register::<StorageUsageEntry>(builder, &mut nested);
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
    let builder = register::<RustupSnapshotFilesSummaryView>(builder, &mut nested);
    let builder = register::<RustupSnapshotFilesPageView>(builder, &mut nested);
    let builder = register::<RustupSnapshotSupplementFileView>(builder, &mut nested);
    let builder = register::<RustupSnapshotSupplementPreviewView>(builder, &mut nested);
    let builder = register::<RustupMatrixView>(builder, &mut nested);
    let builder = register::<RustupSnapshotOptionsView>(builder, &mut nested);
    let builder = register::<RustupGroupView>(builder, &mut nested);
    let builder = register::<RustupPlatformView>(builder, &mut nested);
    let builder = register::<RustupCatalogView>(builder, &mut nested);
    let builder = register::<RustupVersionPlatformsView>(builder, &mut nested);
    let builder = register::<RustupVersionPlatformView>(builder, &mut nested);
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
    let builder = register::<WebhookEndpointView>(builder, &mut nested);
    let builder = register::<WebhookDeliveryView>(builder, &mut nested);
    // 请求 DTO：直接由 serde 结构派生，与路由实际接收体保持一致。
    let builder = register::<AdminSessionRequest>(builder, &mut nested);
    let builder = register::<AdminRoleCreateRequest>(builder, &mut nested);
    let builder = register::<AdminRoleUpdateRequest>(builder, &mut nested);
    let builder = register::<AdminUserCreateRequest>(builder, &mut nested);
    let builder = register::<AdminUserUpdateRequest>(builder, &mut nested);
    let builder = register::<CreateWebhookRequest>(builder, &mut nested);
    let builder = register::<UpdateWebhookRequest>(builder, &mut nested);
    let builder = register::<CreateRepositoryRequest>(builder, &mut nested);
    let builder = register::<ProxyMemberRequest>(builder, &mut nested);
    let builder = register::<RepositoryConfigRequest>(builder, &mut nested);
    let builder = register::<CreateProxyRepositoryRequest>(builder, &mut nested);
    let builder = register::<UpdateProxyRepositoryRequest>(builder, &mut nested);
    let builder = register::<DiscoverProxyUpstreamRequest>(builder, &mut nested);
    let builder = register::<CreateBindingRequest>(builder, &mut nested);
    let builder = register::<UpdateBindingRequest>(builder, &mut nested);
    let builder = register::<CargoOwnerMutationRequest>(builder, &mut nested);
    let builder = register::<CargoUserCreateRequest>(builder, &mut nested);
    let builder = register::<CargoUserUpdateRequest>(builder, &mut nested);
    let builder = register::<CreateChunkUploadRequest>(builder, &mut nested);
    let builder = register::<LocalScanRequest>(builder, &mut nested);
    let builder = register::<CreateLocalScanTaskRequest>(builder, &mut nested);
    let builder = register::<CreateCargoExportTaskRequest>(builder, &mut nested);
    let builder = register::<CreateRustupExportTaskRequest>(builder, &mut nested);
    let builder = register::<TrimRustupCacheRequest>(builder, &mut nested);
    let builder = register::<PromoteRustupChannelRequest>(builder, &mut nested);
    let builder = register::<CreateRustupSyncTaskRequest>(builder, &mut nested);
    let builder = register::<PullRustupSnapshotMissingRequest>(builder, &mut nested);
    let builder = register::<PullRustupCacheRequest>(builder, &mut nested);
    let builder = register::<RustupMetadataCheckRequest>(builder, &mut nested);
    let builder = register::<RustupRepositoryExportSelection>(builder, &mut nested);
    let builder = register::<RustupRepositoryImportSelection>(builder, &mut nested);
    let builder = register::<RustupRepositoryV2MultiVolumeManifest>(builder, &mut nested);
    let builder = register::<RustupMultiVolumeUploadSessionRequest>(builder, &mut nested);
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
