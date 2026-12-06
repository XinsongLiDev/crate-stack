# ADR 0006：管理端角色与权限模型

本文档回答什么：为什么把管理端授权从「四级访问级别」扩成「角色 = 访问级别 + 权限集合」，
权限怎么编号、怎么落库、怎么与旧的配置账号兼容。

- 状态：已接受
- 日期：2026-12-06

## 背景

第一版管理端只有四级访问级别（`AccessLevel`：匿名 / 只读 / 运维 / 超级用户），由
`crates/rsp-api/src/auth.rs` 按「路径前缀 + 请求方法」分级。级别是硬编码的全序关系，带来的问题：

- 无法表达「能看运维面板但不能触发同步」这类组合；想收紧只能整体降级，想放行只能整体升级。
- 新增业务域必须回到 `auth.rs` 改路径表，业务与授权耦合在同一个文件里。
- 无法引入自定义角色：需要「审计员」只能从四个级别里挑一个近似值。
- 账号只能写在配置文件 `[admin.auth].users`，改一个账号要重启进程。

## 决策

1. 引入 `Permission` 稳定 int code 目录（23 项，按域分段 100/200/300/400/500/600），
   与「路径 → 权限」映射表 `crates/rsp-api/src/permission.rs` 解耦。
   中间件改为**权限优先**：登记了权限的路径只看权限集合，未登记的才回退四级级别。
2. 角色落库：新增 `admin_role`（9 列，含 `level`、`permissions_json`、`builtin`）与
   `admin_user`（10 列，含 `password_hash`、`role_code`、`enabled`、`last_login_at`）两张表，
   迁移 `migrations/20261205000000_admin_rbac.sql`（SQLite 同名）。
3. 内置角色 `super_admin` / `operator` / `viewer` 在启动时由 `ensure_builtin_roles` 幂等写入，
   `builtin = true`：不可删除、编码与级别不可改、超级用户权限不可裁剪；名称与说明可改。
4. 权限集合在进程内用 `PermissionSet`（`u64` 位图）表示，落库为 `permissions_json` 的
   JSON 数组文本——位图不适合直接持久化（可读性差、跨语言不便），JSON 便于排查与手工修数据。
5. 口令用 Argon2id（`argon2` 0.6）PHC 串存储，哈希与校验包在 `spawn_blocking`，
   避免阻塞 async 线程；账号不存在时仍执行一次 dummy 摘要校验，防响应时间枚举用户名。
6. 会话令牌第二段从「角色 int code」改为「`hex(role_code)`」，验证时重查角色行，
   因此角色收权、账号停用/删除在下一个请求立即生效，而不必等 `session_ttl_ms` 到期。
7. 兼容：`[admin.auth].users[].role` 仍只接受 `super_admin` / `operator` / `viewer` 及其旧别名，
   映射到内置角色预设；共享 `token` 视作 `super_admin`。数据库不可用时按
   `fallback_permissions` / `fallback_level` 兜底（未知编码按只读），不让坏数据锁死系统。
8. 保护性约束：系统必须保留至少一个启用的 `super_admin` 账号，违反返回
   `400 VALIDATION_FAILED`。

## 理由

- 权限码比路径表稳定：业务可以重组路由而不动权限编号，前端按钮与后端中间件共用同一组 code。
- 「权限优先、级别兜底」让迁移是渐进的：没登记的路径行为与旧版完全一致，登记一条就精确一条；
  也避免了一次性把全部路径改错导致的越权或误拦。
- 级别保留下来专职页面入口，因为前端路由与菜单需要的是一个可比较的数量级，
  而不是 23 个布尔值拼出来的判断。
- JSON 存权限、位图存内存：写入路径只有角色编辑（低频），读取路径每请求一次（高频），
  分工刚好匹配各自的成本特征。
- 令牌内嵌角色编码而不是权限快照：权限随时可改而会话不必重建，代价是每个已认证请求多一次
  角色查询（`admin_role` 行数是个位数，走唯一索引）。

## 后果

- 错误码从 304 增至 311：`ADMIN_USER_NOT_FOUND` 305、`ADMIN_USER_EXISTS` 306、
  `ADMIN_ROLE_NOT_FOUND` 307、`ADMIN_ROLE_EXISTS` 308、`ADMIN_ROLE_BUILTIN` 309、
  `ADMIN_ROLE_IN_USE` 310、`ADMIN_PERMISSION_INVALID` 311。
- 新增端点 5 个（`/api/admin/roles` 系列 4 条 + `/api/admin/permissions`）与
  `/api/admin/users` 系列 5 条：OpenAPI 路径数 109 → 114，schema 51 → 54，标签 20 → 22。
- 数据库新增 2 张表 + 3 条索引，合计 23 张表 + 68 条索引；
  `crates/rsp-infra/tests/entity_columns.rs` 的期望列数同步为 `admin_role` 9、`admin_user` 10。
- Web 管理端新增「管理端用户」「角色与权限」两个页面（`meta.level = 3`），
  `store/session.ts` 增加 `roleCode` / `permissions` / `can(permission)`。
- 新增权限必须在 `Permission` 枚举对应域末位追加，并同步
  `docs/protocols/auth.md`、`docs/protocols/enums.md`、`required_permission` 与本节后果段。
