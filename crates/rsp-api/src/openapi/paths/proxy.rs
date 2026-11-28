//! 代理仓库、绑定与上游探测。

use utoipa::openapi::path::{HttpMethod, PathsBuilder};

use crate::openapi::support::*;

/// 注册代理仓库路径。
pub fn add(builder: PathsBuilder) -> PathsBuilder {
    let base = "/api/proxy-repositories";
    let create = obj(
        &[
            ("code", string()),
            ("name", string()),
            ("protocolType", integer()),
            ("upstreamBaseUrl", string()),
            ("cargoIndexUrl", string()),
            ("cargoCratesUrl", string()),
            ("rustupDistUrl", string()),
            ("rustupUpdateUrl", string()),
            ("enabled", boolean()),
            ("connectTimeoutMs", integer()),
            ("readTimeoutMs", integer()),
            ("responseTimeoutMs", integer()),
            ("downloadIdleTimeoutMs", integer()),
            ("downloadTotalTimeoutMs", integer()),
            ("retryCount", integer()),
            ("retryBackoffMs", integer()),
            ("maxRedirects", integer()),
            ("maxConcurrentDownloads", integer()),
            ("httpProxyUrl", string()),
            ("tlsVerify", boolean()),
            ("userAgent", string()),
        ],
        &["code", "name", "protocolType"],
    );
    let update = obj(
        &[
            ("name", string()),
            ("protocolType", integer()),
            ("upstreamBaseUrl", string()),
            ("cargoIndexUrl", string()),
            ("cargoCratesUrl", string()),
            ("rustupDistUrl", string()),
            ("rustupUpdateUrl", string()),
            ("enabled", boolean()),
            ("connectTimeoutMs", integer()),
            ("readTimeoutMs", integer()),
            ("responseTimeoutMs", integer()),
            ("downloadIdleTimeoutMs", integer()),
            ("downloadTotalTimeoutMs", integer()),
            ("retryCount", integer()),
            ("retryBackoffMs", integer()),
            ("maxRedirects", integer()),
            ("maxConcurrentDownloads", integer()),
            ("httpProxyUrl", string()),
            ("tlsVerify", boolean()),
            ("userAgent", string()),
        ],
        &["name", "protocolType"],
    );
    let discover = obj(&[("url", string())], &["url"]);
    let create_binding = obj(
        &[
            ("repositoryId", int64()),
            ("proxyRepositoryId", int64()),
            ("priority", integer()),
            ("failoverPolicy", string()),
            ("enabled", boolean()),
        ],
        &["repositoryId", "proxyRepositoryId"],
    );
    let update_binding = obj(
        &[
            ("priority", integer()),
            ("failoverPolicy", string()),
            ("enabled", boolean()),
        ],
        &[],
    );
    builder
        .path(
            base,
            op(
                HttpMethod::Get,
                "listProxyRepositories",
                "代理仓库",
                "分页查询代理仓库",
                "按创建时间倒序返回；`protocolType` 取 1 Cargo、2 rustup。",
                vec![
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            base,
            op(
                HttpMethod::Post,
                "createProxyRepository",
                "代理仓库",
                "创建代理仓库",
                "`code` 归一化为小写且仅含 `[a-z0-9_-]`；超时单位为毫秒，`retryCount` 默认 0、`maxRedirects` 默认 10。",
                vec![],
                Some(json_body(create, true)),
                with_ok(ok(Some(reference("ProxyRepositoryView")))),
            ),
        )
        .path(
            format!("{base}/test"),
            op(
                HttpMethod::Get,
                "testEffectiveEndpoints",
                "代理仓库",
                "探测全部生效端点",
                "按仓库绑定的代理优先级依次探测 Cargo index、Cargo crates、rustup dist、rustup update 四类端点。",
                vec![],
                None,
                with_ok(ok(Some(reference("ProxyTestView")))),
            ),
        )
        .path(
            format!("{base}/presets"),
            op(
                HttpMethod::Get,
                "listProxyPresets",
                "代理仓库",
                "查询上游预设",
                "返回当前生效的上游预设基地址与协议类型。预设来自 proxy.presets.external_path 指向的外部 TOML 文件；文件不存在时回退内置的 rsproxy、crates-io、rustup-official、tuna、ustc 等 11 条预设。",
                vec![],
                None,
                with_ok(ok(Some(array(reference("ProxyUpstreamPresetView"))))),
            ),
        )
        .path(
            format!("{base}/discover"),
            op(
                HttpMethod::Post,
                "discoverProxyUpstream",
                "代理仓库",
                "探测上游端点",
                "归一化 URL 后按预设或通用约定推断四类端点，返回来源、置信度与告警。命中预设时 source = 1、confidence = 1。",
                vec![],
                Some(json_body(discover, true)),
                with_ok(ok(Some(reference("ProxyUpstreamDiscoveryView")))),
            ),
        )
        .path(
            format!("{base}/bindings"),
            op(
                HttpMethod::Get,
                "listProxyBindings",
                "代理仓库",
                "查询仓库的代理绑定",
                "`repositoryId` 必填；结果按 `priority` 升序、`id` 升序。",
                vec![
                    query_param("repositoryId", "仓库 ID，必填", int64()),
                    query_param("page", "页码，从 1 开始，默认 1", int64()),
                    query_param("size", "每页数量，默认 20，上限 100", int64()),
                ],
                None,
                with_ok(ok_page()),
            ),
        )
        .path(
            format!("{base}/bindings"),
            op(
                HttpMethod::Post,
                "createProxyBinding",
                "代理仓库",
                "创建代理绑定",
                "同一仓库与代理仓库之间不允许重复绑定，且协议类型必须与仓库类型一致。",
                vec![],
                Some(json_body(create_binding, true)),
                with_ok(ok(Some(reference("ProxyBindingView")))),
            ),
        )
        .path(
            format!("{base}/bindings/{{binding_id}}"),
            op(
                HttpMethod::Put,
                "updateProxyBinding",
                "代理仓库",
                "更新代理绑定",
                "仅允许修改优先级、失败切换策略与启用状态。",
                vec![path_id("binding_id", "绑定 ID")],
                Some(json_body(update_binding, true)),
                with_ok(ok(Some(reference("ProxyBindingView")))),
            ),
        )
        .path(
            format!("{base}/bindings/{{binding_id}}"),
            op(
                HttpMethod::Delete,
                "deleteProxyBinding",
                "代理仓库",
                "删除代理绑定",
                "默认绑定不允许删除。",
                vec![path_id("binding_id", "绑定 ID")],
                None,
                with_ok(ok(None)),
            ),
        )
        .path(
            format!("{base}/{{proxy_repository_id}}"),
            op(
                HttpMethod::Put,
                "updateProxyRepository",
                "代理仓库",
                "更新代理仓库",
                "`code` 不可变更；未提供的字段保留原值。",
                vec![path_id("proxy_repository_id", "代理仓库 ID")],
                Some(json_body(update, true)),
                with_ok(ok(Some(reference("ProxyRepositoryView")))),
            ),
        )
        .path(
            format!("{base}/{{proxy_repository_id}}"),
            op(
                HttpMethod::Delete,
                "deleteProxyRepository",
                "代理仓库",
                "删除代理仓库",
                "默认代理仓库或仍被绑定时不允许删除。",
                vec![path_id("proxy_repository_id", "代理仓库 ID")],
                None,
                with_ok(ok(None)),
            ),
        )
        .path(
            format!("{base}/{{proxy_repository_id}}/test"),
            op(
                HttpMethod::Get,
                "testProxyRepository",
                "代理仓库",
                "探测单个代理仓库端点",
                "对四类端点逐个发 `HEAD`，失败时回退 `GET` + `Range: bytes=0-0`。",
                vec![path_id("proxy_repository_id", "代理仓库 ID")],
                None,
                with_ok(ok(Some(reference("ProxyTestView")))),
            ),
        )
}
