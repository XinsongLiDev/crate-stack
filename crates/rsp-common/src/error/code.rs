//! 稳定错误码目录。
//!
//! 由 docs/protocols/errors.md 机械生成，共 285 条；错误码名称与默认 HTTP 状态
//! 必须与 Java 版逐条一致，发布后不可重命名或复用。新增错误码时先改文档再同步本文件。

use std::fmt;

/// 业务错误码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// 管理端共享 token 缺失或无效
    AdminUnauthorized,
    /// 制品文件不存在
    ArtifactFileNotFound,
    /// 制品不存在
    ArtifactNotFound,
    /// 制品已存在
    ArtifactDuplicate,
    /// Cargo token 无效或用户已禁用
    CargoAuthInvalid,
    /// Cargo 写操作缺少认证信息
    CargoAuthRequired,
    /// Cargo 导出产物不存在
    CargoExportArtifactNotFound,
    /// Cargo 导出文件下载失败
    CargoExportDownloadFailed,
    /// Cargo 导出产物文件名不合法
    CargoExportFileNameInvalid,
    /// Cargo 导出文件不存在
    CargoExportFileNotFound,
    /// Cargo 导出任务 JSON 序列化失败
    CargoExportJsonInvalid,
    /// Cargo 导出 registry 数量超限
    CargoExportRegistryLimitExceeded,
    /// Cargo 导出任务请求无法解析
    CargoExportRequestInvalid,
    /// Cargo 导出结果结构无效
    CargoExportResultInvalid,
    /// Cargo 导出来源 code 不合法
    CargoExportSourceInvalid,
    /// Cargo 导出任务不存在
    CargoExportTaskNotFound,
    /// Cargo 导出任务尚未完成
    CargoExportTaskNotReady,
    /// 任务不是 Cargo 导出任务
    CargoExportTaskTypeInvalid,
    /// Cargo sparse index 路径不合法
    CargoIndexPathInvalid,
    /// Cargo index 路径与 crate 名称不匹配
    CargoIndexPathMismatch,
    /// 当前用户无权修改 Cargo owner
    CargoOwnerForbidden,
    /// 不能删除 crate 的最后一个 owner
    CargoOwnerLast,
    /// Cargo owner 请求缺少 users 列表
    CargoOwnerUsersRequired,
    /// crate 文件不能逃逸存储根目录
    CargoRebuildPathEscape,
    /// Cargo registry 编码不合法
    CargoRegistryInvalid,
    /// 没有可导出的 Cargo crate
    CargoRepositoryExportEmpty,
    /// Cargo 导出源文件已损坏
    CargoRepositoryExportFileCorrupted,
    /// Cargo 导出源文件缺失
    CargoRepositoryExportFileMissing,
    /// Cargo 仓库导出来源无效
    CargoRepositoryExportSourceInvalid,
    /// Cargo 仓库打包至少需要一个 .crate 文件
    CargoRepositoryPackEmpty,
    /// Cargo 仓库打包文件不合法
    CargoRepositoryPackFileInvalid,
    /// Cargo 仓库 zip 包格式不兼容
    CargoRepositoryV2FormatInvalid,
    /// ZIP 校验清单格式无效
    CargoRepositoryZipChecksumsInvalid,
    /// ZIP 校验清单与实际文件不一致
    CargoRepositoryZipChecksumsMismatch,
    /// Cargo v2 仓库 zip 必须把 checksums.sha256 放在第二个条目
    CargoRepositoryZipChecksumsRequired,
    /// ZIP 压缩格式或文件头无效
    CargoRepositoryZipCompressionInvalid,
    /// ZIP 包含重复条目
    CargoRepositoryZipDuplicateEntry,
    /// Cargo 仓库 zip 包不能为空
    CargoRepositoryZipEmpty,
    /// ZIP 首条目必须为 manifest.json
    CargoRepositoryZipManifestFirstRequired,
    /// ZIP manifest.json 无效
    CargoRepositoryZipManifestInvalid,
    /// Cargo 仓库 zip manifest.json 超过允许的大小
    CargoRepositoryZipManifestTooLarge,
    /// ZIP manifest 与文件元数据不一致
    CargoRepositoryZipMetadataMismatch,
    /// ZIP 缺少 manifest 声明的条目
    CargoRepositoryZipMissingEntry,
    /// Cargo 仓库 zip 包内 crate 校验失败
    CargoRepositoryZipSha256Mismatch,
    /// Cargo 仓库 zip 包内 crate 大小不一致
    CargoRepositoryZipSizeMismatch,
    /// ZIP 包含 manifest 未声明的条目
    CargoRepositoryZipUnexpectedEntry,
    /// Cargo 请求参数或 JSON 结构不合法
    CargoRequestInvalid,
    /// Cargo 请求缺少必填参数
    CargoRequestParameterMissing,
    /// Cargo 用户名已存在
    CargoUserExists,
    /// Cargo 用户不存在
    CargoUserNotFound,
    /// 分片数量超出系统限制
    ChunkCountInvalid,
    /// 分片文件不能为空
    ChunkFileEmpty,
    /// 分片索引不合法
    ChunkIndexInvalid,
    /// 分片大小不合法
    ChunkSizeInvalid,
    /// 分片上传已完成
    ChunkUploadCompleted,
    /// 文件名不能为空
    ChunkUploadFilenameMissing,
    /// 分片上传 ID 不合法
    ChunkUploadIdInvalid,
    /// 分片未全部上传
    ChunkUploadIncomplete,
    /// 分片上传会话不存在
    ChunkUploadNotFound,
    /// Cargo registry 编码只能包含字母、数字、下划线和连字符
    ChunkUploadRegistryInvalid,
    /// 仓库级离线包仓库类型不支持
    ChunkUploadRepositoryKindInvalid,
    /// 仓库级离线包必须指定仓库类型
    ChunkUploadRepositoryKindMissing,
    /// 分片上传会话参数冲突
    ChunkUploadSessionConflict,
    /// 文件 SHA-256 不合法
    ChunkUploadSha256Invalid,
    /// 合并文件 SHA-256 不一致
    ChunkUploadSha256Mismatch,
    /// 文件总大小必须在 1 字节到 256 GiB 之间
    ChunkUploadSizeInvalid,
    /// 合并文件大小不一致
    ChunkUploadSizeMismatch,
    /// 分片上传类型不合法
    ChunkUploadTypeInvalid,
    /// 分片上传类型不能为空
    ChunkUploadTypeMissing,
    /// 枚举 code 或业务编码不合法
    CodeInvalid,
    /// crate 依赖结构不合法
    CrateDependencyInvalid,
    /// Cargo publish 依赖类型不合法
    CrateDependencyKindInvalid,
    /// crate 文件名不合法
    CrateFilenameInvalid,
    /// crate 文件不存在
    CrateFileNotFound,
    /// 只支持上传 .crate 文件
    CrateFileSuffixInvalid,
    /// crate 文件超过大小限制
    CrateFileTooLarge,
    /// Cargo index JSON 无法解析
    CrateIndexJsonInvalid,
    /// crate 在 sparse index 中不存在
    CrateIndexNotFound,
    /// Cargo.toml 解析失败
    CrateManifestInvalid,
    /// crate 包内未找到 Cargo.toml
    CrateManifestNotFound,
    /// Cargo.toml 过大
    CrateManifestTooLarge,
    /// crate 元数据 JSON 无法解析
    CrateMetadataJsonInvalid,
    /// publish 元数据与 Cargo.toml 不一致
    CrateMetadataMismatch,
    /// Cargo publish 元数据不能为空
    CrateMetadataMissing,
    /// crate 元数据超过大小限制
    CrateMetadataTooLarge,
    /// crate 名称不合法
    CrateNameInvalid,
    /// Cargo.toml 缺少 package.name 或 package.version
    CratePackageInvalid,
    /// Cargo.toml 缺少 package 配置
    CratePackageMissing,
    /// Cargo publish 请求体包含多余内容
    CratePublishBodyTrailing,
    /// Cargo publish 请求体被截断
    CratePublishBodyTruncated,
    /// crate 版本已存在
    CrateVersionExists,
    /// crate 版本号不合法
    CrateVersionInvalid,
    /// crate 版本不存在
    CrateVersionNotFound,
    /// 默认代理绑定由系统自动维护，不允许删除，请改为禁用
    DefaultProxyBindingDeleteDenied,
    /// 默认代理仓库由系统自动维护，不允许删除，请改为禁用
    DefaultProxyRepositoryDeleteDenied,
    /// 默认仓库由系统自动维护，不允许删除，请改为禁用
    DefaultRepositoryDeleteDenied,
    /// 当前部署模式禁止直接上传
    DeploymentDirectUploadDisabled,
    /// 部署模式取值不合法
    DeploymentModeInvalid,
    /// 当前部署模式禁止在线 rustup 同步
    DeploymentOnlineRustupDisabled,
    /// 当前部署模式禁止缺失缓存主动回源
    DeploymentProxyFetchDisabled,
    /// 当前已有重型导出任务执行，请稍后重试
    ExportCapacityBusy,
    /// 导出目录容量或磁盘空间不足
    ExportCapacityInsufficient,
    /// 请求方法不支持
    HttpMethodNotAllowed,
    /// 请求的文件 Range 无法满足
    HttpRangeNotSatisfiable,
    /// 未预期服务端错误
    InternalError,
    /// 任务参数无法序列化
    JobJsonInvalid,
    /// 任务不存在
    JobNotFound,
    /// 任务队列不可用
    JobQueueUnavailable,
    /// 已有本地扫描任务正在执行，请等待完成或租约到期后重试
    LocalScanAlreadyRunning,
    /// 归档目标名称已耗尽
    LocalScanArchiveTargetExhausted,
    /// 本地扫描发现的 crate 元数据无效
    LocalScanCrateMetadataInvalid,
    /// 本地扫描被中断
    LocalScanInterrupted,
    /// 本地扫描结果无法序列化
    LocalScanJobJsonInvalid,
    /// 扫描路径不能逃逸根目录
    LocalScanPathEscape,
    /// 重建元数据和对齐存储只能使用服务端配置的正式存储根目录
    LocalScanStorageRootForbidden,
    /// 本地扫描存储根目录无效或状态冲突
    LocalScanStorageRootInvalid,
    /// 本地扫描任务 JSON 无法序列化
    LocalScanTaskJsonInvalid,
    /// 本地扫描任务不存在
    LocalScanTaskNotFound,
    /// 本地扫描任务请求无效
    LocalScanTaskRequestInvalid,
    /// 任务不是本地扫描任务
    LocalScanTaskTypeInvalid,
    /// 本地扫描类型无效
    LocalScanTypeInvalid,
    /// scanType 不能为空
    LocalScanTypeRequired,
    /// 本地扫描遍历目录失败
    LocalScanWalkFailed,
    /// 代理缓存文件不存在
    ProxyCacheFileMissing,
    /// 内网环境缺少所需代理缓存
    ProxyCacheMissingIntranet,
    /// 代理拉取被中断
    ProxyFetchInterrupted,
    /// 代理地址中的凭据掩码无法与当前配置匹配，请重新输入凭据
    ProxyHttpCredentialMaskInvalid,
    /// HTTP 代理地址无效
    ProxyHttpUrlInvalid,
    /// 代理路径不能为空
    ProxyPathEmpty,
    /// 代理路径不合法
    ProxyPathInvalid,
    /// 代理镜像预设外部文件不合法
    ProxyPresetFileInvalid,
    /// 代理仓库编码已存在
    ProxyRepositoryCodeExists,
    /// 代理仓库不存在
    ProxyRepositoryNotFound,
    /// 代理仓库协议与绑定不匹配
    ProxyRepositoryProtocolMismatch,
    /// 代理仓库缺少上游地址
    ProxyRepositoryUrlMissing,
    /// Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板
    ProxyRepositoryUrlTemplateUnsupported,
    /// 代理上游文本响应超过大小限制
    ProxyTextTooLarge,
    /// 代理上游请求失败
    ProxyUpstreamError,
    /// 代理上游配置或响应无效
    ProxyUpstreamInvalid,
    /// 代理上游未配置
    ProxyUpstreamMissing,
    /// 上游文件不存在
    ProxyUpstreamNotFound,
    /// 代理上游 URL 不合法
    ProxyUpstreamUrlInvalid,
    /// 镜像地址不能为空
    ProxyUpstreamUrlMissing,
    /// 服务端公共根地址配置无效
    PublicBaseUrlInvalid,
    /// 仓库编码已存在
    RepositoryCodeExists,
    /// 仓库编码不允许修改
    RepositoryCodeImmutable,
    /// 本地仓库导入文件为空
    RepositoryImportFileEmpty,
    /// 仓库类型不允许修改
    RepositoryKindImmutable,
    /// 本地仓库不存在
    RepositoryNotFound,
    /// 代理绑定已存在
    RepositoryProxyBindingExists,
    /// 代理绑定不存在
    RepositoryProxyBindingNotFound,
    /// 代理聚合成员重复
    RepositoryProxyMemberDuplicated,
    /// 代理仓库协议与本地仓库类型不一致
    RepositoryProxyProtocolMismatch,
    /// 请求处理超时
    RequestTimeout,
    /// 请求资源不存在
    ResourceNotFound,
    /// 内置 rustup 发布目录为空
    RustupBundledReleaseCatalogEmpty,
    /// 内置 rustup 发布目录无效
    RustupBundledReleaseCatalogInvalid,
    /// 内置 rustup 发布目录缺失
    RustupBundledReleaseCatalogMissing,
    /// rustup 离线包为空
    RustupBundleEmpty,
    /// rustup 快照导入文件校验失败
    RustupBundleSha256Mismatch,
    /// rustup 快照导入包缺少版本信息
    RustupBundleSnapshotInvalid,
    /// rustup channel 名称不合法
    RustupChannelInvalid,
    /// rustup channel manifest 无效
    RustupChannelManifestInvalid,
    /// 内网 rustup channel manifest 不存在
    RustupChannelManifestMissing,
    /// 内网 rustup channel 指针未配置
    RustupChannelPointerMissing,
    /// rustup 客户端 dist-server 配置无效
    RustupClientDistServerInvalid,
    /// rustup 导出产物不存在
    RustupExportArtifactNotFound,
    /// 当前存储根目录没有可导出的 rustup 实体文件，请检查 rust-rsp.storage.root 是否指向真实数据目录，或先完成 rustup 文件下载后再导出
    RustupExportBlobsEmpty,
    /// rustup 导出内容缺少 channel 指针
    RustupExportChannelPointersEmpty,
    /// 当前 channel 指针指向的快照不存在
    RustupExportChannelSnapshotNotFound,
    /// rustup 导出文件下载失败
    RustupExportDownloadFailed,
    /// rustup 导出产物文件名不合法
    RustupExportFileNameInvalid,
    /// rustup 导出文件不存在
    RustupExportFileNotFound,
    /// rustup 导出任务 JSON 序列化失败
    RustupExportJsonInvalid,
    /// rustup 导出范围不合法
    RustupExportModeInvalid,
    /// rustup 导出任务请求无法解析
    RustupExportRequestInvalid,
    /// rustup 导出结果无效
    RustupExportResultInvalid,
    /// rustup 导出未选择快照
    RustupExportSnapshotsEmpty,
    /// rustup 导出任务不存在
    RustupExportTaskNotFound,
    /// rustup 导出任务尚未完成
    RustupExportTaskNotReady,
    /// 任务不是 rustup 导出任务
    RustupExportTaskTypeInvalid,
    /// rustup 导出未选择版本
    RustupExportVersionsEmpty,
    /// Rust 版本只能包含字母、数字、点、下划线、加号和连字符
    RustupExportVersionInvalid,
    /// rustup 导出版本不存在
    RustupExportVersionNotFound,
    /// rustup 版本链选择不合法
    RustupExportVersionChainInvalid,
    /// rustup 导出分卷大小无效
    RustupExportVolumeSizeInvalid,
    /// 单卷大小不能小于 64MiB
    RustupExportVolumeSizeTooSmall,
    /// rustup host triple 无效
    RustupHostTripleInvalid,
    /// rustup manifest 拉取失败
    RustupManifestFetchFailed,
    /// rustup manifest 解析失败
    RustupManifestInvalid,
    /// rustup manifest 缺少 pkg 表
    RustupManifestPackageMissing,
    /// rustup manifest 中的文件 URL 无效
    RustupManifestUrlInvalid,
    /// rustup 代理选择模式不合法
    RustupProxySelectionModeInvalid,
    /// Rust 官方发布版本目录为空
    RustupReleaseCatalogEmpty,
    /// rustup 仓库缓存文件清单不合法
    RustupRepositoryCacheManifestInvalid,
    /// rustup 仓库缓存文件路径不属于允许目录
    RustupRepositoryCachePathInvalid,
    /// rustup 仓库缓存文件校验失败
    RustupRepositoryCacheSha256Mismatch,
    /// rustup 仓库缓存文件大小不一致
    RustupRepositoryCacheSizeMismatch,
    /// rustup 仓库 channel 指针无效
    RustupRepositoryChannelPointerInvalid,
    /// channel 指针关联快照缺失
    RustupRepositoryChannelPointerSnapshotMissing,
    /// rustup 仓库编码无效
    RustupRepositoryCodeInvalid,
    /// rustup 仓库发布目录无效
    RustupRepositoryReleaseCatalogInvalid,
    /// rustup 仓库多卷 blob 数量与元数据不一致
    RustupRepositoryV2BlobCountMismatch,
    /// rustup v2 包 blob 重复
    RustupRepositoryV2BlobDuplicate,
    /// rustup v2 包缺少 blob
    RustupRepositoryV2BlobMissing,
    /// rustup v2 包 blob SHA-256 校验失败
    RustupRepositoryV2BlobSha256Mismatch,
    /// rustup v2 包 blob 大小校验失败
    RustupRepositoryV2BlobSizeMismatch,
    /// rustup v2 包存在未声明 blob
    RustupRepositoryV2BlobUndeclared,
    /// rustup v2 包条目计数不一致
    RustupRepositoryV2CountMismatch,
    /// rustup v2 包条目重复
    RustupRepositoryV2EntryDuplicate,
    /// rustup v2 包条目路径无效
    RustupRepositoryV2EntryPathInvalid,
    /// rustup v2 包存在未声明条目
    RustupRepositoryV2EntryUnexpected,
    /// rustup v2 包特性不受支持
    RustupRepositoryV2FeatureUnsupported,
    /// rustup v2 包文件内容无效
    RustupRepositoryV2FileInvalid,
    /// rustup 仓库 v2 包格式不兼容
    RustupRepositoryV2FormatInvalid,
    /// rustup v2 包缺少 manifest
    RustupRepositoryV2ManifestMissing,
    /// rustup 仓库多卷 manifest 不存在
    RustupRepositoryV2ManifestNotFound,
    /// rustup v2 包矩阵元数据无效
    RustupRepositoryV2MatrixInvalid,
    /// rustup v2 包元数据重复
    RustupRepositoryV2MetadataDuplicate,
    /// rustup v2 包元数据缺失
    RustupRepositoryV2MetadataMissing,
    /// rustup 仓库多卷 manifest 格式不兼容
    RustupRepositoryV2MultivolumeFormatInvalid,
    /// rustup v2 多卷包结构无效
    RustupRepositoryV2MultivolumeInvalid,
    /// rustup 仓库多卷 manifest 卷数量不一致
    RustupRepositoryV2MultivolumeVolumeCountInvalid,
    /// rustup 仓库 v2 包当前只允许导入 rustup 仓库
    RustupRepositoryV2RepositoryInvalid,
    /// rustup v2 包快照元数据无效
    RustupRepositoryV2SnapshotInvalid,
    /// rustup v2 多卷包未包含分卷
    RustupRepositoryV2VolumesEmpty,
    /// rustup 仓库多卷文件数量与 manifest 不一致
    RustupRepositoryV2VolumeCountMismatch,
    /// rustup v2 多卷包分卷重复
    RustupRepositoryV2VolumeDuplicate,
    /// rustup v2 分卷内容无效
    RustupRepositoryV2VolumeInvalid,
    /// rustup 仓库多卷包含不一致的元数据
    RustupRepositoryV2VolumeMetadataMismatch,
    /// rustup v2 多卷包缺少分卷
    RustupRepositoryV2VolumeMissing,
    /// rustup 仓库多卷文件不存在
    RustupRepositoryV2VolumeNotFound,
    /// rustup v2 分卷 SHA-256 校验失败
    RustupRepositoryV2VolumeSha256Mismatch,
    /// rustup v2 分卷大小校验失败
    RustupRepositoryV2VolumeSizeMismatch,
    /// selected 模式至少需要 host、target 或组件过滤条件
    RustupSelectedFilterRequired,
    /// rustup 快照文件尚未完整
    RustupSnapshotIncomplete,
    /// rustup 快照缺少 manifest
    RustupSnapshotManifestMissing,
    /// rustup 快照不存在
    RustupSnapshotNotFound,
    /// 只有同步成功的 rustup 快照可以提升
    RustupSnapshotNotReady,
    /// rustup 文件下载失败
    RustupSyncDownloadFailed,
    /// 没有匹配的 rustup 文件可下载
    RustupSyncFilesEmpty,
    /// rustup 文件 SHA-256 校验失败
    RustupSyncFileSha256Mismatch,
    /// rustup 文件大小校验失败
    RustupSyncFileSizeMismatch,
    /// rustup 同步文件状态无效
    RustupSyncFileStatusInvalid,
    /// rustup 同步任务被中断
    RustupSyncInterrupted,
    /// rustup 续传响应 Content-Range 无效
    RustupSyncInvalidContentRange,
    /// rustup 同步任务 JSON 无效
    RustupSyncJsonInvalid,
    /// rustup 同步代理配置无效
    RustupSyncProxyInvalid,
    /// rustup 同步任务缺少可用代理
    RustupSyncProxyMissing,
    /// 指定代理模式需要选择至少一个 rustup 代理
    RustupSyncProxyRequired,
    /// 成功任务不需要继续
    RustupSyncTaskDone,
    /// rustup 同步任务不存在
    RustupSyncTaskNotFound,
    /// 只有已结束的 rustup 同步任务可以删除
    RustupSyncTaskNotDeletable,
    /// rustup 同步任务不可恢复
    RustupSyncTaskNotResumable,
    /// rustup 同步任务不可重试
    RustupSyncTaskNotRetryable,
    /// rustup 同步任务阶段无效
    RustupSyncTaskPhaseInvalid,
    /// rustup 二进制下载必须通过 /api/rustup/sync-tasks 创建后台任务
    RustupSyncTaskRequired,
    /// rustup 同步任务运行令牌已失效
    RustupSyncTaskRunInvalidated,
    /// rustup 同步任务状态无效
    RustupSyncTaskStatusInvalid,
    /// rustup 同步任务已暂停或停止
    RustupSyncTaskStopped,
    /// rustup 同步任务已处于终态
    RustupSyncTaskTerminal,
    /// rustup 同步上游返回错误
    RustupSyncUpstreamError,
    /// rustup 上游文件不存在
    RustupSyncUpstreamNotFound,
    /// 所选 rustup dist 代理没有对应的 update-root 端点，无法同步 rustup-init
    RustupUpdateProxyMissing,
    /// rustup update-root 发布目录无效
    RustupUpdateReleaseInvalid,
    /// rustup update-root 同步失败
    RustupUpdateSyncFailed,
    /// 多卷上传 ID 不合法
    RustupUploadIdInvalid,
    /// rustup 上传尚未完整
    RustupUploadIncomplete,
    /// rustup 上传 manifest 无效
    RustupUploadManifestInvalid,
    /// 多卷上传会话不存在
    RustupUploadNotFound,
    /// 卷大小或 SHA-256 校验失败
    RustupUploadVolumeChecksumMismatch,
    /// rustup 上传分卷无效
    RustupUploadVolumeInvalid,
    /// rustup 版本号无效
    RustupVersionInvalid,
    /// 无法生成本地 rustup 版本 manifest
    RustupVersionManifestInvalid,
    /// rustup 版本 manifest 不存在
    RustupVersionManifestMissing,
    /// 快照仍被引用，不能删除
    SnapshotInUse,
    /// 快照不存在
    SnapshotNotFound,
    /// 存储路径逃逸根目录
    StoragePathEscape,
    /// 存储文件 SHA-256 不一致
    StorageSha256Mismatch,
    /// 存储文件大小不一致
    StorageSizeMismatch,
    /// 存储源文件不存在或不是普通文件
    StorageSourceFileInvalid,
    /// 上传文件为空
    UploadFileEmpty,
    /// 上传文件名不合法
    UploadFileNameInvalid,
    /// 请求参数校验失败
    ValidationFailed,
    /// zip 包内路径不合法
    ZipEntryPathInvalid,
}

impl ErrorCode {
    /// 全部错误码，顺序与文档一致。
    pub const ALL: &[Self] = &[
        Self::AdminUnauthorized,
        Self::ArtifactFileNotFound,
        Self::ArtifactNotFound,
        Self::ArtifactDuplicate,
        Self::CargoAuthInvalid,
        Self::CargoAuthRequired,
        Self::CargoExportArtifactNotFound,
        Self::CargoExportDownloadFailed,
        Self::CargoExportFileNameInvalid,
        Self::CargoExportFileNotFound,
        Self::CargoExportJsonInvalid,
        Self::CargoExportRegistryLimitExceeded,
        Self::CargoExportRequestInvalid,
        Self::CargoExportResultInvalid,
        Self::CargoExportSourceInvalid,
        Self::CargoExportTaskNotFound,
        Self::CargoExportTaskNotReady,
        Self::CargoExportTaskTypeInvalid,
        Self::CargoIndexPathInvalid,
        Self::CargoIndexPathMismatch,
        Self::CargoOwnerForbidden,
        Self::CargoOwnerLast,
        Self::CargoOwnerUsersRequired,
        Self::CargoRebuildPathEscape,
        Self::CargoRegistryInvalid,
        Self::CargoRepositoryExportEmpty,
        Self::CargoRepositoryExportFileCorrupted,
        Self::CargoRepositoryExportFileMissing,
        Self::CargoRepositoryExportSourceInvalid,
        Self::CargoRepositoryPackEmpty,
        Self::CargoRepositoryPackFileInvalid,
        Self::CargoRepositoryV2FormatInvalid,
        Self::CargoRepositoryZipChecksumsInvalid,
        Self::CargoRepositoryZipChecksumsMismatch,
        Self::CargoRepositoryZipChecksumsRequired,
        Self::CargoRepositoryZipCompressionInvalid,
        Self::CargoRepositoryZipDuplicateEntry,
        Self::CargoRepositoryZipEmpty,
        Self::CargoRepositoryZipManifestFirstRequired,
        Self::CargoRepositoryZipManifestInvalid,
        Self::CargoRepositoryZipManifestTooLarge,
        Self::CargoRepositoryZipMetadataMismatch,
        Self::CargoRepositoryZipMissingEntry,
        Self::CargoRepositoryZipSha256Mismatch,
        Self::CargoRepositoryZipSizeMismatch,
        Self::CargoRepositoryZipUnexpectedEntry,
        Self::CargoRequestInvalid,
        Self::CargoRequestParameterMissing,
        Self::CargoUserExists,
        Self::CargoUserNotFound,
        Self::ChunkCountInvalid,
        Self::ChunkFileEmpty,
        Self::ChunkIndexInvalid,
        Self::ChunkSizeInvalid,
        Self::ChunkUploadCompleted,
        Self::ChunkUploadFilenameMissing,
        Self::ChunkUploadIdInvalid,
        Self::ChunkUploadIncomplete,
        Self::ChunkUploadNotFound,
        Self::ChunkUploadRegistryInvalid,
        Self::ChunkUploadRepositoryKindInvalid,
        Self::ChunkUploadRepositoryKindMissing,
        Self::ChunkUploadSessionConflict,
        Self::ChunkUploadSha256Invalid,
        Self::ChunkUploadSha256Mismatch,
        Self::ChunkUploadSizeInvalid,
        Self::ChunkUploadSizeMismatch,
        Self::ChunkUploadTypeInvalid,
        Self::ChunkUploadTypeMissing,
        Self::CodeInvalid,
        Self::CrateDependencyInvalid,
        Self::CrateDependencyKindInvalid,
        Self::CrateFilenameInvalid,
        Self::CrateFileNotFound,
        Self::CrateFileSuffixInvalid,
        Self::CrateFileTooLarge,
        Self::CrateIndexJsonInvalid,
        Self::CrateIndexNotFound,
        Self::CrateManifestInvalid,
        Self::CrateManifestNotFound,
        Self::CrateManifestTooLarge,
        Self::CrateMetadataJsonInvalid,
        Self::CrateMetadataMismatch,
        Self::CrateMetadataMissing,
        Self::CrateMetadataTooLarge,
        Self::CrateNameInvalid,
        Self::CratePackageInvalid,
        Self::CratePackageMissing,
        Self::CratePublishBodyTrailing,
        Self::CratePublishBodyTruncated,
        Self::CrateVersionExists,
        Self::CrateVersionInvalid,
        Self::CrateVersionNotFound,
        Self::DefaultProxyBindingDeleteDenied,
        Self::DefaultProxyRepositoryDeleteDenied,
        Self::DefaultRepositoryDeleteDenied,
        Self::DeploymentDirectUploadDisabled,
        Self::DeploymentModeInvalid,
        Self::DeploymentOnlineRustupDisabled,
        Self::DeploymentProxyFetchDisabled,
        Self::ExportCapacityBusy,
        Self::ExportCapacityInsufficient,
        Self::HttpMethodNotAllowed,
        Self::HttpRangeNotSatisfiable,
        Self::InternalError,
        Self::JobJsonInvalid,
        Self::JobNotFound,
        Self::JobQueueUnavailable,
        Self::LocalScanAlreadyRunning,
        Self::LocalScanArchiveTargetExhausted,
        Self::LocalScanCrateMetadataInvalid,
        Self::LocalScanInterrupted,
        Self::LocalScanJobJsonInvalid,
        Self::LocalScanPathEscape,
        Self::LocalScanStorageRootForbidden,
        Self::LocalScanStorageRootInvalid,
        Self::LocalScanTaskJsonInvalid,
        Self::LocalScanTaskNotFound,
        Self::LocalScanTaskRequestInvalid,
        Self::LocalScanTaskTypeInvalid,
        Self::LocalScanTypeInvalid,
        Self::LocalScanTypeRequired,
        Self::LocalScanWalkFailed,
        Self::ProxyCacheFileMissing,
        Self::ProxyCacheMissingIntranet,
        Self::ProxyFetchInterrupted,
        Self::ProxyHttpCredentialMaskInvalid,
        Self::ProxyHttpUrlInvalid,
        Self::ProxyPathEmpty,
        Self::ProxyPathInvalid,
        Self::ProxyPresetFileInvalid,
        Self::ProxyRepositoryCodeExists,
        Self::ProxyRepositoryNotFound,
        Self::ProxyRepositoryProtocolMismatch,
        Self::ProxyRepositoryUrlMissing,
        Self::ProxyRepositoryUrlTemplateUnsupported,
        Self::ProxyTextTooLarge,
        Self::ProxyUpstreamError,
        Self::ProxyUpstreamInvalid,
        Self::ProxyUpstreamMissing,
        Self::ProxyUpstreamNotFound,
        Self::ProxyUpstreamUrlInvalid,
        Self::ProxyUpstreamUrlMissing,
        Self::PublicBaseUrlInvalid,
        Self::RepositoryCodeExists,
        Self::RepositoryCodeImmutable,
        Self::RepositoryImportFileEmpty,
        Self::RepositoryKindImmutable,
        Self::RepositoryNotFound,
        Self::RepositoryProxyBindingExists,
        Self::RepositoryProxyBindingNotFound,
        Self::RepositoryProxyMemberDuplicated,
        Self::RepositoryProxyProtocolMismatch,
        Self::ResourceNotFound,
        Self::RustupBundledReleaseCatalogEmpty,
        Self::RustupBundledReleaseCatalogInvalid,
        Self::RustupBundledReleaseCatalogMissing,
        Self::RustupBundleEmpty,
        Self::RustupBundleSha256Mismatch,
        Self::RustupBundleSnapshotInvalid,
        Self::RustupChannelInvalid,
        Self::RustupChannelManifestInvalid,
        Self::RustupChannelManifestMissing,
        Self::RustupChannelPointerMissing,
        Self::RustupClientDistServerInvalid,
        Self::RustupExportArtifactNotFound,
        Self::RustupExportBlobsEmpty,
        Self::RustupExportChannelPointersEmpty,
        Self::RustupExportChannelSnapshotNotFound,
        Self::RustupExportDownloadFailed,
        Self::RustupExportFileNameInvalid,
        Self::RustupExportFileNotFound,
        Self::RustupExportJsonInvalid,
        Self::RustupExportModeInvalid,
        Self::RustupExportRequestInvalid,
        Self::RustupExportResultInvalid,
        Self::RustupExportSnapshotsEmpty,
        Self::RustupExportTaskNotFound,
        Self::RustupExportTaskNotReady,
        Self::RustupExportTaskTypeInvalid,
        Self::RustupExportVersionsEmpty,
        Self::RustupExportVersionInvalid,
        Self::RustupExportVersionNotFound,
        Self::RustupExportVersionChainInvalid,
        Self::RustupExportVolumeSizeInvalid,
        Self::RustupExportVolumeSizeTooSmall,
        Self::RustupHostTripleInvalid,
        Self::RustupManifestFetchFailed,
        Self::RustupManifestInvalid,
        Self::RustupManifestPackageMissing,
        Self::RustupManifestUrlInvalid,
        Self::RustupProxySelectionModeInvalid,
        Self::RustupReleaseCatalogEmpty,
        Self::RustupRepositoryCacheManifestInvalid,
        Self::RustupRepositoryCachePathInvalid,
        Self::RustupRepositoryCacheSha256Mismatch,
        Self::RustupRepositoryCacheSizeMismatch,
        Self::RustupRepositoryChannelPointerInvalid,
        Self::RustupRepositoryChannelPointerSnapshotMissing,
        Self::RustupRepositoryCodeInvalid,
        Self::RustupRepositoryReleaseCatalogInvalid,
        Self::RustupRepositoryV2BlobCountMismatch,
        Self::RustupRepositoryV2BlobDuplicate,
        Self::RustupRepositoryV2BlobMissing,
        Self::RustupRepositoryV2BlobSha256Mismatch,
        Self::RustupRepositoryV2BlobSizeMismatch,
        Self::RustupRepositoryV2BlobUndeclared,
        Self::RustupRepositoryV2CountMismatch,
        Self::RustupRepositoryV2EntryDuplicate,
        Self::RustupRepositoryV2EntryPathInvalid,
        Self::RustupRepositoryV2EntryUnexpected,
        Self::RustupRepositoryV2FeatureUnsupported,
        Self::RustupRepositoryV2FileInvalid,
        Self::RustupRepositoryV2FormatInvalid,
        Self::RustupRepositoryV2ManifestMissing,
        Self::RustupRepositoryV2ManifestNotFound,
        Self::RustupRepositoryV2MatrixInvalid,
        Self::RustupRepositoryV2MetadataDuplicate,
        Self::RustupRepositoryV2MetadataMissing,
        Self::RustupRepositoryV2MultivolumeFormatInvalid,
        Self::RustupRepositoryV2MultivolumeInvalid,
        Self::RustupRepositoryV2MultivolumeVolumeCountInvalid,
        Self::RustupRepositoryV2RepositoryInvalid,
        Self::RustupRepositoryV2SnapshotInvalid,
        Self::RustupRepositoryV2VolumesEmpty,
        Self::RustupRepositoryV2VolumeCountMismatch,
        Self::RustupRepositoryV2VolumeDuplicate,
        Self::RustupRepositoryV2VolumeInvalid,
        Self::RustupRepositoryV2VolumeMetadataMismatch,
        Self::RustupRepositoryV2VolumeMissing,
        Self::RustupRepositoryV2VolumeNotFound,
        Self::RustupRepositoryV2VolumeSha256Mismatch,
        Self::RustupRepositoryV2VolumeSizeMismatch,
        Self::RustupSelectedFilterRequired,
        Self::RustupSnapshotIncomplete,
        Self::RustupSnapshotManifestMissing,
        Self::RustupSnapshotNotFound,
        Self::RustupSnapshotNotReady,
        Self::RustupSyncDownloadFailed,
        Self::RustupSyncFilesEmpty,
        Self::RustupSyncFileSha256Mismatch,
        Self::RustupSyncFileSizeMismatch,
        Self::RustupSyncFileStatusInvalid,
        Self::RustupSyncInterrupted,
        Self::RustupSyncInvalidContentRange,
        Self::RustupSyncJsonInvalid,
        Self::RustupSyncProxyInvalid,
        Self::RustupSyncProxyMissing,
        Self::RustupSyncProxyRequired,
        Self::RustupSyncTaskDone,
        Self::RustupSyncTaskNotFound,
        Self::RustupSyncTaskNotDeletable,
        Self::RustupSyncTaskNotResumable,
        Self::RustupSyncTaskNotRetryable,
        Self::RustupSyncTaskPhaseInvalid,
        Self::RustupSyncTaskRequired,
        Self::RustupSyncTaskRunInvalidated,
        Self::RustupSyncTaskStatusInvalid,
        Self::RustupSyncTaskStopped,
        Self::RustupSyncTaskTerminal,
        Self::RustupSyncUpstreamError,
        Self::RustupSyncUpstreamNotFound,
        Self::RustupUpdateProxyMissing,
        Self::RustupUpdateReleaseInvalid,
        Self::RustupUpdateSyncFailed,
        Self::RustupUploadIdInvalid,
        Self::RustupUploadIncomplete,
        Self::RustupUploadManifestInvalid,
        Self::RustupUploadNotFound,
        Self::RustupUploadVolumeChecksumMismatch,
        Self::RustupUploadVolumeInvalid,
        Self::RustupVersionInvalid,
        Self::RustupVersionManifestInvalid,
        Self::RustupVersionManifestMissing,
        Self::SnapshotInUse,
        Self::SnapshotNotFound,
        Self::StoragePathEscape,
        Self::StorageSha256Mismatch,
        Self::StorageSizeMismatch,
        Self::StorageSourceFileInvalid,
        Self::UploadFileEmpty,
        Self::UploadFileNameInvalid,
        Self::ValidationFailed,
        Self::ZipEntryPathInvalid,
        Self::RequestTimeout,
    ];

    /// 协议错误码名称，对应文档第一列。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AdminUnauthorized => "ADMIN_UNAUTHORIZED",
            Self::ArtifactFileNotFound => "ARTIFACT_FILE_NOT_FOUND",
            Self::ArtifactNotFound => "ARTIFACT_NOT_FOUND",
            Self::ArtifactDuplicate => "ARTIFACT_DUPLICATE",
            Self::CargoAuthInvalid => "CARGO_AUTH_INVALID",
            Self::CargoAuthRequired => "CARGO_AUTH_REQUIRED",
            Self::CargoExportArtifactNotFound => "CARGO_EXPORT_ARTIFACT_NOT_FOUND",
            Self::CargoExportDownloadFailed => "CARGO_EXPORT_DOWNLOAD_FAILED",
            Self::CargoExportFileNameInvalid => "CARGO_EXPORT_FILE_NAME_INVALID",
            Self::CargoExportFileNotFound => "CARGO_EXPORT_FILE_NOT_FOUND",
            Self::CargoExportJsonInvalid => "CARGO_EXPORT_JSON_INVALID",
            Self::CargoExportRegistryLimitExceeded => "CARGO_EXPORT_REGISTRY_LIMIT_EXCEEDED",
            Self::CargoExportRequestInvalid => "CARGO_EXPORT_REQUEST_INVALID",
            Self::CargoExportResultInvalid => "CARGO_EXPORT_RESULT_INVALID",
            Self::CargoExportSourceInvalid => "CARGO_EXPORT_SOURCE_INVALID",
            Self::CargoExportTaskNotFound => "CARGO_EXPORT_TASK_NOT_FOUND",
            Self::CargoExportTaskNotReady => "CARGO_EXPORT_TASK_NOT_READY",
            Self::CargoExportTaskTypeInvalid => "CARGO_EXPORT_TASK_TYPE_INVALID",
            Self::CargoIndexPathInvalid => "CARGO_INDEX_PATH_INVALID",
            Self::CargoIndexPathMismatch => "CARGO_INDEX_PATH_MISMATCH",
            Self::CargoOwnerForbidden => "CARGO_OWNER_FORBIDDEN",
            Self::CargoOwnerLast => "CARGO_OWNER_LAST",
            Self::CargoOwnerUsersRequired => "CARGO_OWNER_USERS_REQUIRED",
            Self::CargoRebuildPathEscape => "CARGO_REBUILD_PATH_ESCAPE",
            Self::CargoRegistryInvalid => "CARGO_REGISTRY_INVALID",
            Self::CargoRepositoryExportEmpty => "CARGO_REPOSITORY_EXPORT_EMPTY",
            Self::CargoRepositoryExportFileCorrupted => "CARGO_REPOSITORY_EXPORT_FILE_CORRUPTED",
            Self::CargoRepositoryExportFileMissing => "CARGO_REPOSITORY_EXPORT_FILE_MISSING",
            Self::CargoRepositoryExportSourceInvalid => "CARGO_REPOSITORY_EXPORT_SOURCE_INVALID",
            Self::CargoRepositoryPackEmpty => "CARGO_REPOSITORY_PACK_EMPTY",
            Self::CargoRepositoryPackFileInvalid => "CARGO_REPOSITORY_PACK_FILE_INVALID",
            Self::CargoRepositoryV2FormatInvalid => "CARGO_REPOSITORY_V2_FORMAT_INVALID",
            Self::CargoRepositoryZipChecksumsInvalid => "CARGO_REPOSITORY_ZIP_CHECKSUMS_INVALID",
            Self::CargoRepositoryZipChecksumsMismatch => "CARGO_REPOSITORY_ZIP_CHECKSUMS_MISMATCH",
            Self::CargoRepositoryZipChecksumsRequired => "CARGO_REPOSITORY_ZIP_CHECKSUMS_REQUIRED",
            Self::CargoRepositoryZipCompressionInvalid => {
                "CARGO_REPOSITORY_ZIP_COMPRESSION_INVALID"
            }
            Self::CargoRepositoryZipDuplicateEntry => "CARGO_REPOSITORY_ZIP_DUPLICATE_ENTRY",
            Self::CargoRepositoryZipEmpty => "CARGO_REPOSITORY_ZIP_EMPTY",
            Self::CargoRepositoryZipManifestFirstRequired => {
                "CARGO_REPOSITORY_ZIP_MANIFEST_FIRST_REQUIRED"
            }
            Self::CargoRepositoryZipManifestInvalid => "CARGO_REPOSITORY_ZIP_MANIFEST_INVALID",
            Self::CargoRepositoryZipManifestTooLarge => "CARGO_REPOSITORY_ZIP_MANIFEST_TOO_LARGE",
            Self::CargoRepositoryZipMetadataMismatch => "CARGO_REPOSITORY_ZIP_METADATA_MISMATCH",
            Self::CargoRepositoryZipMissingEntry => "CARGO_REPOSITORY_ZIP_MISSING_ENTRY",
            Self::CargoRepositoryZipSha256Mismatch => "CARGO_REPOSITORY_ZIP_SHA256_MISMATCH",
            Self::CargoRepositoryZipSizeMismatch => "CARGO_REPOSITORY_ZIP_SIZE_MISMATCH",
            Self::CargoRepositoryZipUnexpectedEntry => "CARGO_REPOSITORY_ZIP_UNEXPECTED_ENTRY",
            Self::CargoRequestInvalid => "CARGO_REQUEST_INVALID",
            Self::CargoRequestParameterMissing => "CARGO_REQUEST_PARAMETER_MISSING",
            Self::CargoUserExists => "CARGO_USER_EXISTS",
            Self::CargoUserNotFound => "CARGO_USER_NOT_FOUND",
            Self::ChunkCountInvalid => "CHUNK_COUNT_INVALID",
            Self::ChunkFileEmpty => "CHUNK_FILE_EMPTY",
            Self::ChunkIndexInvalid => "CHUNK_INDEX_INVALID",
            Self::ChunkSizeInvalid => "CHUNK_SIZE_INVALID",
            Self::ChunkUploadCompleted => "CHUNK_UPLOAD_COMPLETED",
            Self::ChunkUploadFilenameMissing => "CHUNK_UPLOAD_FILENAME_MISSING",
            Self::ChunkUploadIdInvalid => "CHUNK_UPLOAD_ID_INVALID",
            Self::ChunkUploadIncomplete => "CHUNK_UPLOAD_INCOMPLETE",
            Self::ChunkUploadNotFound => "CHUNK_UPLOAD_NOT_FOUND",
            Self::ChunkUploadRegistryInvalid => "CHUNK_UPLOAD_REGISTRY_INVALID",
            Self::ChunkUploadRepositoryKindInvalid => "CHUNK_UPLOAD_REPOSITORY_KIND_INVALID",
            Self::ChunkUploadRepositoryKindMissing => "CHUNK_UPLOAD_REPOSITORY_KIND_MISSING",
            Self::ChunkUploadSessionConflict => "CHUNK_UPLOAD_SESSION_CONFLICT",
            Self::ChunkUploadSha256Invalid => "CHUNK_UPLOAD_SHA256_INVALID",
            Self::ChunkUploadSha256Mismatch => "CHUNK_UPLOAD_SHA256_MISMATCH",
            Self::ChunkUploadSizeInvalid => "CHUNK_UPLOAD_SIZE_INVALID",
            Self::ChunkUploadSizeMismatch => "CHUNK_UPLOAD_SIZE_MISMATCH",
            Self::ChunkUploadTypeInvalid => "CHUNK_UPLOAD_TYPE_INVALID",
            Self::ChunkUploadTypeMissing => "CHUNK_UPLOAD_TYPE_MISSING",
            Self::CodeInvalid => "CODE_INVALID",
            Self::CrateDependencyInvalid => "CRATE_DEPENDENCY_INVALID",
            Self::CrateDependencyKindInvalid => "CRATE_DEPENDENCY_KIND_INVALID",
            Self::CrateFilenameInvalid => "CRATE_FILENAME_INVALID",
            Self::CrateFileNotFound => "CRATE_FILE_NOT_FOUND",
            Self::CrateFileSuffixInvalid => "CRATE_FILE_SUFFIX_INVALID",
            Self::CrateFileTooLarge => "CRATE_FILE_TOO_LARGE",
            Self::CrateIndexJsonInvalid => "CRATE_INDEX_JSON_INVALID",
            Self::CrateIndexNotFound => "CRATE_INDEX_NOT_FOUND",
            Self::CrateManifestInvalid => "CRATE_MANIFEST_INVALID",
            Self::CrateManifestNotFound => "CRATE_MANIFEST_NOT_FOUND",
            Self::CrateManifestTooLarge => "CRATE_MANIFEST_TOO_LARGE",
            Self::CrateMetadataJsonInvalid => "CRATE_METADATA_JSON_INVALID",
            Self::CrateMetadataMismatch => "CRATE_METADATA_MISMATCH",
            Self::CrateMetadataMissing => "CRATE_METADATA_MISSING",
            Self::CrateMetadataTooLarge => "CRATE_METADATA_TOO_LARGE",
            Self::CrateNameInvalid => "CRATE_NAME_INVALID",
            Self::CratePackageInvalid => "CRATE_PACKAGE_INVALID",
            Self::CratePackageMissing => "CRATE_PACKAGE_MISSING",
            Self::CratePublishBodyTrailing => "CRATE_PUBLISH_BODY_TRAILING",
            Self::CratePublishBodyTruncated => "CRATE_PUBLISH_BODY_TRUNCATED",
            Self::CrateVersionExists => "CRATE_VERSION_EXISTS",
            Self::CrateVersionInvalid => "CRATE_VERSION_INVALID",
            Self::CrateVersionNotFound => "CRATE_VERSION_NOT_FOUND",
            Self::DefaultProxyBindingDeleteDenied => "DEFAULT_PROXY_BINDING_DELETE_DENIED",
            Self::DefaultProxyRepositoryDeleteDenied => "DEFAULT_PROXY_REPOSITORY_DELETE_DENIED",
            Self::DefaultRepositoryDeleteDenied => "DEFAULT_REPOSITORY_DELETE_DENIED",
            Self::DeploymentDirectUploadDisabled => "DEPLOYMENT_DIRECT_UPLOAD_DISABLED",
            Self::DeploymentModeInvalid => "DEPLOYMENT_MODE_INVALID",
            Self::DeploymentOnlineRustupDisabled => "DEPLOYMENT_ONLINE_RUSTUP_DISABLED",
            Self::DeploymentProxyFetchDisabled => "DEPLOYMENT_PROXY_FETCH_DISABLED",
            Self::ExportCapacityBusy => "EXPORT_CAPACITY_BUSY",
            Self::ExportCapacityInsufficient => "EXPORT_CAPACITY_INSUFFICIENT",
            Self::HttpMethodNotAllowed => "HTTP_METHOD_NOT_ALLOWED",
            Self::HttpRangeNotSatisfiable => "HTTP_RANGE_NOT_SATISFIABLE",
            Self::InternalError => "INTERNAL_ERROR",
            Self::JobJsonInvalid => "JOB_JSON_INVALID",
            Self::JobNotFound => "JOB_NOT_FOUND",
            Self::JobQueueUnavailable => "JOB_QUEUE_UNAVAILABLE",
            Self::LocalScanAlreadyRunning => "LOCAL_SCAN_ALREADY_RUNNING",
            Self::LocalScanArchiveTargetExhausted => "LOCAL_SCAN_ARCHIVE_TARGET_EXHAUSTED",
            Self::LocalScanCrateMetadataInvalid => "LOCAL_SCAN_CRATE_METADATA_INVALID",
            Self::LocalScanInterrupted => "LOCAL_SCAN_INTERRUPTED",
            Self::LocalScanJobJsonInvalid => "LOCAL_SCAN_JOB_JSON_INVALID",
            Self::LocalScanPathEscape => "LOCAL_SCAN_PATH_ESCAPE",
            Self::LocalScanStorageRootForbidden => "LOCAL_SCAN_STORAGE_ROOT_FORBIDDEN",
            Self::LocalScanStorageRootInvalid => "LOCAL_SCAN_STORAGE_ROOT_INVALID",
            Self::LocalScanTaskJsonInvalid => "LOCAL_SCAN_TASK_JSON_INVALID",
            Self::LocalScanTaskNotFound => "LOCAL_SCAN_TASK_NOT_FOUND",
            Self::LocalScanTaskRequestInvalid => "LOCAL_SCAN_TASK_REQUEST_INVALID",
            Self::LocalScanTaskTypeInvalid => "LOCAL_SCAN_TASK_TYPE_INVALID",
            Self::LocalScanTypeInvalid => "LOCAL_SCAN_TYPE_INVALID",
            Self::LocalScanTypeRequired => "LOCAL_SCAN_TYPE_REQUIRED",
            Self::LocalScanWalkFailed => "LOCAL_SCAN_WALK_FAILED",
            Self::ProxyCacheFileMissing => "PROXY_CACHE_FILE_MISSING",
            Self::ProxyCacheMissingIntranet => "PROXY_CACHE_MISSING_INTRANET",
            Self::ProxyFetchInterrupted => "PROXY_FETCH_INTERRUPTED",
            Self::ProxyHttpCredentialMaskInvalid => "PROXY_HTTP_CREDENTIAL_MASK_INVALID",
            Self::ProxyHttpUrlInvalid => "PROXY_HTTP_URL_INVALID",
            Self::ProxyPathEmpty => "PROXY_PATH_EMPTY",
            Self::ProxyPathInvalid => "PROXY_PATH_INVALID",
            Self::ProxyPresetFileInvalid => "PROXY_PRESET_FILE_INVALID",
            Self::ProxyRepositoryCodeExists => "PROXY_REPOSITORY_CODE_EXISTS",
            Self::ProxyRepositoryNotFound => "PROXY_REPOSITORY_NOT_FOUND",
            Self::ProxyRepositoryProtocolMismatch => "PROXY_REPOSITORY_PROTOCOL_MISMATCH",
            Self::ProxyRepositoryUrlMissing => "PROXY_REPOSITORY_URL_MISSING",
            Self::ProxyRepositoryUrlTemplateUnsupported => {
                "PROXY_REPOSITORY_URL_TEMPLATE_UNSUPPORTED"
            }
            Self::ProxyTextTooLarge => "PROXY_TEXT_TOO_LARGE",
            Self::ProxyUpstreamError => "PROXY_UPSTREAM_ERROR",
            Self::ProxyUpstreamInvalid => "PROXY_UPSTREAM_INVALID",
            Self::ProxyUpstreamMissing => "PROXY_UPSTREAM_MISSING",
            Self::ProxyUpstreamNotFound => "PROXY_UPSTREAM_NOT_FOUND",
            Self::ProxyUpstreamUrlInvalid => "PROXY_UPSTREAM_URL_INVALID",
            Self::ProxyUpstreamUrlMissing => "PROXY_UPSTREAM_URL_MISSING",
            Self::PublicBaseUrlInvalid => "PUBLIC_BASE_URL_INVALID",
            Self::RepositoryCodeExists => "REPOSITORY_CODE_EXISTS",
            Self::RepositoryCodeImmutable => "REPOSITORY_CODE_IMMUTABLE",
            Self::RepositoryImportFileEmpty => "REPOSITORY_IMPORT_FILE_EMPTY",
            Self::RepositoryKindImmutable => "REPOSITORY_KIND_IMMUTABLE",
            Self::RepositoryNotFound => "REPOSITORY_NOT_FOUND",
            Self::RepositoryProxyBindingExists => "REPOSITORY_PROXY_BINDING_EXISTS",
            Self::RepositoryProxyBindingNotFound => "REPOSITORY_PROXY_BINDING_NOT_FOUND",
            Self::RepositoryProxyMemberDuplicated => "REPOSITORY_PROXY_MEMBER_DUPLICATED",
            Self::RepositoryProxyProtocolMismatch => "REPOSITORY_PROXY_PROTOCOL_MISMATCH",
            Self::ResourceNotFound => "RESOURCE_NOT_FOUND",
            Self::RustupBundledReleaseCatalogEmpty => "RUSTUP_BUNDLED_RELEASE_CATALOG_EMPTY",
            Self::RustupBundledReleaseCatalogInvalid => "RUSTUP_BUNDLED_RELEASE_CATALOG_INVALID",
            Self::RustupBundledReleaseCatalogMissing => "RUSTUP_BUNDLED_RELEASE_CATALOG_MISSING",
            Self::RustupBundleEmpty => "RUSTUP_BUNDLE_EMPTY",
            Self::RustupBundleSha256Mismatch => "RUSTUP_BUNDLE_SHA256_MISMATCH",
            Self::RustupBundleSnapshotInvalid => "RUSTUP_BUNDLE_SNAPSHOT_INVALID",
            Self::RustupChannelInvalid => "RUSTUP_CHANNEL_INVALID",
            Self::RustupChannelManifestInvalid => "RUSTUP_CHANNEL_MANIFEST_INVALID",
            Self::RustupChannelManifestMissing => "RUSTUP_CHANNEL_MANIFEST_MISSING",
            Self::RustupChannelPointerMissing => "RUSTUP_CHANNEL_POINTER_MISSING",
            Self::RustupClientDistServerInvalid => "RUSTUP_CLIENT_DIST_SERVER_INVALID",
            Self::RustupExportArtifactNotFound => "RUSTUP_EXPORT_ARTIFACT_NOT_FOUND",
            Self::RustupExportBlobsEmpty => "RUSTUP_EXPORT_BLOBS_EMPTY",
            Self::RustupExportChannelPointersEmpty => "RUSTUP_EXPORT_CHANNEL_POINTERS_EMPTY",
            Self::RustupExportChannelSnapshotNotFound => "RUSTUP_EXPORT_CHANNEL_SNAPSHOT_NOT_FOUND",
            Self::RustupExportDownloadFailed => "RUSTUP_EXPORT_DOWNLOAD_FAILED",
            Self::RustupExportFileNameInvalid => "RUSTUP_EXPORT_FILE_NAME_INVALID",
            Self::RustupExportFileNotFound => "RUSTUP_EXPORT_FILE_NOT_FOUND",
            Self::RustupExportJsonInvalid => "RUSTUP_EXPORT_JSON_INVALID",
            Self::RustupExportModeInvalid => "RUSTUP_EXPORT_MODE_INVALID",
            Self::RustupExportRequestInvalid => "RUSTUP_EXPORT_REQUEST_INVALID",
            Self::RustupExportResultInvalid => "RUSTUP_EXPORT_RESULT_INVALID",
            Self::RustupExportSnapshotsEmpty => "RUSTUP_EXPORT_SNAPSHOTS_EMPTY",
            Self::RustupExportTaskNotFound => "RUSTUP_EXPORT_TASK_NOT_FOUND",
            Self::RustupExportTaskNotReady => "RUSTUP_EXPORT_TASK_NOT_READY",
            Self::RustupExportTaskTypeInvalid => "RUSTUP_EXPORT_TASK_TYPE_INVALID",
            Self::RustupExportVersionsEmpty => "RUSTUP_EXPORT_VERSIONS_EMPTY",
            Self::RustupExportVersionInvalid => "RUSTUP_EXPORT_VERSION_INVALID",
            Self::RustupExportVersionNotFound => "RUSTUP_EXPORT_VERSION_NOT_FOUND",
            Self::RustupExportVersionChainInvalid => "RUSTUP_EXPORT_VERSION_CHAIN_INVALID",
            Self::RustupExportVolumeSizeInvalid => "RUSTUP_EXPORT_VOLUME_SIZE_INVALID",
            Self::RustupExportVolumeSizeTooSmall => "RUSTUP_EXPORT_VOLUME_SIZE_TOO_SMALL",
            Self::RustupHostTripleInvalid => "RUSTUP_HOST_TRIPLE_INVALID",
            Self::RustupManifestFetchFailed => "RUSTUP_MANIFEST_FETCH_FAILED",
            Self::RustupManifestInvalid => "RUSTUP_MANIFEST_INVALID",
            Self::RustupManifestPackageMissing => "RUSTUP_MANIFEST_PACKAGE_MISSING",
            Self::RustupManifestUrlInvalid => "RUSTUP_MANIFEST_URL_INVALID",
            Self::RustupProxySelectionModeInvalid => "RUSTUP_PROXY_SELECTION_MODE_INVALID",
            Self::RustupReleaseCatalogEmpty => "RUSTUP_RELEASE_CATALOG_EMPTY",
            Self::RustupRepositoryCacheManifestInvalid => {
                "RUSTUP_REPOSITORY_CACHE_MANIFEST_INVALID"
            }
            Self::RustupRepositoryCachePathInvalid => "RUSTUP_REPOSITORY_CACHE_PATH_INVALID",
            Self::RustupRepositoryCacheSha256Mismatch => "RUSTUP_REPOSITORY_CACHE_SHA256_MISMATCH",
            Self::RustupRepositoryCacheSizeMismatch => "RUSTUP_REPOSITORY_CACHE_SIZE_MISMATCH",
            Self::RustupRepositoryChannelPointerInvalid => {
                "RUSTUP_REPOSITORY_CHANNEL_POINTER_INVALID"
            }
            Self::RustupRepositoryChannelPointerSnapshotMissing => {
                "RUSTUP_REPOSITORY_CHANNEL_POINTER_SNAPSHOT_MISSING"
            }
            Self::RustupRepositoryCodeInvalid => "RUSTUP_REPOSITORY_CODE_INVALID",
            Self::RustupRepositoryReleaseCatalogInvalid => {
                "RUSTUP_REPOSITORY_RELEASE_CATALOG_INVALID"
            }
            Self::RustupRepositoryV2BlobCountMismatch => "RUSTUP_REPOSITORY_V2_BLOB_COUNT_MISMATCH",
            Self::RustupRepositoryV2BlobDuplicate => "RUSTUP_REPOSITORY_V2_BLOB_DUPLICATE",
            Self::RustupRepositoryV2BlobMissing => "RUSTUP_REPOSITORY_V2_BLOB_MISSING",
            Self::RustupRepositoryV2BlobSha256Mismatch => {
                "RUSTUP_REPOSITORY_V2_BLOB_SHA256_MISMATCH"
            }
            Self::RustupRepositoryV2BlobSizeMismatch => "RUSTUP_REPOSITORY_V2_BLOB_SIZE_MISMATCH",
            Self::RustupRepositoryV2BlobUndeclared => "RUSTUP_REPOSITORY_V2_BLOB_UNDECLARED",
            Self::RustupRepositoryV2CountMismatch => "RUSTUP_REPOSITORY_V2_COUNT_MISMATCH",
            Self::RustupRepositoryV2EntryDuplicate => "RUSTUP_REPOSITORY_V2_ENTRY_DUPLICATE",
            Self::RustupRepositoryV2EntryPathInvalid => "RUSTUP_REPOSITORY_V2_ENTRY_PATH_INVALID",
            Self::RustupRepositoryV2EntryUnexpected => "RUSTUP_REPOSITORY_V2_ENTRY_UNEXPECTED",
            Self::RustupRepositoryV2FeatureUnsupported => {
                "RUSTUP_REPOSITORY_V2_FEATURE_UNSUPPORTED"
            }
            Self::RustupRepositoryV2FileInvalid => "RUSTUP_REPOSITORY_V2_FILE_INVALID",
            Self::RustupRepositoryV2FormatInvalid => "RUSTUP_REPOSITORY_V2_FORMAT_INVALID",
            Self::RustupRepositoryV2ManifestMissing => "RUSTUP_REPOSITORY_V2_MANIFEST_MISSING",
            Self::RustupRepositoryV2ManifestNotFound => "RUSTUP_REPOSITORY_V2_MANIFEST_NOT_FOUND",
            Self::RustupRepositoryV2MatrixInvalid => "RUSTUP_REPOSITORY_V2_MATRIX_INVALID",
            Self::RustupRepositoryV2MetadataDuplicate => "RUSTUP_REPOSITORY_V2_METADATA_DUPLICATE",
            Self::RustupRepositoryV2MetadataMissing => "RUSTUP_REPOSITORY_V2_METADATA_MISSING",
            Self::RustupRepositoryV2MultivolumeFormatInvalid => {
                "RUSTUP_REPOSITORY_V2_MULTIVOLUME_FORMAT_INVALID"
            }
            Self::RustupRepositoryV2MultivolumeInvalid => {
                "RUSTUP_REPOSITORY_V2_MULTIVOLUME_INVALID"
            }
            Self::RustupRepositoryV2MultivolumeVolumeCountInvalid => {
                "RUSTUP_REPOSITORY_V2_MULTIVOLUME_VOLUME_COUNT_INVALID"
            }
            Self::RustupRepositoryV2RepositoryInvalid => "RUSTUP_REPOSITORY_V2_REPOSITORY_INVALID",
            Self::RustupRepositoryV2SnapshotInvalid => "RUSTUP_REPOSITORY_V2_SNAPSHOT_INVALID",
            Self::RustupRepositoryV2VolumesEmpty => "RUSTUP_REPOSITORY_V2_VOLUMES_EMPTY",
            Self::RustupRepositoryV2VolumeCountMismatch => {
                "RUSTUP_REPOSITORY_V2_VOLUME_COUNT_MISMATCH"
            }
            Self::RustupRepositoryV2VolumeDuplicate => "RUSTUP_REPOSITORY_V2_VOLUME_DUPLICATE",
            Self::RustupRepositoryV2VolumeInvalid => "RUSTUP_REPOSITORY_V2_VOLUME_INVALID",
            Self::RustupRepositoryV2VolumeMetadataMismatch => {
                "RUSTUP_REPOSITORY_V2_VOLUME_METADATA_MISMATCH"
            }
            Self::RustupRepositoryV2VolumeMissing => "RUSTUP_REPOSITORY_V2_VOLUME_MISSING",
            Self::RustupRepositoryV2VolumeNotFound => "RUSTUP_REPOSITORY_V2_VOLUME_NOT_FOUND",
            Self::RustupRepositoryV2VolumeSha256Mismatch => {
                "RUSTUP_REPOSITORY_V2_VOLUME_SHA256_MISMATCH"
            }
            Self::RustupRepositoryV2VolumeSizeMismatch => {
                "RUSTUP_REPOSITORY_V2_VOLUME_SIZE_MISMATCH"
            }
            Self::RustupSelectedFilterRequired => "RUSTUP_SELECTED_FILTER_REQUIRED",
            Self::RustupSnapshotIncomplete => "RUSTUP_SNAPSHOT_INCOMPLETE",
            Self::RustupSnapshotManifestMissing => "RUSTUP_SNAPSHOT_MANIFEST_MISSING",
            Self::RustupSnapshotNotFound => "RUSTUP_SNAPSHOT_NOT_FOUND",
            Self::RustupSnapshotNotReady => "RUSTUP_SNAPSHOT_NOT_READY",
            Self::RustupSyncDownloadFailed => "RUSTUP_SYNC_DOWNLOAD_FAILED",
            Self::RustupSyncFilesEmpty => "RUSTUP_SYNC_FILES_EMPTY",
            Self::RustupSyncFileSha256Mismatch => "RUSTUP_SYNC_FILE_SHA256_MISMATCH",
            Self::RustupSyncFileSizeMismatch => "RUSTUP_SYNC_FILE_SIZE_MISMATCH",
            Self::RustupSyncFileStatusInvalid => "RUSTUP_SYNC_FILE_STATUS_INVALID",
            Self::RustupSyncInterrupted => "RUSTUP_SYNC_INTERRUPTED",
            Self::RustupSyncInvalidContentRange => "RUSTUP_SYNC_INVALID_CONTENT_RANGE",
            Self::RustupSyncJsonInvalid => "RUSTUP_SYNC_JSON_INVALID",
            Self::RustupSyncProxyInvalid => "RUSTUP_SYNC_PROXY_INVALID",
            Self::RustupSyncProxyMissing => "RUSTUP_SYNC_PROXY_MISSING",
            Self::RustupSyncProxyRequired => "RUSTUP_SYNC_PROXY_REQUIRED",
            Self::RustupSyncTaskDone => "RUSTUP_SYNC_TASK_DONE",
            Self::RustupSyncTaskNotFound => "RUSTUP_SYNC_TASK_NOT_FOUND",
            Self::RustupSyncTaskNotDeletable => "RUSTUP_SYNC_TASK_NOT_DELETABLE",
            Self::RustupSyncTaskNotResumable => "RUSTUP_SYNC_TASK_NOT_RESUMABLE",
            Self::RustupSyncTaskNotRetryable => "RUSTUP_SYNC_TASK_NOT_RETRYABLE",
            Self::RustupSyncTaskPhaseInvalid => "RUSTUP_SYNC_TASK_PHASE_INVALID",
            Self::RustupSyncTaskRequired => "RUSTUP_SYNC_TASK_REQUIRED",
            Self::RustupSyncTaskRunInvalidated => "RUSTUP_SYNC_TASK_RUN_INVALIDATED",
            Self::RustupSyncTaskStatusInvalid => "RUSTUP_SYNC_TASK_STATUS_INVALID",
            Self::RustupSyncTaskStopped => "RUSTUP_SYNC_TASK_STOPPED",
            Self::RustupSyncTaskTerminal => "RUSTUP_SYNC_TASK_TERMINAL",
            Self::RustupSyncUpstreamError => "RUSTUP_SYNC_UPSTREAM_ERROR",
            Self::RustupSyncUpstreamNotFound => "RUSTUP_SYNC_UPSTREAM_NOT_FOUND",
            Self::RustupUpdateProxyMissing => "RUSTUP_UPDATE_PROXY_MISSING",
            Self::RustupUpdateReleaseInvalid => "RUSTUP_UPDATE_RELEASE_INVALID",
            Self::RustupUpdateSyncFailed => "RUSTUP_UPDATE_SYNC_FAILED",
            Self::RustupUploadIdInvalid => "RUSTUP_UPLOAD_ID_INVALID",
            Self::RustupUploadIncomplete => "RUSTUP_UPLOAD_INCOMPLETE",
            Self::RustupUploadManifestInvalid => "RUSTUP_UPLOAD_MANIFEST_INVALID",
            Self::RustupUploadNotFound => "RUSTUP_UPLOAD_NOT_FOUND",
            Self::RustupUploadVolumeChecksumMismatch => "RUSTUP_UPLOAD_VOLUME_CHECKSUM_MISMATCH",
            Self::RustupUploadVolumeInvalid => "RUSTUP_UPLOAD_VOLUME_INVALID",
            Self::RustupVersionInvalid => "RUSTUP_VERSION_INVALID",
            Self::RustupVersionManifestInvalid => "RUSTUP_VERSION_MANIFEST_INVALID",
            Self::RustupVersionManifestMissing => "RUSTUP_VERSION_MANIFEST_MISSING",
            Self::SnapshotInUse => "SNAPSHOT_IN_USE",
            Self::SnapshotNotFound => "SNAPSHOT_NOT_FOUND",
            Self::StoragePathEscape => "STORAGE_PATH_ESCAPE",
            Self::StorageSha256Mismatch => "STORAGE_SHA256_MISMATCH",
            Self::StorageSizeMismatch => "STORAGE_SIZE_MISMATCH",
            Self::StorageSourceFileInvalid => "STORAGE_SOURCE_FILE_INVALID",
            Self::UploadFileEmpty => "UPLOAD_FILE_EMPTY",
            Self::UploadFileNameInvalid => "UPLOAD_FILE_NAME_INVALID",
            Self::ValidationFailed => "VALIDATION_FAILED",
            Self::ZipEntryPathInvalid => "ZIP_ENTRY_PATH_INVALID",
            Self::RequestTimeout => "REQUEST_TIMEOUT",
        }
    }

    /// 默认 HTTP 状态码。
    pub const fn status(self) -> u16 {
        match self {
            Self::AdminUnauthorized => 401,
            Self::ArtifactFileNotFound => 404,
            Self::ArtifactNotFound => 404,
            Self::ArtifactDuplicate => 409,
            Self::CargoAuthInvalid => 403,
            Self::CargoAuthRequired => 403,
            Self::CargoExportArtifactNotFound => 404,
            Self::CargoExportDownloadFailed => 500,
            Self::CargoExportFileNameInvalid => 400,
            Self::CargoExportFileNotFound => 404,
            Self::CargoExportJsonInvalid => 500,
            Self::CargoExportRegistryLimitExceeded => 400,
            Self::CargoExportRequestInvalid => 500,
            Self::CargoExportResultInvalid => 500,
            Self::CargoExportSourceInvalid => 400,
            Self::CargoExportTaskNotFound => 404,
            Self::CargoExportTaskNotReady => 409,
            Self::CargoExportTaskTypeInvalid => 400,
            Self::CargoIndexPathInvalid => 400,
            Self::CargoIndexPathMismatch => 404,
            Self::CargoOwnerForbidden => 403,
            Self::CargoOwnerLast => 400,
            Self::CargoOwnerUsersRequired => 400,
            Self::CargoRebuildPathEscape => 400,
            Self::CargoRegistryInvalid => 400,
            Self::CargoRepositoryExportEmpty => 400,
            Self::CargoRepositoryExportFileCorrupted => 409,
            Self::CargoRepositoryExportFileMissing => 409,
            Self::CargoRepositoryExportSourceInvalid => 400,
            Self::CargoRepositoryPackEmpty => 400,
            Self::CargoRepositoryPackFileInvalid => 400,
            Self::CargoRepositoryV2FormatInvalid => 400,
            Self::CargoRepositoryZipChecksumsInvalid => 400,
            Self::CargoRepositoryZipChecksumsMismatch => 400,
            Self::CargoRepositoryZipChecksumsRequired => 400,
            Self::CargoRepositoryZipCompressionInvalid => 400,
            Self::CargoRepositoryZipDuplicateEntry => 400,
            Self::CargoRepositoryZipEmpty => 400,
            Self::CargoRepositoryZipManifestFirstRequired => 400,
            Self::CargoRepositoryZipManifestInvalid => 400,
            Self::CargoRepositoryZipManifestTooLarge => 400,
            Self::CargoRepositoryZipMetadataMismatch => 400,
            Self::CargoRepositoryZipMissingEntry => 400,
            Self::CargoRepositoryZipSha256Mismatch => 400,
            Self::CargoRepositoryZipSizeMismatch => 400,
            Self::CargoRepositoryZipUnexpectedEntry => 400,
            Self::CargoRequestInvalid => 400,
            Self::CargoRequestParameterMissing => 400,
            Self::CargoUserExists => 409,
            Self::CargoUserNotFound => 404,
            Self::ChunkCountInvalid => 400,
            Self::ChunkFileEmpty => 400,
            Self::ChunkIndexInvalid => 400,
            Self::ChunkSizeInvalid => 400,
            Self::ChunkUploadCompleted => 409,
            Self::ChunkUploadFilenameMissing => 400,
            Self::ChunkUploadIdInvalid => 400,
            Self::ChunkUploadIncomplete => 409,
            Self::ChunkUploadNotFound => 404,
            Self::ChunkUploadRegistryInvalid => 400,
            Self::ChunkUploadRepositoryKindInvalid => 400,
            Self::ChunkUploadRepositoryKindMissing => 400,
            Self::ChunkUploadSessionConflict => 409,
            Self::ChunkUploadSha256Invalid => 400,
            Self::ChunkUploadSha256Mismatch => 400,
            Self::ChunkUploadSizeInvalid => 400,
            Self::ChunkUploadSizeMismatch => 400,
            Self::ChunkUploadTypeInvalid => 400,
            Self::ChunkUploadTypeMissing => 400,
            Self::CodeInvalid => 400,
            Self::CrateDependencyInvalid => 400,
            Self::CrateDependencyKindInvalid => 400,
            Self::CrateFilenameInvalid => 400,
            Self::CrateFileNotFound => 404,
            Self::CrateFileSuffixInvalid => 400,
            Self::CrateFileTooLarge => 400,
            Self::CrateIndexJsonInvalid => 500,
            Self::CrateIndexNotFound => 404,
            Self::CrateManifestInvalid => 400,
            Self::CrateManifestNotFound => 400,
            Self::CrateManifestTooLarge => 400,
            Self::CrateMetadataJsonInvalid => 400,
            Self::CrateMetadataMismatch => 400,
            Self::CrateMetadataMissing => 400,
            Self::CrateMetadataTooLarge => 400,
            Self::CrateNameInvalid => 400,
            Self::CratePackageInvalid => 400,
            Self::CratePackageMissing => 400,
            Self::CratePublishBodyTrailing => 400,
            Self::CratePublishBodyTruncated => 400,
            Self::CrateVersionExists => 409,
            Self::CrateVersionInvalid => 400,
            Self::CrateVersionNotFound => 404,
            Self::DefaultProxyBindingDeleteDenied => 400,
            Self::DefaultProxyRepositoryDeleteDenied => 400,
            Self::DefaultRepositoryDeleteDenied => 400,
            Self::DeploymentDirectUploadDisabled => 400,
            Self::DeploymentModeInvalid => 400,
            Self::DeploymentOnlineRustupDisabled => 400,
            Self::DeploymentProxyFetchDisabled => 400,
            Self::ExportCapacityBusy => 409,
            Self::ExportCapacityInsufficient => 409,
            Self::HttpMethodNotAllowed => 405,
            Self::HttpRangeNotSatisfiable => 416,
            Self::InternalError => 500,
            Self::JobJsonInvalid => 500,
            Self::JobNotFound => 404,
            Self::JobQueueUnavailable => 503,
            Self::LocalScanAlreadyRunning => 409,
            Self::LocalScanArchiveTargetExhausted => 500,
            Self::LocalScanCrateMetadataInvalid => 422,
            Self::LocalScanInterrupted => 500,
            Self::LocalScanJobJsonInvalid => 500,
            Self::LocalScanPathEscape => 400,
            Self::LocalScanStorageRootForbidden => 400,
            Self::LocalScanStorageRootInvalid => 409,
            Self::LocalScanTaskJsonInvalid => 500,
            Self::LocalScanTaskNotFound => 404,
            Self::LocalScanTaskRequestInvalid => 400,
            Self::LocalScanTaskTypeInvalid => 400,
            Self::LocalScanTypeInvalid => 400,
            Self::LocalScanTypeRequired => 400,
            Self::LocalScanWalkFailed => 500,
            Self::ProxyCacheFileMissing => 404,
            Self::ProxyCacheMissingIntranet => 404,
            Self::ProxyFetchInterrupted => 500,
            Self::ProxyHttpCredentialMaskInvalid => 400,
            Self::ProxyHttpUrlInvalid => 400,
            Self::ProxyPathEmpty => 400,
            Self::ProxyPathInvalid => 400,
            Self::ProxyPresetFileInvalid => 500,
            Self::ProxyRepositoryCodeExists => 409,
            Self::ProxyRepositoryNotFound => 404,
            Self::ProxyRepositoryProtocolMismatch => 409,
            Self::ProxyRepositoryUrlMissing => 400,
            Self::ProxyRepositoryUrlTemplateUnsupported => 400,
            Self::ProxyTextTooLarge => 502,
            Self::ProxyUpstreamError => 502,
            Self::ProxyUpstreamInvalid => 502,
            Self::ProxyUpstreamMissing => 400,
            Self::ProxyUpstreamNotFound => 404,
            Self::ProxyUpstreamUrlInvalid => 400,
            Self::ProxyUpstreamUrlMissing => 400,
            Self::PublicBaseUrlInvalid => 400,
            Self::RepositoryCodeExists => 409,
            Self::RepositoryCodeImmutable => 400,
            Self::RepositoryImportFileEmpty => 400,
            Self::RepositoryKindImmutable => 400,
            Self::RepositoryNotFound => 404,
            Self::RepositoryProxyBindingExists => 409,
            Self::RepositoryProxyBindingNotFound => 404,
            Self::RepositoryProxyMemberDuplicated => 400,
            Self::RepositoryProxyProtocolMismatch => 400,
            Self::ResourceNotFound => 404,
            Self::RustupBundledReleaseCatalogEmpty => 500,
            Self::RustupBundledReleaseCatalogInvalid => 500,
            Self::RustupBundledReleaseCatalogMissing => 500,
            Self::RustupBundleEmpty => 400,
            Self::RustupBundleSha256Mismatch => 400,
            Self::RustupBundleSnapshotInvalid => 400,
            Self::RustupChannelInvalid => 400,
            Self::RustupChannelManifestInvalid => 500,
            Self::RustupChannelManifestMissing => 404,
            Self::RustupChannelPointerMissing => 404,
            Self::RustupClientDistServerInvalid => 400,
            Self::RustupExportArtifactNotFound => 404,
            Self::RustupExportBlobsEmpty => 400,
            Self::RustupExportChannelPointersEmpty => 400,
            Self::RustupExportChannelSnapshotNotFound => 400,
            Self::RustupExportDownloadFailed => 500,
            Self::RustupExportFileNameInvalid => 400,
            Self::RustupExportFileNotFound => 404,
            Self::RustupExportJsonInvalid => 500,
            Self::RustupExportModeInvalid => 400,
            Self::RustupExportRequestInvalid => 500,
            Self::RustupExportResultInvalid => 500,
            Self::RustupExportSnapshotsEmpty => 400,
            Self::RustupExportTaskNotFound => 404,
            Self::RustupExportTaskNotReady => 409,
            Self::RustupExportTaskTypeInvalid => 400,
            Self::RustupExportVersionsEmpty => 400,
            Self::RustupExportVersionInvalid => 400,
            Self::RustupExportVersionNotFound => 400,
            Self::RustupExportVersionChainInvalid => 400,
            Self::RustupExportVolumeSizeInvalid => 400,
            Self::RustupExportVolumeSizeTooSmall => 400,
            Self::RustupHostTripleInvalid => 400,
            Self::RustupManifestFetchFailed => 500,
            Self::RustupManifestInvalid => 400,
            Self::RustupManifestPackageMissing => 400,
            Self::RustupManifestUrlInvalid => 400,
            Self::RustupProxySelectionModeInvalid => 400,
            Self::RustupReleaseCatalogEmpty => 502,
            Self::RustupRepositoryCacheManifestInvalid => 400,
            Self::RustupRepositoryCachePathInvalid => 400,
            Self::RustupRepositoryCacheSha256Mismatch => 400,
            Self::RustupRepositoryCacheSizeMismatch => 400,
            Self::RustupRepositoryChannelPointerInvalid => 400,
            Self::RustupRepositoryChannelPointerSnapshotMissing => 400,
            Self::RustupRepositoryCodeInvalid => 400,
            Self::RustupRepositoryReleaseCatalogInvalid => 400,
            Self::RustupRepositoryV2BlobCountMismatch => 400,
            Self::RustupRepositoryV2BlobDuplicate => 400,
            Self::RustupRepositoryV2BlobMissing => 400,
            Self::RustupRepositoryV2BlobSha256Mismatch => 400,
            Self::RustupRepositoryV2BlobSizeMismatch => 400,
            Self::RustupRepositoryV2BlobUndeclared => 400,
            Self::RustupRepositoryV2CountMismatch => 400,
            Self::RustupRepositoryV2EntryDuplicate => 400,
            Self::RustupRepositoryV2EntryPathInvalid => 400,
            Self::RustupRepositoryV2EntryUnexpected => 400,
            Self::RustupRepositoryV2FeatureUnsupported => 400,
            Self::RustupRepositoryV2FileInvalid => 400,
            Self::RustupRepositoryV2FormatInvalid => 400,
            Self::RustupRepositoryV2ManifestMissing => 400,
            Self::RustupRepositoryV2ManifestNotFound => 400,
            Self::RustupRepositoryV2MatrixInvalid => 400,
            Self::RustupRepositoryV2MetadataDuplicate => 400,
            Self::RustupRepositoryV2MetadataMissing => 400,
            Self::RustupRepositoryV2MultivolumeFormatInvalid => 400,
            Self::RustupRepositoryV2MultivolumeInvalid => 400,
            Self::RustupRepositoryV2MultivolumeVolumeCountInvalid => 400,
            Self::RustupRepositoryV2RepositoryInvalid => 400,
            Self::RustupRepositoryV2SnapshotInvalid => 400,
            Self::RustupRepositoryV2VolumesEmpty => 400,
            Self::RustupRepositoryV2VolumeCountMismatch => 400,
            Self::RustupRepositoryV2VolumeDuplicate => 400,
            Self::RustupRepositoryV2VolumeInvalid => 400,
            Self::RustupRepositoryV2VolumeMetadataMismatch => 400,
            Self::RustupRepositoryV2VolumeMissing => 400,
            Self::RustupRepositoryV2VolumeNotFound => 400,
            Self::RustupRepositoryV2VolumeSha256Mismatch => 400,
            Self::RustupRepositoryV2VolumeSizeMismatch => 400,
            Self::RustupSelectedFilterRequired => 400,
            Self::RustupSnapshotIncomplete => 409,
            Self::RustupSnapshotManifestMissing => 400,
            Self::RustupSnapshotNotFound => 404,
            Self::RustupSnapshotNotReady => 400,
            Self::RustupSyncDownloadFailed => 502,
            Self::RustupSyncFilesEmpty => 400,
            Self::RustupSyncFileSha256Mismatch => 502,
            Self::RustupSyncFileSizeMismatch => 502,
            Self::RustupSyncFileStatusInvalid => 400,
            Self::RustupSyncInterrupted => 500,
            Self::RustupSyncInvalidContentRange => 502,
            Self::RustupSyncJsonInvalid => 500,
            Self::RustupSyncProxyInvalid => 400,
            Self::RustupSyncProxyMissing => 400,
            Self::RustupSyncProxyRequired => 400,
            Self::RustupSyncTaskDone => 409,
            Self::RustupSyncTaskNotFound => 404,
            Self::RustupSyncTaskNotDeletable => 409,
            Self::RustupSyncTaskNotResumable => 409,
            Self::RustupSyncTaskNotRetryable => 409,
            Self::RustupSyncTaskPhaseInvalid => 400,
            Self::RustupSyncTaskRequired => 409,
            Self::RustupSyncTaskRunInvalidated => 409,
            Self::RustupSyncTaskStatusInvalid => 400,
            Self::RustupSyncTaskStopped => 409,
            Self::RustupSyncTaskTerminal => 409,
            Self::RustupSyncUpstreamError => 502,
            Self::RustupSyncUpstreamNotFound => 404,
            Self::RustupUpdateProxyMissing => 400,
            Self::RustupUpdateReleaseInvalid => 502,
            Self::RustupUpdateSyncFailed => 500,
            Self::RustupUploadIdInvalid => 400,
            Self::RustupUploadIncomplete => 409,
            Self::RustupUploadManifestInvalid => 400,
            Self::RustupUploadNotFound => 404,
            Self::RustupUploadVolumeChecksumMismatch => 400,
            Self::RustupUploadVolumeInvalid => 400,
            Self::RustupVersionInvalid => 400,
            Self::RustupVersionManifestInvalid => 500,
            Self::RustupVersionManifestMissing => 404,
            Self::SnapshotInUse => 409,
            Self::SnapshotNotFound => 404,
            Self::StoragePathEscape => 400,
            Self::StorageSha256Mismatch => 502,
            Self::StorageSizeMismatch => 502,
            Self::StorageSourceFileInvalid => 400,
            Self::UploadFileEmpty => 400,
            Self::UploadFileNameInvalid => 400,
            Self::ValidationFailed => 400,
            Self::ZipEntryPathInvalid => 400,
            Self::RequestTimeout => 408,
        }
    }

    /// 默认中文提示语。
    pub const fn default_message(self) -> &'static str {
        match self {
            Self::AdminUnauthorized => "管理端共享 token 缺失或无效",
            Self::ArtifactFileNotFound => "制品文件不存在",
            Self::ArtifactNotFound => "制品不存在",
            Self::ArtifactDuplicate => "制品已存在",
            Self::CargoAuthInvalid => "Cargo token 无效或用户已禁用",
            Self::CargoAuthRequired => "Cargo 写操作缺少认证信息",
            Self::CargoExportArtifactNotFound => "Cargo 导出产物不存在",
            Self::CargoExportDownloadFailed => "Cargo 导出文件下载失败",
            Self::CargoExportFileNameInvalid => "Cargo 导出产物文件名不合法",
            Self::CargoExportFileNotFound => "Cargo 导出文件不存在",
            Self::CargoExportJsonInvalid => "Cargo 导出任务 JSON 序列化失败",
            Self::CargoExportRegistryLimitExceeded => "Cargo 导出 registry 数量超限",
            Self::CargoExportRequestInvalid => "Cargo 导出任务请求无法解析",
            Self::CargoExportResultInvalid => "Cargo 导出结果结构无效",
            Self::CargoExportSourceInvalid => "Cargo 导出来源 code 不合法",
            Self::CargoExportTaskNotFound => "Cargo 导出任务不存在",
            Self::CargoExportTaskNotReady => "Cargo 导出任务尚未完成",
            Self::CargoExportTaskTypeInvalid => "任务不是 Cargo 导出任务",
            Self::CargoIndexPathInvalid => "Cargo sparse index 路径不合法",
            Self::CargoIndexPathMismatch => "Cargo index 路径与 crate 名称不匹配",
            Self::CargoOwnerForbidden => "当前用户无权修改 Cargo owner",
            Self::CargoOwnerLast => "不能删除 crate 的最后一个 owner",
            Self::CargoOwnerUsersRequired => "Cargo owner 请求缺少 users 列表",
            Self::CargoRebuildPathEscape => "crate 文件不能逃逸存储根目录",
            Self::CargoRegistryInvalid => "Cargo registry 编码不合法",
            Self::CargoRepositoryExportEmpty => "没有可导出的 Cargo crate",
            Self::CargoRepositoryExportFileCorrupted => "Cargo 导出源文件已损坏",
            Self::CargoRepositoryExportFileMissing => "Cargo 导出源文件缺失",
            Self::CargoRepositoryExportSourceInvalid => "Cargo 仓库导出来源无效",
            Self::CargoRepositoryPackEmpty => "Cargo 仓库打包至少需要一个 .crate 文件",
            Self::CargoRepositoryPackFileInvalid => "Cargo 仓库打包文件不合法",
            Self::CargoRepositoryV2FormatInvalid => "Cargo 仓库 zip 包格式不兼容",
            Self::CargoRepositoryZipChecksumsInvalid => "ZIP 校验清单格式无效",
            Self::CargoRepositoryZipChecksumsMismatch => "ZIP 校验清单与实际文件不一致",
            Self::CargoRepositoryZipChecksumsRequired => {
                "Cargo v2 仓库 zip 必须把 checksums.sha256 放在第二个条目"
            }
            Self::CargoRepositoryZipCompressionInvalid => "ZIP 压缩格式或文件头无效",
            Self::CargoRepositoryZipDuplicateEntry => "ZIP 包含重复条目",
            Self::CargoRepositoryZipEmpty => "Cargo 仓库 zip 包不能为空",
            Self::CargoRepositoryZipManifestFirstRequired => "ZIP 首条目必须为 manifest.json",
            Self::CargoRepositoryZipManifestInvalid => "ZIP manifest.json 无效",
            Self::CargoRepositoryZipManifestTooLarge => {
                "Cargo 仓库 zip manifest.json 超过允许的大小"
            }
            Self::CargoRepositoryZipMetadataMismatch => "ZIP manifest 与文件元数据不一致",
            Self::CargoRepositoryZipMissingEntry => "ZIP 缺少 manifest 声明的条目",
            Self::CargoRepositoryZipSha256Mismatch => "Cargo 仓库 zip 包内 crate 校验失败",
            Self::CargoRepositoryZipSizeMismatch => "Cargo 仓库 zip 包内 crate 大小不一致",
            Self::CargoRepositoryZipUnexpectedEntry => "ZIP 包含 manifest 未声明的条目",
            Self::CargoRequestInvalid => "Cargo 请求参数或 JSON 结构不合法",
            Self::CargoRequestParameterMissing => "Cargo 请求缺少必填参数",
            Self::CargoUserExists => "Cargo 用户名已存在",
            Self::CargoUserNotFound => "Cargo 用户不存在",
            Self::ChunkCountInvalid => "分片数量超出系统限制",
            Self::ChunkFileEmpty => "分片文件不能为空",
            Self::ChunkIndexInvalid => "分片索引不合法",
            Self::ChunkSizeInvalid => "分片大小不合法",
            Self::ChunkUploadCompleted => "分片上传已完成",
            Self::ChunkUploadFilenameMissing => "文件名不能为空",
            Self::ChunkUploadIdInvalid => "分片上传 ID 不合法",
            Self::ChunkUploadIncomplete => "分片未全部上传",
            Self::ChunkUploadNotFound => "分片上传会话不存在",
            Self::ChunkUploadRegistryInvalid => {
                "Cargo registry 编码只能包含字母、数字、下划线和连字符"
            }
            Self::ChunkUploadRepositoryKindInvalid => "仓库级离线包仓库类型不支持",
            Self::ChunkUploadRepositoryKindMissing => "仓库级离线包必须指定仓库类型",
            Self::ChunkUploadSessionConflict => "分片上传会话参数冲突",
            Self::ChunkUploadSha256Invalid => "文件 SHA-256 不合法",
            Self::ChunkUploadSha256Mismatch => "合并文件 SHA-256 不一致",
            Self::ChunkUploadSizeInvalid => "文件总大小必须在 1 字节到 256 GiB 之间",
            Self::ChunkUploadSizeMismatch => "合并文件大小不一致",
            Self::ChunkUploadTypeInvalid => "分片上传类型不合法",
            Self::ChunkUploadTypeMissing => "分片上传类型不能为空",
            Self::CodeInvalid => "枚举 code 或业务编码不合法",
            Self::CrateDependencyInvalid => "crate 依赖结构不合法",
            Self::CrateDependencyKindInvalid => "Cargo publish 依赖类型不合法",
            Self::CrateFilenameInvalid => "crate 文件名不合法",
            Self::CrateFileNotFound => "crate 文件不存在",
            Self::CrateFileSuffixInvalid => "只支持上传 .crate 文件",
            Self::CrateFileTooLarge => "crate 文件超过大小限制",
            Self::CrateIndexJsonInvalid => "Cargo index JSON 无法解析",
            Self::CrateIndexNotFound => "crate 在 sparse index 中不存在",
            Self::CrateManifestInvalid => "Cargo.toml 解析失败",
            Self::CrateManifestNotFound => "crate 包内未找到 Cargo.toml",
            Self::CrateManifestTooLarge => "Cargo.toml 过大",
            Self::CrateMetadataJsonInvalid => "crate 元数据 JSON 无法解析",
            Self::CrateMetadataMismatch => "publish 元数据与 Cargo.toml 不一致",
            Self::CrateMetadataMissing => "Cargo publish 元数据不能为空",
            Self::CrateMetadataTooLarge => "crate 元数据超过大小限制",
            Self::CrateNameInvalid => "crate 名称不合法",
            Self::CratePackageInvalid => "Cargo.toml 缺少 package.name 或 package.version",
            Self::CratePackageMissing => "Cargo.toml 缺少 package 配置",
            Self::CratePublishBodyTrailing => "Cargo publish 请求体包含多余内容",
            Self::CratePublishBodyTruncated => "Cargo publish 请求体被截断",
            Self::CrateVersionExists => "crate 版本已存在",
            Self::CrateVersionInvalid => "crate 版本号不合法",
            Self::CrateVersionNotFound => "crate 版本不存在",
            Self::DefaultProxyBindingDeleteDenied => {
                "默认代理绑定由系统自动维护，不允许删除，请改为禁用"
            }
            Self::DefaultProxyRepositoryDeleteDenied => {
                "默认代理仓库由系统自动维护，不允许删除，请改为禁用"
            }
            Self::DefaultRepositoryDeleteDenied => "默认仓库由系统自动维护，不允许删除，请改为禁用",
            Self::DeploymentDirectUploadDisabled => "当前部署模式禁止直接上传",
            Self::DeploymentModeInvalid => "部署模式取值不合法",
            Self::DeploymentOnlineRustupDisabled => "当前部署模式禁止在线 rustup 同步",
            Self::DeploymentProxyFetchDisabled => "当前部署模式禁止缺失缓存主动回源",
            Self::ExportCapacityBusy => "当前已有重型导出任务执行，请稍后重试",
            Self::ExportCapacityInsufficient => "导出目录容量或磁盘空间不足",
            Self::HttpMethodNotAllowed => "请求方法不支持",
            Self::HttpRangeNotSatisfiable => "请求的文件 Range 无法满足",
            Self::InternalError => "未预期服务端错误",
            Self::JobJsonInvalid => "任务参数无法序列化",
            Self::JobNotFound => "任务不存在",
            Self::JobQueueUnavailable => "任务队列不可用，请稍后重试",
            Self::LocalScanAlreadyRunning => "已有本地扫描任务正在执行，请等待完成或租约到期后重试",
            Self::LocalScanArchiveTargetExhausted => "归档目标名称已耗尽",
            Self::LocalScanCrateMetadataInvalid => "本地扫描发现的 crate 元数据无效",
            Self::LocalScanInterrupted => "本地扫描被中断",
            Self::LocalScanJobJsonInvalid => "本地扫描结果无法序列化",
            Self::LocalScanPathEscape => "扫描路径不能逃逸根目录",
            Self::LocalScanStorageRootForbidden => {
                "重建元数据和对齐存储只能使用服务端配置的正式存储根目录"
            }
            Self::LocalScanStorageRootInvalid => "本地扫描存储根目录无效或状态冲突",
            Self::LocalScanTaskJsonInvalid => "本地扫描任务 JSON 无法序列化",
            Self::LocalScanTaskNotFound => "本地扫描任务不存在",
            Self::LocalScanTaskRequestInvalid => "本地扫描任务请求无效",
            Self::LocalScanTaskTypeInvalid => "任务不是本地扫描任务",
            Self::LocalScanTypeInvalid => "本地扫描类型无效",
            Self::LocalScanTypeRequired => "scanType 不能为空",
            Self::LocalScanWalkFailed => "本地扫描遍历目录失败",
            Self::ProxyCacheFileMissing => "代理缓存文件不存在",
            Self::ProxyCacheMissingIntranet => "内网环境缺少所需代理缓存",
            Self::ProxyFetchInterrupted => "代理拉取被中断",
            Self::ProxyHttpCredentialMaskInvalid => {
                "代理地址中的凭据掩码无法与当前配置匹配，请重新输入凭据"
            }
            Self::ProxyHttpUrlInvalid => "HTTP 代理地址无效",
            Self::ProxyPathEmpty => "代理路径不能为空",
            Self::ProxyPathInvalid => "代理路径不合法",
            Self::ProxyPresetFileInvalid => "代理镜像预设外部文件不合法",
            Self::ProxyRepositoryCodeExists => "代理仓库编码已存在",
            Self::ProxyRepositoryNotFound => "代理仓库不存在",
            Self::ProxyRepositoryProtocolMismatch => "代理仓库协议与绑定不匹配",
            Self::ProxyRepositoryUrlMissing => "代理仓库缺少上游地址",
            Self::ProxyRepositoryUrlTemplateUnsupported => {
                "Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板"
            }
            Self::ProxyTextTooLarge => "代理上游文本响应超过大小限制",
            Self::ProxyUpstreamError => "代理上游请求失败",
            Self::ProxyUpstreamInvalid => "代理上游配置或响应无效",
            Self::ProxyUpstreamMissing => "代理上游未配置",
            Self::ProxyUpstreamNotFound => "上游文件不存在",
            Self::ProxyUpstreamUrlInvalid => "代理上游 URL 不合法",
            Self::ProxyUpstreamUrlMissing => "镜像地址不能为空",
            Self::PublicBaseUrlInvalid => "服务端公共根地址配置无效",
            Self::RepositoryCodeExists => "仓库编码已存在",
            Self::RepositoryCodeImmutable => "仓库编码不允许修改",
            Self::RepositoryImportFileEmpty => "本地仓库导入文件为空",
            Self::RepositoryKindImmutable => "仓库类型不允许修改",
            Self::RepositoryNotFound => "本地仓库不存在",
            Self::RepositoryProxyBindingExists => "代理绑定已存在",
            Self::RepositoryProxyBindingNotFound => "代理绑定不存在",
            Self::RepositoryProxyMemberDuplicated => "代理聚合成员重复",
            Self::RepositoryProxyProtocolMismatch => "代理仓库协议与本地仓库类型不一致",
            Self::ResourceNotFound => "请求资源不存在",
            Self::RustupBundledReleaseCatalogEmpty => "内置 rustup 发布目录为空",
            Self::RustupBundledReleaseCatalogInvalid => "内置 rustup 发布目录无效",
            Self::RustupBundledReleaseCatalogMissing => "内置 rustup 发布目录缺失",
            Self::RustupBundleEmpty => "rustup 离线包为空",
            Self::RustupBundleSha256Mismatch => "rustup 快照导入文件校验失败",
            Self::RustupBundleSnapshotInvalid => "rustup 快照导入包缺少版本信息",
            Self::RustupChannelInvalid => "rustup channel 名称不合法",
            Self::RustupChannelManifestInvalid => "rustup channel manifest 无效",
            Self::RustupChannelManifestMissing => "内网 rustup channel manifest 不存在",
            Self::RustupChannelPointerMissing => "内网 rustup channel 指针未配置",
            Self::RustupClientDistServerInvalid => "rustup 客户端 dist-server 配置无效",
            Self::RustupExportArtifactNotFound => "rustup 导出产物不存在",
            Self::RustupExportBlobsEmpty => {
                "当前存储根目录没有可导出的 rustup 实体文件，请检查 rust-rsp.storage.root 是否指向真实数据目录，或先完成 rustup 文件下载后再导出"
            }
            Self::RustupExportChannelPointersEmpty => "rustup 导出内容缺少 channel 指针",
            Self::RustupExportChannelSnapshotNotFound => "当前 channel 指针指向的快照不存在",
            Self::RustupExportDownloadFailed => "rustup 导出文件下载失败",
            Self::RustupExportFileNameInvalid => "rustup 导出产物文件名不合法",
            Self::RustupExportFileNotFound => "rustup 导出文件不存在",
            Self::RustupExportJsonInvalid => "rustup 导出任务 JSON 序列化失败",
            Self::RustupExportModeInvalid => "rustup 导出范围不合法",
            Self::RustupExportRequestInvalid => "rustup 导出任务请求无法解析",
            Self::RustupExportResultInvalid => "rustup 导出结果无效",
            Self::RustupExportSnapshotsEmpty => "rustup 导出未选择快照",
            Self::RustupExportTaskNotFound => "rustup 导出任务不存在",
            Self::RustupExportTaskNotReady => "rustup 导出任务尚未完成",
            Self::RustupExportTaskTypeInvalid => "任务不是 rustup 导出任务",
            Self::RustupExportVersionsEmpty => "rustup 导出未选择版本",
            Self::RustupExportVersionInvalid => {
                "Rust 版本只能包含字母、数字、点、下划线、加号和连字符"
            }
            Self::RustupExportVersionNotFound => "rustup 导出版本不存在",
            Self::RustupExportVersionChainInvalid => "rustup 版本链选择不合法",
            Self::RustupExportVolumeSizeInvalid => "rustup 导出分卷大小无效",
            Self::RustupExportVolumeSizeTooSmall => "单卷大小不能小于 64MiB",
            Self::RustupHostTripleInvalid => "rustup host triple 无效",
            Self::RustupManifestFetchFailed => "rustup manifest 拉取失败",
            Self::RustupManifestInvalid => "rustup manifest 解析失败",
            Self::RustupManifestPackageMissing => "rustup manifest 缺少 pkg 表",
            Self::RustupManifestUrlInvalid => "rustup manifest 中的文件 URL 无效",
            Self::RustupProxySelectionModeInvalid => "rustup 代理选择模式不合法",
            Self::RustupReleaseCatalogEmpty => "Rust 官方发布版本目录为空",
            Self::RustupRepositoryCacheManifestInvalid => "rustup 仓库缓存文件清单不合法",
            Self::RustupRepositoryCachePathInvalid => "rustup 仓库缓存文件路径不属于允许目录",
            Self::RustupRepositoryCacheSha256Mismatch => "rustup 仓库缓存文件校验失败",
            Self::RustupRepositoryCacheSizeMismatch => "rustup 仓库缓存文件大小不一致",
            Self::RustupRepositoryChannelPointerInvalid => "rustup 仓库 channel 指针无效",
            Self::RustupRepositoryChannelPointerSnapshotMissing => "channel 指针关联快照缺失",
            Self::RustupRepositoryCodeInvalid => "rustup 仓库编码无效",
            Self::RustupRepositoryReleaseCatalogInvalid => "rustup 仓库发布目录无效",
            Self::RustupRepositoryV2BlobCountMismatch => "rustup 仓库多卷 blob 数量与元数据不一致",
            Self::RustupRepositoryV2BlobDuplicate => "rustup v2 包 blob 重复",
            Self::RustupRepositoryV2BlobMissing => "rustup v2 包缺少 blob",
            Self::RustupRepositoryV2BlobSha256Mismatch => "rustup v2 包 blob SHA-256 校验失败",
            Self::RustupRepositoryV2BlobSizeMismatch => "rustup v2 包 blob 大小校验失败",
            Self::RustupRepositoryV2BlobUndeclared => "rustup v2 包存在未声明 blob",
            Self::RustupRepositoryV2CountMismatch => "rustup v2 包条目计数不一致",
            Self::RustupRepositoryV2EntryDuplicate => "rustup v2 包条目重复",
            Self::RustupRepositoryV2EntryPathInvalid => "rustup v2 包条目路径无效",
            Self::RustupRepositoryV2EntryUnexpected => "rustup v2 包存在未声明条目",
            Self::RustupRepositoryV2FeatureUnsupported => "rustup v2 包特性不受支持",
            Self::RustupRepositoryV2FileInvalid => "rustup v2 包文件内容无效",
            Self::RustupRepositoryV2FormatInvalid => "rustup 仓库 v2 包格式不兼容",
            Self::RustupRepositoryV2ManifestMissing => "rustup v2 包缺少 manifest",
            Self::RustupRepositoryV2ManifestNotFound => "rustup 仓库多卷 manifest 不存在",
            Self::RustupRepositoryV2MatrixInvalid => "rustup v2 包矩阵元数据无效",
            Self::RustupRepositoryV2MetadataDuplicate => "rustup v2 包元数据重复",
            Self::RustupRepositoryV2MetadataMissing => "rustup v2 包元数据缺失",
            Self::RustupRepositoryV2MultivolumeFormatInvalid => {
                "rustup 仓库多卷 manifest 格式不兼容"
            }
            Self::RustupRepositoryV2MultivolumeInvalid => "rustup v2 多卷包结构无效",
            Self::RustupRepositoryV2MultivolumeVolumeCountInvalid => {
                "rustup 仓库多卷 manifest 卷数量不一致"
            }
            Self::RustupRepositoryV2RepositoryInvalid => {
                "rustup 仓库 v2 包当前只允许导入 rustup 仓库"
            }
            Self::RustupRepositoryV2SnapshotInvalid => "rustup v2 包快照元数据无效",
            Self::RustupRepositoryV2VolumesEmpty => "rustup v2 多卷包未包含分卷",
            Self::RustupRepositoryV2VolumeCountMismatch => {
                "rustup 仓库多卷文件数量与 manifest 不一致"
            }
            Self::RustupRepositoryV2VolumeDuplicate => "rustup v2 多卷包分卷重复",
            Self::RustupRepositoryV2VolumeInvalid => "rustup v2 分卷内容无效",
            Self::RustupRepositoryV2VolumeMetadataMismatch => "rustup 仓库多卷包含不一致的元数据",
            Self::RustupRepositoryV2VolumeMissing => "rustup v2 多卷包缺少分卷",
            Self::RustupRepositoryV2VolumeNotFound => "rustup 仓库多卷文件不存在",
            Self::RustupRepositoryV2VolumeSha256Mismatch => "rustup v2 分卷 SHA-256 校验失败",
            Self::RustupRepositoryV2VolumeSizeMismatch => "rustup v2 分卷大小校验失败",
            Self::RustupSelectedFilterRequired => {
                "selected 模式至少需要 host、target 或组件过滤条件"
            }
            Self::RustupSnapshotIncomplete => "rustup 快照文件尚未完整",
            Self::RustupSnapshotManifestMissing => "rustup 快照缺少 manifest",
            Self::RustupSnapshotNotFound => "rustup 快照不存在",
            Self::RustupSnapshotNotReady => "只有同步成功的 rustup 快照可以提升",
            Self::RustupSyncDownloadFailed => "rustup 文件下载失败",
            Self::RustupSyncFilesEmpty => "没有匹配的 rustup 文件可下载",
            Self::RustupSyncFileSha256Mismatch => "rustup 文件 SHA-256 校验失败",
            Self::RustupSyncFileSizeMismatch => "rustup 文件大小校验失败",
            Self::RustupSyncFileStatusInvalid => "rustup 同步文件状态无效",
            Self::RustupSyncInterrupted => "rustup 同步任务被中断",
            Self::RustupSyncInvalidContentRange => "rustup 续传响应 Content-Range 无效",
            Self::RustupSyncJsonInvalid => "rustup 同步任务 JSON 无效",
            Self::RustupSyncProxyInvalid => "rustup 同步代理配置无效",
            Self::RustupSyncProxyMissing => "rustup 同步任务缺少可用代理",
            Self::RustupSyncProxyRequired => "指定代理模式需要选择至少一个 rustup 代理",
            Self::RustupSyncTaskDone => "成功任务不需要继续",
            Self::RustupSyncTaskNotFound => "rustup 同步任务不存在",
            Self::RustupSyncTaskNotDeletable => "只有已结束的 rustup 同步任务可以删除",
            Self::RustupSyncTaskNotResumable => "rustup 同步任务不可恢复",
            Self::RustupSyncTaskNotRetryable => "rustup 同步任务不可重试",
            Self::RustupSyncTaskPhaseInvalid => "rustup 同步任务阶段无效",
            Self::RustupSyncTaskRequired => {
                "rustup 二进制下载必须通过 /api/rustup/sync-tasks 创建后台任务"
            }
            Self::RustupSyncTaskRunInvalidated => "rustup 同步任务运行令牌已失效",
            Self::RustupSyncTaskStatusInvalid => "rustup 同步任务状态无效",
            Self::RustupSyncTaskStopped => "rustup 同步任务已暂停或停止",
            Self::RustupSyncTaskTerminal => "rustup 同步任务已处于终态",
            Self::RustupSyncUpstreamError => "rustup 同步上游返回错误",
            Self::RustupSyncUpstreamNotFound => "rustup 上游文件不存在",
            Self::RustupUpdateProxyMissing => {
                "所选 rustup dist 代理没有对应的 update-root 端点，无法同步 rustup-init"
            }
            Self::RustupUpdateReleaseInvalid => "rustup update-root 发布目录无效",
            Self::RustupUpdateSyncFailed => "rustup update-root 同步失败",
            Self::RustupUploadIdInvalid => "多卷上传 ID 不合法",
            Self::RustupUploadIncomplete => "rustup 上传尚未完整",
            Self::RustupUploadManifestInvalid => "rustup 上传 manifest 无效",
            Self::RustupUploadNotFound => "多卷上传会话不存在",
            Self::RustupUploadVolumeChecksumMismatch => "卷大小或 SHA-256 校验失败",
            Self::RustupUploadVolumeInvalid => "rustup 上传分卷无效",
            Self::RustupVersionInvalid => "rustup 版本号无效",
            Self::RustupVersionManifestInvalid => "无法生成本地 rustup 版本 manifest",
            Self::RustupVersionManifestMissing => "rustup 版本 manifest 不存在",
            Self::SnapshotInUse => "快照仍被引用，不能删除",
            Self::SnapshotNotFound => "快照不存在",
            Self::StoragePathEscape => "存储路径逃逸根目录",
            Self::StorageSha256Mismatch => "存储文件 SHA-256 不一致",
            Self::StorageSizeMismatch => "存储文件大小不一致",
            Self::StorageSourceFileInvalid => "存储源文件不存在或不是普通文件",
            Self::UploadFileEmpty => "上传文件为空",
            Self::UploadFileNameInvalid => "上传文件名不合法",
            Self::ValidationFailed => "请求参数校验失败",
            Self::ZipEntryPathInvalid => "zip 包内路径不合法",
            Self::RequestTimeout => "请求处理超时",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_285_entries() {
        assert_eq!(ErrorCode::ALL.len(), 285);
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
}
