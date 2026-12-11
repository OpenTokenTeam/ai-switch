# AI Switch 开发说明

用户安装和使用见仓库根目录 README。本文是开发、打包和发版相关的说明。

opentoken作为基础的极客AI配置工具

基于 [gpui-kit](https://gpui-kit.com)（Zed GPUI）的桌面端，业务逻辑来自 [`opentoken-core`](https://crates.io/crates/opentoken-core)。

## 目录

```text
Cargo.toml                 # workspace，统一锁定 gpui-kit / opentoken-core 版本
crates/ot-switch/src/
  main.rs                  # 入口：gpui_kit::init、tokio runtime、主题、打开固定大小的窗口
  dock.rs                  # macOS：启动时设置 Dock 图标（不打包运行时也显示 OpenToken 图标）
  runtime.rs               # 后台 tokio runtime（GPUI Global）
  ui/view.rs               # 主界面
  ui/palette.rs            # 色阶 → gpui-kit 主题，浅色 / 深色
  ui/icons.rs              # 界面 SVG 图标 + 工具 logo
  ui/tests.rs              # 交互测试（无头窗口，模拟点击 / 按键）
  state/apps.rs            # 工具注册表：名称、标识、品牌色
  state/configure.rs       # 一键配置：调用 opentoken-core 保存、测试，整理成界面结果
  state/prefs.rs           # 明暗选择
  state/update.rs          # 检查更新：Gitee / GitHub 发行版解析与合并、版本比较、下载安装包（失败换来源）
  state/install.rs         # 重启安装：用下载的 dmg 原地替换应用并重新打开
  screenshot.rs            # 离屏截图（--features screenshot）
crates/ot-switch/assets/app-icon.png  # 应用图标 PNG，编译进二进制给 Dock 用（见下文「应用图标」）
crates/ot-switch/assets/icons/  # Gemini CLI / OpenCode / OpenClaw / Hermes / PI / DeepSeek Harness / WorkBuddy 图标，取自 CC Switch（MIT，见目录内 LICENSE）
docs/async-runtime.md      # GPUI 与 tokio 的协作方案
docs/release-macos.md      # macOS 打包、签名公证、Windows / Linux 计划
packaging/macos/           # Info.plist、图标、entitlements
scripts/package-macos.sh   # 打包 .app 和 .dmg
scripts/release.sh         # 发版：同时建 GitHub Release 和 Gitee 发行版
```

## 运行

```sh
cargo run
OT_SWITCH_THEME=dark cargo run        # 强制深色（默认跟随系统）
```

「一键配置」和 CLI `opentoken <tool> -k <key> -u <地址>` 走同一条路（opentoken-core 的 `quick_patch` → `save`），
保存后按 CLI 的规则发测试请求。保存方式固定为 CLI 的默认行为（不带 `--overwrite` / `--no-switch` / `--no-ccswitch`）：
新增 + 切换到 OpenToken、同步 CC Switch。opentoken-core 0.0.3 起这种方式直接写工具正在使用的配置
（`~/.claude`、`~/.codex`、`~/.gemini` 等），不再生成 `~/.claude-opentoken`、`~/.codex-opentoken`、`~/.gemini-opentoken`；
只有「不切换」时 core 才用独立目录。

三个对应的选项（覆盖本地配置 / 不切换 / 不同步 CC Switch）的逻辑还在，界面暂不显示，
由 `crates/ot-switch/src/ui/view.rs` 里的 `SHOW_OPTS` 控制。

桌面端默认网关是 `https://cn2.gw.opentoken.io`（`state/apps.rs` 的 `GW_DEFAULT`，「恢复默认」也恢复到它；CLI 的默认地址不变）。
因为和 core 的默认地址不同，保存时总是显式传地址：Claude Code / Claude Desktop / Gemini CLI 用网关本身，其它工具用 `<网关>/v1`。

## 打包（macOS）

```sh
scripts/package-macos.sh               # → target/dist/AI-Switch-<版本>-arm64.dmg（.app 只在临时目录里组装，不留在仓库里）
scripts/package-macos.sh --universal   # Intel + Apple Silicon，需要 rustup target add x86_64-apple-darwin
```

应用名 AI Switch（0.0.7 及以前叫 OT Switch），Bundle ID `io.opentoken.ot-switch`（改名后保持不变，偏好、自动更新都靠它），最低 macOS 11。签名、公证和未签名包的打开方式见 [docs/release-macos.md](docs/release-macos.md)。

## 版本更新

右上角的版本号就是更新入口：启动后自动查一次，之后点版本号手动再查。
平时显示当前版本（取自 `crates/ot-switch/Cargo.toml` 的 `version`）；检查中转圈；已是最新显示「✓ 已是最新」2 秒；
有新版本时按钮变成强调色淡底 + 下载图标（右上角小红点）+ 新版本号，悬停提示新版本号和安装包大小。
点一下直接开始下载（不弹层），下载中按钮显示转圈 + 百分比 + 底部进度线，不可点；安装包下到「下载」目录，
完成后按钮变成「✓ 重启安装」。下载失败时按钮回到新版本号，悬停看原因，再点重新下载。
拉取失败时：自动检查不打扰，手动检查显示「检查失败」2 秒，都不影响配置。

「重启安装」（`crates/ot-switch/src/state/install.rs`）：按钮先显示「安装中…」，后台挂载下好的 dmg，把新版本拷到旧应用旁边的隐藏目录，
检查 Bundle ID 和签名，然后起一个独立的 `sh` 进程并退出应用；这个进程等应用退出后把旧应用换成新版本（失败就还原），
删掉 dmg，重新打开应用。用户不用再手动拖进「应用程序」。dmg 是应用自己下载的，没有「来自互联网」的隔离标记，
换上的新版本打开时系统不会再拦。

以下情况没法原地替换，会退回老办法（打开 dmg 让用户拖进「应用程序」）：从 `cargo run` 或直接从 dmg 里运行、
应用被系统隔离到随机路径运行（第一次放行前）、应用所在目录没有写权限。准备新版本失败时按钮回到「重启安装」，悬停可看原因，再点重试。

新版本同时从两个地方获取，互为备份（地址是 `crates/ot-switch/src/state/update.rs` 里的常量 `GITEE_URL` / `GITHUB_URL`）：

| 来源 | 接口 | 说明 |
| --- | --- | --- |
| Gitee [gif001/ai-switch](https://gitee.com/gif001/ai-switch) | `https://gitee.com/api/v5/repos/gif001/ai-switch/releases/latest` | 国内发布地址，下载快 |
| GitHub [OpenTokenTeam/ai-switch](https://github.com/OpenTokenTeam/ai-switch) | `https://api.github.com/repos/OpenTokenTeam/ai-switch/releases/latest` | 只返回最新的正式 Release，草稿和预发布不会被取到 |

检查更新时两边并发请求，每边 8 秒超时（GitHub 不通时不拖慢整体）：

- 两边都拿到：取版本号高的；版本相同用 Gitee，GitHub 的下载地址留作备用。
- 一边失败（超时、404 还没有发行版、限流、没有本机架构的包、标成预发布）：用另一边。
- 两边都失败才算检查失败，悬停提示写明两边各自的原因，如「Gitee：还没有发布版本（HTTP 404）；GitHub：网络超时」。

下载时先用首选来源，失败（连不上、HTTP 错误、30 秒没有数据、大小不对、下到的不是 dmg）就自动从另一个来源重下，
进度条从 0 重新走，界面不区分来源；两边都下载失败时按钮回到新版本号，悬停看两边原因。

安装包大小：Gitee 的附件信息里没有大小，同版本时用 GitHub 附件的大小（下载完也按它核对）；都没有时下载开始后
用服务器给的 `Content-Length` 显示在「正在下载」的悬停提示里；再没有就不显示。

| 发行版里的内容 | 用途 |
| --- | --- |
| tag（如 `v0.0.6`） | 新版本号，可带 `v` 前缀；比当前版本大才提示更新 |
| 附件里的 dmg | 安装包。按本机架构挑文件名含 `arm64` / `x86_64` 的 dmg，没有就用含 `universal` 的；都没有算这个来源失败 |
| 附件大小 | 悬停提示里显示的安装包大小（只有 GitHub 有） |
| 发布时间 | 发布日期（GitHub 用 `published_at`，Gitee 用 `created_at`） |
| 说明里以 `- ` 开头的行 | 更新说明（界面暂不显示，留给以后用） |

GitHub / Gitee 自动附带的源码压缩包不是 dmg，会被忽略。两边未登录的接口都是每个 IP 每小时限 60 次，
应用只在启动和手动点版本号时各查一次，正常用不会碰到；超了这个来源算失败，用另一个。

临时换地址（比如发版前自测）可以设环境变量 `OT_SWITCH_UPDATE_URL`，设置后**只查这一个地址**（不再查 Gitee / GitHub），
可以指向另一个 GitHub / Gitee 发行版接口，或者一个自己写的 JSON 清单：

```json
{
  "version": "0.2.0",
  "date": "2026-12-01",
  "size": "14.2 MB",
  "notes": ["新增……", "修复……"],
  "url": "https://…/AI-Switch-0.2.0-arm64.dmg"
}
```

本地模拟两个来源：调试构建（`cargo run`）里可以用 `OT_SWITCH_GITEE_URL` / `OT_SWITCH_GITHUB_URL` 分别换掉两个接口地址，
并允许 `http://127.0.0.1:` / `http://localhost:` 的下载地址；正式包（release 构建）不认这两个变量，只接受 https 下载地址。
自动化的模拟测试在 `update.rs` 的 `mock` 模块（起两个本地 HTTP 服务），`cargo test mock -- --nocapture` 看请求过程。
真实网络：`cargo test sources_real -- --ignored --nocapture` 打印两边各自的返回和合并结果。

**发版：**

1. 改 `crates/ot-switch/Cargo.toml` 的 `version`，打包：`scripts/package-macos.sh`（目前只发 Apple 芯片的 arm64 包；要同时支持 Intel 用 `--universal`，见 `docs/release-macos.md`）。
2. GitHub 和 Gitee **都要**建发行版，tag 一致（`v` + 新版本号，如 `v0.0.6`），上传同一个 dmg，
   **文件名保持打包脚本生成的 `AI-Switch-<版本>-<架构>.dmg`**（应用靠文件名里的架构挑包）：
   - GitHub：https://github.com/OpenTokenTeam/ai-switch/releases/new ，勾选「Set as the latest release」后发布；
   - Gitee：https://gitee.com/gif001/ai-switch/releases/new ，目标分支 `master`，不要勾「预发行版」。
3. 也可以用脚本一次建好两边：`scripts/release.sh <版本>`（见下）。
4. 发布后已安装的旧版本下次启动（或点版本号）就会看到新版本。只发了一边也能更新，但另一边就没有备份了。

注意：tag 的版本号要和 `Cargo.toml` 一致，否则新版装上后还会提示更新。想先给少数人试用，可以在 GitHub 勾选
「Set as a pre-release」，预发布不会推送给已安装的用户；这时**不要**在 Gitee 上发（或者也标成预发行版，应用会忽略）。

**Gitee 附件限制：** 单个附件 ≤ 100 MB，仓库附件总量 ≤ 1 GB。现在的 dmg 十几 MB，但每个版本都会占用额度，
旧版本的安装包要定期删除（在 Gitee 发行版页面编辑旧版本、删掉附件或整个发行版），建议只保留最近 10 个版本。
应用只读最新发行版，删旧版本不影响更新。

**发版脚本** `scripts/release.sh <版本> [--dry-run]`：从 `target/dist/` 取 `AI-Switch-<版本>-*.dmg`，

- 用 `gh release create v<版本> … --repo OpenTokenTeam/ai-switch --latest` 建 GitHub Release 并上传 dmg（需要先 `gh auth login`）；
- 用 Gitee API v5 建发行版（`POST /repos/gif001/ai-switch/releases`），再上传 dmg
  （`POST /repos/gif001/ai-switch/releases/{id}/attach_files`）。令牌从环境变量 `GITEE_TOKEN` 读，
  脚本不会打印令牌；没设 `GITEE_TOKEN` 时跳过 Gitee 并提示。

`--dry-run` 只打印将要执行的步骤，不调用 `gh`，也不请求 Gitee。更新说明可以写在 `target/dist/RELEASE_NOTES.md`
（以 `- ` 开头的行会作为更新说明），没有就用默认的一行。

## 测试与截图

```sh
cargo test --features screenshot      # 单元测试 + 交互测试
OT_SWITCH_SHOTS=shots cargo run --features screenshot
                                       # 依次切到各场景，离屏导出 PNG 后退出
```

`screenshot` 特性打开 GPUI 的 `test-support`，用 `Window::render_to_image` 截图，不需要系统「屏幕录制」权限。
各场景用假结果，不碰网络和本机配置。再设 `OT_SWITCH_LIVE_KEY` 和 `OT_SWITCH_LIVE_HOME`（临时目录）时，
最后用真实 Key 在该目录里完整跑一遍，截运行中和结果。
`render_to_image` 不含系统画的红绿灯，macOS 上另外把标题栏容器导出成 `titlebar.tiff`（和窗口同宽，贴着顶边），
叠到截图左上角就是窗口顶部的真实样子；控制台会打印窗口大小和红绿灯位置。

与 CLI 对比（同一个空的临时 HOME，结果应逐字节相同）：

```sh
for t in cc cdt cx gm od oc hm pi; do HOME=/tmp/cli opentoken $t -k "$KEY"; done
OT_E2E_KEY="$KEY" OT_E2E_HOME=/tmp/gui cargo test e2e_real_key -- --ignored --nocapture
diff -r /tmp/cli /tmp/gui   # Claude Desktop 条目文件名是随机 UUID，比较时需要归一
```

## 本机状态与偏好

- **API Key**：配置成功（至少一个工具保存成功）后记进偏好文件，下次启动自动填入；换了 Key 再配置成功，以新的为准。
  不用钥匙串，偏好文件权限 0600（仅本人可读写）。
- **请求地址、勾选的工具**：请求地址一直是输入框，输入即生效并记进偏好（界面保留原样输入，写入配置前按
  `configure::gateway_base` 整理：补 `https://`、去掉多余的 `/` 和末尾 `/v1`）；清空后离开输入框回到默认地址；
  不提示格式。每次勾选 / 取消勾选也记进偏好，下次启动恢复。「恢复默认」改回本渠道的默认地址，已是默认时置灰。没有记录时默认勾选 Claude Code、Claude Desktop 和 Codex（已有记录的按记录）；记录里已经没有的工具忽略。
  `cargo run` / `cargo install` 和打包的 .app 用同一份偏好文件。
- **窗口**：内容就是卡片本身、铺满窗口，大小固定为 560×441，每次居中打开，不能拖动改变大小，也不记位置。
  头部固定，下面的内容超出时（例如 8 个工具的配置结果）在卡片内部滚动，上下有渐隐提示，不撑大窗口。
  常量在 `ui/view.rs` 的 `WINDOW_W` / `WINDOW_H`。
  macOS 上标题栏透明、不显示标题文字，卡片铺到窗口顶部，红绿灯放在卡片头部那一行（`ui/view.rs` 的 `titlebar()`），
  在头部空白处按住拖动窗口（版本、主题按钮不触发拖动）；窗口标题「AI Switch」只出现在调度中心和「窗口」菜单里。
  红绿灯只保留关闭和最小化：全屏（绿色）按钮隐藏，窗口不能进入全屏（双击标题栏、菜单、⌃⌘F 都无效，`dock.rs` 的 `remove_zoom_button`）。
  其它平台保留系统标题栏。
- **界面**：默认勾选 Claude Code、Claude Desktop 和 Codex；点「一键配置」后卡片底部立即列出这次勾选的工具
  （按勾选顺序），还没完成的显示转圈「配置中…」，每个工具一完成就更新为自己的状态（已配置 / 已配置，有问题 / 配置失败），
  全部完成后主按钮才恢复、才判断「全部测试失败」提示和记住 Key。一个工具一行，不展开；
  有问题时悬停状态看具体原因（保存失败、模型列表、CC Switch、当前配置、连接测试）。
- **明暗**：右上角主题按钮点一下换一种：跟随系统（半圆图标）→ 浅色（太阳）→ 深色（月亮）→ 跟随系统，图标显示当前模式，
  悬停提示只写当前模式（跟随系统 / 浅色 / 深色）。没有记录时跟随系统，系统外观变化时实时跟着变；选择记进偏好（`theme`：
  `light` / `dark`，跟随系统不写）。`OT_SWITCH_THEME` 优先。
- 偏好文件：`~/Library/Application Support/ai-switch/prefs.json`（含 Key，权限 0600）。改名前的 `ot-switch/prefs.json` 不再使用，新版启动时直接删掉（不搬迁，新老用户都从默认开始）。

快捷键：Key 输入框里回车开始配置；任意位置 ⌘↵ 开始配置；⌘W 关闭窗口（即退出）；⌘Q 退出；请求地址输入框里回车把焦点移回 Key 输入框；
改了请求地址直接「一键配置」（点按钮、回车或 ⌘↵）就用输入框里的地址，不用确认。
其它平台把 ⌘ 换成 Ctrl。

## 渠道包

同一份代码打成三个渠道包，区别只是默认网关地址（用户仍可在界面上改网关）：

| 渠道 | 默认网关 | 安装包 |
| --- | --- | --- |
| dktoken | `https://dktoken.ctclouds.com` | `AI-Switch-<版本>-dktoken.dmg` |
| opentoken | `https://cn2.gw.opentoken.io` | `AI-Switch-<版本>-opentoken.dmg` |
| xiaozhang | `https://token.xiaozhang.ai` | `AI-Switch-<版本>-xiaozhang.dmg` |

渠道在编译时用环境变量 `OT_SWITCH_CHANNEL` 传入（`crates/ot-switch/build.rs` 校验，写错直接编译失败；不设是 opentoken），
渠道列表在 `crates/ot-switch/src/state/channel.rs`。打包：

```sh
scripts/package-macos.sh --universal --all-channels      # 三个通用包（Intel + Apple 芯片）
scripts/package-macos.sh --universal --channel dktoken   # 只打一个渠道
```

通用包需要 `rustup target add x86_64-apple-darwin aarch64-apple-darwin`。

检查更新：三个渠道包放在同一个发行版里，应用只挑自己渠道的安装包（按文件名里的 `-dktoken` / `-opentoken` / `-xiaozhang`；
不带渠道标识的老文件名 `AI-Switch-<版本>-<架构>.dmg` 算 opentoken）。单架构包（不加 `--universal`）只用于开发自测。

注意：0.0.8 及以前的老版本只认文件名里带 `arm64` / `x86_64` / `universal` 的 dmg，看不到渠道包。老用户要么手动下载新版，
要么发版时额外上传一个 `AI-Switch-<版本>-universal.dmg`（内容就是 opentoken 渠道包）给老版本升级用。

## 应用图标

来源：图标包 `SleepyCloud.icns` + `SleepyCloud.iconset`（黑色圆角方块 + 白色云朵，macOS 标准尺寸：主体 824/1024、透明背景），直接使用：

- `packaging/macos/AppIcon.icns` ← `SleepyCloud.icns`（打包 .app 时放进 `Contents/Resources`，`Info.plist` 的 `CFBundleIconFile` 为 `AppIcon`）
- `packaging/macos/AppIcon.png` ← `SleepyCloud.iconset/icon_512x512@2x.png`（1024×1024）
- `crates/ot-switch/assets/app-icon.png` ← `SleepyCloud.iconset/icon_512x512.png`（512×512，编译进二进制，控制体积）

不打包运行（`cargo run`、`cargo install` 后的 `ot-switch`）时没有 bundle，系统默认在 Dock 显示通用的可执行文件图标。
`src/dock.rs` 在启动时把编译进二进制的 `app-icon.png` 通过 `NSApplication.setApplicationIconImage` 设成应用图标，
所以从源码安装的用户在 Dock 里也能看到应用图标。截图模式会把 `NSApp` 当前的图标导出为 `<截图目录>/dock-icon.tiff` 方便核对。

以后换图标：主体宽度按 824/1024 做，替换上面三个文件即可。

异步方案见 [docs/async-runtime.md](docs/async-runtime.md)。
