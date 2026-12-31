//! axum 路由、中间件与错误映射。

pub mod auth;
pub mod background;
pub mod cargo_auth;
pub mod error;
pub mod file_response;
pub mod http_util;
pub mod job_handlers;
pub mod local_scan_support;
pub mod metrics;
pub mod middleware;
pub mod multipart_stream;
pub mod openapi;
pub mod path_match;
pub mod permission;
pub mod proxy_presets;
pub mod router;
pub mod routes;
pub mod search_cache;
pub mod seed;
pub mod state;
pub mod web_assets;

pub use auth::{AdminAuthLayer, is_protected};
pub use background::{
    BackgroundTasks, spawn_chunk_upload_cleanup, spawn_environment_warm_up,
    spawn_export_retention_cleanup, spawn_import_staging_cleanup, spawn_local_scan_scheduler,
    spawn_metrics_sampler, spawn_proxy_cache_cleanup, spawn_rustup_multivolume_cleanup,
    spawn_rustup_release_scheduler, spawn_rustup_sync_counter_refresh, spawn_sha256_cache_cleanup,
    spawn_webhook_dispatch,
};
pub use cargo_auth::{CargoUser, cargo_auth};
pub use error::{ApiError, render as render_error};
pub use file_response::{
    ByteRange, FileResponse, RangeResolution, build_file_response, resolve_range,
};
pub use job_handlers::{recover_pending, register_handlers};
pub use local_scan_support::build_service as build_local_scan_service;
pub use metrics::{MetricsLayer, MetricsRegistry, SystemMetricsView};
pub use middleware::current_request_id;
pub use openapi::document as openapi_document;
pub use path_match::matches_path;
pub use permission::required_permission;
pub use proxy_presets::install as install_proxy_presets;
pub use router::{
    GLOBAL_TIMEOUT_EXCLUDED_PREFIXES, build_router, build_routes, with_common_layers,
    with_configured_layers, with_layers,
};
pub use routes::admin::ensure_builtin_roles;
pub use seed::ensure_builtin_repositories;
pub use state::AppState;
