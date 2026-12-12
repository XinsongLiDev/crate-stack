//! OpenAPI 3.1 文档与 Swagger UI。
//!
//! 路径元数据不再单独维护：每个路由模块的 `routes()` 用
//! [`documented::DocumentedRoutes`] 在同一次声明中同时给出 axum 路由与 OpenAPI
//! 操作描述，路由与文档因此只有一份事实来源。组件 schema 仍由 [`schema`] 集中构造，
//! 只对核心错误体、任务结果与对外视图给出精确定义；分页外壳由 `ok_page_of(item)`
//! 在各端点内联声明元素类型。
//!
//! 暴露两个公开端点：`GET /api/openapi.json` 与 `/swagger-ui`（含静态资源）。

pub mod document;
pub mod documented;
pub mod routes;
pub mod schema;
pub mod support;

pub use document::document;
pub use documented::DocumentedRoutes;
pub use routes::routes;
