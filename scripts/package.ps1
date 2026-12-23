# CrateStack 发行包打包脚本（Windows / PowerShell 入口）。
#
# 用法：
#   powershell -ExecutionPolicy Bypass -File scripts/package.ps1 <target-triple> [二进制路径]
#
# 例：
#   powershell -ExecutionPolicy Bypass -File scripts/package.ps1 x86_64-pc-windows-gnu
#   powershell -ExecutionPolicy Bypass -File scripts/package.ps1 aarch64-unknown-linux-gnu target\aarch64-unknown-linux-gnu\release\cratestack-server
#
# 实际打包由 scripts/package.py 完成（仅依赖 Python 3.9+ 标准库，不依赖 PowerShell 压缩命令或系统 7z/zip/tar）。
# 目标是否含 windows 决定二进制后缀与归档格式（zip / tar.gz），与主机平台无关。
param(
  [Parameter(Mandatory = $true)][string]$Triple,
  [string]$Binary = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $Root

$PythonCommand = Get-Command python -ErrorAction SilentlyContinue
if (-not $PythonCommand) { $PythonCommand = Get-Command python3 -ErrorAction SilentlyContinue }
if (-not $PythonCommand) { throw "需要 Python 3.9+（python 或 python3 需在 PATH 中）" }
$Python = $PythonCommand.Source

$ArgsList = @("scripts\package.py", $Triple)
if ($Binary) { $ArgsList += $Binary }
& $Python @ArgsList
if ($LASTEXITCODE -ne 0) { throw "package.py 失败，退出码 $LASTEXITCODE" }
