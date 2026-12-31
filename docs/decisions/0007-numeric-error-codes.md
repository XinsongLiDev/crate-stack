# ADR 0007：稳定错误码数值化与语义合并

本文档回答什么：错误码从 312 个英文大写码改为 35 个 5 位数值码的编码规则、语义合并依据与兼容处理。

- 状态：已接受 | 日期：2026-12-10

## 背景

`docs/protocols/errors.md` 原有 312 个英文大写错误码，覆盖 Cargo、rustup、代理、管理端等多个域：数量过多，客户端难以维护庞大枚举；`*_NOT_FOUND`、`*_INVALID`、`*_EXISTS` 等语义重复；错误码本身不携带 HTTP 状态信息，排障需回查目录。用户要求简化数量、合并重复或相似类型、改用纯数值码、保留 `AppError::with_message` 自定义描述。

## 决策

1. **数值编码**：失败响应 `code` 为 5 位十进制数值（前 3 位 = 默认 HTTP 状态码，后 2 位 = 同一状态内语义序号），以字符串形式在 JSON 中传输，成功响应仍固定 `OK`；如 `40101` 表示 401 未授权，`40402` 表示 404 资源不存在。
2. **语义合并**：312 个旧码按「HTTP 状态 + 语义类别」（NOT_FOUND / CONFLICT / INVALID_OR_FORMAT / REQUIRED_OR_LIMIT / FORBIDDEN / UNAUTHORIZED / UPSTREAM_ERROR / SERIALIZATION 等）合并为 35 个数值码；默认消息取组内最通用的一条，细节由调用点 `with_message` 保留。
3. **源码收敛**：项目初期不做兼容保留；`ErrorCode` 只保留 35 个规范变体（一个数值码对应一个变体），原 312 个英文码从 Rust 源码与文档删除；`as_code() -> u16` 取代旧 `as_str()`；一次性迁移脚本已完成并删除。
4. **协议文档**：`docs/protocols/errors.md` 重写为 35 行数值表（数值码 | HTTP | 默认消息）；`docs/protocols/http.md` 同步说明 code 字段类型与 Cargo 认证码。
5. **兼容性**：破坏性协议变更，旧客户端需按 `docs/protocols/errors.md` 更新；旧英文码不保留在响应、文档或 Rust 源码中；Web 管理端 `code` 字段仍为字符串，仅展示，无需改型。

## 后果

- 正：错误码 312 → 35，数值自带 HTTP 状态语义，日志与排障更直观，重复语义不再歧义（后续 ADR 0009/0010/0015/0016 已扩展至 43 个）。
- 负：旧客户端需升级；单数值码无法区分组内细粒度语义，需依赖 `message` 字段。测试 `catalog_matches_documentation` 由逐行比对英文码改为比对数值码、HTTP 状态与默认消息，并校验数值码前三位与状态一致。

参考：`docs/protocols/errors.md`、`docs/protocols/http.md`、`crates/cratestack-common/src/error/code.rs`。
