# 错误码目录

本文档回答什么：全量稳定数值错误码、HTTP 状态与默认消息目录。

错误码是 API、Web 管理端与 CLI 共用的稳定协议值：失败响应中的 `code` 为 5 位数值（HTTP 状态前 3 位 + 2 位语义序号），成功响应固定为 `OK`。数值码、默认 HTTP 状态与默认消息以 `crates/cratestack-common/src/error/code.rs` 的 `error_codes!` 表为准，变更需同步本文档并在 `docs/decisions/` 中记录。

| 数值码 | HTTP | 默认消息 |
| --- | --- | --- |
| 40001 | BAD REQUEST | 不能删除 crate 的最后一个 owner |
| 40002 | BAD REQUEST | 默认代理绑定由系统自动维护，不允许删除，请改为禁用 |
| 40003 | BAD REQUEST | Cargo 导出产物文件名不合法 |
| 40004 | BAD REQUEST | ZIP 缺少 manifest 声明的条目 |
| 40005 | BAD REQUEST | Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板 |
| 40006 | BAD REQUEST | Cargo 导出 registry 数量超限 |
| 40007 | BAD REQUEST | rustup v2 包特性不受支持 |
| 40008 | BAD REQUEST | 请求参数校验失败 |
| 40009 | BAD REQUEST | 当前操作不被允许 |
| 40101 | UNAUTHORIZED | 管理端凭据缺失或无效 |
| 40301 | FORBIDDEN | 当前用户无权修改 Cargo owner |
| 40302 | FORBIDDEN | Cargo token 无效或用户已禁用 |
| 40303 | FORBIDDEN | 当前账号权限不足 |
| 40401 | NOT FOUND | Cargo index 路径与 crate 名称不匹配 |
| 40402 | NOT FOUND | 制品文件不存在 |
| 40403 | NOT FOUND | 请求的接口不存在 |
| 40404 | NOT FOUND | 资源不存在 |
| 40501 | METHOD NOT ALLOWED | 请求方法不支持 |
| 40801 | REQUEST TIMEOUT | 请求处理超时 |
| 40901 | CONFLICT | 制品已存在 |
| 40902 | CONFLICT | 当前已有重型导出任务执行，请稍后重试 |
| 40903 | CONFLICT | 导出目录容量或磁盘空间不足 |
| 40904 | CONFLICT | 导入目标磁盘可用空间不足 |
| 40905 | CONFLICT | Cargo 导出源文件已损坏 |
| 40906 | CONFLICT | Cargo 导出源文件缺失 |
| 40907 | CONFLICT | rustup 二进制下载必须通过 /api/rustup/sync-tasks 创建后台任务 |
| 40908 | CONFLICT | 资源已存在 |
| 40909 | CONFLICT | 资源仍被其他配置引用 |
| 41601 | REQUESTED RANGE NOT SATISFIABLE | 请求的文件 Range 无法满足 |
| 42201 | UNPROCESSABLE ENTITY | crate 许可证不被允许 |
| 42202 | UNPROCESSABLE ENTITY | 本地扫描发现的 crate 元数据无效 |
| 42901 | TOO MANY REQUESTS | Cargo 发布并发数已达上限，请稍后重试 |
| 42902 | TOO MANY REQUESTS | 登录失败次数过多，请稍后再试 |
| 50001 | INTERNAL SERVER ERROR | 未预期服务端错误 |
| 50002 | INTERNAL SERVER ERROR | Cargo 导出任务 JSON 序列化失败 |
| 50003 | INTERNAL SERVER ERROR | 内置 rustup 发布目录缺失 |
| 50004 | INTERNAL SERVER ERROR | 归档目标名称已耗尽 |
| 50005 | INTERNAL SERVER ERROR | Cargo 导出文件下载失败 |
| 50201 | BAD GATEWAY | 代理上游配置或响应无效 |
| 50202 | BAD GATEWAY | 代理上游文本响应超过大小限制 |
| 50203 | BAD GATEWAY | 代理上游请求失败 |
| 50301 | SERVICE UNAVAILABLE | 任务队列不可用，请稍后重试 |
| 50302 | SERVICE UNAVAILABLE | 服务未就绪 |

## 约束

- 数值码为 5 位十进制：前 3 位等于默认 HTTP 状态码，后 2 位为同一状态内的语义序号。数值码与默认 HTTP 状态发布后不可复用。
- 原英文大写错误码已按语义合并为 35 个数值码，并在后续新增就绪检查、登录限流、管理端权限不足、未知路由、操作不允许、通用资源不存在、资源重复与资源占用错误码后共 43 个；`ErrorCode` 枚举只保留 43 个规范变体，一个变体对应一个数值码；Rust 侧不再保留历史别名。
- 具体错误细节通过 `AppError::with_message` 保留自定义消息；默认消息仅作兜底，客户端应优先展示响应中的 `message`。
- Rust 侧由 `crates/cratestack-common/src/error/code.rs` 的 `error_codes!` 规范变体表生成 `ErrorCode` 枚举、`ALL`、`as_code()`、`status()`、`default_message()` 与 `from_code()`：表内声明 43 个变体的数值码、HTTP 状态与默认消息；`ALL` 顺序与上表行序一致，`from_code(code)` 返回唯一对应变体。
- `tests::catalog_matches_documentation` 在编译期 `include_str!` 本文件并逐行核对数值码、HTTP 状态与默认消息，代码与本表不一致会直接测试失败。
- HTTP 状态默认值由本表决定，与数值码前三位一致。
