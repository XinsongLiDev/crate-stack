//! axum 路由、中间件与错误映射。

pub mod error;
pub mod middleware;
pub mod router;
pub mod routes;
pub mod state;

pub use error::{ApiError, render as render_error};
pub use middleware::current_request_id;
pub use router::{build_router, build_routes, with_common_layers};
pub use state::AppState;
