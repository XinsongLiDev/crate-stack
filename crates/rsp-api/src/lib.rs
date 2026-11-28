//! axum 路由、中间件与错误映射。

pub mod middleware;
pub mod router;
pub mod state;

pub use router::build_router;
pub use state::AppState;
