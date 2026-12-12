//! Cargo 域视图的 schema。

use super::*;

/// Cargo 用户视图。
pub(super) fn cargo_user_view() -> RefOr<Schema> {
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
pub(super) fn crate_version_view() -> RefOr<Schema> {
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
pub(super) fn cargo_rebuild_view() -> RefOr<Schema> {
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
pub(super) fn chunk_session_view() -> RefOr<Schema> {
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
pub(super) fn chunk_part_view() -> RefOr<Schema> {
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
pub(super) fn artifact_import_view() -> RefOr<Schema> {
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
pub(super) fn cargo_import_set_view() -> RefOr<Schema> {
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
pub(super) fn cargo_export_result_view() -> RefOr<Schema> {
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
pub(super) fn cargo_bundle_view() -> RefOr<Schema> {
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
pub(super) fn local_scan_config_view() -> RefOr<Schema> {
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
pub(super) fn local_scan_response_view() -> RefOr<Schema> {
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

/// 仓库级导入结果。
pub(super) fn repository_import_view() -> RefOr<Schema> {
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
