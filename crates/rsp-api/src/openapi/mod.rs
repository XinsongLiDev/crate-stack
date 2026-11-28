//! OpenAPI 3.1 文档与 Swagger UI。
//!
//! 文档手写构建：DTO 数量多且多为内部视图，逐字段 derive 会引入大量宏开销与
//! 不必要的耦合，因此这里用 `utoipa` 的构造器集中描述，只对核心包装
//! （`ApiResult`、`PageResult`）与对外视图给出精确 schema。
//!
//! 暴露两个公开端点：`GET /api/openapi.json` 与 `/swagger-ui`（含静态资源）。

pub mod document;
pub mod paths;
pub mod routes;
pub mod schema;
pub mod support;

pub use document::document;
pub use routes::routes;
