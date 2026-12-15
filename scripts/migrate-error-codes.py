#!/usr/bin/env python3
"""错误码变体迁移脚本：把 ErrorCode::<别名> 收敛为同码的规范变体。

数据源：crates/rsp-common/src/error/code.rs 的 error_codes! 宏中 `aliases` 表
（`别名 => 规范变体`）。默认只打印将要发生的替换（dry-run），加 --write 才写回文件。
用法：
  python3 scripts/migrate-error-codes.py --check   # 列出仍使用别名的调用点
  python3 scripts/migrate-error-codes.py --write   # 原地替换为规范变体
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CODE_RS = ROOT / "crates/rsp-common/src/error/code.rs"
ALIAS_LINE = re.compile(r"^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=>\s*([A-Za-z_][A-Za-z0-9_]*)\s*\(")
SKIP_DIRS = {".git", "target", "node_modules", ".idea", ".vscode", "dist"}


def load_aliases() -> dict[str, str]:
    text = CODE_RS.read_text(encoding="utf-8")
    # macro_rules! 定义里也有 aliases {，这里取最后一处（真正的 error_codes! 调用）。
    start = text.rindex("aliases {")
    end = text.index("}", start)
    aliases: dict[str, str] = {}
    for line in text[start:end].splitlines():
        m = ALIAS_LINE.match(line)
        if m:
            aliases[m.group(1)] = m.group(2)
    if not aliases:
        raise SystemExit("未在 code.rs 的 aliases 表中找到任何别名")
    return aliases


def iter_rs_files() -> list[Path]:
    out: list[Path] = []
    for path in ROOT.rglob("*.rs"):
        if any(part in SKIP_DIRS for part in path.parts):
            continue
        out.append(path)
    return sorted(out)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--check", action="store_true", help="只检查并列出仍使用别名的调用点（默认）")
    group.add_argument("--write", action="store_true", help="原地替换 ErrorCode::别名 为 ErrorCode::规范变体")
    args = parser.parse_args()

    aliases = load_aliases()
    pattern = re.compile(r"ErrorCode::([A-Za-z_][A-Za-z0-9_]*)")
    total = 0
    changed: dict[str, int] = {}

    for path in iter_rs_files():
        if path == CODE_RS:
            continue
        text = path.read_text(encoding="utf-8")
        hits: list[tuple[str, str]] = []
        for m in pattern.finditer(text):
            name = m.group(1)
            if name in aliases:
                hits.append((name, aliases[name]))
        if not hits:
            continue
        for alias, canonical in hits:
            total += 1
            changed[alias] = changed.get(alias, 0) + 1
            print(f"{path.relative_to(ROOT)}: ErrorCode::{alias} -> ErrorCode::{canonical}")
        if args.write:
            def repl(m: re.Match[str]) -> str:
                name = m.group(1)
                return f"ErrorCode::{aliases.get(name, name)}"
            path.write_text(pattern.sub(repl, text), encoding="utf-8")

    if total == 0:
        print("未发现使用别名变体的调用点（已全部收敛为规范变体）。")
        return 0
    print(f"共 {total} 处别名调用，涉及 {len(changed)} 个别名变体。")
    if not args.write:
        print("dry-run：未写回文件；确认后加 --write 执行替换。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
