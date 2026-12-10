# AI Switch

AI Switch 是一个桌面小工具：填入 API Key，勾选要用的 AI 编程工具，点一下「一键配置」，就把这些工具接入同一个模型网关，并自动测试连接。兼容 [CC Switch](https://github.com/farion1231/cc-switch)。

- 支持 macOS（Apple 芯片和 Intel）和 Windows（64 位，试用）
- 支持的工具：Claude Code、Claude Desktop、Codex、Gemini CLI、OpenCode、OpenClaw、Hermes、pi、DeepSeek Harness
- 界面上 Claude Code 和 Claude Desktop 合为一个「Claude」选项，勾选即同时配置两者

<p align="center"><img src="docs/images/main.png" width="560" alt="AI Switch 主界面"></p>

## 功能

- **一键配置多个工具**：自动写入各工具的配置文件，拉取网关的模型列表，并设置默认模型。
- **写入前先检查**：先用填写的请求地址和 Key 请求一次网关，地址填错、连不上或 Key 无效时，一个配置文件都不会改。
- **逐个测试连接**：每个工具名称右边实时显示状态：测试中、配置中、配置成功或失败；鼠标移到叹号上可以看到失败原因和处理建议。
- **同步 CC Switch**：装了 CC Switch 时，自动在其中新增或更新名为「AI Switch」的供应商（带图标），不会重复新增。
- **地址自动整理**：请求地址多写的 `/`、`/v1` 会自动去掉，没写 `https://` 会自动补上，界面上仍显示你的原始输入。
- **自动更新**：右上角版本号可检查更新，同时查 GitHub 和 Gitee，下载完成后一键重启安装。
- **记住设置**：记住上次的请求地址、勾选的工具和配置成功的 Key。

## 下载安装

到 [Releases](https://github.com/OpenTokenTeam/ai-switch/releases/latest) 下载（国内也可以到 [Gitee](https://gitee.com/gif001/ai-switch/releases) 下载）。

安装包分渠道，区别只是默认请求地址不同，请下载自己所用渠道的包：

| 渠道 | 默认请求地址 | macOS | Windows |
| --- | --- | --- | --- |
| opentoken | `https://cn2.gw.opentoken.io` | `AI-Switch-<版本>-opentoken.dmg` | `AI-Switch-<版本>-opentoken.exe` |
| dktoken | `https://dktoken.ctclouds.com` | `AI-Switch-<版本>-dktoken.dmg` | `AI-Switch-<版本>-dktoken.exe` |
| xiaozhang | `https://token.xiaozhang.ai` | `AI-Switch-<版本>-xiaozhang.dmg` | `AI-Switch-<版本>-xiaozhang.exe` |

请求地址装好后也可以在界面上改。

### macOS

1. 双击 dmg，把 **AI Switch** 拖进「应用程序」。
2. 安装包没有经过苹果公证，第一次打开如果提示无法验证开发者：打开「系统设置 → 隐私与安全性」，在下方找到 AI Switch，点「仍要打开」。
   也可以在终端执行：`xattr -dr com.apple.quarantine "/Applications/AI Switch.app"`

### Windows

1. 下载 exe，放在桌面或自己建的文件夹里，双击运行，不需要安装。
2. 程序没有代码签名，Windows 可能提示「Windows 已保护你的电脑」，点「更多信息 → 仍要运行」。
3. 不要放在 `C:\Program Files` 等没有写权限的目录，否则无法自动更新；也不要「以管理员身份运行」，否则配置会写到管理员账户下。

## 使用

1. 勾选要配置的工具（首次默认勾选 Claude 和 Codex）。
2. 填入 API Key。
3. 「请求地址」默认是安装包渠道的网关地址，一般不用改；需要时直接在输入框里改，点「恢复默认」可改回。
4. 点「一键配置」，或按回车 / ⌘↵（Windows 为 Ctrl+Enter）。
5. 看每个工具名称右边的状态：
   - 闪电：测试中
   - 转圈：配置中
   - 绿色对号：配置成功，鼠标移上去可看写入了哪个配置文件
   - 红色叹号：失败，鼠标移上去可看原因和处理建议
<p align="center">
  <img src="docs/images/running.png" width="400" alt="配置中：每个工具右边显示进度">
  <img src="docs/images/success.png" width="400" alt="配置成功：悬停查看写入的配置文件">
</p>
<p align="center">
  <img src="docs/images/failed.png" width="400" alt="配置失败：悬停查看原因和处理建议">
  <img src="docs/images/dark.png" width="400" alt="深色模式">
</p>

6. 配置完成后直接启动对应工具即可。Claude Desktop 需要完全退出后重新打开；CC Switch 正在运行时重启一下即可看到新的供应商。

### 写入的配置文件

配置写入当前登录账户的用户目录（下表中的 `~`）：

| 工具 | 配置文件 |
| --- | --- |
| Claude Code | `~/.claude/settings.json` |
| Claude Desktop | macOS：`~/Library/Application Support/Claude-3p/configLibrary`<br>Windows：`%LOCALAPPDATA%\Claude-3p\configLibrary` |
| Codex | `~/.codex/config.toml`、`~/.codex/auth.json` |
| Gemini CLI | `~/.gemini/.env`、`~/.gemini/settings.json` |
| OpenCode | `~/.config/opencode/opencode.json(c)` |
| OpenClaw | `~/.openclaw/openclaw.json` |
| Hermes | `~/.hermes/config.yaml`、`~/.hermes/.env` |
| pi | `~/.pi/agent/models.json`、`~/.pi/agent/settings.json` |
| DeepSeek Harness | `~/.dsh/profiles/*/cordis.patch.yml`、`~/.dsh/.credentials.yaml` |
| CC Switch | `~/.cc-switch/cc-switch.db`（写入前自动备份到 `~/.cc-switch/backups/`） |

各工具里新增的供应商名称都是 **AI Switch**、标识为 `ai-switch`，你原有的其它供应商保持不变；重复配置只更新这一条。

AI Switch 自己的设置保存在 macOS 的 `~/Library/Application Support/ai-switch/prefs.json`、Windows 的 `%APPDATA%\ai-switch\prefs.json`（含 API Key，macOS 上权限为仅本人可读写）。

## 从源码编译

需要 Rust 1.92 或更高（[rustup](https://rustup.rs)）；macOS 还需要 Xcode 命令行工具（`xcode-select --install`）。

```sh
git clone https://github.com/OpenTokenTeam/ai-switch.git
cd ai-switch
cargo run --release            # 直接运行
cargo install --path crates/ot-switch   # 或安装为命令 ot-switch
```

编译时用环境变量 `OT_SWITCH_CHANNEL` 选择渠道（`dktoken` / `opentoken` / `xiaozhang`，不设为 `opentoken`），例如：

```sh
OT_SWITCH_CHANNEL=dktoken cargo run --release
```

### 打包

```sh
# macOS 通用包（Intel + Apple 芯片），需要 rustup target add x86_64-apple-darwin aarch64-apple-darwin
scripts/package-macos.sh --universal --all-channels
scripts/package-macos.sh --universal --channel dktoken

# 在 macOS 上交叉编译 Windows 版，见 docs/windows.md
OT_SWITCH_GPUI_WINDOWS=<打过补丁的 gpui-pre-windows 目录> scripts/package-windows.sh --all-channels
```

产物在 `target/dist/`。更多说明见：

- [docs/development.md](docs/development.md)：代码结构、检查更新、渠道包、发版流程
- [docs/release-macos.md](docs/release-macos.md)：macOS 打包、签名和公证
- [docs/windows.md](docs/windows.md)：Windows 打包和自动更新
- [docs/async-runtime.md](docs/async-runtime.md)：界面与异步任务的组织方式

配置各工具的逻辑在 [opentoken-core](https://crates.io/crates/opentoken-core)（同一套逻辑也提供命令行工具 [opentoken-cli](https://crates.io/crates/opentoken-cli)）。

## 常见问题

- **点「一键配置」后全部失败、什么都没写入**：请求地址或 API Key 有问题，鼠标移到叹号上看具体原因（Key 无效、地址不是网关、连不上、证书错误等）。
- **只有个别工具失败**：地址和 Key 是对的，通常是该工具用的模型在网关上暂时不可用或响应超时，配置已经写入，稍后在工具里直接使用或重新配置即可。
- **检查更新失败**：需要能访问 GitHub 或 Gitee，不影响配置功能；也可以直接到 Releases 页面下载新版本。

## 许可证

[Apache License 2.0](LICENSE)。第三方内容的说明见 [NOTICE](NOTICE)。
