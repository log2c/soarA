#!/usr/bin/env bash
# 构建终端 macOS 包。每次在新 staging 目录工作，避免覆盖运行中的应用。
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ $# -gt 0 ]]; then
  CPU_ARCH="$1"
  shift
else
  CPU_ARCH="$(uname -m)"
fi
VARIANT=ratatui
VARIANT_SET=0
NO_BUILD=0
for ARGUMENT in "$@"; do
  case "$ARGUMENT" in
    ratatui|gpui-kit)
      [[ "$VARIANT_SET" -eq 0 ]] || { printf 'Specify the UI variant only once.\n' >&2; exit 2; }
      VARIANT="$ARGUMENT"
      VARIANT_SET=1
      ;;
    --no-build)
      [[ "$NO_BUILD" -eq 0 ]] || { printf 'Specify --no-build only once.\n' >&2; exit 2; }
      NO_BUILD=1
      ;;
    *) printf 'Usage: package-macos.sh [arm64|x86_64] [ratatui|gpui-kit] [--no-build]\n' >&2; exit 2 ;;
  esac
done
case "$CPU_ARCH" in
  arm64|aarch64) CPU_ARCH=arm64; RUST_TARGET=aarch64-apple-darwin ;;
  x86_64|amd64) CPU_ARCH=x86_64; RUST_TARGET=x86_64-apple-darwin ;;
  *) printf 'Use arm64 or x86_64.\n' >&2; exit 2 ;;
esac
if [[ "$VARIANT" == gpui-kit && "$CPU_ARCH" != arm64 ]]; then
  printf 'GPUI Kit macOS packages are supported only on arm64.\n' >&2
  exit 2
fi
WORKSPACE_VERSION="$(python3 -I -c 'import pathlib,re,sys;print(re.search(r"(?m)^version = \"([^\"]+)\"",pathlib.Path(sys.argv[1]).read_text()).group(1))' "$PROJECT_ROOT/Cargo.toml")"
CARGO_BUILD_ARGS=(--manifest-path "$PROJECT_ROOT/Cargo.toml" --release -p soara --locked --target "$RUST_TARGET")
if [[ "$VARIANT" == gpui-kit ]]; then
  CARGO_BUILD_ARGS+=(--no-default-features --features ui-gpui-kit)
fi
if [[ "$NO_BUILD" -eq 0 ]]; then
  cargo build "${CARGO_BUILD_ARGS[@]}"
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
if [[ "$BUILT_VARIANT" != "$VARIANT" ]]; then
  printf 'Built UI variant %s does not match requested variant %s.\n' "$BUILT_VARIANT" "$VARIANT" >&2
  exit 1
fi
STAGING_DIR="$(mktemp -d "$PACKAGE_ROOT/macos-$CPU_ARCH-XXXXXX")"
BUNDLE="$STAGING_DIR/SoarA.app"
mkdir -p "$BUNDLE/Contents/MacOS" "$BUNDLE/Contents/Resources"
# current_exe() must remain a real binary inside the bundle: it is copied as
# the detached update helper. The updater restarts Contents/MacOS/SoarA; that
# launcher routes Ratatui to Terminal and starts GPUI Kit directly.
cp "$EXECUTABLE" "$BUNDLE/Contents/MacOS/soara-bin"
python3 -I - "$BUNDLE/Contents/MacOS/SoarA" "$VARIANT" <<'PY'
import pathlib, sys
script = r'''#!/bin/bash
set -euo pipefail
BINARY="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/soara-bin"
APP_VARIANT='__VARIANT__'

# Helpers and noninteractive CLI operations must never open Terminal.
if [[ "${1:-}" == --apply-update ]]; then
  exec "$BINARY" "$@"
fi
for argument in "$@"; do
  case "$argument" in
    --help|-h|--check|--import-legacy) exec "$BINARY" "$@" ;;
  esac
done

# GPUI Kit is an app UI and launches directly; Ratatui needs a terminal.
if [[ "$APP_VARIANT" == gpui-kit ]]; then
  exec "$BINARY" "$@"
fi
if [[ -t 0 && -t 1 ]]; then
  exec "$BINARY" "$@"
fi

# Pass values as argv to AppleScript, never interpolate them into its source.
# Quote each shell word separately, including empty arguments and the cwd.
# Updater restarts arrive here with stdio deliberately set to /dev/null.
exec /usr/bin/osascript - "$PWD" "$BINARY" "$@" <<'APPLESCRIPT'
on run argv
    set commandText to "cd -- " & quoted form of (item 1 of argv) & " && exec"
    repeat with wordIndex from 2 to count of argv
        set commandText to commandText & " " & quoted form of (item wordIndex of argv)
    end repeat
    tell application "Terminal"
        do script ("/bin/bash -c " & quoted form of commandText)
        activate
    end tell
end run
APPLESCRIPT
'''
pathlib.Path(sys.argv[1]).write_text(script.replace('__VARIANT__', sys.argv[2]))
PY
chmod 755 "$BUNDLE/Contents/MacOS/SoarA" "$BUNDLE/Contents/MacOS/soara-bin"
cp "$PROJECT_ROOT/LICENSE" "$BUNDLE/Contents/Resources/LICENSE"
cp "$PROJECT_ROOT/crates/tdx/LICENSE" "$BUNDLE/Contents/Resources/gotdx-LICENSE.txt"
cp "$PROJECT_ROOT/assets/icons/icon-runtime.png" "$BUNDLE/Contents/Resources/icon-runtime.png"
cp "$PROJECT_ROOT/assets/icons/tray-runtime.png" "$BUNDLE/Contents/Resources/tray-runtime.png"
ICONSET="$STAGING_DIR/SoarA.iconset"
mkdir -p "$ICONSET"
for ICON_SIZE in 16 32 128 256 512; do
  sips -z "$ICON_SIZE" "$ICON_SIZE" "$PROJECT_ROOT/assets/icons/icon-runtime.png" --out "$ICONSET/icon_${ICON_SIZE}x${ICON_SIZE}.png" >/dev/null
 done
iconutil -c icns "$ICONSET" -o "$BUNDLE/Contents/Resources/SoarA.icns"
SEMANTIC_VERSION="${WORKSPACE_VERSION%%-*}"
BUILD_VERSION="${SOARA_BUILD_NUMBER:-7}"
python3 -I - "$BUNDLE/Contents/Info.plist" "$SEMANTIC_VERSION" "$BUILD_VERSION" "$WORKSPACE_VERSION" "$VARIANT" <<'PY'
import plistlib,sys
metadata = {
    'CFBundleDevelopmentRegion':'en', 'CFBundleExecutable':'SoarA',
    'CFBundleIdentifier':'com.soara.app', 'CFBundleName':'SoarA',
    'CFBundleDisplayName':'soarA', 'CFBundlePackageType':'APPL',
    'CFBundleShortVersionString':sys.argv[2], 'CFBundleVersion':sys.argv[3],
    'SoarAVersion':sys.argv[4], 'CFBundleIconFile':'SoarA.icns',
    'LSMinimumSystemVersion':'12.0',
}
if sys.argv[5] == 'gpui-kit':
    # GPUI Kit is a tray-first desktop app. LSUIElement keeps a floating-only
    # launch out of the Dock; the UI switches to Regular while a normal window is visible.
    # Launch the real binary instead of the shell launcher: a wrapper that
    # execs the binary leaves AppKit without a LaunchServices app context, so
    # macOS never lays out the menu bar status item and the tray stays hidden.
    metadata.update({
        'CFBundleExecutable':'soara-bin',
        'LSUIElement':True, 'NSHighResolutionCapable':True,
        'NSPrincipalClass':'NSApplication',
    })
with open(sys.argv[1], 'wb') as stream:
    plistlib.dump(metadata,stream)
PY
plutil -lint "$BUNDLE/Contents/Info.plist"
codesign --force --sign - "$BUNDLE/Contents/MacOS/soara-bin"
codesign --force --sign - "$BUNDLE"
codesign --verify --deep --strict "$BUNDLE"
RELEASE_LABEL="${SOARA_TAG:-v${WORKSPACE_VERSION}}"
RELEASE_LABEL="${RELEASE_LABEL//\//-}"
ARCHIVE="$PACKAGE_ROOT/SoarA-macos-$VARIANT-release-$RELEASE_LABEL-$CPU_ARCH.zip"
if [[ -e "$ARCHIVE" ]]; then
  printf 'Archive exists: %s. Move it before packaging again.\n' "$ARCHIVE" >&2
  exit 1
fi
# The updater accepts only SoarA.app/ entries; AppleDouble/__MACOSX
# resource-fork entries would make the release archive fail validation.
ditto -c -k --norsrc --noextattr --keepParent "$BUNDLE" "$ARCHIVE"
printf 'Bundle: %s\nArchive: %s\n' "$BUNDLE" "$ARCHIVE"
