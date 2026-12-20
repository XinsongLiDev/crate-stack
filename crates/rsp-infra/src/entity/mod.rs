//! SeaORM 实体定义，与 docs/architecture/data-model.md 一一对应。

pub mod admin_role;
pub mod admin_user;
pub mod artifact;
pub mod cargo_crate_owner;
pub mod cargo_user;
pub mod crate_version;
pub mod job;
pub mod local_scan_lease;
pub mod proxy_cache_entry;
pub mod proxy_repository;
pub mod repository;
pub mod repository_proxy_binding;
pub mod rustup_channel_pointer;
pub mod rustup_package_file;
pub mod rustup_release_version;
pub mod rustup_snapshot;
pub mod rustup_snapshot_scope;
pub mod rustup_sync_task;
pub mod rustup_sync_task_file;
pub mod rustup_sync_task_proxy;
pub mod rustup_target_matrix;
pub mod sha256_mtime_cache;
pub mod webhook_delivery;
pub mod webhook_endpoint;
