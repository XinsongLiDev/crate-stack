//! 任务队列处理器注册。
//!
//! 把各业务服务的后台执行入口注册到进程内队列，使任务具备并发上限、失败重试与
//! 启动恢复能力。处理器自身负责把任务从 `Pending` 迁移到终态，因此重复投递幂等；
//! 处理器返回 Err 表示业务失败且仍有重试预算，队列会按退避重投。

use std::sync::Arc;

use cratestack_cargo::{
    CargoBundlePackTaskService, CargoCrateImportTaskService, CargoExportTaskService,
    ChunkUploadService, LocalScanService,
};
use cratestack_platform::job::{JobInterruptAction, JobQueue, JobTask, JobType};
use cratestack_rustup::{RustupExportTaskService, RustupSyncTaskService};

use crate::search_cache::SearchCacheInvalidator;
use crate::state::AppState;

/// 把全部可排队任务类型的处理器注册到进程内队列。
///
/// 队列未启用或数据库不可用时直接返回，业务提交入口会把任务标记为失败，不再回退到不受并发约束的 tokio::spawn。
pub fn register_handlers(state: &Arc<AppState>) {
    let Some(queue) = state.job_queue().cloned() else {
        tracing::info!("任务队列未启用，后台任务沿用直接提交方式");
        return;
    };
    // 注册入口可能被启动流程与路由构建重复调用（例如 `build_router` 内部同时调用
    // `build_routes`），处理器闭包同键覆盖虽然无害，但会重建业务服务并重复打印日志。
    // 同一队列实例已注册全部类型时直接跳过。
    const REGISTERED_TYPES: [JobType; 10] = [
        JobType::RustupSync,
        JobType::Import,
        JobType::Export,
        JobType::LocalImportScan,
        JobType::MetadataRebuild,
        JobType::StorageReconcile,
        JobType::CargoExport,
        JobType::RustupImport,
        JobType::CargoCrateImport,
        JobType::CargoBundlePack,
    ];
    if REGISTERED_TYPES
        .iter()
        .all(|job_type| queue.supports(*job_type))
    {
        return;
    }
    let Ok(database) = state.require_database() else {
        tracing::warn!("数据库不可用，跳过任务队列处理器注册");
        return;
    };
    let database = database.clone();
    let storage = state.storage().clone();
    let config = state.config();
    let cache = SearchCacheInvalidator::from_state(state);
    let capacity = Arc::clone(state.export_capacity());
    let cargo_index = state.cargo_index().cloned();
    let chunk_upload_state = Arc::clone(state.chunk_upload_state());
    let rustup_upload_state = Arc::clone(state.rustup_upload_state());
    let sha256_memory = state.sha256_memory().clone();

    register_chunk_upload(
        &queue,
        &database,
        &storage,
        config,
        &cache,
        cargo_index.clone(),
        chunk_upload_state,
    );
    register_local_scan(
        &queue,
        &database,
        &storage,
        config,
        &cache,
        cargo_index.clone(),
        sha256_memory.clone(),
    );
    register_cargo_export(&queue, &database, &storage, &capacity);
    register_crate_import(
        &queue,
        &database,
        &storage,
        config,
        &cache,
        cargo_index.clone(),
    );
    register_bundle_pack(&queue, &database, &storage, &capacity);
    register_rustup_export(
        &queue,
        &database,
        &storage,
        config,
        &capacity,
        sha256_memory.clone(),
    );
    register_rustup_import(
        &queue,
        &database,
        &storage,
        config,
        &cache,
        rustup_upload_state,
        sha256_memory,
    );
    let sync_service = match state.rustup_sync_task_service() {
        Ok(service) => service,
        Err(error) => {
            tracing::error!(%error, "构造 rustup 同步任务服务失败，跳过处理器注册");
            return;
        }
    };
    register_rustup_sync(&queue, &cache, sync_service);

    tracing::info!(
        handlers = queue.stats().handlers,
        workers = config.job_queue.effective_worker_count(),
        "任务队列处理器注册完成"
    );
}

/// 注册仓库离线包导入处理器。
fn register_chunk_upload(
    queue: &Arc<JobQueue>,
    database: &sea_orm::DatabaseConnection,
    storage: &cratestack_infra::LocalStorage,
    config: &cratestack_config::Config,
    cache: &SearchCacheInvalidator,
    cargo_index: Option<Arc<crate::state::CargoIndex>>,
    shared: Arc<cratestack_cargo::ChunkUploadSharedState>,
) {
    let service = ChunkUploadService::new(
        database.clone(),
        storage.clone(),
        config.chunk_upload.clone(),
        config.cargo.import.clone(),
    )
    .with_queue(Some(Arc::clone(queue)))
    .with_shared_state(shared);
    let cache = cache.clone();
    let cargo_index = cargo_index.clone();
    queue.register(JobType::Import, move |task: JobTask| {
        let service = service.clone();
        let cache = cache.clone();
        let cargo_index = cargo_index.clone();
        Box::pin(async move {
            let outcome = service.run_queued_job(task.job_id).await;
            // 离线包导入会写入 crate 版本与制品记录，失败重投前也可能已部分落库，
            // 因此成功与失败都失效检索缓存。
            cache.invalidate_cargo_import();
            // 与同步导入路径保持一致：稀疏索引快照同样依赖版本行，必须一并失效。
            if let Some(index) = cargo_index {
                index.invalidate_all();
            }
            outcome
        })
    });
}

/// 注册本地扫描三类处理器（导入收件箱、元数据重建、存储对账）。
fn register_local_scan(
    queue: &Arc<JobQueue>,
    database: &sea_orm::DatabaseConnection,
    storage: &cratestack_infra::LocalStorage,
    config: &cratestack_config::Config,
    cache: &SearchCacheInvalidator,
    cargo_index: Option<Arc<crate::state::CargoIndex>>,
    sha256_memory: cratestack_platform::Sha256MemoryCache,
) {
    let rustup = cratestack_rustup::RustupLocalScanService::new(
        database.clone(),
        storage.clone(),
        config.clone(),
    )
    .with_sha256_memory(sha256_memory.clone());
    let service = LocalScanService::new(database.clone(), storage.clone(), config.clone())
        .with_sha256_memory(sha256_memory)
        .with_rustup(Some(std::sync::Arc::new(rustup)));
    for job_type in [
        JobType::LocalImportScan,
        JobType::MetadataRebuild,
        JobType::StorageReconcile,
    ] {
        let service = service.clone();
        let cache = cache.clone();
        let cargo_index = cargo_index.clone();
        queue.register(job_type, move |task: JobTask| {
            let service = service.clone();
            let cache = cache.clone();
            let cargo_index = cargo_index.clone();
            Box::pin(async move {
                let outcome = service.run_task(task.job_id).await;
                // 扫描可能补登记 crate、rustup 文件并刷新快照计数，四类检索结果都要失效。
                cache.invalidate_local_scan();
                // 扫描可能写回 crate 版本，sparse index 快照必须同步失效。
                if let Some(index) = cargo_index {
                    index.invalidate_all();
                }
                outcome
            })
        });
    }
}

/// 注册 Cargo 仓库导出处理器。
fn register_cargo_export(
    queue: &Arc<JobQueue>,
    database: &sea_orm::DatabaseConnection,
    storage: &cratestack_infra::LocalStorage,
    capacity: &Arc<cratestack_infra::ExportCapacityGuard>,
) {
    let service =
        CargoExportTaskService::new(database.clone(), storage.clone(), Arc::clone(capacity));
    queue.register(JobType::CargoExport, move |task: JobTask| {
        let service = service.clone();
        Box::pin(async move { service.run_export_task(task.job_id).await })
    });
}

/// 注册 Cargo 散装 crate 批量导入处理器。
fn register_crate_import(
    queue: &Arc<JobQueue>,
    database: &sea_orm::DatabaseConnection,
    storage: &cratestack_infra::LocalStorage,
    config: &cratestack_config::Config,
    cache: &SearchCacheInvalidator,
    cargo_index: Option<Arc<crate::state::CargoIndex>>,
) {
    let service = CargoCrateImportTaskService::new(
        database.clone(),
        storage.clone(),
        config.cargo.import.clone(),
        Some(config.import_capacity.clone()),
    );
    let cache = cache.clone();
    let cargo_index = cargo_index.clone();
    queue.register(JobType::CargoCrateImport, move |task: JobTask| {
        let service = service.clone();
        let cache = cache.clone();
        let cargo_index = cargo_index.clone();
        Box::pin(async move {
            let outcome = service.run_task(task.job_id).await;
            // 批量导入会写入 crate 版本与制品记录，失败重投前也可能已部分落库，
            // 因此成功与失败都失效检索缓存与索引快照。
            cache.invalidate_cargo_import();
            if let Some(index) = cargo_index {
                index.invalidate_all();
            }
            outcome
        })
    });
}

/// 注册 Cargo 仓库包打包处理器。
fn register_bundle_pack(
    queue: &Arc<JobQueue>,
    database: &sea_orm::DatabaseConnection,
    storage: &cratestack_infra::LocalStorage,
    capacity: &Arc<cratestack_infra::ExportCapacityGuard>,
) {
    let service =
        CargoBundlePackTaskService::new(database.clone(), storage.clone(), Arc::clone(capacity));
    queue.register(JobType::CargoBundlePack, move |task: JobTask| {
        let service = service.clone();
        Box::pin(async move { service.run_task(task.job_id).await })
    });
}

/// 注册 rustup 仓库导出处理器。
fn register_rustup_export(
    queue: &Arc<JobQueue>,
    database: &sea_orm::DatabaseConnection,
    storage: &cratestack_infra::LocalStorage,
    config: &cratestack_config::Config,
    capacity: &Arc<cratestack_infra::ExportCapacityGuard>,
    sha256_memory: cratestack_platform::Sha256MemoryCache,
) {
    let sha256_cache =
        cratestack_platform::Sha256MtimeCache::new(database.clone(), &config.local_scan)
            .with_storage_root(storage.root())
            .with_memory_cache(sha256_memory);
    let service = RustupExportTaskService::new(
        database.clone(),
        storage.clone(),
        config,
        Arc::clone(capacity),
    )
    .with_sha256_cache(sha256_cache);
    queue.register(JobType::Export, move |task: JobTask| {
        let service = service.clone();
        Box::pin(async move { service.run_export_task(task.job_id).await })
    });
}

/// 注册 rustup 多卷导入处理器。
///
/// 会话提交只在 complete 里创建任务，实际解析与落库在这里执行；
/// 完成后新增快照、包文件与矩阵，相关检索结果必须失效。
fn register_rustup_import(
    queue: &Arc<JobQueue>,
    database: &sea_orm::DatabaseConnection,
    storage: &cratestack_infra::LocalStorage,
    config: &cratestack_config::Config,
    cache: &SearchCacheInvalidator,
    shared: Arc<cratestack_rustup::bundle::RustupUploadSharedState>,
    sha256_memory: cratestack_platform::Sha256MemoryCache,
) {
    let sha256_cache =
        cratestack_platform::Sha256MtimeCache::new(database.clone(), &config.local_scan)
            .with_storage_root(storage.root())
            .with_memory_cache(sha256_memory);
    let service = cratestack_rustup::bundle::RustupMultiVolumeUploadService::new(
        database.clone(),
        storage.clone(),
        config.chunk_upload.clone(),
    )
    .with_capacity(Some(config.import_capacity.clone()))
    .with_config(config)
    .with_sha256_cache(sha256_cache)
    .with_shared_state(shared);
    let cache = cache.clone();
    queue.register(JobType::RustupImport, move |task: JobTask| {
        let service = service.clone();
        let cache = cache.clone();
        Box::pin(async move {
            let outcome = service.run_queued_job(task.job_id).await;
            cache.invalidate_rustup_import();
            outcome
        })
    });
}

/// 注册 rustup 同步处理器。
///
/// 投递时 job_id 承载同步任务 ID，payload 承载本次运行的 run_token。
fn register_rustup_sync(
    queue: &Arc<JobQueue>,
    cache: &SearchCacheInvalidator,
    service: RustupSyncTaskService,
) {
    let cache = cache.clone();
    let hook_service = service.clone();
    queue.register(JobType::RustupSync, move |task: JobTask| {
        let service = service.clone();
        let cache = cache.clone();
        Box::pin(async move {
            let run_token = task.payload.clone().unwrap_or_default();
            let outcome = service.run_queued_job(task.job_id, run_token).await;
            // 同步完成后新增快照、包文件与制品，相关检索结果必须失效。
            cache.invalidate_rustup();
            outcome
        })
    });
    queue.register_interrupt_hook(JobType::RustupSync, move |task, action| {
        let service = hook_service.clone();
        let run_token = task.payload.clone().unwrap_or_default();
        Box::pin(async move {
            match action {
                JobInterruptAction::Requeue { message }
                | JobInterruptAction::RequeueInterrupted { message } => {
                    service
                        .requeue_interrupted(task.job_id, &run_token, message)
                        .await
                }
                JobInterruptAction::Fail { message } => {
                    service
                        .fail_interrupted(task.job_id, &run_token, message)
                        .await
                }
            }
        })
    });
}

/// 重新投递进程重启前遗留的待执行任务。
///
/// 仅在 `job_queue.recover_pending_on_startup` 为真时执行，恢复窗口由
/// `job_queue.recover_lookback_ms` 控制。
pub async fn recover_pending(state: &Arc<AppState>) {
    let config = state.config();
    if !config.job_queue.enabled || !config.job_queue.recover_pending_on_startup {
        return;
    }
    let (Some(queue), Ok(database)) = (state.job_queue(), state.require_database()) else {
        return;
    };
    match queue
        .recover_pending(database, config.job_queue.recover_lookback_ms)
        .await
    {
        Ok(submitted) if submitted > 0 => {
            tracing::info!(submitted, "已恢复未完成的后台任务");
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "恢复未完成后台任务失败"),
    }
    // RustupSync 的真实状态在 rustup_sync_task 表，job 表只是镜像，需要单独恢复并投递。
    let config_value = (*state.config()).clone();
    let sync_service = RustupSyncTaskService::new(
        database.clone(),
        config_value.clone(),
        state.storage().clone(),
    );
    let sync_service = sync_service
        .with_health(Arc::clone(state.proxy_health()))
        .with_runtime(Arc::clone(state.proxy_runtime()))
        .with_download_limiter(Arc::clone(state.rustup_download_limiter()));
    match sync_service
        .recover_interrupted_tasks(config_value.job_queue.recover_lookback_ms)
        .await
    {
        Ok(tasks) => {
            let mut submitted = 0_usize;
            for (task_id, run_token) in tasks {
                match queue.submit(
                    JobTask::new(task_id, JobType::RustupSync).with_payload(Some(run_token)),
                ) {
                    Ok(()) => submitted += 1,
                    Err(error) => {
                        tracing::warn!(task_id, %error, "恢复 rustup 同步任务投递失败");
                    }
                }
            }
            if submitted > 0 {
                tracing::info!(submitted, "已恢复未完成的 rustup 同步任务");
            }
        }
        Err(error) => tracing::warn!(%error, "恢复未完成的 rustup 同步任务失败"),
    }
}
