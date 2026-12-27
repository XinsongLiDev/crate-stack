# 构建与打包

## 本文档回答什么

如何为 Linux 与 Windows 产出可运行的单文件发行包，产物目录结构、构建矩阵、脚本入口与验证步骤。
运行约束见 [deployment.md](deployment.md)，配置键见 [../protocols/config.md](../protocols/config.md)。

## 支持平台

发行覆盖 6 个目标三元组：Linux 的 glibc 与 musl 两种 ABI、Windows 的 GNU 系工具链，各自覆盖 x86_64 与 aarch64。

| 平台 | 目标三元组 | 产物 | 最低系统版本 |
| --- | --- | --- | --- |
| Linux x86_64（glibc） | `x86_64-unknown-linux-gnu` | `cratestack-server`（ELF） | glibc 2.30 及以上（Ubuntu 20.04、Debian 11、CentOS 9 起） |
| Linux aarch64（glibc） | `aarch64-unknown-linux-gnu` | `cratestack-server`（ELF） | glibc 2.30 及以上 |
| Linux x86_64（musl） | `x86_64-unknown-linux-musl` | `cratestack-server`（ELF，静态） | 无 glibc 依赖，任意 Linux 内核 3.2 以上 |
| Linux aarch64（musl） | `aarch64-unknown-linux-musl` | `cratestack-server`（ELF，静态） | 无 glibc 依赖 |
| Windows 10 / 11 x64 | `x86_64-pc-windows-gnu` | `cratestack-server.exe` | Windows 10 1809 及以上 |
| Windows 11 ARM64 | `aarch64-pc-windows-gnullvm` | `cratestack-server.exe` | Windows 10 1809 及以上（ARM64 设备） |

glibc 下限 `2.30` 由实测确定：对两个 GNU 产物执行 `objdump -T cratestack-server | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1`，
符号版本最高为 `GLIBC_2.30`（不是 2.28）。需要更低 glibc 时改用 musl 产物，或在高版本 glibc 主机上用容器构建。

Windows 说明：

- Windows 10 与 Windows 11 共用同一份产物，不为两个版本分别编译；Rust 的 Windows 目标以 `_WIN32_WINNT` 与
  CRT 版本为兼容边界，Windows 10 1809 是两者都能满足的最低版本。
- x64 用 `x86_64-pc-windows-gnu`（MinGW-w64 工具链）。两个 Windows 产物的导入表经 `objdump -p` /
  `llvm-objdump -p` 核实，只引用 `advapi32`、`bcrypt`、`bcryptprimitives`、`combase`、`kernel32`、`msvcrt`、
  `ntdll`、`shell32`、`userenv`、`ws2_32` 与 `api-ms-win-core-synch-l1-2-0`，全部是 Windows 自带的系统 DLL，
  目标机不需要安装任何运行库。
- **不存在 `aarch64-pc-windows-gnu` 目标**：rustup 的 Windows ARM64 只有 `aarch64-pc-windows-msvc` 与
  `aarch64-pc-windows-gnullvm` 两个变体。仓库选用 `gnullvm`（LLVM/MinGW 环境，不含 MSVC 依赖），因此它的
  工具链是 LLVM 而不是 GNU `gcc`，但 ABI 与运行库边界仍是 MinGW-w64 一套。
- ARM64 产物必须加 `-C target-feature=+crt-static` 把 CRT 与 `libunwind` 静态化。否则 llvm-mingw 会链接
  动态 `libunwind.dll`，而该 DLL 并非 Windows 自带，目标机会因缺 DLL 无法启动。

不支持：`i686`（32 位 x86）与 macOS。需要时新增目标三元组并补充对应 CI 作业。

## 工具链要求

- `rustc >= 1.94`：SeaORM 2.0.4 与 sqlx 0.9.1 的 `rust-version` 均为 1.94，这是真实下限。
- 仓库 `rust-toolchain.toml` 锁定 `1.99.0`；release 构建必须使用该版本或更高。
- 手工交叉构建时，Linux 到 aarch64-glibc 需要 `aarch64-linux-gnu-gcc`；musl 目标用 `rust-lld` 链接、
  `zig cc` 或 `musl-gcc` 编译 C 依赖。
- 手工交叉构建时，Windows x64 需要 MinGW-w64（`x86_64-w64-mingw32-gcc` 与 `dlltool`）；ARM64 需要
  llvm-mingw（`aarch64-w64-mingw32-clang`）。
- 使用 `tools/build.py` 时上述交叉工具链与 `rustup target` 会自动下载/安装（`--no-bootstrap` 可关闭）。
- 构建 `cratestack-server` 不需要系统 SQLite、OpenSSL；TLS 走 `rustls`，SQLite 走 `sqlx` 的 `sqlite-bundled` 静态内嵌。
- 使用仓库自带 `tools/` 时可自动下载并解包交叉工具链（见下文「仓库自带交叉工具链」），
  不再要求手工安装 7z：解压 .7z 的 MinGW-w64 前，`tools/bootstrap.py` 会自动下载当前运行主机所需的
  7-Zip（Linux 为 `tools/7zip-linux/7zz`，Windows 为 `tools/7zip/7zr.exe`），系统 `7z` 仅为兜底。
- 打包只依赖 Python 3.9+ 标准库，不依赖系统 `zip` / `tar` / `sha256sum` / `stat` / `sed` /
  PowerShell 压缩命令或 `7z`；Linux 与 Windows 主机可为任意目标生成对应格式的发行包。

## 构建命令

~~~bash
# Linux glibc x86_64（本机构建）
cargo build --release --locked -p cratestack-server --target x86_64-unknown-linux-gnu

# Linux aarch64 glibc（交叉）
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
  cargo build --release --locked -p cratestack-server --target aarch64-unknown-linux-gnu

# Linux musl（两个架构都用 rust-lld 作 linker，避免 zig cc 注入重复的 _start）
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --release --locked -p cratestack-server --target x86_64-unknown-linux-musl
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --release --locked -p cratestack-server --target aarch64-unknown-linux-musl

# Windows x64（在 Windows 主机或 CI 的 windows-2022 runner 上）
cargo build --release --locked -p cratestack-server --target x86_64-pc-windows-gnu

# Windows ARM64（必须静态化 CRT 与 unwinder）
CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release --locked -p cratestack-server --target aarch64-pc-windows-gnullvm
~~~

打包核心是纯 Python 标准库脚本 `scripts/package.py`，`scripts/package.sh`（Linux / 跨平台入口）与
`scripts/package.ps1`（Windows / PowerShell 入口）只是转发参数的薄包装。Linux 与 Windows 主机都能
为任意目标打包：目标三元组含 `windows` 时产出 `.zip` 与 `cratestack-server.exe`，否则产出 `.tar.gz` 与
`cratestack-server`（在 Windows 主机打 Linux 包会强制写入可执行位 `0755`）。CI 工作流 `.github/workflows/release.yml` 已提供。手工打包：

~~~bash
# 默认从 target/<triple>/release/ 取二进制
scripts/package.sh x86_64-unknown-linux-gnu

# 交叉构建产物在别的目录时显式传路径
scripts/package.sh aarch64-unknown-linux-gnu target/aarch64-unknown-linux-gnu/release/cratestack-server

# Windows（PowerShell）打 Windows 目标
powershell -ExecutionPolicy Bypass -File scripts/package.ps1 x86_64-pc-windows-gnu

# Windows（PowerShell）打 Linux 目标（tar.gz）
powershell -ExecutionPolicy Bypass -File scripts/package.ps1 aarch64-unknown-linux-gnu target\aarch64-unknown-linux-gnu\release\cratestack-server
~~~

脚本行为：从 `Cargo.toml` 读 workspace 版本；按目标三元组是否含 `windows` 决定 `.exe` 后缀与 `zip` / `tar.gz`；
校验二进制新于源码与随包分发配置（防止「新配置 + 旧二进制」导致启动失败；源码遍历会跳过运行期生成的 `data/`、`logs/`、`target/`、`.git/`、`node_modules/` 目录以及不进入二进制的 `tests/` 目录）；生成发行目录并做密钥自检；
最后对 `dist/` 下所有压缩包重算 `SHA256SUMS`。
可用 `DIST_DIR` 环境变量改输出目录、用第二个参数或 `BINARY` 环境变量覆盖二进制路径；
交叉构建产物 mtime 失真时可用 `SKIP_BINARY_FRESHNESS_CHECK=1` 显式跳过新鲜度校验。

### 仓库自带交叉工具链（tools/）

不想手工安装交叉编译器时，用仓库自带的 `tools/` 脚本：
`tools/bootstrap.py` 按 `tools/manifest.json` 的 URL 与 sha256 下载并解包 zig / llvm-mingw /
MinGW-w64 / 7-Zip 到 `tools/<dest>/`（缓存与解包目录均不入库），
`tools/build.py` 构建前会自动调用 `bootstrap.py` 补齐缺失工具链，并对每个目标执行 `rustup target add`
（已安装则跳过），然后按三元组设置编译器 / linker / RUSTFLAGS 调用 `cargo build`，最后调用
`scripts/package.py` 打包；`--no-bootstrap` 可关闭自动准备。Windows 主机用 `tools/build.ps1`，
它探测 Python 后转发到 build.py（自动 bootstrap 由 build.py 完成）。打包不依赖系统 7z/zip/tar。
`tools/bootstrap.py`、`tools/build.py` 与 `scripts/package.py` 启动时会把标准输出/标准错误切换为 UTF-8
（`errors="replace"`），避免 Windows 重定向到文件或 CI 日志时因默认代码页导致中文输出触发
`UnicodeEncodeError`；在 Windows 主机后台构建时建议显式重定向 stdout/stderr 到日志文件并检查退出码。

~~~bash
python3 tools/build.py --list                       # 查看 6 个目标矩阵
python3 tools/bootstrap.py                          # 下载当前主机所需交叉工具链
python3 tools/build.py --target x86_64-unknown-linux-musl
python3 tools/build.py --all                        # 构建并打包全部目标
~~~

Windows（PowerShell）：`.\tools\build.ps1 -Target x86_64-pc-windows-gnu` 或 `.\tools\build.ps1 -All`。
工具版本、sha256、主机覆盖规则与完整用法见 [../../tools/README.md](../../tools/README.md)。
CI（`.github/workflows/release.yml`）仍用各平台 runner 原生工具链，不依赖 bootstrap 下载。

## 内存分配器策略

所有平台统一使用**系统默认分配器**：Linux glibc 使用 glibc malloc、Linux musl 使用 musl malloc、
Windows 使用 HeapAlloc。已移除可选的 jemalloc / mimalloc 全局分配器 feature 与构建变体，
避免交叉构建引入 C 工具链依赖、平台支持矩阵不一致和运行期调优成本。

内存峰值、碎片与 RSS 回落由应用侧治理承担：请求体流式读取、代理二进制回源流式落盘、
multipart 导入流式落盘、有界任务通道与 `[search].cache_max_entries = 512` 缓存上限。
构建与打包命令不再传递分配器 feature；产物不带 allocator 变体后缀。

系统层面可按部署环境调整（不属于二进制构建选项）：Linux glibc 可设
`MALLOC_ARENA_MAX=2~4` 缓解多 arena 高水位；Windows 默认 HeapAlloc，通过
`GET /api/system/memory` 观察 WorkingSetSize / PagefileUsage / PeakWorkingSetSize 的长期曲线。

## release profile

`Cargo.toml` 的 `[profile.release]` 已配置：

| 键 | 值 | 理由 |
| --- | --- | --- |
| `opt-level` | `3` | 吞吐优先 |
| `lto` | `"thin"` | 编译时间与体积的折中；`fat` 会让 CI 单次构建超过 20 分钟 |
| `codegen-units` | `4` | 配合 thin LTO 保留跨单元内联 |
| `strip` | `"symbols"` | 产物不含调试符号；需要排障时另出 `debug` 构建 |

**故意不设 `panic = "abort"`**：`CatchPanicLayer` 需要 unwind 才能兜住请求级 panic 并返回 500，
`abort` 会让单次请求 panic 直接终止整个进程。进程级 panic 仍由监控重启兜底，与 [deployment.md](deployment.md)
的进程拓扑不冲突。

实测体积（strip 生效后，`[profile.release]` 全量重建）：

| 目标 | 二进制 | 压缩包 |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu` | 34,197,264 B | 约 13.3 MB（tar.gz） |
| `aarch64-unknown-linux-gnu` | 30,944,648 B | 约 12.6 MB（tar.gz） |
| `x86_64-unknown-linux-musl` | 34,321,320 B | 约 13.4 MB（tar.gz） |
| `aarch64-unknown-linux-musl` | 30,050,944 B | 约 12.6 MB（tar.gz） |
| `x86_64-pc-windows-gnu` | 34,037,760 B | 约 13.6 MB（zip） |
| `aarch64-pc-windows-gnullvm` | 28,932,096 B | 约 12.3 MB（zip） |

## 产物布局

`scripts/package.py`（`package.sh` / `package.ps1` 同）的产出：

~~~text
dist/
  cratestack-{version}-{target}/
    cratestack-server                     # 可执行文件（Windows 为 cratestack-server.exe）
    config/default.toml            # 默认配置
    config/proxy-upstream-presets.example.toml
    migrations/                    # PostgreSQL 迁移
    migrations/sqlite/             # SQLite 迁移
    docs/                          # 文档快照
    README.md
    VERSION                        # 版本号、目标三元组与 git sha
  cratestack-{version}-{target}.tar.gz   # Linux
  cratestack-{version}-{target}.zip      # Windows
  SHA256SUMS                       # dist 下所有压缩包的 sha256
~~~

约束：

- 产物目录**不含** `data/`、`tmp/`、`exports/`、`config/local.toml`、`.env`、任何真实 token；脚本内置检查，命中即中止。
- `VERSION` 内容为 `<workspace version> <target triple> <git sha>`，用于问题定位。
- 压缩包内路径以 `cratestack-{version}-{target}/` 为根，解压即可运行，不写注册表、不装服务。
- **Web 管理端已内嵌在可执行文件里**：前端产物由 `crates/cratestack-api/build.rs` 在编译期转成
  `include_bytes!` 资源表，产物目录不需要也不包含 `web/dist`，解压启动后直接访问
  `http://<host>:8080/` 就是管理界面（`/api` 为接口、`/swagger-ui/` 为 Swagger UI）。
- **构建二进制前必须先构建前端**：`npm ci --prefix web && npm run build --prefix web`。
  缺少 `web/dist` 时 `build.rs` 只打印 `cargo:warning` 并生成空资源表，产物仍能编译与运行，
  但不含管理界面（根路径返回统一 JSON 404）。CI 的 `build-linux` / `build-windows` 已在
  `cargo build` 之前插入这两个步骤。
- Windows 产物不含 `.pdb`；需要符号另跑 `cargo build --release --config profile.release.strip=none`。

## 运行

~~~bash
# Linux
./cratestack-server

# 换端口与配置文件启动
./cratestack-server --port 18080 --config /etc/cratestack/config.toml

# 查看版本与生效配置（口令字段为 ***）
./cratestack-server --version
./cratestack-server --print-config

# Windows（PowerShell）
.\cratestack-server.exe
~~~

启动参数：配置文件按 `-c` / `--config` > `CRATESTACK_CONFIG` > `config/default.toml` 选定，
再叠加 `CRATESTACK_` 前缀环境变量，最后命令行覆盖少量启动项（`--host`、`--port`、`--mode`、
`--print-config`、`--version`、`--help`）。外部配置文件只需写要改的键，未写的键取内置默认值；
完整优先级与取值见 [../protocols/config.md](../protocols/config.md)。
`--worker-only` **尚未实现**，传入会因未知参数而启动失败（退出码 2）。

容器或 systemd 部署推荐用环境变量指定外部配置，避免依赖进程工作目录：

~~~bash
CRATESTACK_CONFIG=/etc/cratestack/config.toml ./cratestack-server
./cratestack-server --config /etc/cratestack/config.toml --port 18080
~~~

端口被占用时启动会直接失败并提示覆盖方式：

~~~text
监听 0.0.0.0:8080 失败：端口已被占用
配置来源：config/default.toml（默认路径）+ CRATESTACK_ 环境变量
可用 --port <端口> 或 CRATESTACK_SERVER__PORT=<端口> 覆盖，也可用 --host 换绑地址
排查占用进程：ss -ltnp 'sport = :8080'
指定外部配置文件：-c <路径> 或 CRATESTACK_CONFIG=<路径>
~~~

Windows 上「排查占用进程」一行改为 `netstat -ano | findstr :8080`，并在括号中附带 PowerShell 命令 `Get-NetTCPConnection -LocalPort 8080 | Select-Object OwningProcess`。

首启动行为：

- 数据库默认 SQLite（`database.url = "sqlite://data/cratestack.db"`），自动创建库文件与其父目录；用 PostgreSQL 时需先准备好库与账号，并以 `CRATESTACK_DATABASE__URL` 覆盖。
- 存储根 `storage.root` 默认 `./data`，相对**进程工作目录**；作为服务运行时建议改成绝对路径。
- 启动时会解析 `storage.root` 为绝对路径，并**自动创建** `cargo/`、`rustup/`、`imports/`、`exports/`、`tmp/` 五个子目录，随后打印「存储根目录就绪」。创建失败（如指向只读挂载点）时打印 `WARN` 并带上 `failed` 与 `hint` 字段，服务仍继续启动，但本地扫描的「重建元数据」与「存储对账」会返回 `409` + `40905`，「扫描收件箱」不受限。用 `CRATESTACK_STORAGE__ROOT=/abs/path` 可按部署覆盖。
- Windows 下建议把 `data` 放在数据盘（如 `D:\cratestack\data`），避免 `Program Files` 的写权限问题。

## CI 构建矩阵

仓库有两套工作流，质量门命令完全一致：

| 工作流 | 触发 | 作业 | 作用 |
| --- | --- | --- | --- |
| `.github/workflows/ci.yml` | `pull_request`、推送到 `main`、手动 `workflow_dispatch` | `check`、`sqlite` | 主干与合并请求的质量门（PostgreSQL 与 SQLite 双后端），防止回归只在发版时才暴露 |
| `.github/workflows/release.yml` | 推送 `v*` tag、手动 `workflow_dispatch` | `check`、`sqlite`、`build-linux`、`build-windows`、`publish` | 质量门（双后端）+ 六目标发行包 |

`ci.yml` 在 `main` 上使用 `concurrency` 取消同一分支的过期运行。`release.yml` 在推送 `v*` tag（或手动 `workflow_dispatch`）时执行五个作业：

| 作业 | runner | 覆盖目标 | 说明 |
| --- | --- | --- | --- |
| `check` | `ubuntu-24.04` + `postgres:17` service | — | 前端 typecheck / 单元测试 / 构建 / 体积预算 / 样式与 i18n 检查，格式化、clippy、PostgreSQL 全量测试 |
| `sqlite` | `ubuntu-24.04` | — | SQLite 全量测试（`CRATESTACK_TEST_BACKEND=sqlite`，每个用例独立临时库文件） |
| `build-linux` | `ubuntu-24.04` | 4 个 Linux 目标 | 安装 `gcc-aarch64-linux-gnu` 与 `musl-tools`；`cargo build` 前先 `npm ci` + `npm run build` |
| `build-windows` | `windows-2022` | `x86_64-pc-windows-gnu`、`aarch64-pc-windows-gnullvm` | 安装 Python 3.12（`actions/setup-python`，打包脚本需要）；使用 runner 自带的 MinGW-w64 与 LLVM；`cargo build` 前先 `npm ci` + `npm run build` |
| `publish` | `ubuntu-24.04` | — | 汇总产物、重算 `SHA256SUMS`、发布 Release |

校验作业内容：

0. 前端质量门：`npm ci --prefix web`、`npm run typecheck --prefix web`、
   `npm run test --prefix web`（Vitest 单元测试）、`npm run build --prefix web`、
   `npm run check:bundle --prefix web`（入口 `< 500 KiB`、任意分包 `< 1000 KiB`、
   入口静态依赖合计 `< 1600 KiB` 且 gzip `< 500 KiB`）、
   `npm run check:styles --prefix web`、`node scripts/check-i18n-keys.mjs`。
1. `cargo fmt --all --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`：`check` 作业跑 PostgreSQL service 容器，`sqlite` 作业跑
   `CRATESTACK_TEST_BACKEND=sqlite` 的 SQLite 全量测试；两个作业均设置 `CRATESTACK_TEST_REQUIRE_DB=1`，
   数据库不可用或迁移失败时测试必须失败而不是跳过。

## 本地交叉验证

仓库已提供 `tools/` 自动准备交叉工具链（见上文「仓库自带交叉工具链」）；下表说明这些做法背后的约束，
便于排查构建问题或在没有 `tools/` 的环境中手工验证：

| 目标 | 关键做法 | 已知限制 |
| --- | --- | --- |
| Linux gnu 两架构 | `zig cc` 作 C 编译器与链接器，经 `tools/.wrappers/` 适配器改写目标与链接参数 | zig 需可写缓存目录（`ZIG_GLOBAL_CACHE_DIR`）；适配器会丢弃 `--fix-cortex-a53-843419` 与 `--no-fix-cortex-a53-843419`（zig 的链接器两者都不认），且必须展开 rustc 的 `@response-file` 才能过滤 |
| Linux musl 两架构 | `zig cc` 编译 C 依赖，**linker 必须换成 `rust-lld`** | 用 `zig cc` 链接会报 `duplicate symbol: _start` |
| `x86_64-pc-windows-gnu` | 必须用真 MinGW-w64 `gcc` + `dlltool`；Linux 主机交叉时用 llvm-mingw，并补 `libgcc.a` / `libgcc_eh.a` 替身 | `cargo zigbuild` **不可用**：zig 的 `dlltool` 生成的 import lib 与 MinGW 布局不符，链接期报 `unable to find dynamic system library "libpthread.a"`；直接拿 llvm-mingw 链接会报 `unable to find library -lgcc_eh` / `undefined symbol: _Unwind_Resume` |
| `aarch64-pc-windows-gnullvm` | llvm-mingw 的 `aarch64-w64-mingw32-clang`，加 `-C target-feature=+crt-static`，并把静态 `libunwind.a` 放在链接搜索路径最前 | 只写 `-lunwind` 或 `-l:libunwind.a` 无效，仍会链接 `libunwind.dll` |

所有目标都必须显式指定归档器（`AR_<target>` / `RANLIB_<target>`）：cc-rs 对非 wasm / android 目标
不会去 `PATH` 里搜索 `llvm-ar`，只认裸名 `ar` / `ranlib`，缺失时报
`error occurred in cc-rs: failed to find tool "ar": program not found`。
`tools/build.py` 对 Linux 目标用 `zig ar` / `zig ranlib`，对 Windows 目标用各工具链自带的带前缀归档器。

`tools/build.py` 已把上表的做法固化成代码：`--target <triple>` 即可完成对应目标的构建与打包，
不需要手工拼 `CC_*` / `CARGO_TARGET_*_LINKER` / `RUSTFLAGS`。

正式发布产物一律来自 CI；本地交叉只用于冒烟验证。GNU 与 MSVC 的 Windows 产物 ABI 相容但**不可互换**，
同一部署不要混用。

## 验证清单

发布前必须逐项确认：

1. 打包脚本已通过二进制新鲜度校验（或显式设置 `SKIP_BINARY_FRESHNESS_CHECK=1`），且发行包内可执行文件与 `VERSION` 中的 workspace 版本一致；`cratestack-server --version` 输出 `cratestack-server <workspace 版本>`。
2. 空目录首启动：自动建库（SQLite）、自动建迁移表、`GET /api/health` 返回 200。
3. `GET /api/openapi.json` 返回 102 条路径，Swagger UI 可打开。
4. 迁移幂等：连续启动两次，第二次日志 `数据库迁移完成 applied=0`。
5. 产物目录 `find . -name '*.pem' -o -name '*.key' -o -name 'local.toml'` 无命中。
6. Linux 产物 `file` 判定与声明一致：gnu 为 `dynamically linked`，musl 为 `statically linked`。
7. Linux gnu 产物的最高 `GLIBC_*` 符号版本不超过声明的 2.30。
8. Windows 产物导入表只含系统 DLL（见「支持平台」），不出现 `libunwind.dll` 等第三方运行库。
9. 端到端发布链路：`PUT /api/cargo/{registry}/api/v1/crates/new` 成功后，
   `GET /api/cargo/{registry}/api/v1/crates/{crate}/{version}/download` 返回 200 且字节一致。
10. Windows 产物在 Win10 与 Win11 各跑一次上述 1 到 5 项。
