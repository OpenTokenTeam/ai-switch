# GPUI 与 tokio 的协作方案（阶段 0 技术验证）

## 背景

- GPUI 自带事件循环：前台执行器跑在主线程（macOS 上是 CFRunLoop），后台执行器是 GPUI 自己的线程池。两者都**不是** tokio runtime。
- `opentoken-core` 的网络请求基于 `reqwest`（hyper），必须在 tokio 上下文中 poll，否则会 panic：`there is no reactor running`。
- 因此直接用 `cx.background_spawn(fetch_models_for_base_url(..))` 不行，需要单独的 tokio runtime。

## 方案

```text
┌──────────── 主线程（GPUI 前台） ────────────┐        ┌──── ot-tokio 线程池 ────┐
│ Button.on_click → FetchModelsView::fetch    │        │                         │
│   state = Loading; cx.notify()              │ spawn  │ fetch_models_for_base_  │
│   handle = Tokio::spawn(cx, fut) ───────────┼───────▶│   url(..).await         │
│   cx.spawn(async |this, cx| {               │        │  (reqwest / hyper)      │
│       handle.await  ◀───────────────────────┼────────┤ JoinHandle 完成        │
│       this.update(cx, |this, cx| {          │        └─────────────────────────┘
│           this.state = Done/Failed;         │
│           cx.notify() })                    │
│   })                                        │
└─────────────────────────────────────────────┘
```

1. **runtime 放在哪**：`crates/ot-switch/src/runtime.rs` 的 `Tokio` 是一个 GPUI `Global`，在 `main` 里 `gpui_kit::init(cx)` 之后用 `Tokio::init(cx)` 创建。它是 `new_multi_thread().worker_threads(2).enable_all()` 的 runtime，自带独立工作线程（线程名 `ot-tokio`），不占用主线程，也不会调用 `block_on`。
2. **任务如何派发**：`Tokio::spawn(cx, future)` 等价于 `runtime.spawn(future)`，返回 `tokio::task::JoinHandle<T>`。
3. **结果如何回传 UI**：`JoinHandle` 实现了 `Future`，且唤醒机制与执行器无关（只依赖 `Waker`），所以可以在 GPUI 前台任务 `cx.spawn(async move |this, cx| { .. })` 中直接 `.await`。完成后用 `this.update(cx, ..)` 修改状态并 `cx.notify()` 触发重绘。这一段运行在主线程，可以安全读写 Entity。
   - 不需要额外的 oneshot / channel：`JoinHandle` 本身就是 oneshot。以后需要进度事件（阶段 1）时，再用 `tokio::sync::mpsc` 或 `futures::channel::mpsc`，在 `cx.spawn` 里循环 `recv().await` 即可，模式相同。
4. **取消**：`cx.spawn` 返回的 `Task` 存在 `FetchModelsView::_fetch_task`。view 被销毁或任务被替换时，前台任务被 drop，结果直接丢弃；tokio 侧的请求会跑完（如需中途中止，可保存 `JoinHandle` 并调用 `abort()`）。
5. **防重入**：`fetch` 在 `Loading` 状态直接返回；按钮通过 `Button::loading(true)` 显示加载状态并屏蔽点击。

## 为什么不用其他做法

| 做法 | 问题 |
| --- | --- |
| `cx.background_spawn(reqwest 请求)` | GPUI 后台执行器没有 tokio reactor，reqwest 会 panic |
| 在 `on_click` 里 `runtime.block_on(..)` | 阻塞主线程，窗口卡死 |
| `#[tokio::main]` 包住 `application().run()` | GPUI 需要占用主线程跑自己的 run loop，`run()` 不返回，tokio 主任务被阻塞；也容易误在 runtime 线程里调用 UI |
| `background_spawn` 中 `Handle::block_on` | 可行，但白白占用一个 GPUI 后台线程等待网络 |

## 验证结果（macOS，2026-11-12）

- `cargo build` / `cargo clippy` 无警告。
- 真实 Key、`https://gw.opentoken.io`：拉到 89 个模型，耗时约 1.0 s，端点 `/v1/models`。
- 无效 Key：显示 `API Key 无效或无权访问模型列表（HTTP 401）`。
- 请求在 tokio 线程执行，主线程只在开始和结束时各做一次状态更新，请求期间窗口可拖动、可输入。

## 版本

- `gpui-kit = "=0.9.1"`（内含 `gpui-component 0.9.1`、`gpui-base 0.9.1`）
- GPUI：`gpui-pre 0.3.12`（由 gpui-kit 锁定，项目不直接依赖）
- `opentoken-core = "=0.0.1"`，`tokio 1`（`rt-multi-thread`）
- Rust edition 2024，本地工具链 rustc 1.98.1

## 阶段 2：一键配置

- 每个勾选的工具一个任务，全部并行：`Tokio::run(cx, configure(tool, req))`。
- `Tokio::run` 用 `spawn_blocking` + `Handle::block_on`：opentoken-core 的保存流程里夹着同步文件 IO，
  Codex 还会起子进程（`codex debug models --bundled`，最长 10 秒），不能占着 tokio 的两个工作线程；
  阻塞线程里 `block_on` 的网络请求仍然注册在同一个 runtime 的 reactor 上。
- 每个工具完成就 `this.update` 记下结果；全部完成后在卡片底部列出这次的结果。core 没有进度事件，
  所以每个工具只有「进行中 / 完成」两态；结果行只说配好了没有，模型列表、CC Switch、切换、测试的问题放在状态的悬停提示里。
- Claude Code、Desktop、Codex、Gemini CLI 切换时都会读-改-写 `~/.cc-switch/settings.json` 里各自的当前供应商指针，
  并行会互相覆盖，所以这几个工具在需要切换时用一把 `tokio::sync::Mutex` 串行，其它步骤照样并行。
  CC Switch 数据库本身有事务和 5 秒 busy_timeout，不需要额外加锁。
