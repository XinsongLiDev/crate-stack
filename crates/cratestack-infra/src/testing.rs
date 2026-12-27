//! 集成测试共享支撑。
//!
//! 集中提供测试数据库地址、迁移目录、「软跳过」策略与**测试 schema 生命周期**，
//! 避免每个测试文件各自复制一份 `database_url()` 与 `eprintln!("跳过…")` 逻辑——
//! 后者曾在没有任何报错的情况下让 189 个集成测试变成 no-op 却仍计为 passed。
//!
//! 跳过策略：
//! - 默认（本地开发）：数据库不可用时打印提示并跳过，测试计为 passed；
//! - `CRATESTACK_TEST_REQUIRE_DB=1`（CI 必须设置）：跳过即 panic，保证红灯可见。
//!
//! Schema 生命周期：
//! - 测试库的每个用例独占一个 schema，名形如 `cratestack_<域>_it_<pid>_<seq>`；
//! - 建 schema 一律走 [`create_schema`]，它会登记到进程级待清理清单，并由
//!   [`libc::atexit`] 注册的钩子在测试进程退出时统一 `DROP SCHEMA ... CASCADE`，
//!   因此用例 panic 也不会把 schema 留在库里；
//! - 进程首次建 schema 时还会扫一遍形如 `cratestack_*_it_<pid>_<seq>` 的历史残留，
//!   只删除「进程已不存在」的那些，避免上次被 `kill -9` 打断的运行永久堆积；
//! - 服务端（`apps/cratestack-server`）不建 schema，连接固定 `search_path=public`。

use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, Statement,
};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// 默认测试数据库地址。
pub const DEFAULT_TEST_DATABASE_URL: &str =
    "postgres://cratestack:cratestack@127.0.0.1:5432/postgres";

/// 集成测试使用的数据库后端。
///
/// 默认 PostgreSQL（每个用例独立 schema）；设置 `CRATESTACK_TEST_BACKEND=sqlite`，或
/// `CRATESTACK_TEST_DATABASE_URL` 以 `sqlite:` 开头时切换为 SQLite（每个用例独立临时库文件）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestBackend {
    Postgres,
    Sqlite,
}

impl TestBackend {
    /// 按环境变量解析测试后端：`CRATESTACK_TEST_BACKEND=sqlite` 或 SQLite 测试库地址时使用 SQLite，否则使用 PostgreSQL。
    pub fn from_env() -> Self {
        match std::env::var("CRATESTACK_TEST_BACKEND") {
            Ok(value) if value.trim().eq_ignore_ascii_case("sqlite") => TestBackend::Sqlite,
            Ok(value) if !value.trim().is_empty() => {
                if database_url().starts_with("sqlite:") {
                    TestBackend::Sqlite
                } else {
                    TestBackend::Postgres
                }
            }
            _ => {
                if std::env::var("CRATESTACK_TEST_DATABASE_URL")
                    .is_ok_and(|value| value.starts_with("sqlite:"))
                {
                    TestBackend::Sqlite
                } else {
                    TestBackend::Postgres
                }
            }
        }
    }

    /// 当前测试后端是否为 SQLite。
    pub fn is_sqlite(self) -> bool {
        self == TestBackend::Sqlite
    }
}

/// 进程退出时删除的 SQLite 测试库所在目录。
static PENDING_SQLITE_DIRS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static SQLITE_CLEANUP_REGISTERED: OnceLock<()> = OnceLock::new();

/// 按当前测试后端准备一个全新的数据库连接并执行全部迁移。
///
/// - PostgreSQL：在 `CRATESTACK_TEST_DATABASE_URL` 指向的管理库里建独立 schema，连接固定到该 schema；
/// - SQLite：在系统临时目录建独立库目录 `cratestack-<prefix>-it-<pid>-<seq>/cratestack.db`，进程退出时删除。
///
/// `max_connections` 为该用例连接池上限，PostgreSQL 建议 2，SQLite 建议 4。
pub async fn connect_test_database(
    prefix: &str,
    seq: u64,
    max_connections: u32,
) -> Result<DatabaseConnection, DbErr> {
    match TestBackend::from_env() {
        TestBackend::Postgres => {
            let url = database_url();
            let admin = Database::connect(url.as_str()).await?;
            let schema = create_schema(&admin, prefix, seq).await?;
            let mut options = ConnectOptions::new(url);
            options
                .max_connections(max_connections)
                .min_connections(1)
                .sqlx_logging(false)
                .set_schema_search_path(schema);
            let database = Database::connect(options).await?;
            crate::run_migrations(&database)
                .await
                .map_err(|error| DbErr::Custom(format!("PostgreSQL 测试库迁移失败: {error}")))?;
            Ok(database)
        }
        TestBackend::Sqlite => {
            let dir = std::env::temp_dir().join(format!(
                "cratestack-{prefix}-it-{}-{seq}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).map_err(|error| {
                DbErr::Custom(format!(
                    "创建 SQLite 测试目录 {} 失败: {error}",
                    dir.display()
                ))
            })?;
            let db_path = dir.join("cratestack.db");
            let mut config = cratestack_config::Config::default();
            config.database.url = format!("sqlite://{}", db_path.display());
            config.database.max_connections = max_connections;
            config.database.min_connections = 1;
            let database = crate::connect(&config).await?;
            crate::run_migrations(&database)
                .await
                .map_err(|error| DbErr::Custom(format!("SQLite 测试库迁移失败: {error}")))?;
            register_sqlite_dir(dir);
            Ok(database)
        }
    }
}

fn register_sqlite_dir(dir: PathBuf) {
    if let Ok(mut pending) = PENDING_SQLITE_DIRS.lock() {
        pending.push(dir);
    }
    if SQLITE_CLEANUP_REGISTERED.set(()).is_ok() {
        // SAFETY: 与 flush_pending_schemas 相同的约束：extern "C" 不展开 panic，进程退出调用一次。
        unsafe {
            libc::atexit(flush_pending_sqlite_dirs);
        }
    }
}

extern "C" fn flush_pending_sqlite_dirs() {
    let dirs = match PENDING_SQLITE_DIRS.lock() {
        Ok(mut pending) => std::mem::take(&mut *pending),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    };
    for dir in dirs {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// 测试 schema 名的正则（PostgreSQL `~` 运算符使用），与 [`unique_schema`] 保持一致。
const STALE_SCHEMA_PATTERN: &str = "^cratestack_[a-z0-9_]+_it_[0-9]+_[0-9]+$";

/// 读取测试数据库地址，支持 `CRATESTACK_TEST_DATABASE_URL` 覆盖。
pub fn database_url() -> String {
    std::env::var("CRATESTACK_TEST_DATABASE_URL")
        .unwrap_or_else(|_| DEFAULT_TEST_DATABASE_URL.to_owned())
}

/// 当前是否要求集成测试必须真实执行。
///
/// `CRATESTACK_TEST_REQUIRE_DB` 取 `1` / `true` 时为真；未设置时走本地开发的软跳过。
pub fn database_required() -> bool {
    std::env::var("CRATESTACK_TEST_REQUIRE_DB").is_ok_and(|value| is_truthy(&value))
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// 报告一次集成测试跳过。
///
/// 返回 `None` 以便调用方直接 `return`；当 `CRATESTACK_TEST_REQUIRE_DB=1` 时改为 panic，
/// 避免「数据库不可用 → 测试静默通过」的假绿灯。
pub fn skip<T>(reason: impl AsRef<str>) -> Option<T> {
    let reason = reason.as_ref();
    if database_required() {
        panic!("集成测试被要求必须执行，但当前无法执行：{reason}");
    }
    eprintln!("{reason}");
    None
}

/// 生成进程内唯一的测试 schema 名。
pub fn unique_schema(prefix: &str, seq: u64) -> String {
    format!("{prefix}_{}_{}", std::process::id(), seq)
}

/// 进程内已创建、尚未删除的测试 schema。
static PENDING_SCHEMAS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 退出钩子是否已注册。
static CLEANUP_REGISTERED: OnceLock<()> = OnceLock::new();

/// 历史残留 schema 是否已扫描。
static STALE_SWEPT: OnceLock<()> = OnceLock::new();

/// 建一个独立的测试 schema 并登记到退出清理清单。
///
/// 返回的 schema 名可直接交给 `ConnectOptions::set_schema_search_path`。重复调用
/// 会先 `DROP ... CASCADE` 同名 schema，保证用例从空库开始。
pub async fn create_schema(
    admin: &DatabaseConnection,
    prefix: &str,
    seq: u64,
) -> Result<String, DbErr> {
    sweep_stale_schemas(admin).await;
    let schema = unique_schema(prefix, seq);
    admin
        .execute_unprepared(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE"))
        .await?;
    admin
        .execute_unprepared(&format!("CREATE SCHEMA {schema}"))
        .await?;
    register_pending(&schema);
    Ok(schema)
}

/// 立即删除测试 schema，并从待清理清单中移除。
pub async fn drop_schema(admin: &DatabaseConnection, schema: &str) -> Result<(), DbErr> {
    unregister_pending(schema);
    admin
        .execute_unprepared(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE"))
        .await?;
    Ok(())
}

fn register_pending(schema: &str) {
    if let Ok(mut pending) = PENDING_SCHEMAS.lock() {
        pending.push(schema.to_owned());
    }
    if CLEANUP_REGISTERED.set(()).is_ok() {
        // SAFETY: atexit 只登记函数指针，flush_pending_schemas 是 extern "C" 且不展开
        // panic，进程退出时被调用一次；重复登记已由 OnceLock 排除。
        unsafe {
            libc::atexit(flush_pending_schemas);
        }
    }
}

fn unregister_pending(schema: &str) {
    if let Ok(mut pending) = PENDING_SCHEMAS.lock() {
        pending.retain(|name| name != schema);
    }
}

/// 进程退出时删除本进程创建的全部测试 schema。
///
/// 使用独立的单线程运行时，避免依赖测试运行时是否已关闭；任何失败都只能忽略——
/// 退出钩子没有可用的错误上报通道。
extern "C" fn flush_pending_schemas() {
    let schemas = match PENDING_SCHEMAS.lock() {
        Ok(mut pending) => std::mem::take(&mut *pending),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    };
    if schemas.is_empty() {
        return;
    }
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return,
    };
    let url = database_url();
    runtime.block_on(async move {
        let admin = match Database::connect(url.as_str()).await {
            Ok(admin) => admin,
            Err(_) => return,
        };
        for schema in schemas {
            let _ = admin
                .execute_unprepared(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE"))
                .await;
        }
    });
}

/// 删除上次运行遗留的测试 schema（仅当创建它的进程已不存在）。
async fn sweep_stale_schemas(admin: &DatabaseConnection) {
    if STALE_SWEPT.set(()).is_err() {
        return;
    }
    if admin.get_database_backend() != DbBackend::Postgres {
        return;
    }
    let statement = Statement::from_string(
        DbBackend::Postgres,
        format!(
            "SELECT schema_name FROM information_schema.schemata WHERE schema_name ~ '{STALE_SCHEMA_PATTERN}'"
        ),
    );
    let Ok(rows) = admin.query_all_raw(statement).await else {
        return;
    };
    for row in rows {
        let Ok(name) = row.try_get::<String>("", "schema_name") else {
            continue;
        };
        let Some(pid) = schema_pid(&name) else {
            continue;
        };
        if pid == 0 || process_alive(pid) {
            continue;
        }
        let _ = admin
            .execute_unprepared(&format!("DROP SCHEMA IF EXISTS {name} CASCADE"))
            .await;
    }
}

/// 从 `cratestack_<域>_it_<pid>_<seq>` 里取出创建者 pid。
fn schema_pid(schema: &str) -> Option<u32> {
    let mut parts = schema.rsplit('_');
    parts.next()?;
    parts.next()?.parse().ok()
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    // SAFETY: kill(pid, 0) 只做权限与存在性检查，不向目标进程投递任何信号。
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if result == 0 {
        return true;
    }
    // EPERM 表示进程存在但不属于当前用户，同样不能清理它的 schema。
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    if pid == 0 {
        return false;
    }
    // SAFETY: OpenProcess 只请求查询退出码所需的只读权限，不修改目标进程状态；
    // 成功返回的句柄在下方统一 CloseHandle。
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        let code = unsafe { GetLastError() };
        // ERROR_INVALID_PARAMETER 表示 pid 不存在；拒绝访问等错误保守视为存活，
        // 避免误清理其他用户进程仍在使用的 schema。
        return code != ERROR_INVALID_PARAMETER;
    }
    let mut exit_code: u32 = 0;
    // SAFETY: handle 是上一行 OpenProcess 成功返回的有效句柄，exit_code 可写。
    let ok = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
    // SAFETY: handle 仍有效且只关闭一次。
    unsafe {
        CloseHandle(handle);
    };
    if ok == 0 {
        return true;
    }
    exit_code == STILL_ACTIVE as u32
}

#[cfg(not(any(unix, windows)))]
fn process_alive(_pid: u32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthy_values_are_recognised() {
        for value in ["1", "true", "TRUE", "yes", "On"] {
            assert!(is_truthy(value), "{value} 应识别为真");
        }
        for value in ["0", "false", "", "no"] {
            assert!(!is_truthy(value), "{value} 应识别为假");
        }
    }

    #[test]
    fn default_database_url_matches_docs() {
        assert!(
            DEFAULT_TEST_DATABASE_URL.starts_with("postgres://"),
            "默认测试库必须是 PostgreSQL"
        );
    }

    #[test]
    fn unique_schema_carries_creator_pid() {
        let schema = unique_schema("cratestack_job_it", 7);
        assert_eq!(
            schema,
            format!("cratestack_job_it_{}_7", std::process::id()),
            "schema 名必须带 pid 与序号"
        );
        assert_eq!(schema_pid(&schema), Some(std::process::id()));
    }

    #[test]
    fn schema_pid_requires_pid_and_seq_suffix() {
        assert_eq!(schema_pid("cratestack_job_it_123_4"), Some(123));
        assert_eq!(schema_pid("cratestack_verify"), None);
        assert_eq!(schema_pid("cratestack_job_it_x_4"), None);
    }

    #[test]
    fn current_process_is_alive() {
        assert!(process_alive(std::process::id()));
    }

    #[cfg(windows)]
    #[test]
    fn unknown_pid_is_not_alive() {
        assert!(!process_alive(u32::MAX));
    }
}
