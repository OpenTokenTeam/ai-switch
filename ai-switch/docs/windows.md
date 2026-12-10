# Windows 版（试用）

Windows 版是一个直接运行的 exe：`AI-Switch-<版本>-<渠道>.exe`，和 macOS 的 dmg 放在同一个发行版里。

## 打包

在 macOS 上交叉编译：

```sh
rustup target add x86_64-pc-windows-gnu
brew install mingw-w64
OT_SWITCH_GPUI_WINDOWS=<gpui-pre-windows 目录> scripts/package-windows.sh --all-channels
```

GPUI 的 Windows 后端在发布构建时要用 Windows SDK 的 `fxc.exe` 编译 HLSL 着色器，Mac 上没有。
`OT_SWITCH_GPUI_WINDOWS` 指向一份改过的 `gpui-pre-windows-0.3.12` 源码（补丁见 `patches/gpui-pre-windows-0.3.12-runtime-shaders.patch`，
做法：把 crates.io 上的 `gpui-pre-windows-0.3.12` 复制一份，在该目录里 `patch -p1 < <本仓库>/patches/gpui-pre-windows-0.3.12-runtime-shaders.patch`）：`build.rs` 不再编译着色器，
`directx_renderer.rs` 的 `shader_resources` 改为运行时用系统自带的 `d3dcompiler_47.dll` 编译（`D3DCompile`，源码 `include_str!` 进程序）。
在 Windows 机器上用 MSVC 工具链打包时不需要这个补丁。

`OT_SWITCH_CORE` 可选，指向本地的 `opentoken-core`，用于还没发布的核心库改动（比如 Claude Desktop 的 Windows 配置库路径）。

## 自动更新

- 检查更新和 macOS 一样查 GitHub `OpenTokenTeam/ai-switch`、Gitee `gif001/ai-switch`，只挑本渠道的 `.exe`（macOS 挑 `.dmg`）。
- 下载后检查是 x86-64 的 Windows 程序（`MZ` / `PE` 头）、大小对得上。
- 「重启安装」：正在运行的 exe 不能删除但能改名——当前 exe 改名为 `<名字>.old`，新 exe 放到同一目录并启动，旧进程退出；
  新版本启动时删掉 `.old`。文件名是发布时的名字（`AI-Switch-<版本>-<渠道>.exe`）时，新文件用新版本的名字，
  桌面上的文件名跟着版本号变；用户改过名的保持原名。文件改名后，固定到任务栏 / 开始菜单的快捷方式会失效，需要重新固定。
  exe 所在目录没有写权限时，改为在资源管理器里选中下载好的新 exe，让用户自己替换。
- exe 没有签名，新版本第一次启动时 SmartScreen 可能拦截，点「更多信息 → 仍要运行」。

## 偏好

`%APPDATA%\ai-switch\prefs.json`。
