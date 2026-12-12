//! rustup 域视图的 schema。

use super::*;

/// rustup 快照视图。
pub(super) fn rustup_snapshot_view() -> RefOr<Schema> {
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
pub(super) fn rustup_package_file_view() -> RefOr<Schema> {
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
pub(super) fn rustup_matrix_view() -> RefOr<Schema> {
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
pub(super) fn rustup_snapshot_options_view() -> RefOr<Schema> {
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
pub(super) fn rustup_group_view() -> RefOr<Schema> {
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
pub(super) fn rustup_platform_view() -> RefOr<Schema> {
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
pub(super) fn rustup_catalog_view() -> RefOr<Schema> {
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
pub(super) fn rustup_snapshot_delete_view() -> RefOr<Schema> {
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
pub(super) fn rustup_release_view() -> RefOr<Schema> {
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
pub(super) fn rustup_release_sync_view() -> RefOr<Schema> {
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
pub(super) fn rustup_channel_view() -> RefOr<Schema> {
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
pub(super) fn rustup_sync_task_view() -> RefOr<Schema> {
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
pub(super) fn rustup_sync_file_view() -> RefOr<Schema> {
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
pub(super) fn rustup_sync_live_view() -> RefOr<Schema> {
    obj(
        &[
            ("task", reference("RustupSyncTaskView")),
            ("hostTriples", array(string())),
            ("targetTriples", array(string())),
            ("components", array(string())),
            ("proxyRepositoryIds", array(int64())),
            ("availableActions", array(integer())),
            ("fileCounts", reference("RustupSyncTaskFileCountsView")),
            ("files", page_of(reference("RustupSyncTaskFileView"))),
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
pub(super) fn rustup_sync_file_counts_view() -> RefOr<Schema> {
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
pub(super) fn rustup_sync_control_view() -> RefOr<Schema> {
    obj(
        &[
            ("task", reference("RustupSyncTaskView")),
            ("message", string()),
        ],
        &["task", "message"],
    )
}

/// rustup 导出任务结果。
pub(super) fn rustup_export_result_view() -> RefOr<Schema> {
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
pub(super) fn rustup_import_view() -> RefOr<Schema> {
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
pub(super) fn rustup_export_precheck_view() -> RefOr<Schema> {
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
pub(super) fn rustup_volume_chunk_progress_view() -> RefOr<Schema> {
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
pub(super) fn rustup_upload_session_view() -> RefOr<Schema> {
    obj(
        &[
            ("uploadId", string()),
            ("uploadedVolumes", array(integer())),
        ],
        &["uploadId", "uploadedVolumes"],
    )
}

/// 多卷导出结果。
pub(super) fn rustup_multivolume_export_view() -> RefOr<Schema> {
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
