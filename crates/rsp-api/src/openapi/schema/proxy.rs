//! 上游代理相关视图的 schema。

use super::*;

/// 代理仓库视图。
pub(super) fn proxy_repository_view() -> RefOr<Schema> {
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
pub(super) fn proxy_binding_view() -> RefOr<Schema> {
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
pub(super) fn proxy_endpoint_test_view() -> RefOr<Schema> {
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
pub(super) fn proxy_test_view() -> RefOr<Schema> {
    obj(
        &[
            ("enabled", boolean()),
            ("endpoints", array(reference("ProxyEndpointTestView"))),
        ],
        &["enabled", "endpoints"],
    )
}

/// 上游发现结果。
pub(super) fn proxy_discovery_view() -> RefOr<Schema> {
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
pub(super) fn proxy_preset_view() -> RefOr<Schema> {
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
