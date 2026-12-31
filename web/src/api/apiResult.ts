/** 判断响应体是否为普通接口的统一响应包装（Cargo 协议与二进制流除外）。 */
export function isApiResult(body: unknown): body is import('./types').ApiResult<unknown> {
  if (!body || typeof body !== 'object') {
    return false;
  }
  const payload = body as Record<string, unknown>;
  return (
    typeof payload.code === 'string' &&
    typeof payload.message === 'string' &&
    typeof payload.requestId === 'string' &&
    typeof payload.timestamp === 'string'
  );
}
