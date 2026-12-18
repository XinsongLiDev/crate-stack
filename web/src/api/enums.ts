/**
 * 服务端稳定枚举码与展示标签映射。
 *
 * 注意：不同枚举即使 int code 重叠也必须各自维护独立映射，禁止复用。
 */

import { translate } from '@/i18n';

/** 标签渲染结果；`label` 存的是 i18n 键，渲染请走 `labelOf`。 */
export interface EnumOption {
  label: string;
  code: number;
  /** Element Plus 标签类型。 */
  type: '' | 'success' | 'warning' | 'info' | 'danger' | 'primary';
}

/** 把「code → [i18n 键, 标签类型]」映射转为选项数组。 */
function toOptions(map: Record<number, [string, EnumOption['type']]>): EnumOption[] {
  return Object.entries(map).map(([code, [label, type]]) => ({ code: Number(code), label, type }));
}

/** 仓库类型。 */
export const RepositoryKindOptions = toOptions({
  1: ['enum.repositoryKind.1', 'primary'],
  2: ['enum.repositoryKind.2', 'success']
});

/** 代理协议类型。 */
export const ProxyProtocolTypeOptions = toOptions({
  1: ['enum.proxyProtocolType.1', 'primary'],
  2: ['enum.proxyProtocolType.2', 'success']
});

/** 代理端点类型。 */
export const ProxyEndpointKindOptions = toOptions({
  1: ['enum.proxyEndpointKind.1', 'primary'],
  2: ['enum.proxyEndpointKind.2', 'success'],
  3: ['enum.proxyEndpointKind.3', 'warning'],
  4: ['enum.proxyEndpointKind.4', 'info']
});

/** 上游探测来源。 */
export const ProxyDiscoverySourceOptions = toOptions({
  1: ['enum.proxyDiscoverySource.1', 'success'],
  2: ['enum.proxyDiscoverySource.2', 'primary'],
  3: ['enum.proxyDiscoverySource.3', 'warning']
});

/** 上游探测置信度。 */
export const ProxyDiscoveryConfidenceOptions = toOptions({
  1: ['enum.proxyDiscoveryConfidence.1', 'success'],
  2: ['enum.proxyDiscoveryConfidence.2', 'warning'],
  3: ['enum.proxyDiscoveryConfidence.3', 'info']
});

/** 制品类型。 */
export const ArtifactKindOptions = toOptions({
  1: ['enum.artifactKind.1', 'primary'],
  2: ['enum.artifactKind.2', 'success'],
  3: ['enum.artifactKind.3', 'info']
});

/** 制品来源。 */
export const ArtifactSourceOptions = toOptions({
  1: ['enum.artifactSource.1', 'primary'],
  2: ['enum.artifactSource.2', 'info'],
  3: ['enum.artifactSource.3', 'success'],
  4: ['enum.artifactSource.4', 'warning'],
  5: ['enum.artifactSource.5', 'danger'],
  6: ['enum.artifactSource.6', 'info']
});

/** Crate 版本来源。 */
export const CrateVersionSourceOptions = toOptions({
  1: ['enum.crateVersionSource.1', 'danger'],
  2: ['enum.crateVersionSource.2', 'primary'],
  3: ['enum.crateVersionSource.3', 'info'],
  4: ['enum.crateVersionSource.4', 'success'],
  5: ['enum.crateVersionSource.5', 'warning'],
  6: ['enum.crateVersionSource.6', 'info']
});

/** 任务类型。 */
export const JobTypeOptions = toOptions({
  1: ['enum.jobType.1', 'primary'],
  2: ['enum.jobType.2', 'info'],
  3: ['enum.jobType.3', 'success'],
  4: ['enum.jobType.4', 'warning'],
  5: ['enum.jobType.5', 'info'],
  6: ['enum.jobType.6', 'info'],
  7: ['enum.jobType.7', 'info'],
  8: ['enum.jobType.8', 'warning'],
  9: ['enum.jobType.9', 'success'],
  10: ['enum.jobType.10', 'primary'],
  11: ['enum.jobType.11', 'warning']
});

/** 任务状态。 */
export const JobStatusOptions = toOptions({
  1: ['enum.jobStatus.1', 'info'],
  2: ['enum.jobStatus.2', 'primary'],
  3: ['enum.jobStatus.3', 'success'],
  4: ['enum.jobStatus.4', 'danger'],
  5: ['enum.jobStatus.5', 'info']
});

/** 本地扫描类型。 */
export const LocalScanTypeOptions = toOptions({
  1: ['enum.localScanType.1', 'primary'],
  2: ['enum.localScanType.2', 'success'],
  3: ['enum.localScanType.3', 'warning']
});

/** 本地扫描文件类型。 */
export const LocalScanFileTypeOptions = toOptions({
  1: ['enum.localScanFileType.1', 'primary'],
  2: ['enum.localScanFileType.2', 'success'],
  3: ['enum.localScanFileType.3', 'warning'],
  4: ['enum.localScanFileType.4', 'info'],
  5: ['enum.localScanFileType.5', 'info']
});

/** 本地扫描条目状态。 */
export const LocalScanItemStatusOptions = toOptions({
  1: ['enum.localScanItemStatus.1', 'success'],
  2: ['enum.localScanItemStatus.2', 'info'],
  3: ['enum.localScanItemStatus.3', 'danger'],
  4: ['enum.localScanItemStatus.4', 'primary'],
  5: ['enum.localScanItemStatus.5', 'primary'],
  6: ['enum.localScanItemStatus.6', 'warning']
});

/** 分片上传类型。 */
export const ChunkUploadTypeOptions = toOptions({
  5: ['enum.chunkUploadType.5', 'primary']
});

/** Rustup 快照同步模式。 */
export const RustupSnapshotModeOptions = toOptions({
  1: ['enum.rustupSnapshotMode.1', 'info'],
  2: ['enum.rustupSnapshotMode.2', 'primary'],
  3: ['enum.rustupSnapshotMode.3', 'success']
});

/** Rustup 快照状态。 */
export const RustupSnapshotStatusOptions = toOptions({
  1: ['enum.rustupSnapshotStatus.1', 'info'],
  2: ['enum.rustupSnapshotStatus.2', 'primary'],
  3: ['enum.rustupSnapshotStatus.3', 'success'],
  4: ['enum.rustupSnapshotStatus.4', 'danger']
});

/** Rustup 包文件状态。 */
export const RustupPackageFileStatusOptions = toOptions({
  1: ['enum.rustupPackageFileStatus.1', 'info'],
  2: ['enum.rustupPackageFileStatus.2', 'primary'],
  3: ['enum.rustupPackageFileStatus.3', 'success'],
  4: ['enum.rustupPackageFileStatus.4', 'danger']
});

/** Rustup 同步任务状态。 */
export const RustupSyncTaskStatusOptions = toOptions({
  1: ['enum.rustupSyncTaskStatus.1', 'info'],
  2: ['enum.rustupSyncTaskStatus.2', 'primary'],
  3: ['enum.rustupSyncTaskStatus.3', 'warning'],
  4: ['enum.rustupSyncTaskStatus.4', 'warning'],
  5: ['enum.rustupSyncTaskStatus.5', 'info'],
  6: ['enum.rustupSyncTaskStatus.6', 'success'],
  7: ['enum.rustupSyncTaskStatus.7', 'warning'],
  8: ['enum.rustupSyncTaskStatus.8', 'danger'],
  9: ['enum.rustupSyncTaskStatus.9', 'info'],
  10: ['enum.rustupSyncTaskStatus.10', 'warning']
});

/** Rustup 同步任务阶段。 */
export const RustupSyncTaskPhaseOptions = toOptions({
  1: ['enum.rustupSyncTaskPhase.1', 'info'],
  2: ['enum.rustupSyncTaskPhase.2', 'info'],
  3: ['enum.rustupSyncTaskPhase.3', 'primary'],
  4: ['enum.rustupSyncTaskPhase.4', 'warning'],
  5: ['enum.rustupSyncTaskPhase.5', 'success'],
  6: ['enum.rustupSyncTaskPhase.6', 'primary']
});

/** Rustup 同步任务动作。 */
export const RustupSyncTaskActionOptions = toOptions({
  1: ['enum.rustupSyncTaskAction.1', 'warning'],
  2: ['enum.rustupSyncTaskAction.2', 'primary'],
  3: ['enum.rustupSyncTaskAction.3', 'info'],
  4: ['enum.rustupSyncTaskAction.4', 'danger'],
  5: ['enum.rustupSyncTaskAction.5', 'warning'],
  6: ['enum.rustupSyncTaskAction.6', 'danger']
});

/** Rustup 同步文件状态。 */
export const RustupSyncFileStatusOptions = toOptions({
  1: ['enum.rustupSyncFileStatus.1', 'info'],
  2: ['enum.rustupSyncFileStatus.2', 'info'],
  3: ['enum.rustupSyncFileStatus.3', 'primary'],
  4: ['enum.rustupSyncFileStatus.4', 'warning'],
  5: ['enum.rustupSyncFileStatus.5', 'success'],
  6: ['enum.rustupSyncFileStatus.6', 'danger'],
  7: ['enum.rustupSyncFileStatus.7', 'info']
});

/** Rustup 代理选择模式。 */
export const RustupProxySelectionModeOptions = toOptions({
  1: ['enum.rustupProxySelectionMode.1', 'primary'],
  2: ['enum.rustupProxySelectionMode.2', 'warning']
});

/** 通道提升范围。 */
export const RustupChannelScopeOptions = toOptions({
  0: ['enum.rustupChannelScope.0', 'info'],
  1: ['enum.rustupChannelScope.1', 'warning']
});

/** 通道指针状态。 */
export const RustupChannelPointerStatusOptions = toOptions({
  1: ['enum.rustupChannelPointerStatus.1', 'info'],
  2: ['enum.rustupChannelPointerStatus.2', 'primary'],
  3: ['enum.rustupChannelPointerStatus.3', 'success'],
  4: ['enum.rustupChannelPointerStatus.4', 'warning']
});

/** Rustup 导出选择模式。 */
export const RustupExportSelectionModeOptions = toOptions({
  1: ['enum.rustupExportSelectionMode.1', 'primary'],
  2: ['enum.rustupExportSelectionMode.2', 'success'],
  3: ['enum.rustupExportSelectionMode.3', 'warning']
});

/** Rustup 版本链范围。 */
export const RustupVersionChainScopeOptions = toOptions({
  1: ['enum.rustupVersionChainScope.1', 'primary'],
  2: ['enum.rustupVersionChainScope.2', 'warning']
});

/** Cargo 导出产物类型（1 为离线包 zip，含多卷导出的每个卷；2 为清单 json）。 */
export const CargoExportArtifactKindOptions = toOptions({
  1: ['enum.cargoExportArtifactKind.1', 'success'],
  2: ['enum.cargoExportArtifactKind.2', 'info']
});

/** Rustup 导出产物类型。 */
export const RustupExportArtifactKindOptions = toOptions({
  1: ['enum.rustupExportArtifactKind.1', 'success'],
  2: ['enum.rustupExportArtifactKind.2', 'info'],
  3: ['enum.rustupExportArtifactKind.3', 'primary']
});

/** 代理缓存条目状态。 */
export const ProxyCacheEntryStateOptions = toOptions({
  1: ['enum.proxyCacheEntryState.1', 'success'],
  2: ['enum.proxyCacheEntryState.2', 'warning'],
  3: ['enum.proxyCacheEntryState.3', 'primary'],
  4: ['enum.proxyCacheEntryState.4', 'danger']
});

/** 代理缓存命名空间。 */
export const ProxyCacheNamespaceOptions = toOptions({
  1: ['enum.proxyCacheNamespace.1', 'info'],
  2: ['enum.proxyCacheNamespace.2', 'primary'],
  3: ['enum.proxyCacheNamespace.3', 'success'],
  4: ['enum.proxyCacheNamespace.4', 'warning'],
  5: ['enum.proxyCacheNamespace.5', 'info'],
  6: ['enum.proxyCacheNamespace.6', 'info']
});

/** rustup 缓存条目来源：1 代理缓存 / 2 快照包文件 / 3 本地 manifest。 */
export const RustupCacheSourceOptions = toOptions({
  1: ['enum.rustupCacheSource.1', 'warning'],
  2: ['enum.rustupCacheSource.2', 'success'],
  3: ['enum.rustupCacheSource.3', 'info']
});

/** rustup 缓存文件类型：1 manifest / 2 checksum / 3 archive / 4 executable / 5 other。 */
export const RustupCacheFileTypeOptions = toOptions({
  1: ['enum.rustupCacheFileType.1', 'info'],
  2: ['enum.rustupCacheFileType.2', 'info'],
  3: ['enum.rustupCacheFileType.3', 'success'],
  4: ['enum.rustupCacheFileType.4', 'warning'],
  5: ['enum.rustupCacheFileType.5', 'info']
});

/** 部署模式（Service 层配置口径）：1 auto / 2 intranet / 3 internet / 4 mixed。 */
export const DeploymentModeOptions = toOptions({
  1: ['enum.deploymentMode.1', 'primary'],
  2: ['enum.deploymentMode.2', 'info'],
  3: ['enum.deploymentMode.3', 'success'],
  4: ['enum.deploymentMode.4', 'warning']
});

/** 网络环境判定结果：0 unknown / 1 intranet / 2 internet / 3 mixed / 4 locked_offline。 */
export const NetworkEnvironmentOptions = toOptions({
  0: ['enum.networkEnvironment.0', 'info'],
  1: ['enum.networkEnvironment.1', 'info'],
  2: ['enum.networkEnvironment.2', 'success'],
  3: ['enum.networkEnvironment.3', 'warning'],
  4: ['enum.networkEnvironment.4', 'danger']
});

/** 管理端访问级别（后端 AccessLevel，0 匿名 / 1 只读 / 2 运维 / 3 超级用户）。 */
export const AccessLevelOptions = toOptions({
  0: ['enum.accessLevel.0', 'info'],
  1: ['enum.accessLevel.1', 'primary'],
  2: ['enum.accessLevel.2', 'warning'],
  3: ['enum.accessLevel.3', 'danger']
});

/** 根据 code 查找选项。 */
export function findOption(options: EnumOption[], code: number | null | undefined): EnumOption | undefined {
  if (code === null || code === undefined) {
    return undefined;
  }
  return options.find((item) => item.code === code);
}

/** 把选项自带的 i18n 键翻成当前语言文本。 */
export function textOf(option: EnumOption | undefined): string {
  return option ? translate(option.label) : '-';
}

/** 根据 code 取当前语言下的标签文本。 */
export function labelOf(options: EnumOption[], code: number | null | undefined): string {
  const option = findOption(options, code);
  if (option) {
    return translate(option.label);
  }
  return code === null || code === undefined ? '-' : String(code);
}

/** 根据 code 取标签类型。 */
export function tagTypeOf(options: EnumOption[], code: number | null | undefined): EnumOption['type'] {
  return findOption(options, code)?.type ?? 'info';
}
/** Webhook 事件类型。 */
export const WebhookEventTypeOptions = toOptions({
  1: ['enum.webhookEventType.1', 'primary'],
  2: ['enum.webhookEventType.2', 'warning'],
  3: ['enum.webhookEventType.3', 'success'],
  4: ['enum.webhookEventType.4', 'info'],
  5: ['enum.webhookEventType.5', 'danger']
});

/** Webhook 投递状态。 */
export const WebhookDeliveryStatusOptions = toOptions({
  1: ['enum.webhookDeliveryStatus.1', 'info'],
  2: ['enum.webhookDeliveryStatus.2', 'primary'],
  3: ['enum.webhookDeliveryStatus.3', 'success'],
  4: ['enum.webhookDeliveryStatus.4', 'danger']
});
