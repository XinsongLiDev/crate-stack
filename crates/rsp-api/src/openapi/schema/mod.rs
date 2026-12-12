//! OpenAPI 组件 schema。
//!
//! 只为响应外壳与高频视图定义精确 schema；字段极多的内部结构用自由对象表示，
//! 避免把 200 余个 DTO 全部改造成 `ToSchema`。

use utoipa::openapi::{Components, ComponentsBuilder, RefOr, Schema};

use super::support::{
    array, boolean, date_time, int64, integer, number, obj, object, reference, string,
};

/// 分页响应体。
fn page_result() -> RefOr<Schema> {
    obj(
        &[
            ("items", array(object())),
            ("page", int64()),
            ("size", int64()),
            ("total", int64()),
            ("hasNext", boolean()),
        ],
        &["items", "page", "size", "total", "hasNext"],
    )
}

/// 构造全部组件。
pub fn components() -> Components {
    let builder = ComponentsBuilder::new()
        .schema("PageResult", page_result())
        .schema("CargoErrorResponse", cargo_error_response())
        .schema("JobView", job_view())
        .schema("RepositoryView", repository_view())
        .schema("RepositoryConfigView", repository_config_view())
        .schema("ProxyRepositoryView", proxy_repository_view())
        .schema("ProxyBindingView", proxy_binding_view())
        .schema("ProxyEndpointTestView", proxy_endpoint_test_view())
        .schema("ProxyTestView", proxy_test_view())
        .schema("ProxyUpstreamDiscoveryView", proxy_discovery_view())
        .schema("ProxyUpstreamPresetView", proxy_preset_view())
        .schema("AdminSessionView", admin_session_view())
        .schema("AdminRoleView", admin_role_view())
        .schema("AdminUserView", admin_user_view())
        .schema("AdminPermissionView", admin_permission_view())
        .schema("ArtifactView", artifact_view())
        .schema("DashboardView", dashboard_view())
        .schema("NetworkEnvironmentView", network_environment_view())
        .schema("MemorySnapshot", memory_snapshot_view())
        .schema("SystemMetricsView", system_metrics_view())
        .schema("SystemLogFilesView", system_log_files_view())
        .schema("SystemLogTailView", system_log_tail_view())
        .schema("StorageUsageView", storage_usage_view())
        .schema("CargoUserResponse", cargo_user_view())
        .schema("CrateVersionView", crate_version_view())
        .schema("CargoIndexRebuildResponse", cargo_rebuild_view())
        .schema("ChunkUploadSessionResponse", chunk_session_view())
        .schema("ChunkUploadPartResponse", chunk_part_view())
        .schema("ArtifactImportResponse", artifact_import_view())
        .schema("CargoRepositoryImportSetResponse", cargo_import_set_view())
        .schema("RepositoryImportResponse", repository_import_view())
        .schema("CargoExportTaskResult", cargo_export_result_view())
        .schema("CargoRepositoryExportBundleResult", cargo_bundle_view())
        .schema("LocalScanConfigResponse", local_scan_config_view())
        .schema("LocalScanResponse", local_scan_response_view())
        .schema("RustupSnapshotView", rustup_snapshot_view())
        .schema("RustupPackageFileView", rustup_package_file_view())
        .schema("RustupMatrixView", rustup_matrix_view())
        .schema("RustupSnapshotOptionsView", rustup_snapshot_options_view())
        .schema("RustupGroupView", rustup_group_view())
        .schema("RustupPlatformView", rustup_platform_view())
        .schema("RustupCatalogView", rustup_catalog_view())
        .schema("RustupSnapshotDeleteView", rustup_snapshot_delete_view())
        .schema("RustupReleaseVersionView", rustup_release_view())
        .schema("RustupReleaseSyncView", rustup_release_sync_view())
        .schema("RustupChannelPointerView", rustup_channel_view())
        .schema("RustupSyncTaskView", rustup_sync_task_view())
        .schema("RustupSyncTaskFileView", rustup_sync_file_view())
        .schema(
            "RustupSyncTaskFileCountsView",
            rustup_sync_file_counts_view(),
        )
        .schema("RustupSyncTaskLiveView", rustup_sync_live_view())
        .schema("RustupSyncTaskControlView", rustup_sync_control_view())
        .schema("RustupExportTaskResult", rustup_export_result_view())
        .schema("RustupSnapshotImportResponse", rustup_import_view())
        .schema(
            "RustupMultiVolumeUploadSessionResponse",
            rustup_upload_session_view(),
        )
        .schema(
            "RustupVolumeChunkProgressResponse",
            rustup_volume_chunk_progress_view(),
        )
        .schema(
            "RustupRepositoryMultiVolumeExportResponse",
            rustup_multivolume_export_view(),
        )
        .schema("RustupExportPrecheck", rustup_export_precheck_view())
        .schema("WebhookEndpointView", webhook_endpoint_view())
        .schema("WebhookDeliveryView", webhook_delivery_view());
    builder.build()
}

mod admin;
mod cargo;
mod common;
mod proxy;
mod rustup;
mod system;
mod webhook;

use admin::*;
use cargo::*;
use common::*;
use proxy::*;
use rustup::*;
use system::*;
use webhook::*;
