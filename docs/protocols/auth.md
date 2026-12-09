# 管理端认证与权限

本文档回答什么：管理端如何登录、令牌是什么格式、账号与角色怎么绑定、每个接口按什么规则放行，
以及新增接口时如何登记权限。

相关文档：[api.md](api.md) 的 AdminSessionController / AdminRoleController / AdminUserController 端点清单，
[enums.md](enums.md) 的权限 code 全表，[config.md](config.md) 的 `[admin.auth]` 配置项。

## 1. 模型：角色 = 访问级别 + 权限集合

管理端授权由两个正交维度组成：

| 维度 | 载体 | 作用 | 定义位置 |
| --- | --- | --- | --- |
| 访问级别 `AccessLevel` | 角色行的 `level` 列 | 决定**页面入口**：前端路由 `meta.level` 与侧栏菜单裁剪 | `crates/rsp-common/src/auth.rs` |
| 权限集合 `PermissionSet` | 角色行的 `permissions_json` 列 | 决定**接口是否放行**：后端中间件逐请求判定 | `crates/rsp-common/src/permission.rs` |

级别只有页面意义——即使级别够高，只要角色没有对应权限，接口依然返回 `403`；
反之自定义角色可以「级别低但有某个写权限」，前端仍会拦下它的入口，属于配置错误而非安全漏洞。

访问级别取值（稳定 int code，全序，数值越大权限越大，`allows` 用数值比较）：

| 级别 | code | 内置角色编码 | 说明 |
| --- | --- | --- | --- |
| `ANONYMOUS` | 0 | `anonymous`（非真实角色） | 只能访问匿名前缀与健康检查 |
| `VIEWER` | 1 | `viewer` | 只读 |
| `OPERATOR` | 2 | `operator` | 日常运维写操作 |
| `SUPER_ADMIN` | 3 | `super_admin` | 全部权限 |

## 2. 权限目录

权限是稳定 int code，按域分段：100 仓库与代理、200 Cargo、300 Rustup、400 运维、
500 配置与集成、600 用户与角色。**新增权限只能在对应域末位追加**，禁止插入中间或复用已废弃编号。

| code | 名称 | 分组键 `categoryCode` | 说明（前端文案键） |
| --- | --- | --- | --- |
| 101 | `REPOSITORY_READ` | `repository` | `system.roles.permission.101` |
| 102 | `REPOSITORY_WRITE` | `repository` | `system.roles.permission.102` |
| 201 | `CARGO_USER_READ` | `cargo` | `system.roles.permission.201` |
| 202 | `CARGO_USER_WRITE` | `cargo` | `system.roles.permission.202` |
| 211 | `CARGO_REPOSITORY_READ` | `cargo` | `system.roles.permission.211` |
| 212 | `CARGO_REPOSITORY_WRITE` | `cargo` | `system.roles.permission.212` |
| 301 | `RUSTUP_READ` | `rustup` | `system.roles.permission.301` |
| 302 | `RUSTUP_WRITE` | `rustup` | `system.roles.permission.302` |
| 311 | `RUSTUP_REPOSITORY_READ` | `rustup` | `system.roles.permission.311` |
| 312 | `RUSTUP_REPOSITORY_WRITE` | `rustup` | `system.roles.permission.312` |
| 401 | `JOB_READ` | `operations` | `system.roles.permission.401` |
| 402 | `JOB_WRITE` | `operations` | `system.roles.permission.402` |
| 411 | `SYSTEM_READ` | `operations` | `system.roles.permission.411` |
| 412 | `SCAN_WRITE` | `operations` | `system.roles.permission.412` |
| 421 | `ARTIFACT_READ` | `operations` | `system.roles.permission.421` |
| 422 | `ARTIFACT_WRITE` | `operations` | `system.roles.permission.422` |
| 501 | `WEBHOOK_READ` | `integration` | `system.roles.permission.501` |
| 502 | `WEBHOOK_WRITE` | `integration` | `system.roles.permission.502` |
| 511 | `CHUNK_UPLOAD` | `integration` | `system.roles.permission.511` |
| 601 | `USER_READ` | `identity` | `system.roles.permission.601` |
| 602 | `USER_WRITE` | `identity` | `system.roles.permission.602` |
| 611 | `ROLE_READ` | `identity` | `system.roles.permission.611` |
| 612 | `ROLE_WRITE` | `identity` | `system.roles.permission.612` |

分组键与域前缀一一对应：`1xx` → `repository`、`2xx` → `cargo`、`3xx` → `rustup`、`4xx` → `operations`、`5xx` → `integration`、`6xx` → `identity`，
由 `Permission::category_code()` 返回，取值一旦发布不得改写。

权限在 JSON 里是升序 int code 数组（如 `[101,401,411]`），落库为 `admin_role.permissions_json`，
进程内用 `PermissionSet`（64 位位图）判定 `contains`。未知 code 一律报
`400` + `ADMIN_PERMISSION_INVALID`。

`GET /api/admin/permissions` 返回 `{ code, name, categoryCode }` 三项，**不含任何展示文案**：
`name` 是稳定英文标识（如 `REPOSITORY_READ`），`categoryCode` 是上表的分组键。
分组标题、权限短名与说明都由前端按 `code` 从语言包取（`system.roles.category.<key>`、
`system.roles.permission.<code>.name|desc`），因此新增权限必须同时补
`web/src/i18n/locales/{zh-CN,en-US}/system-roles.ts` 的中英两份文案，否则页面会退回显示英文标识。

角色编辑对话框把权限目录渲染成**两层勾选树**（对齐若依的角色权限分配交互）：根节点是
`categoryCode` 对应的分组，叶子是权限本身。树只在前端按 `categoryCode` 聚合，后端不下发
父子关系与排序；分组节点使用合成 key `group:<categoryCode>`，叶子节点 key 是权限 code 的字符串形式。
勾选分组等于整组授权（父子联动打开时级联勾选/取消全部叶子），提交时**只取叶子**并还原成
升序 int code 数组，因此 `group:*` 不会进入 `permissions`。关闭「父子联动」后分组节点退化为纯标题
（不渲染勾选框），只能逐条勾选。`super_admin` 角色的整棵树禁用，编辑对话框顶部仍显示
`system.roles.permissionLocked` 提示。

## 3. 内置角色与自定义角色

启动时 `AdminRoleService::ensure_builtin_roles` 把三个内置角色写入 `admin_role`（已存在则不动）：

| 编码 | 名称 | 级别 | 权限数 | 权限范围 |
| --- | --- | --- | --- | --- |
| `super_admin` | 超级用户 | 3 | 23 | 权限目录全集 |
| `operator` | 运维 | 2 | 19 | `OPERATOR_SCOPE`：只读全集 + 全部写操作，不含 601/602/611/612 |
| `viewer` | 只读 | 1 | 11 | `READ_ONLY`：101/201/211/301/311/401/411/421/501/601/611 |

自定义角色通过 `POST /api/admin/roles` 创建，编码 2–64 字符小写字母数字下划线中划线，
`level` 取 0–3，`permissions` 任取权限目录子集。约束：

- 内置角色 `builtin = true`：不可删除，`level` 不可修改；`super_admin` 的权限不可裁剪。
  名称、说明与非超级用户内置角色的权限可以调整（调整立即对所有持有该角色的账号生效）。
- 自定义角色仍被任何 `admin_user` 引用时删除返回 `409` + `ADMIN_ROLE_IN_USE`，消息带引用数量。
- 编码重复返回 `409` + `ADMIN_ROLE_EXISTS`；不存在返回 `404` + `ADMIN_ROLE_NOT_FOUND`。
- 修改内置角色的级别、删除内置角色、裁剪超级用户权限都返回 `400` + `ADMIN_ROLE_BUILTIN`。

## 4. 管理端用户

`admin_user` 表存账号，口令是 Argon2id PHC 串（`password_hash` 列），响应中永不返回。

| 字段 | 约束 |
| --- | --- |
| `username` | 3–64 字符，小写字母、数字、下划线、中划线，入库前 `trim` + `to_ascii_lowercase` |
| `password` | 8–128 字符，仅写入时出现，展示与日志都不含明文 |
| `displayName` | 可选，最长 128 |
| `roleCode` | 必须存在于 `admin_role`（含内置角色），否则 `404` + `ADMIN_ROLE_NOT_FOUND` |
| `enabled` | 停用后该账号的旧会话立即失效（认证层每请求重查账号状态） |
| `description` | 可选，最长 512 |

约束与错误码：

- 登录名重复 `409` + `ADMIN_USER_EXISTS`；账号不存在 `404` + `ADMIN_USER_NOT_FOUND`。
- 停用或删除最后一个启用的 `super_admin` 账号返回 `400` + `VALIDATION_FAILED`，
  消息「系统必须保留至少一个启用的超级用户」。
- 口令摘要计算与校验都是 CPU 密集操作，一律包在 `tokio::task::spawn_blocking` 中执行。

`GET /api/admin/users` 分页，`page` 从 1 开始；返回 `{items, page, size, total, hasNext}`，
每项含 `username`、`displayName`、`roleCode`、`roleName`、`enabled`、`description`、
`lastLoginAt`、`createdAt`、`updatedAt`。

## 5. 登录与凭据优先级

`POST /api/admin/session` 接受两种请求体：`{username, password}` 或 `{token}`。
认证启用时按下列顺序匹配，前一级失败才进入下一级：

| 优先级 | 来源 | 凭据 | 校验 | 得到的角色 |
| --- | --- | --- | --- | --- |
| 1 | 数据库 `admin_user` | `username` + `password` | Argon2id 摘要校验；`enabled = false` 视为失败 | 账号的 `role_code` |
| 2 | 配置 `[admin.auth].users` | `username` + `password` | 原始字节常量时间比较 | `role` 字段映射到内置编码 |
| 3 | 配置 `[admin.auth].username` / `password` | `username` + `password` | 同上 | 固定 `super_admin` |
| 4 | 配置 `[admin.auth].token` | `token` | 常量时间比较 | 固定 `super_admin` |

- 配置里的 `users[].role` 只接受 `super_admin` / `operator` / `viewer`
  （大小写不敏感，兼容旧名 `SUPER_ADMIN` / `SUPERADMIN` / `ADMIN` / `READONLY` / `READ_ONLY`）；
  自定义角色只能来自数据库。
- 数据库不可用时认证层按 `fallback_permissions(role_code)` / `fallback_level(role_code)` 兜底：
  内置编码取预设，未知编码按只读处理，避免坏数据把系统锁死。
- 登录成功后异步回写 `last_login_at`。
- 全部失败返回 `401` + `ADMIN_UNAUTHORIZED`；账号不存在时仍执行一次等时校验（固定 dummy 摘要），
  避免用响应时间枚举用户名。
- 认证关闭（`admin.auth.enabled = false`）时直接返回超级用户视图，不写 Cookie。

## 6. 会话令牌

Cookie：`{cookie_name}=v1.{expires_at}.{hex(role_code)}.{hex(username)}.{hex(hmac_sha256)}`，
属性 `HttpOnly; SameSite=Strict; Path=/; Max-Age={session_ttl_ms / 1000}`，
`cookie_secure = true` 时追加 `; Secure`；登出写 `Max-Age=0`。

- 第二段 `hex(role_code)` 是角色编码的 UTF-8 十六进制（不是 int code），解码后查 `admin_role`
  得到级别与权限——因此**角色收权、账号停用或删除在下一次请求立即生效**，不必等会话过期。
- `hmac_sha256` 的密钥由 `admin.auth` 下的 `token` / `username` / `password` / `cookie_name` / `users`
  派生，改动任一凭据即让全部旧会话失效。
- 令牌无状态、不落库；`expires_at` 超时的令牌视为无效。
- 共享令牌 `token` 也接受 `Authorization: Bearer <token>` 形式，供尚未改用 Cookie 的客户端使用；
  本地`localStorage` 键为 `rust-rsp-admin-token`，Web 端优先同源 Cookie，未登录才退回 Bearer。

`GET /api/admin/session` 返回：

```json
{
  "enabled": true,
  "authenticated": true,
  "username": "audit",
  "role": "VIEWER",
  "roleCode": "auditor",
  "level": 1,
  "permissions": [101, 401, 411, 421]
}
```

`role` 是级别名称，`roleCode` 是角色编码，`permissions` 升序。匿名视图为
`{authenticated: false, username: null, role: "ANONYMOUS", roleCode: "anonymous", level: 0, permissions: []}`。

## 7. 放行规则：权限优先，级别兜底

中间件在 `crates/rsp-api/src/auth.rs`，映射表在 `crates/rsp-api/src/permission.rs`：

1. 未认证：`ALWAYS_PUBLIC_PATTERNS`（`/api/admin/session`）与 `ANONYMOUS_PATTERNS` 放行，其余 `401`。
2. 已认证且 `required_permission(method, path)` 返回 `Some(p)`：
   只看 `principal.permissions.contains(p)`，不含即 `403` + `ADMIN_FORBIDDEN`（消息「当前账号权限不足」），级别不参与。
3. 未登记权限的路径：`required_level(method, path)` 求出最低级别，`principal.level.allows(required)` 为假则 `403`。

匿名前缀之外，「路径 → 权限」映射覆盖全部业务前缀；返回 `None` 的只有匿名段与
`/api/cargo/**` 协议路径（后者由 Cargo 自身的发布 token 机制保护）：

| 路径前缀 | 只读方法 | 写方法 |
| --- | --- | --- |
| `/api/admin/cargo-users` | 201 | 202 |
| `/api/admin/users` | 601 | 602 |
| `/api/admin/roles`、`/api/admin/permissions` | 611 | 612 |
| `/api/repositories`、`/api/proxy-repositories` | 101 | 102 |
| `/api/cargo-repositories`、`/api/cargo/*/versions`、`/api/cargo/*/indexes/rebuild` | 211 | 212 |
| `/api/rustup-repositories` | 311 | 312 |
| `/api/rustup`（其余） | 301 | 302 |
| `/api/jobs` | 401 | 402 |
| `/api/local-scans` | 411 | 412 |
| `/api/artifacts` | 421 | 422 |
| `/api/webhooks` | 501 | 502 |
| `/api/chunk-uploads` | 511 | 511 |
| `/api/dashboard`、`/api/system` | 411 | 411 |

「只读方法」是 `GET` / `HEAD` / `OPTIONS`。级别兜底时先判 `SUPER_ADMIN_PATTERNS`，
再判 `ANONYMOUS_PATTERNS`，剩余路径 `GET` 等要求 `VIEWER`、其余要求 `OPERATOR`。

| 模式集合 | 路径 |
| --- | --- |
| `ALWAYS_PUBLIC_PATTERNS` | `/api/admin/session` |
| `ANONYMOUS_PATTERNS` | `/api/health`、`/api/cargo/**`、`/api/rustup/dist/**`、`/api/rustup/update/**`、`/api/rustup/snapshots/**` |
| `SUPER_ADMIN_PATTERNS` | `/api/admin/**`、`/api/repositories/**`、`/api/proxy-repositories/**`、`/api/cargo-repositories/**`、`/api/rustup-repositories/**`、`/api/chunk-uploads/**`、`/api/webhooks/**` |
| `SUPER_ADMIN_CARGO_PATTERNS` | `/api/cargo/*/versions`、`/api/cargo/*/indexes/rebuild` |

## 8. 新增接口时怎么登记权限

1. 在 `crates/rsp-common/src/permission.rs` 的 `Permission` 枚举对应域末位追加 code，
   同时补 `category_code()`（若跨入新域）、`READ_ONLY` / `OPERATOR_SCOPE`（若属于只读或日常运维范围），
   并在前端两份 `system-roles.ts` 里补该 code 的名称与说明文案。
2. 在 `crates/rsp-api/src/permission.rs` 的 `required_permission` 里登记新路径前缀与方法区分。
3. 同步本文档第 2、7 节、[enums.md](enums.md) 的权限表与 `docs/protocols/api.md` 的端点行。
4. 前端在 `web/src/router/index.ts` 为新页面声明 `meta.level`，写操作按钮用
   `session.can(permission)` 控制可见性（见 `web/AGENTS.md`「访问级别与菜单过滤」）。
5. 集成测试至少覆盖：有权限放行、无权限 `403`、未认证 `401`。

Refs: docs/decisions/0006-admin-rbac.md