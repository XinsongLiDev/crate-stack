import type { OpenApiDocument, OpenApiOperation, OpenApiSchema } from '@/api/types';

/** HTTP 方法展示顺序，与后端路由注册顺序一致。 */
export const HTTP_METHOD_ORDER = ['get', 'post', 'put', 'patch', 'delete', 'head', 'options'];

/** 把 `paths` 的「路径 × 方法」摊平成列表项。 */
export interface OpenApiEndpoint {
  /** 唯一键，形如 `GET /api/health`。 */
  key: string;
  /** 大写方法名。 */
  method: string;
  /** 原始路径模板，例如 `/api/cargo/{registry_code}/api/v1/crates`。 */
  path: string;
  /** 第一个 tag；文档未声明时为空串。 */
  tag: string;
  operation: OpenApiOperation;
}

/** schema 字段行，供抽屉里的字段表格渲染。 */
export interface OpenApiField {
  name: string;
  /** 展示用类型文本，例如 `string`、`AdminRoleView[]`。 */
  type: string;
  required: boolean;
  description: string;
}

/** 组件 schema 的 `$ref` 前缀。 */
const SCHEMA_REF_PREFIX = '#/components/schemas/';

/** 从 `$ref` 里取出模型名；非组件引用原样返回。 */
export function schemaRefName(ref?: string): string {
  if (!ref) {
    return '';
  }
  return ref.startsWith(SCHEMA_REF_PREFIX) ? ref.slice(SCHEMA_REF_PREFIX.length) : ref;
}

/** 按 `$ref` 在 `components.schemas` 里查模型定义。 */
export function schemaByRef(document: OpenApiDocument, ref?: string): OpenApiSchema | undefined {
  const name = schemaRefName(ref);
  if (!name || !ref?.startsWith(SCHEMA_REF_PREFIX)) {
    return undefined;
  }
  return document.components?.schemas?.[name];
}

/** 沿 `$ref` 解引用，最多跟随 8 层，避免异常文档造成死循环。 */
export function resolveSchema(document: OpenApiDocument, schema?: OpenApiSchema): OpenApiSchema | undefined {
  let current = schema;
  for (let depth = 0; current?.$ref && depth < 8; depth += 1) {
    current = schemaByRef(document, current.$ref);
  }
  return current;
}

/** 生成 schema 的简短类型文本；`$ref` 直接展示模型名，数组展示为 `元素类型[]`。 */
export function describeSchema(schema?: OpenApiSchema, depth = 0): string {
  if (!schema || depth > 4) {
    return '';
  }
  if (schema.$ref) {
    return schemaRefName(schema.$ref);
  }
  if (schema.type === 'array') {
    const inner = describeSchema(schema.items, depth + 1);
    return inner ? `${inner}[]` : 'array';
  }
  const union = schema.oneOf ?? schema.anyOf ?? schema.allOf;
  if (union?.length) {
    return union
      .map((item) => describeSchema(item, depth + 1))
      .filter(Boolean)
      .join(' | ');
  }
  if (schema.type) {
    return schema.format ? `${schema.type}(${schema.format})` : schema.type;
  }
  if (schema.properties) {
    return 'object';
  }
  return '';
}

/** 展开 schema 的一层字段；非对象或无 `properties` 时返回空数组。 */
export function listFields(document: OpenApiDocument, schema?: OpenApiSchema): OpenApiField[] {
  const resolved = resolveSchema(document, schema);
  const properties = resolved?.properties;
  if (!properties) {
    return [];
  }
  const required = new Set(resolved?.required ?? []);
  return Object.entries(properties).map(([name, value]) => ({
    name,
    type: describeSchema(value),
    required: required.has(name),
    description: value?.description ?? ''
  }));
}


/** 展平后的 schema 字段行，`depth` 用于缩进展示嵌套模型。 */
export interface OpenApiFlatField extends OpenApiField {
  depth: number;
}

/**
 * 展平 schema 的字段树，便于用单张表格渲染嵌套模型。
 *
 * `maxDepth` 限制向下展开的层数；同一 `$ref` 在一条链上只展开一次，避免自引用模型死循环。
 */
export function flattenSchemaFields(
  document: OpenApiDocument,
  schema?: OpenApiSchema,
  maxDepth = 2
): OpenApiFlatField[] {
  const rows: OpenApiFlatField[] = [];
  const walk = (current: OpenApiSchema | undefined, depth: number, seen: Set<string>): void => {
    if (depth > maxDepth) {
      return;
    }
    const resolved = resolveSchema(document, current);
    if (!resolved?.properties) {
      return;
    }
    const required = new Set(resolved.required ?? []);
    for (const [name, value] of Object.entries(resolved.properties)) {
      if (!value) {
        continue;
      }
      rows.push({
        name,
        type: describeSchema(value),
        required: required.has(name),
        description: value.description ?? '',
        depth
      });
      const refName = schemaRefName(value.$ref);
      if (refName && value.$ref?.startsWith(SCHEMA_REF_PREFIX)) {
        if (seen.has(refName)) {
          continue;
        }
        walk(value, depth + 1, new Set([...seen, refName]));
        continue;
      }
      if (value.type === 'array' && value.items?.$ref) {
        const itemRef = schemaRefName(value.items.$ref);
        if (itemRef && !seen.has(itemRef)) {
          walk(value.items, depth + 1, new Set([...seen, itemRef]));
        }
        continue;
      }
      if (value.properties) {
        walk(value, depth + 1, seen);
      }
    }
  };
  walk(schema, 0, new Set([schemaRefName(schema?.$ref)].filter(Boolean) as string[]));
  return rows;
}

/** 收集全部端点，按文档 tag 顺序、路径、方法顺序排序。 */
export function collectEndpoints(document: OpenApiDocument): OpenApiEndpoint[] {
  const tagOrder = new Map<string, number>();
  (document.tags ?? []).forEach((tag, index) => tagOrder.set(tag.name, index));

  const endpoints: OpenApiEndpoint[] = [];
  for (const [path, item] of Object.entries(document.paths ?? {})) {
    for (const [method, operation] of Object.entries(item ?? {})) {
      const normalized = method.toLowerCase();
      if (!HTTP_METHOD_ORDER.includes(normalized)) {
        continue;
      }
      endpoints.push({
        key: `${normalized} ${path}`,
        method: normalized.toUpperCase(),
        path,
        tag: operation?.tags?.[0] ?? '',
        operation: operation ?? {}
      });
    }
  }

  endpoints.sort((left, right) => {
    const leftOrder = tagOrder.get(left.tag) ?? Number.MAX_SAFE_INTEGER;
    const rightOrder = tagOrder.get(right.tag) ?? Number.MAX_SAFE_INTEGER;
    if (leftOrder !== rightOrder) {
      return leftOrder - rightOrder;
    }
    if (left.path !== right.path) {
      return left.path.localeCompare(right.path);
    }
    return HTTP_METHOD_ORDER.indexOf(left.method.toLowerCase()) - HTTP_METHOD_ORDER.indexOf(right.method.toLowerCase());
  });
  return endpoints;
}
