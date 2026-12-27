/** rustup 同步任务表单的纯函数部分：平台目录合并、平台角色拆分与提交体组装。 */
import type {
  CreateRustupSyncRequest,
  RustupPlatformResponse,
  RustupVersionPlatformsResponse
} from '@/api/types';

export interface PlatformScope {
  hosts: string[];
  targets: string[];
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
