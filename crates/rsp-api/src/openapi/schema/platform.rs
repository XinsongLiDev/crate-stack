//! `rsp-platform` 视图的 OpenAPI 组件定义。
//!
//! 领域层不再依赖 `utoipa`：本模块按 `docs/protocols/api.md` 的组件清单手写每个视图的
//! schema，字段名、可选性、类型与中文描述必须与 `rsp-platform` 中同名的 `serde` 输出
//! 一致，并由 `crates/rsp-api/tests/openapi.rs` 校验组件数量与 `$ref` 可达性。
//!
//! 新增或修改视图时，必须同时修改 `rsp-platform` 的结构体与本文件，二者字段不一致即视为缺陷。

use utoipa::openapi::schema::{OneOf, SchemaType};
use utoipa::openapi::{
    ArrayBuilder, KnownFormat, ObjectBuilder, Ref, RefOr, Schema, SchemaFormat, Type,
};

/// 字符串属性。
fn text(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .description(description)
        .build()
        .into()
}

/// 可空字符串属性：`{"type": ["string", "null"]}`。
fn text_opt(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::String, Type::Null]))
        .description(description)
        .build()
        .into()
}

/// 32 位整数属性。
fn i32(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Integer)
        .format(Some(int32()))
        .description(description)
        .build()
        .into()
}

/// 可空的 32 位整数属性。
fn i32_opt(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::Integer, Type::Null]))
        .format(Some(int32()))
        .description(description)
        .build()
        .into()
}

/// 64 位整数属性。
fn i64(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Integer)
        .format(Some(int64()))
        .description(description)
        .build()
        .into()
}

/// 可空的 64 位整数属性。
fn i64_opt(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::Integer, Type::Null]))
        .format(Some(int64()))
        .description(description)
        .build()
        .into()
}

/// 非负的 64 位整数属性：`minimum: 0`。
fn u64(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Integer)
        .format(Some(int64()))
        .minimum(Some(0u64))
        .description(description)
        .build()
        .into()
}

/// 布尔属性。
fn boolean(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Boolean)
        .description(description)
        .build()
        .into()
}

/// 可空布尔属性。
fn boolean_opt(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::Boolean, Type::Null]))
        .description(description)
        .build()
        .into()
}

/// 单精度浮点属性。
fn float(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Float)))
        .description(description)
        .build()
        .into()
}

/// RFC 3339 时间属性。
fn date_time(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::DateTime)))
        .description(description)
        .build()
        .into()
}

/// 可空的 RFC 3339 时间属性。
fn date_time_opt(description: Option<&str>) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::String, Type::Null]))
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::DateTime)))
        .description(description)
        .build()
        .into()
}

/// 引用另一个组件，可附带覆盖描述。
fn view(name: &str, description: Option<&str>) -> RefOr<Schema> {
    let mut reference = Ref::from_schema_name(name);
    if let Some(description) = description {
        reference.description = description.to_owned();
    }
    RefOr::Ref(reference)
}

/// 可空的组件引用：`oneOf` 包含 `$ref` 与 `{"type": "null"}`。
fn view_opt(name: &str, description: Option<&str>) -> RefOr<Schema> {
    let mut one_of = OneOf::new();
    one_of.items.push(view(name, None));
    one_of.items.push(RefOr::T(Schema::Object(
        ObjectBuilder::new().schema_type(Type::Null).build(),
    )));
    one_of.description = description.map(str::to_owned);
    RefOr::T(Schema::OneOf(one_of))
}

/// 组件引用数组。
fn view_list(name: &str, description: Option<&str>) -> RefOr<Schema> {
    ArrayBuilder::new()
        .items(view(name, None))
        .description(description)
        .build()
        .into()
}

/// 字符串数组。
fn text_list(description: Option<&str>) -> RefOr<Schema> {
    ArrayBuilder::new()
        .items(text(None))
        .description(description)
        .build()
        .into()
}

/// 32 位整数数组。
fn i32_list(description: Option<&str>) -> RefOr<Schema> {
    ArrayBuilder::new()
        .items(i32(None))
        .description(description)
        .build()
        .into()
}

/// `int32` 格式。
fn int32() -> SchemaFormat {
    SchemaFormat::KnownFormat(KnownFormat::Int32)
}

/// `int64` 格式。
fn int64() -> SchemaFormat {
    SchemaFormat::KnownFormat(KnownFormat::Int64)
}

/// 组件 `ArtifactView`：制品响应视图。
pub fn artifact_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("制品响应视图。"))
        .property("contentType", text_opt(Some("内容类型。")))
        .property("createdAt", date_time(Some("创建时间。")))
        .property("fileName", text(Some("原始文件名。")))
        .property("id", i64(Some("制品主键。")))
        .property("kind", i32(Some("制品类型稳定 code。")))
        .property("packageName", text_opt(Some("包名或工具链名称。")))
        .property("packageVersion", text_opt(Some("包版本或工具链版本。")))
        .property("sha256", text(Some("文件 SHA-256。")))
        .property("sizeBytes", i64(Some("文件字节数。")))
        .property("source", i32(Some("制品来源稳定 code。")))
        .property("updatedAt", date_time(Some("更新时间。")))
        .required("id")
        .required("kind")
        .required("source")
        .required("fileName")
        .required("sizeBytes")
        .required("sha256")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `NetworkEnvironmentView`：网络环境与部署能力响应。
pub fn network_environment_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("网络环境与部署能力响应。"))
        .property(
            "cargoProxyFetchAllowed",
            boolean(Some("是否允许代理从上游拉取缺失缓存。")),
        )
        .property("deploymentMode", i32(Some("部署模式稳定 code。")))
        .property("detectedAt", date_time(Some("探测或计算时间。")))
        .property(
            "directUploadAllowed",
            boolean(Some(
                "是否允许 Cargo publish 单制品 HTTP 直传；离线包导入与本地扫描不受该开关约束。",
            )),
        )
        .property("environment", i32(Some("当前网络环境稳定 code。")))
        .property("offlineLock", boolean(Some("是否启用离线锁定。")))
        .property(
            "onlineRustupAllowed",
            boolean(Some("是否允许在线 rustup 同步或下载。")),
        )
        .property("reasons", text_list(Some("判断依据。")))
        .required("deploymentMode")
        .required("environment")
        .required("offlineLock")
        .required("directUploadAllowed")
        .required("onlineRustupAllowed")
        .required("cargoProxyFetchAllowed")
        .required("detectedAt")
        .required("reasons")
        .build()
        .into()
}

/// 组件 `JobView`：任务视图。
pub fn job_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("任务视图。"))
        .property("createdAt", date_time(None))
        .property("errorMessage", text_opt(None))
        .property("id", i64(None))
        .property("progress", i32(None))
        .property("requestJson", text_opt(None))
        .property("resultJson", text_opt(None))
        .property("status", i32(None))
        .property("title", text(None))
        .property("type", i32(Some("任务类型，JSON 字段名为 `type`。")))
        .property("updatedAt", date_time(None))
        .required("id")
        .required("type")
        .required("status")
        .required("title")
        .required("progress")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `DashboardView`：控制台概览响应。
pub fn dashboard_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("控制台概览响应。"))
        .property("cargoArtifacts", i64(Some("Cargo crate 制品数量。")))
        .property(
            "cargoRegistryVersions",
            i64(Some("Cargo registry 版本数量。")),
        )
        .property("repositories", i64(Some("仓库配置数量。")))
        .property("rustupArtifacts", i64(Some("rustup 文件数量。")))
        .property("storageBytes", i64(Some("已登记制品去重后的总字节数。")))
        .required("cargoArtifacts")
        .required("cargoRegistryVersions")
        .required("rustupArtifacts")
        .required("repositories")
        .required("storageBytes")
        .build()
        .into()
}

/// 组件 `AdminRoleView`：角色视图。
pub fn admin_role_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("角色视图。"))
        .property("builtin", boolean(Some("是否内置角色。")))
        .property("code", text(Some("稳定编码，落库与用户引用都用它。")))
        .property("createdAt", date_time(Some("创建时间。")))
        .property("description", text_opt(Some("说明。")))
        .property("id", i64(Some("主键。")))
        .property(
            "level",
            i32(Some(
                "入口访问级别，0 匿名 / 1 只读 / 2 运维 / 3 超级用户。",
            )),
        )
        .property("name", text(Some("展示名称。")))
        .property("permissions", i32_list(Some("权限 int code 列表，升序。")))
        .property("updatedAt", date_time(Some("更新时间。")))
        .required("id")
        .required("code")
        .required("name")
        .required("level")
        .required("permissions")
        .required("builtin")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `AdminSessionView`：会话状态视图。
pub fn admin_session_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("会话状态视图。"))
        .property("authenticated", boolean(Some("当前请求是否已认证。")))
        .property("enabled", boolean(Some("认证是否启用。")))
        .property("level", i32(Some("当前访问级别 int code，取值 0..=3。")))
        .property(
            "permissions",
            i32_list(Some("当前角色的权限 int code 列表，升序；匿名为空。")),
        )
        .property(
            "role",
            text(Some(
                "当前访问级别的名称，取值 ANONYMOUS / VIEWER / OPERATOR / SUPER_ADMIN。",
            )),
        )
        .property(
            "roleCode",
            text(Some(
                "当前角色编码：内置角色为 super_admin / operator / viewer，自定义角色即其编码。",
            )),
        )
        .property(
            "username",
            text_opt(Some("当前登录用户名；匿名或认证关闭且无会话时为空。")),
        )
        .required("enabled")
        .required("authenticated")
        .required("role")
        .required("roleCode")
        .required("level")
        .required("permissions")
        .build()
        .into()
}

/// 组件 `AdminUserView`：用户视图。
pub fn admin_user_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("用户视图。"))
        .property("createdAt", date_time(Some("创建时间。")))
        .property("description", text_opt(Some("说明。")))
        .property("displayName", text_opt(Some("显示名。")))
        .property("enabled", boolean(Some("是否启用。")))
        .property("id", i64(Some("主键。")))
        .property("lastLoginAt", date_time_opt(Some("最近登录时间。")))
        .property("roleCode", text(Some("角色编码。")))
        .property(
            "roleName",
            text_opt(Some("角色名称，角色行缺失时为 None。")),
        )
        .property("updatedAt", date_time(Some("更新时间。")))
        .property("username", text(Some("登录名。")))
        .required("id")
        .required("username")
        .required("roleCode")
        .required("enabled")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `StorageUsageView`：存储占用统计响应。
pub fn storage_usage_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("存储占用统计响应。"))
        .property("cached", boolean(Some("本次快照是否来自缓存（未重新遍历磁盘）。")))
        .property("databaseBytes", i64(Some("数据库登记的制品去重字节数，两种模式都会给出。")))
        .property("durationMs", u64(Some("生成这份快照的耗时（毫秒）。")))
        .property("entries", view_list("StorageUsageEntry", Some("各一级目录明细，按 `bytes`（深度扫描）或 `databaseBytes`（低 IO）降序。")))
        .property("externalBytes", u64(Some("位于存储根目录之外的目录字节数之和（日志目录等）；低 IO 模式为 0。")))
        .property("filesystem", view("StorageFilesystemView", Some("存储根目录所在文件系统的容量，两种模式都由 `statvfs` 得到。")))
        .property("managedBytes", u64(Some("`cargo` + `rustup` 的实际字节数；低 IO 模式为 0。")))
        .property("mode", text(Some("统计模式：`fast`（低 IO，未遍历磁盘）或 `scan`（深度扫描）。")))
        .property("scannedAt", date_time(Some("扫描完成时间。")))
        .property("storageRoot", text(Some("存储根目录绝对路径。")))
        .property("totalBytes", u64(Some("存储根目录下各目录的实际字节数之和；低 IO 模式为 0。")))
        .property("truncated", boolean(Some("是否有目录因遍历预算耗尽被截断。")))
        .property("unregisteredBytes", i64_opt(Some("实际字节数与登记字节数之差，正数表示磁盘上存在未被登记的文件；低 IO 模式无法判断，省略。")))
        .required("storageRoot")
        .required("mode")
        .required("filesystem")
        .required("entries")
        .required("totalBytes")
        .required("externalBytes")
        .required("databaseBytes")
        .required("managedBytes")
        .required("truncated")
        .required("cached")
        .required("durationMs")
        .required("scannedAt")
        .build()
        .into()
}

/// 组件 `StorageFilesystemView`：文件系统容量。
pub fn storage_filesystem_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("文件系统容量。"))
        .property("availableBytes", u64(Some("可写入余量字节数。")))
        .property(
            "totalBytes",
            u64(Some("总容量字节数，0 表示平台不支持探测。")),
        )
        .property("usagePercent", float(Some("已用占比（0..100）。")))
        .property("usedBytes", u64(Some("已占用字节数。")))
        .required("totalBytes")
        .required("usedBytes")
        .required("availableBytes")
        .required("usagePercent")
        .build()
        .into()
}

/// 组件 `StorageUsageEntry`：单个目录的实际占用。
pub fn storage_usage_entry() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("单个目录的实际占用。"))
        .property("bytes", u64(Some("普通文件字节数之和；未深度扫描时为 0。")))
        .property("databaseBytes", i64(Some("该目录下数据库登记的字节数（零磁盘 IO，两种模式都会给出）。")))
        .property("directoryCount", u64(Some("子目录数；未深度扫描时为 0。")))
        .property("exists", boolean(Some("目录是否存在。")))
        .property("external", boolean(Some("是否位于存储根目录之外（日志目录与外部配置的收件箱）。")))
        .property("fileCount", u64(Some("文件数：深度扫描时为真实文件数，低 IO 模式取数据库登记的记录数。")))
        .property("key", text(Some("目录键名，固定取值：`cargo` / `rustup` / `exports` / `imports` / `import-inbox` / `tmp` / `logs`。")))
        .property("path", text(Some("目录绝对路径。")))
        .property("scanned", boolean(Some("本条目的 `bytes` / `fileCount` / `directoryCount` 是否来自真实目录遍历。")))
        .property("skippedCount", u64(Some("未计入的条目数（符号链接、特殊文件、超深度目录、读取失败项）；未扫描时为 0。")))
        .property("truncated", boolean(Some("是否因遍历预算耗尽而提前结束。")))
        .required("key")
        .required("path")
        .required("exists")
        .required("bytes")
        .required("fileCount")
        .required("directoryCount")
        .required("skippedCount")
        .required("truncated")
        .required("external")
        .required("databaseBytes")
        .required("scanned")
        .build()
        .into()
}

/// 组件 `RepositoryView`：仓库响应。
pub fn repository_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("仓库响应。"))
        .property("code", text(None))
        .property("createdAt", date_time(None))
        .property("description", text_opt(None))
        .property("enabled", boolean(None))
        .property("id", i64(None))
        .property("kind", i32(None))
        .property("name", text(None))
        .property("updatedAt", date_time(None))
        .required("id")
        .required("code")
        .required("name")
        .required("kind")
        .required("enabled")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `RepositoryConfigView`：仓库配置响应。
pub fn repository_config_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("仓库配置响应。"))
        .property(
            "availableProxyRepositories",
            view_list("ProxyRepositoryView", None),
        )
        .property("proxyMembers", view_list("ProxyBindingView", None))
        .property("repository", view("RepositoryView", None))
        .required("repository")
        .required("proxyMembers")
        .required("availableProxyRepositories")
        .build()
        .into()
}

/// 组件 `ProxyRepositoryView`：代理仓库响应。
pub fn proxy_repository_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("代理仓库响应。"))
        .property("cargoCratesUrl", text_opt(None))
        .property("cargoIndexUrl", text_opt(None))
        .property("code", text(None))
        .property("connectTimeoutMs", i32_opt(None))
        .property("createdAt", date_time(None))
        .property("downloadIdleTimeoutMs", i32_opt(None))
        .property("downloadTotalTimeoutMs", i32_opt(None))
        .property("enabled", boolean(None))
        .property("httpProxyUrl", text_opt(None))
        .property("id", i64(None))
        .property("maxConcurrentDownloads", i32_opt(None))
        .property("maxRedirects", i32_opt(None))
        .property("name", text(None))
        .property(
            "protocolTypes",
            i32_list(Some("代理支持的协议类型 code 列表。")),
        )
        .property("readTimeoutMs", i32_opt(None))
        .property("responseTimeoutMs", i32_opt(None))
        .property("retryBackoffMs", i32_opt(None))
        .property("retryCount", i32_opt(None))
        .property("rustupDistUrl", text_opt(None))
        .property("rustupUpdateUrl", text_opt(None))
        .property("tlsVerify", boolean_opt(None))
        .property("updatedAt", date_time(None))
        .property("upstreamBaseUrl", text_opt(None))
        .property("userAgent", text_opt(None))
        .required("id")
        .required("code")
        .required("name")
        .required("protocolTypes")
        .required("enabled")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `ProxyBindingView`：仓库代理绑定响应。
pub fn proxy_binding_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("仓库代理绑定响应。"))
        .property("createdAt", date_time(None))
        .property("enabled", boolean(None))
        .property("failoverPolicy", text(None))
        .property("id", i64(None))
        .property("priority", i32(None))
        .property("proxyRepository", view_opt("ProxyRepositoryView", None))
        .property("proxyRepositoryId", i64(None))
        .property("repositoryId", i64(None))
        .property("updatedAt", date_time(None))
        .required("id")
        .required("repositoryId")
        .required("proxyRepositoryId")
        .required("priority")
        .required("failoverPolicy")
        .required("enabled")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `ProxyEndpointTestView`：单端点连通性测试结果，字段顺序。
pub fn proxy_endpoint_test_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("单端点连通性测试结果，字段顺序。"))
        .property("bindingEnabled", boolean_opt(Some("绑定是否启用。")))
        .property("bindingId", i64_opt(Some("绑定 ID。")))
        .property("elapsedMillis", i64(Some("耗时毫秒。")))
        .property("message", text(Some("结果说明。")))
        .property("name", text(Some("展示名称。")))
        .property("priority", i32_opt(Some("绑定优先级。")))
        .property("probePath", text_opt(Some("探测相对路径。")))
        .property("probeUrl", text_opt(Some("实际探测地址。")))
        .property("proxyRepositoryCode", text_opt(Some("代理仓库编码。")))
        .property(
            "proxyRepositoryEnabled",
            boolean_opt(Some("代理仓库是否启用。")),
        )
        .property("proxyRepositoryId", i64_opt(Some("代理仓库 ID。")))
        .property("proxyRepositoryName", text_opt(Some("代理仓库名称。")))
        .property("repositoryCode", text_opt(Some("本地仓库编码。")))
        .property("repositoryId", i64_opt(Some("本地仓库 ID。")))
        .property("repositoryName", text_opt(Some("本地仓库名称。")))
        .property("statusCode", i32_opt(Some("HTTP 状态码。")))
        .property("success", boolean(Some("是否成功。")))
        .property("type", i32_opt(Some("端点类型 code。")))
        .property("upstreamRoot", text_opt(Some("上游根地址。")))
        .required("name")
        .required("success")
        .required("elapsedMillis")
        .required("message")
        .build()
        .into()
}

/// 组件 `ProxyTestView`：全量端点测试结果。
pub fn proxy_test_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("全量端点测试结果。"))
        .property("enabled", boolean(Some("是否存在测试结果。")))
        .property(
            "endpoints",
            view_list("ProxyEndpointTestView", Some("结果列表。")),
        )
        .required("enabled")
        .required("endpoints")
        .build()
        .into()
}

/// 组件 `ProxyUpstreamDiscoveryView`：上游发现结果。
pub fn proxy_upstream_discovery_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("上游发现结果。"))
        .property("confidence", i32(Some("置信度 code。")))
        .property(
            "endpoints",
            view_list("ProxyUpstreamEndpointView", Some("端点列表。")),
        )
        .property("source", i32(Some("发现来源 code。")))
        .property("upstreamBaseUrl", text(Some("归一化后的镜像基础地址。")))
        .property("warnings", text_list(Some("警告列表。")))
        .required("upstreamBaseUrl")
        .required("source")
        .required("confidence")
        .required("endpoints")
        .required("warnings")
        .build()
        .into()
}

/// 组件 `ProxyUpstreamPresetView`：内置上游预设。
pub fn proxy_upstream_preset_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("内置上游预设。"))
        .property("baseUrl", text(Some("默认基础地址。")))
        .property("id", text(Some("预设标识。")))
        .property("name", text(Some("预设名称。")))
        .property(
            "protocolTypes",
            i32_list(Some("支持的协议类型 code 列表。")),
        )
        .property(
            "warnings",
            text_list(Some("该预设的已知限制，例如制品覆盖不全或响应较慢。")),
        )
        .required("id")
        .required("name")
        .required("baseUrl")
        .required("protocolTypes")
        .required("warnings")
        .build()
        .into()
}

/// 组件 `ProxyUpstreamEndpointView`：代理上游端点。
pub fn proxy_upstream_endpoint_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("代理上游端点。"))
        .property("kind", i32(Some("端点类型 code。")))
        .property("url", text(Some("端点地址。")))
        .required("kind")
        .required("url")
        .build()
        .into()
}

/// 组件 `WebhookEndpointView`：订阅视图；响应中密钥一律掩码。
pub fn webhook_endpoint_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("订阅视图；响应中密钥一律掩码。"))
        .property("createdAt", date_time(Some("创建时间。")))
        .property("description", text_opt(Some("订阅说明。")))
        .property("enabled", boolean(Some("是否启用。")))
        .property("events", i32_list(Some("订阅的事件类型 code 数组。")))
        .property("id", i64(Some("主键 ID。")))
        .property("name", text(Some("订阅名称。")))
        .property("secret", text(Some("掩码后的签名密钥。")))
        .property("updatedAt", date_time(Some("更新时间。")))
        .property("url", text(Some("回调地址。")))
        .required("id")
        .required("name")
        .required("url")
        .required("secret")
        .required("events")
        .required("enabled")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}

/// 组件 `WebhookDeliveryView`：投递记录视图。
pub fn webhook_delivery_view() -> RefOr<Schema> {
    ObjectBuilder::new()
        .description(Some("投递记录视图。"))
        .property("attempts", i32(Some("已尝试次数。")))
        .property("createdAt", date_time(Some("创建时间。")))
        .property("endpointId", i64(Some("所属订阅 ID。")))
        .property("eventKey", text(Some("事件业务键。")))
        .property("eventType", i32(Some("事件类型 code。")))
        .property("id", i64(Some("主键 ID。")))
        .property("lastError", text_opt(Some("最近一次失败原因。")))
        .property("nextRetryAt", date_time(Some("下次重试时间。")))
        .property("payloadJson", text(Some("事件负载 JSON 文本。")))
        .property("responseStatus", i32_opt(Some("上游返回的 HTTP 状态码。")))
        .property("status", i32(Some("投递状态 code。")))
        .property("updatedAt", date_time(Some("更新时间。")))
        .required("id")
        .required("endpointId")
        .required("eventType")
        .required("eventKey")
        .required("payloadJson")
        .required("status")
        .required("attempts")
        .required("nextRetryAt")
        .required("createdAt")
        .required("updatedAt")
        .build()
        .into()
}
