# 数据库后端

## 本文档回答什么

Rust 版支持哪些数据库后端、后端如何选择、连接与迁移执行约定，以及 PostgreSQL 与 SQLite 之间的方言差异。
表结构本体见 [data-model.md](data-model.md)，配置键见 [../protocols/config.md](../protocols/config.md)。

## 支持矩阵

| 后端 | 驱动 | 版本要求 | 状态 |
| --- | --- | --- | --- |
| PostgreSQL | `sea-orm` 的 `sqlx-postgres` | 14 及以上 | 已实现 |
| SQLite | `sea-orm` 的 `sqlx-sqlite` + `sqlx/sqlite-bundled` | 内嵌 SQLite 3（`libsqlite3-sys` 0.40） | 已实现（单进程部署） |

SQLite 通过 `bundled` 静态编译，构建与运行都不依赖系统 `libsqlite3.so`、`sqlite3.dll` 或 pkg-config；
因此 Linux 与 Windows 产物都是自包含单文件。

为什么是双后端而不是只留一个：

- 单机内网场景（离线仓库、评测环境、个人开发机）不该被迫再准备一个数据库实例，SQLite 让
  「一个可执行文件 + 一个 `.db` 文件」就能跑起来。
- 多进程与高并发同步任务必须用 PostgreSQL：SQLite 只有单写者，且不支持 `SELECT ... FOR UPDATE`。
- 后端由 URL 的 scheme 决定而不是新增 `backend` 配置键，是为了不制造两处可能冲突的事实来源。
- 迁移按方言分两份而不是运行时改写 SQL：自增、时间、布尔、占位符的差异在文本层面无法可靠自动转换，
  两份显式脚本可读、可 diff、可直接在 `sqlite3` CLI 里验证。

代价是每个新增迁移必须提交两份方言脚本且版本号一致，Windows 与 Linux 多平台打包的目标三元组见
[../operations/packaging.md](../operations/packaging.md)。

## 后端选择

后端**由 `database.url` 的 scheme 决定**，不提供额外的 `backend` 配置键，避免两处事实不一致：

| URL 前缀 | 后端 | 示例 |
| --- | --- | --- |
| `postgres://` | PostgreSQL | `postgres://cratestack:cratestack@127.0.0.1:5432/cratestack` |
| `sqlite:`、`sqlite://` | SQLite | `sqlite://data/cratestack.db` |

约束：

- 其它 scheme 启动即失败，错误信息 `database.url 的 scheme 不受支持`。
- SQLite 相对路径相对于**进程工作目录**解析；父目录不存在时自动创建。
- SQLite URL 中的路径分隔符统一按 `/` 处理：`cratestack_infra::connect` 会先把 `sqlite:` 连接串里的 `\` 规范化为 `/`，
  因此 Windows 下 `sqlite://C:\data\cratestack.db` 与 `sqlite://C:/data/cratestack.db` 等价；PostgreSQL 连接串原样传递。
- SQLite 单文件即整库，业务表与 `cratestack_schema_migrations` 位于同一文件。
- 业务表中的文件路径（`artifact.storage_path`、`crate_version.storage_path`、`rustup_package_file.storage_path`、`proxy_cache_entry.storage_path` 等）与 `sha256_mtime_cache.file_path` 一律保存相对 `storage.root` 的 `/` 分隔路径；写入前与读取后都经 `normalize_relative_slash_path` / `storage_relative_slash_path` 校验，禁止写入平台绝对路径。`LocalStorage::resolve` 另用 `StorageRelativePath::from_path` 约束相对路径后再按平台拼接。
- 默认值是 SQLite（`DatabaseConfig::default()` 与 `config/default.toml` 均为
  `sqlite://data/cratestack.db`），单机内网开箱即可启动，不需要任何外部数据库组件。改用 PostgreSQL 时把
  `database.url` 换成 `postgres://` 连接串，或用 `CRATESTACK_DATABASE__URL` 覆盖。
- SQLite 是单进程后端：多实例或高并发发布/同步部署必须换成 PostgreSQL。

### 账号外置

账号有两种写法，二选一即可：

1. **内联**：`url = "postgres://user:pass@host:5432/db"`。
2. **外置**：`url = "postgres://host:5432/db"` + `username` / `password` 两个独立键。

外置写法用于把口令从配置文件挪到环境变量或密钥注入（`CRATESTACK_DATABASE__USERNAME` /
`CRATESTACK_DATABASE__PASSWORD`），避免口令出现在 `config/default.toml` 与 `--print-config` 输出里。
`DatabaseConfig::resolved_url()` 负责合并：把外置值按 RFC 3986 的 userinfo 规则做百分号编码后写入
`url`，再交给驱动。因此口令里出现 `@`、`:`、`/`、`#`、`?`、空格、字面量 `%` 都不需要手工转义——
驱动侧 `sqlx` 的 `parse_from_url` 会对 userinfo 做对应的百分号解码。

- 非空的外置值**覆盖** `url` 里内联的账号；空白字符串按未设置处理。
- 两者都未设置时 `resolved_url()` 原样返回 `url`，不解析也不改写，因此 `sqlite:` 不受影响。
- 外置账号只支持 `postgres`：写在 `sqlite:` 上启动即失败，
  错误信息 `database.url 的 scheme \`sqlite\` 不支持 database.username / database.password，账号只能写在 url 里`。
- `url` 无法解析为合法 URL 时启动即失败，错误信息 `database.url 无法解析为连接串: <原因>`。
- `--print-config` 渲染时 `database.password` 一律替换为 `***`，与 `url` 内联口令的脱敏规则一致。

## 连接参数

| 参数 | PostgreSQL | SQLite |
| --- | --- | --- |
| `database.url` | `postgres://` 连接串（可省略 userinfo） | `sqlite://<路径>` |
| `database.username` | 可选，外置用户名，覆盖 `url` 内联值 | 不支持，设置后启动即失败 |
| `database.password` | 可选，外置口令，覆盖 `url` 内联值 | 不支持，设置后启动即失败 |
| `database.max_connections` | 连接池上限，默认 20 | 连接池上限，默认 20；建议 4 到 8 |
| `database.min_connections` | 默认 8 | 强制规整为 1 |
| `database.acquire_timeout_ms` | 取连接超时，默认 3000 | 取连接超时，默认 3000，同时作为 `busy_timeout` |
| `search_path` | 固定 `public` | 不设置（SQLite 无 schema 概念） |
| 日志 | `sqlx_logging(false)` | `sqlx_logging(false)` |

SQLite 建连时固定设置：

- `create_if_missing = true`：首次启动自动建库，不需要手工 `sqlite3 file.db`。
- `journal_mode = WAL`：允许一个写者与多个读者并行；`-wal`、`-shm` 旁文件必须与主文件同目录。
- `synchronous = NORMAL`：WAL 下的推荐档位，崩溃不丢已提交事务。
- `foreign_keys = ON`：当前迁移文件不声明外键，开启后行为与 PostgreSQL 一致。
- `busy_timeout = database.acquire_timeout_ms`：写锁等待上限，超时返回数据库忙错误而不是立即失败。
- 写事务统一通过 `cratestack_infra::db::transaction_write` 发起：SQLite 下以 `BEGIN IMMEDIATE` 开始（`TransactionOptions.sqlite_transaction_mode = Immediate`），先取写锁再读，避免默认 `DEFERRED` 事务「读后升级写」时并发写者导致 `BUSY_SNAPSHOT`（SQLite 517 `database is locked`，此时 `busy_timeout` 不生效）。PostgreSQL 忽略该选项，语义不变。

`min_connections` 在 SQLite 下被规整为 1 的理由：单文件后端不需要常驻连接；保留多条空闲连接只会放大
WAL 的 checkpoint 抖动。该规整在配置加载阶段完成后由 `cratestack_infra::db::connect` 执行，日志会记录实际生效值。

## 迁移执行

| 项目 | PostgreSQL | SQLite |
| --- | --- | --- |
| 目录 | `migrations/*.sql` | `migrations/sqlite/*.sql` |
| 记录表 | `cratestack_schema_migrations(version PK, file_name, applied_at TIMESTAMPTZ)` | 同结构，`applied_at TEXT` |
| 时间默认值 | `DEFAULT now()` | 无默认值，由应用写入 RFC3339 文本 |
| 语句执行 | 按顶层 `;` 拆分后逐条执行 | 按顶层 `;` 拆分后逐条执行 |
| 事务 | 每个文件一个事务，事务内先取 `pg_advisory_xact_lock(7583492751)` 并复查版本 | 每个文件一个事务 |

约束：

- 两个目录的版本号（文件名 `_` 前段）必须完全一致；缺任一份启动即失败，
  错误信息 `迁移版本不一致: 缺少 ...`。新增迁移必须同时提交两份。
- `CRATESTACK_MIGRATIONS_DIR` 覆盖迁移根目录；SQLite 会在其下追加 `sqlite` 子目录。
- 迁移语句按顶层 `;` 拆分：忽略单/双引号字面量、`--` 行注释、可嵌套的 `/* */` 块注释与
  `$$` / `$tag$` 美元引用体中的分号；SQLite `CREATE TRIGGER ... BEGIN ... END` 体内分号仍不支持，
  迁移文件避免使用该结构。
- PostgreSQL 多实例同时启动时，每个迁移事务先取事务级 advisory lock 并复查
  `cratestack_schema_migrations` 是否已记录该版本，已记录则回滚跳过，避免重复执行与主键冲突。
- 迁移目录枚举与版本对齐校验通过 `spawn_blocking` 执行，不在异步线程上直接做同步文件 IO。
- 迁移文件头部注释必须写明「由 docs/architecture/data-model.md 机械生成」，禁止手改生产库结构。
- SQLite 的迁移固定跑在一条一次性连接上，结束后立即关闭该连接（`crates/cratestack-infra/src/db/migrate.rs` 的
  `run_sqlite_migrations_in`）。原因：sqlx-sqlite 0.9 在 prepare 时缓存列元数据，若在同一连接上执行过
  `ALTER TABLE`，之后再执行 `SELECT *` 或 `INSERT ... RETURNING *` 会按旧列数取列并触发
  `index out of bounds`（`sqlx-sqlite-0.9.1/src/row.rs`）。业务连接池因此不会持有跑过迁移的连接。

## 方言差异

| 关注点 | PostgreSQL | SQLite | 代码位置 |
| --- | --- | --- | --- |
| 自增主键 | `BIGINT GENERATED BY DEFAULT AS IDENTITY` | `INTEGER PRIMARY KEY AUTOINCREMENT` | 两份迁移文件 |
| 时间列 | `TIMESTAMPTZ` | `TEXT`（RFC3339，含时区偏移） | 迁移文件；实体统一 `DateTimeWithTimeZone` |
| 布尔 | `BOOLEAN` | `INTEGER`（0/1） | 迁移文件；实体统一 `bool` |
| 字符串 | `VARCHAR(n)` | `TEXT`（长度不强制） | 迁移文件 |
| 占位符 | `$1`、`$2` | `?` | `cratestack_infra::db::placeholder_of` |
| 行级锁 | `SELECT ... FOR UPDATE` | 不支持 | `cratestack_infra::db::supports_row_lock` |
| 聚合返回类型 | `SUM(bigint)` 返回 `NUMERIC` | 返回 `INTEGER` | 聚合必须显式 `CAST(... AS BIGINT)` |

约束：

- 原生 SQL 必须用 `db.get_database_backend()` 取方言，禁止硬编码 `DbBackend::Postgres`。
- `lock_exclusive()` 只在 `supports_row_lock(backend)` 为真时调用；SQLite 依赖单写者事务与 WAL 的写互斥，
  语义等价于 `FOR UPDATE` 的串行化效果。
- 业务代码中禁止直接用 `DatabaseConnection::transaction` / `begin()`（迁移执行除外），必须使用
  `cratestack_infra::db::transaction_write`；需要幂等插入时优先 `ON CONFLICT DO NOTHING`（如 `uk_artifact_kind_sha256`），
  不要在事务内「先查后插」依赖唯一索引报错。
- 写事务内禁止调用任何会经其它连接写库的辅助服务（如 `Sha256MtimeCache::sha256(write_cache=true)`、Webhook 投递）：
  SQLite 单写者下，外层 `BEGIN IMMEDIATE` 持有写锁时，内层连接会等到 `busy_timeout` 后退回 `database is locked`
  （SQLite 5/517），属于同进程自锁。需要读盘算摘要的复用判定在事务外预计算（如 rustup 导入的 `precompute_reusable_digests`）。
- 写事务内同样禁止大文件完整性校验、逐文件读盘算 SHA-256 或生成大 manifest 等耗时 I/O：SQLite 的唯一写锁会被长时间占用，
  其它连接在 `busy_timeout` 后报 `database is locked`（例如 rustup channel 提升曾因在写事务内校验 28GB 包文件耗时约 10 秒，
  导致并发下载进度写入被拒并永久标记失败）。这类校验必须在事务外完成，事务内只做短查询、指纹复核与指针写入
  （`crates/cratestack-rustup/src/channel_service.rs` 的 `prepare_snapshot_ready` / `inspect_snapshot_ready`）。
- rustup 同步任务的读写路径对 SQLite 繁忙错误做退避重试（`retry_database_busy`，默认 60 次、200ms 起指数退避封顶 2s）；
  下载进度写入遇到繁忙只记录告警并跳过本次进度，不中断下载；失败状态与包文件状态在同一写事务内更新，避免留下半更新或
  永久 `RUNNING` 的孤儿文件；后台统计刷新循环每 30 个周期回收超过 5 分钟未更新的 `RUNNING` 文件重排，启动恢复仍会重置所有
  `RUNNING` 任务。
- `Sha256MtimeCache` 采用单条 upsert 写缓存，读/写数据库失败时降级为 `warn`（读取按未命中、写入跳过），不影响摘要计算结果；持久化键为相对 `storage.root` 的 `/` 路径，构造时通过 `with_storage_root` 注入根目录，内存键附带根目录前缀以隔离多存储实例。历史版本写入的绝对路径记录不再命中，会按未命中重新计算并 upsert 为相对路径；
  Webhook 抢占在 SQLite 下通过 `transaction_write` 等待写锁，PostgreSQL 保持 `FOR UPDATE SKIP LOCKED`。
- 聚合查询必须显式 `CAST(COALESCE(SUM(...), 0) AS BIGINT)`：PostgreSQL 的 `SUM(bigint)` 返回 `NUMERIC`，
  不 `CAST` 会在 `i64` 解码处失败（历史缺陷，已修）。
- 布尔与时间列由实体层统一表达，业务代码不感知后端差异，禁止按后端分支写业务逻辑。

## 限制

| 限制 | 说明 |
| --- | --- |
| 单进程 | SQLite 只支持单进程部署；需要多进程（API 与 Worker 拆分，`--worker-only` 尚未实现）时必须使用 PostgreSQL |
| 单写者 | 同一时刻只有一个写事务；高并发发布、同步任务应使用 PostgreSQL |
| 无跨后端迁移 | 不提供 PostgreSQL → SQLite 的数据搬运；切换后端需重新导入 Cargo / rustup 离线包 |
| 备份 | 复制 `.db` 与 `-wal`、`-shm`；停写不可行时用 `VACUUM INTO` 生成一致的快照文件 |
| 容量 | SQLite 单库受文件系统与页大小限制，不适用于 TB 级制品元数据 |

## 验证

集成测试依赖以下环境变量：

| 变量 | 默认值 | 作用 |
| --- | --- | --- |
| `CRATESTACK_TEST_BACKEND` | 未设置（PostgreSQL） | 设为 `sqlite` 时集成测试夹具改用每用例独立 SQLite 临时库；`CRATESTACK_TEST_DATABASE_URL` 以 `sqlite:` 开头时同样切到 SQLite |
| `CRATESTACK_TEST_DATABASE_URL` | `postgres://cratestack:cratestack@127.0.0.1:5432/postgres` | 集成测试连接的管理库，每个测试在其中创建独立 schema（SQLite 后端下不使用） |
| `CRATESTACK_MIGRATIONS_DIR` | 从当前工作目录与 `CARGO_MANIFEST_DIR` 向上回溯查找的 `migrations/` | 迁移脚本目录 |
| `CRATESTACK_TEST_REQUIRE_DB` | 未设置 | 设为 `1` 时，任何「跳过集成测试」都变为失败 |

未设置 `CRATESTACK_TEST_REQUIRE_DB` 时数据库不可用会让集成测试打印「跳过…」并计为通过；
这是本地开发的便利，不是可接受的验收状态。CI 与交付前必须：

~~~bash
CRATESTACK_TEST_REQUIRE_DB=1 \
CRATESTACK_TEST_DATABASE_URL=postgres://cratestack:cratestack@127.0.0.1:5432/postgres \
CRATESTACK_MIGRATIONS_DIR=$PWD/migrations \
cargo test --workspace
~~~

- `crates/cratestack-infra/src/db/migrate.rs` 单元测试 `collect_finds_repository_migrations`：
  断言任意 crate 目录下执行 `cargo test` 都能定位到仓库级 `migrations/`。
- `crates/cratestack-infra/tests/entity_columns.rs`：断言 24 张表的列数与 [data-model.md](data-model.md) 一致（后端无关）。
- `crates/cratestack-infra/tests/sqlite_migrations.rs`：临时 SQLite 文件上执行迁移，断言 24 张表存在、二次执行幂等。
- `crates/cratestack-platform/tests/sqlite_write_contention.rs`：验证 SHA-256 缓存并发写不冲突、写锁竞争时降级、Webhook 抢占排队等待。
- `crates/cratestack-api/tests/sqlite_backend.rs`：SQLite 后端启动应用，覆盖健康检查、仓库 CRUD、仪表盘统计、
  Cargo 检索计数与 rustup channel 提升（`FOR UPDATE` 降级路径）。
- PostgreSQL 回归：`CRATESTACK_MIGRATIONS_DIR=$PWD/migrations cargo test --workspace` 必须保持全绿。
- SQLite 回归：`CRATESTACK_TEST_BACKEND=sqlite CRATESTACK_MIGRATIONS_DIR=$PWD/migrations cargo test --workspace`
  必须保持全绿。`.github/workflows/ci.yml` 与 `.github/workflows/release.yml` 均把两种后端拆成
  `check`（PostgreSQL 17）与 `sqlite` 两个并行作业，均设置 `CRATESTACK_TEST_REQUIRE_DB=1`。

### 测试 schema 的创建与清理

每个集成测试用例独占一个 schema，名形如 `cratestack_<域>_it_<pid>_<序号>`，统一由
`cratestack_infra::testing::create_schema` 创建：

- 建 schema 前先 `DROP SCHEMA IF EXISTS ... CASCADE`，保证用例从空库开始；
- 建完即登记到进程级待清理清单，并由 `libc::atexit` 注册的退出钩子在测试进程结束时
  统一 `DROP SCHEMA ... CASCADE`——用例 panic、断言失败、提前 return 都不会把 schema 留在库里；
- 进程首次建 schema 时还会扫描 `pg_namespace` 中形如 `cratestack_*_it_<pid>_<序号>` 的历史残留，
  只删除「创建者进程已不存在」的那些（Unix 用 `kill(pid, 0)` 返回 `ESRCH` 判定，Windows 用
  `OpenProcess` + `GetExitCodeProcess` 判定），避免上次被
  `kill -9` 打断的运行永久堆积；仍存活的进程（含其他并发测试进程）一律跳过；
- 需要提前释放时调用 `cratestack_infra::testing::drop_schema`；
- 服务端不建 schema：`cratestack_infra::connect` 对 PostgreSQL 固定 `search_path=public`。

SQLite 测试后端（`CRATESTACK_TEST_BACKEND=sqlite`）由 `cratestack_infra::testing::connect_test_database` 在系统临时目录
创建独立库目录 `cratestack-<prefix>-it-<pid>-<seq>/cratestack.db` 并执行全部 `migrations/sqlite` 脚本，
同样通过 `libc::atexit` 在测试进程退出时删除整个目录。

`crates/cratestack-infra/examples/schema_verify.rs`（`cargo run -p cratestack-infra --features testing --example schema_verify`）走同一套生命周期：schema 名 `cratestack_verify_<pid>_0`，
校验成功与失败都会删除。
