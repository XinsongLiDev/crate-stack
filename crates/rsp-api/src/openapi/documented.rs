//! 路由与 OpenAPI 元数据的统一声明。

use std::convert::Infallible;
use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use axum::response::IntoResponse;
use axum::routing::{MethodRouter, Route};
use tower::Layer;
use tower::Service;
use utoipa::openapi::path::{PathItem, Paths, PathsBuilder};
use utoipa_axum::router::UtoipaMethodRouter;

use crate::state::AppState;

/// 同时承载 axum 路由与 OpenAPI 路径元数据的构建器。
///
/// 每个路由模块在自己的 `routes()` 中用 [`DocumentedRoutes::documented`] 一次性声明
/// "路径 + 方法 + handler + 文档"，避免 `routes/` 与 `openapi/paths/` 两份事实来源漂移。
pub struct DocumentedRoutes {
    router: Router<Arc<AppState>>,
    entries: Vec<(String, PathItem)>,
}

impl DocumentedRoutes {
    /// 创建空构建器。
    pub fn new() -> Self {
        Self {
            router: Router::new(),
            entries: Vec::new(),
        }
    }

    /// 注册路由与对应的文档条目。
    ///
    /// `operations` 中的每个 [`PathItem`] 只包含一个 HTTP 方法，累积到同一路径上。
    pub fn documented(
        mut self,
        path: &str,
        methods: MethodRouter<Arc<AppState>>,
        operations: Vec<PathItem>,
    ) -> Self {
        self.router = self.router.route(path, methods);
        for operation in operations {
            self.entries.push((path.to_string(), operation));
        }
        self
    }

    /// 注册由 `utoipa_axum::routes!` 生成的 handler 路由与路径元数据。
    ///
    /// `routes!` 返回的 `Paths` 已按路径合并同一路径上的多个方法，
    /// 这里把每条路径与对应的 `PathItem` 一起登记，axum 路由与 OpenAPI
    /// 文档因此继续来自 handler 上的同一份 `#[utoipa::path]` 声明。
    pub fn utoipa(mut self, (_schemas, paths, methods): UtoipaMethodRouter<Arc<AppState>>) -> Self {
        for (path, item) in paths.paths {
            self.router = self.router.route(&path, methods.clone());
            self.entries.push((path, item));
        }
        self
    }

    /// 仅注册路由，不产生文档条目。
    pub fn undocumented(mut self, path: &str, methods: MethodRouter<Arc<AppState>>) -> Self {
        self.router = self.router.route(path, methods);
        self
    }

    /// 合并另一个构建器。
    pub fn merge(mut self, other: Self) -> Self {
        self.router = self.router.merge(other.router);
        self.entries.extend(other.entries);
        self
    }

    /// 为已注册路由叠加中间件层。
    pub fn layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        self.router = self.router.layer(layer);
        self
    }

    /// 拆分为 axum 路由与文档条目。
    pub fn into_parts(self) -> (Router<Arc<AppState>>, Vec<(String, PathItem)>) {
        (self.router, self.entries)
    }

    /// 仅取出 axum 路由。
    pub fn into_router(self) -> Router<Arc<AppState>> {
        self.router
    }

    /// 仅取出文档条目。
    pub fn into_entries(self) -> Vec<(String, PathItem)> {
        self.entries
    }

    /// 把文档条目折叠为 [`Paths`]。
    pub fn into_paths(self) -> Paths {
        paths_from(self.entries)
    }
}

/// 把 `(路径, 操作)` 条目折叠为 [`Paths`]。
///
/// 同一路径的多个方法会被合并到同一个 [`PathItem`] 上。
pub fn paths_from(entries: Vec<(String, PathItem)>) -> Paths {
    let mut builder = PathsBuilder::new();
    for (path, item) in entries {
        builder = builder.path(path, item);
    }
    builder.build()
}

impl Default for DocumentedRoutes {
    fn default() -> Self {
        Self::new()
    }
}
