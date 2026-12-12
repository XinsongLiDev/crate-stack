//! 系统、仪表盘与存储视图的 schema。

use super::*;

/// 日志文件清单视图。
pub(super) fn system_log_files_view() -> RefOr<Schema> {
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
pub(super) fn storage_usage_view() -> RefOr<Schema> {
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
pub(super) fn system_log_tail_view() -> RefOr<Schema> {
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

/// 仪表盘视图。
pub(super) fn dashboard_view() -> RefOr<Schema> {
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
pub(super) fn network_environment_view() -> RefOr<Schema> {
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
pub(super) fn memory_snapshot_view() -> RefOr<Schema> {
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
pub(super) fn system_metrics_view() -> RefOr<Schema> {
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
