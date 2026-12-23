//! 实体列定义与 docs/architecture/data-model.md 的列数一致性校验。

use cratestack_infra::entity;
use sea_orm::Iterable;
use sea_orm::{EntityTrait, IdenStatic};

fn column_count<E: EntityTrait>() -> usize
where
    E::Column: Iterable,
{
    E::Column::iter().count()
}

#[test]
fn entity_column_counts_match_documentation() {
    let cases: Vec<(&str, usize)> = vec![
        ("admin_role", column_count::<entity::admin_role::Entity>()),
        ("admin_user", column_count::<entity::admin_user::Entity>()),
        ("artifact", column_count::<entity::artifact::Entity>()),
        (
            "cargo_crate_owner",
            column_count::<entity::cargo_crate_owner::Entity>(),
        ),
        ("cargo_user", column_count::<entity::cargo_user::Entity>()),
        (
            "crate_version",
            column_count::<entity::crate_version::Entity>(),
        ),
        ("job", column_count::<entity::job::Entity>()),
        (
            "local_scan_lease",
            column_count::<entity::local_scan_lease::Entity>(),
        ),
        (
            "proxy_cache_entry",
            column_count::<entity::proxy_cache_entry::Entity>(),
        ),
        (
            "proxy_repository",
            column_count::<entity::proxy_repository::Entity>(),
        ),
        ("repository", column_count::<entity::repository::Entity>()),
        (
            "repository_proxy_binding",
            column_count::<entity::repository_proxy_binding::Entity>(),
        ),
        (
            "rustup_channel_pointer",
            column_count::<entity::rustup_channel_pointer::Entity>(),
        ),
        (
            "rustup_package_file",
            column_count::<entity::rustup_package_file::Entity>(),
        ),
        (
            "rustup_release_version",
            column_count::<entity::rustup_release_version::Entity>(),
        ),
        (
            "rustup_snapshot",
            column_count::<entity::rustup_snapshot::Entity>(),
        ),
        (
            "rustup_snapshot_scope",
            column_count::<entity::rustup_snapshot_scope::Entity>(),
        ),
        (
            "rustup_sync_task",
            column_count::<entity::rustup_sync_task::Entity>(),
        ),
        (
            "rustup_sync_task_file",
            column_count::<entity::rustup_sync_task_file::Entity>(),
        ),
        (
            "rustup_sync_task_proxy",
            column_count::<entity::rustup_sync_task_proxy::Entity>(),
        ),
        (
            "rustup_target_matrix",
            column_count::<entity::rustup_target_matrix::Entity>(),
        ),
        (
            "sha256_mtime_cache",
            column_count::<entity::sha256_mtime_cache::Entity>(),
        ),
        (
            "webhook_delivery",
            column_count::<entity::webhook_delivery::Entity>(),
        ),
        (
            "webhook_endpoint",
            column_count::<entity::webhook_endpoint::Entity>(),
        ),
    ];

    let expected = [
        ("admin_role", 9),
        ("admin_user", 11),
        ("artifact", 12),
        ("cargo_crate_owner", 6),
        ("cargo_user", 8),
        ("crate_version", 32),
        ("job", 13),
        ("local_scan_lease", 6),
        ("proxy_cache_entry", 24),
        ("proxy_repository", 24),
        ("repository", 8),
        ("repository_proxy_binding", 8),
        ("rustup_channel_pointer", 11),
        ("rustup_package_file", 18),
        ("rustup_release_version", 10),
        ("rustup_snapshot", 19),
        ("rustup_snapshot_scope", 8),
        ("rustup_sync_task", 28),
        ("rustup_sync_task_file", 22),
        ("rustup_sync_task_proxy", 19),
        ("rustup_target_matrix", 9),
        ("sha256_mtime_cache", 6),
        ("webhook_delivery", 13),
        ("webhook_endpoint", 9),
    ];

    assert_eq!(cases, expected.to_vec());
}

#[test]
fn job_type_column_keeps_reserved_name() {
    assert_eq!(entity::job::Column::JobType.as_str(), "type");
}
