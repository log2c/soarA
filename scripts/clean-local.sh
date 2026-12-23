#!/usr/bin/env bash
# 回收本地 Cargo 构建占用的磁盘空间；始终保留 target/vscode（隔离运行的数据目录）。
#   默认：保留 target/debug 以便继续快速增量构建，删除 release、交叉目标、打包产物与 incremental 缓存。
#   --all：连 target/debug 一并删除，下次构建将从头编译。
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$PROJECT_ROOT/target}"
MODE=default
case "${1:-}" in
  '') ;;
  --all) MODE=all ;;
  *) printf 'Usage: clean-local.sh [--all]\n' >&2; exit 2 ;;
esac

[[ -d "$TARGET_DIR" ]] || { printf 'Nothing to clean: %s\n' "$TARGET_DIR"; exit 0; }
printf 'Before: %s\n' "$(du -sh "$TARGET_DIR" | cut -f1)"

shopt -s nullglob dotglob
for entry in "$TARGET_DIR"/*; do
  case "$(basename "$entry")" in
    vscode) continue ;;
    debug) [[ "$MODE" == all ]] || { rm -rf -- "$entry"/incremental; continue; } ;;
  esac
  rm -rf -- "$entry"
done

printf 'After:  %s\n' "$(du -sh "$TARGET_DIR" | cut -f1)"
