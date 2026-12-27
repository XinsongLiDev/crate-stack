//! 代理端点计划缓存：TTL 内复用、显式失效后立即重新加载。

use std::path::PathBuf;
use std::sync::Arc;

use cratestack_config::Config;
use cratestack_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use cratestack_platform::proxy::{ProxyEndpointKind, ProxyRuntime, ProxyService};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};

async fn prepare() -> (Config, DatabaseConnection, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "cratestack-endpoint-plan-{}-{}",
        std::process::id(),
        cratestack_common::time::now()
            .timestamp_nanos_opt()
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir).expect("创建测试目录失败");
    let mut config = Config::default();
    config.database.url = format!("sqlite://{}", dir.join("cratestack.db").display());
    config.database.max_connections = 4;
    config.storage.root = dir.join("storage");
    config.proxy.fetch.endpoint_plan_cache_ttl_ms = 60_000;
    let db = cratestack_infra::connect(&config).await.expect("连接失败");
    cratestack_infra::run_migrations(&db)
        .await
        .expect("迁移失败");
    (config, db, dir)
}

async fn seed(db: &DatabaseConnection) -> (i64, i64) {
    let now = cratestack_common::time::now().fixed_offset();
    let repository_id = repository::ActiveModel {
        code: Set("hosted".to_owned()),
        name: Set("Hosted".to_owned()),
        kind: Set(1),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("插入仓库失败")
    .id;
    let proxy_id = proxy_repository::ActiveModel {
        code: Set("mirror".to_owned()),
        name: Set("Mirror".to_owned()),
        protocol_types: Set("1".to_owned()),
        cargo_index_url: Set(Some("https://mirror.example/index".to_owned())),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("插入代理失败")
    .id;
    let binding_id = repository_proxy_binding::ActiveModel {
        repository_id: Set(repository_id),
        proxy_repository_id: Set(proxy_id),
        priority: Set(10),
        failover_policy: Set("FIRST_SUCCESS".to_owned()),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("插入绑定失败")
    .id;
    (binding_id, proxy_id)
}

#[tokio::test]
async fn endpoint_plan_cache_reuses_then_invalidates() {
    let (config, db, dir) = prepare().await;
    let (binding_id, proxy_id) = seed(&db).await;
    let runtime = Arc::new(ProxyRuntime::from_config(&config));
    let service = ProxyService::with_runtime(db.clone(), config, Arc::clone(&runtime))
        .expect("构造代理服务失败");
    let first = service
        .effective_endpoints("hosted", ProxyEndpointKind::CargoIndex)
        .await
        .expect("加载端点失败");
    assert_eq!(first.len(), 1, "应返回一个可用代理端点");
    assert_eq!(first[0].proxy_repository_id, Some(proxy_id));

    repository_proxy_binding::Entity::update_many()
        .col_expr(
            repository_proxy_binding::Column::Enabled,
            sea_orm::sea_query::Expr::value(false),
        )
        .filter(repository_proxy_binding::Column::Id.eq(binding_id))
        .exec(&db)
        .await
        .expect("停用绑定失败");

    let cached = service
        .effective_endpoints("hosted", ProxyEndpointKind::CargoIndex)
        .await
        .expect("读取缓存端点失败");
    assert_eq!(cached.len(), 1, "TTL 内应复用端点计划缓存");

    runtime.invalidate_endpoint_plans();
    let refreshed = service
        .effective_endpoints("hosted", ProxyEndpointKind::CargoIndex)
        .await
        .expect("失效后加载端点失败");
    assert!(refreshed.is_empty(), "失效后必须重新查询并得到空计划");
    let _ = std::fs::remove_dir_all(dir);
}
