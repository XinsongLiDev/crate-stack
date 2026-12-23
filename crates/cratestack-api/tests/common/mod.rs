//! 集成测试公共准备代码。
//!
//! 每个 `crates/cratestack-api/tests/*.rs` 是独立测试二进制，通过 `mod common;` 引入本模块。
//! 这里统一提供「独立 schema + 独立存储根目录 + 测试服务器」的准备流程，替代各文件
//! 各自复制的 `prepare()`。
//!
//! 数据库不可用一律走 `cratestack_infra::testing::skip`：默认打印提示并跳过，设置
//! `CRATESTACK_TEST_REQUIRE_DB=1` 时直接 panic，避免集成测试静默通过。

// 公共测试模块被多个独立测试二进制按需引入，各目标不会用到全部辅助函数。
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum_test::TestServer;
use cratestack_api::AppState;
use cratestack_config::Config;
use sea_orm::DatabaseConnection;

/// schema 与临时目录序号，保证并行测试互不干扰。
static SEQ: AtomicU64 = AtomicU64::new(0);

/// 集成测试环境：应用状态、数据库连接与存储根目录。
pub struct TestEnv {
    /// 已注入数据库连接的应用状态。
    pub state: Arc<AppState>,
    /// 指向独立 schema 的数据库连接。
    pub database: DatabaseConnection,
    /// 本用例独占的存储根目录。
    pub root: PathBuf,
}

/// 准备参数：跳过提示文案、schema 前缀与需要预建的存储子目录。
#[derive(Clone, Copy)]
pub struct EnvOptions<'a> {
    label: &'a str,
    prefix: &'a str,
    subdirs: &'a [&'a str],
}

impl<'a> EnvOptions<'a> {
    /// `label` 是跳过提示的前缀（如「跳过仓库域集成测试」），`prefix` 同时用于生成
    /// schema 名与临时目录名（下划线会转成短横线）。
    pub fn new(label: &'a str, prefix: &'a str) -> Self {
        Self {
            label,
            prefix,
            subdirs: &[],
        }
    }

    /// 声明存储根目录下需要预先创建的子目录，例如本地扫描需要的 `cargo`。
    pub fn subdirs(mut self, subdirs: &'a [&'a str]) -> Self {
        self.subdirs = subdirs;
        self
    }
}

/// 准备独立 schema 的数据库连接，不建存储目录、不装配应用状态。
pub async fn prepare_database(options: EnvOptions<'_>) -> Option<DatabaseConnection> {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    create_database(options.label, options.prefix, seq).await
}

/// 准备集成测试环境，不调整配置。
pub async fn prepare(options: EnvOptions<'_>) -> Option<TestEnv> {
    prepare_with(options, |_| {}).await
}

/// 准备集成测试环境，并用 `tune` 按用例需要调整配置。
pub async fn prepare_with<F>(options: EnvOptions<'_>, tune: F) -> Option<TestEnv>
where
    F: FnOnce(&mut Config),
{
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let database = create_database(options.label, options.prefix, seq).await?;
    let root = std::env::temp_dir().join(format!(
        "{}-it-{}-{}",
        options.prefix.replace('_', "-"),
        std::process::id(),
        seq
    ));
    if let Err(error) = std::fs::create_dir_all(&root) {
        return cratestack_infra::testing::skip(format!(
            "{}：创建存储目录失败（{error}）",
            options.label
        ));
    }
    for subdir in options.subdirs {
        let path = root.join(subdir);
        if let Err(error) = std::fs::create_dir_all(&path) {
            return cratestack_infra::testing::skip(format!(
                "{}：创建存储子目录 {subdir} 失败（{error}）",
                options.label
            ));
        }
    }
    let mut config = Config::default();
    config.database.url = cratestack_infra::testing::database_url();
    config.storage.root = root.clone();
    // 容量闸门默认按生产磁盘余量校验（导出 10 GiB），而集成测试跑在临时目录所在磁盘上，
    // 余量常常不足。这里统一关掉容量闸门，容量策略本身由容量专项测试覆盖。
    config.import_capacity.min_free_bytes = 0;
    config.export_capacity.min_free_bytes = 0;
    tune(&mut config);
    let state = AppState::with_database(config, database.clone());
    Some(TestEnv {
        state,
        database,
        root,
    })
}

/// 用完整路由构造测试服务器。
pub fn server(state: Arc<AppState>) -> TestServer {
    TestServer::new(cratestack_api::build_router(state)).expect("测试服务器构建失败")
}

/// 建独立 schema、连到该 schema 并执行全部迁移。
async fn create_database(label: &str, prefix: &str, seq: u64) -> Option<DatabaseConnection> {
    // PostgreSQL 每个用例独占 schema；SQLite 由 testing 模块在临时目录建独立库文件。
    // 连接池上限：单个测试二进制内用例并行执行，需要避免连接数叠加耗尽 PostgreSQL
    // 默认 max_connections=100；SQLite 建议 4 条以内。
    let max_connections = match cratestack_infra::testing::TestBackend::from_env() {
        cratestack_infra::testing::TestBackend::Postgres => 2,
        cratestack_infra::testing::TestBackend::Sqlite => 4,
    };
    match cratestack_infra::testing::connect_test_database(prefix, seq, max_connections).await {
        Ok(database) => Some(database),
        Err(error) => {
            cratestack_infra::testing::skip(format!("{label}：数据库准备失败（{error}）"))
        }
    }
}
