//! 迁移执行。
//!
//! 迁移文件位于仓库根目录 `migrations/`，命名 `YYYYMMDDHHMMSS_name.sql`，
//! 已应用的版本记录在 `rsp_schema_migrations` 表。重复执行必须幂等。

use std::path::{Path, PathBuf};

use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait};

use crate::error::InfraError;

/// 记录已应用迁移的表名。
pub const MIGRATION_TABLE: &str = "rsp_schema_migrations";

/// 默认迁移目录。
pub const DEFAULT_MIGRATIONS_DIR: &str = "migrations";

/// 执行全部未应用的迁移。
pub async fn run_migrations(db: &DatabaseConnection) -> Result<usize, InfraError> {
    run_migrations_in(db, &migrations_dir()).await
}

/// 在指定目录执行全部未应用的迁移，返回本次应用的数量。
pub async fn run_migrations_in(db: &DatabaseConnection, dir: &Path) -> Result<usize, InfraError> {
    db.execute_unprepared(&format!(
        "CREATE TABLE IF NOT EXISTS {MIGRATION_TABLE} (
            version TEXT PRIMARY KEY,
            file_name TEXT NOT NULL,
            applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )"
    ))
    .await
    .map_err(|err| InfraError::Migration(err.to_string()))?;

    let applied = applied_versions(db).await?;
    let mut pending = collect_migrations(dir)?;
    pending.sort_by(|left, right| left.0.cmp(&right.0));

    let mut count = 0;
    for (version, file_name, sql) in pending {
        if applied.iter().any(|existing| existing == &version) {
            continue;
        }

        let transaction = db
            .begin()
            .await
            .map_err(|err| InfraError::Migration(err.to_string()))?;

        transaction
            .execute_unprepared(&sql)
            .await
            .map_err(|err| InfraError::Migration(format!("{file_name} 执行失败: {err}")))?;

        transaction
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                format!("INSERT INTO {MIGRATION_TABLE} (version, file_name) VALUES ($1, $2)"),
                [version.clone().into(), file_name.clone().into()],
            ))
            .await
            .map_err(|err| InfraError::Migration(format!("{file_name} 记录失败: {err}")))?;

        transaction
            .commit()
            .await
            .map_err(|err| InfraError::Migration(err.to_string()))?;

        tracing::info!(version = %version, file = %file_name, "已应用迁移");
        count += 1;
    }

    Ok(count)
}

/// 解析迁移目录。
///
/// 优先使用 `RSP_MIGRATIONS_DIR`；未设置时依次尝试：
/// 1. 当前工作目录下的 `migrations/`（`cargo run` 从仓库根启动的场景）；
/// 2. `CARGO_MANIFEST_DIR` 向上回溯得到的仓库根下的 `migrations/`
///    （`cargo test` 的工作目录是各 crate 根，这里保证仍能找到仓库级迁移）。
///
/// 曾经的实现只回落到相对路径 `migrations`，导致 `cargo test` 找不到目录、
/// 集成测试全部静默跳过却仍计为通过。
fn migrations_dir() -> PathBuf {
    if let Ok(value) = std::env::var("RSP_MIGRATIONS_DIR") {
        return PathBuf::from(value);
    }
    if let Some(dir) = migrations_dir_candidates()
        .into_iter()
        .find(|candidate| candidate.is_dir())
    {
        return dir;
    }
    PathBuf::from(DEFAULT_MIGRATIONS_DIR)
}

/// 候选迁移目录，按优先级排列。
fn migrations_dir_candidates() -> Vec<PathBuf> {
    let mut candidates = vec![PathBuf::from(DEFAULT_MIGRATIONS_DIR)];
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    // 从 crate 根逐级向上，直到找到包含 `migrations/` 的目录（通常是仓库根）。
    for ancestor in manifest_dir.ancestors() {
        let candidate = ancestor.join(DEFAULT_MIGRATIONS_DIR);
        if candidate.is_dir() {
            candidates.push(candidate);
            break;
        }
    }
    candidates
}

async fn applied_versions(db: &DatabaseConnection) -> Result<Vec<String>, InfraError> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Postgres,
            format!("SELECT version FROM {MIGRATION_TABLE}"),
        ))
        .await
        .map_err(|err| InfraError::Migration(err.to_string()))?;

    rows.into_iter()
        .map(|row| {
            row.try_get::<String>("", "version")
                .map_err(|err| InfraError::Migration(err.to_string()))
        })
        .collect()
}

/// 读取目录内全部 `.sql` 文件，返回 (版本号, 文件名, SQL 内容)。
fn collect_migrations(dir: &Path) -> Result<Vec<(String, String, String)>, InfraError> {
    let entries = std::fs::read_dir(dir).map_err(|source| InfraError::Io {
        path: dir.display().to_string(),
        source,
    })?;

    let mut migrations = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| InfraError::Io {
            path: dir.display().to_string(),
            source,
        })?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sql") {
            continue;
        }

        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| InfraError::InvalidPath(path.display().to_string()))?
            .to_owned();

        let version = file_name
            .split_once('_')
            .map(|(version, _)| version.to_owned())
            .ok_or_else(|| {
                InfraError::Migration(format!(
                    "迁移文件名不符合 YYYYMMDDHHMMSS_name.sql: {file_name}"
                ))
            })?;

        let sql = std::fs::read_to_string(&path).map_err(|source| InfraError::Io {
            path: path.display().to_string(),
            source,
        })?;

        migrations.push((version, file_name, sql));
    }

    Ok(migrations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_directory_is_reported() {
        let error = collect_migrations(Path::new("/nonexistent/migrations"));
        assert!(matches!(error, Err(InfraError::Io { .. })));
    }

    #[test]
    fn default_candidates_include_relative_path() {
        let candidates = migrations_dir_candidates();
        assert!(
            candidates
                .iter()
                .any(|path| path == Path::new(DEFAULT_MIGRATIONS_DIR)),
            "候选目录必须包含相对路径兜底"
        );
    }

    #[test]
    fn collect_finds_repository_migrations() {
        // 保证 `cargo test` 在任意 crate 目录下都能定位到仓库级迁移目录。
        let dir = migrations_dir();
        let migrations = collect_migrations(&dir)
            .unwrap_or_else(|error| panic!("迁移目录 {} 不可读: {error}", dir.display()));
        assert!(
            !migrations.is_empty(),
            "迁移目录 {} 不应为空",
            dir.display()
        );
        assert!(
            migrations
                .iter()
                .any(|(_, file, _)| file.contains("init_schema")),
            "应包含 init_schema 迁移"
        );
    }
}
