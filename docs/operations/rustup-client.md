# rustup 客户端接入

## 本文档回答什么

内网客户端如何把 `rustup` 指向本服务：需要设置哪几个环境变量、每个变量对应本服务的哪条路由、`rustup-init` 引导阶段与工具链安装阶段分别走哪条通道，以及接入后如何逐条验证。

本文档只覆盖客户端侧。服务端的 rustup 代理实现约定见 [../protocols/api.md](../protocols/api.md) 的 `RustupProxyController`，上游回源地址与 `client_dist_server` 的语义见 [../protocols/config.md](../protocols/config.md) 的 `[proxy.rustup]`，反代层的必改项见 [reverse-proxy.md](reverse-proxy.md)。

## 两个环境变量与两条通道

`rustup` 官方客户端只认两个服务端地址环境变量，它们与语言工具链本身无关，必须由使用方显式设置：

| 环境变量 | 官方默认值 | 本服务对应路由 | 用途 |
| --- | --- | --- | --- |
| `RUSTUP_DIST_SERVER` | `https://static.rust-lang.org` | `GET /api/rustup/dist/{*path}` | 拉取 `dist/channel-rust-*.toml` 清单与清单里引用的工具链包 |
| `RUSTUP_UPDATE_ROOT` | `https://static.rust-lang.org/rustup` | `GET /api/rustup/update/{*path}` | `rustup-init` 引导文件、`release-stable.toml` 与 `rustup self update` 的安装包 |

两条路由都是**公开端点**（`crates/cratestack-api/src/auth.rs` 的公开前缀 `/api/rustup/dist/**`、`/api/rustup/update/**`），不带 Cookie 也不带 `Authorization`，因此可以安全地写进客户端的环境变量。

两个变量的取值都必须是「把路径拼在后面的基地址」，不能带尾斜杠：

~~~bash
# 站点根地址为 https://cratestack.example.com，服务端路由前缀为 /api/rustup
export RUSTUP_DIST_SERVER='https://cratestack.example.com/api/rustup'
export RUSTUP_UPDATE_ROOT='https://cratestack.example.com/api/rustup/update'
~~~

拼出来的实际请求是 `https://cratestack.example.com/api/rustup/dist/channel-rust-stable.toml` 与 `https://cratestack.example.com/api/rustup/update/dist/x86_64-unknown-linux-gnu/rustup-init`，与两条路由一一对应。

## 引导阶段：rustup-init

官方安装脚本 `https://sh.rustup.rs` 只用一个变量决定 `rustup-init` 从哪里下载：

~~~bash
# sh.rustup.rs 第 29 行
RUSTUP_UPDATE_ROOT="${RUSTUP_UPDATE_ROOT:-https://static.rust-lang.org/rustup}"
~~~

脚本随后按 `{RUSTUP_UPDATE_ROOT}/dist/{triple}/rustup-init[.exe]` 取文件；设置了 `RUSTUP_VERSION` 时改取 `{RUSTUP_UPDATE_ROOT}/archive/{version}/{triple}/rustup-init[.exe]`。**脚本本身不读取 `RUSTUP_DIST_SERVER`**，所以只设 `RUSTUP_DIST_SERVER` 并不能让引导过程走内网。

完整的内网引导命令（脚本仍需从官网取得，或事先离线分发）：

~~~bash
export RUSTUP_UPDATE_ROOT='https://cratestack.example.com/api/rustup/update'
export RUSTUP_DIST_SERVER='https://cratestack.example.com/api/rustup'
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
~~~

`rustup-init` 本体与其 `.sha256` 侧车由同步任务的 update-root 预缓存提前落盘（`includeRustup = true`，见 [../protocols/api.md](../protocols/api.md) 的「update-root 预缓存」），内网首次安装不需要回源。**预缓存只覆盖 `rustup-init` 与 `release-stable.toml`，不覆盖工具链包**；工具链包在首次 `rustup toolchain install` 时按 dist 通道按需回源或命中缓存。

## 工具链安装阶段：dist 通道

`rustup-init` 运行起来之后，所有清单与包下载都走 `RUSTUP_DIST_SERVER`：

1. `GET {RUSTUP_DIST_SERVER}/dist/channel-rust-stable.toml`（beta/nightly 同理）取滚动通道清单，或 `GET {RUSTUP_DIST_SERVER}/dist/{yyyy-mm-dd}/channel-rust-{channel}.toml` 取日期化清单。
2. 清单里的 `url` / `xz_url` / `zst_url` 已被服务端改写成 `[proxy.rustup] client_dist_server`（缺省回落到 `server.public_base_url` + `/api/rustup`）开头的地址，客户端按改写后的地址下载包，并核对同一行的 `*_hash` 与 `*_size`。
3. 校验文件 `channel-rust-stable.toml.sha256` 与清单同源，内容是 `<sha256>  <file_name>` 两空格分隔的一行，与官方格式一致。

`RUSTUP_DIST_SERVER` 与 `[proxy.rustup] client_dist_server` 是两个方向相反的配置，不要混用：

- `RUSTUP_DIST_SERVER` 是**客户端**去哪个地址取清单；
- `client_dist_server` 是**服务端**把清单里的包地址改写成哪个前缀。

两者都指向同一个站点时最省事。若 `client_dist_server` 与客户端实际使用的地址不一致，客户端会去清单里写的地址下载包，而不是 `RUSTUP_DIST_SERVER`。

## 在管理端查看现成配置

Web 管理端的「Rustup → 客户端接入」页（路由 `/rustup/client`，访问级别只读）把上面两个环境变量算好后直接展示，不需要手工拼接地址：

- 页面调 `GET /api/rustup/catalog/client-config` 取 `distServer`、`updateRoot` 与 `manifestDistServer`。
- 地址推断顺序与服务端改写 manifest 时一致：`[proxy.rustup] client_dist_server` → `[server] public_base_url` → 当前请求头（`X-Forwarded-Proto` / `X-Forwarded-Host` / `Host`）→ `http://127.0.0.1:{port}`。返回体里的 `configured` 表示前两项是否显式配置：为 `false` 时页面按推断值展示并提示「由当前访问地址推断，反代变更后需重新确认」。
- 页面同时给出 POSIX shell、PowerShell 与「安装 + 切换工具链」三段示例，每段带复制按钮，可直接贴进客户端终端。

## 与内网部署模式的配合

`[deployment] mode` 决定服务端是否允许回源，客户端侧的环境变量不变：

| 部署模式 | 客户端行为 | 前置条件 |
| --- | --- | --- |
| `internet` / `mixed` | 缓存未命中时服务端回源拉取，客户端无感 | 服务端能访问上游 |
| `intranet`（或 `offline_lock = true`） | 只命中本地缓存，未命中直接返回错误 | 已同步对应快照并提升 channel 指针，或已导入离线包 |

内网模式下 `dist/channel-rust-{stable,beta,nightly}.toml` 与同名 `.sha256` 必须存在已提升的 channel 指针（`POST /api/rustup/channels/{snapshotId}/promote`），否则返回数值码 `40402`（HTTP 404，默认消息「内网 rustup channel 指针未配置」）。未提升且无缓存时错误消息会提示先同步快照并提升指针。

## 接入校验

按顺序执行，任何一步不符就回到对应章节核对：

~~~bash
# 1. 清单可达，且 HTTP 200
curl -sS -o /dev/null -w '%{http_code}\n' \
  "$RUSTUP_DIST_SERVER/dist/channel-rust-stable.toml"

# 2. 校验文件是 64 位 hex + 两空格 + 文件名，而不是清单正文
curl -sS "$RUSTUP_DIST_SERVER/dist/channel-rust-stable.toml.sha256"

# 3. 清单里的包地址已指向本服务（不是 static.rust-lang.org）
curl -sS "$RUSTUP_DIST_SERVER/dist/channel-rust-stable.toml" | grep -m3 -E '^(url|xz_url|zst_url)'

# 4. 引导文件可达（把 triple 换成客户端平台）
curl -sS -o /dev/null -w '%{http_code}\n' \
  "$RUSTUP_UPDATE_ROOT/dist/x86_64-unknown-linux-gnu/rustup-init"

# 5. 客户端实际安装（内网模式需先完成快照同步与通道提升）
rustup toolchain install stable
~~~

第 2 步若输出的是 TOML 正文，说明命中了已提升 channel 却没有走校验文件分支，属于服务端缺陷而非客户端配置问题。第 3 步若仍是 `https://static.rust-lang.org/...`，说明 `client_dist_server` 与 `server.public_base_url` 都没配，服务端回落到了 `http://localhost:{server.port}/api/rustup`。

## 常见故障对照

| 现象 | 根因 | 处置 |
| --- | --- | --- |
| `rustup-init` 下载 404，但 `RUSTUP_DIST_SERVER` 已配 | 只设了 `RUSTUP_DIST_SERVER`，引导阶段用的是 `RUSTUP_UPDATE_ROOT` | 同时导出 `RUSTUP_UPDATE_ROOT` |
| 引导成功但 `rustup toolchain install` 仍连官网 | `RUSTUP_DIST_SERVER` 未导出到 `rustup` 进程（只写进了当前 shell 的临时命令） | 写进 `/etc/environment`、`~/.profile` 或 CI 的环境变量 |
| 清单能取到，包下载 404 | 清单里的地址被改写成客户端访问不到的前缀 | 配 `[proxy.rustup] client_dist_server` 或 `server.public_base_url` |
| 内网模式返回 `40402` 且消息为「内网 rustup channel 指针未配置」 | 快照已同步但未提升 channel 指针 | `POST /api/rustup/channels/{snapshotId}/promote` |
| 内网模式返回 `40402`（消息含「内网 rustup channel … 未提升且没有缓存」） | 该文件从未缓存，且内网模式禁止回源 | 重新执行同步任务、提升 channel 指针，或导入离线包 |
