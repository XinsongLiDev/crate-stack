# Rust 开发规范

## 本文档回答什么

本仓库 Rust 代码在命名与格式化、数据类型与字符串、错误处理、公共 API 与宏、内存与并发、异步与性能、依赖与弃用 API、类型安全、序列化兼容、测试和 feature flag 上的统一要求。适用于 `crates/**`、`apps/**` 的新增与修改，与 [AGENTS.md](../../AGENTS.md) 的异步纪律、SQLx 规则、协议约束并行生效，更具体或更严格的条款优先。

本文档综合 MoFA《Rust 项目开发规范》（https://mofa.ai/mofa/zh/coding-standards/spec.html）与 SkillsBot Rust 编码规范指南（https://www.skillsbot.cn/skill/2589，内容源自 rust-coding-guidelines），并按本仓库的 `AppError`、SeaORM 双后端、REST/JSON 协议、tokio 和现有依赖做了本地化。参考中与仓库冲突或依赖未引入 crate 的建议不作强制要求（例如以 `expect()` 替代 `unwrap()` 的取舍、`G_` 静态前缀、`crossbeam`/`parking_lot` 强制替换）；本仓库更严格时以本仓库为准。

## 1. 命名、格式化与文档

- 模块、文件、函数、变量用 `snake_case`；类型、trait、枚举用 `CamelCase`，缩写按单词大写（如 `HttpClient`）；常量与静态变量用 `SCREAMING_SNAKE_CASE`，不加 `G_` 前缀。
- 简单字段 getter 直接用 `fn name(&self)`，不加 `get_` 前缀；集合迭代器用 `iter()` / `iter_mut()` / `into_iter()`；转换按语义命名：`as_` 为廉价借用转换，`to_` 可能产生复制或明显成本，`into_` 消费所有权。
- 格式化只以 `rustfmt` 为准，lint 以工作区 `clippy -- -D warnings` 为准；单个 `#[allow]` 必须逐条写明理由（见 AGENTS）。
- 公开项用 `///` 文档注释，模块用 `//!`；注释解释约束、不变量、副作用和 why，不重复代码实现。

## 2. 数据类型、字符串与所有权

- 有领域语义的标识、度量优先用 newtype 封装（如 `CrateName`），在构造函数校验，协议边界用 serde 透明映射；不要为所有基本类型机械套壳。
- 长度已知时用 `Vec::with_capacity` / `String::with_capacity` 预分配；固定长度用数组；切片模式 `if let [first, .., last] = slice` 更清晰时优先于手写下标判断。
- 仅在不需要所有权时接收 `&str` / `&[T]`；避免无依据的 `clone()`；可能修改借用数据时用 `Cow<'_, str>`；转换可使用变量遮蔽（`let x = x.parse()?`）。
- 确认数据为 ASCII 时用 `bytes()` 而非 `chars()`；需要 Unicode 字符语义时用 `chars()`，不得混用。拼接字符串优先 `format!` 而非反复 `+`；避免在热路径嵌套 `contains()` 或线性查找，规模较大时改用 `HashMap` / `HashSet`。
- 多生命周期参数使用语义名（如 `'src`、`'ctx`），不要堆叠无含义的 `'a` / `'b`；只有单一且上下文明确的生命周期可简写。
- `RefCell` 仅用于确需的单线程内部可变性；调用 `try_borrow()` / `try_borrow_mut()` 并处理失败，不得在 `.await` 期间持有借用，也不得作为异步共享状态方案。

## 3. 错误处理与不变量

- 每个 crate 用类型化错误表达失败；对外边界统一落到 `crates/cratestack-common/src/error/mod.rs` 的 `AppError`，由 `cratestack-api` 映射 HTTP 状态码与稳定错误码。禁止把 `sqlx::Error`、`std::io::Error` 等底层错误直接暴露给客户端。
- 库代码公开 API 禁止返回 `anyhow::Result`；新增领域错误优先用 `thiserror` 定义可匹配枚举，并用 `#[from]` 聚合。禁止实现 `From<anyhow::Error>` 吞掉结构化错误。
- 错误传播用 `?`，不使用已废弃的 `try!()`。业务运行期禁止 `unwrap()` / `expect()`；不得用 `expect()` 替代 `unwrap()` 绕过本约束。测试可使用 `expect` 并给出失败上下文；`main` 启动期确需 fail-fast 的路径仅在启动代码使用 `expect` 并写明不变量。内部错误通过 `AppError::with_source` 保留诊断信息，只写日志、不回传客户端。
- `assert!` / `debug_assert!` 只用于程序内部不变量（违反即 bug），不得用于外部输入或可恢复失败；可失败的构造、解析和转换返回 `Result`，不要用 panic 做业务校验。
- 新增错误变体或错误码时同步 [../protocols/errors.md](../protocols/errors.md) 与错误码测试；不要在业务模块自建错误响应体。

## 4. 公共 API 与宏

- 新增可扩展公开枚举必须加 `#[non_exhaustive]`；协议枚举保持集中稳定 `int code` 映射（见 [../protocols/enums.md](../protocols/enums.md)），新增变体不得改变已有数值。
- 派生按语义最小化：`Debug` 必须；可比较/测试的类型派生 `PartialEq`、`Eq`；序列化、配置或跨任务类型派生 `Clone`（有明确理由除外）。含敏感字段的 `Debug` 必须手动实现并脱敏。
- 同一 crate 内禁止用同名类型表达不同概念；类型名称要说明业务语义。自定义方法名不得与标准 trait 方法名冲突（如 `to_string`、`into_iter`）。
- 构造函数参数统一接受 `&str` 或 `impl Into<String>`，避免调用方反复转换；Builder 方法在设置时校验无效输入并返回 `Result`，不允许构造出非法中间状态。
- trait 方法的 `&self` / `&mut self` 选择保持一致；通过 `&self` 修改内部状态（如 `Arc<RwLock<_>>`）时，必须在文档注释中说明副作用。
- 内部模块优先使用 `pub(crate)`；由 `lib.rs` 显式 `pub use` 组织公开面板，禁止不加选择地把所有实现模块 `pub mod` 导出。`prelude` 仅在公开类型多且被多处复用时按需提供。
- 能用函数、泛型或 trait 表达的优先不使用宏；宏只用于真正的语法变换或重复样板，输入应贴近 Rust 语法（标识符、路径、表达式、块），并写明用法与卫生性限制，不得用宏隐藏错误处理或控制流。

## 5. 内存与并发

- 多线程共享状态优先不可变数据、消息传递或所有权清晰的锁；独立计数/标志用 `AtomicBool` / `AtomicUsize` / `AtomicU64` 等原子类型，不把 `Mutex` 当原子变量，也不以原子变量维护多个字段的共同不变量。
- 需要嵌套持有多把锁时，在模块注释或函数附近写明全局锁顺序并始终遵守；缩短临界区，不在持锁时做 I/O、哈希或网络请求。
- 原子内存序按同步语义选择：纯统计/序号可用 `Relaxed`，发布-订阅用 `Release` / `Acquire`，只有需要全局总序时用 `SeqCst`；非默认顺序必须在附近注释理由。
- 跨异步任务共享的可变状态优先消息传递或 `tokio::sync`；`std::sync::Mutex` 只用于不跨 `.await` 的短临界区，`std::sync::MutexGuard` 不得跨 `.await` 持有。
- 锁顺序无法证明安全或需要复杂条件变量时，先回到消息传递或单所有者模型，不要用更多锁修补。

## 6. 异步与性能

- `async` 只用于真实 I/O 或等待；CPU 密集型计算保持同步，通过 `tokio::task::spawn_blocking`、独立线程或专用阻塞线程池执行并限流，不占用 async worker。`async fn` 中的阻塞操作按 AGENTS 用 `tokio::task::spawn_blocking` 隔离。
- 本仓库固定 Rust 1.99，trait 的异步方法优先使用原生 `async fn in trait`，不新增 `#[async_trait]`；需要 dyn 兼容或对象安全时再用显式封装，并注明原因。
- 正则、解析器、静态配置等编译或初始化成本高的对象必须用 `LazyLock` 或 `OnceLock` 缓存；进程级单例的实例边界见 [../architecture/overview.md](../architecture/overview.md)。
- 时间戳生成必须集中到唯一的时间工具或入口；过期、租约、调度、重试等逻辑必须可注入时间（参数或时钟 trait），测试不依赖真实 sleep 与系统时钟。
- 禁止重复造轮子：Base64、摘要/加密、HTTP 与范围解析等使用仓库已选用的成熟 crate。新增或替换依赖前评估维护状态、许可证、版本和编译成本，遵守 AGENTS 的依赖安装循环限制。
- 优化前先测量；避免无意义的 `async` 包装、热路径重复解析和无依据的分配。

## 7. 依赖与弃用 API

- 不新增 deprecated API；发现旧用法时在同一修改范围内替换。明确禁止重新引入 `try!`、`lazy_static!`、`once_cell::Lazy`、`failure`、`error-chain`；对应使用 `?`、`LazyLock` / `OnceLock`、`thiserror`。
- 参考中的 `std::sync::mpsc -> crossbeam::channel`、`std::sync::Mutex -> parking_lot::Mutex` 不是本仓库强制替换项；同步通道与锁使用 `std` 或 `tokio`，只有在测量到热点并评估维护/编译成本后才引入新依赖。
- 依赖统一在 `[workspace.dependencies]` 管理版本，crate 通过 `workspace = true` 引用；新增依赖同步 `Cargo.lock` 与相关文档。

## 8. 类型安全与正确性

- 能用具体结构体、枚举表达的数据禁止滥用 `serde_json::Value`；不使用 `Box<dyn Any + Send + Sync>` 作为通用存储，优先泛型或面向业务的 trait object。开放 JSON 只在协议边界解析，尽快转为具体类型。
- 数值转换必须显式处理溢出和截断：优先 `TryFrom` + `?`，或使用 `checked_*` / `saturating_*`；禁止用 `as` 静默截断，确有依据的位宽转换需在附近注明不变式。
- 手动实现 `Ord` / `Eq` 必须为所有分支编写单元测试；能用 `derive` 或按判别式简化就不要手写。

## 9. 序列化与兼容性

- JSON 协议使用 `serde` DTO；字段名、空值省略与错误结构以 [../protocols/http.md](../protocols/http.md) 和 [../protocols/api.md](../protocols/api.md) 为准。跨服务与数据库枚举使用稳定 `int code`（见 [../protocols/enums.md](../protocols/enums.md)）。
- 任何二进制格式、导入导出包或快照格式必须带显式版本标识（字段、文件头或等价元数据），读取时校验版本；新增字段默认向后兼容（默认值或忽略未知字段），破坏性修改必须升级版本并提供迁移与兼容测试。
- 仅在确有多个序列化后端或可插拔需求时才引入 `Serializer` 之类抽象；当前 REST/JSON 直接使用统一 DTO，不为假设的扩展预建抽象层。
- 公共协议、目录结构、导入导出格式变化必须同步对应 `docs/protocols/` 或 `docs/architecture/` 文档，必要时新增 ADR。

## 10. 测试

- 核心逻辑必须配单元测试；跨模块、协议和数据库路径必须配集成测试。统一遵守 AGENTS 的验证命令与 `CRATESTACK_TEST_BACKEND`、`CRATESTACK_MIGRATIONS_DIR` 环境约束。
- 测试必须覆盖边界值、空值、无效输入、错误路径和并发/竞态（适用时），禁止只覆盖正常路径。
- 外部依赖（时钟、随机数、网络、文件系统）必须可通过 trait、参数或既有测试夹具替换/注入；测试不得访问真实外网、依赖真实等待或写死本机绝对路径。
- 修复缺陷时先补能复现问题的失败测试，再修复；涉及并发、租约、锁和协议变更的修复必须保留回归用例。

## 11. Feature Flag

- 被 feature 开关控制的依赖必须在 `Cargo.toml` 中标记 `optional = true`；feature 声明使用 `dep:<crate>`，禁止代码被 gate 但依赖仍无条件编译。
- feature 保持可加性，不因启用某个 feature 改变已有公共 API 语义；默认特性保持最小可用集合。
- 新增 feature 必须验证默认配置和启用该 feature 的编译/测试组合，并在相关文档或清单中说明用途。

## 12. 检查清单

- [ ] 命名、getter/迭代器/转换命名符合约定；无 `G_` 前缀；rustfmt 与 clippy 通过，`#[allow]` 有理由
- [ ] 公开项与模块有 `///` / `//!` 注释；注释写清不变量与副作用
- [ ] 领域标识使用 newtype；已知容量已预分配；ASCII/Unicode 处理正确；无不必要 `clone()`
- [ ] 错误走统一 `AppError` 或类型化错误，无运行期 `unwrap` / `expect`、无公开 `anyhow::Result`
- [ ] 不变量断言只用于内部 bug；外部输入与可恢复失败返回 `Result`，不以 panic 校验
- [ ] 新增公开枚举有 `#[non_exhaustive]`，派生最小且敏感 `Debug` 已脱敏；内部模块 `pub(crate)`，公开面板显式导出
- [ ] 宏仅用于必要场景且输入贴近 Rust 语法；未引入 deprecated API 或未评估的新依赖
- [ ] 锁顺序已说明、原子内存序有理由、无跨 `.await` 持锁；`async` 中无阻塞调用，高成本对象已缓存
- [ ] 时间来源单一且可测试；数值转换已处理溢出/截断；手动 `Ord` / `Eq` 有测试
- [ ] 构造函数和 Builder 有输入校验；trait 方法语义与副作用已说明
- [ ] 序列化/导入导出格式有版本与兼容策略；协议变化已同步文档
- [ ] 单元、集成、边界、空值、无效输入、错误路径与并发测试齐全
- [ ] 被 feature gate 的依赖为 `optional = true`，相关特性组合已验证
