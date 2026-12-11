//! Cargo registry 检索：`/api/v1/crates` 与 `/versions`。
//!
//! 先按条件取有界 crate 名称，再只加载这些 crate 的版本，
//! 版本选择复用 `crate::version` 的 SemVer 规则。代理检索只查 `source = 4` 的缓存记录，
//! 本地检索反之排除代理缓存，避免 hosted 与代理缓存互相泄漏。

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rsp_common::page::normalize_limit;
use rsp_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use rsp_infra::db::placeholder_of;
use rsp_infra::entity::crate_version;
use rsp_platform::search::{
    CARGO_PROXY_SEARCH, CARGO_SEARCH, CRATE_VERSIONS, SearchCache, cache_key, key_part,
};
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, ExprTrait, FromQueryResult, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Statement,
};
use serde::{Deserialize, Serialize};

use crate::registry::normalize_registry_code;
use crate::version::compare_ascending;

/// 代理缓存版本来源编码。
const SOURCE_PROXY_CACHE: i32 = 4;

/// `cargo search` 单条结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoSearchCrateResponse {
    /// crate 名称。
    pub name: String,
    /// 未 yanked 的最高版本；全部 yanked 时取最高版本；无记录时为 `-`。
    #[serde(rename = "max_version")]
    pub max_version: String,
    /// 选中版本的描述，缺失时为空字符串。
    pub description: String,
}

/// `cargo search` 分页元数据。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoSearchMetaResponse {
    /// 命中条件的 crate 名称数量。
    pub total: i64,
}

/// `cargo search` 响应。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CargoSearchResponse {
    /// 当前页 crate。
    pub crates: Vec<CargoSearchCrateResponse>,
    /// 分页元数据。
    pub meta: CargoSearchMetaResponse,
}

/// 管理端 crate 版本视图。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CrateVersionView {
    /// 版本主键。
    pub id: i64,
    /// registry 编码。
    pub registry_code: String,
    /// crate 名称。
    pub crate_name: String,
    /// crate 版本。
    pub crate_version: String,
    /// 是否已 yanked。
    pub yanked: bool,
    /// 文件字节数。
    pub size_bytes: i64,
    /// crate 文件 SHA-256。
    pub sha256: String,
    /// 来源编码。
    pub source: i32,
    /// 创建时间。
    pub created_at: DateTime<Utc>,
    /// 更新时间。
    pub updated_at: DateTime<Utc>,
    /// 许可证 SPDX 表达式。
    pub license: Option<String>,
    /// 许可证文件相对路径。
    pub license_file: Option<String>,
    /// README 相对路径。
    pub readme: Option<String>,
    /// 文档地址。
    pub documentation: Option<String>,
    /// 主页地址。
    pub homepage: Option<String>,
    /// 源码仓库地址。
    pub repository: Option<String>,
    /// 关键词列表。
    pub keywords: Vec<String>,
    /// 分类列表。
    pub categories: Vec<String>,
    /// 发布者登录名。
    pub publisher: Option<String>,
    /// 累计下载次数。
    pub downloads: i64,
    /// 最近一次下载时间。
    pub last_downloaded_at: Option<DateTime<Utc>>,
}

impl CrateVersionView {
    /// 由实体转换。
    pub fn from_model(model: &crate_version::Model) -> Self {
        Self {
            id: model.id,
            registry_code: model.registry_code.clone(),
            crate_name: model.crate_name.clone(),
            crate_version: model.crate_version.clone(),
            yanked: model.yanked,
            size_bytes: model.size_bytes,
            sha256: model.sha256.clone(),
            source: model.source,
            created_at: model.created_at.with_timezone(&Utc),
            updated_at: model.updated_at.with_timezone(&Utc),
            license: model.license.clone(),
            license_file: model.license_file.clone(),
            readme: model.readme.clone(),
            documentation: model.documentation.clone(),
            homepage: model.homepage.clone(),
            repository: model.repository.clone(),
            keywords: parse_text_list(model.keywords_json.as_deref()),
            categories: parse_text_list(model.categories_json.as_deref()),
            publisher: model.publisher.clone(),
            downloads: model.downloads,
            last_downloaded_at: model
                .last_downloaded_at
                .map(|value| value.with_timezone(&Utc)),
        }
    }
}

/// 解析 JSON 字符串数组列，非法内容按空列表处理，避免影响检索。
fn parse_text_list(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|text| serde_json::from_str::<Vec<String>>(text).ok())
        .unwrap_or_default()
}

/// Cargo 检索服务。
#[derive(Debug, Clone)]
pub struct CargoSearchService {
    db: DatabaseConnection,
    cache: Arc<SearchCache>,
}

impl CargoSearchService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, cache: Arc<SearchCache>) -> Self {
        Self { db, cache }
    }

    /// `GET .../api/v1/crates?q&per_page`：只检索本地（非代理缓存）版本。
    pub async fn search(
        &self,
        registry_code: &str,
        query: Option<&str>,
        per_page: Option<i64>,
    ) -> Result<CargoSearchResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let limit = normalize_limit(per_page, 10, 100);
        let key = cache_key(&[
            Some(registry.clone()),
            key_part(query),
            Some(limit.to_string()),
        ]);
        if let Some(cached) = self.cache.get::<CargoSearchResponse>(CARGO_SEARCH, &key) {
            return Ok((*cached).clone());
        }
        let response = self
            .search_from_database(&registry, query, limit, false)
            .await?;
        self.cache
            .put(CARGO_SEARCH, &key, Arc::new(response.clone()));
        Ok(response)
    }

    /// `GET .../proxy-api/api/v1/crates?q&per_page`：只检索代理缓存版本。
    pub async fn proxy_search(
        &self,
        registry_code: &str,
        query: Option<&str>,
        per_page: Option<i64>,
    ) -> Result<CargoSearchResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let limit = normalize_limit(per_page, 10, 100);
        let key = cache_key(&[
            Some(registry.clone()),
            key_part(query),
            Some(limit.to_string()),
        ]);
        if let Some(cached) = self
            .cache
            .get::<CargoSearchResponse>(CARGO_PROXY_SEARCH, &key)
        {
            return Ok((*cached).clone());
        }
        let response = self
            .search_from_database(&registry, query, limit, true)
            .await?;
        self.cache
            .put(CARGO_PROXY_SEARCH, &key, Arc::new(response.clone()));
        Ok(response)
    }

    /// `GET /api/cargo/{registry}/versions?keyword&page&size`：管理端版本列表。
    pub async fn search_versions(
        &self,
        registry_code: Option<&str>,
        keyword: Option<&str>,
        page: u64,
        size: u64,
    ) -> Result<PageResult<CrateVersionView>, AppError> {
        let safe_page = normalize_page(page);
        let safe_size = normalize_size(size);
        let key = cache_key(&[
            key_part(registry_code),
            key_part(keyword),
            Some(safe_page.to_string()),
            Some(safe_size.to_string()),
        ]);
        if let Some(cached) = self
            .cache
            .get::<PageResult<CrateVersionView>>(CRATE_VERSIONS, &key)
        {
            return Ok((*cached).clone());
        }
        let response = self
            .search_versions_from_database(registry_code, keyword, safe_page, safe_size)
            .await?;
        self.cache
            .put(CRATE_VERSIONS, &key, Arc::new(response.clone()));
        Ok(response)
    }

    async fn search_versions_from_database(
        &self,
        registry_code: Option<&str>,
        keyword: Option<&str>,
        safe_page: u64,
        safe_size: u64,
    ) -> Result<PageResult<CrateVersionView>, AppError> {
        let mut query = crate_version::Entity::find()
            .order_by_desc(crate_version::Column::UpdatedAt)
            .order_by_desc(crate_version::Column::Id);
        if let Some(code) = registry_code.filter(|value| !value.trim().is_empty()) {
            let registry = normalize_registry_code(code)?;
            query = query.filter(crate_version::Column::RegistryCode.eq(registry));
        }
        if let Some(keyword) = keyword.map(str::trim).filter(|value| !value.is_empty()) {
            let pattern = format!("%{}%", keyword.to_lowercase());
            query = query.filter(
                crate_version::Column::CrateName
                    .like(&pattern)
                    .or(crate_version::Column::CrateVersion.like(&pattern))
                    .or(crate_version::Column::Sha256.like(&pattern)),
            );
        }
        let paginator = query.paginate(&self.db, safe_size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator
            .fetch_page(safe_page.saturating_sub(1))
            .await
            .map_err(map_db_error)?;
        let items = rows.iter().map(CrateVersionView::from_model).collect();
        Ok(PageResult::new(items, safe_page, safe_size, total))
    }

    async fn search_from_database(
        &self,
        registry: &str,
        query: Option<&str>,
        limit: i64,
        proxy_only: bool,
    ) -> Result<CargoSearchResponse, AppError> {
        // 第一阶段只在数据库中取有界 crate 名称，避免把 registry 全部版本加载到内存后再分组。
        let mut name_query = crate_version::Entity::find()
            .select_only()
            .column(crate_version::Column::CrateName)
            .distinct()
            .filter(crate_version::Column::RegistryCode.eq(registry))
            .order_by_asc(crate_version::Column::CrateName)
            .limit(limit as u64);
        name_query = if proxy_only {
            name_query.filter(crate_version::Column::Source.eq(SOURCE_PROXY_CACHE))
        } else {
            name_query.filter(crate_version::Column::Source.ne(SOURCE_PROXY_CACHE))
        };
        if let Some(keyword) = query.map(str::trim).filter(|value| !value.is_empty()) {
            name_query = name_query.filter(
                crate_version::Column::CrateName.like(format!("%{}%", keyword.to_lowercase())),
            );
        }
        let names: Vec<String> = name_query
            .into_tuple::<String>()
            .all(&self.db)
            .await
            .map_err(map_db_error)?;
        if names.is_empty() {
            return Ok(CargoSearchResponse {
                crates: Vec::new(),
                meta: CargoSearchMetaResponse { total: 0 },
            });
        }

        // 第二阶段仅读取当前页 crate 的版本，版本选择仍复用统一的 semver 规则。
        let mut version_query = crate_version::Entity::find()
            .filter(crate_version::Column::RegistryCode.eq(registry))
            .filter(crate_version::Column::CrateName.is_in(names.clone()));
        version_query = if proxy_only {
            version_query.filter(crate_version::Column::Source.eq(SOURCE_PROXY_CACHE))
        } else {
            version_query.filter(crate_version::Column::Source.ne(SOURCE_PROXY_CACHE))
        };
        let rows = version_query.all(&self.db).await.map_err(map_db_error)?;
        let mut grouped: BTreeMap<String, Vec<crate_version::Model>> = BTreeMap::new();
        for row in rows {
            grouped.entry(row.crate_name.clone()).or_default().push(row);
        }
        let crates = grouped
            .into_iter()
            .map(|(name, versions)| {
                let selected = select_search_entry(&versions);
                CargoSearchCrateResponse {
                    name,
                    max_version: selected
                        .map(|model| model.crate_version.clone())
                        .unwrap_or_else(|| "-".to_owned()),
                    description: selected
                        .and_then(|model| model.description.clone())
                        .unwrap_or_default(),
                }
            })
            .collect();
        let total = self
            .count_distinct_crate_names(registry, query, proxy_only)
            .await?;
        Ok(CargoSearchResponse {
            crates,
            meta: CargoSearchMetaResponse { total },
        })
    }

    async fn count_distinct_crate_names(
        &self,
        registry: &str,
        query: Option<&str>,
        proxy_only: bool,
    ) -> Result<i64, AppError> {
        // 原生 SQL 必须按方言生成占位符：PostgreSQL 用 $1，SQLite 用 ?。
        let backend = self.db.get_database_backend();
        let first = placeholder_of(backend, 1);
        let second = placeholder_of(backend, 2);
        let source_filter = if proxy_only {
            format!("source = {second}")
        } else {
            format!("source <> {second}")
        };
        let mut sql = format!(
            "SELECT COUNT(DISTINCT crate_name) AS total FROM crate_version WHERE registry_code = {first} AND {source_filter}"
        );
        let mut values = vec![registry.into(), SOURCE_PROXY_CACHE.into()];
        if let Some(keyword) = query.map(str::trim).filter(|value| !value.is_empty()) {
            sql.push_str(&format!(
                " AND crate_name LIKE {}",
                placeholder_of(backend, 3)
            ));
            values.push(format!("%{}%", keyword.to_lowercase()).into());
        }
        let statement = Statement::from_sql_and_values(backend, sql, values);
        let row = Total::find_by_statement(statement)
            .one(&self.db)
            .await
            .map_err(map_db_error)?;
        Ok(row.and_then(|value| value.total).unwrap_or(0))
    }
}

#[derive(Debug, FromQueryResult)]
struct Total {
    total: Option<i64>,
}

/// 选择检索条目：优先未 yanked 的最高版本，其次最高版本。
pub fn select_search_entry(rows: &[crate_version::Model]) -> Option<&crate_version::Model> {
    pick_highest(rows.iter().filter(|row| !row.yanked)).or_else(|| pick_highest(rows.iter()))
}

fn pick_highest<'a>(
    candidates: impl Iterator<Item = &'a crate_version::Model>,
) -> Option<&'a crate_version::Model> {
    let mut best: Option<&crate_version::Model> = None;
    for row in candidates {
        best = match best {
            Some(current)
                if compare_ascending(&row.crate_version, &current.crate_version)
                    != std::cmp::Ordering::Greater =>
            {
                Some(current)
            }
            _ => Some(row),
        };
    }
    best
}

/// 检索关键字规整：去空白、转小写。
pub fn normalize_keyword(keyword: Option<&str>) -> Option<String> {
    keyword
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_lowercase())
}

fn map_db_error(error: sea_orm::DbErr) -> AppError {
    tracing::error!(error = %error, "Cargo 检索查询失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn model(
        name: &str,
        version: &str,
        yanked: bool,
        description: Option<&str>,
    ) -> crate_version::Model {
        let now = Utc::now().fixed_offset();
        crate_version::Model {
            id: 1,
            registry_code: "hosted".to_owned(),
            crate_name: name.to_owned(),
            crate_display_name: Some(name.to_owned()),
            crate_version: version.to_owned(),
            semver_key: Some(version.to_owned()),
            dependencies_json: "[]".to_owned(),
            features_json: "{}".to_owned(),
            features2_json: None,
            links: None,
            rust_version: None,
            description: description.map(str::to_owned),
            license: None,
            license_file: None,
            readme: None,
            documentation: None,
            homepage: None,
            repository: None,
            keywords_json: None,
            categories_json: None,
            publisher: None,
            downloads: 0,
            last_downloaded_at: None,
            published_at: None,
            yanked,
            size_bytes: 1,
            sha256: "a".repeat(64),
            file_name: format!("{name}-{version}.crate"),
            storage_path: format!("cargo/hosted/{name}/{version}.crate"),
            source: 1,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn search_entry_prefers_highest_unyanked_version() {
        let rows = vec![
            model("demo", "0.1.0", false, Some("旧")),
            model("demo", "0.2.0", true, Some("yanked")),
            model("demo", "0.3.0", false, Some("新")),
        ];
        let selected = select_search_entry(&rows).expect("应选中一条");
        assert_eq!(selected.crate_version, "0.3.0");
    }

    #[test]
    fn search_entry_falls_back_to_highest_yanked_version() {
        let rows = vec![
            model("demo", "0.1.0", true, None),
            model("demo", "0.2.0", true, None),
        ];
        let selected = select_search_entry(&rows).expect("应选中一条");
        assert_eq!(selected.crate_version, "0.2.0");
    }

    #[test]
    fn keyword_is_normalized() {
        assert_eq!(
            normalize_keyword(Some("  Serde ")),
            Some("serde".to_owned())
        );
        assert_eq!(normalize_keyword(Some("   ")), None);
        assert_eq!(normalize_keyword(None), None);
    }
}
