//! 后台维护任务。
//!
//! 目前只有分片上传过期会话清理，对齐 Java 版 Scheduled 清理任务。

use std::sync::Arc;

use rsp_cargo::ChunkUploadService;

use crate::state::AppState;

/// 启动分片上传过期会话清理循环。
///
/// 按 `chunk_upload.cleanup_delay_ms` 周期扫描 `tmp/chunk-upload`，删除超过
/// `chunk_upload.session_ttl_ms` 未活动的会话目录。数据库不可用时直接跳过。
pub fn spawn_chunk_upload_cleanup(state: Arc<AppState>) {
    let Some(database) = state.database().cloned() else {
        tracing::warn!("数据库不可用，跳过启动分片上传清理任务");
        return;
    };
    let delay = std::time::Duration::from_millis(state.config().chunk_upload.cleanup_delay_ms);
    let service = ChunkUploadService::new(
        database,
        state.storage().clone(),
        state.config().chunk_upload.clone(),
        state.config().cargo.import.clone(),
    );
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(delay);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            match service.cleanup_expired_sessions().await {
                Ok(removed) if removed > 0 => {
                    tracing::info!(removed, "已清理过期的分片上传会话");
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "清理分片上传会话失败"),
            }
        }
    });
}
