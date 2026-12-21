#!/usr/bin/env bash
# 安装 soarA 并把 `soara` 命令放到终端 PATH 中（macOS / Linux）。
set -euo pipefail

REPO="${SOARA_REPO:-log2c/soarA}"
TAG="${SOARA_VERSION:-}"
ARCHIVE=""
PREFIX=""
VARIANT="ratatui"
usage() {
  cat <<'EOF'
用法: install.sh [--tag <vX.Y.Z>] [--variant ratatui|gpui-kit] [--from <ZIP 路径>] [--prefix <命令目录>]

默认从 GitHub Releases 下载当前系统对应的 Ratatui 发布包：
  macOS:  SoarA.app 安装到 ~/Applications/SoarA.app，并创建 soara 命令
  Linux:  SoarA/ 安装到 ~/.local/share/soarA/SoarA，并创建 soara 命令

--tag      指定发布标签（默认取最新发布）
--variant  选择 ratatui 或 gpui-kit（默认 ratatui；gpui-kit 仅支持 macOS arm64）
--from     使用本地 ZIP 包安装，不访问网络
--prefix   指定存放 soara 命令的目录（默认选择 PATH 中可写目录）
EOF
}

die() { printf 'install error: %s\n' "$*" >&2; exit 1; }

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag)
      [[ $# -ge 2 ]] || die "--tag 需要参数"
      TAG="$2"; shift 2 ;;
    --from)
      [[ $# -ge 2 ]] || die "--from 需要 ZIP 路径"
      ARCHIVE="$2"; shift 2 ;;
    --variant)
      [[ $# -ge 2 ]] || die "--variant 需要 ratatui 或 gpui-kit"
      VARIANT="$2"; shift 2 ;;
    --prefix)
      [[ $# -ge 2 ]] || die "--prefix 需要目录"
      PREFIX="$2"; shift 2 ;;
    -h|--help)
      usage; exit 0 ;;
    *)
      die "未知参数: $1" ;;
  esac
done
[[ "$VARIANT" == ratatui || "$VARIANT" == gpui-kit ]] || die "--variant 必须是 ratatui 或 gpui-kit"

OS="$(uname -s)"
ARCH="$(uname -m)"
case "$OS" in
  Darwin)
    PLATFORM=macos
    case "$ARCH" in
      arm64) ASSET_ARCH=arm64 ;;
      *) die "当前仅提供 macOS arm64 发布包（检测到 $ARCH）" ;;
    esac
    ;;
  Linux)
    PLATFORM=linux
    case "$ARCH" in
      x86_64|amd64) ASSET_ARCH=x86_64 ;;
      *) die "当前仅提供 Linux amd64 发布包（检测到 $ARCH）" ;;
    esac
    ;;
  *) die "仅支持 macOS 与 Linux（检测到 $OS）" ;;
esac
[[ "$VARIANT" != gpui-kit || "$PLATFORM" == macos ]] || die "GPUI Kit 安装包仅支持 macOS arm64；Linux 请使用 --variant ratatui"

command -v curl >/dev/null 2>&1 || die "需要 curl"
if [[ "$PLATFORM" == macos ]]; then
  command -v ditto >/dev/null 2>&1 || die "需要 ditto"
else
  command -v unzip >/dev/null 2>&1 || die "需要 unzip（例如: sudo apt-get install unzip）"
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/soara-install.XXXXXX")"
cleanup() { rm -rf -- "$WORK"; }
trap cleanup EXIT

if [[ -z "$ARCHIVE" ]]; then
  if [[ -z "$TAG" ]]; then
    releases_json="$WORK/releases.json"
    curl -fsSL --retry 3 "https://api.github.com/repos/$REPO/releases?per_page=20" -o "$releases_json" \
      || die "无法查询 GitHub Releases（可用 --tag 或 --from 指定）"
    TAG="$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$releases_json" | head -n1)"
  fi
  [[ -n "$TAG" ]] || die "未找到可用的发布版本"
  ASSET="SoarA-${PLATFORM}-${VARIANT}-release-${TAG}-${ASSET_ARCH}.zip"
  URL="https://github.com/$REPO/releases/download/$TAG/$ASSET"
  ARCHIVE="$WORK/$ASSET"
  printf '下载 %s\n' "$URL"
  curl -fL --retry 3 -o "$ARCHIVE" "$URL" || die "下载失败: $URL"
fi
[[ -f "$ARCHIVE" ]] || die "找不到安装包: $ARCHIVE"

EXTRACT="$WORK/extract"
mkdir -p "$EXTRACT"
if [[ "$PLATFORM" == macos ]]; then
  ditto -x -k "$ARCHIVE" "$EXTRACT"
  source_app="$EXTRACT/SoarA.app"
  [[ -d "$source_app" ]] || die "压缩包缺少 SoarA.app"
  install_parent="$HOME/Applications"
  target="$install_parent/SoarA.app"
  staging="$install_parent/.SoarA.app.installing.$$"
  mkdir -p "$install_parent"
  rm -rf -- "$staging"
  ditto "$source_app" "$staging"
  rm -rf -- "$target"
  mv "$staging" "$target"
  link_target="$target/Contents/MacOS/soara-bin"
  [[ -x "$link_target" ]] || die "SoarA.app 缺少可执行文件 soara-bin"
else
  unzip -q "$ARCHIVE" -d "$EXTRACT"
  source_bundle="$EXTRACT/SoarA"
  [[ -f "$source_bundle/soara" ]] || die "压缩包缺少 SoarA/soara"
  install_parent="$HOME/.local/share/soarA"
  target="$install_parent/SoarA"
  staging="$install_parent/.SoarA.installing.$$"
  mkdir -p "$install_parent"
  rm -rf -- "$staging"
  cp -R "$source_bundle" "$staging"
  chmod 755 "$staging/soara"
  rm -rf -- "$target"
  mv "$staging" "$target"
  link_target="$target/soara"
fi

choose_bin_dir() {
  local dir
  local IFS=:
  local -a dirs=($PATH)
  for dir in "$HOME/.local/bin" "$HOME/bin" /opt/homebrew/bin /usr/local/bin; do
    for path_dir in "${dirs[@]}"; do
      if [[ "$path_dir" == "$dir" && -d "$dir" && -w "$dir" ]]; then
        printf '%s\n' "$dir"
        return 0
      fi
    done
  done
  for dir in "${dirs[@]}"; do
    if [[ -n "$dir" && -d "$dir" && -w "$dir" ]]; then
      printf '%s\n' "$dir"
      return 0
    fi
  done
  mkdir -p "$HOME/.local/bin"
  printf '%s\n' "$HOME/.local/bin"
}

if [[ -n "$PREFIX" ]]; then
  BIN_DIR="$PREFIX"
  mkdir -p "$BIN_DIR"
else
  BIN_DIR="$(choose_bin_dir)"
fi
[[ -w "$BIN_DIR" ]] || die "命令目录不可写: $BIN_DIR"
rm -f -- "$BIN_DIR/soara"
ln -s "$link_target" "$BIN_DIR/soara"

if [[ -z "$PREFIX" ]]; then
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *)
      already_configured=0
      for rc in "$HOME/.zshrc" "$HOME/.bashrc" "$HOME/.bash_profile" "$HOME/.profile"; do
        if [[ -f "$rc" ]] && grep -Fq "$BIN_DIR" "$rc"; then
          already_configured=1
        fi
      done
      if [[ "$already_configured" -eq 0 ]]; then
        shell_name="$(basename "${SHELL:-bash}")"
        case "$shell_name" in
          zsh) rc="$HOME/.zshrc" ;;
          bash)
            if [[ "$PLATFORM" == macos ]]; then
              rc="$HOME/.bash_profile"
            elif [[ -f "$HOME/.bashrc" ]]; then
              rc="$HOME/.bashrc"
            else
              rc="$HOME/.profile"
            fi
            ;;
          *) rc="$HOME/.profile" ;;
        esac
        printf '\n# soarA\nexport PATH="%s:$PATH"\n' "$BIN_DIR" >> "$rc"
        printf '已将 %s 加入 PATH（%s）；重新打开终端或执行: source %s\n' "$BIN_DIR" "$rc" "$rc"
      fi
      ;;
  esac
fi

printf 'soarA 已安装到 %s\n' "$target"
printf '可在终端直接运行: soara\n'
