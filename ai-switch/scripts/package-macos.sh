#!/usr/bin/env bash
# 打包 macOS 应用：release 编译 → AI Switch.app → AI-Switch-<版本>-<架构>.dmg（0.0.8 起安装包前缀由 OT-Switch 改为 AI-Switch）
#
# target/dist 里只留 dmg：.app 只在临时目录里组装。留在仓库里的 .app 会被 Spotlight / 启动台
# 当成第二个 AI Switch（和装进「应用程序」的那个 Bundle ID 相同），看起来像装了两个。
#
#   scripts/package-macos.sh              # 本机架构（Apple Silicon 上是 arm64）
#   scripts/package-macos.sh --universal  # arm64 + x86_64，需要 rustup target add x86_64-apple-darwin
#   scripts/package-macos.sh --universal --channel dktoken   # 渠道包，默认网关换成该渠道的地址
#   scripts/package-macos.sh --universal --all-channels      # 三个渠道包一次打完
#
# 渠道（dktoken / opentoken / xiaozhang，见 crates/ot-switch/src/state/channel.rs）通过环境变量
# OT_SWITCH_CHANNEL 编进程序，不传是 opentoken。安装包文件名：
#   通用包（--universal）：AI-Switch-<版本>-<渠道>.dmg，比如 AI-Switch-0.0.9-opentoken.dmg
#   单架构包（开发自测）：  AI-Switch-<版本>-<架构>.dmg（opentoken 渠道）
#
# 签名（可选，环境变量）：
#   SIGN_IDENTITY="Developer ID Application: XXX (TEAMID)"   不设就 ad-hoc 签名，只能本机或手动放行后运行
# 公证（可选，需同时设 SIGN_IDENTITY）：
#   NOTARY_PROFILE=<名字>   先用 xcrun notarytool store-credentials 存好凭据
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

APP_NAME="AI Switch"
BIN=ot-switch
MIN_MACOS=11.0
UNIVERSAL=0
CHANNEL="${OT_SWITCH_CHANNEL:-opentoken}"
ALL=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --universal) UNIVERSAL=1 ;;
    --channel) CHANNEL="${2:?--channel 后面要跟渠道名}"; shift ;;
    --all-channels) ALL=1 ;;
    *) echo "不认识的参数：$1" >&2; exit 2 ;;
  esac
  shift
done
if [[ $ALL == 1 ]]; then
  args=()
  [[ $UNIVERSAL == 1 ]] && args+=(--universal)
  for c in dktoken opentoken xiaozhang; do
    "$0" "${args[@]}" --channel "$c"
  done
  exit 0
fi
export OT_SWITCH_CHANNEL="$CHANNEL"
echo "==> 渠道 $CHANNEL"

VERSION="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="ot-switch"))')"
BUILD="$(git rev-list --count HEAD 2>/dev/null || echo 1)"
DIST="$ROOT/target/dist"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
APP="$STAGE/$APP_NAME.app"

export MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS"

if [[ $UNIVERSAL == 1 ]]; then
  ARCH=universal
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked -p ot-switch --target "$t"
  done
  mkdir -p target/universal-apple-darwin/release
  BIN_PATH="target/universal-apple-darwin/release/$BIN"
  lipo -create -output "$BIN_PATH" \
    "target/aarch64-apple-darwin/release/$BIN" "target/x86_64-apple-darwin/release/$BIN"
else
  ARCH="$(uname -m)"
  cargo build --release --locked -p ot-switch
  BIN_PATH="target/release/$BIN"
fi

echo "==> 组装 $APP_NAME.app"
# 以前的版本把 .app 留在 target/dist，删掉
rm -rf "$DIST/$APP_NAME.app"
mkdir -p "$DIST"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN_PATH" "$APP/Contents/MacOS/$BIN"
cp packaging/macos/AppIcon.icns "$APP/Contents/Resources/"
sed -e "s/@VERSION@/$VERSION/" -e "s/@BUILD@/$BUILD/" -e "s/@MIN_MACOS@/$MIN_MACOS/" \
  packaging/macos/Info.plist > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null

echo "==> 签名"
if [[ -n "${SIGN_IDENTITY:-}" ]]; then
  # 公证要求：hardened runtime + 时间戳
  codesign --force --options runtime --timestamp \
    --entitlements packaging/macos/entitlements.plist \
    --sign "$SIGN_IDENTITY" "$APP"
else
  codesign --force --sign - "$APP"
fi
codesign --verify --strict --verbose=2 "$APP"

if [[ "$ARCH" == universal ]]; then
  DMG="$DIST/AI-Switch-$VERSION-$CHANNEL.dmg"
else
  [[ "$CHANNEL" == opentoken ]] || { echo "渠道包只打通用包，请加 --universal" >&2; exit 2; }
  DMG="$DIST/AI-Switch-$VERSION-$ARCH.dmg"
fi
echo "==> 生成 $DMG"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -volname "$APP_NAME" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null

if [[ -n "${SIGN_IDENTITY:-}" ]]; then
  codesign --force --timestamp --sign "$SIGN_IDENTITY" "$DMG"
  if [[ -n "${NOTARY_PROFILE:-}" ]]; then
    echo "==> 公证"
    xcrun notarytool submit "$DMG" -p "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$DMG"
    xcrun stapler validate "$DMG"
    spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG"
  fi
fi

echo "==> 完成"
du -sh "$DMG"
