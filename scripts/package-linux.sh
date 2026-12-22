#!/usr/bin/env bash
# 构建 Linux amd64 发布包。布局与更新器约定一致：ZIP 根目录为 SoarA/，内含可执行文件 soara。
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CPU_ARCH="${1:-$(uname -m)}"
case "$CPU_ARCH" in
  amd64|x86_64) CPU_ARCH=x86_64; RUST_TARGET=x86_64-unknown-linux-gnu ;;
  *) printf 'Use amd64 or x86_64.\n' >&2; exit 2 ;;
esac
WORKSPACE_VERSION="$(python3 -I -c 'import pathlib,re,sys;print(re.search(r"(?m)^version = \"([^\"]+)\"",pathlib.Path(sys.argv[1]).read_text()).group(1))' "$PROJECT_ROOT/Cargo.toml")"
if [[ "${2:-}" != --no-build ]]; then
  cargo build --manifest-path "$PROJECT_ROOT/Cargo.toml" --release -p soara --locked --target "$RUST_TARGET"
fi
EXECUTABLE="$PROJECT_ROOT/target/$RUST_TARGET/release/soara"
if [[ ! -x "$EXECUTABLE" && "$CPU_ARCH" == "$(uname -m)" && -x "$PROJECT_ROOT/target/release/soara" ]]; then
  EXECUTABLE="$PROJECT_ROOT/target/release/soara"
fi
[[ -x "$EXECUTABLE" ]] || { printf 'Missing executable: %s\n' "$EXECUTABLE" >&2; exit 1; }
PACKAGE_ROOT="$PROJECT_ROOT/target/package"
mkdir -p "$PACKAGE_ROOT"
VARIANT_METADATA="$(mktemp "$PACKAGE_ROOT/.variant-check-$CPU_ARCH-XXXXXX")"
trap 'rm -f "$VARIANT_METADATA"' EXIT
"$EXECUTABLE" --write-build-variant "$VARIANT_METADATA"
BUILT_VARIANT="$(<"$VARIANT_METADATA")"
if [[ "$BUILT_VARIANT" != ratatui ]]; then
  printf 'Built UI variant %s does not match requested variant ratatui.\n' "$BUILT_VARIANT" >&2
  exit 1
fi
STAGING_DIR="$(mktemp -d "$PACKAGE_ROOT/linux-$CPU_ARCH-XXXXXX")"
BUNDLE="$STAGING_DIR/SoarA"
mkdir -p "$BUNDLE"
cp "$EXECUTABLE" "$BUNDLE/soara"
chmod 755 "$BUNDLE/soara"
cp "$PROJECT_ROOT/LICENSE" "$BUNDLE/LICENSE"
cp "$PROJECT_ROOT/crates/tdx/LICENSE" "$BUNDLE/gotdx-LICENSE.txt"
cp "$PROJECT_ROOT/README.md" "$BUNDLE/README.md"
RELEASE_LABEL="${SOARA_TAG:-v${WORKSPACE_VERSION}}"
RELEASE_LABEL="${RELEASE_LABEL//\//-}"
ARCHIVE="$PACKAGE_ROOT/SoarA-linux-ratatui-release-$RELEASE_LABEL-$CPU_ARCH.zip"
if [[ -e "$ARCHIVE" ]]; then
  printf 'Archive exists: %s. Move it before packaging again.\n' "$ARCHIVE" >&2
  exit 1
fi
(cd "$STAGING_DIR" && zip -q -r -X "$ARCHIVE" SoarA)
printf 'Bundle: %s\nArchive: %s\n' "$BUNDLE" "$ARCHIVE"
