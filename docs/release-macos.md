# macOS 打包与发布

## 产物

| 项目 | 值 |
| --- | --- |
| 应用名 | AI Switch（`AI Switch.app`；0.0.7 及以前叫 OT Switch） |
| Bundle ID | `io.opentoken.ot-switch` |
| 版本 | `CFBundleShortVersionString` 取 `crates/ot-switch/Cargo.toml` 的 `version`；`CFBundleVersion` 取提交数 |
| 最低系统 | macOS 11.0（`MACOSX_DEPLOYMENT_TARGET=11.0`，也是 Apple Silicon 的最低版本） |
| 图标 | `packaging/macos/AppIcon.icns`（来源见 [development.md](development.md#应用图标)） |
| 安装包 | `target/dist/AI-Switch-<版本>-<arm64\|universal>.dmg`，打开后把应用拖进「应用程序」 |

```sh
scripts/package-macos.sh               # 本机架构
scripts/package-macos.sh --universal   # arm64 + x86_64
```

二进制只链接系统框架（`otool -L` 可查），目标机器不需要 Rust 或 Homebrew。

## 没签名的包怎么打开

默认是 ad-hoc 签名，从网上下载后系统会拦截（「无法验证开发者」或「已损坏」）：

- 打开一次被拦截后，到「系统设置 → 隐私与安全性」底部点「仍要打开」；或者
- 终端里去掉隔离属性：`xattr -dr com.apple.quarantine "/Applications/OT Switch.app"`

正式分发前要做下面的签名和公证。

## 签名与公证（需要 Apple 开发者账号，由人操作）

1. 加入 Apple Developer Program（组织账号，年费），拿到 Team ID。
2. 在 Xcode 或开发者网站创建 **Developer ID Application** 证书，安装到打包机。
   `security find-identity -v -p codesigning` 能看到 `Developer ID Application: <公司> (<TEAMID>)`。
3. 在 appleid.apple.com 生成 App 专用密码（或在 App Store Connect 建 API Key），存成公证凭据：
   ```sh
   xcrun notarytool store-credentials ot-switch-notary \
     --apple-id <账号> --team-id <TEAMID> --password <App 专用密码>
   ```
4. 打包、签名、公证、装订一步完成：
   ```sh
   SIGN_IDENTITY="Developer ID Application: <公司> (<TEAMID>)" \
   NOTARY_PROFILE=ot-switch-notary \
   scripts/package-macos.sh --universal
   ```
   脚本会用 hardened runtime + 时间戳签名应用（`packaging/macos/entitlements.plist` 目前为空：GPUI 用 Metal 渲染，
   不需要 JIT 等额外权限），签名 dmg，提交公证并 `stapler staple`，最后用 `spctl` 校验。
凭据只放在打包机本地或 CI 的加密变量里，不进仓库。

## Universal（Apple 芯片 + Intel）

- 目前发布的是 arm64 包；要支持 Intel Mac 时改出 Universal：`scripts/package-macos.sh --universal`，两个架构分别编译后用 `lipo` 合并，
  产物 `AI-Switch-<版本>-universal.dmg`。一个包覆盖 Apple 芯片和 Intel Mac，下载页不用区分架构；
  应用检查更新时，没有本机架构专用的包就会用 universal 包。
- 前提：需要 x86_64 标准库，即用 rustup 装的工具链并执行 `rustup target add x86_64-apple-darwin`
  （Homebrew 的 Rust 只有本机架构）。
- 代价：编译时间约翻倍，包大小约翻倍（dmg 约 26 MB，arm64 版约 13 MB）。
- 验证：`lipo -archs target/universal-apple-darwin/release/ot-switch` 应输出 `x86_64 arm64`；
  Apple 芯片的机器上可以用 `arch -x86_64` 通过 Rosetta 运行 Intel 版本做冒烟测试。

## 已知限制

- 从 Finder 启动时 PATH 只有系统目录。`opentoken-core` 找 `codex` 命令时会额外查 `/opt/homebrew/bin`、`/usr/local/bin`、
  `~/.local/bin`、npm / pnpm 全局目录和 Codex.app，找不到时用内置模型模板；用 nvm 等装在其它位置的 codex 不会被调用，
  这时 Codex 的模型模板可能和终端里跑 CLI 时不同。设置 `CODEX_CLI_PATH` 对 Finder 启动的应用无效。
- 应用会从 GitHub Release 检查新版本、下载 dmg，点「重启安装」后自动替换自身并重新打开（见 `state/install.rs`）。没有增量更新和更新签名校验，签名公证后可考虑换成 Sparkle。

## Windows / Linux 后续计划

GPUI 已有 Windows（DirectX）和 Linux（Vulkan，X11 / Wayland）后端，界面代码不用分平台；需要补的是平台相关部分和打包。

| | Windows | Linux |
| --- | --- | --- |
| 偏好目录 | `%APPDATA%\ot-switch` | `$XDG_CONFIG_HOME/ot-switch` |
| 快捷键 / 菜单 | 已按平台换成 Ctrl；无全局菜单栏，菜单项要放进窗口或去掉 | 同 Windows |
| 图标 | 由 `AppIcon.png` 生成 `.ico`，`build.rs` 用 `winresource` 嵌进 exe | 256px PNG + `.desktop` 文件 |
| 安装包 | MSI（`cargo-wix`）或 Inno Setup；`windows_subsystem = "windows"` 去掉控制台窗口 | AppImage 优先，再出 `.deb` |
| 签名 | 代码签名证书（EV 或 Azure Trusted Signing），否则 SmartScreen 拦截 | 不需要 |

建议顺序：先做 Windows（用户更多），再做 Linux。
CI 用 GitHub Actions / Gitea Actions 的 `macos-14`、`windows-latest`、`ubuntu-22.04` 三个机器分别打包，
签名证书放加密变量，打 tag 时自动出包。
