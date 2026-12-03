# 文档索引

本目录是 RSP Manager 的唯一事实来源。代码、配置、接口契约与运维约束必须与这里保持一致；
发现不一致时，先修文档或同步修改，不允许只改代码。

## 阅读顺序

1. [architecture/overview.md](architecture/overview.md) —— 系统定位、能力边界、运行拓扑
2. [architecture/modules.md](architecture/modules.md) —— Rust workspace 的 crate 划分与依赖方向
3. [protocols/http.md](protocols/http.md) —— 统一响应、分页、错误、requestId
4. [protocols/api.md](protocols/api.md) —— 全量端点清单
5. [protocols/openapi.md](protocols/openapi.md) —— OpenAPI 文档与 Swagger UI
6. [protocols/errors.md](protocols/errors.md) —— 291 条稳定错误码
7. [protocols/enums.md](protocols/enums.md) —— 稳定 int 枚举协议
8. [architecture/storage.md](architecture/storage.md) —— 存储目录布局与生命周期
9. [architecture/data-model.md](architecture/data-model.md) —— 数据库表与索引
10. [architecture/database.md](architecture/database.md) —— 数据库后端、连接与方言差异
11. [protocols/config.md](protocols/config.md) —— 配置项与 profile 语义
12. [operations/deployment.md](operations/deployment.md) —— 部署模式与运行约束
13. [operations/packaging.md](operations/packaging.md) —— Linux glibc / musl 与 Windows GNU 系共 6 个目标的构建与发行包
14. [migration/roadmap.md](migration/roadmap.md) —— 迁移阶段与验收标准
15. [migration/parity.md](migration/parity.md) —— Java → Rust 功能对照表
16. [../tools/README.md](../tools/README.md) —— 仓库自带交叉工具链的下载、校验与多平台构建
17. [decisions/0001-rust-migration.md](decisions/0001-rust-migration.md) —— 从 Java 迁移到 Rust
18. [decisions/0002-config-and-profiles.md](decisions/0002-config-and-profiles.md) —— 配置模型与 profile 收敛
19. [decisions/0003-database-and-packaging.md](decisions/0003-database-and-packaging.md) —— 数据库双后端与多平台打包
20. [operations/performance-report.md](operations/performance-report.md) —— 大样本导入导出性能与 RSS 实测
21. [operations/monitoring.md](operations/monitoring.md) —— 运行指标接口、采集口径与外部监控接入
22. [../web/README.md](../web/README.md) —— Web 管理端（Vue 3）的开发、构建与接口约定

## 目录约定

| 目录 | 内容 |
| --- | --- |
| `architecture/` | 系统结构、模块划分、存储、数据模型与数据库后端 |
| `protocols/` | 对外协议：HTTP、错误码、枚举、Cargo 索引、rustup dist、OpenAPI、配置 |
| `migration/` | 迁移计划、阶段验收、功能对照、风险 |
| `operations/` | 部署、构建打包、运维、容量与排障 |
| `decisions/` | 架构决策记录（ADR），编号 `NNNN-短横线标题.md` |

## 写作规范

- 中文正文，专有名词、代码标识符、路径、配置键保持原文。
- 每个文档开头必须有「本文档回答什么」一段，避免无主文档。
- 涉及路径、配置键、错误码、枚举值时必须给出**精确值**，禁止「大概」「若干」。
- 表格优先于长段落；流程用有序列表或 Mermaid。
- 新增或修改公共协议、目录结构、导入导出格式、兼容性决策，必须同步：
  - 对应 `protocols/` 文档
  - `migration/parity.md` 中的状态列
  - 必要时新增 ADR
- 文档中的命令必须可直接复制执行，且与仓库当前结构一致。
- 禁止写入真实密钥、token、生产地址与个人绝对路径。

## 文档状态标记

`migration/parity.md` 使用统一状态词：

| 状态 | 含义 |
| --- | --- |
| 未开始 | Rust 侧无对应实现 |
| 进行中 | 已有部分实现，接口或行为尚未对齐 |
| 已对齐 | 行为与 Java 版一致，并有测试覆盖 |
| 不迁移 | 经 ADR 决策废弃的能力 |
