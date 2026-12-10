import { get } from './http';
import type { OpenApiDocument } from './types';

/** 后端 OpenAPI 文档的同源绝对路径，用于直接抓取与复制链接。 */
export const OPENAPI_ABSOLUTE_PATH = '/api/openapi.json';

/** 后端 Swagger UI 路径：必须带尾斜杠，否则页面内的相对静态资源会解析到站点根目录。 */
export const SWAGGER_UI_PATH = '/swagger-ui/';

/** 响应不是 OpenAPI 文档时抛出的稳定错误标识，由页面映射成可读文案。 */
export const INVALID_DOCUMENT_ERROR = 'INVALID_OPENAPI_DOCUMENT';

/**
 * 拉取 OpenAPI 文档。
 *
 * 优先走 `VITE_APP_BASE_API` 前缀（开发态 /dev-api/openapi.json 由 Vite 代理改写为
 * /api/openapi.json），失败后回退到同源绝对路径，因此反向代理没有做前缀改写时仍可打开。
 * 回退请求必须把 `baseURL` 置空，否则 axios 会把绝对路径再拼到 `VITE_APP_BASE_API` 后面
 * （变成 /dev-api/api/openapi.json）。两次请求都关闭全局错误提示，由页面自行展示失败原因。
 */
export async function fetchOpenApiDocument(): Promise<OpenApiDocument> {
  try {
    return assertDocument(await get<OpenApiDocument>('/openapi.json', undefined, { skipErrorMessage: true }));
  } catch {
    const fallback = await get<OpenApiDocument>(OPENAPI_ABSOLUTE_PATH, undefined, {
      baseURL: '',
      skipErrorMessage: true
    });
    return assertDocument(fallback);
  }
}

/**
 * 校验响应确实是 OpenAPI 文档。
 *
 * 前缀未做反代改写时，请求会落到 SPA 回退并拿到 `index.html`（HTTP 200 的字符串），
 * 此时必须抛错让调用方回退或展示失败，否则页面只会静默显示 0 个端点。
 */
function assertDocument(value: unknown): OpenApiDocument {
  const document = value as OpenApiDocument | undefined;
  if (!document || typeof document !== 'object' || !document.paths || !document.openapi) {
    throw new Error(INVALID_DOCUMENT_ERROR);
  }
  return document;
}
