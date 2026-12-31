//! 迁移执行。
//!
//! 迁移文件位于仓库根目录：PostgreSQL 用 `migrations/`，SQLite 用 `migrations/sqlite/`，
//! 命名 `YYYYMMDDHHMMSS_name.sql`，已应用的版本记录在 `cratestack_schema_migrations` 表。
//! 重复执行必须幂等。方言差异见 `docs/architecture/database.md`。

use std::path::{Path, PathBuf};

use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, SqlxSqliteConnector, Statement,
    TransactionTrait,
};
use sqlx::sqlite::SqlitePoolOptions;

use crate::db::placeholder_of;
use crate::error::InfraError;

/// 记录已应用迁移的表名。
pub const MIGRATION_TABLE: &str = "cratestack_schema_migrations";

/// 默认迁移目录（PostgreSQL）。
pub const DEFAULT_MIGRATIONS_DIR: &str = "migrations";

/// SQLite 迁移文件相对迁移根目录的子目录名。
pub const SQLITE_MIGRATIONS_SUBDIR: &str = "sqlite";

/// 迁移互斥的 PostgreSQL 事务级 advisory lock 键。
///
/// 多个实例同时首次启动时，每个迁移事务都先取该锁再检查版本是否已应用，
/// 避免重复执行与 `cratestack_schema_migrations` 主键冲突。
const MIGRATION_ADVISORY_LOCK_KEY: i64 = 7_583_492_751;

/// 执行全部未应用的迁移。
pub async fn run_migrations(db: &DatabaseConnection) -> Result<usize, InfraError> {
    let dir = tokio::task::spawn_blocking(migrations_dir)
        .await
        .map_err(|err| InfraError::Migration(format!("解析迁移目录失败: {err}")))?;
    run_migrations_in(db, &dir).await
}

/// 在指定迁移根目录执行全部未应用的迁移，返回本次应用的数量。
///
/// `dir` 始终是 PostgreSQL 迁移目录的语义：SQLite 后端会在其下追加 `sqlite` 子目录。
pub async fn run_migrations_in(db: &DatabaseConnection, dir: &Path) -> Result<usize, InfraError> {
    if db.get_database_backend() == DbBackend::Sqlite {
        return run_sqlite_migrations_in(db, dir).await;
    }
    run_migrations_with(db, dir).await
}

/// SQLite 迁移固定跑在一条独立连接上，结束后关闭该连接。
///
/// 原因：sqlx-sqlite 0.9 在 prepare 时缓存列元数据（`VirtualStatement::columns`），
/// 若同一连接上刚执行过 `ALTER TABLE` 改列，之后再执行 `SELECT *` / `INSERT ... RETURNING *`
/// 会按旧列数取列并触发 `index out of bounds`（`sqlx-sqlite-0.9.1/src/row.rs`）。
/// 用一次性连接跑迁移，业务连接池里就不会留下列元数据已过期的连接。
async fn run_sqlite_migrations_in(
    db: &DatabaseConnection,
    dir: &Path,
) -> Result<usize, InfraError> {
    let pool = db.get_sqlite_connection_pool();
    let options = (*pool.connect_options()).clone();
    let dedicated = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(|err| InfraError::Migration(format!("建立 SQLite 迁移连接失败: {err}")))?;
    let connection = SqlxSqliteConnector::from_sqlx_sqlite_pool(dedicated.clone());
    let result = run_migrations_with(&connection, dir).await;
    dedicated.close().await;
    result
}

/// 迁移执行的公共实现，调用方已经决定在哪个连接上执行。
async fn run_migrations_with(db: &DatabaseConnection, dir: &Path) -> Result<usize, InfraError> {
    let backend = db.get_database_backend();
    let root = dir.to_path_buf();
    let mut pending = tokio::task::spawn_blocking(move || {
        verify_versions_align(&root)?;
        let directory = backend_dir(backend, &root);
        collect_migrations(&directory)
    })
    .await
    .map_err(|err| InfraError::Migration(format!("读取迁移目录失败: {err}")))??;

    db.execute_unprepared(&create_table_statement(backend))
        .await
        .map_err(|err| InfraError::Migration(err.to_string()))?;

    let applied = applied_versions(db).await?;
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

        if backend == DbBackend::Postgres {
            transaction
                .query_one_raw(Statement::from_string(
                    backend,
                    format!("SELECT pg_advisory_xact_lock({MIGRATION_ADVISORY_LOCK_KEY})"),
                ))
                .await
                .map_err(|err| {
                    InfraError::Migration(format!("获取迁移互斥锁失败 ({file_name}): {err}"))
                })?;
        }
        if migration_already_applied(&transaction, backend, &version).await? {
            transaction
                .rollback()
                .await
                .map_err(|err| InfraError::Migration(err.to_string()))?;
            continue;
        }

        for statement in split_statements(&sql) {
            transaction
                .execute_unprepared(&statement)
                .await
                .map_err(|err| {
                    InfraError::Migration(format!(
                        "{file_name} 执行失败: {err}（语句: {statement}）"
                    ))
                })?;
        }

        transaction
            .execute_raw(record_statement(backend, &version, &file_name))
            .await
            .map_err(|err| InfraError::Migration(format!("{file_name} 记录失败: {err}")))?;

        transaction
            .commit()
            .await
            .map_err(|err| InfraError::Migration(err.to_string()))?;

        tracing::info!(
            version = %version,
            file = %file_name,
            backend = ?backend,
            "已应用迁移"
        );
        count += 1;
    }

    Ok(count)
}

/// 按方言选择迁移目录：SQLite 在根目录下追加 `sqlite` 子目录。
fn backend_dir(backend: DbBackend, root: &Path) -> PathBuf {
    match backend {
        DbBackend::Sqlite => root.join(SQLITE_MIGRATIONS_SUBDIR),
        _ => root.to_path_buf(),
    }
}

/// 记录表建表语句：PostgreSQL 的时间列由 `now()` 兜底，SQLite 由应用写入 RFC3339 文本。
fn create_table_statement(backend: DbBackend) -> String {
    let applied_at = match backend {
        DbBackend::Sqlite => "TEXT NOT NULL".to_owned(),
        _ => "TIMESTAMPTZ NOT NULL DEFAULT now()".to_owned(),
    };
    format!(
        "CREATE TABLE IF NOT EXISTS {MIGRATION_TABLE} (
            version TEXT PRIMARY KEY,
            file_name TEXT NOT NULL,
            applied_at {applied_at}
        )"
    )
}

/// 记录一条已应用迁移；SQLite 需要显式写入 `applied_at`（RFC3339 UTC）。
fn record_statement(backend: DbBackend, version: &str, file_name: &str) -> Statement {
    if matches!(backend, DbBackend::Sqlite) {
        let applied_at = cratestack_common::time::now().to_rfc3339();
        Statement::from_sql_and_values(
            backend,
            format!(
                "INSERT INTO {MIGRATION_TABLE} (version, file_name, applied_at) VALUES ({}, {}, {})",
                placeholder_of(backend, 1),
                placeholder_of(backend, 2),
                placeholder_of(backend, 3)
            ),
            [
                version.to_owned().into(),
                file_name.to_owned().into(),
                applied_at.into(),
            ],
        )
    } else {
        Statement::from_sql_and_values(
            backend,
            format!(
                "INSERT INTO {MIGRATION_TABLE} (version, file_name) VALUES ({}, {})",
                placeholder_of(backend, 1),
                placeholder_of(backend, 2)
            ),
            [version.to_owned().into(), file_name.to_owned().into()],
        )
    }
}

/// 按顶层 `;` 拆分迁移文件：SQLite 驱动一次只接受一条语句。
///
/// 拆分忽略字符串字面量、双引号标识符与 `--` 行注释中的分号，
/// 因此 `DEFAULT ';'` 之类不会误切。
pub fn split_statements(sql: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = sql.chars().collect();
    let mut index = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut in_line_comment = false;
    let mut block_comment_depth = 0usize;
    let mut dollar_tag: Option<Vec<char>> = None;

    while index < chars.len() {
        let ch = chars[index];
        if let Some(tag) = dollar_tag.as_ref() {
            if chars[index..].starts_with(tag.as_slice()) {
                current.extend(chars[index..index + tag.len()].iter());
                index += tag.len();
                dollar_tag = None;
                continue;
            }
            current.push(ch);
            index += 1;
            continue;
        }
        if in_line_comment {
            current.push(ch);
            index += 1;
            if ch == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if block_comment_depth > 0 {
            let next = chars.get(index + 1).copied();
            if ch == '/' && next == Some('*') {
                block_comment_depth += 1;
                current.push(ch);
                current.push('*');
                index += 2;
                continue;
            }
            if ch == '*' && next == Some('/') {
                block_comment_depth -= 1;
                current.push(ch);
                current.push('/');
                index += 2;
                continue;
            }
            current.push(ch);
            index += 1;
            continue;
        }
        if in_single {
            current.push(ch);
            index += 1;
            if ch == '\'' {
                if chars.get(index) == Some(&'\'') {
                    current.push('\'');
                    index += 1;
                } else {
                    in_single = false;
                }
            }
            continue;
        }
        if in_double {
            current.push(ch);
            index += 1;
            if ch == '"' {
                if chars.get(index) == Some(&'"') {
                    current.push('"');
                    index += 1;
                } else {
                    in_double = false;
                }
            }
            continue;
        }
        let next = chars.get(index + 1).copied();
        if ch == '-' && next == Some('-') {
            current.push('-');
            current.push('-');
            index += 2;
            in_line_comment = true;
            continue;
        }
        if ch == '/' && next == Some('*') {
            current.push('/');
            current.push('*');
            index += 2;
            block_comment_depth = 1;
            continue;
        }
        if ch == '\'' {
            current.push(ch);
            in_single = true;
            index += 1;
            continue;
        }
        if ch == '"' {
            current.push(ch);
            in_double = true;
            index += 1;
            continue;
        }
        if ch == '$'
            && let Some((tag, end)) = dollar_quote_tag(&chars, index)
        {
            current.extend(chars[index..=end].iter());
            index = end + 1;
            dollar_tag = Some(tag);
            continue;
        }
        if ch == ';' {
            push_statement(&mut statements, &mut current);
            index += 1;
            continue;
        }
        current.push(ch);
        index += 1;
    }
    push_statement(&mut statements, &mut current);

    statements
}

/// 把累积的语句去掉空白与前置注释后推入结果集，并清空缓冲。
fn push_statement(statements: &mut Vec<String>, current: &mut String) {
    let trimmed = current.trim();
    let statement = strip_leading_comments(trimmed);
    if statement.is_empty() {
        current.clear();
        return;
    }
    statements.push(statement.to_owned());
    current.clear();
}

/// 去掉语句开头连续的行注释与空行，保留语句本体与中间注释。
fn strip_leading_comments(text: &str) -> &str {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.starts_with("/*") {
            match skip_block_comment(rest) {
                Some(after) => {
                    rest = after.trim_start();
                    continue;
                }
                None => return "",
            }
        }
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let (line, next) = rest.split_at(line_end);
        let line = line.trim();
        if line.is_empty() || line.starts_with("--") {
            rest = next.trim_start_matches('\n');
            if rest.is_empty() {
                return rest;
            }
            continue;
        }
        return rest;
    }
}

/// 识别 `$tag$` 形式的分隔符，返回标签（含两侧 `$`）和结束位置（字符下标）。
fn dollar_quote_tag(chars: &[char], start: usize) -> Option<(Vec<char>, usize)> {
    if chars.get(start) != Some(&'$') {
        return None;
    }
    let mut end = start + 1;
    while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
        end += 1;
    }
    if chars.get(end) != Some(&'$') {
        return None;
    }
    if end > start + 1 {
        let first = chars[start + 1];
        if !(first.is_ascii_alphabetic() || first == '_') {
            return None;
        }
    }
    Some((chars[start..=end].to_vec(), end))
}

/// 跳过从当前位置开始的嵌套块注释，返回注释结束后的切片。
fn skip_block_comment(text: &str) -> Option<&str> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index].1;
        let next = chars.get(index + 1).map(|(_, value)| *value);
        if ch == '/' && next == Some('*') {
            depth += 1;
            index += 2;
            continue;
        }
        if ch == '*' && next == Some('/') {
            depth = depth.checked_sub(1)?;
            index += 2;
            if depth == 0 {
                let byte_index = chars
                    .get(index)
                    .map(|(value, _)| *value)
                    .unwrap_or(text.len());
                return Some(&text[byte_index..]);
            }
            continue;
        }
        index += 1;
    }
    None
}

/// 校验 PostgreSQL 与 SQLite 两份迁移的版本号完全一致。
///
/// 单后端场景（例如只打包了其中一份）不做拦截，只有两份目录都存在时才对账，
/// 缺失的一份会被报成 `迁移版本不一致`，避免「只改了 PostgreSQL 迁移」的半更新状态。
fn verify_versions_align(root: &Path) -> Result<(), InfraError> {
    let sqlite_dir = root.join(SQLITE_MIGRATIONS_SUBDIR);
    if !root.is_dir() || !sqlite_dir.is_dir() {
        return Ok(());
    }

    let postgres_versions = collect_migrations(root)?
        .into_iter()
        .map(|(version, _, _)| version)
        .collect::<Vec<_>>();
    let sqlite_versions = collect_migrations(&sqlite_dir)?
        .into_iter()
        .map(|(version, _, _)| version)
        .collect::<Vec<_>>();

    for version in &postgres_versions {
        if !sqlite_versions.contains(version) {
            return Err(InfraError::Migration(format!(
                "迁移版本不一致: 缺少 migrations/{SQLITE_MIGRATIONS_SUBDIR}/{version}_*.sql"
            )));
        }
    }
    for version in &sqlite_versions {
        if !postgres_versions.contains(version) {
            return Err(InfraError::Migration(format!(
                "迁移版本不一致: 缺少 migrations/{version}_*.sql"
            )));
        }
    }

    Ok(())
}

/// 解析迁移目录。
///
/// 优先使用 `CRATESTACK_MIGRATIONS_DIR`；未设置时依次尝试：
/// 1. 当前工作目录下的 `migrations/`（`cargo run` 从仓库根启动的场景）；
/// 2. `CARGO_MANIFEST_DIR` 向上回溯得到的仓库根下的 `migrations/`
///    （`cargo test` 的工作目录是各 crate 根，这里保证仍能找到仓库级迁移）。
///
/// 曾经的实现只回落到相对路径 `migrations`，导致 `cargo test` 找不到目录、
/// 集成测试全部静默跳过却仍计为通过。
fn migrations_dir() -> PathBuf {
    if let Ok(value) = std::env::var("CRATESTACK_MIGRATIONS_DIR") {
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
            db.get_database_backend(),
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

async fn migration_already_applied<C>(
    conn: &C,
    backend: DbBackend,
    version: &str,
) -> Result<bool, InfraError>
where
    C: ConnectionTrait,
{
    let statement = Statement::from_sql_and_values(
        backend,
        format!(
            "SELECT version FROM {MIGRATION_TABLE} WHERE version = {}",
            placeholder_of(backend, 1)
        ),
        [version.to_owned().into()],
    );
    let row = conn
        .query_one_raw(statement)
        .await
        .map_err(|err| InfraError::Migration(err.to_string()))?;
    Ok(row.is_some())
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

    #[test]
    fn sqlite_migrations_mirror_postgres_versions() {
        let root = migrations_dir();
        verify_versions_align(&root).expect("两份迁移版本号必须一致");
        let sqlite = collect_migrations(&backend_dir(DbBackend::Sqlite, &root))
            .expect("SQLite 迁移目录必须可读");
        assert!(!sqlite.is_empty(), "SQLite 迁移目录不应为空");
    }

    #[test]
    fn statements_split_on_top_level_semicolons() {
        let sql = "CREATE TABLE a (id INTEGER);\n-- 注释里的 ; 不切分\nCREATE INDEX i ON a (id);\n";
        let statements = split_statements(sql);
        assert_eq!(statements.len(), 2, "实际: {statements:?}");
        assert!(statements[0].starts_with("CREATE TABLE a"));
        assert!(statements[1].starts_with("CREATE INDEX i"));
    }

    #[test]
    fn semicolons_inside_literals_are_preserved() {
        let sql = "INSERT INTO a (x) VALUES ('a;b');";
        let statements = split_statements(sql);
        assert_eq!(statements.len(), 1, "实际: {statements:?}");
        assert!(statements[0].contains("'a;b'"));
    }

    #[test]
    fn comment_only_fragments_are_dropped() {
        let statements = split_statements("-- 只有注释\n");
        assert!(statements.is_empty(), "实际: {statements:?}");
    }

    #[test]
    fn create_table_statement_matches_backend() {
        assert!(
            create_table_statement(DbBackend::Postgres).contains("DEFAULT now()"),
            "PostgreSQL 记录表应用 now()"
        );
        assert!(
            create_table_statement(DbBackend::Sqlite).contains("applied_at TEXT NOT NULL"),
            "SQLite 记录表时间是 TEXT"
        );
    }

    #[test]
    fn block_comments_do_not_split_statements() {
        let sql = "CREATE TABLE a (id INTEGER);\n/* ; 块注释 ; /* 嵌套 ; */ 仍在内 ; */\nCREATE INDEX i ON a (id);";
        let statements = split_statements(sql);
        assert_eq!(statements.len(), 2, "实际: {statements:?}");
        assert!(statements[1].starts_with("CREATE INDEX i"));
    }

    #[test]
    fn dollar_quoted_bodies_are_preserved() {
        let sql = "CREATE FUNCTION f() RETURNS void AS $$ BEGIN PERFORM 1; END; $$ LANGUAGE plpgsql;\nSELECT 1;";
        let statements = split_statements(sql);
        assert_eq!(statements.len(), 2, "实际: {statements:?}");
        assert!(
            statements[0].contains("PERFORM 1; END;"),
            "实际: {statements:?}"
        );
        assert_eq!(statements[1], "SELECT 1");
    }

    #[test]
    fn tagged_dollar_quotes_are_preserved() {
        let sql = "SELECT $body$ a; $body$, 'b;c'; SELECT 2;";
        let statements = split_statements(sql);
        assert_eq!(statements.len(), 2, "实际: {statements:?}");
        assert!(statements[0].contains("$body$ a; $body$"));
    }
}
