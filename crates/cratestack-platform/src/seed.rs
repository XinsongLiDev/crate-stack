//! 启动期播种：内置代理仓库与两个默认本地仓库。
//!
//! 全新部署不应要求用户先手工建 13 个代理再逐个绑定。这里按内置预设补齐
//! 代理仓库，并在默认本地仓库缺失时把它与全部同协议代理一起建好。
//! 所有写入都是「缺什么补什么」，已有配置不会被覆盖。

use std::collections::HashMap;

use cratestack_common::{AppError, ErrorCode};
use cratestack_infra::entity::{proxy_repository, repository, repository_proxy_binding};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set,
};

use crate::proxy::discovery;
use crate::proxy::model::{ProxyFields, ProxyProtocolSet};
use crate::proxy::preset::{ProxyPresetRegistry, ProxyUpstreamPreset};
use crate::proxy::support;
use crate::repository::model::{
    DEFAULT_CARGO_REPOSITORY_CODE, DEFAULT_FAILOVER_POLICY, DEFAULT_RUSTUP_REPOSITORY_CODE,
    RepositoryKind,
};

/// 播种结果统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeedReport {
    /// 新建的代理仓库数量。
    pub proxies_created: usize,
    /// 新建的本地仓库数量。
    pub repositories_created: usize,
    /// 新建的代理绑定数量。
    pub bindings_created: usize,
}

impl SeedReport {
    /// 是否发生了任何写入。
    pub const fn is_empty(&self) -> bool {
        self.proxies_created == 0 && self.repositories_created == 0 && self.bindings_created == 0
    }
}

/// 默认本地仓库定义。
struct DefaultRepository {
    code: &'static str,
    name: &'static str,
    kind: RepositoryKind,
    /// 排在最前面的默认代理编码。
    primary_proxy: &'static str,
}

/// 两个默认本地仓库：Cargo 本地仓库与 rustup 本地仓库。
fn default_repositories() -> [DefaultRepository; 2] {
    [
        DefaultRepository {
            code: DEFAULT_CARGO_REPOSITORY_CODE,
            name: "本地 Cargo 仓库",
            kind: RepositoryKind::Cargo,
            primary_proxy: crate::proxy::DEFAULT_CARGO_PROXY_CODE,
        },
        DefaultRepository {
            code: DEFAULT_RUSTUP_REPOSITORY_CODE,
            name: "本地 rustup 仓库",
            kind: RepositoryKind::Rustup,
            primary_proxy: crate::proxy::DEFAULT_RUSTUP_PROXY_CODE,
        },
    ]
}

/// 补齐内置代理仓库与默认本地仓库及其绑定。
///
/// 幂等：已存在的代理、仓库与绑定都不会被改写；只有本次新建的代理会被补绑到
/// 已存在的默认仓库上，用户手工删掉的绑定不会被反复重建。
pub async fn ensure_builtin(
    db: &DatabaseConnection,
    presets: &ProxyPresetRegistry,
) -> Result<SeedReport, AppError> {
    let mut report = SeedReport::default();
    let created_codes = seed_proxies(db, presets.presets(), &mut report).await?;

    let existing: HashMap<String, i64> = proxy_repository::Entity::find()
        .all(db)
        .await
        .map_err(map_db_error)?
        .into_iter()
        .map(|row| (row.code.clone(), row.id))
        .collect();

    for definition in default_repositories() {
        let repository_id = match repository::Entity::find()
            .filter(repository::Column::Code.eq(definition.code))
            .one(db)
            .await
            .map_err(map_db_error)?
        {
            Some(model) => model.id,
            None => {
                let model = repository::ActiveModel {
                    code: Set(definition.code.to_owned()),
                    name: Set(definition.name.to_owned()),
                    kind: Set(definition.kind.code()),
                    description: Set(None),
                    enabled: Set(true),
                    created_at: Set(cratestack_common::time::now().fixed_offset()),
                    updated_at: Set(cratestack_common::time::now().fixed_offset()),
                    ..Default::default()
                }
                .insert(db)
                .await
                .map_err(map_db_error)?;
                report.repositories_created += 1;
                model.id
            }
        };
        report.bindings_created += bind_missing(
            db,
            repository_id,
            definition.kind,
            &existing,
            &created_codes,
            definition.primary_proxy,
            presets.presets(),
        )
        .await?;
    }
    Ok(report)
}

/// 按预设补齐代理仓库，返回本次新建的代理编码。
async fn seed_proxies(
    db: &DatabaseConnection,
    presets: &[ProxyUpstreamPreset],
    report: &mut SeedReport,
) -> Result<Vec<String>, AppError> {
    let mut existing: Vec<String> = proxy_repository::Entity::find()
        .all(db)
        .await
        .map_err(map_db_error)?
        .into_iter()
        .map(|row| row.code)
        .collect();
    existing.sort();

    let mut created = Vec::new();
    for preset in presets {
        if existing.binary_search(&preset.id).is_ok() {
            continue;
        }
        let fields = preset_fields(preset)?;
        let now = cratestack_common::time::now().fixed_offset();
        let active = proxy_repository::ActiveModel {
            code: Set(preset.id.clone()),
            name: Set(fields.name.clone()),
            protocol_types: Set(fields.protocols.encoded()),
            upstream_base_url: Set(fields.upstream_base_url.clone()),
            cargo_index_url: Set(fields.cargo_index_url.clone()),
            cargo_crates_url: Set(fields.cargo_crates_url.clone()),
            rustup_dist_url: Set(fields.rustup_dist_url.clone()),
            rustup_update_url: Set(fields.rustup_update_url.clone()),
            enabled: Set(true),
            connect_timeout_ms: Set(fields.connect_timeout_ms),
            read_timeout_ms: Set(fields.read_timeout_ms),
            response_timeout_ms: Set(fields.response_timeout_ms),
            download_idle_timeout_ms: Set(fields.download_idle_timeout_ms),
            download_total_timeout_ms: Set(fields.download_total_timeout_ms),
            retry_count: Set(fields.retry_count),
            retry_backoff_ms: Set(fields.retry_backoff_ms),
            max_redirects: Set(fields.max_redirects),
            max_concurrent_downloads: Set(fields.max_concurrent_downloads),
            http_proxy_url: Set(fields.http_proxy_url.clone()),
            tls_verify: Set(fields.tls_verify),
            user_agent: Set(fields.user_agent.clone()),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        active.insert(db).await.map_err(map_db_error)?;
        report.proxies_created += 1;
        created.push(preset.id.clone());
    }
    Ok(created)
}

/// 把预设模板展开成可直接使用的代理字段。
fn preset_fields(preset: &ProxyUpstreamPreset) -> Result<ProxyFields, AppError> {
    let protocols = ProxyProtocolSet::from_codes(&preset.protocol_types())?;
    let origin = preset.base_url();
    let expand = |template: &str| -> Option<String> {
        let value = template.replace("{origin}", &origin);
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    let cargo_crates_url = discovery::normalize_cargo_crates_url(
        &preset.cargo_crates_url.replace("{origin}", &origin),
    );

    let mut fields = ProxyFields {
        code: Some(preset.id.clone()),
        name: preset.name.clone(),
        protocols,
        upstream_base_url: expand(&preset.cargo_index_url)
            .or_else(|| expand(&preset.rustup_dist_url))
            .map(|value| value.trim_end_matches('/').to_owned()),
        cargo_index_url: expand(&preset.cargo_index_url),
        cargo_crates_url,
        rustup_dist_url: expand(&preset.rustup_dist_url),
        rustup_update_url: expand(&preset.rustup_update_url),
        enabled: true,
        connect_timeout_ms: None,
        read_timeout_ms: None,
        response_timeout_ms: None,
        download_idle_timeout_ms: None,
        download_total_timeout_ms: None,
        retry_count: None,
        retry_backoff_ms: None,
        max_redirects: None,
        max_concurrent_downloads: None,
        http_proxy_url: None,
        tls_verify: None,
        user_agent: None,
    };
    support::apply_network_defaults(&mut fields);
    support::validate_protocol_urls(
        protocols,
        fields.cargo_index_url.as_deref(),
        fields.cargo_crates_url.as_deref(),
        fields.rustup_dist_url.as_deref(),
        fields.rustup_update_url.as_deref(),
    )?;
    Ok(fields)
}

/// 为仓库补齐缺失的绑定：仓库新建时补全部同协议代理，否则只补本次新建的代理。
async fn bind_missing(
    db: &DatabaseConnection,
    repository_id: i64,
    kind: RepositoryKind,
    proxies: &HashMap<String, i64>,
    created_codes: &[String],
    primary_proxy: &str,
    presets: &[ProxyUpstreamPreset],
) -> Result<usize, AppError> {
    let bound: Vec<i64> = repository_proxy_binding::Entity::find()
        .filter(repository_proxy_binding::Column::RepositoryId.eq(repository_id))
        .all(db)
        .await
        .map_err(map_db_error)?
        .into_iter()
        .map(|row| row.proxy_repository_id)
        .collect();
    if !bound.is_empty() && created_codes.is_empty() {
        return Ok(0);
    }

    let rows = proxy_repository::Entity::find()
        .filter(proxy_repository::Column::Id.is_in(proxies.values().copied().collect::<Vec<_>>()))
        .all(db)
        .await
        .map_err(map_db_error)?;
    let mut candidates: Vec<(i64, String)> = rows
        .into_iter()
        .filter(|row| ProxyProtocolSet::parse(&row.protocol_types).contains(kind.protocol()))
        .filter(|row| bound.is_empty() || created_codes.contains(&row.code))
        .map(|row| (row.id, row.code))
        .collect();
    let order: Vec<&str> = presets.iter().map(|preset| preset.id.as_str()).collect();
    candidates.sort_by(|left, right| {
        rank(&left.1, primary_proxy)
            .cmp(&rank(&right.1, primary_proxy))
            .then_with(|| preset_rank(&order, &left.1).cmp(&preset_rank(&order, &right.1)))
            .then_with(|| left.0.cmp(&right.0))
    });
    if candidates.is_empty() {
        return Ok(0);
    }

    let now = cratestack_common::time::now().fixed_offset();
    let mut created = 0;
    for (offset, (proxy_repository_id, _)) in candidates.iter().enumerate() {
        let active = repository_proxy_binding::ActiveModel {
            repository_id: Set(repository_id),
            proxy_repository_id: Set(*proxy_repository_id),
            priority: Set(i32::try_from(offset).unwrap_or(i32::MAX)),
            failover_policy: Set(DEFAULT_FAILOVER_POLICY.to_owned()),
            enabled: Set(true),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        active.insert(db).await.map_err(map_db_error)?;
        created += 1;
    }
    Ok(created)
}

/// 默认代理排在最前，其余按预设顺序。
fn rank(code: &str, primary: &str) -> u8 {
    u8::from(code != primary)
}

/// 预设顺序即默认优先级；非内置代理排在所有内置预设之后。
fn preset_rank(order: &[&str], code: &str) -> usize {
    order
        .iter()
        .position(|candidate| *candidate == code)
        .unwrap_or(usize::MAX)
}

/// 数据库错误统一映射为内部错误。
fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(%error, "播种内置仓库失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}
