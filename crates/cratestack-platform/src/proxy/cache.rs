//! 代理缓存元数据：`proxy_cache_entry` 表的读写。
//!
//! 元数据写入失败只记录日志，不影响已经落盘的缓存文件；元数据读取失败必须向上返回，
//! 不能伪装成「未命中」导致调用方误判缓存状态或回源。

use std::path::Path;

use cratestack_common::time::Clock;
use cratestack_common::{AppError, ErrorCode, normalize_relative_slash_path};
use cratestack_infra::db::error::is_unique_violation;
use cratestack_infra::entity::proxy_cache_entry;
use cratestack_infra::storage::{LocalStorage, StoredObject};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set};

use super::endpoint::{
    ProxyCacheEntryState, ProxyCacheNamespace, ProxyCacheRequest, normalize_repository_code,
    to_slash,
};

/// 上游响应元数据。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpstreamMetadata {
    /// 上游 ETag。
    pub etag: Option<String>,
    /// 上游 Last-Modified 原文。
    pub last_modified: Option<String>,
    /// 来源端点指纹。
    pub source_fingerprint: Option<String>,
    /// 来源代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 来源代理仓库编码。
    pub proxy_code: Option<String>,
    /// 来源上游根地址。
    pub upstream_root: Option<String>,
}

/// 代理缓存元数据服务。
#[derive(Debug, Clone)]
pub struct ProxyCacheMetadataService {
    db: DatabaseConnection,
    storage: LocalStorage,
    last_access_update_interval_ms: i64,
    clock: Clock,
}

impl ProxyCacheMetadataService {
    /// 构造服务。
    pub fn new(
        db: DatabaseConnection,
        storage: LocalStorage,
        last_access_update_interval_ms: u64,
    ) -> Self {
        Self {
            db,
            storage,
            last_access_update_interval_ms: i64::try_from(last_access_update_interval_ms)
                .unwrap_or(i64::MAX),
            clock: Clock::system(),
        }
    }

    /// 使用指定时钟计算新鲜期与访问时间，便于测试注入。
    #[must_use]
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// 查询缓存条目；数据库错误向上返回，只有确实不存在才返回 `None`。
    pub async fn find(
        &self,
        namespace: ProxyCacheNamespace,
        repository_code: &str,
        cache_key: &str,
    ) -> Result<Option<proxy_cache_entry::Model>, AppError> {
        self.lookup(namespace, repository_code, cache_key).await
    }

    /// 记录一次完整下载：状态置为 READY 并重算新鲜期。
    pub async fn record_ready(
        &self,
        request: &ProxyCacheRequest,
        stored: &StoredObject,
        upstream: Option<&UpstreamMetadata>,
        ttl_ms: u64,
    ) {
        let now = self.clock.now().timestamp_millis();
        let expires_at = now + positive_millis(ttl_ms);
        let identity = self.identity(request, stored).await;
        let mut active = identity;
        active.state = Set(ProxyCacheEntryState::Ready.code());
        active.verified = Set(true);
        active.fetched_at = Set(now);
        active.last_validated_at = Set(now);
        active.last_access_at = Set(now);
        active.expires_at = Set(expires_at);
        active.updated_at = Set(now);
        if let Some(upstream) = upstream {
            apply_upstream(&mut active, upstream);
        }
        self.save(request, active, now).await;
    }

    /// 仅登记文件摘要，不认为内容新鲜。
    pub async fn record_digest(&self, request: &ProxyCacheRequest, stored: &StoredObject) {
        let now = self.clock.now().timestamp_millis();
        let mut active = self.identity(request, stored).await;
        active.state = Set(ProxyCacheEntryState::Stale.code());
        active.verified = Set(true);
        active.fetched_at = Set(0);
        active.last_validated_at = Set(0);
        active.last_access_at = Set(now);
        active.expires_at = Set(0);
        active.updated_at = Set(now);
        self.save(request, active, now).await;
    }

    /// 记录一次 304 重新验证。
    pub async fn record_validated(
        &self,
        request: &ProxyCacheRequest,
        stored: &StoredObject,
        upstream: Option<&UpstreamMetadata>,
        ttl_ms: u64,
    ) {
        let existing = match self
            .find(
                request.namespace,
                &request.repository_code,
                &request.cache_key(),
            )
            .await
        {
            Ok(entry) => entry,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    cache_key = %request.cache_key(),
                    "查询代理缓存元数据失败，跳过 304 重新验证记录"
                );
                None
            }
        };
        if existing.is_none() {
            self.record_ready(request, stored, upstream, ttl_ms).await;
            return;
        }
        let now = self.clock.now().timestamp_millis();
        let mut active = self.identity(request, stored).await;
        active.state = Set(ProxyCacheEntryState::Ready.code());
        active.verified = Set(true);
        active.last_validated_at = Set(now);
        active.last_access_at = Set(now);
        active.expires_at = Set(now + positive_millis(ttl_ms));
        active.updated_at = Set(now);
        if let Some(upstream) = upstream {
            apply_upstream(&mut active, upstream);
        }
        self.save(request, active, now).await;
    }

    /// 按节流间隔刷新最近访问时间。
    pub async fn touch_access(&self, entry: &proxy_cache_entry::Model) {
        let now = self.clock.now().timestamp_millis();
        if now - entry.last_access_at < self.last_access_update_interval_ms {
            return;
        }
        let active = proxy_cache_entry::ActiveModel {
            id: Set(entry.id),
            last_access_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        if let Err(error) = proxy_cache_entry::Entity::update(active)
            .exec(&self.db)
            .await
        {
            tracing::debug!(error = %error, id = entry.id, "刷新代理缓存访问时间失败");
        }
    }

    /// 更新条目状态。
    pub async fn mark_state(&self, request: &ProxyCacheRequest, state: ProxyCacheEntryState) {
        let entry = match self
            .find(
                request.namespace,
                &request.repository_code,
                &request.cache_key(),
            )
            .await
        {
            Ok(Some(entry)) => entry,
            Ok(None) => return,
            Err(error) => {
                tracing::debug!(
                    error = %error,
                    cache_key = %request.cache_key(),
                    "查询代理缓存元数据失败，跳过状态更新"
                );
                return;
            }
        };
        let now = self.clock.now().timestamp_millis();
        let active = proxy_cache_entry::ActiveModel {
            id: Set(entry.id),
            state: Set(state.code()),
            updated_at: Set(now),
            ..Default::default()
        };
        if let Err(error) = proxy_cache_entry::Entity::update(active)
            .exec(&self.db)
            .await
        {
            tracing::debug!(error = %error, id = entry.id, "更新代理缓存状态失败");
        }
    }

    /// 标记该缓存文件是否已经登记到领域表。
    pub async fn mark_domain_registered(
        &self,
        namespace: ProxyCacheNamespace,
        repository_code: &str,
        cache_key: &str,
        registered: bool,
    ) {
        let entry = match self.find(namespace, repository_code, cache_key).await {
            Ok(Some(entry)) => entry,
            Ok(None) => return,
            Err(error) => {
                tracing::debug!(
                    error = %error,
                    cache_key,
                    "查询代理缓存元数据失败，跳过领域登记标记更新"
                );
                return;
            }
        };
        let now = self.clock.now().timestamp_millis();
        let active = proxy_cache_entry::ActiveModel {
            id: Set(entry.id),
            domain_registered: Set(registered),
            updated_at: Set(now),
            ..Default::default()
        };
        if let Err(error) = proxy_cache_entry::Entity::update(active)
            .exec(&self.db)
            .await
        {
            tracing::debug!(error = %error, id = entry.id, "更新代理缓存登记标记失败");
        }
    }

    /// 删除缓存条目。
    pub async fn delete(&self, entry: &proxy_cache_entry::Model) {
        if let Err(error) = proxy_cache_entry::Entity::delete_by_id(entry.id)
            .exec(&self.db)
            .await
        {
            tracing::warn!(error = %error, id = entry.id, "删除代理缓存条目失败");
        }
    }

    /// 仅当条目在读取后未被其它请求更新时删除，避免清理用陈旧快照删掉新写入的条目。
    pub async fn delete_if_matches(&self, entry: &proxy_cache_entry::Model) -> bool {
        let result = proxy_cache_entry::Entity::delete_many()
            .filter(proxy_cache_entry::Column::Id.eq(entry.id))
            .filter(proxy_cache_entry::Column::UpdatedAt.eq(entry.updated_at))
            .filter(proxy_cache_entry::Column::LastAccessAt.eq(entry.last_access_at))
            .filter(proxy_cache_entry::Column::State.eq(entry.state))
            .filter(proxy_cache_entry::Column::SizeBytes.eq(entry.size_bytes))
            .exec(&self.db)
            .await;
        match result {
            Ok(outcome) => outcome.rows_affected == 1,
            Err(error) => {
                tracing::warn!(error = %error, id = entry.id, "条件删除代理缓存条目失败");
                false
            }
        }
    }

    /// 列出全部缓存条目，供清理任务遍历。
    pub async fn find_all(&self) -> Result<Vec<proxy_cache_entry::Model>, AppError> {
        proxy_cache_entry::Entity::find()
            .order_by_asc(proxy_cache_entry::Column::Id)
            .all(&self.db)
            .await
            .map_err(|error| map_db_error("列出", error))
    }

    /// 过滤出仍被领域表引用的相对路径。
    ///
    /// 按 500 一批查询 `artifact`、
    /// `crate_version`、`rustup_package_file` 的存储路径；查询异常时按「全部已引用」
    /// 返回，避免误删仍在使用的缓存文件。
    pub async fn find_domain_referenced_paths(
        &self,
        paths: &[String],
    ) -> std::collections::HashSet<String> {
        const BATCH_SIZE: usize = 500;
        let mut referenced = std::collections::HashSet::new();
        for batch in paths.chunks(BATCH_SIZE) {
            let candidates: Vec<String> = batch
                .iter()
                .filter_map(|value| normalize_path_key(value).ok())
                .collect();
            if candidates.is_empty() {
                continue;
            }
            match domain_paths(&self.db, &candidates).await {
                Ok(found) => referenced.extend(
                    found
                        .into_iter()
                        .filter_map(|v| normalize_path_key(&v).ok()),
                ),
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        "查询代理缓存领域引用失败，按全部已引用处理"
                    );
                    referenced.extend(candidates);
                }
            }
        }
        referenced
    }

    /// 底层存储句柄。
    pub fn storage(&self) -> &LocalStorage {
        &self.storage
    }

    async fn lookup(
        &self,
        namespace: ProxyCacheNamespace,
        repository_code: &str,
        cache_key: &str,
    ) -> Result<Option<proxy_cache_entry::Model>, AppError> {
        let repository_code = normalize_repository_code(repository_code);
        proxy_cache_entry::Entity::find()
            .filter(proxy_cache_entry::Column::Namespace.eq(namespace.code()))
            .filter(proxy_cache_entry::Column::RepositoryCode.eq(repository_code))
            .filter(proxy_cache_entry::Column::CacheKey.eq(cache_key))
            .one(&self.db)
            .await
            .map_err(|error| map_db_error("读取", error))
    }

    async fn identity(
        &self,
        request: &ProxyCacheRequest,
        stored: &StoredObject,
    ) -> proxy_cache_entry::ActiveModel {
        let relative = request.cache_relative_path();
        let now = self.clock.now().timestamp_millis();
        let file_modified_at = file_modified_millis(&self.storage, &relative, now).await;
        // 所有 NOT NULL 列都必须在插入时赋值；`..Default::default()` 会把它们留给
        // SeaORM 的默认值，而实体并未声明默认值，PostgreSQL/SQLite 均会报约束错误。
        proxy_cache_entry::ActiveModel {
            namespace: Set(request.namespace.code()),
            repository_code: Set(request.repository_code.clone()),
            cache_key: Set(request.cache_key()),
            storage_path: Set(to_slash(&relative)),
            size_bytes: Set(i64::try_from(stored.size).unwrap_or(i64::MAX)),
            sha256: Set(stored.sha256.clone()),
            content_type: Set(Some(request.content_type.clone())),
            state: Set(ProxyCacheEntryState::Stale.code()),
            verified: Set(false),
            domain_registered: Set(false),
            file_modified_at: Set(file_modified_at),
            fetched_at: Set(0),
            last_validated_at: Set(0),
            last_access_at: Set(now),
            expires_at: Set(0),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
    }

    async fn save(
        &self,
        request: &ProxyCacheRequest,
        active: proxy_cache_entry::ActiveModel,
        now: i64,
    ) {
        match proxy_cache_entry::Entity::insert(active.clone())
            .exec(&self.db)
            .await
        {
            Ok(_) => return,
            Err(error) if is_unique_violation(&error) => {
                tracing::debug!(error = %error, "代理缓存条目已存在，改为更新");
            }
            Err(error) => {
                tracing::warn!(error = %error, "写入代理缓存元数据失败");
                return;
            }
        }
        let existing = match self
            .find(
                request.namespace,
                &request.repository_code,
                &request.cache_key(),
            )
            .await
        {
            Ok(Some(existing)) => existing,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    cache_key = %request.cache_key(),
                    "唯一键冲突后查询代理缓存元数据失败，放弃更新"
                );
                return;
            }
        };
        let mut update = active;
        update.id = Set(existing.id);
        update.created_at = Set(existing.created_at);
        update.updated_at = Set(now);
        if let Err(error) = proxy_cache_entry::Entity::update(update)
            .exec(&self.db)
            .await
        {
            tracing::warn!(error = %error, "更新代理缓存元数据失败");
        }
    }
}

/// 尝试复用缓存条目里已登记的摘要。
///
/// 条目落库时记录的是「当时磁盘上那份文件」的大小与摘要，只要此后文件没有被重写过，
/// 就不必再整读一遍重算 SHA-256。判定依据是大小相等且修改时间不晚于条目记录的
/// `file_modified_at`；文件系统时间戳精度可能低于毫秒，故留 1 秒容差。
/// 返回 `None` 表示需要回退到真正的重算路径。
pub fn reusable_stored(
    entry: &proxy_cache_entry::Model,
    relative: &Path,
    size: u64,
    modified_ms: i64,
) -> Option<StoredObject> {
    if entry.sha256.trim().is_empty() {
        return None;
    }
    if entry.size_bytes < 0 || u64::try_from(entry.size_bytes).ok() != Some(size) {
        return None;
    }
    if modified_ms > entry.file_modified_at.saturating_add(MTIME_TOLERANCE_MS) {
        return None;
    }
    StoredObject::new(relative.to_path_buf(), size, entry.sha256.clone()).ok()
}

/// 文件系统时间戳与落库时刻之间允许的偏差。
const MTIME_TOLERANCE_MS: i64 = 1000;

/// 读取文件最后修改时间，失败回退调用方给定的当前时间。
async fn file_modified_millis(
    storage: &LocalStorage,
    relative: &std::path::Path,
    fallback_now: i64,
) -> i64 {
    let Ok(path) = storage.resolve(relative) else {
        return fallback_now;
    };
    match tokio::fs::metadata(&path).await {
        Ok(metadata) => metadata
            .modified()
            .ok()
            .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|value| i64::try_from(value.as_millis()).ok())
            .unwrap_or(fallback_now),
        Err(_) => fallback_now,
    }
}

/// TTL 规整：非正数回退 1 毫秒。
fn positive_millis(ttl_ms: u64) -> i64 {
    if ttl_ms == 0 {
        1
    } else {
        i64::try_from(ttl_ms).unwrap_or(i64::MAX)
    }
}

fn apply_upstream(active: &mut proxy_cache_entry::ActiveModel, upstream: &UpstreamMetadata) {
    active.upstream_etag = Set(upstream.etag.clone());
    active.upstream_last_modified = Set(upstream.last_modified.clone());
    active.source_fingerprint = Set(upstream.source_fingerprint.clone());
    active.source_proxy_repository_id = Set(upstream.proxy_repository_id);
    active.source_proxy_code = Set(upstream.proxy_code.clone());
    active.source_upstream_root = Set(upstream.upstream_root.clone());
}

/// 数据库错误转统一错误：日志保留底层错误，对外只暴露操作名称。
fn map_db_error(operation: &'static str, error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, operation, "代理缓存元数据数据库操作失败");
    AppError::with_message(
        ErrorCode::InternalError,
        format!("代理缓存元数据{operation}失败"),
    )
    .with_source(error)
}

/// 存储相对路径归一化：统一正斜杠、去掉空段与 `.` 段，并拒绝 `..` 与
/// Windows 不安全路径段（保留设备名、尾点/尾空格、非法字符）。
pub fn normalize_path_key(value: &str) -> Result<String, AppError> {
    normalize_relative_slash_path(value.trim()).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportFileNameInvalid,
            format!("存储相对路径不合法: {error}"),
        )
        .with_source(error)
    })
}

/// 在领域表中查找给定存储路径的引用情况。
async fn domain_paths(
    db: &DatabaseConnection,
    candidates: &[String],
) -> Result<Vec<String>, AppError> {
    use cratestack_infra::entity::{artifact, crate_version, rustup_package_file};

    let mut referenced: Vec<String> = Vec::new();
    let artifacts = artifact::Entity::find()
        .filter(artifact::Column::StoragePath.is_in(candidates.iter().cloned()))
        .all(db)
        .await
        .map_err(|error| map_db_error("查询领域引用", error))?;
    referenced.extend(artifacts.into_iter().map(|row| row.storage_path));

    let versions = crate_version::Entity::find()
        .filter(crate_version::Column::StoragePath.is_in(candidates.iter().cloned()))
        .all(db)
        .await
        .map_err(|error| map_db_error("查询领域引用", error))?;
    referenced.extend(versions.into_iter().map(|row| row.storage_path));

    let files = rustup_package_file::Entity::find()
        .filter(rustup_package_file::Column::StoragePath.is_in(candidates.iter().cloned()))
        .all(db)
        .await
        .map_err(|error| map_db_error("查询领域引用", error))?;
    referenced.extend(files.into_iter().filter_map(|row| row.storage_path));
    Ok(referenced)
}

/// 读取缓存条目所属的存储相对路径。
pub fn storage_path_of(entry: &proxy_cache_entry::Model) -> &str {
    &entry.storage_path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_ttl_falls_back_to_one_millisecond() {
        assert_eq!(positive_millis(0), 1);
        assert_eq!(positive_millis(1_800_000), 1_800_000);
    }

    #[test]
    fn path_key_normalizes_and_rejects_escape_or_windows_unsafe_segments() {
        assert_eq!(
            normalize_path_key(" cargo\\proxy/./demo//a ").expect("合法相对路径"),
            "cargo/proxy/demo/a"
        );
        for invalid in [
            "../escape",
            "cargo/../escape",
            "cargo/CON/index",
            "cargo/aux",
            "cargo/tail./a",
            "",
        ] {
            assert!(normalize_path_key(invalid).is_err(), "{invalid} 应被拒绝");
        }
    }

    #[test]
    fn unique_violation_ignores_english_error_text() {
        let error = sea_orm::DbErr::Query(sea_orm::RuntimeErr::Internal(
            "duplicate key value violates unique constraint uk_proxy_cache".to_owned(),
        ));
        assert!(!is_unique_violation(&error));
    }

    #[test]
    fn unique_violation_recognizes_record_not_inserted() {
        assert!(is_unique_violation(&sea_orm::DbErr::RecordNotInserted));
    }

    fn entry(size: i64, sha256: &str, modified_at: i64) -> proxy_cache_entry::Model {
        proxy_cache_entry::ActiveModel {
            id: Set(1),
            namespace: Set(0),
            repository_code: Set("crates-io".to_owned()),
            cache_key: Set("demo".to_owned()),
            storage_path: Set("proxy/demo".to_owned()),
            size_bytes: Set(size),
            sha256: Set(sha256.to_owned()),
            content_type: Set(None),
            state: Set(ProxyCacheEntryState::Ready.code()),
            verified: Set(true),
            domain_registered: Set(true),
            file_modified_at: Set(modified_at),
            fetched_at: Set(0),
            last_validated_at: Set(0),
            last_access_at: Set(0),
            expires_at: Set(0),
            created_at: Set(0),
            updated_at: Set(0),
            upstream_etag: Set(None),
            upstream_last_modified: Set(None),
            source_fingerprint: Set(None),
            source_proxy_repository_id: Set(None),
            source_proxy_code: Set(None),
            source_upstream_root: Set(None),
        }
        .try_into()
        .expect("active model must convert")
    }

    #[test]
    fn reusable_when_size_and_mtime_match() {
        let row = entry(64, "abc", 1_000);
        let stored = reusable_stored(&row, Path::new("proxy/demo"), 64, 1_000)
            .expect("digest must be reused");
        assert_eq!(stored.size, 64);
        assert_eq!(stored.sha256, "abc");
    }

    #[test]
    fn mtime_tolerance_absorbs_filesystem_rounding() {
        let row = entry(64, "abc", 1_000);
        assert!(
            reusable_stored(
                &row,
                Path::new("proxy/demo"),
                64,
                1_000 + MTIME_TOLERANCE_MS
            )
            .is_some()
        );
        assert!(
            reusable_stored(
                &row,
                Path::new("proxy/demo"),
                64,
                1_000 + MTIME_TOLERANCE_MS + 1
            )
            .is_none()
        );
    }

    #[test]
    fn size_change_invalidates_cached_digest() {
        let row = entry(64, "abc", 1_000);
        assert!(reusable_stored(&row, Path::new("proxy/demo"), 65, 900).is_none());
    }

    #[test]
    fn rewritten_file_invalidates_cached_digest() {
        let row = entry(64, "abc", 1_000);
        assert!(reusable_stored(&row, Path::new("proxy/demo"), 64, 5_000).is_none());
    }

    #[test]
    fn empty_or_negative_entry_is_not_reusable() {
        let blank = entry(64, "  ", 1_000);
        assert!(reusable_stored(&blank, Path::new("proxy/demo"), 64, 1_000).is_none());
        let negative = entry(-1, "abc", 1_000);
        assert!(reusable_stored(&negative, Path::new("proxy/demo"), 64, 1_000).is_none());
    }
}
