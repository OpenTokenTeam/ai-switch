# AI Switch

填入 API Key，勾选要用的 AI 编程工具，一键接入同一个模型网关并自动测试连接。兼容 [CC Switch](https://github.com/farion1231/cc-switch)。

支持 Claude Code、Claude Desktop、Codex、Gemini CLI、OpenCode、OpenClaw、Hermes、pi、DeepSeek Harness（界面上显示为 DeepSeek）、WorkBuddy，可在 macOS 和 Windows（试用）上使用。

<p align="center"><img src="docs/images/main.png" width="560" alt="AI Switch 主界面"></p>

## 特点

- **一键配置**：写入各工具的配置、模型列表和默认模型，并逐个测试连接
- **先检查再写入**：请求地址或 API Key 不可用时，不改动任何配置
- **同步 CC Switch**：自动新增或更新名为「AI Switch」的供应商，不重复新增
- **自动更新**：点右上角版本号检查更新，下载后一键重启安装

## 下载

到 [Releases](https://github.com/OpenTokenTeam/ai-switch/releases/latest)（国内可用 [Gitee](https://gitee.com/gif001/ai-switch/releases)）下载自己渠道的安装包。各渠道只是默认请求地址不同：

| 渠道 | 默认请求地址 |
| --- | --- |
| opentoken | `https://cn2.gw.opentoken.io` |
| dktoken | `https://dktoken.ctclouds.com` |
| xiaozhang | `https://token.xiaozhang.ai` |

- **macOS**：下载 `.dmg`，把 AI Switch 拖进「应用程序」。首次打开如提示无法验证开发者，到「系统设置 → 隐私与安全性」点「仍要打开」。
- **Windows**：下载 `.exe` 直接运行，不用安装。如被拦截，点「更多信息 → 仍要运行」。

## 使用

1. 勾选要配置的工具（默认 Claude 和 Codex）
2. 填入 API Key，请求地址一般保持默认
3. 点「一键配置」，在每个工具名称右边查看结果；鼠标移到图标上可看写入的文件或失败原因

<p align="center">
  <img src="docs/images/running.png" width="400" alt="配置中">
  <img src="docs/images/success.png" width="400" alt="配置成功">
</p>
<p align="center">
  <img src="docs/images/failed.png" width="400" alt="配置失败">
  <img src="docs/images/dark.png" width="400" alt="深色模式">
</p>

配置完成后直接启动对应工具即可，Claude Desktop 和 CC Switch 需要重启后生效。各工具中新增的供应商都叫 **AI Switch**，你原有的配置不受影响。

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
| WorkBuddy | `~/.workbuddy/models.json`（国际版 `~/.workbuddy-ai/models.json`） |
| CC Switch | `~/.cc-switch/cc-switch.db`（写入前自动备份到 `~/.cc-switch/backups/`） |

## 从源码编译

需要 Rust 1.92+：

```sh
git clone https://github.com/OpenTokenTeam/ai-switch.git
cd ai-switch
cargo run --release
```

用环境变量 `OT_SWITCH_CHANNEL`（`opentoken` / `dktoken` / `xiaozhang`）指定渠道。

### 打包

```sh
# macOS 通用包（Intel + Apple 芯片），需要 rustup target add x86_64-apple-darwin aarch64-apple-darwin
scripts/package-macos.sh --universal --all-channels
scripts/package-macos.sh --universal --channel dktoken

# 在 macOS 上交叉编译 Windows 版，见 docs/windows.md
OT_SWITCH_GPUI_WINDOWS=<打过补丁的 gpui-pre-windows 目录> scripts/package-windows.sh --all-channels
```

## 许可证

[Apache License 2.0](LICENSE)，第三方内容见 [NOTICE](NOTICE)。
