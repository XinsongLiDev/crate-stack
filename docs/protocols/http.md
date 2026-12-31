# HTTP 协议约定

## 本文档回答什么

所有对外 HTTP 接口的通用约定：响应包装、分页、错误模型、请求链路、下载语义。

## 统一响应

普通 JSON 接口返回：

~~~json
{
  "code": "OK",
  "message": "操作成功",
  "requestId": "9f1c2a5e-...",
  "timestamp": "2026-11-28T12:00:00Z",
  "data": {}
}
~~~

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `code` | string | 成功固定 `OK`；失败为 [errors.md](errors.md) 中的 5 位数值错误码（以字符串传输） |
| `message` | string | 成功固定「操作成功」；失败为可读说明，不保证稳定 |
| `requestId` | string | 请求链路 ID，与响应头 `X-Request-Id` 一致 |
| `timestamp` | RFC 3339 | 服务端生成时间，UTC |
| `data` | any | 业务载荷，失败时为 `null`（序列化时省略空值） |

失败响应同样使用该结构，HTTP 状态码取自错误码的默认状态。

## 分页

~~~json
{
  "items": [],
  "page": 1,
  "size": 20,
  "total": 0,
  "hasNext": false
}
~~~

- `page` 从 **1** 开始，`size` 默认 20。
- `hasNext` 由 `page * size < total` 计算，客户端不得自行推断。
- 分页对象放在统一响应的 `data` 字段内。

## 请求链路 ID

- 入站若带 `X-Request-Id` 且格式合法则沿用：去除首尾空白后长度为 1–128 字节，且仅含 ASCII 字母、数字、`-`、`_`、`.`；空白、超长或含其它字符时服务端重新生成 UUID v4。
- 该 ID 必须：
  - 注入到响应体 `requestId` 与响应头 `X-Request-Id`
  - 写入 `tracing` span，供日志关联
- 在认证失败、限流、解析失败等**所有**统一 JSON 响应中携带
 - `Json` / `Query` / `Path` 等提取器拒绝的请求统一转换为项目错误模型：管理端接口返回统一 `ApiResult`（错误码 `40008`，保留原始 4xx 状态码如 400/413/415/422，`requestId` 与响应头一致），Cargo 协议接口返回原生 `{"errors":[{"detail":"..."}]}` 并保留原始状态码；不再直接暴露 Axum 纯文本 400/415/422 响应
- 中间件顺序：requestId → 访问日志 → CORS → 认证 → 路由。
- CORS 默认关闭；需要浏览器跨域时在 `[server.cors].allowed_origins` 显式配置来源白名单（见 `docs/protocols/config.md`），禁止使用通配符或 permissive 配置。

## 文件下载

- 直接返回二进制流，不使用统一 JSON 包装。
- 必须设置 `Content-Length`、`ETag`（内容 SHA-256）、`Last-Modified`。
- 大文件必须支持单段 `Range` 请求，返回 `206` 与 `Content-Range`；语法合法但区间全部超出文件范围时返回 `416` 与 `Content-Range: bytes */<size>`。非 `bytes` 单位、语法非法或一次请求多段区间按 RFC 9110 忽略 `Range`，返回完整内容 `200`。
- 支持 `If-None-Match` / `If-Modified-Since` 协商缓存，命中返回 `304`。
- 下载失败（文件缺失等）仍返回统一 JSON 错误体。

## 文件上传

- 单文件上传使用 `multipart/form-data`。
- 大文件使用分片会话：`POST /api/chunk-uploads` 建会话 → 逐片 `POST /api/chunk-uploads/{uploadId}/chunks/{chunkIndex}` → `POST .../complete` 合并。
- 分片按 `chunkIndex` 幂等，重复上传同一片覆盖而非报错。
- 上传过程中不得把整文件读入内存，必须流式落盘。

## Cargo 客户端兼容

`/api/cargo/{registry}/...` 下的接口必须满足 Cargo 客户端协议：

- 索引与下载成功时返回 Cargo 期望的原始内容，**不套**统一 JSON 包装。
- 错误必须返回 Cargo 错误模型：

~~~json
{ "errors": [{ "detail": "..." }] }
~~~

- 认证失败返回 `403` 并带 `WWW-Authenticate: Cargo login_url="..."`（Cargo token 无效与缺少认证信息合并为数值码 `40302`，HTTP 状态 403）。
- 明确判定无效的 Cargo token 会按 SHA-256 摘要写入进程内负缓存（有效期 10 秒、最多 1024 条），TTL 内重复携带同一无效 token 直接返回 403 而不再查库；数据库错误不缓存，有效 token 校验通过时清除对应项。撤销 token 仍在下一次请求立即生效。

## 统一 JSON 的豁免范围

以下两类响应**不套**统一响应结构，它们由协议或 HTTP 标准本身规定正文格式，`requestId` 只出现在响应头 `X-Request-Id` 与访问日志中：

- **Cargo 协议错误**（`/api/cargo/{registry}/...`）：正文固定为 `{"errors":[{"detail":"..."}]}`，`detail` 内带稳定数值码（如 `40302`），不再附加 `code` / `requestId` / `timestamp` 字段——Cargo 客户端不解析这些字段，多塞字段只会破坏兼容性。定位请求请用响应头 `X-Request-Id`。
- **文件下载的 `416` 响应**：正文为空，语义由 `Content-Range: bytes */<size>` 与 `Accept-Ranges: bytes` 表达，并同样带 `ETag` / `Last-Modified`。这是 RFC 9110 规定的 Range 不可满足响应，返回 JSON 错误体会让客户端误判为服务端故障。

其余所有失败响应（含下载失败、鉴权失败、限流、参数校验）仍是统一 JSON 错误体。

## 约定

- 所有时间字段使用 RFC 3339 UTC，禁止本地时区字符串。
- 所有 ID 使用字符串，禁止依赖自增数值。
- 未知字段在反序列化时忽略；禁止因新增字段导致旧客户端失败。
- 空值字段不序列化。
