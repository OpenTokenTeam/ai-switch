#!/usr/bin/env bash
# 在 macOS 上交叉编译 Windows 版渠道包：target/dist/AI-Switch-<版本>-<渠道>.exe（单个 exe，直接运行，不用安装）。
#
#   scripts/package-windows.sh --channel dktoken
#   scripts/package-windows.sh --all-channels
#
# 需要：
#   rustup target add x86_64-pc-windows-gnu；brew install mingw-w64（链接器、windres）
#   GPUI 的 Windows 后端发布构建要在编译时用 fxc.exe 编着色器，Mac 上没有；
#   用环境变量 OT_SWITCH_GPUI_WINDOWS 指向改成「运行时编译着色器」的 gpui-pre-windows 源码目录（见 docs/windows.md）。
#   可选 OT_SWITCH_CORE 指向本地 opentoken-core（crates/opentoken-core 目录），用还没发布的核心库。
# 图标（packaging/macos/AppIcon.png）和版本信息（Cargo.toml）编进 exe。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

CHANNEL="${OT_SWITCH_CHANNEL:-opentoken}"
ALL=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --channel) CHANNEL="${2:?--channel 后面要跟渠道名}"; shift ;;
    --all-channels) ALL=1 ;;
    *) echo "不认识的参数：$1" >&2; exit 2 ;;
  esac
  shift
done
if [[ $ALL == 1 ]]; then
  for c in dktoken opentoken xiaozhang; do "$0" --channel "$c"; done
  exit 0
fi

: "${OT_SWITCH_GPUI_WINDOWS:?请设置 OT_SWITCH_GPUI_WINDOWS（运行时编译着色器的 gpui-pre-windows 目录）}"
TARGET=x86_64-pc-windows-gnu
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/ot-switch/Cargo.toml | head -1)"
IFS=. read -r V1 V2 V3 <<< "$VERSION"
DIST="$ROOT/target/dist"
RES="$(mktemp -d)"
trap 'rm -rf "$RES"' EXIT
mkdir -p "$DIST"

echo "==> 渠道 $CHANNEL，版本 $VERSION"
# 图标（多尺寸 ico）+ 版本信息；清单（DPI、通用控件）由 GPUI 自己嵌入
python3 - "$ROOT/packaging/macos/AppIcon.png" "$RES/app.ico" <<'PY'
import struct, subprocess, sys, tempfile, os
src, out = sys.argv[1], sys.argv[2]
sizes = [16, 24, 32, 48, 64, 128, 256]
data = []
with tempfile.TemporaryDirectory() as d:
    for s in sizes:
        p = os.path.join(d, f"{s}.png")
        subprocess.run(["sips", "-z", str(s), str(s), src, "--out", p], check=True, capture_output=True)
        data.append(open(p, "rb").read())
off = 6 + 16 * len(sizes)
ent = b""
for s, b in zip(sizes, data):
    ent += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(b), off)
    off += len(b)
open(out, "wb").write(struct.pack("<HHH", 0, 1, len(sizes)) + ent + b"".join(data))
PY
cat > "$RES/app.rc" <<RC
1 ICON "app.ico"
1 VERSIONINFO
FILEVERSION $V1,$V2,$V3,0
PRODUCTVERSION $V1,$V2,$V3,0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "080404B0"
    BEGIN
      VALUE "CompanyName", "OpenToken"
      VALUE "FileDescription", "AI Switch"
      VALUE "FileVersion", "$VERSION"
      VALUE "ProductName", "AI Switch"
      VALUE "ProductVersion", "$VERSION"
      VALUE "OriginalFilename", "AI-Switch-$VERSION-$CHANNEL.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0804, 1200
  END
END
RC
(cd "$RES" && x86_64-w64-mingw32-windres app.rc -O coff -o app-res.o)

echo "==> 编译（LTO，约 3 分钟）"
OT_SWITCH_CHANNEL="$CHANNEL" \
CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=symbols \
RUSTFLAGS="-C link-arg=$RES/app-res.o" \
  cargo build --release -p ot-switch --target "$TARGET" \
  --config "patch.crates-io.gpui-pre-windows.path=\"$OT_SWITCH_GPUI_WINDOWS\"" \
  ${OT_SWITCH_CORE:+--config "patch.crates-io.opentoken-core.path=\"$OT_SWITCH_CORE\""} \
  --target-dir target/windows
# 打过补丁后 Cargo.lock 会记下本地路径，改回去，不影响 macOS 打包（--locked）
git checkout -- Cargo.lock 2>/dev/null || true

EXE="$DIST/AI-Switch-$VERSION-$CHANNEL.exe"
cp "target/windows/$TARGET/release/ot-switch.exe" "$EXE"
echo "==> 生成 $EXE"
du -h "$EXE"
