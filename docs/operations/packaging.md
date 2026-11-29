# 构建与打包

## 本文档回答什么

如何为 Linux 与 Windows 产出可运行的单文件发行包，产物目录结构、构建矩阵、脚本入口与验证步骤。
运行约束见 [deployment.md](deployment.md)，配置键见 [../protocols/config.md](../protocols/config.md)。

## 支持平台

| 平台 | 目标三元组 | 产物 | 最低系统版本 |
| --- | --- | --- | --- |
| Linux x86_64 | `x86_64-unknown-linux-gnu` | `rsp-server`（ELF） | glibc 2.28 及以上（Ubuntu 20.04、Debian 10、CentOS 8 起） |
| Windows 10 x64 | `x86_64-pc-windows-msvc` | `rsp-server.exe` | Windows 10 1809 及以上 |
| Windows 11 x64 | `x86_64-pc-windows-msvc` | `rsp-server.exe` | Windows 11 全部版本 |

Windows 10 与 Windows 11 共用同一份 `x86_64-pc-windows-msvc` 构建产物：Rust 的 MSVC 目标以
`_WIN32_WINNT` 与 vcruntime 版本为兼容边界，Windows 10 1809 是两者都能满足的最低版本。
不对 Windows 各版本分别编译，避免出现行为不一致的两份二进制。

不支持：`aarch64`、`i686`、`musl`、macOS。需要时新增目标三元组并补充对应 CI 作业。

## 工具链要求

- `rustc >= 1.94`：SeaORM 2.0.4 与 sqlx 0.9.1 的 `rust-version` 均为 1.94，这是真实下限。
- 仓库 `rust-toolchain.toml` 锁定 `1.99.0`；release 构建必须使用该版本或更高。
- Windows 构建需要 MSVC 工具链（`Visual Studio Build Tools` 的 C++ 生成工具与 Windows SDK）。
- 构建 `rsp-server` 不需要系统 SQLite、OpenSSL；TLS 走 `rustls`，SQLite 走静态内嵌。

## 构建命令

~~~bash
# Linux
cargo build --release --locked -p rsp-server --target x86_64-unknown-linux-gnu

# Windows（在 Windows 主机或 CI 的 windows-2022 runner 上）
cargo build --release --locked -p rsp-server --target x86_64-pc-windows-msvc
~~~

打包脚本 `scripts/package.sh`（Linux）与 `scripts/package.ps1`（Windows）**尚未提供**，
`ci` 的 `.github/workflows/release.yml` 同样**尚未创建**；当前只能手工执行上面的
`cargo build` 并按下方「产物布局」自行组装发行目录。

## release profile

`Cargo.toml` 的 `[profile.release]` **尚未配置**（当前使用 Cargo 内置默认值）。目标参数为：

| 键 | 值 | 理由 |
| --- | --- | --- |
| `opt-level` | `3` | 吞吐优先 |
| `lto` | `"thin"` | 编译时间与体积的折中；`fat` 会让 CI 单次构建超过 20 分钟 |
| `codegen-units` | `4` | 配合 thin LTO 保留跨单元内联 |
| `panic` | `"abort"` | 单二进制交付，无需捕获 panic 栈；同时去掉 unwind 表 |
| `strip` | `"symbols"` | 产物不含调试符号；需要排障时另出 `debug` 构建 |

`panic = "abort"` 的前提：`CatchPanicLayer` 只捕获请求处理 panic，进程级 panic 由监控重启，
这与 [deployment.md](deployment.md) 的进程拓扑一致。

## 产物布局

打包脚本（尚未提供）的目标产出 `dist/`：

~~~text
dist/
  rsp-manager-{version}-x86_64-unknown-linux-gnu/
    rsp-server                     # 可执行文件
    config/default.toml            # 默认配置
    config/proxy-upstream-presets.example.toml
    migrations/                    # PostgreSQL 迁移
    migrations/sqlite/             # SQLite 迁移
    docs/                          # 文档快照
    README.md
    VERSION                        # 版本号与目标三元组
  rsp-manager-{version}-x86_64-unknown-linux-gnu.tar.gz
  rsp-manager-{version}-x86_64-pc-windows-msvc/
    rsp-server.exe
    config/...
    migrations/...
    docs/...
    README.md
    VERSION
  rsp-manager-{version}-x86_64-pc-windows-msvc.zip
  SHA256SUMS                       # 两个压缩包的 sha256
~~~

约束：

- 产物目录**不含** `data/`、`tmp/`、`exports/`、`config/local.toml`、`.env`、任何真实 token。
- `VERSION` 内容为 `<workspace version> <target triple> <git sha>`，用于问题定位。
- 压缩包内路径以 `rsp-manager-{version}-{target}/` 为根，解压即可运行，不写注册表、不装服务。
- Windows 产物不含 `.pdb`；需要符号另跑 `cargo build --release --config profile.release.strip=none`。

## 运行

~~~bash
# Linux
./rsp-server

# Windows（PowerShell）
.\rsp-server.exe
~~~

启动参数：`apps/rsp-server/src/main.rs` **当前不解析任何命令行参数**，配置只来自
`config/default.toml` 与 `RSP_` 前缀环境变量（见 [../protocols/config.md](../protocols/config.md)）。
`--config`、`--mode`、`--version`、`--print-config` 与 `--worker-only` 均**尚未实现**，
传入会被忽略；下面的验证清单采用等价的环境变量与 HTTP 探测方式。

首启动行为：

- 数据库为 PostgreSQL 时需先准备好库与账号；为 SQLite 时自动创建 `data/rsp.db` 与其父目录。
- 存储根 `storage.root` 默认 `./data`，相对**进程工作目录**；作为服务运行时必须改成绝对路径。
- Windows 下建议把 `data` 放在数据盘（如 `D:\rsp\data`），避免 `Program Files` 的写权限问题。

## CI 构建矩阵

目标 CI 工作流 `.github/workflows/release.yml`（尚未创建）在推送 `v*` tag 时构建三平台产物：

| 作业 | runner | target | 说明 |
| --- | --- | --- | --- |
| `build-linux` | `ubuntu-22.04` | `x86_64-unknown-linux-gnu` | glibc 2.35，产物可下探到 2.28 |
| `build-windows` | `windows-2022` | `x86_64-pc-windows-msvc` | 同一产物覆盖 Win10 1809+ 与 Win11 |

校验作业：

1. `cargo fmt --all --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`（PostgreSQL service 容器；SQLite 用例不依赖外部服务）
4. 产物自检：启动产物后 `curl -fsS http://127.0.0.1:8080/api/health` 返回 200
   （`--version` 与 `--print-config` 尚未实现，暂不能作为自检手段）。

## 本地替代方案

若目标机器无法安装 Windows 构建工具链，可选：

| 方式 | 命令 | 限制 |
| --- | --- | --- |
| 交叉编译到 GNU 目标 | `cargo zigbuild --target x86_64-pc-windows-gnu` | 需安装 `zig`；产物依赖 MinGW 运行库，与 MSVC 产物不通用 |
| 交叉编译到 MSVC 目标 | 不支持 | MSVC 链接器无法在 Linux 上运行 |
| 使用 CI 产物 | 推送 tag 后从 Actions 下载 | 需要仓库写入权限 |

本仓库的正式发布产物一律来自 CI 的 MSVC 构建；`zigbuild` 只用于本地冒烟。

## 验证清单

发布前必须逐项确认：

1. 发行包内 `rsp-server` 与 `VERSION` 中的 workspace 版本一致（`--version` 尚未实现）。
2. 空目录首启动：自动建库（SQLite）、自动建迁移表、`GET /api/health` 返回 200。
3. `GET /api/openapi.json` 返回 96 条路径，Swagger UI 可打开。
4. 迁移幂等：连续启动两次，第二次日志 `数据库迁移完成 applied=0`。
5. 产物目录 `find . -name '*.pem' -o -name '*.key' -o -name 'local.toml'` 无命中。
6. Windows 产物在 Win10 1809 与 Win11 各跑一次上述 1 到 4 项。