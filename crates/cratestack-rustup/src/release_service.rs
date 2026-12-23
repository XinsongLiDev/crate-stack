//! rustup 官方发布版本目录查询与同步。
//!
//! `RustupReleaseVersionServiceImpl`、
//! `RustupReleaseCatalogParser` 与 `RustupBundledReleaseCatalogLoader`：分页查询已同步的
//! Rust 官方版本、从官方发布公告页同步、以及从服务内置目录兜底导入。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use cratestack_common::{
    AppError, CATALOG_MAX_SIZE, ErrorCode, PageResult, normalize_page, normalize_size_with,
};
use cratestack_config::{Config, RustupReleaseSyncConfig};
use cratestack_infra::entity::rustup_release_version;
use cratestack_infra::storage::LocalStorage;
use cratestack_infra::transaction_write;
use cratestack_platform::proxy::{
    DEFAULT_RUSTUP_PROXY_CODE, EffectiveProxyEndpoint, ProxyEndpointKind, ProxyFetcher,
    ProxyHealthRegistry,
};
use regex::Regex;
use scraper::{Html, Selector};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// 官方发布公告页同步来源标记。
pub const SOURCE_OFFICIAL_RELEASES: &str = "rust-blog-releases";
/// 服务内置目录同步来源标记。
pub const SOURCE_BUNDLED_RELEASES: &str = "bundled-release-catalog";
/// 同步来源类型：官方发布目录。
pub const SOURCE_KIND_OFFICIAL: i32 = 1;
/// 同步来源类型：服务内置目录。
pub const SOURCE_KIND_BUNDLED: i32 = 2;
/// 版本所属 channel，当前固定 stable。
pub const RELEASE_CHANNEL_STABLE: &str = "stable";
/// 内置目录默认资源路径。
pub const DEFAULT_BUNDLED_CATALOG_PATH: &str = "rustup/bundled-release-versions.json";
/// 发布版本目录默认每页数量，控制器 `size` 默认值。
pub const RELEASE_DEFAULT_PAGE_SIZE: u64 = 100;

/// 编译期内置的 Rust 版本目录，等价于 的 classpath 资源。
const BUNDLED_CATALOG_RESOURCE: &str =
    include_str!("../resources/rustup/bundled-release-versions.json");

/// 官方公告页链接选择器：`<a href="...">Rust 1.x.y</a>`。
static RELEASE_ANCHOR_SELECTOR: LazyLock<Result<Selector, String>> =
    LazyLock::new(|| Selector::parse("a[href]").map_err(|error| format!("{error:?}")));
/// 公告链接中的日期段 `/yyyy/MM/dd/`。
static URL_DATE_PATTERN: LazyLock<Result<Regex, String>> = LazyLock::new(|| {
    Regex::new(r"/(\d{4})/(\d{2})/(\d{2})/")
        .map_err(|error| format!("内置日期正则无法编译：{error}"))
});
/// 链接文本中的版本号 `Rust 1.x[.y]`，忽略大小写。
static VERSION_PATTERN: LazyLock<Result<Regex, String>> = LazyLock::new(|| {
    Regex::new(r"(?i)Rust\s+([0-9]+\.[0-9]+(?:\.[0-9]+)?)")
        .map_err(|error| format!("内置版本正则无法编译：{error}"))
});

/// 版本目录条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupReleaseCatalogEntry {
    /// Rust 精确发布版本。
    pub version: String,
    /// 发布日期，格式 yyyy-MM-dd。
    pub release_date: Option<String>,
    /// 官方发布公告 URL。
    pub announcement_url: Option<String>,
}

/// 内置目录 JSON 条目。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundledReleaseVersion {
    version: Option<String>,
    release_date: Option<String>,
    announcement_url: Option<String>,
}

/// 发布版本视图。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupReleaseVersionView {
    pub id: i64,
    pub version: String,
    pub channel: String,
    pub release_date: Option<String>,
    pub announcement_url: Option<String>,
    pub manifest_path: String,
    pub available: bool,
    pub source: String,
}

impl RustupReleaseVersionView {
    /// 由实体模型构造视图。
    pub fn from_model(model: &rustup_release_version::Model) -> Self {
        Self {
            id: model.id,
            version: model.version.clone(),
            channel: model.channel.clone(),
            release_date: model.release_date.clone(),
            announcement_url: model.announcement_url.clone(),
            manifest_path: model.manifest_path.clone(),
            available: model.available,
            source: model.source.clone(),
        }
    }
}

/// 版本目录同步结果。
#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RustupReleaseSyncView {
    pub imported: i32,
    pub updated: i32,
    pub total: i32,
    pub source: String,
    pub source_kind: i32,
    pub fallback_used: bool,
    pub message: String,
}

/// 发布版本目录服务。
#[derive(Debug, Clone)]
pub struct RustupReleaseService {
    db: DatabaseConnection,
    storage: LocalStorage,
    config: Config,
    health: Arc<ProxyHealthRegistry>,
}

impl RustupReleaseService {
    /// 构造服务。
    pub fn new(db: DatabaseConnection, storage: LocalStorage, config: Config) -> Self {
        let health = Arc::new(ProxyHealthRegistry::from_config(&config.proxy.health));
        Self {
            db,
            storage,
            config,
            health,
        }
    }

    /// 注入共享的代理健康注册表。
    pub fn with_health(mut self, health: Arc<ProxyHealthRegistry>) -> Self {
        self.health = health;
        self
    }

    /// 同步配置。
    fn sync_config(&self) -> &RustupReleaseSyncConfig {
        &self.config.rustup_release_sync
    }

    /// 分页查询可选择的发布版本；目录为空时先按内置目录兜底导入。
    pub async fn list(
        &self,
        keyword: Option<&str>,
        page: u64,
        size: u64,
    ) -> Result<PageResult<RustupReleaseVersionView>, AppError> {
        self.ensure_bundled_catalog_when_empty().await?;
        let page = normalize_page(page);
        let size = normalize_size_with(size, CATALOG_MAX_SIZE);
        let mut query = rustup_release_version::Entity::find()
            .filter(rustup_release_version::Column::Available.eq(true))
            .order_by_desc(rustup_release_version::Column::ReleaseDate)
            .order_by_desc(rustup_release_version::Column::Version);
        if let Some(keyword) = normalize_keyword(keyword) {
            query = query.filter(
                Condition::any()
                    .add(rustup_release_version::Column::Version.contains(keyword.as_str()))
                    .add(rustup_release_version::Column::ReleaseDate.contains(keyword.as_str())),
            );
        }
        let paginator = query.paginate(&self.db, size);
        let total = paginator.num_items().await.map_err(map_db_error)?;
        let rows = paginator.fetch_page(page - 1).await.map_err(map_db_error)?;
        let items = rows
            .iter()
            .map(RustupReleaseVersionView::from_model)
            .collect();
        Ok(PageResult::new(items, page, size, total))
    }

    /// 从 Rust 官方发布公告页同步版本目录，失败时按配置回退内置目录。
    pub async fn sync_official(&self) -> Result<RustupReleaseSyncView, AppError> {
        let official_url = self
            .sync_config()
            .effective_official_releases_url()
            .to_owned();
        match self.fetch_official_entries(&official_url).await {
            Ok(entries) => {
                self.upsert_entries(
                    &entries,
                    SOURCE_OFFICIAL_RELEASES,
                    &official_url,
                    true,
                    SOURCE_KIND_OFFICIAL,
                    false,
                    "官方 Rust 发布版本目录同步完成",
                )
                .await
            }
            Err(error) => {
                if !self.sync_config().bundled_fallback_enabled {
                    return Err(error);
                }
                tracing::warn!(%error, "官方 Rust 发布版本目录不可用，改用内置目录兜底");
                let entries = self.load_bundled_entries().await?;
                let message = format!(
                    "官方 Rust 发布版本目录不可用，已使用服务内置版本目录兜底: {}",
                    describe_error(&error)
                );
                self.upsert_entries(
                    &entries,
                    SOURCE_BUNDLED_RELEASES,
                    &self.bundled_source(),
                    false,
                    SOURCE_KIND_BUNDLED,
                    true,
                    &message,
                )
                .await
            }
        }
    }

    /// 从服务内置目录导入版本目录。
    pub async fn sync_bundled(&self) -> Result<RustupReleaseSyncView, AppError> {
        let entries = self.load_bundled_entries().await?;
        self.upsert_entries(
            &entries,
            SOURCE_BUNDLED_RELEASES,
            &self.bundled_source(),
            false,
            SOURCE_KIND_BUNDLED,
            false,
            "服务内置 Rust 版本目录导入完成",
        )
        .await
    }

    /// 内置目录的展示来源：，带 `classpath:` 前缀。
    fn bundled_source(&self) -> String {
        format!(
            "classpath:{}",
            self.sync_config().effective_bundled_catalog_path()
        )
    }

    /// 目录为空且允许兜底时，按内置目录导入一次。
    async fn ensure_bundled_catalog_when_empty(&self) -> Result<(), AppError> {
        if !self.sync_config().bundled_fallback_enabled {
            return Ok(());
        }
        let count = rustup_release_version::Entity::find()
            .filter(rustup_release_version::Column::Available.eq(true))
            .count(&self.db)
            .await
            .map_err(map_db_error)?;
        if count == 0 {
            self.sync_bundled().await?;
        }
        Ok(())
    }

    /// 拉取并解析官方发布公告页；空结果按 `RUSTUP_RELEASE_CATALOG_EMPTY` 处理。
    async fn fetch_official_entries(
        &self,
        official_url: &str,
    ) -> Result<Vec<RustupReleaseCatalogEntry>, AppError> {
        let (origin, path) = split_official_url(official_url)?;
        let endpoint = EffectiveProxyEndpoint {
            repository_code: DEFAULT_RUSTUP_PROXY_CODE.to_owned(),
            endpoint_kind: ProxyEndpointKind::RustupDist.code(),
            upstream_root: Some(origin),
            ..Default::default()
        };
        let fetcher = ProxyFetcher::new(self.db.clone(), self.config.clone(), self.storage.clone())
            .with_health(Arc::clone(&self.health));
        let max_bytes = self.config.proxy.cache.max_text_bytes;
        let max_bytes = usize::try_from(max_bytes).unwrap_or(usize::MAX);
        let html = fetcher.fetch_text(&[endpoint], &path, max_bytes).await?;
        let entries = parse_release_catalog(&html, official_url);
        if entries.is_empty() {
            return Err(AppError::new(ErrorCode::ProxyTextTooLarge));
        }
        Ok(entries)
    }

    /// 读取并解析内置目录。
    async fn load_bundled_entries(&self) -> Result<Vec<RustupReleaseCatalogEntry>, AppError> {
        let path = normalize_bundled_path(self.sync_config().effective_bundled_catalog_path());
        let text = if path == DEFAULT_BUNDLED_CATALOG_PATH {
            BUNDLED_CATALOG_RESOURCE.to_owned()
        } else {
            tokio::fs::read_to_string(&path).await.map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    return AppError::new(ErrorCode::RustupBundledReleaseCatalogMissing);
                }
                AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error)
            })?
        };
        let entries = parse_bundled_catalog(&text)?;
        if entries.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::LocalScanArchiveTargetExhausted,
                "内置 Rust 版本目录为空",
            ));
        }
        Ok(entries)
    }

    /// 按版本写入目录：不存在则新增，存在且允许覆盖则更新。
    // 参数与目录同步结果字段一一对应，拆结构体会让调用点搬运同一组值。
    #[allow(clippy::too_many_arguments)]
    async fn upsert_entries(
        &self,
        entries: &[RustupReleaseCatalogEntry],
        source: &str,
        source_url: &str,
        overwrite_existing: bool,
        source_kind: i32,
        fallback_used: bool,
        message: &str,
    ) -> Result<RustupReleaseSyncView, AppError> {
        let now = cratestack_common::time::now().fixed_offset();
        let total =
            i32::try_from(entries.len()).map_err(|_| AppError::new(ErrorCode::InternalError))?;
        let entries = entries.to_vec();
        let source = source.to_owned();
        let (imported, updated) = transaction_write(&self.db, |txn| {
            Box::pin(async move {
                let mut imported = 0i32;
                let mut updated = 0i32;
                // 一次取回本批全部已存在版本，避免逐条查询（N+1）。
                let versions: Vec<String> =
                    entries.iter().map(|entry| entry.version.clone()).collect();
                let mut existing: HashMap<String, rustup_release_version::Model> =
                    HashMap::with_capacity(versions.len());
                if !versions.is_empty() {
                    for model in rustup_release_version::Entity::find()
                        .filter(rustup_release_version::Column::Version.is_in(versions))
                        .all(txn)
                        .await
                        .map_err(map_db_error)?
                    {
                        existing.insert(model.version.clone(), model);
                    }
                }
                for entry in &entries {
                    match existing.get(entry.version.as_str()).cloned() {
                        None => {
                            let model = rustup_release_version::ActiveModel {
                                version: Set(entry.version.clone()),
                                channel: Set(RELEASE_CHANNEL_STABLE.to_owned()),
                                release_date: Set(entry.release_date.clone()),
                                announcement_url: Set(entry.announcement_url.clone()),
                                manifest_path: Set(manifest_path_of(&entry.version)),
                                available: Set(true),
                                source: Set(source.clone()),
                                created_at: Set(now),
                                updated_at: Set(now),
                                ..Default::default()
                            }
                            .insert(txn)
                            .await
                            .map_err(map_db_error)?;
                            existing.insert(model.version.clone(), model);
                            imported += 1;
                        }
                        Some(model) if overwrite_existing => {
                            let mut active: rustup_release_version::ActiveModel = model.into();
                            active.channel = Set(RELEASE_CHANNEL_STABLE.to_owned());
                            active.release_date = Set(entry.release_date.clone());
                            active.announcement_url = Set(entry.announcement_url.clone());
                            active.manifest_path = Set(manifest_path_of(&entry.version));
                            active.available = Set(true);
                            active.source = Set(source.clone());
                            active.updated_at = Set(now);
                            let model = active.update(txn).await.map_err(map_db_error)?;
                            existing.insert(model.version.clone(), model);
                            updated += 1;
                        }
                        Some(_) => {}
                    }
                }
                Ok((imported, updated))
            })
        })
        .await
        .map_err(map_txn_error)?;
        Ok(RustupReleaseSyncView {
            imported,
            updated,
            total,
            source: source_url.to_owned(),
            source_kind,
            fallback_used,
            message: message.to_owned(),
        })
    }
}

/// 解析官方发布公告页 HTML，按版本去重并按发布日期倒序。
pub fn parse_release_catalog(html: &str, base_url: &str) -> Vec<RustupReleaseCatalogEntry> {
    let base = url::Url::parse(base_url).ok();
    let document = Html::parse_document(html);
    let mut entries: Vec<RustupReleaseCatalogEntry> = Vec::new();
    let selector = match &*RELEASE_ANCHOR_SELECTOR {
        Ok(selector) => selector,
        Err(error) => {
            tracing::error!(error = %error, "内置发布公告链接选择器无法解析");
            return entries;
        }
    };
    let version_pattern = match &*VERSION_PATTERN {
        Ok(pattern) => pattern,
        Err(error) => {
            tracing::error!(error = %error, "内置发布公告版本正则无法编译");
            return entries;
        }
    };
    for element in document.select(selector) {
        let Some(href) = element.value().attr("href").map(str::trim) else {
            continue;
        };
        if href.is_empty() {
            continue;
        }
        let text = element.text().collect::<Vec<_>>().join(" ");
        let Some(version) = version_pattern
            .captures(&text)
            .and_then(|captures| captures.get(1))
            .map(|value| normalize_version(value.as_str()))
        else {
            continue;
        };
        let absolute = match base.as_ref().and_then(|base| base.join(href).ok()) {
            Some(url) => url.to_string(),
            None => href.to_owned(),
        };
        let Some(release_date) = release_date_of(&absolute).or_else(|| release_date_of(href))
        else {
            continue;
        };
        // 官方页面可能存在重定向或补丁公告重复文案，同一版本只保留第一次解析到的条目。
        if entries.iter().any(|entry| entry.version == version) {
            continue;
        }
        entries.push(RustupReleaseCatalogEntry {
            version,
            release_date: Some(release_date),
            announcement_url: Some(absolute),
        });
    }
    entries.sort_by(|left, right| compare_release_date(left, right, false));
    entries
}

/// 解析内置目录 JSON，按发布日期倒序（空日期在前，比较器反转行为）。
pub fn parse_bundled_catalog(text: &str) -> Result<Vec<RustupReleaseCatalogEntry>, AppError> {
    let rows: Vec<BundledReleaseVersion> = serde_json::from_str(text)
        .map_err(|error| AppError::new(ErrorCode::CargoExportJsonInvalid).with_source(error))?;
    let mut entries: Vec<RustupReleaseCatalogEntry> = rows
        .into_iter()
        .filter_map(|row| {
            let version = row.version.map(|value| value.trim().to_owned())?;
            if version.is_empty() {
                return None;
            }
            Some(RustupReleaseCatalogEntry {
                version,
                release_date: trim_to_none(row.release_date),
                announcement_url: trim_to_none(row.announcement_url),
            })
        })
        .collect();
    entries.sort_by(|left, right| compare_release_date(left, right, true));
    Ok(entries)
}

/// 发布日期比较：`nulls_first` 决定空日期排在最前还是最后。
fn compare_release_date(
    left: &RustupReleaseCatalogEntry,
    right: &RustupReleaseCatalogEntry,
    nulls_first: bool,
) -> Ordering {
    match (&left.release_date, &right.release_date) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => {
            if nulls_first {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        }
        (Some(_), None) => {
            if nulls_first {
                Ordering::Greater
            } else {
                Ordering::Less
            }
        }
        (Some(left), Some(right)) => right.cmp(left),
    }
}

/// 从链接中提取 `yyyy-MM-dd` 日期；非法日期返回 None。
fn release_date_of(url: &str) -> Option<String> {
    let pattern = match &*URL_DATE_PATTERN {
        Ok(pattern) => pattern,
        Err(error) => {
            tracing::error!(error = %error, "内置发布公告日期正则无法编译");
            return None;
        }
    };
    let captures = pattern.captures(url)?;
    let year = captures.get(1)?.as_str().parse::<i32>().ok()?;
    let month = captures.get(2)?.as_str().parse::<u32>().ok()?;
    let day = captures.get(3)?.as_str().parse::<u32>().ok()?;
    chrono::NaiveDate::from_ymd_opt(year, month, day)
        .map(|date| date.format("%Y-%m-%d").to_string())
}

/// 版本号只有一个小数点时补 `.0`。
fn normalize_version(version: &str) -> String {
    let trimmed = version.trim();
    if trimmed
        .chars()
        .filter(|character| *character == '.')
        .count()
        == 1
    {
        format!("{trimmed}.0")
    } else {
        trimmed.to_owned()
    }
}

fn trim_to_none(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// 官方 manifest 相对路径：`channel-rust-{version}.toml`。
fn manifest_path_of(version: &str) -> String {
    format!("channel-rust-{version}.toml")
}

/// 拆分官方 URL 为上游根与相对路径。
fn split_official_url(official_url: &str) -> Result<(String, String), AppError> {
    let url = url::Url::parse(official_url.trim()).map_err(|error| {
        AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "上游地址不合法")
            .with_source(error)
    })?;
    url.host_str().ok_or_else(|| {
        AppError::with_message(ErrorCode::CargoExportFileNameInvalid, "上游地址不合法")
    })?;
    let origin = url.origin().ascii_serialization();
    let path = url.path().trim_start_matches('/').to_owned();
    Ok((origin, path))
}

/// 归一化内置目录路径：去 `classpath:` 前缀与前导斜杠。
fn normalize_bundled_path(value: &str) -> String {
    let trimmed = value.trim();
    let without_prefix = trimmed.strip_prefix("classpath:").unwrap_or(trimmed);
    without_prefix.trim_start_matches('/').to_owned()
}

fn normalize_keyword(keyword: Option<&str>) -> Option<String> {
    keyword
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn describe_error(error: &AppError) -> String {
    let message = error.message().trim();
    if message.is_empty() {
        error.code().as_code().to_string()
    } else {
        message.to_owned()
    }
}

fn map_db_error(error: DbErr) -> AppError {
    tracing::error!(error = %error, "rustup 发布版本目录数据库操作失败");
    AppError::new(ErrorCode::InternalError).with_source(error)
}

fn map_txn_error(error: sea_orm::TransactionError<AppError>) -> AppError {
    match error {
        sea_orm::TransactionError::Connection(error) => map_db_error(error),
        sea_orm::TransactionError::Transaction(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_official_release_page() {
        let html = r#"<html><body>
            <a href="/2024/10/17/Rust-1.82.0/">Announcing Rust 1.82.0</a>
            <a href="https://blog.rust-lang.org/2024/09/05/Rust-1.81.0/">Announcing Rust 1.81.0</a>
            <a href="/2024/08/08/Rust-1.80/">Announcing Rust 1.80</a>
            <a href="/about/">About</a>
        </body></html>"#;
        let entries = parse_release_catalog(html, "https://blog.rust-lang.org/releases/");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].version, "1.82.0");
        assert_eq!(entries[0].release_date.as_deref(), Some("2024-10-17"));
        assert_eq!(
            entries[0].announcement_url.as_deref(),
            Some("https://blog.rust-lang.org/2024/10/17/Rust-1.82.0/")
        );
        assert_eq!(entries[1].version, "1.81.0");
        assert_eq!(entries[2].version, "1.80.0");
    }

    #[test]
    fn parses_nested_markup_and_entities_in_anchor_text() {
        let html = r#"<a href="/2024/10/17/Rust-1.82.0/"><span>Announcing&nbsp;Rust</span> 1.82.0 &#38; notes</a>"#;
        let entries = parse_release_catalog(html, "https://blog.rust-lang.org/releases/");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].version, "1.82.0");
    }

    #[test]
    fn deduplicates_same_version() {
        let html = r#"<a href="/2024/10/17/Rust-1.82.0/">Rust 1.82.0</a>
            <a href="/2024/10/18/Rust-1.82.0/">Rust 1.82.0 again</a>"#;
        let entries = parse_release_catalog(html, "https://blog.rust-lang.org/releases/");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].release_date.as_deref(), Some("2024-10-17"));
    }

    #[test]
    fn skips_invalid_date() {
        let html = r#"<a href="/2024/13/45/Rust-9.9.9/">Rust 9.9.9</a>"#;
        assert!(parse_release_catalog(html, "https://blog.rust-lang.org/releases/").is_empty());
    }

    #[test]
    fn parses_bundled_catalog_sorted_by_date_desc() {
        let text = r#"[
            {"version":"1.80.0","releaseDate":"2024-07-25","announcementUrl":"https://example.com/1.80.0"},
            {"version":"1.82.0","releaseDate":"2024-10-17"},
            {"version":"","releaseDate":"2024-01-01"}
        ]"#;
        let entries = parse_bundled_catalog(text).expect("内置目录应可解析");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].version, "1.82.0");
        assert_eq!(entries[0].announcement_url, None);
        assert_eq!(entries[1].version, "1.80.0");
    }

    #[test]
    fn embedded_catalog_is_parseable() {
        let entries = parse_bundled_catalog(BUNDLED_CATALOG_RESOURCE).expect("内置目录必须可解析");
        assert!(entries.len() > 10);
        assert!(entries.iter().all(|entry| !entry.version.is_empty()));
    }

    #[test]
    fn splits_official_url() {
        let (origin, path) =
            split_official_url("https://blog.rust-lang.org/releases/").expect("官方地址应可拆分");
        assert_eq!(origin, "https://blog.rust-lang.org");
        assert_eq!(path, "releases/");
    }

    #[test]
    fn normalizes_bundled_path() {
        assert_eq!(
            normalize_bundled_path("classpath:/rustup/bundled-release-versions.json"),
            "rustup/bundled-release-versions.json"
        );
    }
}
