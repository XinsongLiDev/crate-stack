//! rustup 元数据预检：在真正建任务前，逐个代理验证 manifest 是否可用。
//!
//! 预检只读上游、不写缓存、不改快照，返回每个代理的成败、耗时与解析结果，
//! 供前端在建任务前提示「哪些代理当前不可用」。

use std::time::Instant;

use chrono::{DateTime, FixedOffset, Utc};
use rsp_common::{AppError, ErrorCode};
use rsp_config::Config;
use rsp_infra::storage::LocalStorage;
use rsp_platform::proxy::support::{build_upstream_uri, rustup_dist_path};
use rsp_platform::proxy::{
    EffectiveProxyEndpoint, ProxyEndpointKind, ProxyFetcher, ProxyProtocolSet, ProxyProtocolType,
    ProxyService,
};
use rsp_platform::repository::DEFAULT_RUSTUP_REPOSITORY_CODE;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::manifest::parse_manifest;
use crate::path::{ManifestIdentity, manifest_path_for, normalize_version, parse_identity};
use crate::sync_task::{
    PROXY_SELECTION_AUTO, ProxySnapshot, describe_error, resolve_proxy_selection_mode,
};

/// 预检请求。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupMetadataCheckRequest {
    /// channel 名称，与 version 二选一。
    pub channel: Option<String>,
    /// 目标版本。
    pub version: Option<String>,
    /// 代理选择模式 code，缺省按自动处理。
    pub proxy_selection_mode: Option<i32>,
    /// 指定代理仓库 ID。
    #[serde(default)]
    pub proxy_repository_ids: Vec<i64>,
}

/// 单个代理的预检结果。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupMetadataCheckItemView {
    /// 代理仓库 ID。
    pub proxy_repository_id: Option<i64>,
    /// 代理仓库编码。
    pub proxy_code: Option<String>,
    /// 上游 dist 根地址。
    pub upstream_root: Option<String>,
    /// 实际请求的 manifest 地址。
    pub manifest_url: Option<String>,
    /// 是否成功。
    pub success: bool,
    /// HTTP 状态码，未拿到响应时为空。
    pub status_code: Option<i32>,
    /// 耗时毫秒。
    pub elapsed_millis: i64,
    /// manifest 声明的版本。
    pub version: Option<String>,
    /// 发布日期。
    pub release_date: Option<String>,
    /// 文件条目数。
    pub file_count: i64,
    /// 矩阵条目数。
    pub matrix_entry_count: i64,
    /// 失败原因；成功时为空。
    pub message: Option<String>,
}

/// 预检汇总。
#[derive(ToSchema, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupMetadataCheckView {
    /// 归一化后的请求版本。
    pub requested_version: String,
    /// 请求的 manifest 相对路径。
    pub manifest_path: String,
    /// 代理选择模式 code。
    pub proxy_selection_mode: i32,
    /// 是否至少有一个代理可用。
    pub any_success: bool,
    /// 逐个代理的结果，顺序即实际拉取顺序。
    pub items: Vec<RustupMetadataCheckItemView>,
    /// 服务端时间。
    pub server_time: DateTime<FixedOffset>,
}

/// 预检服务。
#[derive(Debug, Clone)]
pub struct RustupMetadataCheckService {
    db: DatabaseConnection,
    config: Config,
    fetcher: ProxyFetcher,
    max_text_bytes: usize,
}

impl RustupMetadataCheckService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, config: Config, storage: LocalStorage) -> Self {
        let max_text_bytes = config.proxy.cache.max_text_bytes as usize;
        let fetcher = ProxyFetcher::new(db.clone(), config.clone(), storage);
        Self {
            db,
            config,
            fetcher,
            max_text_bytes,
        }
    }

    /// 执行一次预检。
    pub async fn check(
        &self,
        request: &RustupMetadataCheckRequest,
    ) -> Result<RustupMetadataCheckView, AppError> {
        let mode = resolve_proxy_selection_mode(request.proxy_selection_mode)?;
        let raw = first_present(request.version.as_deref(), request.channel.as_deref())
            .ok_or_else(|| {
                AppError::with_message(ErrorCode::RustupVersionInvalid, "Rust 版本不能为空")
            })?;
        let requested_version = normalize_version(raw)?;
        let identity = parse_identity(&requested_version)
            .unwrap_or_else(|| ManifestIdentity::Version(requested_version.clone()));
        let manifest_path = manifest_path_for(&identity);
        let requested_label = identity.as_str();
        let proxies = self.proxies(mode, &request.proxy_repository_ids).await?;
        let mut items = Vec::with_capacity(proxies.len());
        for snapshot in &proxies {
            let endpoint = snapshot.to_endpoint();
            items.push(
                self.check_one(&endpoint, &manifest_path, &requested_label)
                    .await,
            );
        }
        let any_success = items.iter().any(|item| item.success);
        Ok(RustupMetadataCheckView {
            requested_version,
            manifest_path,
            proxy_selection_mode: mode,
            any_success,
            items,
            server_time: Utc::now().fixed_offset(),
        })
    }

    async fn check_one(
        &self,
        endpoint: &EffectiveProxyEndpoint,
        manifest_path: &str,
        requested_label: &str,
    ) -> RustupMetadataCheckItemView {
        let started = Instant::now();
        let mut item = RustupMetadataCheckItemView {
            proxy_repository_id: endpoint.proxy_repository_id,
            proxy_code: endpoint.proxy_code.clone(),
            upstream_root: endpoint.root().map(str::to_owned),
            manifest_url: None,
            success: false,
            status_code: None,
            elapsed_millis: 0,
            version: None,
            release_date: None,
            file_count: 0,
            matrix_entry_count: 0,
            message: None,
        };
        let Some(root) = endpoint.root() else {
            item.elapsed_millis = elapsed_millis(started);
            item.message = Some("代理未配置 rustup dist 根地址".to_owned());
            return item;
        };
        let upstream_path = rustup_dist_path(root, manifest_path);
        item.manifest_url = build_upstream_uri(root, &upstream_path).ok();
        let text = match self
            .fetcher
            .fetch_text(
                std::slice::from_ref(endpoint),
                &upstream_path,
                self.max_text_bytes,
            )
            .await
        {
            Ok(text) => text,
            Err(error) => {
                item.elapsed_millis = elapsed_millis(started);
                item.status_code = status_of(&error);
                item.message = Some(describe_error(&error));
                return item;
            }
        };
        match parse_manifest(&text, Some(requested_label)) {
            Ok(manifest) => {
                item.success = true;
                item.version = Some(manifest.version);
                item.release_date = manifest.release_date;
                item.file_count = i64::try_from(manifest.files.len()).unwrap_or(i64::MAX);
                item.matrix_entry_count =
                    i64::try_from(manifest.matrix_entries.len()).unwrap_or(i64::MAX);
            }
            Err(error) => {
                item.message = Some(describe_error(&error));
            }
        }
        item.elapsed_millis = elapsed_millis(started);
        item
    }

    async fn proxies(
        &self,
        mode: i32,
        proxy_repository_ids: &[i64],
    ) -> Result<Vec<ProxySnapshot>, AppError> {
        if mode == PROXY_SELECTION_AUTO {
            let service = ProxyService::new(self.db.clone(), self.config.clone())?;
            let endpoints = service
                .effective_endpoints(
                    DEFAULT_RUSTUP_REPOSITORY_CODE,
                    ProxyEndpointKind::RustupDist,
                )
                .await?;
            let proxies: Vec<ProxySnapshot> = endpoints
                .iter()
                .filter_map(ProxySnapshot::from_endpoint)
                .collect();
            if proxies.is_empty() {
                return Err(AppError::new(ErrorCode::RustupSyncProxyMissing));
            }
            return Ok(proxies);
        }
        let mut ids: Vec<i64> = Vec::new();
        for id in proxy_repository_ids {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        if ids.is_empty() {
            return Err(AppError::new(ErrorCode::RustupSyncProxyRequired));
        }
        let rows = rsp_infra::entity::proxy_repository::Entity::find()
            .filter(rsp_infra::entity::proxy_repository::Column::Id.is_in(ids.clone()))
            .all(&self.db)
            .await
            .map_err(|error| {
                AppError::with_message(ErrorCode::InternalError, "查询代理仓库失败")
                    .with_source(error)
            })?;
        let mut proxies = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(row) = rows.iter().find(|row| row.id == id) else {
                return Err(AppError::with_message(
                    ErrorCode::RustupSyncProxyInvalid,
                    format!("代理仓库不存在: {id}"),
                ));
            };
            if !row.enabled {
                return Err(AppError::with_message(
                    ErrorCode::RustupSyncProxyInvalid,
                    format!("代理仓库已停用: {}", row.code),
                ));
            }
            if !ProxyProtocolSet::parse(&row.protocol_types).contains(ProxyProtocolType::Rustup) {
                return Err(AppError::with_message(
                    ErrorCode::RustupSyncProxyInvalid,
                    format!("代理仓库未启用 rustup 协议: {}", row.code),
                ));
            }
            let Some(dist_url) = row
                .rustup_dist_url
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                return Err(AppError::with_message(
                    ErrorCode::RustupSyncProxyInvalid,
                    format!("代理仓库缺少 rustup dist 地址: {}", row.code),
                ));
            };
            proxies.push(ProxySnapshot {
                proxy_repository_id: Some(row.id),
                proxy_code: Some(row.code.clone()),
                priority: 0,
                rustup_dist_url: dist_url.to_owned(),
                connect_timeout_ms: row.connect_timeout_ms,
                read_timeout_ms: row.read_timeout_ms,
                response_timeout_ms: row.response_timeout_ms,
                download_idle_timeout_ms: row.download_idle_timeout_ms,
                download_total_timeout_ms: row.download_total_timeout_ms,
                retry_count: row.retry_count,
                retry_backoff_ms: row.retry_backoff_ms,
                max_redirects: row.max_redirects,
                max_concurrent_downloads: row.max_concurrent_downloads,
                http_proxy_url: row.http_proxy_url.clone(),
                tls_verify: row.tls_verify,
                user_agent: row.user_agent.clone(),
            });
        }
        Ok(proxies)
    }
}

fn elapsed_millis(started: Instant) -> i64 {
    i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX)
}

fn first_present<'a>(left: Option<&'a str>, right: Option<&'a str>) -> Option<&'a str> {
    match left.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => Some(value),
        None => right.map(str::trim).filter(|value| !value.is_empty()),
    }
}

fn status_of(error: &AppError) -> Option<i32> {
    // 404 被上游客户端映射成专门的错误码，文本里不带状态码，需要单独还原。
    if error.code() == ErrorCode::ProxyUpstreamNotFound {
        return Some(404);
    }
    error
        .message()
        .rsplit_once("状态码: ")
        .and_then(|(_, value)| value.trim().parse::<i32>().ok())
}
