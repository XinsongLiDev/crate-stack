# RSP Manager 发行包打包脚本（Windows / PowerShell）。
#
# 用法：
#   powershell -ExecutionPolicy Bypass -File scripts/package.ps1 <target-triple> [二进制路径]
#
# 例：
#   scripts/package.ps1 x86_64-pc-windows-gnu
#   scripts/package.ps1 aarch64-pc-windows-gnullvm target\aarch64-pc-windows-gnullvm\release\rsp-server.exe
#
# 产物写入 dist\：发行目录 + zip + SHA256SUMS，与 package.sh 保持同名同结构。
param(
  [Parameter(Mandatory = $true)][string]$Triple,
  [string]$Binary = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $Root

$DistDir = if ($env:DIST_DIR) { $env:DIST_DIR } else { "dist" }
$Version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.*)"$' | Select-Object -First 1).Matches.Groups[1].Value
if (-not $Version) { throw "无法从 Cargo.toml 读取 workspace 版本" }

$ExeSuffix = if ($Triple -like "*windows*") { ".exe" } else { "" }
if (-not $Binary) { $Binary = "target\$Triple\release\rsp-server$ExeSuffix" }
if (-not (Test-Path $Binary)) {
  throw "找不到二进制：$Binary（先执行 cargo build --release --target $Triple -p rsp-server）"
}

# 二进制必须比源码与随包分发配置更新，否则会出现「新配置 + 旧二进制」的启动失败。
# 可用 SKIP_BINARY_FRESHNESS_CHECK=1 显式跳过（交叉构建产物 mtime 失真时使用）。
if ($env:SKIP_BINARY_FRESHNESS_CHECK -ne "1") {
  $BinaryMtime = (Get-Item $Binary).LastWriteTimeUtc
  $Tracked = git ls-files -- crates apps Cargo.toml Cargo.lock config migrations
  $Tracked += @("README.md")
  $Stale = $Tracked | Where-Object { (Get-Item $_).LastWriteTimeUtc -gt $BinaryMtime } | Select-Object -First 1
  # 前端产物在编译期被打进二进制（crates/rsp-api/build.rs），且不随仓库提交，
  # 因此 git ls-files 覆盖不到：单独比较 web/dist 的最新 mtime。
  if (-not $Stale -and (Test-Path "web\dist")) {
    $Stale = Get-ChildItem -Path "web\dist" -Recurse -File |
      Where-Object { $_.LastWriteTimeUtc -gt $BinaryMtime } |
      Select-Object -First 1 -ExpandProperty FullName
  }
  if ($Stale) {
    throw "二进制过期：$Binary 早于 $Stale，请先执行 cargo build --release --locked --target $Triple -p rsp-server。如确认二进制内容正确（例如交叉构建 mtime 失真），可设置 SKIP_BINARY_FRESHNESS_CHECK=1 跳过此检查"
  }
  if (-not (Test-Path "web\dist")) {
    Write-Warning "未找到 web/dist，产物不含 Web 管理端（先执行 npm run build --prefix web 再重新编译）"
  }
}

$PkgName = "rsp-manager-$Version-$Triple"
$PkgDir = Join-Path $DistDir $PkgName
if (Test-Path $PkgDir) { Remove-Item -Recurse -Force $PkgDir }
New-Item -ItemType Directory -Force -Path $PkgDir | Out-Null

Copy-Item $Binary (Join-Path $PkgDir "rsp-server$ExeSuffix")
New-Item -ItemType Directory -Force -Path (Join-Path $PkgDir "config") | Out-Null
Copy-Item "config\default.toml" (Join-Path $PkgDir "config")
Copy-Item "config\proxy-upstream-presets.example.toml" (Join-Path $PkgDir "config")
New-Item -ItemType Directory -Force -Path (Join-Path $PkgDir "migrations\sqlite") | Out-Null
Copy-Item "migrations\*.sql" (Join-Path $PkgDir "migrations")
Copy-Item "migrations\sqlite\*.sql" (Join-Path $PkgDir "migrations\sqlite")
New-Item -ItemType Directory -Force -Path (Join-Path $PkgDir "docs") | Out-Null
Copy-Item "docs\*" (Join-Path $PkgDir "docs") -Recurse
Copy-Item "README.md" $PkgDir

$GitSha = if (Get-Command git -ErrorAction SilentlyContinue) { (git rev-parse --short HEAD) } else { "unknown" }
Set-Content -Path (Join-Path $PkgDir "VERSION") -Value "$Version $Triple $GitSha" -NoNewline

# 发行包不得携带运行态数据、真实配置与密钥。
$Forbidden = Get-ChildItem -Path $PkgDir -Recurse -File | Where-Object {
  $_.Name -like "*.pem" -or $_.Name -like "*.key" -or $_.Name -eq "local.toml" -or $_.Name -eq ".env"
}
if ($Forbidden) { throw "发行目录包含不应发布的文件：$($Forbidden.FullName -join ', ')" }

$ArchivePath = Join-Path $DistDir "$PkgName.zip"
if (Test-Path $ArchivePath) { Remove-Item -Force $ArchivePath }
Compress-Archive -Path $PkgDir -DestinationPath $ArchivePath -CompressionLevel Optimal

# SHA256SUMS 汇总 dist 下所有压缩包，按文件名排序保证可重复。
$Archives = Get-ChildItem -Path $DistDir -File | Where-Object { $_.Name -like "*.zip" -or $_.Name -like "*.tar.gz" } | Sort-Object Name
$Lines = foreach ($Item in $Archives) {
  $Hash = (Get-FileHash -Algorithm SHA256 -Path $Item.FullName).Hash.ToLowerInvariant()
  "$Hash  $($Item.Name)"
}
Set-Content -Path (Join-Path $DistDir "SHA256SUMS") -Value $Lines

Write-Host "已生成 $ArchivePath"
$Lines | Where-Object { $_ -like "*$PkgName.zip" }
