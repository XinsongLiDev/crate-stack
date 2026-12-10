# 文档索引

本目录是 RSP Manager 的唯一事实来源。代码、配置、接口契约与运维约束必须与这里保持一致；
发现不一致时，先修文档或同步修改，不允许只改代码。

## 阅读顺序

1. [architecture/overview.md](architecture/overview.md) —— 系统定位、能力边界、运行拓扑
2. [architecture/modules.md](architecture/modules.md) —— Rust workspace 的 crate 划分与依赖方向
3. [protocols/http.md](protocols/http.md) —— 统一响应、分页、错误、requestId
4. [protocols/api.md](protocols/api.md) —— 全量端点清单
5. [protocols/openapi.md](protocols/openapi.md) —— OpenAPI 文档与 Swagger UI
6. [protocols/auth.md](protocols/auth.md) —— 管理端登录、角色、权限目录与接口放行规则
7. [protocols/errors.md](protocols/errors.md) —— 35 个稳定数值错误码
8. [protocols/enums.md](protocols/enums.md) —— 稳定 int 枚举协议
9. [architecture/storage.md](architecture/storage.md) —— 存储目录布局与生命周期
10. [architecture/data-model.md](architecture/data-model.md) —— 数据库表与索引
11. [architecture/database.md](architecture/database.md) —— 数据库后端、连接与方言差异
12. [protocols/config.md](protocols/config.md) —— 配置项与 profile 语义
13. [operations/deployment.md](operations/deployment.md) —— 部署模式与运行约束
14. [operations/reverse-proxy.md](operations/reverse-proxy.md) —— Nginx 反代的必改默认值、完整配置与链路校验
15. [operations/packaging.md](operations/packaging.md) —— Linux glibc / musl 与 Windows GNU 系共 6 个目标的构建与发行包
16. [../tools/README.md](../tools/README.md) —— 仓库自带交叉工具链的下载、校验与多平台构建
17. [decisions/0001-rust-architecture.md](decisions/0001-rust-architecture.md) —— Rust 服务端架构基线
18. [decisions/0002-config-and-profiles.md](decisions/0002-config-and-profiles.md) —— 配置模型与部署模式
19. [decisions/0003-database-and-packaging.md](decisions/0003-database-and-packaging.md) —— 数据库双后端与多平台打包
20. [decisions/0004-cargo-publish-admission.md](decisions/0004-cargo-publish-admission.md) —— Cargo 发布并发准入、索引缓存失效与 LRU 淘汰
21. [decisions/0005-cli-overrides.md](decisions/0005-cli-overrides.md) —— 启动参数与外部配置来源
22. [decisions/0006-admin-rbac.md](decisions/0006-admin-rbac.md) —— 管理端角色、权限集合与账号落库
23. [decisions/0007-numeric-error-codes.md](decisions/0007-numeric-error-codes.md) —— 稳定错误码数值化与语义合并
24. [operations/performance-report.md](operations/performance-report.md) —— 大样本导入导出性能与 RSS 实测
25. [operations/monitoring.md](operations/monitoring.md) —— 运行指标接口、采集口径与外部监控接入
26. [../web/README.md](../web/README.md) —— Web 管理端（Vue 3）的开发、构建与接口约定

## 目录约定

| 目录 | 内容 |
| --- | --- |
| `architecture/` | 系统结构、模块划分、存储、数据模型与数据库后端 |
| `protocols/` | 对外协议：HTTP、错误码、枚举、认证与权限、Cargo 索引、rustup dist、OpenAPI、配置 |
| `operations/` | 部署、构建打包、运维、容量与排障 |
| `decisions/` | 架构决策记录（ADR），编号 `NNNN-短横线标题.md` |

## 写作规范

- 中文正文，专有名词、代码标识符、路径、配置键保持原文。
- 每个文档开头必须有「本文档回答什么」一段，避免无主文档。
- 涉及路径、配置键、错误码、枚举值时必须给出**精确值**，禁止「大概」「若干」。
- 表格优先于长段落；流程用有序列表或 Mermaid。
- 新增或修改公共协议、目录结构、导入导出格式、兼容性决策，必须同步：
  - 对应 `protocols/` 文档
  - 必要时新增 ADR
- 文档中的命令必须可直接复制执行，且与仓库当前结构一致。
- 禁止写入真实密钥、token、生产地址与个人绝对路径。

