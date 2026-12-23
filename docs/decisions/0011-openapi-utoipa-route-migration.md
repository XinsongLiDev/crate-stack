# 0011 OpenAPI 路由声明迁移至 utoipa::path

本文档回答什么：OpenAPI 路径与操作元数据从手写 `op(...)` 构造迁移到 `#[utoipa::path]` + 类型化响应 marker 的原因、边界与迁移约束。

- 状态：已采纳
- 日期：2026-12-20
- 关联：`docs/protocols/api.md`、`docs/architecture/overview.md`、`docs/decisions/0008-task-openapi-and-test-scope.md`

## 背景

迁移前各路由模块在 `routes()` 中调用 `DocumentedRoutes::documented(path, methods, vec![op(...)])`
手写路径、方法、handler 与完整 OpenAPI 操作对象。handler 签名、查询参数和 DTO 类型已经在代码中
存在，却又要在 `support.rs` 的 `op` / `json_body` / `ok_page_of` 等 helper 里重复拼装；新增或调整
字段时容易改漏一处，且响应 schema 无法从 Rust 类型直接获得检查。

可选方案有三类：保留手写 `op()`；在仓库内实现自定义过程宏生成注册代码；使用 `utoipa::path`
标注 handler 并用 `utoipa-axum` 的 `routes!` 连接 axum 路由。第一种无法消除重复来源；自定义宏
需要单独维护宏 crate 与解析逻辑，收益不及成熟依赖。因此采用第三类方案（方案 A）。

迁移前 OpenAPI 文档规模为 128 条路径、158 个操作、122 个组件 schema。迁移是纯重构，要求导出
的 OpenAPI JSON 逐字段不变，作为每个模块提交的验收门槛。

## 决策

1. **handler 是路由文档的唯一入口**。每个 handler 上写 `#[utoipa::path(...)]` 声明方法、
   `path`、`operationId`、`tag`、`summary`、`description`、参数、请求体与响应；路由模块的
   `routes()` 用 `.utoipa(routes!(...))` 注册同一组 handler。同一路径的多个方法放进一次
   `routes!` 调用，不同路径分别注册。
2. **保留 `DocumentedRoutes` 作为桥接器**。`DocumentedRoutes::utoipa` 接收
   `UtoipaMethodRouter`，遍历 `paths.paths` 同时注册 axum 路由并追加 `(路径, PathItem)` 条目；
   `paths_from` 仍负责把同一路径的条目合并为 `Paths`。不再在路由模块调用 `documented()` 与
   `op()`。
3. **响应使用类型化 marker**。`crates/cratestack-api/src/openapi/responses.rs` 定义实现
   `IntoResponses` 的 marker：统一响应 `ApiOk<T>`、`ApiPage<T>`、`ApiArray<T>`、`ApiNoData`、
   `ApiString`、`ApiListOrPage<T>`、`ApiJobResult<T>`；二进制/文本响应 `Api*Binary`、
   `ApiHintText`；Cargo 原生协议 `Cargo*`；健康检查 `ApiHealth`、`ApiReadiness`。marker 内部复用
   `support.rs` 的底层构造 helper，保证响应体、错误响应集合与描述文本逐字段保持原样。
4. **请求体与参数按既有契约显式标注**。必填 JSON 请求体写 `request_body = DTO 类型`，可选
   JSON 请求体写 `request_body(content = ref("#/components/schemas/DTO 类型"))`，multipart 与
   二进制请求体使用 `openapi/multipart.rs` 的 `Multipart*Body` / `BinaryBody`。旧 `query_param`
   始终 `required = false`，迁移时统一写 `Option<T>`；旧 `path_id` 始终为 `int64`，路径 id 写
   `i64`；旧 `support::integer()` 不带 `format`，需要时使用 `openapi/params.rs` 的
   `Int32NoFormat`。`inline(...)` 默认 `required = true`，`ref(...)` 默认 `required = false`。
5. **组件仍由 DTO 派生并显式注册**。视图与请求 DTO 在定义处派生 `ToSchema`，在
   `openapi/schema/mod.rs` 的 `components()` 里 `register::<T>()`；路径与响应引用的 schema 由
   `openapi.rs` 的可解析性与可达性测试兜底。没有对应 Rust 结构的健康检查响应内联在
   `ApiHealth` / `ApiReadiness` 中，不注册为组件。
6. **描述与 `operationId` 不自动推断**。`utoipa` 只从标注与类型推导结构信息，业务语义仍需
   人工填写；迁移时逐端点复制原 `summary`、`description`、`operationId` 与响应描述，并在每个
   模块提交前比对完整 OpenAPI JSON 无差异。
7. **不引入自动扫描或自定义宏**。不使用 `inventory` / `linkme` 自动发现路由，也不新增仓库内
   过程宏；路由注册保持显式，便于审查新增端点与中间件顺序。依赖新增 `utoipa-axum` 0.3，仅
   `cratestack-api` 使用其 `routes!` 宏。

## 后果

- 新增端点时只需在 handler 上标注注解并在 `routes()` 注册一次，路径字符串与 OpenAPI 操作不
  再分成两份维护；具体步骤见 `docs/protocols/api.md` 的「新增端点时必须做的事」。
- `DocumentedRoutes::documented` 与 `support.rs` 中旧的 `op` / `path_param` / `json_body` 等
   helper 保留为公开底层函数，但路由层不再直接调用，后续可单独评估是否继续收窄。
- 迁移完成后 `#[utoipa::path]` 的响应 marker 与参数类型承担契约表达，若未来要改变既有文档形状
  （例如给 `i32` 添加 `format` 或让查询参数必填），必须作为有意的契约变更同步更新
  `crates/cratestack-api/tests/openapi.rs` 与相关文档，而不是在迁移中顺手修改。
- OpenAPI JSON 的逐字段一致性只在本次迁移期间由临时导出 diff 验证；最终由
  `crates/cratestack-api/tests/openapi.rs` 的路径数、操作数、schema 数、引用可解析性与可达性断言持续
  守护，未覆盖的字段差异需要依赖代码审查。
