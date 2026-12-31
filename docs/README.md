# 文档索引

本目录是 CrateStack 的唯一事实来源。代码、配置、接口契约与运维约束必须与这里保持一致；
发现不一致时，先修文档或同步修改，不允许只改代码。

`docs/` 下共 28 篇文档（本索引除外）。**每篇只写一处事实**：同类内容只在一个文件里维护，其它文件用链接指向它，避免改一处漏三处。

## 阅读顺序

按「先架构、再协议、后运维」读：

1. [architecture/overview.md](architecture/overview.md) —— 系统定位、能力边界、运行拓扑、部署模式、crate 划分与依赖方向
2. [architecture/database.md](architecture/database.md) —— 数据库双后端、连接参数、迁移执行与方言差异
3. [architecture/data-model.md](architecture/data-model.md) —— 24 张表的列语义与 71 条索引
4. [architecture/storage.md](architecture/storage.md) —— 存储目录布局与文件生命周期
5. [development/rust-coding-standards.md](development/rust-coding-standards.md) —— Rust 命名与格式化、数据类型与字符串、错误处理、公共 API 与宏、内存并发、异步性能、依赖与弃用 API、类型安全、序列化兼容、测试与 feature 规范
6. [protocols/http.md](protocols/http.md) —— 统一响应、分页、requestId、上传下载与 Cargo 兼容格式
7. [protocols/api.md](protocols/api.md) —— 各业务域的接口实现约定，以及 OpenAPI / Swagger UI 的维护方式
8. [protocols/auth.md](protocols/auth.md) —— 管理端登录、角色、权限目录与「路径 → 权限」放行规则
9. [protocols/errors.md](protocols/errors.md) —— 43 个稳定数值错误码
10. [protocols/enums.md](protocols/enums.md) —— 稳定 int 枚举协议
11. [protocols/config.md](protocols/config.md) —— 配置项、加载顺序与约束
12. [operations/deployment.md](operations/deployment.md) —— 部署模式、启动检查、运行指标与故障排查
13. [operations/reverse-proxy.md](operations/reverse-proxy.md) —— Nginx 反代的必改默认值、完整配置与链路校验
14. [operations/packaging.md](operations/packaging.md) —— 6 个目标三元组的构建与发行包
15. [operations/rustup-client.md](operations/rustup-client.md) —— 客户端 `RUSTUP_DIST_SERVER` / `RUSTUP_UPDATE_ROOT` 接入、引导与工具链安装两条通道、接入校验
架构决策记录（ADR）只在「为什么这么选、放弃了什么」无法被上面文档自然承载时新增：

16. [decisions/0001-rust-architecture.md](decisions/0001-rust-architecture.md) —— Rust 服务端架构基线
17. [decisions/0004-cargo-publish-admission.md](decisions/0004-cargo-publish-admission.md) —— Cargo 发布并发准入、索引缓存失效与 LRU 淘汰
18. [decisions/0005-cli-overrides.md](decisions/0005-cli-overrides.md) —— 启动参数与外部配置来源
19. [decisions/0007-numeric-error-codes.md](decisions/0007-numeric-error-codes.md) —— 稳定错误码数值化与语义合并
20. [decisions/0008-task-openapi-and-test-scope.md](decisions/0008-task-openapi-and-test-scope.md) —— 任务编排骨架、OpenAPI 组件与测试基建的取舍边界
21. [decisions/0009-readiness-probe.md](decisions/0009-readiness-probe.md) —— 存活探针与就绪探针拆分及 50302 错误码
22. [decisions/0010-admin-login-throttle-and-audit.md](decisions/0010-admin-login-throttle-and-audit.md) —— 管理端登录限流、锁定与结构化审计
23. [decisions/0011-openapi-utoipa-route-migration.md](decisions/0011-openapi-utoipa-route-migration.md) —— OpenAPI 路由声明迁移至 `utoipa::path` 与类型化响应 marker
24. [decisions/0012-rustup-snapshot-supplement-scope.md](decisions/0012-rustup-snapshot-supplement-scope.md) —— rustup 快照补拉、缓存补齐与显式范围模型
25. [decisions/0013-rustup-version-platform-catalog.md](decisions/0013-rustup-version-platform-catalog.md) —— rustup 版本化平台目录、范围校验与单一平台选择器
26. [decisions/0014-cratestack-branding.md](decisions/0014-cratestack-branding.md) —— CrateStack 品牌命名、全量技术标识迁移与多分辨率图标
27. [decisions/0015-admin-forbidden-and-route-not-found-codes.md](decisions/0015-admin-forbidden-and-route-not-found-codes.md) —— 管理端权限不足与未知路由独立错误码
28. [decisions/0016-generic-resource-error-codes.md](decisions/0016-generic-resource-error-codes.md) —— 通用操作不允许与资源类错误码

补充评审记录：

29. [development/web-layout-review.md](development/web-layout-review.md) —— Web 管理端布局优化与五维评审记录（视觉一致性、响应式、可访问性、性能、评审门禁）

不在本目录、但同属事实来源的两篇：

- [../tools/README.md](../tools/README.md) —— 仓库自带交叉工具链的下载、校验与多平台构建
- [../web/README.md](../web/README.md) —— Web 管理端（Vue 3）的开发、构建与接口约定

## 每篇文档的职责边界

| 文档 | 唯一事实 | 不要在这里写 |
| --- | --- | --- |
| `architecture/overview.md` | crate 划分、依赖方向、部署模式开关矩阵、域模块职责 | 端点清单、表结构、配置键默认值 |
| `architecture/database.md` | 后端选择、连接参数、迁移执行、方言差异表 | 具体表的列与索引 |
| `architecture/data-model.md` | 表清单、列语义、索引清单 | 列类型映射（由迁移文件与方言表保证） |
| `architecture/storage.md` | 目录树、路径规则、文件生命周期 | 数据库元数据表 |
| `development/rust-coding-standards.md` | Rust 命名与格式化、类型与字符串、错误处理、公共 API 与宏、内存并发、异步性能、依赖与弃用 API、类型安全、序列化兼容、测试与 feature 的统一编码规范 | crate 职责、具体协议字段、部署与运维命令 |
| `development/web-layout-review.md` | Web 管理端布局优化批次、五维评审结论、验证证据与待关闭事项 | 页面实现细节、接口协议与配置项 |
| `protocols/http.md` | 响应外壳、分页、错误模型、上传下载约定 | 具体端点的业务规则 |
| `protocols/api.md` | 各域实现约定、OpenAPI 生成与维护 | 端点全量表格（以路由上的 `#[utoipa::path]` 声明为准） |
| `protocols/auth.md` | 权限目录、内置角色、路径→权限映射、令牌格式 | 账号管理页面的交互细节 |
| `protocols/errors.md` | 数值错误码表 | 错误码的业务上下文 |
| `protocols/enums.md` | 全部 `int code` 枚举取值 | 权限目录（在 auth.md） |
| `protocols/config.md` | 配置键、默认值、加载顺序、校验规则 | 部署步骤与运维流程 |
| `operations/deployment.md` | 部署步骤、启动检查、运行指标、故障排查 | 配置键默认值 |
| `operations/reverse-proxy.md` | 反代配置与链路校验 | 应用侧路由 |
| `operations/packaging.md` | 构建目标、工具链、产物布局、CI 矩阵 | 运行时配置 |
| `operations/rustup-client.md` | 客户端环境变量、两条通道的对应关系、接入校验与故障对照 | 服务端回源地址与缓存策略 |

## 目录约定

| 目录 | 内容 |
| --- | --- |
| `architecture/` | 系统结构、crate 划分、存储、数据模型与数据库后端 |
| `development/` | Rust 开发规范与工程协作约定 |
| `protocols/` | 对外协议：HTTP、API 实现约定、认证与权限、错误码、枚举、配置 |
| `operations/` | 部署、构建打包、反代、容量与排障 |
| `decisions/` | 架构决策记录（ADR），编号 `NNNN-短横线标题.md` |

## 写作规范

- 中文正文，专有名词、代码标识符、路径、配置键保持原文。
- 每个文档开头必须有「本文档回答什么」一段，避免无主文档。
- 涉及路径、配置键、错误码、枚举值时必须给出**精确值**，禁止「大概」「若干」。
- 表格优先于长段落；流程用有序列表。
- **能由代码生成的内容不手写**：端点清单以路由 handler 上的 `#[utoipa::path]` 声明为准，表结构以迁移文件为准，
  错误码以 `crates/cratestack-common/src/error/code.rs` 为准。文档只写代码表达不了的「为什么」与「怎么用」。
- 新增文档前先确认能否并入现有文档；确实需要新文件时在本文档登记并写明职责边界。
- 修改公共协议、目录结构、导入导出格式、兼容性决策时同步对应 `protocols/` 或 `architecture/` 文档；
  影响面大且需要记录取舍时才新增 ADR。
- 文档中的命令必须可直接复制执行，且与仓库当前结构一致。
- 禁止写入真实密钥、token、生产地址与个人绝对路径。
