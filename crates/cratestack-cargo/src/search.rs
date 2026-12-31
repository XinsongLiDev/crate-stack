//! Cargo registry 检索：`/api/v1/crates` 与 `/versions`。
//!
//! 先按条件取有界 crate 名称，再只加载这些 crate 的版本，
//! 版本选择复用 `crate::version` 的 SemVer 规则。代理检索只查 `source = 4` 的缓存记录；
//! 本地检索在开启索引合并时按「本地 + 代理缓存」的合并口径检索，与稀疏索引保持一致，
//! 关闭合并时才排除代理缓存行，避免 hosted 与代理缓存互相泄漏。

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use cratestack_common::page::normalize_limit;
use cratestack_common::{AppError, ErrorCode, PageResult, normalize_page, normalize_size};
use cratestack_infra::db::placeholder_of;
use cratestack_infra::entity::crate_version;
use cratestack_platform::search::{SearchCache, cache_key, key_part};
use sea_orm::sea_query::{Expr, Func, LikeExpr, Value};
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, ExprTrait, FromQueryResult, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Statement,
};
use serde::{Deserialize, Serialize};

use crate::registry::normalize_registry_code;
use crate::version::compare_ascending;

/// 代理缓存版本来源编码。
const SOURCE_PROXY_CACHE: i32 = 4;

/// `LIKE` 转义字符。取 `!` 而不是反斜杠：PostgreSQL 的字符串字面量里反斜杠需要
/// `E'\'` 前缀，SQLite 不支持该前缀，`!` 在两种后端都是普通字符。
const LIKE_ESCAPE_CHAR: char = '!';

/// 把关键字转成含转义字符的 `LIKE` 模式，`%` 与 `_` 按字面量匹配。
///
/// 未转义时 `?q=%` 会命中全部记录、`?q=_` 会命中任意单字符，与 crates.io 的检索语义不一致。
fn like_pattern(keyword: &str) -> String {
    let mut escaped = String::with_capacity(keyword.len() + 2);
    escaped.push('%');
    for character in keyword.chars() {
        if character == LIKE_ESCAPE_CHAR || character == '%' || character == '_' {
            escaped.push(LIKE_ESCAPE_CHAR);
        }
        escaped.push(character);
    }
    escaped.push('%');
    escaped
}

/// 构造大小写不敏感的 `LIKE` 条件。
///
/// 两侧都走 `LOWER`：PostgreSQL 的 `LIKE` 区分大小写、SQLite 的 `LIKE` 只对 ASCII
/// 不区分，统一 `LOWER` 后两种后端语义一致。
fn text_like(column: crate_version::Column, pattern: &str) -> Expr {
    Expr::expr(Func::lower(Expr::col(column)))
        .like(LikeExpr::new(pattern.to_owned()).escape(LIKE_ESCAPE_CHAR))
}

/// 检索关键字在名称、描述、关键词三列上取并集。
fn keyword_condition(pattern: &str) -> Expr {
    text_like(crate_version::Column::CrateName, pattern)
        .or(text_like(crate_version::Column::Description, pattern))
        .or(text_like(crate_version::Column::KeywordsJson, pattern))
}

/// 检索范围：决定 `source` 列的过滤口径。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchScope {
    /// 只检索本地发布的版本，排除代理缓存行。
    Local,
    /// 只检索代理缓存行。
    ProxyCache,
    /// 本地发布与代理缓存合并，与稀疏索引的合并口径一致。
    Merged,
}

impl SearchScope {
    /// 缓存键里区分口径的标记。
    fn cache_tag(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::ProxyCache => "proxy",
            Self::Merged => "merged",
        }
    }

    /// 原生 SQL 的 `source` 过滤片段；`Merged` 不加过滤。
    fn source_filter(self, placeholder: &str) -> Option<String> {
        match self {
            Self::Local => Some(format!("source <> {placeholder}")),
            Self::ProxyCache => Some(format!("source = {placeholder}")),
            Self::Merged => None,
        }
    }
}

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
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
    cargo_search_cache: Arc<SearchCache<CargoSearchResponse>>,
    cargo_proxy_search_cache: Arc<SearchCache<CargoSearchResponse>>,
    crate_versions_cache: Arc<SearchCache<PageResult<CrateVersionView>>>,
    /// 与 [cargo.merge].proxy_index_enabled 对齐：开启时本地检索合并代理缓存行。
    proxy_index_enabled: bool,
}

impl CargoSearchService {
    /// 构造服务；默认与稀疏索引一致，合并代理缓存行。
    pub fn new(
        db: DatabaseConnection,
        cargo_search_cache: Arc<SearchCache<CargoSearchResponse>>,
        cargo_proxy_search_cache: Arc<SearchCache<CargoSearchResponse>>,
        crate_versions_cache: Arc<SearchCache<PageResult<CrateVersionView>>>,
    ) -> Self {
        Self {
            db,
            cargo_search_cache,
            cargo_proxy_search_cache,
            crate_versions_cache,
            proxy_index_enabled: true,
        }
    }

    /// 设置是否合并代理缓存行，取值必须与稀疏索引的合并开关一致。
    pub fn with_proxy_index_enabled(mut self, enabled: bool) -> Self {
        self.proxy_index_enabled = enabled;
        self
    }

    /// `GET .../api/v1/crates?q&per_page`：检索范围随索引合并开关变化，
    /// 开启时按「本地 + 代理缓存」合并口径，关闭时只检索本地版本。
    pub async fn search(
        &self,
        registry_code: &str,
        query: Option<&str>,
        per_page: Option<i64>,
    ) -> Result<CargoSearchResponse, AppError> {
        let registry = normalize_registry_code(registry_code)?;
        let limit = normalize_limit(per_page, 10, 100);
        let scope = if self.proxy_index_enabled {
            SearchScope::Merged
        } else {
            SearchScope::Local
        };
        let normalized_query = normalize_keyword(query);
        let key = cache_key(&[
            Some(registry.clone()),
            key_part(normalized_query.as_deref()),
            Some(limit.to_string()),
            Some(scope.cache_tag().to_owned()),
        ]);
        if let Some(cached) = self.cargo_search_cache.get(&key) {
            return Ok((*cached).clone());
        }
        let response = self
            .search_from_database(&registry, normalized_query.as_deref(), limit, scope)
            .await?;
        self.cargo_search_cache
            .put(&key, Arc::new(response.clone()));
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
        let normalized_query = normalize_keyword(query);
        let key = cache_key(&[
            Some(registry.clone()),
            key_part(normalized_query.as_deref()),
            Some(limit.to_string()),
        ]);
        if let Some(cached) = self.cargo_proxy_search_cache.get(&key) {
            return Ok((*cached).clone());
        }
        let response = self
            .search_from_database(
                &registry,
                normalized_query.as_deref(),
                limit,
                SearchScope::ProxyCache,
            )
            .await?;
        self.cargo_proxy_search_cache
            .put(&key, Arc::new(response.clone()));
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
        let normalized_keyword = normalize_keyword(keyword);
        let normalized_registry = registry_code
            .filter(|value| !value.trim().is_empty())
            .map(normalize_registry_code)
            .transpose()?;
        let key = cache_key(&[
            key_part(normalized_registry.as_deref()),
            key_part(normalized_keyword.as_deref()),
            Some(safe_page.to_string()),
            Some(safe_size.to_string()),
        ]);
        if let Some(cached) = self.crate_versions_cache.get(&key) {
            return Ok((*cached).clone());
        }
        let response = self
            .search_versions_from_database(
                normalized_registry.as_deref(),
                normalized_keyword.as_deref(),
                safe_page,
                safe_size,
            )
            .await?;
        self.crate_versions_cache
            .put(&key, Arc::new(response.clone()));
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
        if let Some(keyword) = normalize_keyword(keyword) {
            let pattern = like_pattern(&keyword);
            query = query.filter(
                text_like(crate_version::Column::CrateName, &pattern)
                    .or(text_like(crate_version::Column::CrateVersion, &pattern))
                    .or(text_like(crate_version::Column::Sha256, &pattern)),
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
        scope: SearchScope,
    ) -> Result<CargoSearchResponse, AppError> {
        // 第一阶段只在数据库中取有界 crate 名称，避免把 registry 全部版本加载到内存后再分组。
        let mut name_query = crate_version::Entity::find()
            .select_only()
            .column(crate_version::Column::CrateName)
            .distinct()
            .filter(crate_version::Column::RegistryCode.eq(registry))
            .order_by_asc(crate_version::Column::CrateName)
            .limit(u64::try_from(limit).map_err(|_| AppError::new(ErrorCode::InternalError))?);
        name_query = match scope {
            SearchScope::ProxyCache => {
                name_query.filter(crate_version::Column::Source.eq(SOURCE_PROXY_CACHE))
            }
            SearchScope::Local => {
                name_query.filter(crate_version::Column::Source.ne(SOURCE_PROXY_CACHE))
            }
            SearchScope::Merged => name_query,
        };
        if let Some(keyword) = normalize_keyword(query) {
            name_query = name_query.filter(keyword_condition(&like_pattern(&keyword)));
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
        version_query = match scope {
            SearchScope::ProxyCache => {
                version_query.filter(crate_version::Column::Source.eq(SOURCE_PROXY_CACHE))
            }
            SearchScope::Local => {
                version_query.filter(crate_version::Column::Source.ne(SOURCE_PROXY_CACHE))
            }
            SearchScope::Merged => version_query,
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
            .count_distinct_crate_names(registry, query, scope)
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
        scope: SearchScope,
    ) -> Result<i64, AppError> {
        // 原生 SQL 必须按方言生成占位符：PostgreSQL 用 $1，SQLite 用 ?。
        // 每个占位符单独编号并单独绑定，避免 SQLite 下重复的 ? 需要重复绑定。
        let backend = self.db.get_database_backend();
        let mut index = 1;
        let mut values: Vec<Value> = vec![registry.into()];
        let mut sql = format!(
            "SELECT COUNT(DISTINCT crate_name) AS total FROM crate_version WHERE registry_code = {}",
            placeholder_of(backend, index)
        );
        index += 1;
        if let Some(filter) = scope.source_filter(&placeholder_of(backend, index)) {
            sql.push_str(" AND ");
            sql.push_str(&filter);
            values.push(SOURCE_PROXY_CACHE.into());
            index += 1;
        }
        if let Some(keyword) = normalize_keyword(query) {
            let pattern = like_pattern(&keyword);
            let mut clauses = Vec::with_capacity(3);
            for column in ["crate_name", "description", "keywords_json"] {
                clauses.push(format!(
                    "LOWER({column}) LIKE {} ESCAPE '{}'",
                    placeholder_of(backend, index),
                    LIKE_ESCAPE_CHAR
                ));
                values.push(pattern.clone().into());
                index += 1;
            }
            sql.push_str(&format!(" AND ({})", clauses.join(" OR ")));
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

    fn model(
        name: &str,
        version: &str,
        yanked: bool,
        description: Option<&str>,
    ) -> crate_version::Model {
        let now = cratestack_common::time::now().fixed_offset();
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
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("serde"), "%serde%");
        assert_eq!(like_pattern("100%"), "%100!%%");
        assert_eq!(like_pattern("a_b"), "%a!_b%");
        assert_eq!(like_pattern("a!b"), "%a!!b%");
        // 转义后仍保留两侧通配，仅关键字内部按字面量匹配。
        assert!(like_pattern("!").starts_with('%'));
        assert!(like_pattern("!").ends_with('%'));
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
