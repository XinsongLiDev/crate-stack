# 管理端认证与权限

本文档回答什么：管理端如何登录、令牌是什么格式、账号与角色怎么绑定、每个接口按什么规则放行，
以及新增接口时如何登记权限。

本文档是权限目录、内置角色与「路径 → 权限」映射的唯一事实来源；
接口实现约定见 [api.md](api.md) 的 AdminSessionController / AdminRoleController / AdminUserController 小节，
`[admin.auth]` 配置项见 [config.md](config.md)。

## 1. 模型：角色 = 访问级别 + 权限集合

管理端授权由两个正交维度组成：

| 维度 | 载体 | 作用 | 定义位置 |
| --- | --- | --- | --- |
| 访问级别 `AccessLevel` | 角色行的 `level` 列 | 决定**页面入口**：前端路由 `meta.level` 与侧栏菜单裁剪 | `crates/cratestack-common/src/auth.rs` |
| 权限集合 `PermissionSet` | 角色行的 `permissions_json` 列 | 决定**接口是否放行**：后端中间件逐请求判定 | `crates/cratestack-common/src/permission.rs` |

级别有两个用处：前端页面入口，以及后端兜底闸门。即使级别够高，只要角色没有对应权限，
接口依然返回 `403`；反过来，有权限但级别不足同样被拒——两个条件必须同时满足（第 7 节），
因此「级别低但有某个写权限」的自定义角色既进不了页面、也调不动接口。

为什么不用单一的四级访问级别：

- 四级全序无法表达「能看运维面板但不能触发同步」这类组合，想收紧只能整体降级。
- 新增业务域必须回到中间件改路径表，业务与授权耦合在同一文件。
- 账号只能写在配置文件里，改一个账号要重启进程。

因此改成「级别闸门 + 权限集合」双条件：登记了权限的路径先要求级别至少达到该方法的基线
（只读方法 `VIEWER`、写方法 `OPERATOR`），再要求权限集合包含对应权限；未登记的路径只看级别。
级别同时保留页面入口职责，因为前端路由与菜单需要的是一个可比较的数量级，而不是 23 个布尔值。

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

| code | 名称 | 分组键 `categoryCode` | 说明 |
| --- | --- | --- | --- |
| 101 | `REPOSITORY_READ` | `repository` | 查看仓库与代理源配置 |
| 102 | `REPOSITORY_WRITE` | `repository` | 新增、修改、删除仓库与代理源 |
| 201 | `CARGO_USER_READ` | `cargo` | 查看 Cargo 用户 |
| 202 | `CARGO_USER_WRITE` | `cargo` | 管理 Cargo 用户与其发布令牌 |
| 211 | `CARGO_REPOSITORY_READ` | `cargo` | 查看 Cargo 仓库导入导出任务 |
| 212 | `CARGO_REPOSITORY_WRITE` | `cargo` | 执行 Cargo 仓库导入导出与本地打包 |
| 301 | `RUSTUP_READ` | `rustup` | 查看 rustup 快照、通道与同步任务 |
| 302 | `RUSTUP_WRITE` | `rustup` | 触发 rustup 同步、修改通道指针 |
| 311 | `RUSTUP_REPOSITORY_READ` | `rustup` | 查看 rustup 仓库导入导出任务 |
| 312 | `RUSTUP_REPOSITORY_WRITE` | `rustup` | 执行 rustup 仓库导入导出与上传会话 |
| 401 | `JOB_READ` | `operations` | 查看任务中心 |
| 402 | `JOB_WRITE` | `operations` | 取消、重试任务 |
| 411 | `SYSTEM_READ` | `operations` | 查看仪表盘、指标、内存、日志与网络探测 |
| 412 | `SCAN_WRITE` | `operations` | 触发本地扫描 |
| 421 | `ARTIFACT_READ` | `operations` | 查看制品 |
| 422 | `ARTIFACT_WRITE` | `operations` | 删除或登记制品 |
| 501 | `WEBHOOK_READ` | `integration` | 查看 Webhook 端点与投递记录 |
| 502 | `WEBHOOK_WRITE` | `integration` | 管理 Webhook 端点与重投 |
| 511 | `CHUNK_UPLOAD` | `integration` | 使用分片上传会话 |
| 601 | `USER_READ` | `identity` | 查看管理端用户 |
| 602 | `USER_WRITE` | `identity` | 新增、修改、停用、删除管理端用户 |
| 611 | `ROLE_READ` | `identity` | 查看角色 |
| 612 | `ROLE_WRITE` | `identity` | 新增、修改、删除角色 |

上表的说明列对应前端文案键 `system.roles.permission.<code>.name` 与 `.desc`，新增权限必须同时补中英两份文案。

分组键与域前缀一一对应：`1xx` → `repository`、`2xx` → `cargo`、`3xx` → `rustup`、`4xx` → `operations`、`5xx` → `integration`、`6xx` → `identity`，
由 `Permission::category_code()` 返回，取值一旦发布不得改写。

权限在 JSON 里是升序 int code 数组（如 `[101,401,411]`），落库为 `admin_role.permissions_json`，
进程内用 `PermissionSet`（64 位位图）判定 `contains`。未知 code 一律报
`400` + `40003`。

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
- 自定义角色仍被任何 `admin_user` 引用时删除返回 `409` + `40901`，消息带引用数量。
- 编码重复返回 `409` + `40901`；不存在返回 `404` + `40402`。
- 修改内置角色的级别、删除内置角色、裁剪超级用户权限都返回 `400` + `40002`。

## 4. 管理端用户

`admin_user` 表存账号，口令是 Argon2id PHC 串（`password_hash` 列），响应中永不返回。

| 字段 | 约束 |
| --- | --- |
| `username` | 3–64 字符，小写字母、数字、下划线、中划线，入库前 `trim` + `to_ascii_lowercase` |
| `password` | 8–128 字符，仅写入时出现，展示与日志都不含明文 |
| `displayName` | 可选，最长 128 |
| `roleCode` | 必须存在于 `admin_role`（含内置角色），否则 `404` + `40402` |
| `enabled` | 停用后该账号的旧会话立即失效（认证层每请求重查账号状态） |
| `description` | 可选，最长 512 |

约束与错误码：

- 登录名重复 `409` + `40901`；账号不存在 `404` + `40402`。
- 停用或删除最后一个启用的 `super_admin` 账号返回 `400` + `40008`，
  消息「系统必须保留至少一个启用的超级用户」。
- 口令摘要计算与校验都是 CPU 密集操作，一律包在 `tokio::task::spawn_blocking` 中执行。

`GET /api/admin/users` 分页，`page` 从 1 开始；返回 `{items, page, size, total, hasNext}`，
每项含 `username`、`displayName`、`roleCode`、`roleName`、`enabled`、`description`、
`lastLoginAt`、`createdAt`、`updatedAt`。

## 5. 登录与凭据优先级

`POST /api/admin/session` 只接受一种请求体：`{username, password}`。
`username` 去除首尾空白后应为 1–128 个 Unicode 字符，`password` 应为 1–1024 字节；
超出限制或为空返回 `400` + `40008`，该字段校验在限流器预占前执行，不计入失败次数。
认证启用时按下列顺序匹配，前一级失败才进入下一级：

| 优先级 | 来源 | 凭据 | 校验 | 得到的角色 |
| --- | --- | --- | --- | --- |
| 1 | 数据库 `admin_user` | `username` + `password` | Argon2id 摘要校验；`enabled = false` 视为失败 | 账号的 `role_code` |
| 2 | 配置 `[admin.auth].users` | `username` + `password` | 原始字节常量时间比较 | `role` 字段映射到内置编码 |
| 3 | 配置 `[admin.auth].username` / `password` | `username` + `password` | 同上 | 固定 `super_admin` |

- 配置里的 `users[].role` 只接受 `super_admin` / `operator` / `viewer`（大小写不敏感，不接受别名）；
  自定义角色只能来自数据库。
- 角色行缺失时按 `fallback_permissions(role_code)` / `fallback_level(role_code)` 兜底：
  内置编码取预设，未知编码按只读处理；未接入角色服务（纯配置账号）同样按内置角色解析。
- 角色查询发生数据库故障时一律返回 `500` + `50001`，不得回退到内置角色权限：
  受保护接口拒绝访问，`GET /api/admin/session` 返回服务端错误而非匿名视图，
  库内账号登录不签发会话。
- 登录成功后异步回写 `last_login_at`。
- 全部失败返回 `401` + `40101`；账号不存在时仍执行一次等时校验（固定 dummy 摘要），
  避免用响应时间枚举用户名。
- 认证关闭（`admin.auth.enabled = false`）时直接返回超级用户视图，不写 Cookie。

### 登录限流与审计

- 认证启用时，`POST /api/admin/session` 先按 `client_ip + username.trim().to_ascii_lowercase()` 查进程内限流器。
- 同一键在 15 分钟内连续失败 5 次后锁定 5 分钟；同一客户端 IP 在 15 分钟内跨用户名累计失败 20 次后也锁定 5 分钟，
  防止轮换用户名绕过单键限制；锁定期内返回 `429` + `42902`，消息包含剩余秒数，
  响应带 `Retry-After` 头，即使口令正确也拒绝。
- 同一 IP + 用户名第 n 次失败后的下一次尝试前延迟 `min(100ms × 2^(n-1), 2000ms)`（n 从 1 开始）；
  成功登录会清除该键的失败计数与锁定，15 分钟窗口过期或锁定到期也会清零该键失败计数；
  IP 维度的累计失败不因单次成功而清零，只按窗口或锁定期到期清理。
- 限流器在检查时同时预占进行中的登录尝试（按 IP + 用户名与按 IP 两个维度）；
  并发尝试计入当前失败额度，达到阈值时立即返回 `429`，不会在完成认证前放过多余请求。
- 只有凭据错误 `40101` 计入失败；空用户名、空口令等 `40008` 与内部错误不计入失败，但都会写审计日志。
- 客户端 IP 取 TCP 连接信息 `ConnectInfo<SocketAddr>`，不信任 `X-Forwarded-For`；
  测试或无连接信息时记为 `unknown`。
- 限流状态为进程内内存实现，重启清零、不跨实例共享；最多跟踪 4096 个 IP + 用户名键与 1024 个 IP 键，
  满时先清理过期条目，仍有压力时淘汰最旧且无进行中尝试的条目。
  多实例部署且未在网关限流时，每个实例独立计数。
- 登录审计使用 `tracing`，target 为 `cratestack::admin::audit`，字段固定为
  `event = "admin_login"`、`outcome`（`success` / `failure` / `locked`）、`username`、`client_ip`、
  `subject`（`database` / `config` / `disabled`）、`reason`（`validation_failed` / `invalid_credentials` / `internal_error`）、
  `request_id`，限流时额外带 `retry_after_secs`；**任何字段都不记录口令**。
- 限流参数为代码常量（`crates/cratestack-platform/src/admin/throttle.rs`），当前不提供配置项或审计表；
  取舍见 `docs/decisions/0010-admin-login-throttle-and-audit.md`。

## 6. 会话令牌

Cookie：`{cookie_name}=v2.{expires_at}.{subject}.{credential_version}.{hex(role_code)}.{hex(username)}.{hex(hmac_sha256)}`，
属性 `HttpOnly; SameSite=Strict; Path=/; Max-Age={session_ttl_ms / 1000}`；
`cookie_secure = true` 时追加 `Secure`（由 `cookie` crate 渲染，位置在 `Path` 之前）；登出写 `Max-Age=0`。
请求侧按 `cookie` crate 的 `Cookie::split_parse` 解析 `Cookie` 头（不做百分号解码）。

- `subject` 取 `db`（数据库 `admin_user`）或 `config`（`admin.auth.users` 或预置超级用户）；
  `credential_version` 在 `db` 令牌中是 `admin_user.credential_version`，在 `config` 令牌中是当前口令的密钥化指纹。
- 数据库账号令牌重放时按当前行校验：行不存在、账号停用或 `credential_version` 不匹配直接拒绝，
  **绝不回落到令牌里的角色或配置账号**；口令变更后只让该账号的旧会话失效。
- 配置账号令牌重放时按当前配置重新查找账号、重算口令指纹并取当前角色；账号删除、口令修改后旧会话失效，
  角色变更在下一次请求生效。
- `hmac_sha256` 的密钥固定为 `admin.auth.session_secret`（启用认证时至少 32 字节，独立于登录口令）；
  轮换该密钥让全部旧会话失效。默认配置为空串，启用认证时必须通过配置文件或
  `CRATESTACK_ADMIN__AUTH__SESSION_SECRET` 提供，配置校验会拒绝不足 32 字节的值。
- 角色编码 `hex(role_code)` 是 UTF-8 十六进制（不是 int code），解码后查 `admin_role`
  得到级别与权限——因此**角色收权、账号停用或删除在下一次请求立即生效**，不必等会话过期。
- 令牌无状态、不落库；`expires_at` 超时的令牌视为无效。
- 管理端只认同源会话 Cookie，不接受 `Authorization` 头；Cargo 协议链路的 `Authorization`
  只承载 Cargo 发布令牌，两条链路互不通用。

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

## 7. 放行规则：级别闸门 + 权限集合

中间件在 `crates/cratestack-api/src/auth.rs`，映射表在 `crates/cratestack-api/src/permission.rs`：

1. 未认证：`ALWAYS_PUBLIC_PATTERNS`（`/api/admin/session`）与 `ANONYMOUS_PATTERNS` 放行，其余 `401`。
2. 已认证：先按 `required_level(method, path)` 求最低级别（只读方法 `VIEWER`、写方法 `OPERATOR`，
   命中 `SUPER_ADMIN_PATTERNS` 则是 `SUPER_ADMIN`），`principal.level().allows(required)` 为假即 `403` + `40303`。
3. 级别通过后，若 `required_permission(method, path)` 返回 `Some(p)`，而权限集合不含 `p`，同样 `403` +
   `40303`（消息「当前账号权限不足」；`40301` 仅用于 Cargo owner 修改被拒）。两个条件都满足才放行，因此超级用户级别的账号
   也必须真正持有该权限，级别不能绕过权限判定。
4. 未登记权限的路径只看第 2 步的级别。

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

「只读方法」是 `GET` / `HEAD` / `OPTIONS`。求级别时先判 `SUPER_ADMIN_PATTERNS` 与 `SUPER_ADMIN_CARGO_PATTERNS`，
再判对所有方法放行的 `ANONYMOUS_PATTERNS`、仅对只读方法放行的 `ANONYMOUS_READ_PATTERNS` 与 Web 静态资源；
剩余路径 `GET` 等要求 `VIEWER`、其余要求 `OPERATOR`。快照前缀下的写接口（删除、补拉、补全与预览）不属于匿名路径。
`SUPER_ADMIN_PATTERNS` 只保留 `USER_*` / `ROLE_*` 覆盖的账号与角色管理路径（两者都不在 `OPERATOR_SCOPE` 内）；
仓库、代理源、导入导出、分片上传与 Webhook 属运维范围，由权限集合判定，`operator` 与持有对应写权限的
自定义角色都能操作。

| 模式集合 | 路径 |
| --- | --- |
| `ALWAYS_PUBLIC_PATTERNS` | `/api/admin/session` |
| `ANONYMOUS_PATTERNS`（所有方法） | `/api/health`、`/api/health/ready`、`/api/admin/session`、`/api/cargo/**` |
| `ANONYMOUS_READ_PATTERNS`（仅 GET/HEAD/OPTIONS） | `/api/rustup/dist/**`、`/api/rustup/update/**`、`/api/rustup/snapshots/**` |
| `SUPER_ADMIN_PATTERNS` | `/api/admin/users/**`、`/api/admin/roles/**` |
| `SUPER_ADMIN_CARGO_PATTERNS` | `/api/cargo/*/versions`、`/api/cargo/*/indexes/rebuild` |

## 8. 新增接口时怎么登记权限

1. 在 `crates/cratestack-common/src/permission.rs` 的 `Permission` 枚举对应域末位追加 code，
   同时补 `category_code()`（若跨入新域）、`READ_ONLY` / `OPERATOR_SCOPE`（若属于只读或日常运维范围），
   并在前端两份 `system-roles.ts` 里补该 code 的名称与说明文案。
2. 在 `crates/cratestack-api/src/permission.rs` 的 `required_permission` 里登记新路径前缀与方法区分。
3. 同步本文档第 2、7 节（权限目录与「路径 → 权限」映射）。
4. 前端在 `web/src/router/index.ts` 为新页面声明 `meta.level`，写操作按钮用
   `session.can(permission)` 控制可见性（见 `web/AGENTS.md`「访问级别与菜单过滤」）。
5. 集成测试至少覆盖：有权限放行、无权限 `403`、未认证 `401`。
