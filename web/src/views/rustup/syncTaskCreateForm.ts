/** rustup 同步任务表单的纯函数部分：平台目录合并、平台角色拆分与提交体组装。 */
import type {
  CreateRustupSyncRequest,
  ProxyRepositoryResponse,
  RustupGroupResponse,
  RustupPlatformResponse,
  RustupSnapshotResponse,
  RustupSyncTaskLiveResponse,
  RustupVersionPlatformsResponse
} from '@/api/types';
import { CUSTOM_COMPONENT_SCOPE } from './componentScope';

export interface PlatformScope {
  hosts: string[];
  targets: string[];
}

/** 表单默认值：新建或重置后统一从这里取。 */
export function createSyncTaskForm(): CreateRustupSyncRequest {
  return {
    channel: 'stable',
    version: '',
    mode: 2,
    includeRustup: true,
    components: [],
    proxySelectionMode: 1,
    proxyRepositoryIds: []
  };
}

/** 将表单恢复为默认值（保留 reactive 对象引用）。 */
export function resetSyncTaskForm(form: CreateRustupSyncRequest): void {
  form.channel = 'stable';
  form.version = '';
  form.mode = 2;
  form.includeRustup = true;
  form.components = [];
  form.proxySelectionMode = 1;
  form.proxyRepositoryIds = [];
}

/** 当前平台目录应解析的版本键：补拉固定版本；新建任务优先指定版本，否则按通道解析。 */
export function resolveVersionPlatformKey(
  supplementMode: boolean,
  version: string | undefined,
  channel: string | undefined
): string {
  const trimmedVersion = (version ?? '').trim();
  if (supplementMode) {
    return trimmedVersion;
  }
  return trimmedVersion || (channel ?? '').trim();
}

/** 只保留版本平台目录中仍可用的已选平台。 */
export function filterAllowedPlatformSelection(
  selection: string[],
  options: RustupPlatformResponse[]
): string[] {
  const allowed = new Set(options.map((item) => item.triple));
  return selection.filter((triple) => allowed.has(triple));
}

/** 筛出可作为 rustup 代理的仓库：启用且协议包含 rustup。 */
export function filterRustupProxyRepositories(
  items: ProxyRepositoryResponse[],
  rustupProtocolCode = 2
): ProxyRepositoryResponse[] {
  return items.filter((item) => item.enabled && item.protocolTypes.includes(rustupProtocolCode));
}

/** 代理仓库下拉的展示文案：名称 + 编码。 */
export function proxyRepositoryLabel(item: ProxyRepositoryResponse): string {
  return `${item.name} · ${item.code}`;
}

/** 快照补拉时由源快照派生的表单状态。 */
export interface SnapshotSupplementState {
  sourceSyncMode: number;
  version: string;
  mode: number;
  includeRustup: boolean;
}

/** 用源快照派生补拉表单状态；快照范围由后端合并，这里只确定版本、模式与基础开关。 */
export function snapshotSupplementState(
  snapshot: Pick<RustupSnapshotResponse, 'syncMode' | 'version'>
): SnapshotSupplementState {
  const sourceSyncMode = Number(snapshot.syncMode ?? 2);
  return {
    sourceSyncMode,
    version: snapshot.version ?? '',
    mode: sourceSyncMode === 3 ? 3 : 2,
    includeRustup: false
  };
}

/** 任务补拉时由实时视图派生的表单状态。 */
export interface TaskSupplementState extends SnapshotSupplementState {
  platformSelection: string[];
  componentScope: string;
  components: string[];
  proxySelectionMode: number;
  proxyRepositoryIds: number[];
}

/** 按组件组匹配源任务组件集合；匹配到组件组时清空自定义组件，否则回退 custom。 */
export function resolveSupplementComponentScope(
  components: string[],
  componentGroups: RustupGroupResponse[]
): { componentScope: string; components: string[] } {
  const matchedGroup = componentGroups.find((group) => sameComponentSet(group.values ?? [], components));
  if (matchedGroup) {
    return { componentScope: matchedGroup.name, components: [] };
  }
  return { componentScope: CUSTOM_COMPONENT_SCOPE, components: [...components] };
}

/** 用源任务范围派生补拉表单状态。 */
export function taskSupplementState(
  live: RustupSyncTaskLiveResponse,
  componentGroups: RustupGroupResponse[]
): TaskSupplementState {
  const task = live.task;
  const sourceSyncMode = Number(task.syncMode);
  const components = [...(live.components ?? [])];
  const scope = resolveSupplementComponentScope(components, componentGroups);
  return {
    sourceSyncMode,
    version: task.resolvedVersion ?? task.requestedVersion ?? '',
    mode: sourceSyncMode === 3 ? 3 : 2,
    includeRustup: Boolean(task.includeRustup),
    platformSelection: [...new Set([...(live.hostTriples ?? []), ...(live.targetTriples ?? [])])],
    componentScope: scope.componentScope,
    components: scope.components,
    proxySelectionMode: Number(task.proxySelectionMode ?? 1),
    proxyRepositoryIds: [...(live.proxyRepositoryIds ?? [])]
  };
}

/** 选定范围模式提交/预检前，版本平台目录是否已成功可用。 */
export function isPlatformCatalogReady(state: {
  mode: number | undefined;
  loading: boolean;
  error: boolean;
  ready: boolean;
  optionCount: number;
}): boolean {
  if (state.mode !== 2) {
    return true;
  }
  return !state.loading && !state.error && state.ready && state.optionCount > 0;
}

/** 选定指定代理模式时必须至少选一个代理仓库。 */
export function isProxySelectionValid(
  form: Pick<CreateRustupSyncRequest, 'proxySelectionMode' | 'proxyRepositoryIds'>
): boolean {
  return form.proxySelectionMode !== 2 || (form.proxyRepositoryIds ?? []).length > 0;
}

/** 构造全局目录缺失时的平台展示兜底（退化为 triple 拆解）。 */
export function fallbackPlatform(triple: string): RustupPlatformResponse {
  const parts = triple.split('-');
  const arch = parts[0] || triple;
  const system = parts[1] || 'unknown';
  const environment = parts.slice(2).join('-') || 'unknown';
  return {
    triple,
    arch,
    system,
    systemLabel: system,
    environment,
    environmentLabel: environment,
    rustupInit: false
  };
}

/** 把版本平台目录响应合并成带 host/target 角色的平台候选项。 */
export function buildVersionPlatformOptions(
  view: RustupVersionPlatformsResponse,
  catalogPlatformIndex: Map<string, RustupPlatformResponse>
): RustupPlatformResponse[] {
  const hosts = new Map(view.hostPlatforms.filter((item) => item.available !== false).map((item) => [item.triple, item]));
  const targets = new Map(view.targetPlatforms.filter((item) => item.available !== false).map((item) => [item.triple, item]));
  const triples = [...new Set([...targets.keys(), ...hosts.keys()])].sort();
  return triples.map((triple) => {
    const base = catalogPlatformIndex.get(triple) ?? fallbackPlatform(triple);
    const host = hosts.get(triple);
    const target = targets.get(triple);
    return {
      ...base,
      hostAvailable: Boolean(host),
      targetAvailable: Boolean(target) || Boolean(host),
      components: [...new Set([...(host?.components ?? []), ...(target?.components ?? [])])].sort()
    };
  });
}

/** 按平台角色拆分当前选择：主机同时计入 target，交叉目标只计入 target。 */
export function buildPlatformScope(
  platformOptions: RustupPlatformResponse[],
  platformSelection: string[]
): PlatformScope {
  const index = new Map(platformOptions.map((item) => [item.triple, item]));
  const hosts: string[] = [];
  const targets: string[] = [];
  for (const triple of platformSelection) {
    const item = index.get(triple);
    if (!item) continue;
    if (item.hostAvailable) hosts.push(triple);
    if (item.targetAvailable || item.hostAvailable) targets.push(triple);
  }
  return { hosts, targets };
}

/** 当前只选了交叉目标平台、没有选择主机平台。 */
export function isTargetOnlySelection(
  platformOptions: RustupPlatformResponse[],
  platformSelection: string[]
): boolean {
  if (platformSelection.length === 0) {
    return false;
  }
  const index = new Map(platformOptions.map((item) => [item.triple, item]));
  return !platformSelection.some((triple) => index.get(triple)?.hostAvailable === true);
}

/** 比较两组组件（忽略空值、顺序与重复项）。 */
export function sameComponentSet(left: string[], right: string[]): boolean {
  const a = [...new Set(left.map((item) => item.trim()).filter(Boolean))].sort();
  const b = [...new Set(right.map((item) => item.trim()).filter(Boolean))].sort();
  return a.length === b.length && a.every((item, index) => item === b[index]);
}

/** 组装补拉请求体；快照补拉与任务补拉共用同一协议形状。 */
export function buildSupplementRequest(
  form: CreateRustupSyncRequest,
  scope: PlatformScope,
  components: string[]
): CreateRustupSyncRequest {
  const proxyIds = form.proxyRepositoryIds ?? [];
  return {
    version: form.version || undefined,
    mode: form.mode,
    includeRustup: form.includeRustup,
    components,
    hostTriples: scope.hosts,
    targetTriples: scope.targets,
    proxySelectionMode: form.proxySelectionMode,
    proxyRepositoryIds: form.proxySelectionMode === 2 ? proxyIds : []
  };
}

/** 组装新建同步任务请求体，单一平台选择按角色拆分为 Host 与 Target。 */
export function buildCreateRequest(
  form: CreateRustupSyncRequest,
  scope: PlatformScope,
  components: string[]
): CreateRustupSyncRequest {
  const proxyIds = form.proxyRepositoryIds ?? [];
  return {
    ...form,
    components,
    hostTriples: scope.hosts,
    targetTriples: scope.targets,
    proxyRepositoryIds: form.proxySelectionMode === 2 ? proxyIds : []
  };
}
