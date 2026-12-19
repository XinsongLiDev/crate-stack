# RSP Manager 跨平台构建编排（Windows 主机入口）。
#
# 首次运行会由 build.py 自动调用 bootstrap.py 下载并校验本主机缺失的交叉工具链，
# 以及自动补充缺失的 rustup target；随后调用 scripts/package.py 打包。
# 用法（PowerShell）：
#   .\tools\build.ps1 -List
#   .\tools\build.ps1 -Target x86_64-pc-windows-gnu
#   .\tools\build.ps1 -All
#   .\tools\build.ps1 -Target x86_64-pc-windows-gnu -NoBootstrap
#
param(
  [string]$Target = "",
  [switch]$All,
  [switch]$List,
  [ValidateSet("release", "debug")][string]$Profile = "release",
  [switch]$NoPackage,
  [switch]$NoBootstrap,
  [string]$HostKey = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $Root

$Python = (Get-Command python -ErrorAction SilentlyContinue).Source
if (-not $Python) { $Python = (Get-Command python3 -ErrorAction SilentlyContinue).Source }
if (-not $Python) { throw "需要 Python 3.9+（python 或 python3 需在 PATH 中）" }

$ArgsList = @("tools\build.py")
if ($Target) { $ArgsList += @("--target", $Target) }
if ($All) { $ArgsList += "--all" }
if ($List) { $ArgsList += "--list" }
$ArgsList += @("--profile", $Profile)
if ($NoPackage) { $ArgsList += "--no-package" }
if ($NoBootstrap) { $ArgsList += "--no-bootstrap" }
if ($HostKey) { $ArgsList += @("--host", $HostKey) }

& $Python @ArgsList
if ($LASTEXITCODE -ne 0) { throw "build.py 失败，退出码 $LASTEXITCODE" }
