//! 稳定错误码目录。
//!
//! 数值码由 `docs/protocols/errors.md` 生成，共 35 个稳定错误码；多个语义相近的
//! 旧错误码合并为同一数值码，发布后数值码与默认 HTTP 状态不可复用。新增错误码时
//! 先改文档再同步本文件。变体名仅用于源码内部引用，对外只暴露数值码。
//!
//! 全部数据集中在文件末尾的单张 error_codes! 表里：变体、数值码、默认 HTTP 状态、
//! 默认提示语写在同一条记录上，ErrorCode 本体、ALL、as_code、status、default_message
//! 由宏一次生成，避免多处清单互相对不上。表的行序即文档编号顺序，
//! 由 tests::catalog_matches_documentation 逐行核对。

use std::fmt;

/// 由单张表生成错误码枚举与查询方法。
///
/// 表内记录顺序即 ErrorCode::ALL 的顺序，与 docs/protocols/errors.md 的行序一致。
macro_rules! error_codes {
    ($($variant:ident => ($code:literal, $status:literal, $message:literal),)*) => {
        /// 业务错误码（对外为纯数值）。
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ErrorCode {
            $(
                #[doc = $message]
                $variant,
            )*
        }

        impl ErrorCode {
            /// 全部错误码变体，顺序与文档旧码映射一致。
            pub const ALL: &[Self] = &[$(Self::$variant,)*];

            /// 对外数值错误码（HTTP 状态前 3 位 + 语义序号）。
            pub const fn as_code(self) -> u16 {
                match self {
                    $(Self::$variant => $code,)*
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
        }

        impl fmt::Display for ErrorCode {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.as_code())
            }
        }
    }
}

error_codes! {
    AdminUnauthorized => (40101, 401, "管理端凭据缺失或无效"),
    ArtifactFileNotFound => (40402, 404, "制品文件不存在"),
    ArtifactNotFound => (40402, 404, "制品不存在"),
    ArtifactDuplicate => (40901, 409, "制品已存在"),
    CargoAuthInvalid => (40302, 403, "Cargo token 无效或用户已禁用"),
    CargoAuthRequired => (40302, 403, "Cargo 写操作缺少认证信息"),
    CargoExportArtifactNotFound => (40402, 404, "Cargo 导出产物不存在"),
    CargoExportDownloadFailed => (50005, 500, "Cargo 导出文件下载失败"),
    CargoExportFileNameInvalid => (40003, 400, "Cargo 导出产物文件名不合法"),
    CargoExportFileNotFound => (40402, 404, "Cargo 导出文件不存在"),
    CargoExportJsonInvalid => (50002, 500, "Cargo 导出任务 JSON 序列化失败"),
    CargoExportRegistryLimitExceeded => (40006, 400, "Cargo 导出 registry 数量超限"),
    CargoExportRequestInvalid => (50002, 500, "Cargo 导出任务请求无法解析"),
    CargoExportResultInvalid => (50002, 500, "Cargo 导出结果结构无效"),
    CargoExportSourceInvalid => (40003, 400, "Cargo 导出来源 code 不合法"),
    CargoExportTaskNotFound => (40402, 404, "Cargo 导出任务不存在"),
    CargoExportTaskNotReady => (40901, 409, "Cargo 导出任务尚未完成"),
    CargoExportTaskTypeInvalid => (40003, 400, "任务不是 Cargo 导出任务"),
    CargoIndexPathInvalid => (40003, 400, "Cargo sparse index 路径不合法"),
    CargoIndexPathMismatch => (40401, 404, "Cargo index 路径与 crate 名称不匹配"),
    CargoOwnerForbidden => (40301, 403, "当前用户无权修改 Cargo owner"),
    CargoOwnerLast => (40001, 400, "不能删除 crate 的最后一个 owner"),
    CargoOwnerUsersRequired => (40006, 400, "Cargo owner 请求缺少 users 列表"),
    CargoRebuildPathEscape => (40003, 400, "crate 文件不能逃逸存储根目录"),
    CargoRegistryInvalid => (40003, 400, "Cargo registry 编码不合法"),
    CargoRepositoryExportEmpty => (40006, 400, "没有可导出的 Cargo crate"),
    CargoRepositoryExportFileCorrupted => (40905, 409, "Cargo 导出源文件已损坏"),
    CargoRepositoryExportFileMissing => (40906, 409, "Cargo 导出源文件缺失"),
    CargoRepositoryExportSourceInvalid => (40003, 400, "Cargo 仓库导出来源无效"),
    CargoRepositoryPackEmpty => (40006, 400, "Cargo 仓库打包至少需要一个 .crate 文件"),
    CargoRepositoryPackFileInvalid => (40003, 400, "Cargo 仓库打包文件不合法"),
    CargoRepositoryV2FormatInvalid => (40003, 400, "Cargo 仓库 zip 包格式不兼容"),
    CargoRepositoryZipChecksumsInvalid => (40003, 400, "ZIP 校验清单格式无效"),
    CargoRepositoryZipChecksumsMismatch => (40003, 400, "ZIP 校验清单与实际文件不一致"),
    CargoRepositoryZipChecksumsRequired => (40006, 400, "Cargo v2 仓库 zip 必须把 checksums.sha256 放在第二个条目"),
    CargoRepositoryZipCompressionInvalid => (40003, 400, "ZIP 压缩格式或文件头无效"),
    CargoRepositoryZipDuplicateEntry => (40001, 400, "ZIP 包含重复条目"),
    CargoRepositoryZipEmpty => (40006, 400, "Cargo 仓库 zip 包不能为空"),
    CargoRepositoryZipManifestFirstRequired => (40006, 400, "ZIP 首条目必须为 manifest.json"),
    CargoRepositoryZipManifestInvalid => (40003, 400, "ZIP manifest.json 无效"),
    CargoRepositoryZipManifestTooLarge => (40006, 400, "Cargo 仓库 zip manifest.json 超过允许的大小"),
    CargoRepositoryZipMetadataMismatch => (40003, 400, "ZIP manifest 与文件元数据不一致"),
    CargoRepositoryZipMissingEntry => (40004, 400, "ZIP 缺少 manifest 声明的条目"),
    CargoRepositoryZipSha256Mismatch => (40003, 400, "Cargo 仓库 zip 包内 crate 校验失败"),
    CargoRepositoryZipSizeMismatch => (40003, 400, "Cargo 仓库 zip 包内 crate 大小不一致"),
    CargoRepositoryZipUnexpectedEntry => (40003, 400, "ZIP 包含 manifest 未声明的条目"),
    CargoRequestInvalid => (40003, 400, "Cargo 请求参数或 JSON 结构不合法"),
    CargoRequestParameterMissing => (40004, 400, "Cargo 请求缺少必填参数"),
    CargoUserExists => (40901, 409, "Cargo 用户名已存在"),
    CargoUserNotFound => (40402, 404, "Cargo 用户不存在"),
    ChunkCountInvalid => (40003, 400, "分片数量超出系统限制"),
    ChunkFileEmpty => (40006, 400, "分片文件不能为空"),
    ChunkIndexInvalid => (40003, 400, "分片索引不合法"),
    ChunkSizeInvalid => (40003, 400, "分片大小不合法"),
    ChunkUploadCompleted => (40901, 409, "分片上传已完成"),
    ChunkUploadFilenameMissing => (40004, 400, "文件名不能为空"),
    ChunkUploadIdInvalid => (40003, 400, "分片上传 ID 不合法"),
    ChunkUploadIncomplete => (40901, 409, "分片未全部上传"),
    ChunkUploadNotFound => (40402, 404, "分片上传会话不存在"),
    ChunkUploadRegistryInvalid => (40003, 400, "Cargo registry 编码只能包含字母、数字、下划线和连字符"),
    ChunkUploadRepositoryKindInvalid => (40003, 400, "仓库级离线包仓库类型不支持"),
    ChunkUploadRepositoryKindMissing => (40004, 400, "仓库级离线包必须指定仓库类型"),
    ChunkUploadSessionConflict => (40901, 409, "分片上传会话参数冲突"),
    ChunkUploadSha256Invalid => (40003, 400, "文件 SHA-256 不合法"),
    ChunkUploadSha256Mismatch => (40003, 400, "合并文件 SHA-256 不一致"),
    ChunkUploadSizeInvalid => (40003, 400, "文件总大小必须在 1 字节到 256 GiB 之间"),
    ChunkUploadSizeMismatch => (40003, 400, "合并文件大小不一致"),
    ChunkUploadTypeInvalid => (40003, 400, "分片上传类型不合法"),
    ChunkUploadTypeMissing => (40004, 400, "分片上传类型不能为空"),
    CodeInvalid => (40003, 400, "枚举 code 或业务编码不合法"),
    CrateDependencyInvalid => (40003, 400, "crate 依赖结构不合法"),
    CrateDependencyKindInvalid => (40003, 400, "Cargo publish 依赖类型不合法"),
    CrateFilenameInvalid => (40003, 400, "crate 文件名不合法"),
    CrateFileNotFound => (40402, 404, "crate 文件不存在"),
    CrateFileSuffixInvalid => (40003, 400, "只支持上传 .crate 文件"),
    CrateFileTooLarge => (40006, 400, "crate 文件超过大小限制"),
    CrateIndexJsonInvalid => (50002, 500, "Cargo index JSON 无法解析"),
    CrateIndexNotFound => (40402, 404, "crate 在 sparse index 中不存在"),
    CrateManifestInvalid => (40003, 400, "Cargo.toml 解析失败"),
    CrateManifestNotFound => (40004, 400, "crate 包内未找到 Cargo.toml"),
    CrateManifestTooLarge => (40006, 400, "Cargo.toml 过大"),
    CrateMetadataJsonInvalid => (40003, 400, "crate 元数据 JSON 无法解析"),
    CrateMetadataMismatch => (40003, 400, "publish 元数据与 Cargo.toml 不一致"),
    CrateMetadataMissing => (40004, 400, "Cargo publish 元数据不能为空"),
    CrateMetadataTooLarge => (40006, 400, "crate 元数据超过大小限制"),
    CrateNameInvalid => (40003, 400, "crate 名称不合法"),
    CratePackageInvalid => (40003, 400, "Cargo.toml 缺少 package.name 或 package.version"),
    CratePackageMissing => (40004, 400, "Cargo.toml 缺少 package 配置"),
    CratePublishBodyTrailing => (40003, 400, "Cargo publish 请求体包含多余内容"),
    CratePublishBodyTruncated => (40003, 400, "Cargo publish 请求体被截断"),
    CrateVersionExists => (40901, 409, "crate 版本已存在"),
    CrateVersionInvalid => (40003, 400, "crate 版本号不合法"),
    CrateVersionNotFound => (40402, 404, "crate 版本不存在"),
    DefaultProxyBindingDeleteDenied => (40002, 400, "默认代理绑定由系统自动维护，不允许删除，请改为禁用"),
    DefaultProxyRepositoryDeleteDenied => (40002, 400, "默认代理仓库由系统自动维护，不允许删除，请改为禁用"),
    DefaultRepositoryDeleteDenied => (40002, 400, "默认仓库由系统自动维护，不允许删除，请改为禁用"),
    DeploymentDirectUploadDisabled => (40002, 400, "当前部署模式禁止直接上传"),
    DeploymentModeInvalid => (40003, 400, "部署模式取值不合法"),
    DeploymentOnlineRustupDisabled => (40002, 400, "当前部署模式禁止在线 rustup 同步"),
    DeploymentProxyFetchDisabled => (40002, 400, "当前部署模式禁止缺失缓存主动回源"),
    ExportCapacityBusy => (40902, 409, "当前已有重型导出任务执行，请稍后重试"),
    ExportCapacityInsufficient => (40903, 409, "导出目录容量或磁盘空间不足"),
    HttpMethodNotAllowed => (40501, 405, "请求方法不支持"),
    HttpRangeNotSatisfiable => (41601, 416, "请求的文件 Range 无法满足"),
    InternalError => (50001, 500, "未预期服务端错误"),
    JobJsonInvalid => (50002, 500, "任务参数无法序列化"),
    JobNotFound => (40402, 404, "任务不存在"),
    LocalScanAlreadyRunning => (40901, 409, "已有本地扫描任务正在执行，请等待完成或租约到期后重试"),
    LocalScanArchiveTargetExhausted => (50004, 500, "归档目标名称已耗尽"),
    LocalScanCrateMetadataInvalid => (42202, 422, "本地扫描发现的 crate 元数据无效"),
    LocalScanInterrupted => (50005, 500, "本地扫描被中断"),
    LocalScanJobJsonInvalid => (50002, 500, "本地扫描结果无法序列化"),
    LocalScanPathEscape => (40003, 400, "扫描路径不能逃逸根目录"),
    LocalScanStorageRootForbidden => (40002, 400, "重建元数据和对齐存储只能使用服务端配置的正式存储根目录"),
    LocalScanStorageRootInvalid => (40905, 409, "本地扫描存储根目录无效或状态冲突"),
    LocalScanTaskJsonInvalid => (50002, 500, "本地扫描任务 JSON 无法序列化"),
    LocalScanTaskNotFound => (40402, 404, "本地扫描任务不存在"),
    LocalScanTaskRequestInvalid => (40003, 400, "本地扫描任务请求无效"),
    LocalScanTaskTypeInvalid => (40003, 400, "任务不是本地扫描任务"),
    LocalScanTypeInvalid => (40003, 400, "本地扫描类型无效"),
    LocalScanTypeRequired => (40006, 400, "scanType 不能为空"),
    LocalScanWalkFailed => (50005, 500, "本地扫描遍历目录失败"),
    ProxyCacheFileMissing => (40402, 404, "代理缓存文件不存在"),
    ProxyCacheMissingIntranet => (40402, 404, "内网环境缺少所需代理缓存"),
    ProxyFetchInterrupted => (50005, 500, "代理拉取被中断"),
    ProxyHttpCredentialMaskInvalid => (40003, 400, "代理地址中的凭据掩码无法与当前配置匹配，请重新输入凭据"),
    ProxyHttpUrlInvalid => (40003, 400, "HTTP 代理地址无效"),
    ProxyPathEmpty => (40006, 400, "代理路径不能为空"),
    ProxyPathInvalid => (40003, 400, "代理路径不合法"),
    ProxyRepositoryCodeExists => (40901, 409, "代理仓库编码已存在"),
    ProxyRepositoryNotFound => (40402, 404, "代理仓库不存在"),
    ProxyRepositoryProtocolMismatch => (40905, 409, "代理仓库协议与绑定不匹配"),
    ProxyRepositoryUrlMissing => (40004, 400, "代理仓库缺少上游地址"),
    ProxyRepositoryUrlTemplateUnsupported => (40005, 400, "Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板"),
    ProxyTextTooLarge => (50202, 502, "代理上游文本响应超过大小限制"),
    ProxyUpstreamError => (50203, 502, "代理上游请求失败"),
    ProxyUpstreamInvalid => (50201, 502, "代理上游配置或响应无效"),
    ProxyUpstreamMissing => (40004, 400, "代理上游未配置"),
    ProxyUpstreamNotFound => (40402, 404, "上游文件不存在"),
    ProxyUpstreamUrlInvalid => (40003, 400, "代理上游 URL 不合法"),
    ProxyUpstreamUrlMissing => (40004, 400, "镜像地址不能为空"),
    PublicBaseUrlInvalid => (40003, 400, "服务端公共根地址配置无效"),
    RepositoryCodeExists => (40901, 409, "仓库编码已存在"),
    RepositoryCodeImmutable => (40002, 400, "仓库编码不允许修改"),
    RepositoryImportFileEmpty => (40006, 400, "本地仓库导入文件为空"),
    RepositoryKindImmutable => (40002, 400, "仓库类型不允许修改"),
    RepositoryNotFound => (40402, 404, "本地仓库不存在"),
    RepositoryProxyBindingExists => (40901, 409, "代理绑定已存在"),
    RepositoryProxyBindingNotFound => (40402, 404, "代理绑定不存在"),
    RepositoryProxyMemberDuplicated => (40001, 400, "代理聚合成员重复"),
    RepositoryProxyProtocolMismatch => (40003, 400, "代理仓库协议与本地仓库类型不一致"),
    ResourceNotFound => (40402, 404, "请求资源不存在"),
    RustupBundledReleaseCatalogEmpty => (50004, 500, "内置 rustup 发布目录为空"),
    RustupBundledReleaseCatalogInvalid => (50002, 500, "内置 rustup 发布目录无效"),
    RustupBundledReleaseCatalogMissing => (50003, 500, "内置 rustup 发布目录缺失"),
    RustupBundleEmpty => (40006, 400, "rustup 离线包为空"),
    RustupBundleSha256Mismatch => (40003, 400, "rustup 快照导入文件校验失败"),
    RustupBundleSnapshotInvalid => (40003, 400, "rustup 快照导入包缺少版本信息"),
    RustupChannelInvalid => (40003, 400, "rustup channel 名称不合法"),
    RustupChannelManifestInvalid => (50002, 500, "rustup channel manifest 无效"),
    RustupChannelManifestMissing => (40402, 404, "内网 rustup channel manifest 不存在"),
    RustupChannelPointerMissing => (40402, 404, "内网 rustup channel 指针未配置"),
    RustupClientDistServerInvalid => (40003, 400, "rustup 客户端 dist-server 配置无效"),
    RustupExportArtifactNotFound => (40402, 404, "rustup 导出产物不存在"),
    RustupExportBlobsEmpty => (40006, 400, "当前存储根目录没有可导出的 rustup 实体文件，请检查 rust-rsp.storage.root 是否指向真实数据目录，或先完成 rustup 文件下载后再导出"),
    RustupExportChannelPointersEmpty => (40006, 400, "rustup 导出内容缺少 channel 指针"),
    RustupExportChannelSnapshotNotFound => (40004, 400, "当前 channel 指针指向的快照不存在"),
    RustupExportDownloadFailed => (50005, 500, "rustup 导出文件下载失败"),
    RustupExportFileNameInvalid => (40003, 400, "rustup 导出产物文件名不合法"),
    RustupExportFileNotFound => (40402, 404, "rustup 导出文件不存在"),
    RustupExportJsonInvalid => (50002, 500, "rustup 导出任务 JSON 序列化失败"),
    RustupExportModeInvalid => (40003, 400, "rustup 导出范围不合法"),
    RustupExportRequestInvalid => (50002, 500, "rustup 导出任务请求无法解析"),
    RustupExportResultInvalid => (50002, 500, "rustup 导出结果无效"),
    RustupExportSnapshotsEmpty => (40006, 400, "rustup 导出未选择快照"),
    RustupExportTaskNotFound => (40402, 404, "rustup 导出任务不存在"),
    RustupExportTaskNotReady => (40901, 409, "rustup 导出任务尚未完成"),
    RustupExportTaskTypeInvalid => (40003, 400, "任务不是 rustup 导出任务"),
    RustupExportVersionsEmpty => (40006, 400, "rustup 导出未选择版本"),
    RustupExportVersionInvalid => (40003, 400, "Rust 版本只能包含字母、数字、点、下划线、加号和连字符"),
    RustupExportVersionNotFound => (40004, 400, "rustup 导出版本不存在"),
    RustupExportVersionChainInvalid => (40003, 400, "rustup 版本链选择不合法"),
    RustupExportVolumeSizeInvalid => (40003, 400, "rustup 导出分卷大小无效"),
    RustupExportVolumeSizeTooSmall => (40006, 400, "单卷大小不能小于 64MiB"),
    RustupHostTripleInvalid => (40003, 400, "rustup host triple 无效"),
    RustupManifestFetchFailed => (50005, 500, "rustup manifest 拉取失败"),
    RustupManifestInvalid => (40003, 400, "rustup manifest 解析失败"),
    RustupManifestPackageMissing => (40004, 400, "rustup manifest 缺少 pkg 表"),
    RustupManifestUrlInvalid => (40003, 400, "rustup manifest 中的文件 URL 无效"),
    RustupProxySelectionModeInvalid => (40003, 400, "rustup 代理选择模式不合法"),
    RustupReleaseCatalogEmpty => (50202, 502, "Rust 官方发布版本目录为空"),
    RustupRepositoryCacheManifestInvalid => (40003, 400, "rustup 仓库缓存文件清单不合法"),
    RustupRepositoryCachePathInvalid => (40003, 400, "rustup 仓库缓存文件路径不属于允许目录"),
    RustupRepositoryCacheSha256Mismatch => (40003, 400, "rustup 仓库缓存文件校验失败"),
    RustupRepositoryCacheSizeMismatch => (40003, 400, "rustup 仓库缓存文件大小不一致"),
    RustupRepositoryChannelPointerInvalid => (40003, 400, "rustup 仓库 channel 指针无效"),
    RustupRepositoryChannelPointerSnapshotMissing => (40004, 400, "channel 指针关联快照缺失"),
    RustupRepositoryCodeInvalid => (40003, 400, "rustup 仓库编码无效"),
    RustupRepositoryReleaseCatalogInvalid => (40003, 400, "rustup 仓库发布目录无效"),
    RustupRepositoryV2BlobCountMismatch => (40003, 400, "rustup 仓库多卷 blob 数量与元数据不一致"),
    RustupRepositoryV2BlobDuplicate => (40001, 400, "rustup v2 包 blob 重复"),
    RustupRepositoryV2BlobMissing => (40004, 400, "rustup v2 包缺少 blob"),
    RustupRepositoryV2BlobSha256Mismatch => (40003, 400, "rustup v2 包 blob SHA-256 校验失败"),
    RustupRepositoryV2BlobSizeMismatch => (40003, 400, "rustup v2 包 blob 大小校验失败"),
    RustupRepositoryV2BlobUndeclared => (40003, 400, "rustup v2 包存在未声明 blob"),
    RustupRepositoryV2CountMismatch => (40003, 400, "rustup v2 包条目计数不一致"),
    RustupRepositoryV2EntryDuplicate => (40001, 400, "rustup v2 包条目重复"),
    RustupRepositoryV2EntryPathInvalid => (40003, 400, "rustup v2 包条目路径无效"),
    RustupRepositoryV2EntryUnexpected => (40003, 400, "rustup v2 包存在未声明条目"),
    RustupRepositoryV2FeatureUnsupported => (40007, 400, "rustup v2 包特性不受支持"),
    RustupRepositoryV2FileInvalid => (40003, 400, "rustup v2 包文件内容无效"),
    RustupRepositoryV2FormatInvalid => (40003, 400, "rustup 仓库 v2 包格式不兼容"),
    RustupRepositoryV2ManifestMissing => (40004, 400, "rustup v2 包缺少 manifest"),
    RustupRepositoryV2ManifestNotFound => (40004, 400, "rustup 仓库多卷 manifest 不存在"),
    RustupRepositoryV2MatrixInvalid => (40003, 400, "rustup v2 包矩阵元数据无效"),
    RustupRepositoryV2MetadataDuplicate => (40001, 400, "rustup v2 包元数据重复"),
    RustupRepositoryV2MetadataMissing => (40004, 400, "rustup v2 包元数据缺失"),
    RustupRepositoryV2MultivolumeFormatInvalid => (40003, 400, "rustup 仓库多卷 manifest 格式不兼容"),
    RustupRepositoryV2MultivolumeInvalid => (40003, 400, "rustup v2 多卷包结构无效"),
    RustupRepositoryV2MultivolumeVolumeCountInvalid => (40003, 400, "rustup 仓库多卷 manifest 卷数量不一致"),
    RustupRepositoryV2RepositoryInvalid => (40003, 400, "rustup 仓库 v2 包当前只允许导入 rustup 仓库"),
    RustupRepositoryV2SnapshotInvalid => (40003, 400, "rustup v2 包快照元数据无效"),
    RustupRepositoryV2VolumesEmpty => (40006, 400, "rustup v2 多卷包未包含分卷"),
    RustupRepositoryV2VolumeCountMismatch => (40003, 400, "rustup 仓库多卷文件数量与 manifest 不一致"),
    RustupRepositoryV2VolumeDuplicate => (40001, 400, "rustup v2 多卷包分卷重复"),
    RustupRepositoryV2VolumeInvalid => (40003, 400, "rustup v2 分卷内容无效"),
    RustupRepositoryV2VolumeMetadataMismatch => (40003, 400, "rustup 仓库多卷包含不一致的元数据"),
    RustupRepositoryV2VolumeMissing => (40004, 400, "rustup v2 多卷包缺少分卷"),
    RustupRepositoryV2VolumeNotFound => (40004, 400, "rustup 仓库多卷文件不存在"),
    RustupRepositoryV2VolumeSha256Mismatch => (40003, 400, "rustup v2 分卷 SHA-256 校验失败"),
    RustupRepositoryV2VolumeSizeMismatch => (40003, 400, "rustup v2 分卷大小校验失败"),
    RustupSelectedFilterRequired => (40006, 400, "selected 模式至少需要 host、target 或组件过滤条件"),
    RustupSnapshotIncomplete => (40901, 409, "rustup 快照文件尚未完整"),
    RustupSnapshotManifestMissing => (40004, 400, "rustup 快照缺少 manifest"),
    RustupSnapshotNotFound => (40402, 404, "rustup 快照不存在"),
    RustupSnapshotNotReady => (40001, 400, "只有同步成功的 rustup 快照可以提升"),
    RustupSyncDownloadFailed => (50203, 502, "rustup 文件下载失败"),
    RustupSyncFilesEmpty => (40006, 400, "没有匹配的 rustup 文件可下载"),
    RustupSyncFileSha256Mismatch => (50201, 502, "rustup 文件 SHA-256 校验失败"),
    RustupSyncFileSizeMismatch => (50201, 502, "rustup 文件大小校验失败"),
    RustupSyncFileStatusInvalid => (40003, 400, "rustup 同步文件状态无效"),
    RustupSyncInterrupted => (50005, 500, "rustup 同步任务被中断"),
    RustupSyncInvalidContentRange => (50201, 502, "rustup 续传响应 Content-Range 无效"),
    RustupSyncJsonInvalid => (50002, 500, "rustup 同步任务 JSON 无效"),
    RustupSyncProxyInvalid => (40003, 400, "rustup 同步代理配置无效"),
    RustupSyncProxyMissing => (40004, 400, "rustup 同步任务缺少可用代理"),
    RustupSyncProxyRequired => (40006, 400, "指定代理模式需要选择至少一个 rustup 代理"),
    RustupSyncTaskDone => (40901, 409, "成功任务不需要继续"),
    RustupSyncTaskNotFound => (40402, 404, "rustup 同步任务不存在"),
    RustupSyncTaskNotDeletable => (40901, 409, "只有已结束的 rustup 同步任务可以删除"),
    RustupSyncTaskNotResumable => (40901, 409, "rustup 同步任务不可恢复"),
    RustupSyncTaskNotRetryable => (40901, 409, "rustup 同步任务不可重试"),
    RustupSyncTaskPhaseInvalid => (40003, 400, "rustup 同步任务阶段无效"),
    RustupSyncTaskRequired => (40907, 409, "rustup 二进制下载必须通过 /api/rustup/sync-tasks 创建后台任务"),
    RustupSyncTaskRunInvalidated => (40905, 409, "rustup 同步任务运行令牌已失效"),
    RustupSyncTaskStatusInvalid => (40003, 400, "rustup 同步任务状态无效"),
    RustupSyncTaskStopped => (40901, 409, "rustup 同步任务已暂停或停止"),
    RustupSyncTaskTerminal => (40901, 409, "rustup 同步任务已处于终态"),
    RustupSyncUpstreamError => (50203, 502, "rustup 同步上游返回错误"),
    RustupSyncUpstreamNotFound => (40402, 404, "rustup 上游文件不存在"),
    RustupUpdateProxyMissing => (40004, 400, "所选 rustup dist 代理没有对应的 update-root 端点，无法同步 rustup-init"),
    RustupUpdateReleaseInvalid => (50201, 502, "rustup update-root 发布目录无效"),
    RustupUpdateSyncFailed => (50005, 500, "rustup update-root 同步失败"),
    RustupUploadIdInvalid => (40003, 400, "多卷上传 ID 不合法"),
    RustupUploadIncomplete => (40901, 409, "rustup 上传尚未完整"),
    RustupUploadManifestInvalid => (40003, 400, "rustup 上传 manifest 无效"),
    RustupUploadNotFound => (40402, 404, "多卷上传会话不存在"),
    RustupUploadVolumeChecksumMismatch => (40003, 400, "卷大小或 SHA-256 校验失败"),
    RustupUploadVolumeInvalid => (40003, 400, "rustup 上传分卷无效"),
    RustupVersionInvalid => (40003, 400, "rustup 版本号无效"),
    RustupVersionManifestInvalid => (50002, 500, "无法生成本地 rustup 版本 manifest"),
    RustupVersionManifestMissing => (40402, 404, "rustup 版本 manifest 不存在"),
    SnapshotInUse => (40901, 409, "快照仍被引用，不能删除"),
    SnapshotNotFound => (40402, 404, "快照不存在"),
    StoragePathEscape => (40003, 400, "存储路径逃逸根目录"),
    StorageSha256Mismatch => (50201, 502, "存储文件 SHA-256 不一致"),
    StorageSizeMismatch => (50201, 502, "存储文件大小不一致"),
    StorageSourceFileInvalid => (40003, 400, "存储源文件不存在或不是普通文件"),
    UploadFileEmpty => (40006, 400, "上传文件为空"),
    UploadFileNameInvalid => (40003, 400, "上传文件名不合法"),
    ValidationFailed => (40008, 400, "请求参数校验失败"),
    ZipEntryPathInvalid => (40003, 400, "zip 包内路径不合法"),
    JobQueueUnavailable => (50301, 503, "任务队列不可用，请稍后重试"),
    ProxyPresetFileInvalid => (50002, 500, "代理镜像预设外部文件不合法"),
    RequestTimeout => (40801, 408, "请求处理超时"),
    CrateLicenseDenied => (42201, 422, "crate 许可证不被允许"),
    WebhookEventInvalid => (40003, 400, "Webhook 事件类型不合法"),
    WebhookNotFound => (40402, 404, "Webhook 订阅不存在"),
    WebhookSecretInvalid => (40003, 400, "Webhook 签名密钥不合法"),
    WebhookUrlExists => (40901, 409, "Webhook 回调地址已存在"),
    WebhookUrlInvalid => (40003, 400, "Webhook 回调地址不合法"),
    CargoPublishConcurrencyLimit => (42901, 429, "Cargo 发布并发数已达上限，请稍后重试"),
    CargoRepositoryVolumeSizeInvalid => (40003, 400, "Cargo 导出分卷大小必须大于 0"),
    CargoRepositoryVolumeSizeTooSmall => (40006, 400, "Cargo 导出分卷大小不能小于 64MiB"),
    CargoRepositoryMultivolumeFormatInvalid => (40003, 400, "Cargo 仓库多卷清单格式不兼容"),
    CargoRepositoryMultivolumeInvalid => (40003, 400, "Cargo 仓库多卷清单无效"),
    CargoRepositoryMultivolumeVolumeMissing => (40004, 400, "Cargo 仓库多卷导入缺少卷文件"),
    CargoRepositoryMultivolumeVolumeMismatch => (40003, 400, "Cargo 仓库多卷文件与清单不一致"),
    RustupExportPresetInvalid => (40003, 400, "rustup 导出预设名称不合法"),
    RustupExportArchiveFormatInvalid => (40003, 400, "rustup 导出压缩格式不合法"),
    RustupExportBlobsFilteredEmpty => (40006, 400, "按所选平台与压缩格式过滤后没有可导出的文件"),
    AdminForbidden => (40301, 403, "当前账号权限不足"),
    SystemLogFileNotFound => (40402, 404, "日志文件不存在"),
    SystemLogReadFailed => (50005, 500, "读取日志文件失败"),
    AdminUserNotFound => (40402, 404, "管理端用户不存在"),
    AdminUserExists => (40901, 409, "管理端用户名已存在"),
    AdminRoleNotFound => (40402, 404, "管理端角色不存在"),
    AdminRoleExists => (40901, 409, "管理端角色编码已存在"),
    AdminRoleBuiltin => (40002, 400, "内置角色不可删除或修改编码"),
    AdminRoleInUse => (40901, 409, "角色仍被管理端用户引用"),
    AdminPermissionInvalid => (40003, 400, "权限编码不合法"),
    ImportCapacityInsufficient => (40904, 409, "导入目标磁盘可用空间不足"),
    CargoCrateImportTaskNotFound => (40402, 404, "Cargo 散装 crate 导入任务不存在"),
    CargoCrateImportTaskNotReady => (40901, 409, "Cargo 散装 crate 导入任务尚未完成"),
    CargoCrateImportTaskTypeInvalid => (40003, 400, "任务不是 Cargo 散装 crate 导入任务"),
    CargoBundlePackTaskNotFound => (40402, 404, "Cargo 仓库包打包任务不存在"),
    CargoBundlePackTaskNotReady => (40901, 409, "Cargo 仓库包打包任务尚未完成"),
    CargoBundlePackTaskTypeInvalid => (40003, 400, "任务不是 Cargo 仓库包打包任务"),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 文档中的数值错误码目录原文，测试据此逐行核对，防止代码与文档漂移。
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

    /// 解析文档表格的一行，返回 (数值码, HTTP 短语, 默认消息)。
    /// 约定表格前四列为：数值码 | HTTP | 默认消息 | 合并的旧错误码。
    fn parse_row(line: &str) -> Option<(u16, &str, &str)> {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 5 {
            return None;
        }
        let number: u16 = cells[1].parse().ok()?;
        Some((number, cells[2], cells[3]))
    }

    /// 全部变体的数值码去重后正好等于稳定错误码集合。
    fn unique_codes() -> Vec<u16> {
        let mut codes: Vec<u16> = ErrorCode::ALL.iter().map(|c| c.as_code()).collect();
        codes.sort_unstable();
        codes.dedup();
        codes
    }

    /// 数值码前三位等于默认 HTTP 状态。
    fn numeric_status(code: u16) -> u16 {
        code / 100
    }

    #[test]
    fn catalog_has_35_codes() {
        assert_eq!(unique_codes().len(), 35);
    }

    #[test]
    fn codes_are_unique_and_status_consistent() {
        let mut codes = Vec::new();
        for code in ErrorCode::ALL {
            codes.push(code.as_code());
            assert_eq!(
                numeric_status(code.as_code()),
                code.status(),
                "{code:?} 的数值码前三位与 HTTP 状态不一致"
            );
        }
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 35);
    }

    #[test]
    fn statuses_are_valid_http_codes() {
        for code in ErrorCode::ALL {
            let status = code.status();
            assert!((400..=599).contains(&status), "{:?} -> {}", code, status);
        }
    }

    #[test]
    fn catalog_matches_documentation() {
        let documented: Vec<(u16, &str, &str)> =
            CATALOG_DOC.lines().filter_map(parse_row).collect();
        let codes = unique_codes();
        assert_eq!(
            documented.len(),
            codes.len(),
            "docs/protocols/errors.md 的数值码行数与稳定错误码集合不一致"
        );
        for (offset, (number, phrase, message)) in documented.into_iter().enumerate() {
            assert_eq!(
                number,
                codes[offset],
                "文档第 {} 行数值码与代码不一致",
                offset + 1
            );
            assert_eq!(
                Some(numeric_status(number)),
                documented_status(phrase),
                "数值码 {number} 的 HTTP 状态与文档不一致"
            );
            let code = ErrorCode::ALL
                .iter()
                .find(|c| c.as_code() == number)
                .unwrap_or(&ErrorCode::InternalError);
            assert_eq!(
                code.default_message(),
                message,
                "数值码 {number} 的默认消息与文档不一致"
            );
        }
    }
}
