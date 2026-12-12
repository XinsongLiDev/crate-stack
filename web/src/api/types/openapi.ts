/**
 * 后端契约类型：OpenAPI 文档结构。
 */

/** OpenAPI 3.1 文档根对象，仅声明页面渲染所需的字段。 */
export interface OpenApiDocument {
  openapi: string;
  info?: OpenApiInfo;
  servers?: OpenApiServer[];
  tags?: OpenApiTag[];
  paths?: Record<string, Record<string, OpenApiOperation>>;
  components?: OpenApiComponents;
}

/** OpenAPI 文档元信息。 */
export interface OpenApiInfo {
  title?: string;
  description?: string;
  version?: string;
}

/** OpenAPI 服务地址。 */
export interface OpenApiServer {
  url: string;
  description?: string;
}

/** OpenAPI 分组。 */
export interface OpenApiTag {
  name: string;
  description?: string;
}

/** OpenAPI 组件容器。 */
export interface OpenApiComponents {
  schemas?: Record<string, OpenApiSchema>;
  securitySchemes?: Record<string, OpenApiSecurityScheme>;
}

/** OpenAPI 安全方案。 */
export interface OpenApiSecurityScheme {
  type?: string;
  scheme?: string;
  in?: string;
  name?: string;
  description?: string;
}

/** OpenAPI 单个操作（一个「路径 + 方法」）。 */
export interface OpenApiOperation {
  tags?: string[];
  summary?: string;
  description?: string;
  operationId?: string;
  parameters?: OpenApiParameter[];
  requestBody?: OpenApiRequestBody;
  responses?: Record<string, OpenApiResponse>;
}

/** OpenAPI 参数：path / query / header / cookie。 */
export interface OpenApiParameter {
  name: string;
  in: string;
  description?: string;
  required?: boolean;
  schema?: OpenApiSchema;
}

/** OpenAPI 请求体。 */
export interface OpenApiRequestBody {
  description?: string;
  required?: boolean;
  content?: Record<string, OpenApiMediaType>;
}

/** OpenAPI 响应。 */
export interface OpenApiResponse {
  description?: string;
  content?: Record<string, OpenApiMediaType>;
}

/** OpenAPI 媒体类型，仅含 schema。 */
export interface OpenApiMediaType {
  schema?: OpenApiSchema;
}

/** OpenAPI schema 子集：覆盖本项目文档实际用到的 type/format/items/properties/$ref。 */
export interface OpenApiSchema {
  type?: string;
  format?: string;
  title?: string;
  description?: string;
  items?: OpenApiSchema;
  properties?: Record<string, OpenApiSchema>;
  required?: string[];
  $ref?: string;
  enum?: unknown[];
  default?: unknown;
  oneOf?: OpenApiSchema[];
  anyOf?: OpenApiSchema[];
  allOf?: OpenApiSchema[];
}
