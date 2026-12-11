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

/// Cargo 原生错误响应。
fn cargo_error_response() -> RefOr<Schema> {
    obj(
        &[("errors", array(obj(&[("detail", string())], &["detail"])))],
        &["errors"],
    )
}

/// 任务视图。
fn job_view() -> RefOr<Schema> {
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
fn repository_view() -> RefOr<Schema> {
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
fn repository_config_view() -> RefOr<Schema> {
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

/// 代理仓库视图。
fn proxy_repository_view() -> RefOr<Schema> {
    let optional_strings = [
        "upstreamBaseUrl",
        "cargoIndexUrl",
        "cargoCratesUrl",
        "rustupDistUrl",
        "rustupUpdateUrl",
        "httpProxyUrl",
        "userAgent",
    ];
    let optional_ints = [
        "connectTimeoutMs",
        "readTimeoutMs",
        "responseTimeoutMs",
        "downloadIdleTimeoutMs",
        "downloadTotalTimeoutMs",
        "retryCount",
        "retryBackoffMs",
        "maxRedirects",
        "maxConcurrentDownloads",
    ];
    let mut props: Vec<(&str, RefOr<Schema>)> = vec![
        ("id", int64()),
        ("code", string()),
        ("name", string()),
        ("protocolType", integer()),
    ];
    for name in optional_strings {
        props.push((name, string()));
    }
    props.push(("enabled", boolean()));
    for name in optional_ints {
        props.push((name, integer()));
    }
    props.push(("tlsVerify", boolean()));
    props.push(("createdAt", date_time()));
    props.push(("updatedAt", date_time()));
    obj(
        &props,
        &[
            "id",
            "code",
            "name",
            "protocolType",
            "enabled",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 代理绑定视图。
fn proxy_binding_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("repositoryId", int64()),
            ("proxyRepositoryId", int64()),
            ("priority", integer()),
            ("failoverPolicy", string()),
            ("enabled", boolean()),
            ("proxyRepository", reference("ProxyRepositoryView")),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "repositoryId",
            "proxyRepositoryId",
            "priority",
            "failoverPolicy",
            "enabled",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 单个端点探测结果。
fn proxy_endpoint_test_view() -> RefOr<Schema> {
    obj(
        &[
            ("type", integer()),
            ("name", string()),
            ("upstreamRoot", string()),
            ("probePath", string()),
            ("probeUrl", string()),
            ("success", boolean()),
            ("statusCode", integer()),
            ("elapsedMillis", int64()),
            ("message", string()),
            ("repositoryId", int64()),
            ("repositoryCode", string()),
            ("repositoryName", string()),
            ("proxyRepositoryId", int64()),
            ("proxyRepositoryCode", string()),
            ("proxyRepositoryName", string()),
            ("bindingId", int64()),
            ("priority", integer()),
            ("bindingEnabled", boolean()),
            ("proxyRepositoryEnabled", boolean()),
        ],
        &["name", "success", "elapsedMillis", "message"],
    )
}

/// 端点探测汇总。
fn proxy_test_view() -> RefOr<Schema> {
    obj(
        &[
            ("enabled", boolean()),
            ("endpoints", array(reference("ProxyEndpointTestView"))),
        ],
        &["enabled", "endpoints"],
    )
}

/// 上游发现结果。
fn proxy_discovery_view() -> RefOr<Schema> {
    obj(
        &[
            ("upstreamBaseUrl", string()),
            ("source", integer()),
            ("confidence", integer()),
            (
                "endpoints",
                array(obj(
                    &[("kind", integer()), ("url", string())],
                    &["kind", "url"],
                )),
            ),
            ("warnings", array(string())),
        ],
        &[
            "upstreamBaseUrl",
            "source",
            "confidence",
            "endpoints",
            "warnings",
        ],
    )
}

/// 内置预设。
fn proxy_preset_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", string()),
            ("name", string()),
            ("baseUrl", string()),
            ("protocolTypes", array(integer())),
        ],
        &["id", "name", "baseUrl", "protocolTypes"],
    )
}

/// 日志文件清单视图。
fn system_log_files_view() -> RefOr<Schema> {
    let entry = obj(
        &[
            ("name", string()),
            ("sizeBytes", int64()),
            ("modifiedAt", date_time()),
            ("compressed", boolean()),
        ],
        &["name", "sizeBytes", "compressed"],
    );
    obj(
        &[("directory", string()), ("items", array(entry))],
        &["directory", "items"],
    )
}

/// 本地存储占用视图。
fn storage_usage_view() -> RefOr<Schema> {
    let entry = obj(
        &[
            ("key", string()),
            ("path", string()),
            ("exists", boolean()),
            ("bytes", int64()),
            ("fileCount", int64()),
            ("directoryCount", int64()),
            ("skippedCount", int64()),
            ("truncated", boolean()),
            ("external", boolean()),
            ("databaseBytes", int64()),
            ("scanned", boolean()),
        ],
        &[
            "key",
            "path",
            "exists",
            "bytes",
            "fileCount",
            "directoryCount",
            "skippedCount",
            "truncated",
            "external",
            "databaseBytes",
            "scanned",
        ],
    );
    let filesystem = obj(
        &[
            ("totalBytes", int64()),
            ("usedBytes", int64()),
            ("availableBytes", int64()),
            ("usagePercent", number()),
        ],
        &["totalBytes", "usedBytes", "availableBytes", "usagePercent"],
    );
    obj(
        &[
            ("storageRoot", string()),
            ("mode", string()),
            ("filesystem", filesystem),
            ("entries", array(entry)),
            ("totalBytes", int64()),
            ("externalBytes", int64()),
            ("databaseBytes", int64()),
            ("managedBytes", int64()),
            ("unregisteredBytes", int64()),
            ("truncated", boolean()),
            ("cached", boolean()),
            ("durationMs", int64()),
            ("scannedAt", date_time()),
        ],
        &[
            "storageRoot",
            "mode",
            "filesystem",
            "entries",
            "totalBytes",
            "externalBytes",
            "databaseBytes",
            "managedBytes",
            "truncated",
            "cached",
            "durationMs",
            "scannedAt",
        ],
    )
}

/// 日志尾部视图。
fn system_log_tail_view() -> RefOr<Schema> {
    obj(
        &[
            ("name", string()),
            ("compressed", boolean()),
            ("sizeBytes", int64()),
            ("returnedBytes", int64()),
            ("truncated", boolean()),
            ("content", string()),
        ],
        &[
            "name",
            "compressed",
            "sizeBytes",
            "returnedBytes",
            "truncated",
            "content",
        ],
    )
}

/// 管理端会话视图。
fn admin_session_view() -> RefOr<Schema> {
    obj(
        &[
            ("enabled", boolean()),
            ("authenticated", boolean()),
            ("username", string()),
            ("role", string()),
            ("roleCode", string()),
            ("level", integer()),
            ("permissions", array(integer())),
        ],
        &[
            "enabled",
            "authenticated",
            "role",
            "roleCode",
            "level",
            "permissions",
        ],
    )
}

/// 管理端角色视图。
fn admin_role_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("code", string()),
            ("name", string()),
            ("description", string()),
            ("level", integer()),
            ("permissions", array(integer())),
            ("builtin", boolean()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "code",
            "name",
            "level",
            "permissions",
            "builtin",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 管理端用户视图。
fn admin_user_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("username", string()),
            ("displayName", string()),
            ("roleCode", string()),
            ("roleName", string()),
            ("enabled", boolean()),
            ("description", string()),
            ("lastLoginAt", date_time()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "username",
            "roleCode",
            "enabled",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 权限目录条目视图。
fn admin_permission_view() -> RefOr<Schema> {
    obj(
        &[
            ("code", integer()),
            ("name", string()),
            ("categoryCode", string()),
        ],
        &["code", "name", "categoryCode"],
    )
}

/// 制品视图。
fn artifact_view() -> RefOr<Schema> {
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

/// 仪表盘视图。
fn dashboard_view() -> RefOr<Schema> {
    obj(
        &[
            ("cargoArtifacts", int64()),
            ("cargoRegistryVersions", int64()),
            ("rustupArtifacts", int64()),
            ("repositories", int64()),
            ("storageBytes", int64()),
        ],
        &[
            "cargoArtifacts",
            "cargoRegistryVersions",
            "rustupArtifacts",
            "repositories",
            "storageBytes",
        ],
    )
}

/// 网络环境视图。
fn network_environment_view() -> RefOr<Schema> {
    obj(
        &[
            ("deploymentMode", integer()),
            ("environment", integer()),
            ("offlineLock", boolean()),
            ("directUploadAllowed", boolean()),
            ("onlineRustupAllowed", boolean()),
            ("cargoProxyFetchAllowed", boolean()),
            ("detectedAt", date_time()),
            ("reasons", array(string())),
        ],
        &[
            "deploymentMode",
            "environment",
            "offlineLock",
            "directUploadAllowed",
            "onlineRustupAllowed",
            "cargoProxyFetchAllowed",
            "detectedAt",
            "reasons",
        ],
    )
}

/// 进程内存快照视图。
fn memory_snapshot_view() -> RefOr<Schema> {
    obj(
        &[
            ("available", boolean()),
            ("platform", string()),
            ("rssBytes", int64()),
            ("virtualBytes", int64()),
            ("dataBytes", int64()),
            ("peakRssBytes", int64()),
            ("searchCacheEntries", integer()),
            ("searchCacheMaxEntries", integer()),
        ],
        &["available", "platform"],
    )
}

/// 运行指标视图。
fn system_metrics_view() -> RefOr<Schema> {
    let host = obj(
        &[
            ("hostName", string()),
            ("osName", string()),
            ("osVersion", string()),
            ("kernelVersion", string()),
            ("cpuArch", string()),
            ("logicalCoreCount", integer()),
            ("physicalCoreCount", integer()),
            ("uptimeSeconds", int64()),
        ],
        &[
            "hostName",
            "osName",
            "osVersion",
            "kernelVersion",
            "cpuArch",
            "logicalCoreCount",
            "physicalCoreCount",
            "uptimeSeconds",
        ],
    );
    let cpu = obj(
        &[
            ("usagePercent", number()),
            ("perCoreUsagePercent", array(number())),
        ],
        &["usagePercent", "perCoreUsagePercent"],
    );
    let memory = obj(
        &[
            ("totalBytes", int64()),
            ("usedBytes", int64()),
            ("availableBytes", int64()),
            ("swapTotalBytes", int64()),
            ("swapUsedBytes", int64()),
        ],
        &[
            "totalBytes",
            "usedBytes",
            "availableBytes",
            "swapTotalBytes",
            "swapUsedBytes",
        ],
    );
    let load = obj(
        &[("one", number()), ("five", number()), ("fifteen", number())],
        &["one", "five", "fifteen"],
    );
    let disk = obj(
        &[
            ("name", string()),
            ("mountPoint", string()),
            ("fileSystem", string()),
            ("kind", string()),
            ("totalBytes", int64()),
            ("availableBytes", int64()),
            ("usedBytes", int64()),
            ("usagePercent", number()),
        ],
        &[
            "name",
            "mountPoint",
            "fileSystem",
            "kind",
            "totalBytes",
            "availableBytes",
            "usedBytes",
            "usagePercent",
        ],
    );
    let requests = obj(
        &[
            ("windowSeconds", int64()),
            ("windowRequests", int64()),
            ("qps", number()),
            ("windowErrors", int64()),
            ("windowErrorRatePercent", number()),
            ("avgLatencyMs", number()),
            ("maxLatencyMs", number()),
            ("inFlight", int64()),
            ("totalRequests", int64()),
            ("totalErrors", int64()),
            ("totalErrorRatePercent", number()),
            ("clientErrors", int64()),
            ("serverErrors", int64()),
        ],
        &[
            "windowSeconds",
            "windowRequests",
            "qps",
            "windowErrors",
            "windowErrorRatePercent",
            "avgLatencyMs",
            "maxLatencyMs",
            "inFlight",
            "totalRequests",
            "totalErrors",
            "totalErrorRatePercent",
            "clientErrors",
            "serverErrors",
        ],
    );
    obj(
        &[
            ("available", boolean()),
            ("platform", string()),
            ("sampledAt", date_time()),
            ("startedAt", date_time()),
            ("uptimeSeconds", int64()),
            ("host", host),
            ("cpu", cpu),
            ("memory", memory),
            ("load", load),
            ("disks", array(disk)),
            ("requests", requests),
        ],
        &[
            "available",
            "platform",
            "startedAt",
            "uptimeSeconds",
            "host",
            "cpu",
            "memory",
            "disks",
            "requests",
        ],
    )
}

/// Cargo 用户视图。
fn cargo_user_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("username", string()),
            ("token", string()),
            ("enabled", boolean()),
            ("description", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
            ("lastUsedAt", date_time()),
        ],
        &["id", "username", "enabled", "createdAt", "updatedAt"],
    )
}

/// crate 版本视图。
fn crate_version_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("registryCode", string()),
            ("crateName", string()),
            ("crateVersion", string()),
            ("yanked", boolean()),
            ("sizeBytes", int64()),
            ("sha256", string()),
            ("source", integer()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
            ("license", string()),
            ("licenseFile", string()),
            ("readme", string()),
            ("documentation", string()),
            ("homepage", string()),
            ("repository", string()),
            ("keywords", array(string())),
            ("categories", array(string())),
            ("publisher", string()),
            ("downloads", int64()),
            ("lastDownloadedAt", date_time()),
        ],
        &[
            "id",
            "registryCode",
            "crateName",
            "crateVersion",
            "yanked",
            "sizeBytes",
            "sha256",
            "source",
            "createdAt",
            "updatedAt",
            "keywords",
            "categories",
            "downloads",
        ],
    )
}

/// 索引重建结果。
fn cargo_rebuild_view() -> RefOr<Schema> {
    obj(
        &[
            ("registryCode", string()),
            ("crateCount", int64()),
            ("versionCount", int64()),
            ("indexRoot", string()),
            ("scannedFileCount", int64()),
            ("registeredVersionCount", int64()),
            ("refreshedVersionCount", int64()),
            ("skippedFileCount", int64()),
            ("failedFileCount", int64()),
            ("validatedVersionCount", int64()),
            ("invalidVersionCount", int64()),
            ("prunedVersionCount", int64()),
        ],
        &["registryCode", "crateCount", "versionCount", "indexRoot"],
    )
}

/// 分片上传会话。
fn chunk_session_view() -> RefOr<Schema> {
    obj(
        &[
            ("uploadId", string()),
            ("uploadType", integer()),
            ("fileName", string()),
            ("totalSize", int64()),
            ("sha256", string()),
            ("chunkSize", int64()),
            ("totalChunks", integer()),
            ("uploadedChunks", array(integer())),
            ("uploadedBytes", int64()),
            ("completed", boolean()),
        ],
        &[
            "uploadId",
            "uploadType",
            "fileName",
            "totalSize",
            "chunkSize",
            "totalChunks",
            "uploadedChunks",
            "uploadedBytes",
            "completed",
        ],
    )
}

/// 分片上传结果。
fn chunk_part_view() -> RefOr<Schema> {
    obj(
        &[
            ("uploadId", string()),
            ("chunkIndex", integer()),
            ("chunkSize", int64()),
            ("uploadedChunks", integer()),
            ("totalChunks", integer()),
        ],
        &[
            "uploadId",
            "chunkIndex",
            "chunkSize",
            "uploadedChunks",
            "totalChunks",
        ],
    )
}

/// 离线包导入结果。
fn artifact_import_view() -> RefOr<Schema> {
    obj(
        &[
            ("imported", int64()),
            ("skipped", int64()),
            ("conflicts", int64()),
            ("completeness", object()),
        ],
        &["imported", "skipped", "conflicts"],
    )
}

/// 多 registry 集合包导入结果。
fn cargo_import_set_view() -> RefOr<Schema> {
    obj(
        &[
            ("repositories", array(object())),
            ("imported", int64()),
            ("skipped", int64()),
            ("conflicts", int64()),
        ],
        &["repositories", "imported", "skipped", "conflicts"],
    )
}

/// Cargo 导出任务结果。
fn cargo_export_result_view() -> RefOr<Schema> {
    obj(
        &[
            ("relativePath", string()),
            ("fileName", string()),
            ("sizeBytes", int64()),
            ("crateCount", integer()),
            ("skippedMissingCount", integer()),
            ("registryCode", string()),
            ("packageName", string()),
            ("packageVersion", string()),
            ("source", integer()),
            ("strict", boolean()),
            ("registryCodes", array(string())),
            ("artifacts", array(object())),
        ],
        &[
            "sizeBytes",
            "crateCount",
            "strict",
            "registryCodes",
            "artifacts",
        ],
    )
}

/// Cargo 仓库包导出结果。
fn cargo_bundle_view() -> RefOr<Schema> {
    obj(
        &[
            ("relativePath", string()),
            ("fileName", string()),
            ("sizeBytes", int64()),
            ("sha256", string()),
            ("crateCount", integer()),
            ("skippedMissingCount", integer()),
            ("registryCode", string()),
        ],
        &[
            "relativePath",
            "fileName",
            "sizeBytes",
            "sha256",
            "crateCount",
            "registryCode",
        ],
    )
}

/// 本地扫描配置。
fn local_scan_config_view() -> RefOr<Schema> {
    obj(
        &[
            ("enabled", boolean()),
            ("importInboxRoot", string()),
            ("storageRoot", string()),
            ("storageRootExists", boolean()),
            ("hasCargoDir", boolean()),
            ("hasRustupDir", boolean()),
            ("fixedDelay", string()),
            ("stableQuietPeriodMillis", int64()),
            ("maxFilesPerRun", int64()),
        ],
        &[
            "enabled",
            "importInboxRoot",
            "storageRoot",
            "storageRootExists",
            "hasCargoDir",
            "hasRustupDir",
            "fixedDelay",
            "stableQuietPeriodMillis",
            "maxFilesPerRun",
        ],
    )
}

/// 本地扫描结果。
fn local_scan_response_view() -> RefOr<Schema> {
    obj(
        &[
            ("scanType", integer()),
            ("rootPath", string()),
            ("dryRun", boolean()),
            ("scannedFiles", int64()),
            ("imported", int64()),
            ("skipped", int64()),
            ("failed", int64()),
            ("moved", int64()),
            ("copied", int64()),
            ("deleted", int64()),
            ("durationMillis", int64()),
            ("items", array(object())),
            ("totalItems", int64()),
            ("itemsTruncated", boolean()),
        ],
        &[
            "scanType",
            "rootPath",
            "dryRun",
            "scannedFiles",
            "imported",
            "skipped",
            "failed",
            "durationMillis",
        ],
    )
}

/// rustup 快照视图。
fn rustup_snapshot_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("requestedVersion", string()),
            ("version", string()),
            ("channel", string()),
            ("releaseDate", string()),
            ("syncMode", integer()),
            ("status", integer()),
            ("releaseStatus", integer()),
            ("promotedChannel", string()),
            ("totalFiles", int64()),
            ("downloadedFiles", int64()),
            ("failedFiles", int64()),
            ("totalBytes", int64()),
            ("downloadedBytes", int64()),
            ("manifestPath", string()),
            ("errorMessage", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "version",
            "channel",
            "syncMode",
            "status",
            "releaseStatus",
            "totalFiles",
            "downloadedFiles",
            "failedFiles",
            "totalBytes",
            "downloadedBytes",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// rustup 包文件视图。
fn rustup_package_file_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("snapshotId", int64()),
            ("packageName", string()),
            ("componentKind", string()),
            ("hostTriple", string()),
            ("targetTriple", string()),
            ("fileName", string()),
            ("upstreamUrl", string()),
            ("storagePath", string()),
            ("sha256", string()),
            ("sizeBytes", int64()),
            ("available", boolean()),
            ("status", integer()),
            ("retryCount", integer()),
            ("errorMessage", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "snapshotId",
            "packageName",
            "componentKind",
            "fileName",
            "upstreamUrl",
            "sizeBytes",
            "available",
            "status",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// rustup 矩阵视图。
fn rustup_matrix_view() -> RefOr<Schema> {
    obj(
        &[
            ("snapshotId", int64()),
            ("version", string()),
            ("hosts", array(string())),
            ("targets", array(string())),
            ("components", array(string())),
            ("page", int64()),
            ("size", int64()),
            ("total", int64()),
            ("hasNext", boolean()),
            ("entries", array(object())),
        ],
        &[
            "snapshotId",
            "version",
            "hosts",
            "platforms",
            "targets",
            "components",
            "page",
            "size",
            "total",
            "hasNext",
            "entries",
        ],
    )
}

/// rustup 快照可选项视图。
fn rustup_snapshot_options_view() -> RefOr<Schema> {
    obj(
        &[
            ("snapshotId", int64()),
            ("version", string()),
            ("hosts", array(string())),
            ("targets", array(string())),
            ("components", array(string())),
            ("packages", array(string())),
        ],
        &[
            "snapshotId",
            "version",
            "hosts",
            "targets",
            "components",
            "packages",
        ],
    )
}

/// rustup 分组视图：稳定名称、展示名与组内取值。
fn rustup_group_view() -> RefOr<Schema> {
    obj(
        &[
            ("name", string()),
            ("label", string()),
            ("values", array(string())),
        ],
        &["name", "label", "values"],
    )
}

/// rustup 目标平台的三维拆解视图。
fn rustup_platform_view() -> RefOr<Schema> {
    obj(
        &[
            ("triple", string()),
            ("arch", string()),
            ("system", string()),
            ("systemLabel", string()),
            ("environment", string()),
            ("environmentLabel", string()),
            ("rustupInit", boolean()),
        ],
        &[
            "triple",
            "arch",
            "system",
            "systemLabel",
            "environment",
            "environmentLabel",
            "rustupInit",
        ],
    )
}

/// rustup 候选值目录视图。
fn rustup_catalog_view() -> RefOr<Schema> {
    obj(
        &[
            ("hosts", array(string())),
            ("platforms", array(reference("RustupPlatformView"))),
            ("targets", array(string())),
            ("components", array(string())),
            ("packages", array(string())),
            ("platformGroups", array(reference("RustupGroupView"))),
            ("componentGroups", array(reference("RustupGroupView"))),
            ("channels", array(string())),
            ("archiveFormats", array(string())),
        ],
        &[
            "hosts",
            "targets",
            "components",
            "packages",
            "platformGroups",
            "componentGroups",
            "channels",
            "archiveFormats",
        ],
    )
}

/// rustup 快照删除结果。
fn rustup_snapshot_delete_view() -> RefOr<Schema> {
    obj(
        &[
            ("snapshotId", int64()),
            ("version", string()),
            ("deletedFiles", integer()),
            ("deletedBytes", int64()),
            ("deletedTasks", integer()),
            ("deletedTaskFiles", integer()),
        ],
        &[
            "snapshotId",
            "version",
            "deletedFiles",
            "deletedBytes",
            "deletedTasks",
            "deletedTaskFiles",
        ],
    )
}

/// rustup 发布版本视图。
fn rustup_release_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("version", string()),
            ("channel", string()),
            ("releaseDate", string()),
            ("announcementUrl", string()),
            ("manifestPath", string()),
            ("available", boolean()),
            ("source", string()),
        ],
        &[
            "id",
            "version",
            "channel",
            "manifestPath",
            "available",
            "source",
        ],
    )
}

/// rustup 发布目录同步结果。
fn rustup_release_sync_view() -> RefOr<Schema> {
    obj(
        &[
            ("imported", integer()),
            ("updated", integer()),
            ("total", integer()),
            ("source", string()),
            ("sourceKind", integer()),
            ("fallbackUsed", boolean()),
            ("message", string()),
        ],
        &[
            "imported",
            "updated",
            "total",
            "source",
            "sourceKind",
            "fallbackUsed",
            "message",
        ],
    )
}

/// rustup channel 指针视图。
fn rustup_channel_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("channel", string()),
            ("version", string()),
            ("snapshotId", int64()),
            ("status", integer()),
            ("manifestPath", string()),
            ("description", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "channel",
            "version",
            "snapshotId",
            "status",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// rustup 同步任务视图。
fn rustup_sync_task_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("jobId", int64()),
            ("snapshotId", int64()),
            ("requestedVersion", string()),
            ("resolvedVersion", string()),
            ("syncMode", integer()),
            ("includeRustup", boolean()),
            ("status", integer()),
            ("phase", integer()),
            ("proxySelectionMode", integer()),
            ("totalFiles", int64()),
            ("finishedFiles", int64()),
            ("failedFiles", int64()),
            ("skippedFiles", int64()),
            ("totalBytes", int64()),
            ("downloadedBytes", int64()),
            ("pauseRequested", boolean()),
            ("stopRequested", boolean()),
            ("errorMessage", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "requestedVersion",
            "syncMode",
            "includeRustup",
            "status",
            "phase",
            "proxySelectionMode",
            "totalFiles",
            "finishedFiles",
            "failedFiles",
            "skippedFiles",
            "totalBytes",
            "downloadedBytes",
            "pauseRequested",
            "stopRequested",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// rustup 同步任务文件视图。
fn rustup_sync_file_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("taskId", int64()),
            ("snapshotId", int64()),
            ("rustupPackageFileId", int64()),
            ("status", integer()),
            ("upstreamUrl", string()),
            ("cachePath", string()),
            ("tempPath", string()),
            ("expectedSha256", string()),
            ("expectedSizeBytes", int64()),
            ("downloadedBytes", int64()),
            ("retryCount", integer()),
            ("lastProxyRepositoryId", int64()),
            ("lastError", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "taskId",
            "snapshotId",
            "rustupPackageFileId",
            "status",
            "upstreamUrl",
            "cachePath",
            "expectedSizeBytes",
            "downloadedBytes",
            "retryCount",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// rustup 同步任务实时视图。
fn rustup_sync_live_view() -> RefOr<Schema> {
    obj(
        &[
            ("task", reference("RustupSyncTaskView")),
            ("hostTriples", array(string())),
            ("targetTriples", array(string())),
            ("components", array(string())),
            ("proxyRepositoryIds", array(int64())),
            ("availableActions", array(integer())),
            ("fileCounts", reference("RustupSyncTaskFileCountsView")),
            ("files", reference("PageResult")),
            ("progressPercent", integer()),
            ("serverTime", date_time()),
        ],
        &[
            "task",
            "hostTriples",
            "targetTriples",
            "components",
            "proxyRepositoryIds",
            "availableActions",
            "fileCounts",
            "files",
            "progressPercent",
            "serverTime",
        ],
    )
}

/// rustup 同步任务文件状态计数。
fn rustup_sync_file_counts_view() -> RefOr<Schema> {
    obj(
        &[
            ("total", int64()),
            ("pending", int64()),
            ("queued", int64()),
            ("running", int64()),
            ("paused", int64()),
            ("downloaded", int64()),
            ("failed", int64()),
            ("skipped", int64()),
        ],
        &[
            "total",
            "pending",
            "queued",
            "running",
            "paused",
            "downloaded",
            "failed",
            "skipped",
        ],
    )
}

/// rustup 同步任务控制结果。
fn rustup_sync_control_view() -> RefOr<Schema> {
    obj(
        &[
            ("task", reference("RustupSyncTaskView")),
            ("message", string()),
        ],
        &["task", "message"],
    )
}

/// rustup 导出任务结果。
fn rustup_export_result_view() -> RefOr<Schema> {
    obj(
        &[
            ("relativePath", string()),
            ("fileName", string()),
            ("sizeBytes", int64()),
            ("sha256", string()),
            ("snapshotCount", int64()),
            ("versions", array(string())),
            ("downloadedOnly", boolean()),
            ("mode", integer()),
            ("includeReleaseCatalog", boolean()),
            ("includeChannelPointers", boolean()),
            ("maxVolumeSizeBytes", int64()),
            ("artifacts", array(object())),
        ],
        &[
            "relativePath",
            "fileName",
            "sizeBytes",
            "snapshotCount",
            "versions",
            "downloadedOnly",
            "mode",
            "includeReleaseCatalog",
            "includeChannelPointers",
            "artifacts",
        ],
    )
}

/// rustup 快照导入结果。
fn rustup_import_view() -> RefOr<Schema> {
    obj(
        &[
            ("snapshotId", int64()),
            ("version", string()),
            ("importedFiles", int64()),
            ("skippedFiles", int64()),
            ("reusedFiles", int64()),
            ("metadataOnlyFiles", int64()),
            ("updatedMetadata", int64()),
            ("duplicateFiles", int64()),
            ("promotedChannels", array(string())),
        ],
        &[
            "snapshotId",
            "version",
            "importedFiles",
            "skippedFiles",
            "reusedFiles",
            "metadataOnlyFiles",
            "updatedMetadata",
            "duplicateFiles",
            "promotedChannels",
        ],
    )
}

/// rustup 导出预检结果。
fn rustup_export_precheck_view() -> RefOr<Schema> {
    obj(
        &[
            ("snapshotCount", int64()),
            ("versions", array(string())),
            ("packageFiles", int64()),
            ("blobFiles", int64()),
            ("metadataOnlyFiles", int64()),
            ("blobBytes", int64()),
            ("estimatedBytes", int64()),
            ("maxVolumeSizeBytes", int64()),
            ("estimatedVolumes", int64()),
            ("selectedVersions", array(string())),
            ("versionSelections", array(object())),
        ],
        &[
            "snapshotCount",
            "versions",
            "packageFiles",
            "blobFiles",
            "metadataOnlyFiles",
            "blobBytes",
            "estimatedBytes",
            "selectedVersions",
            "versionSelections",
        ],
    )
}

/// 卷内分片进度视图。
fn rustup_volume_chunk_progress_view() -> RefOr<Schema> {
    obj(
        &[
            ("uploadedChunks", array(integer())),
            ("uploadedBytes", int64()),
            ("totalChunks", integer()),
            ("totalBytes", int64()),
            ("chunkSize", int64()),
        ],
        &[
            "uploadedChunks",
            "uploadedBytes",
            "totalChunks",
            "totalBytes",
            "chunkSize",
        ],
    )
}

/// 多卷上传会话视图。
fn rustup_upload_session_view() -> RefOr<Schema> {
    obj(
        &[
            ("uploadId", string()),
            ("uploadedVolumes", array(integer())),
        ],
        &["uploadId", "uploadedVolumes"],
    )
}

/// 多卷导出结果。
fn rustup_multivolume_export_view() -> RefOr<Schema> {
    obj(
        &[
            ("manifestRelativePath", string()),
            ("manifestFileName", string()),
            ("volumeRelativePaths", array(string())),
            ("volumeFileNames", array(string())),
            ("totalVolumes", integer()),
            ("totalSizeBytes", int64()),
            ("snapshotCount", int64()),
            ("versions", array(string())),
            ("downloadedOnly", boolean()),
            ("maxVolumeSizeBytes", int64()),
        ],
        &[
            "manifestRelativePath",
            "manifestFileName",
            "volumeRelativePaths",
            "volumeFileNames",
            "totalVolumes",
            "totalSizeBytes",
            "snapshotCount",
            "versions",
            "downloadedOnly",
            "maxVolumeSizeBytes",
        ],
    )
}

/// Webhook 订阅视图。
fn webhook_endpoint_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("name", string()),
            ("url", string()),
            ("secret", string()),
            ("events", array(integer())),
            ("enabled", boolean()),
            ("description", string()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "name",
            "url",
            "secret",
            "events",
            "enabled",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// Webhook 投递记录视图。
fn webhook_delivery_view() -> RefOr<Schema> {
    obj(
        &[
            ("id", int64()),
            ("endpointId", int64()),
            ("eventType", integer()),
            ("eventKey", string()),
            ("payloadJson", string()),
            ("status", integer()),
            ("attempts", integer()),
            ("lastError", string()),
            ("responseStatus", integer()),
            ("nextRetryAt", date_time()),
            ("createdAt", date_time()),
            ("updatedAt", date_time()),
        ],
        &[
            "id",
            "endpointId",
            "eventType",
            "eventKey",
            "payloadJson",
            "status",
            "attempts",
            "nextRetryAt",
            "createdAt",
            "updatedAt",
        ],
    )
}

/// 仓库级导入结果。
fn repository_import_view() -> RefOr<Schema> {
    obj(
        &[
            ("repositoryKind", integer()),
            ("imported", int64()),
            ("skipped", int64()),
            ("conflicts", int64()),
            ("snapshots", int64()),
            ("completeness", object()),
        ],
        &[
            "repositoryKind",
            "imported",
            "skipped",
            "conflicts",
            "snapshots",
        ],
    )
}
