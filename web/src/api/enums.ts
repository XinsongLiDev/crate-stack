/**
 * 服务端稳定枚举码与展示标签映射。
 *
 * 注意：不同枚举即使 int code 重叠也必须各自维护独立映射，禁止复用。
 */

/** 标签渲染结果。 */
export interface EnumOption {
  label: string;
  code: number;
  /** Element Plus 标签类型。 */
  type: '' | 'success' | 'warning' | 'info' | 'danger' | 'primary';
}

function toOptions(map: Record<number, [string, EnumOption['type']]>): EnumOption[] {
  return Object.entries(map).map(([code, [label, type]]) => ({ code: Number(code), label, type }));
}

/** 仓库类型。 */
export const RepositoryKindOptions = toOptions({
  1: ['Cargo 仓库', 'primary'],
  2: ['Rustup 仓库', 'success']
});

/** 代理协议类型。 */
export const ProxyProtocolTypeOptions = toOptions({
  1: ['Cargo', 'primary'],
  2: ['Rustup', 'success']
});

/** 代理端点类型。 */
export const ProxyEndpointKindOptions = toOptions({
  1: ['Cargo 索引', 'primary'],
  2: ['Cargo 包下载', 'success'],
  3: ['Rustup dist', 'warning'],
  4: ['Rustup update', 'info']
});

/** 上游探测来源。 */
export const ProxyDiscoverySourceOptions = toOptions({
  1: ['预设', 'success'],
  2: ['Cargo 配置', 'primary'],
  3: ['约定推断', 'warning']
});

/** 上游探测置信度。 */
export const ProxyDiscoveryConfidenceOptions = toOptions({
  1: ['高', 'success'],
  2: ['中', 'warning'],
  3: ['低', 'info']
});

/** 制品类型。 */
export const ArtifactKindOptions = toOptions({
  1: ['Cargo crate', 'primary'],
  2: ['Rustup 文件', 'success'],
  3: ['导出包', 'info']
});

/** 制品来源。 */
export const ArtifactSourceOptions = toOptions({
  1: ['网页上传', 'primary'],
  2: ['CLI 上传', 'info'],
  3: ['代理缓存', 'success'],
  4: ['同步', 'warning'],
  5: ['Cargo 发布', 'danger'],
  6: ['本地扫描', 'info']
});

/** Crate 版本来源。 */
export const CrateVersionSourceOptions = toOptions({
  1: ['Cargo 发布', 'danger'],
  2: ['网页上传', 'primary'],
  3: ['CLI 上传', 'info'],
  4: ['代理缓存', 'success'],
  5: ['同步', 'warning'],
  6: ['本地扫描', 'info']
});

/** 任务类型。 */
export const JobTypeOptions = toOptions({
  1: ['Rustup 同步', 'primary'],
  2: ['Cargo 代理预热', 'info'],
  3: ['导入', 'success'],
  4: ['导出', 'warning'],
  5: ['本地导入扫描', 'info'],
  6: ['元数据重建', 'info'],
  7: ['存储对账', 'info'],
  8: ['Cargo 导出', 'warning']
});

/** 任务状态。 */
export const JobStatusOptions = toOptions({
  1: ['等待中', 'info'],
  2: ['执行中', 'primary'],
  3: ['成功', 'success'],
  4: ['失败', 'danger'],
  5: ['已取消', 'info']
});

/** 本地扫描类型。 */
export const LocalScanTypeOptions = toOptions({
  1: ['导入收件箱', 'primary'],
  2: ['重建元数据', 'success'],
  3: ['存储对账', 'warning']
});

/** 本地扫描文件类型。 */
export const LocalScanFileTypeOptions = toOptions({
  1: ['Cargo crate', 'primary'],
  2: ['Cargo 仓库包', 'success'],
  3: ['Rustup 文件', 'warning'],
  4: ['Rustup 仓库包', 'info'],
  5: ['元数据记录', 'info']
});

/** 本地扫描条目状态。 */
export const LocalScanItemStatusOptions = toOptions({
  1: ['已导入', 'success'],
  2: ['已跳过', 'info'],
  3: ['失败', 'danger'],
  4: ['已移动', 'primary'],
  5: ['已复制', 'primary'],
  6: ['已删除', 'warning']
});

/** 分片上传类型。 */
export const ChunkUploadTypeOptions = toOptions({
  5: ['仓库包', 'primary']
});

/** Rustup 快照同步模式。 */
export const RustupSnapshotModeOptions = toOptions({
  1: ['仅元数据', 'info'],
  2: ['选中组件', 'primary'],
  3: ['全量', 'success']
});

/** Rustup 快照状态。 */
export const RustupSnapshotStatusOptions = toOptions({
  1: ['等待中', 'info'],
  2: ['同步中', 'primary'],
  3: ['成功', 'success'],
  4: ['失败', 'danger']
});

/** Rustup 包文件状态。 */
export const RustupPackageFileStatusOptions = toOptions({
  1: ['等待中', 'info'],
  2: ['下载中', 'primary'],
  3: ['已下载', 'success'],
  4: ['失败', 'danger']
});

/** Rustup 同步任务状态。 */
export const RustupSyncTaskStatusOptions = toOptions({
  1: ['等待中', 'info'],
  2: ['执行中', 'primary'],
  3: ['已暂停', 'warning'],
  4: ['停止中', 'warning'],
  5: ['已停止', 'info'],
  6: ['成功', 'success'],
  7: ['部分失败', 'warning'],
  8: ['失败', 'danger'],
  9: ['已取消', 'info'],
  10: ['取消中', 'warning']
});

/** Rustup 同步任务阶段。 */
export const RustupSyncTaskPhaseOptions = toOptions({
  1: ['元数据', 'info'],
  2: ['计划', 'info'],
  3: ['下载', 'primary'],
  4: ['校验', 'warning'],
  5: ['已完成', 'success']
});

/** Rustup 同步任务动作。 */
export const RustupSyncTaskActionOptions = toOptions({
  1: ['暂停', 'warning'],
  2: ['继续', 'primary'],
  3: ['停止', 'info'],
  4: ['取消', 'danger'],
  5: ['重试失败', 'warning'],
  6: ['删除', 'danger']
});

/** Rustup 同步文件状态。 */
export const RustupSyncFileStatusOptions = toOptions({
  1: ['等待中', 'info'],
  2: ['排队中', 'info'],
  3: ['下载中', 'primary'],
  4: ['已暂停', 'warning'],
  5: ['已下载', 'success'],
  6: ['失败', 'danger'],
  7: ['已跳过', 'info']
});

/** Rustup 代理选择模式。 */
export const RustupProxySelectionModeOptions = toOptions({
  1: ['自动', 'primary'],
  2: ['指定', 'warning']
});

/** 通道指针状态。 */
export const RustupChannelPointerStatusOptions = toOptions({
  1: ['已发现', 'info'],
  2: ['镜像中', 'primary'],
  3: ['就绪', 'success'],
  4: ['已提升', 'warning']
});

/** Rustup 导出选择模式。 */
export const RustupExportSelectionModeOptions = toOptions({
  1: ['全部', 'primary'],
  2: ['指定版本', 'success'],
  3: ['通道指针', 'warning']
});

/** Rustup 版本链范围。 */
export const RustupVersionChainScopeOptions = toOptions({
  1: ['完整版本链', 'primary'],
  2: ['仅选中版本', 'warning']
});

/** Cargo 导出产物类型（1 为离线包 zip，含多卷导出的每个卷；2 为清单 json）。 */
export const CargoExportArtifactKindOptions = toOptions({
  1: ['离线包 zip', 'success'],
  2: ['清单 json', 'info']
});

/** Rustup 导出产物类型。 */
export const RustupExportArtifactKindOptions = toOptions({
  1: ['单卷 tar', 'success'],
  2: ['多卷清单', 'info'],
  3: ['分卷 tar', 'primary']
});

/** 代理缓存条目状态。 */
export const ProxyCacheEntryStateOptions = toOptions({
  1: ['就绪', 'success'],
  2: ['陈旧', 'warning'],
  3: ['重新校验', 'primary'],
  4: ['无效', 'danger']
});

/** 代理缓存命名空间。 */
export const ProxyCacheNamespaceOptions = toOptions({
  1: ['通用', 'info'],
  2: ['Cargo 索引', 'primary'],
  3: ['Cargo crate', 'success'],
  4: ['Rustup dist', 'warning'],
  5: ['Rustup update', 'info'],
  6: ['Rustup manifest', 'info']
});

/** 部署模式（Service 层配置口径）：1 auto / 2 intranet / 3 internet / 4 mixed。 */
export const DeploymentModeOptions = toOptions({
  1: ['自动判定', 'primary'],
  2: ['内网', 'info'],
  3: ['互联网', 'success'],
  4: ['混合', 'warning']
});

/** 网络环境判定结果：0 unknown / 1 intranet / 2 internet / 3 mixed / 4 locked_offline。 */
export const NetworkEnvironmentOptions = toOptions({
  0: ['未知', 'info'],
  1: ['内网', 'info'],
  2: ['互联网', 'success'],
  3: ['混合', 'warning'],
  4: ['离线锁定', 'danger']
});

/** 管理端访问级别（后端 AccessLevel，0 匿名 / 1 只读 / 2 运维 / 3 超级用户）。 */
export const AccessLevelOptions = toOptions({
  0: ['匿名', 'info'],
  1: ['只读', 'primary'],
  2: ['运维', 'warning'],
  3: ['超级用户', 'danger']
});

/** 根据 code 查找选项。 */
export function findOption(options: EnumOption[], code: number | null | undefined): EnumOption | undefined {
  if (code === null || code === undefined) {
    return undefined;
  }
  return options.find((item) => item.code === code);
}

/** 根据 code 取标签文本。 */
export function labelOf(options: EnumOption[], code: number | null | undefined): string {
  return findOption(options, code)?.label ?? (code === null || code === undefined ? '-' : String(code));
}

/** 根据 code 取标签类型。 */
export function tagTypeOf(options: EnumOption[], code: number | null | undefined): EnumOption['type'] {
  return findOption(options, code)?.type ?? 'info';
}
/** Webhook 事件类型。 */
export const WebhookEventTypeOptions = toOptions({
  1: ['crate 发布', 'primary'],
  2: ['crate 版本 yank', 'warning'],
  3: ['crate 版本 unyank', 'success'],
  4: ['owner 新增', 'info'],
  5: ['owner 移除', 'danger']
});

/** Webhook 投递状态。 */
export const WebhookDeliveryStatusOptions = toOptions({
  1: ['待投递', 'info'],
  2: ['投递中', 'primary'],
  3: ['成功', 'success'],
  4: ['失败', 'danger']
});
