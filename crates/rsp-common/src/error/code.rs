//! 稳定错误码目录。
//!
//! 由 docs/protocols/errors.md 机械生成，共 312 条；错误码名称与默认 HTTP 状态
//! 必须逐条，发布后不可重命名或复用。新增错误码时先改文档再同步本文件。
//!
//! 全部数据集中在文件末尾的单张 error_codes! 表里：变体、协议名称、默认 HTTP 状态、
//! 默认提示语写在同一条记录上，ErrorCode 本体、ALL、as_str、status、default_message
//! 由宏一次生成，避免五处清单互相对不上。表的行序即文档编号顺序，
//! 由 tests::catalog_matches_documentation 逐行核对。

use std::fmt;

/// 由单张表生成错误码枚举与四个查询方法。
///
/// 表内记录顺序即 ErrorCode::ALL 的顺序，与 docs/protocols/errors.md 的行序一致：
/// 前 282 条沿用 源按名称字母序，Rust 侧新增码追加在表末。
macro_rules! error_codes {
    ($($variant:ident => ($name:literal, $status:literal, $message:literal),)*) => {
        /// 业务错误码。
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ErrorCode {
            $(
                #[doc = $message]
                $variant,
            )*
        }

        impl ErrorCode {
            /// 全部错误码，顺序与文档一致。
            pub const ALL: &[Self] = &[$(Self::$variant,)*];

            /// 协议错误码名称，对应文档第一列。
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            /// 默认 HTTP 状态码。
            pub const fn status(self) -> u16 {
                match self {
                    $(Self::$variant => $status,)*
                }
            }

            /// 默认中文提示语。
            pub const fn default_message(self) -> &'static str {
                match self {
                    $(Self::$variant => $message,)*
                }
            }

            /// 由协议错误码名称反查，未知名称返回 None。
            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|code| code.as_str() == name)
            }
        }

        impl fmt::Display for ErrorCode {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

error_codes! {
    AdminUnauthorized => ("ADMIN_UNAUTHORIZED", 401, "管理端凭据缺失或无效"),
    ArtifactFileNotFound => ("ARTIFACT_FILE_NOT_FOUND", 404, "制品文件不存在"),
    ArtifactNotFound => ("ARTIFACT_NOT_FOUND", 404, "制品不存在"),
    ArtifactDuplicate => ("ARTIFACT_DUPLICATE", 409, "制品已存在"),
    CargoAuthInvalid => ("CARGO_AUTH_INVALID", 403, "Cargo token 无效或用户已禁用"),
    CargoAuthRequired => ("CARGO_AUTH_REQUIRED", 403, "Cargo 写操作缺少认证信息"),
    CargoExportArtifactNotFound => ("CARGO_EXPORT_ARTIFACT_NOT_FOUND", 404, "Cargo 导出产物不存在"),
    CargoExportDownloadFailed => ("CARGO_EXPORT_DOWNLOAD_FAILED", 500, "Cargo 导出文件下载失败"),
    CargoExportFileNameInvalid => ("CARGO_EXPORT_FILE_NAME_INVALID", 400, "Cargo 导出产物文件名不合法"),
    CargoExportFileNotFound => ("CARGO_EXPORT_FILE_NOT_FOUND", 404, "Cargo 导出文件不存在"),
    CargoExportJsonInvalid => ("CARGO_EXPORT_JSON_INVALID", 500, "Cargo 导出任务 JSON 序列化失败"),
    CargoExportRegistryLimitExceeded => ("CARGO_EXPORT_REGISTRY_LIMIT_EXCEEDED", 400, "Cargo 导出 registry 数量超限"),
    CargoExportRequestInvalid => ("CARGO_EXPORT_REQUEST_INVALID", 500, "Cargo 导出任务请求无法解析"),
    CargoExportResultInvalid => ("CARGO_EXPORT_RESULT_INVALID", 500, "Cargo 导出结果结构无效"),
    CargoExportSourceInvalid => ("CARGO_EXPORT_SOURCE_INVALID", 400, "Cargo 导出来源 code 不合法"),
    CargoExportTaskNotFound => ("CARGO_EXPORT_TASK_NOT_FOUND", 404, "Cargo 导出任务不存在"),
    CargoExportTaskNotReady => ("CARGO_EXPORT_TASK_NOT_READY", 409, "Cargo 导出任务尚未完成"),
    CargoExportTaskTypeInvalid => ("CARGO_EXPORT_TASK_TYPE_INVALID", 400, "任务不是 Cargo 导出任务"),
    CargoIndexPathInvalid => ("CARGO_INDEX_PATH_INVALID", 400, "Cargo sparse index 路径不合法"),
    CargoIndexPathMismatch => ("CARGO_INDEX_PATH_MISMATCH", 404, "Cargo index 路径与 crate 名称不匹配"),
    CargoOwnerForbidden => ("CARGO_OWNER_FORBIDDEN", 403, "当前用户无权修改 Cargo owner"),
    CargoOwnerLast => ("CARGO_OWNER_LAST", 400, "不能删除 crate 的最后一个 owner"),
    CargoOwnerUsersRequired => ("CARGO_OWNER_USERS_REQUIRED", 400, "Cargo owner 请求缺少 users 列表"),
    CargoRebuildPathEscape => ("CARGO_REBUILD_PATH_ESCAPE", 400, "crate 文件不能逃逸存储根目录"),
    CargoRegistryInvalid => ("CARGO_REGISTRY_INVALID", 400, "Cargo registry 编码不合法"),
    CargoRepositoryExportEmpty => ("CARGO_REPOSITORY_EXPORT_EMPTY", 400, "没有可导出的 Cargo crate"),
    CargoRepositoryExportFileCorrupted => ("CARGO_REPOSITORY_EXPORT_FILE_CORRUPTED", 409, "Cargo 导出源文件已损坏"),
    CargoRepositoryExportFileMissing => ("CARGO_REPOSITORY_EXPORT_FILE_MISSING", 409, "Cargo 导出源文件缺失"),
    CargoRepositoryExportSourceInvalid => ("CARGO_REPOSITORY_EXPORT_SOURCE_INVALID", 400, "Cargo 仓库导出来源无效"),
    CargoRepositoryPackEmpty => ("CARGO_REPOSITORY_PACK_EMPTY", 400, "Cargo 仓库打包至少需要一个 .crate 文件"),
    CargoRepositoryPackFileInvalid => ("CARGO_REPOSITORY_PACK_FILE_INVALID", 400, "Cargo 仓库打包文件不合法"),
    CargoRepositoryV2FormatInvalid => ("CARGO_REPOSITORY_V2_FORMAT_INVALID", 400, "Cargo 仓库 zip 包格式不兼容"),
    CargoRepositoryZipChecksumsInvalid => ("CARGO_REPOSITORY_ZIP_CHECKSUMS_INVALID", 400, "ZIP 校验清单格式无效"),
    CargoRepositoryZipChecksumsMismatch => ("CARGO_REPOSITORY_ZIP_CHECKSUMS_MISMATCH", 400, "ZIP 校验清单与实际文件不一致"),
    CargoRepositoryZipChecksumsRequired => ("CARGO_REPOSITORY_ZIP_CHECKSUMS_REQUIRED", 400, "Cargo v2 仓库 zip 必须把 checksums.sha256 放在第二个条目"),
    CargoRepositoryZipCompressionInvalid => ("CARGO_REPOSITORY_ZIP_COMPRESSION_INVALID", 400, "ZIP 压缩格式或文件头无效"),
    CargoRepositoryZipDuplicateEntry => ("CARGO_REPOSITORY_ZIP_DUPLICATE_ENTRY", 400, "ZIP 包含重复条目"),
    CargoRepositoryZipEmpty => ("CARGO_REPOSITORY_ZIP_EMPTY", 400, "Cargo 仓库 zip 包不能为空"),
    CargoRepositoryZipManifestFirstRequired => ("CARGO_REPOSITORY_ZIP_MANIFEST_FIRST_REQUIRED", 400, "ZIP 首条目必须为 manifest.json"),
    CargoRepositoryZipManifestInvalid => ("CARGO_REPOSITORY_ZIP_MANIFEST_INVALID", 400, "ZIP manifest.json 无效"),
    CargoRepositoryZipManifestTooLarge => ("CARGO_REPOSITORY_ZIP_MANIFEST_TOO_LARGE", 400, "Cargo 仓库 zip manifest.json 超过允许的大小"),
    CargoRepositoryZipMetadataMismatch => ("CARGO_REPOSITORY_ZIP_METADATA_MISMATCH", 400, "ZIP manifest 与文件元数据不一致"),
    CargoRepositoryZipMissingEntry => ("CARGO_REPOSITORY_ZIP_MISSING_ENTRY", 400, "ZIP 缺少 manifest 声明的条目"),
    CargoRepositoryZipSha256Mismatch => ("CARGO_REPOSITORY_ZIP_SHA256_MISMATCH", 400, "Cargo 仓库 zip 包内 crate 校验失败"),
    CargoRepositoryZipSizeMismatch => ("CARGO_REPOSITORY_ZIP_SIZE_MISMATCH", 400, "Cargo 仓库 zip 包内 crate 大小不一致"),
    CargoRepositoryZipUnexpectedEntry => ("CARGO_REPOSITORY_ZIP_UNEXPECTED_ENTRY", 400, "ZIP 包含 manifest 未声明的条目"),
    CargoRequestInvalid => ("CARGO_REQUEST_INVALID", 400, "Cargo 请求参数或 JSON 结构不合法"),
    CargoRequestParameterMissing => ("CARGO_REQUEST_PARAMETER_MISSING", 400, "Cargo 请求缺少必填参数"),
    CargoUserExists => ("CARGO_USER_EXISTS", 409, "Cargo 用户名已存在"),
    CargoUserNotFound => ("CARGO_USER_NOT_FOUND", 404, "Cargo 用户不存在"),
    ChunkCountInvalid => ("CHUNK_COUNT_INVALID", 400, "分片数量超出系统限制"),
    ChunkFileEmpty => ("CHUNK_FILE_EMPTY", 400, "分片文件不能为空"),
    ChunkIndexInvalid => ("CHUNK_INDEX_INVALID", 400, "分片索引不合法"),
    ChunkSizeInvalid => ("CHUNK_SIZE_INVALID", 400, "分片大小不合法"),
    ChunkUploadCompleted => ("CHUNK_UPLOAD_COMPLETED", 409, "分片上传已完成"),
    ChunkUploadFilenameMissing => ("CHUNK_UPLOAD_FILENAME_MISSING", 400, "文件名不能为空"),
    ChunkUploadIdInvalid => ("CHUNK_UPLOAD_ID_INVALID", 400, "分片上传 ID 不合法"),
    ChunkUploadIncomplete => ("CHUNK_UPLOAD_INCOMPLETE", 409, "分片未全部上传"),
    ChunkUploadNotFound => ("CHUNK_UPLOAD_NOT_FOUND", 404, "分片上传会话不存在"),
    ChunkUploadRegistryInvalid => ("CHUNK_UPLOAD_REGISTRY_INVALID", 400, "Cargo registry 编码只能包含字母、数字、下划线和连字符"),
    ChunkUploadRepositoryKindInvalid => ("CHUNK_UPLOAD_REPOSITORY_KIND_INVALID", 400, "仓库级离线包仓库类型不支持"),
    ChunkUploadRepositoryKindMissing => ("CHUNK_UPLOAD_REPOSITORY_KIND_MISSING", 400, "仓库级离线包必须指定仓库类型"),
    ChunkUploadSessionConflict => ("CHUNK_UPLOAD_SESSION_CONFLICT", 409, "分片上传会话参数冲突"),
    ChunkUploadSha256Invalid => ("CHUNK_UPLOAD_SHA256_INVALID", 400, "文件 SHA-256 不合法"),
    ChunkUploadSha256Mismatch => ("CHUNK_UPLOAD_SHA256_MISMATCH", 400, "合并文件 SHA-256 不一致"),
    ChunkUploadSizeInvalid => ("CHUNK_UPLOAD_SIZE_INVALID", 400, "文件总大小必须在 1 字节到 256 GiB 之间"),
    ChunkUploadSizeMismatch => ("CHUNK_UPLOAD_SIZE_MISMATCH", 400, "合并文件大小不一致"),
    ChunkUploadTypeInvalid => ("CHUNK_UPLOAD_TYPE_INVALID", 400, "分片上传类型不合法"),
    ChunkUploadTypeMissing => ("CHUNK_UPLOAD_TYPE_MISSING", 400, "分片上传类型不能为空"),
    CodeInvalid => ("CODE_INVALID", 400, "枚举 code 或业务编码不合法"),
    CrateDependencyInvalid => ("CRATE_DEPENDENCY_INVALID", 400, "crate 依赖结构不合法"),
    CrateDependencyKindInvalid => ("CRATE_DEPENDENCY_KIND_INVALID", 400, "Cargo publish 依赖类型不合法"),
    CrateFilenameInvalid => ("CRATE_FILENAME_INVALID", 400, "crate 文件名不合法"),
    CrateFileNotFound => ("CRATE_FILE_NOT_FOUND", 404, "crate 文件不存在"),
    CrateFileSuffixInvalid => ("CRATE_FILE_SUFFIX_INVALID", 400, "只支持上传 .crate 文件"),
    CrateFileTooLarge => ("CRATE_FILE_TOO_LARGE", 400, "crate 文件超过大小限制"),
    CrateIndexJsonInvalid => ("CRATE_INDEX_JSON_INVALID", 500, "Cargo index JSON 无法解析"),
    CrateIndexNotFound => ("CRATE_INDEX_NOT_FOUND", 404, "crate 在 sparse index 中不存在"),
    CrateManifestInvalid => ("CRATE_MANIFEST_INVALID", 400, "Cargo.toml 解析失败"),
    CrateManifestNotFound => ("CRATE_MANIFEST_NOT_FOUND", 400, "crate 包内未找到 Cargo.toml"),
    CrateManifestTooLarge => ("CRATE_MANIFEST_TOO_LARGE", 400, "Cargo.toml 过大"),
    CrateMetadataJsonInvalid => ("CRATE_METADATA_JSON_INVALID", 400, "crate 元数据 JSON 无法解析"),
    CrateMetadataMismatch => ("CRATE_METADATA_MISMATCH", 400, "publish 元数据与 Cargo.toml 不一致"),
    CrateMetadataMissing => ("CRATE_METADATA_MISSING", 400, "Cargo publish 元数据不能为空"),
    CrateMetadataTooLarge => ("CRATE_METADATA_TOO_LARGE", 400, "crate 元数据超过大小限制"),
    CrateNameInvalid => ("CRATE_NAME_INVALID", 400, "crate 名称不合法"),
    CratePackageInvalid => ("CRATE_PACKAGE_INVALID", 400, "Cargo.toml 缺少 package.name 或 package.version"),
    CratePackageMissing => ("CRATE_PACKAGE_MISSING", 400, "Cargo.toml 缺少 package 配置"),
    CratePublishBodyTrailing => ("CRATE_PUBLISH_BODY_TRAILING", 400, "Cargo publish 请求体包含多余内容"),
    CratePublishBodyTruncated => ("CRATE_PUBLISH_BODY_TRUNCATED", 400, "Cargo publish 请求体被截断"),
    CrateVersionExists => ("CRATE_VERSION_EXISTS", 409, "crate 版本已存在"),
    CrateVersionInvalid => ("CRATE_VERSION_INVALID", 400, "crate 版本号不合法"),
    CrateVersionNotFound => ("CRATE_VERSION_NOT_FOUND", 404, "crate 版本不存在"),
    DefaultProxyBindingDeleteDenied => ("DEFAULT_PROXY_BINDING_DELETE_DENIED", 400, "默认代理绑定由系统自动维护，不允许删除，请改为禁用"),
    DefaultProxyRepositoryDeleteDenied => ("DEFAULT_PROXY_REPOSITORY_DELETE_DENIED", 400, "默认代理仓库由系统自动维护，不允许删除，请改为禁用"),
    DefaultRepositoryDeleteDenied => ("DEFAULT_REPOSITORY_DELETE_DENIED", 400, "默认仓库由系统自动维护，不允许删除，请改为禁用"),
    DeploymentDirectUploadDisabled => ("DEPLOYMENT_DIRECT_UPLOAD_DISABLED", 400, "当前部署模式禁止直接上传"),
    DeploymentModeInvalid => ("DEPLOYMENT_MODE_INVALID", 400, "部署模式取值不合法"),
    DeploymentOnlineRustupDisabled => ("DEPLOYMENT_ONLINE_RUSTUP_DISABLED", 400, "当前部署模式禁止在线 rustup 同步"),
    DeploymentProxyFetchDisabled => ("DEPLOYMENT_PROXY_FETCH_DISABLED", 400, "当前部署模式禁止缺失缓存主动回源"),
    ExportCapacityBusy => ("EXPORT_CAPACITY_BUSY", 409, "当前已有重型导出任务执行，请稍后重试"),
    ExportCapacityInsufficient => ("EXPORT_CAPACITY_INSUFFICIENT", 409, "导出目录容量或磁盘空间不足"),
    HttpMethodNotAllowed => ("HTTP_METHOD_NOT_ALLOWED", 405, "请求方法不支持"),
    HttpRangeNotSatisfiable => ("HTTP_RANGE_NOT_SATISFIABLE", 416, "请求的文件 Range 无法满足"),
    InternalError => ("INTERNAL_ERROR", 500, "未预期服务端错误"),
    JobJsonInvalid => ("JOB_JSON_INVALID", 500, "任务参数无法序列化"),
    JobNotFound => ("JOB_NOT_FOUND", 404, "任务不存在"),
    LocalScanAlreadyRunning => ("LOCAL_SCAN_ALREADY_RUNNING", 409, "已有本地扫描任务正在执行，请等待完成或租约到期后重试"),
    LocalScanArchiveTargetExhausted => ("LOCAL_SCAN_ARCHIVE_TARGET_EXHAUSTED", 500, "归档目标名称已耗尽"),
    LocalScanCrateMetadataInvalid => ("LOCAL_SCAN_CRATE_METADATA_INVALID", 422, "本地扫描发现的 crate 元数据无效"),
    LocalScanInterrupted => ("LOCAL_SCAN_INTERRUPTED", 500, "本地扫描被中断"),
    LocalScanJobJsonInvalid => ("LOCAL_SCAN_JOB_JSON_INVALID", 500, "本地扫描结果无法序列化"),
    LocalScanPathEscape => ("LOCAL_SCAN_PATH_ESCAPE", 400, "扫描路径不能逃逸根目录"),
    LocalScanStorageRootForbidden => ("LOCAL_SCAN_STORAGE_ROOT_FORBIDDEN", 400, "重建元数据和对齐存储只能使用服务端配置的正式存储根目录"),
    LocalScanStorageRootInvalid => ("LOCAL_SCAN_STORAGE_ROOT_INVALID", 409, "本地扫描存储根目录无效或状态冲突"),
    LocalScanTaskJsonInvalid => ("LOCAL_SCAN_TASK_JSON_INVALID", 500, "本地扫描任务 JSON 无法序列化"),
    LocalScanTaskNotFound => ("LOCAL_SCAN_TASK_NOT_FOUND", 404, "本地扫描任务不存在"),
    LocalScanTaskRequestInvalid => ("LOCAL_SCAN_TASK_REQUEST_INVALID", 400, "本地扫描任务请求无效"),
    LocalScanTaskTypeInvalid => ("LOCAL_SCAN_TASK_TYPE_INVALID", 400, "任务不是本地扫描任务"),
    LocalScanTypeInvalid => ("LOCAL_SCAN_TYPE_INVALID", 400, "本地扫描类型无效"),
    LocalScanTypeRequired => ("LOCAL_SCAN_TYPE_REQUIRED", 400, "scanType 不能为空"),
    LocalScanWalkFailed => ("LOCAL_SCAN_WALK_FAILED", 500, "本地扫描遍历目录失败"),
    ProxyCacheFileMissing => ("PROXY_CACHE_FILE_MISSING", 404, "代理缓存文件不存在"),
    ProxyCacheMissingIntranet => ("PROXY_CACHE_MISSING_INTRANET", 404, "内网环境缺少所需代理缓存"),
    ProxyFetchInterrupted => ("PROXY_FETCH_INTERRUPTED", 500, "代理拉取被中断"),
    ProxyHttpCredentialMaskInvalid => ("PROXY_HTTP_CREDENTIAL_MASK_INVALID", 400, "代理地址中的凭据掩码无法与当前配置匹配，请重新输入凭据"),
    ProxyHttpUrlInvalid => ("PROXY_HTTP_URL_INVALID", 400, "HTTP 代理地址无效"),
    ProxyPathEmpty => ("PROXY_PATH_EMPTY", 400, "代理路径不能为空"),
    ProxyPathInvalid => ("PROXY_PATH_INVALID", 400, "代理路径不合法"),
    ProxyRepositoryCodeExists => ("PROXY_REPOSITORY_CODE_EXISTS", 409, "代理仓库编码已存在"),
    ProxyRepositoryNotFound => ("PROXY_REPOSITORY_NOT_FOUND", 404, "代理仓库不存在"),
    ProxyRepositoryProtocolMismatch => ("PROXY_REPOSITORY_PROTOCOL_MISMATCH", 409, "代理仓库协议与绑定不匹配"),
    ProxyRepositoryUrlMissing => ("PROXY_REPOSITORY_URL_MISSING", 400, "代理仓库缺少上游地址"),
    ProxyRepositoryUrlTemplateUnsupported => ("PROXY_REPOSITORY_URL_TEMPLATE_UNSUPPORTED", 400, "Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板"),
    ProxyTextTooLarge => ("PROXY_TEXT_TOO_LARGE", 502, "代理上游文本响应超过大小限制"),
    ProxyUpstreamError => ("PROXY_UPSTREAM_ERROR", 502, "代理上游请求失败"),
    ProxyUpstreamInvalid => ("PROXY_UPSTREAM_INVALID", 502, "代理上游配置或响应无效"),
    ProxyUpstreamMissing => ("PROXY_UPSTREAM_MISSING", 400, "代理上游未配置"),
    ProxyUpstreamNotFound => ("PROXY_UPSTREAM_NOT_FOUND", 404, "上游文件不存在"),
    ProxyUpstreamUrlInvalid => ("PROXY_UPSTREAM_URL_INVALID", 400, "代理上游 URL 不合法"),
    ProxyUpstreamUrlMissing => ("PROXY_UPSTREAM_URL_MISSING", 400, "镜像地址不能为空"),
    PublicBaseUrlInvalid => ("PUBLIC_BASE_URL_INVALID", 400, "服务端公共根地址配置无效"),
    RepositoryCodeExists => ("REPOSITORY_CODE_EXISTS", 409, "仓库编码已存在"),
    RepositoryCodeImmutable => ("REPOSITORY_CODE_IMMUTABLE", 400, "仓库编码不允许修改"),
    RepositoryImportFileEmpty => ("REPOSITORY_IMPORT_FILE_EMPTY", 400, "本地仓库导入文件为空"),
    RepositoryKindImmutable => ("REPOSITORY_KIND_IMMUTABLE", 400, "仓库类型不允许修改"),
    RepositoryNotFound => ("REPOSITORY_NOT_FOUND", 404, "本地仓库不存在"),
    RepositoryProxyBindingExists => ("REPOSITORY_PROXY_BINDING_EXISTS", 409, "代理绑定已存在"),
    RepositoryProxyBindingNotFound => ("REPOSITORY_PROXY_BINDING_NOT_FOUND", 404, "代理绑定不存在"),
    RepositoryProxyMemberDuplicated => ("REPOSITORY_PROXY_MEMBER_DUPLICATED", 400, "代理聚合成员重复"),
    RepositoryProxyProtocolMismatch => ("REPOSITORY_PROXY_PROTOCOL_MISMATCH", 400, "代理仓库协议与本地仓库类型不一致"),
    ResourceNotFound => ("RESOURCE_NOT_FOUND", 404, "请求资源不存在"),
    RustupBundledReleaseCatalogEmpty => ("RUSTUP_BUNDLED_RELEASE_CATALOG_EMPTY", 500, "内置 rustup 发布目录为空"),
    RustupBundledReleaseCatalogInvalid => ("RUSTUP_BUNDLED_RELEASE_CATALOG_INVALID", 500, "内置 rustup 发布目录无效"),
    RustupBundledReleaseCatalogMissing => ("RUSTUP_BUNDLED_RELEASE_CATALOG_MISSING", 500, "内置 rustup 发布目录缺失"),
    RustupBundleEmpty => ("RUSTUP_BUNDLE_EMPTY", 400, "rustup 离线包为空"),
    RustupBundleSha256Mismatch => ("RUSTUP_BUNDLE_SHA256_MISMATCH", 400, "rustup 快照导入文件校验失败"),
    RustupBundleSnapshotInvalid => ("RUSTUP_BUNDLE_SNAPSHOT_INVALID", 400, "rustup 快照导入包缺少版本信息"),
    RustupChannelInvalid => ("RUSTUP_CHANNEL_INVALID", 400, "rustup channel 名称不合法"),
    RustupChannelManifestInvalid => ("RUSTUP_CHANNEL_MANIFEST_INVALID", 500, "rustup channel manifest 无效"),
    RustupChannelManifestMissing => ("RUSTUP_CHANNEL_MANIFEST_MISSING", 404, "内网 rustup channel manifest 不存在"),
    RustupChannelPointerMissing => ("RUSTUP_CHANNEL_POINTER_MISSING", 404, "内网 rustup channel 指针未配置"),
    RustupClientDistServerInvalid => ("RUSTUP_CLIENT_DIST_SERVER_INVALID", 400, "rustup 客户端 dist-server 配置无效"),
    RustupExportArtifactNotFound => ("RUSTUP_EXPORT_ARTIFACT_NOT_FOUND", 404, "rustup 导出产物不存在"),
    RustupExportBlobsEmpty => ("RUSTUP_EXPORT_BLOBS_EMPTY", 400, "当前存储根目录没有可导出的 rustup 实体文件，请检查 rust-rsp.storage.root 是否指向真实数据目录，或先完成 rustup 文件下载后再导出"),
    RustupExportChannelPointersEmpty => ("RUSTUP_EXPORT_CHANNEL_POINTERS_EMPTY", 400, "rustup 导出内容缺少 channel 指针"),
    RustupExportChannelSnapshotNotFound => ("RUSTUP_EXPORT_CHANNEL_SNAPSHOT_NOT_FOUND", 400, "当前 channel 指针指向的快照不存在"),
    RustupExportDownloadFailed => ("RUSTUP_EXPORT_DOWNLOAD_FAILED", 500, "rustup 导出文件下载失败"),
    RustupExportFileNameInvalid => ("RUSTUP_EXPORT_FILE_NAME_INVALID", 400, "rustup 导出产物文件名不合法"),
    RustupExportFileNotFound => ("RUSTUP_EXPORT_FILE_NOT_FOUND", 404, "rustup 导出文件不存在"),
    RustupExportJsonInvalid => ("RUSTUP_EXPORT_JSON_INVALID", 500, "rustup 导出任务 JSON 序列化失败"),
    RustupExportModeInvalid => ("RUSTUP_EXPORT_MODE_INVALID", 400, "rustup 导出范围不合法"),
    RustupExportRequestInvalid => ("RUSTUP_EXPORT_REQUEST_INVALID", 500, "rustup 导出任务请求无法解析"),
    RustupExportResultInvalid => ("RUSTUP_EXPORT_RESULT_INVALID", 500, "rustup 导出结果无效"),
    RustupExportSnapshotsEmpty => ("RUSTUP_EXPORT_SNAPSHOTS_EMPTY", 400, "rustup 导出未选择快照"),
    RustupExportTaskNotFound => ("RUSTUP_EXPORT_TASK_NOT_FOUND", 404, "rustup 导出任务不存在"),
    RustupExportTaskNotReady => ("RUSTUP_EXPORT_TASK_NOT_READY", 409, "rustup 导出任务尚未完成"),
    RustupExportTaskTypeInvalid => ("RUSTUP_EXPORT_TASK_TYPE_INVALID", 400, "任务不是 rustup 导出任务"),
    RustupExportVersionsEmpty => ("RUSTUP_EXPORT_VERSIONS_EMPTY", 400, "rustup 导出未选择版本"),
    RustupExportVersionInvalid => ("RUSTUP_EXPORT_VERSION_INVALID", 400, "Rust 版本只能包含字母、数字、点、下划线、加号和连字符"),
    RustupExportVersionNotFound => ("RUSTUP_EXPORT_VERSION_NOT_FOUND", 400, "rustup 导出版本不存在"),
    RustupExportVersionChainInvalid => ("RUSTUP_EXPORT_VERSION_CHAIN_INVALID", 400, "rustup 版本链选择不合法"),
    RustupExportVolumeSizeInvalid => ("RUSTUP_EXPORT_VOLUME_SIZE_INVALID", 400, "rustup 导出分卷大小无效"),
    RustupExportVolumeSizeTooSmall => ("RUSTUP_EXPORT_VOLUME_SIZE_TOO_SMALL", 400, "单卷大小不能小于 64MiB"),
    RustupHostTripleInvalid => ("RUSTUP_HOST_TRIPLE_INVALID", 400, "rustup host triple 无效"),
    RustupManifestFetchFailed => ("RUSTUP_MANIFEST_FETCH_FAILED", 500, "rustup manifest 拉取失败"),
    RustupManifestInvalid => ("RUSTUP_MANIFEST_INVALID", 400, "rustup manifest 解析失败"),
    RustupManifestPackageMissing => ("RUSTUP_MANIFEST_PACKAGE_MISSING", 400, "rustup manifest 缺少 pkg 表"),
    RustupManifestUrlInvalid => ("RUSTUP_MANIFEST_URL_INVALID", 400, "rustup manifest 中的文件 URL 无效"),
    RustupProxySelectionModeInvalid => ("RUSTUP_PROXY_SELECTION_MODE_INVALID", 400, "rustup 代理选择模式不合法"),
    RustupReleaseCatalogEmpty => ("RUSTUP_RELEASE_CATALOG_EMPTY", 502, "Rust 官方发布版本目录为空"),
    RustupRepositoryCacheManifestInvalid => ("RUSTUP_REPOSITORY_CACHE_MANIFEST_INVALID", 400, "rustup 仓库缓存文件清单不合法"),
    RustupRepositoryCachePathInvalid => ("RUSTUP_REPOSITORY_CACHE_PATH_INVALID", 400, "rustup 仓库缓存文件路径不属于允许目录"),
    RustupRepositoryCacheSha256Mismatch => ("RUSTUP_REPOSITORY_CACHE_SHA256_MISMATCH", 400, "rustup 仓库缓存文件校验失败"),
    RustupRepositoryCacheSizeMismatch => ("RUSTUP_REPOSITORY_CACHE_SIZE_MISMATCH", 400, "rustup 仓库缓存文件大小不一致"),
    RustupRepositoryChannelPointerInvalid => ("RUSTUP_REPOSITORY_CHANNEL_POINTER_INVALID", 400, "rustup 仓库 channel 指针无效"),
    RustupRepositoryChannelPointerSnapshotMissing => ("RUSTUP_REPOSITORY_CHANNEL_POINTER_SNAPSHOT_MISSING", 400, "channel 指针关联快照缺失"),
    RustupRepositoryCodeInvalid => ("RUSTUP_REPOSITORY_CODE_INVALID", 400, "rustup 仓库编码无效"),
    RustupRepositoryReleaseCatalogInvalid => ("RUSTUP_REPOSITORY_RELEASE_CATALOG_INVALID", 400, "rustup 仓库发布目录无效"),
    RustupRepositoryV2BlobCountMismatch => ("RUSTUP_REPOSITORY_V2_BLOB_COUNT_MISMATCH", 400, "rustup 仓库多卷 blob 数量与元数据不一致"),
    RustupRepositoryV2BlobDuplicate => ("RUSTUP_REPOSITORY_V2_BLOB_DUPLICATE", 400, "rustup v2 包 blob 重复"),
    RustupRepositoryV2BlobMissing => ("RUSTUP_REPOSITORY_V2_BLOB_MISSING", 400, "rustup v2 包缺少 blob"),
    RustupRepositoryV2BlobSha256Mismatch => ("RUSTUP_REPOSITORY_V2_BLOB_SHA256_MISMATCH", 400, "rustup v2 包 blob SHA-256 校验失败"),
    RustupRepositoryV2BlobSizeMismatch => ("RUSTUP_REPOSITORY_V2_BLOB_SIZE_MISMATCH", 400, "rustup v2 包 blob 大小校验失败"),
    RustupRepositoryV2BlobUndeclared => ("RUSTUP_REPOSITORY_V2_BLOB_UNDECLARED", 400, "rustup v2 包存在未声明 blob"),
    RustupRepositoryV2CountMismatch => ("RUSTUP_REPOSITORY_V2_COUNT_MISMATCH", 400, "rustup v2 包条目计数不一致"),
    RustupRepositoryV2EntryDuplicate => ("RUSTUP_REPOSITORY_V2_ENTRY_DUPLICATE", 400, "rustup v2 包条目重复"),
    RustupRepositoryV2EntryPathInvalid => ("RUSTUP_REPOSITORY_V2_ENTRY_PATH_INVALID", 400, "rustup v2 包条目路径无效"),
    RustupRepositoryV2EntryUnexpected => ("RUSTUP_REPOSITORY_V2_ENTRY_UNEXPECTED", 400, "rustup v2 包存在未声明条目"),
    RustupRepositoryV2FeatureUnsupported => ("RUSTUP_REPOSITORY_V2_FEATURE_UNSUPPORTED", 400, "rustup v2 包特性不受支持"),
    RustupRepositoryV2FileInvalid => ("RUSTUP_REPOSITORY_V2_FILE_INVALID", 400, "rustup v2 包文件内容无效"),
    RustupRepositoryV2FormatInvalid => ("RUSTUP_REPOSITORY_V2_FORMAT_INVALID", 400, "rustup 仓库 v2 包格式不兼容"),
    RustupRepositoryV2ManifestMissing => ("RUSTUP_REPOSITORY_V2_MANIFEST_MISSING", 400, "rustup v2 包缺少 manifest"),
    RustupRepositoryV2ManifestNotFound => ("RUSTUP_REPOSITORY_V2_MANIFEST_NOT_FOUND", 400, "rustup 仓库多卷 manifest 不存在"),
    RustupRepositoryV2MatrixInvalid => ("RUSTUP_REPOSITORY_V2_MATRIX_INVALID", 400, "rustup v2 包矩阵元数据无效"),
    RustupRepositoryV2MetadataDuplicate => ("RUSTUP_REPOSITORY_V2_METADATA_DUPLICATE", 400, "rustup v2 包元数据重复"),
    RustupRepositoryV2MetadataMissing => ("RUSTUP_REPOSITORY_V2_METADATA_MISSING", 400, "rustup v2 包元数据缺失"),
    RustupRepositoryV2MultivolumeFormatInvalid => ("RUSTUP_REPOSITORY_V2_MULTIVOLUME_FORMAT_INVALID", 400, "rustup 仓库多卷 manifest 格式不兼容"),
    RustupRepositoryV2MultivolumeInvalid => ("RUSTUP_REPOSITORY_V2_MULTIVOLUME_INVALID", 400, "rustup v2 多卷包结构无效"),
    RustupRepositoryV2MultivolumeVolumeCountInvalid => ("RUSTUP_REPOSITORY_V2_MULTIVOLUME_VOLUME_COUNT_INVALID", 400, "rustup 仓库多卷 manifest 卷数量不一致"),
    RustupRepositoryV2RepositoryInvalid => ("RUSTUP_REPOSITORY_V2_REPOSITORY_INVALID", 400, "rustup 仓库 v2 包当前只允许导入 rustup 仓库"),
    RustupRepositoryV2SnapshotInvalid => ("RUSTUP_REPOSITORY_V2_SNAPSHOT_INVALID", 400, "rustup v2 包快照元数据无效"),
    RustupRepositoryV2VolumesEmpty => ("RUSTUP_REPOSITORY_V2_VOLUMES_EMPTY", 400, "rustup v2 多卷包未包含分卷"),
    RustupRepositoryV2VolumeCountMismatch => ("RUSTUP_REPOSITORY_V2_VOLUME_COUNT_MISMATCH", 400, "rustup 仓库多卷文件数量与 manifest 不一致"),
    RustupRepositoryV2VolumeDuplicate => ("RUSTUP_REPOSITORY_V2_VOLUME_DUPLICATE", 400, "rustup v2 多卷包分卷重复"),
    RustupRepositoryV2VolumeInvalid => ("RUSTUP_REPOSITORY_V2_VOLUME_INVALID", 400, "rustup v2 分卷内容无效"),
    RustupRepositoryV2VolumeMetadataMismatch => ("RUSTUP_REPOSITORY_V2_VOLUME_METADATA_MISMATCH", 400, "rustup 仓库多卷包含不一致的元数据"),
    RustupRepositoryV2VolumeMissing => ("RUSTUP_REPOSITORY_V2_VOLUME_MISSING", 400, "rustup v2 多卷包缺少分卷"),
    RustupRepositoryV2VolumeNotFound => ("RUSTUP_REPOSITORY_V2_VOLUME_NOT_FOUND", 400, "rustup 仓库多卷文件不存在"),
    RustupRepositoryV2VolumeSha256Mismatch => ("RUSTUP_REPOSITORY_V2_VOLUME_SHA256_MISMATCH", 400, "rustup v2 分卷 SHA-256 校验失败"),
    RustupRepositoryV2VolumeSizeMismatch => ("RUSTUP_REPOSITORY_V2_VOLUME_SIZE_MISMATCH", 400, "rustup v2 分卷大小校验失败"),
    RustupSelectedFilterRequired => ("RUSTUP_SELECTED_FILTER_REQUIRED", 400, "selected 模式至少需要 host、target 或组件过滤条件"),
    RustupSnapshotIncomplete => ("RUSTUP_SNAPSHOT_INCOMPLETE", 409, "rustup 快照文件尚未完整"),
    RustupSnapshotManifestMissing => ("RUSTUP_SNAPSHOT_MANIFEST_MISSING", 400, "rustup 快照缺少 manifest"),
    RustupSnapshotNotFound => ("RUSTUP_SNAPSHOT_NOT_FOUND", 404, "rustup 快照不存在"),
    RustupSnapshotNotReady => ("RUSTUP_SNAPSHOT_NOT_READY", 400, "只有同步成功的 rustup 快照可以提升"),
    RustupSyncDownloadFailed => ("RUSTUP_SYNC_DOWNLOAD_FAILED", 502, "rustup 文件下载失败"),
    RustupSyncFilesEmpty => ("RUSTUP_SYNC_FILES_EMPTY", 400, "没有匹配的 rustup 文件可下载"),
    RustupSyncFileSha256Mismatch => ("RUSTUP_SYNC_FILE_SHA256_MISMATCH", 502, "rustup 文件 SHA-256 校验失败"),
    RustupSyncFileSizeMismatch => ("RUSTUP_SYNC_FILE_SIZE_MISMATCH", 502, "rustup 文件大小校验失败"),
    RustupSyncFileStatusInvalid => ("RUSTUP_SYNC_FILE_STATUS_INVALID", 400, "rustup 同步文件状态无效"),
    RustupSyncInterrupted => ("RUSTUP_SYNC_INTERRUPTED", 500, "rustup 同步任务被中断"),
    RustupSyncInvalidContentRange => ("RUSTUP_SYNC_INVALID_CONTENT_RANGE", 502, "rustup 续传响应 Content-Range 无效"),
    RustupSyncJsonInvalid => ("RUSTUP_SYNC_JSON_INVALID", 500, "rustup 同步任务 JSON 无效"),
    RustupSyncProxyInvalid => ("RUSTUP_SYNC_PROXY_INVALID", 400, "rustup 同步代理配置无效"),
    RustupSyncProxyMissing => ("RUSTUP_SYNC_PROXY_MISSING", 400, "rustup 同步任务缺少可用代理"),
    RustupSyncProxyRequired => ("RUSTUP_SYNC_PROXY_REQUIRED", 400, "指定代理模式需要选择至少一个 rustup 代理"),
    RustupSyncTaskDone => ("RUSTUP_SYNC_TASK_DONE", 409, "成功任务不需要继续"),
    RustupSyncTaskNotFound => ("RUSTUP_SYNC_TASK_NOT_FOUND", 404, "rustup 同步任务不存在"),
    RustupSyncTaskNotDeletable => ("RUSTUP_SYNC_TASK_NOT_DELETABLE", 409, "只有已结束的 rustup 同步任务可以删除"),
    RustupSyncTaskNotResumable => ("RUSTUP_SYNC_TASK_NOT_RESUMABLE", 409, "rustup 同步任务不可恢复"),
    RustupSyncTaskNotRetryable => ("RUSTUP_SYNC_TASK_NOT_RETRYABLE", 409, "rustup 同步任务不可重试"),
    RustupSyncTaskPhaseInvalid => ("RUSTUP_SYNC_TASK_PHASE_INVALID", 400, "rustup 同步任务阶段无效"),
    RustupSyncTaskRequired => ("RUSTUP_SYNC_TASK_REQUIRED", 409, "rustup 二进制下载必须通过 /api/rustup/sync-tasks 创建后台任务"),
    RustupSyncTaskRunInvalidated => ("RUSTUP_SYNC_TASK_RUN_INVALIDATED", 409, "rustup 同步任务运行令牌已失效"),
    RustupSyncTaskStatusInvalid => ("RUSTUP_SYNC_TASK_STATUS_INVALID", 400, "rustup 同步任务状态无效"),
    RustupSyncTaskStopped => ("RUSTUP_SYNC_TASK_STOPPED", 409, "rustup 同步任务已暂停或停止"),
    RustupSyncTaskTerminal => ("RUSTUP_SYNC_TASK_TERMINAL", 409, "rustup 同步任务已处于终态"),
    RustupSyncUpstreamError => ("RUSTUP_SYNC_UPSTREAM_ERROR", 502, "rustup 同步上游返回错误"),
    RustupSyncUpstreamNotFound => ("RUSTUP_SYNC_UPSTREAM_NOT_FOUND", 404, "rustup 上游文件不存在"),
    RustupUpdateProxyMissing => ("RUSTUP_UPDATE_PROXY_MISSING", 400, "所选 rustup dist 代理没有对应的 update-root 端点，无法同步 rustup-init"),
    RustupUpdateReleaseInvalid => ("RUSTUP_UPDATE_RELEASE_INVALID", 502, "rustup update-root 发布目录无效"),
    RustupUpdateSyncFailed => ("RUSTUP_UPDATE_SYNC_FAILED", 500, "rustup update-root 同步失败"),
    RustupUploadIdInvalid => ("RUSTUP_UPLOAD_ID_INVALID", 400, "多卷上传 ID 不合法"),
    RustupUploadIncomplete => ("RUSTUP_UPLOAD_INCOMPLETE", 409, "rustup 上传尚未完整"),
    RustupUploadManifestInvalid => ("RUSTUP_UPLOAD_MANIFEST_INVALID", 400, "rustup 上传 manifest 无效"),
    RustupUploadNotFound => ("RUSTUP_UPLOAD_NOT_FOUND", 404, "多卷上传会话不存在"),
    RustupUploadVolumeChecksumMismatch => ("RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH", 400, "卷大小或 SHA-256 校验失败"),
    RustupUploadVolumeInvalid => ("RUSTUP_UPLOAD_VOLUME_INVALID", 400, "rustup 上传分卷无效"),
    RustupVersionInvalid => ("RUSTUP_VERSION_INVALID", 400, "rustup 版本号无效"),
    RustupVersionManifestInvalid => ("RUSTUP_VERSION_MANIFEST_INVALID", 500, "无法生成本地 rustup 版本 manifest"),
    RustupVersionManifestMissing => ("RUSTUP_VERSION_MANIFEST_MISSING", 404, "rustup 版本 manifest 不存在"),
    SnapshotInUse => ("SNAPSHOT_IN_USE", 409, "快照仍被引用，不能删除"),
    SnapshotNotFound => ("SNAPSHOT_NOT_FOUND", 404, "快照不存在"),
    StoragePathEscape => ("STORAGE_PATH_ESCAPE", 400, "存储路径逃逸根目录"),
    StorageSha256Mismatch => ("STORAGE_SHA256_MISMATCH", 502, "存储文件 SHA-256 不一致"),
    StorageSizeMismatch => ("STORAGE_SIZE_MISMATCH", 502, "存储文件大小不一致"),
    StorageSourceFileInvalid => ("STORAGE_SOURCE_FILE_INVALID", 400, "存储源文件不存在或不是普通文件"),
    UploadFileEmpty => ("UPLOAD_FILE_EMPTY", 400, "上传文件为空"),
    UploadFileNameInvalid => ("UPLOAD_FILE_NAME_INVALID", 400, "上传文件名不合法"),
    ValidationFailed => ("VALIDATION_FAILED", 400, "请求参数校验失败"),
    ZipEntryPathInvalid => ("ZIP_ENTRY_PATH_INVALID", 400, "zip 包内路径不合法"),
    JobQueueUnavailable => ("JOB_QUEUE_UNAVAILABLE", 503, "任务队列不可用，请稍后重试"),
    ProxyPresetFileInvalid => ("PROXY_PRESET_FILE_INVALID", 500, "代理镜像预设外部文件不合法"),
    RequestTimeout => ("REQUEST_TIMEOUT", 408, "请求处理超时"),
    CrateLicenseDenied => ("CRATE_LICENSE_DENIED", 422, "crate 许可证不被允许"),
    WebhookEventInvalid => ("WEBHOOK_EVENT_INVALID", 400, "Webhook 事件类型不合法"),
    WebhookNotFound => ("WEBHOOK_NOT_FOUND", 404, "Webhook 订阅不存在"),
    WebhookSecretInvalid => ("WEBHOOK_SECRET_INVALID", 400, "Webhook 签名密钥不合法"),
    WebhookUrlExists => ("WEBHOOK_URL_EXISTS", 409, "Webhook 回调地址已存在"),
    WebhookUrlInvalid => ("WEBHOOK_URL_INVALID", 400, "Webhook 回调地址不合法"),
    CargoPublishConcurrencyLimit => ("CARGO_PUBLISH_CONCURRENCY_LIMIT", 429, "Cargo 发布并发数已达上限，请稍后重试"),
    CargoRepositoryVolumeSizeInvalid => ("CARGO_REPOSITORY_VOLUME_SIZE_INVALID", 400, "Cargo 导出分卷大小必须大于 0"),
    CargoRepositoryVolumeSizeTooSmall => ("CARGO_REPOSITORY_VOLUME_SIZE_TOO_SMALL", 400, "Cargo 导出分卷大小不能小于 64MiB"),
    CargoRepositoryMultivolumeFormatInvalid => ("CARGO_REPOSITORY_MULTIVOLUME_FORMAT_INVALID", 400, "Cargo 仓库多卷清单格式不兼容"),
    CargoRepositoryMultivolumeInvalid => ("CARGO_REPOSITORY_MULTIVOLUME_INVALID", 400, "Cargo 仓库多卷清单无效"),
    CargoRepositoryMultivolumeVolumeMissing => ("CARGO_REPOSITORY_MULTIVOLUME_VOLUME_MISSING", 400, "Cargo 仓库多卷导入缺少卷文件"),
    CargoRepositoryMultivolumeVolumeMismatch => ("CARGO_REPOSITORY_MULTIVOLUME_VOLUME_MISMATCH", 400, "Cargo 仓库多卷文件与清单不一致"),
    RustupExportPresetInvalid => ("RUSTUP_EXPORT_PRESET_INVALID", 400, "rustup 导出预设名称不合法"),
    RustupExportArchiveFormatInvalid => ("RUSTUP_EXPORT_ARCHIVE_FORMAT_INVALID", 400, "rustup 导出压缩格式不合法"),
    RustupExportBlobsFilteredEmpty => ("RUSTUP_EXPORT_BLOBS_FILTERED_EMPTY", 400, "按所选平台与压缩格式过滤后没有可导出的文件"),
    AdminForbidden => ("ADMIN_FORBIDDEN", 403, "当前账号权限不足"),
    SystemLogFileNotFound => ("SYSTEM_LOG_FILE_NOT_FOUND", 404, "日志文件不存在"),
    SystemLogReadFailed => ("SYSTEM_LOG_READ_FAILED", 500, "读取日志文件失败"),
    AdminUserNotFound => ("ADMIN_USER_NOT_FOUND", 404, "管理端用户不存在"),
    AdminUserExists => ("ADMIN_USER_EXISTS", 409, "管理端用户名已存在"),
    AdminRoleNotFound => ("ADMIN_ROLE_NOT_FOUND", 404, "管理端角色不存在"),
    AdminRoleExists => ("ADMIN_ROLE_EXISTS", 409, "管理端角色编码已存在"),
    AdminRoleBuiltin => ("ADMIN_ROLE_BUILTIN", 400, "内置角色不可删除或修改编码"),
    AdminRoleInUse => ("ADMIN_ROLE_IN_USE", 409, "角色仍被管理端用户引用"),
    AdminPermissionInvalid => ("ADMIN_PERMISSION_INVALID", 400, "权限编码不合法"),
    ImportCapacityInsufficient => ("IMPORT_CAPACITY_INSUFFICIENT", 409, "导入目标磁盘可用空间不足"),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 文档中的错误码目录原文，测试据此逐行核对，防止代码与文档漂移。
    const CATALOG_DOC: &str = include_str!("../../../../docs/protocols/errors.md");

    /// 文档 HTTP 列使用的 canonical reason 短语到状态码的映射。
    fn documented_status(phrase: &str) -> Option<u16> {
        let status = match phrase {
            "BAD GATEWAY" => 502,
            "BAD REQUEST" => 400,
            "CONFLICT" => 409,
            "FORBIDDEN" => 403,
            "INTERNAL SERVER ERROR" => 500,
            "METHOD NOT ALLOWED" => 405,
            "NOT FOUND" => 404,
            "REQUEST TIMEOUT" => 408,
            "REQUESTED RANGE NOT SATISFIABLE" => 416,
            "SERVICE UNAVAILABLE" => 503,
            "TOO MANY REQUESTS" => 429,
            "UNAUTHORIZED" => 401,
            "UNPROCESSABLE ENTITY" => 422,
            _ => return None,
        };
        Some(status)
    }

    /// 解析文档表格的一行，返回 (编号, 错误码名称, HTTP 短语, 默认消息)。
    fn parse_row(line: &str) -> Option<(usize, &str, &str, &str)> {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 6 {
            return None;
        }
        let number: usize = cells[1].parse().ok()?;
        let name = cells[2].strip_prefix('\u{60}')?.strip_suffix('\u{60}')?;
        Some((number, name, cells[3], cells[4]))
    }

    #[test]
    fn catalog_has_312_entries() {
        assert_eq!(ErrorCode::ALL.len(), 312);
    }

    #[test]
    fn names_are_unique_and_round_trip() {
        let mut names: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        names.sort_unstable();
        let total = names.len();
        names.dedup();
        assert_eq!(names.len(), total);
        for code in ErrorCode::ALL {
            assert_eq!(ErrorCode::from_name(code.as_str()), Some(*code));
        }
    }

    #[test]
    fn statuses_are_valid_http_codes() {
        for code in ErrorCode::ALL {
            let status = code.status();
            assert!(
                (400..=599).contains(&status),
                "{} -> {}",
                code.as_str(),
                status
            );
        }
    }

    #[test]
    fn catalog_matches_documentation() {
        let documented: Vec<(usize, &str, &str, &str)> =
            CATALOG_DOC.lines().filter_map(parse_row).collect();
        assert_eq!(
            documented.len(),
            ErrorCode::ALL.len(),
            "docs/protocols/errors.md 的行数与 ErrorCode::ALL 不一致"
        );
        for (offset, (number, name, phrase, message)) in documented.into_iter().enumerate() {
            let code = ErrorCode::ALL[offset];
            assert_eq!(number, offset + 1, "{name} 的文档编号不连续");
            assert_eq!(code.as_str(), name, "第 {number} 行名称与代码不一致");
            assert_eq!(
                Some(code.status()),
                documented_status(phrase),
                "{name} 的 HTTP 状态与文档不一致"
            );
            assert_eq!(
                code.default_message(),
                message,
                "{name} 的默认消息与文档不一致"
            );
        }
    }
}
