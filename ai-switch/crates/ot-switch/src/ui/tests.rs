//! 交互测试：在无头窗口里渲染真实界面，模拟鼠标点击和键盘输入，检查状态。
//!
//! 运行：`cargo test --features screenshot`（需要 GPUI 的 test-support）。
//! 元素按 `debug_selector` 定位，事件走 GPUI 的 `VisualTestContext`，和真实输入同一条分发路径。
//!
//! 注意：这里不能 `use gpui_kit::*`，否则会把 `test` 宏导入进来遮住内置 `#[test]`，宏展开无限递归。

use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, Point, TestAppContext,
    VisualTestContext, WindowAppearance, WindowBounds, WindowOptions, px, size,
};

use super::view::{OtSwitch, St};
use crate::state::apps::{APPS, GW_DEFAULT};
use crate::state::configure::{Options, Tool};
use crate::state::prefs::{Prefs, ThemePref};
use crate::ui::palette;

struct Ui {
    cx: VisualTestContext,
    view: Entity<OtSwitch>,
}

impl Ui {
    fn open(cx: &mut TestAppContext) -> Self {
        Self::open_sized(cx, 680., 1400.)
    }

    /// 模拟重启：新开一个窗口，恢复上一个窗口留下的偏好。
    fn reopen(cx: &mut TestAppContext, prefs: Prefs) -> Self {
        let mut ui = Self::open(cx);
        let view = ui.view.clone();
        ui.cx
            .update(|window, cx| view.update(cx, |v, cx| v.restore(prefs, window, cx)));
        ui.frame();
        ui
    }

    fn open_sized(cx: &mut TestAppContext, w: f32, h: f32) -> Self {
        let (h, view): (AnyWindowHandle, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            palette::apply(ThemeMode::Light, cx);
            let bounds = Bounds {
                origin: Point::default(),
                size: size(px(w), px(h)),
            };
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                cx,
                |window, cx| {
                    cx.new(|cx| {
                        let mut v = OtSwitch::new(window, cx);
                        v.use_demo_runner();
                        v
                    })
                },
            )
            .expect("open test window")
        });
        let mut ui = Self {
            cx: VisualTestContext::from_window(h, cx),
            view,
        };
        ui.frame();
        ui
    }

    fn frame(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn has(&mut self, sel: &'static str) -> bool {
        self.frame();
        self.cx.debug_bounds(sel).is_some()
    }

    fn click(&mut self, sel: &'static str) {
        self.frame();
        let b = self
            .cx
            .debug_bounds(sel)
            .unwrap_or_else(|| panic!("missing {sel}"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.frame();
    }

    fn keys(&mut self, k: &str) {
        self.cx.simulate_keystrokes(k);
        self.frame();
    }

    fn type_text(&mut self, t: &str) {
        self.cx.simulate_input(t);
        self.frame();
    }

    fn read<R>(&mut self, f: impl FnOnce(&OtSwitch, &gpui_kit::App) -> R) -> R {
        let view = self.view.clone();
        self.cx.update(|_, cx| f(view.read(cx), cx))
    }

    fn label(&mut self) -> String {
        self.read(|v, _| v.go_text())
    }

    /// 推进测试时钟，直到条件成立（假的配置流程用定时器）。
    fn wait_until(&mut self, timeout: Duration, mut f: impl FnMut(&mut Self) -> bool) {
        let mut t = Duration::ZERO;
        while !f(self) {
            assert!(t < timeout, "timed out after {timeout:?}");
            self.cx
                .background_executor
                .advance_clock(Duration::from_millis(20));
            t += Duration::from_millis(20);
        }
    }
}

const TABS: [&str; 8] = ["tab-0", "tab-1", "tab-2", "tab-3", "tab-4", "tab-5", "tab-6", "tab-7"];
const ST: [&str; 8] = ["st-0", "st-1", "st-2", "st-3", "st-4", "st-5", "st-6", "st-7"];
/// `APPS` 里的下标
const CLAUDE: usize = 0;
const CODEX: usize = 1;
const GEMINI: usize = 2;
const OPENCODE: usize = 3;
const HERMES: usize = 5;
const PI: usize = 6;
const DSH: usize = 7;

/// 首次（没有偏好记录）默认勾「Claude」和「Codex」（设计稿：工具多了不再全选），可以全部取消。
fn tabs_toggle_and_button_label_follows_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CLAUDE, CODEX]);
    assert_eq!(ui.label(), "一键配置 2 个工具");
    ui.click(TABS[CODEX]);
    assert_eq!(ui.label(), "一键配置 Claude");
    ui.click(TABS[CLAUDE]);
    assert_eq!(ui.label(), "一键配置");
    ui.click(TABS[GEMINI]);
    assert_eq!(ui.label(), "一键配置 Gemini CLI");
    for (i, t) in TABS.iter().enumerate() {
        if i != GEMINI {
            ui.click(t);
        }
    }
    assert_eq!(ui.label(), "一键配置 8 个工具");
    // 设计稿没有「全选」，也没有单独的 Claude Code / Claude Desktop
    assert!(!ui.has("sel-all"));
    assert_eq!(APPS[CLAUDE].name, "Claude");
    assert_eq!(APPS[CLAUDE].tools, [Tool::Claude, Tool::Desktop]);
}

fn key_eye_toggles_mask_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.type_text("sk-ot-test-123456");
    assert_eq!(ui.read(|v, cx| v.key_text(cx)), "sk-ot-test-123456");
    assert!(ui.read(|v, cx| v.key_masked(cx)));
    ui.click("eye");
    assert!(!ui.read(|v, cx| v.key_masked(cx)));
    ui.click("eye");
    assert!(ui.read(|v, cx| v.key_masked(cx)));
}

/// 设计稿：请求地址一直是输入框，输入即生效并记住；右侧只有「恢复默认」，默认地址时置灰；
/// 没有「修改 / 确定 / 取消」，也不提示格式。
fn gateway_inline_input_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    for gone in ["gw-toggle", "gw-save", "gw-cancel", "gw-error"] {
        assert!(!ui.has(gone), "{gone}");
    }
    assert!(ui.has("gw-input") && ui.has("gw-reset"));
    let y = |ui: &mut Ui, sel: &'static str| ui.cx.debug_bounds(sel).unwrap().center().y;
    assert_eq!(y(&mut ui, "gw-input"), y(&mut ui, "gw-reset"));

    // 默认地址时「恢复默认」不响应
    ui.click("gw-reset");
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), GW_DEFAULT);

    // 输入即生效、记进偏好；界面保留原样输入（带 /v1/ 也不改）
    ui.click("gw-input");
    ui.keys("cmd-a");
    ui.type_text("https://gw.example.com/v1/");
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), "https://gw.example.com/v1/");
    assert_eq!(ui.read(|v, _| v.prefs().gateway()), "https://gw.example.com/v1/");
    // 不合法的地址也不提示
    ui.keys("cmd-a");
    ui.type_text("gw.example.com");
    assert!(!ui.has("gw-error"));
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), "gw.example.com");

    // 恢复默认：输入框和地址都回到默认
    ui.click("gw-reset");
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), GW_DEFAULT);
    assert_eq!(ui.read(|v, _| v.prefs().gateway()), GW_DEFAULT);

    // 清空就是默认（离开输入框时填回默认地址靠窗口失焦事件，测试环境里不触发，手动核对）
    ui.click("gw-input");
    ui.keys("cmd-a");
    ui.keys("backspace");
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), GW_DEFAULT);
}

fn run_status_icons_beside_names_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    // Key 太短：按钮不响应
    ui.type_text("sk");
    ui.click("go");
    assert!(!ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.statuses()), vec![None; 8]);

    // 默认的 Claude + Codex，回车开始
    ui.type_text("-ot-test-123456");
    let card_h = |ui: &mut Ui| ui.cx.debug_bounds("go").unwrap().bottom();
    let before = card_h(&mut ui);
    ui.click("key-input");
    ui.keys("enter");
    assert!(ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.label(), "正在配置 2 个工具…");
    // 先是配置中（转圈），没有悬停说明
    assert_eq!(ui.read(|v, _| v.tip_text(CODEX)), None);
    assert!(!ui.has("st-test-icon-1"));
    // 图标标在名称后面；没有单独的结果区，卡片不变高
    let st = ui.read(|v, _| v.statuses());
    assert_eq!(st[CLAUDE], Some(St::Cfg));
    assert_eq!(st[CODEX], Some(St::Cfg));
    assert!(st[GEMINI].is_none());
    assert!(ui.has(ST[CLAUDE]) && !ui.has("res-list"));
    assert_eq!(card_h(&mut ui), before);
    // 状态格在名称右边，和勾选项同一行
    let tab = ui.cx.debug_bounds(TABS[CODEX]).unwrap();
    let cell = ui.cx.debug_bounds(ST[CODEX]).unwrap();
    assert!(cell.left() > tab.left() + px(40.) && cell.size.width == px(16.));
    assert_eq!(cell.center().y, tab.center().y);
    // 进行中不能改勾选
    ui.click(TABS[GEMINI]);
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CLAUDE, CODEX]);

    // 写好后各工具用自己的配置测试：闪电，悬停说明只写「测试中」
    ui.wait_until(Duration::from_secs(3), |ui| ui.read(|v, _| v.statuses()[CODEX] == Some(St::Test)));
    assert_eq!(ui.read(|v, _| v.tip_text(CODEX)).as_deref(), Some("Codex：测试中"));
    assert!(ui.has("st-test-icon-1"));
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    let st = ui.read(|v, _| v.statuses());
    assert_eq!((st[CLAUDE], st[CODEX]), (Some(St::Ok), Some(St::Ok)));
    assert_eq!(card_h(&mut ui), before);
    assert_eq!(ui.label(), "一键配置 2 个工具");

    // 勾选 Claude 等于同时配置 Claude Code 和 Claude Desktop
    assert!(ui.read(|v, _| v.outcome(CLAUDE, 0).is_some() && v.outcome(CLAUDE, 1).is_some()));
    // 成功的悬停说明：每个工具写明写入的文件，Claude 两行分别写 Claude Code 和 Claude Desktop
    let tip = ui.read(|v, _| v.tip_text(CLAUDE)).unwrap();
    assert!(tip.starts_with("Claude Code：配置成功，已写入 ~/.claude/settings.json\n"), "{tip}");
    assert!(tip.contains("Claude Desktop：配置成功，已写入 "), "{tip}");
    let tip = ui.read(|v, _| v.tip_text(CODEX)).unwrap();
    assert_eq!(tip, "Codex：配置成功，已写入 ~/.codex/config.toml");

    // 点成功的勾选项照常取消勾选；改了勾选，状态图标全部清掉
    ui.click(TABS[GEMINI]);
    assert_eq!(ui.read(|v, _| v.statuses()), vec![None; 8]);

    // 重新配置：只标这一次的
    ui.click("key-input");
    ui.keys("enter");
    let st = ui.read(|v, _| v.statuses());
    assert_eq!((st[CLAUDE], st[CODEX], st[GEMINI]), (Some(St::Cfg), Some(St::Cfg), Some(St::Cfg)));
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.statuses()[GEMINI]), Some(St::Ok));
}

/// 各工具完成时间不同：图标按完成先后逐个更新（配置中 → 测试中 → 成功）；
/// 「Claude」一项等 Claude Code 和 Claude Desktop 都走完才变成功；全部走完才收尾（主按钮恢复、记住 Key）。
fn statuses_update_one_by_one_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    // Claude Code 最慢，Claude Desktop 次之，其它最快
    ui.view.update(&mut ui.cx, |v, _| {
        v.use_demo_runner_with(
            |t| match t {
                Tool::Claude => 1200,
                Tool::Desktop => 600,
                _ => 200,
            },
            |_| None,
        )
    });
    ui.type_text("sk-ot-test-123456");
    ui.click(TABS[GEMINI]);
    ui.click("go");
    assert_eq!(ui.read(|v, _| v.running_ids()), vec![CLAUDE, CODEX, GEMINI]);

    // 快的先进入测试中，再成功；慢的还在配置中
    ui.wait_until(Duration::from_secs(2), |ui| ui.read(|v, _| v.statuses()[CODEX] == Some(St::Test)));
    assert_eq!(ui.read(|v, _| v.statuses()[CLAUDE]), Some(St::Cfg));
    ui.wait_until(Duration::from_secs(2), |ui| ui.read(|v, _| v.statuses()[CODEX] == Some(St::Ok)));
    assert_eq!(ui.read(|v, _| v.statuses()[GEMINI]), Some(St::Ok));
    assert_eq!(ui.read(|v, _| v.running_ids()), vec![CLAUDE]);
    // 还没全部完成：主按钮仍是加载状态，不能再点，Key 还没记
    assert!(ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.label(), "正在配置 Claude…");
    assert_eq!(ui.read(|v, _| v.prefs().key.clone()), None);
    ui.click("go");
    assert_eq!(ui.read(|v, _| v.running_ids()), vec![CLAUDE]);

    // Claude Desktop 完成了，Claude Code 还在：汇总仍是进行中，悬停说明分别写
    ui.wait_until(Duration::from_secs(2), |ui| ui.read(|v, _| v.outcome(CLAUDE, 1).is_some()));
    assert!(matches!(ui.read(|v, _| v.statuses()[CLAUDE]), Some(St::Test | St::Cfg)));
    let tip = ui.read(|v, _| v.tip_text(CLAUDE)).unwrap();
    assert!(tip.contains("Claude Desktop：配置成功"), "{tip}");
    // 配置中不写悬停说明，只在测试中写「测试中」
    match ui.read(|v, _| v.statuses()[CLAUDE]) {
        Some(St::Cfg) => assert!(!tip.contains("Claude Code："), "{tip}"),
        _ => assert!(tip.contains("Claude Code：测试中"), "{tip}"),
    }
    assert!(!tip.contains("配置中"), "{tip}");

    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.statuses()[CLAUDE]), Some(St::Ok));
    assert_eq!(ui.read(|v, _| v.prefs().key.clone()).as_deref(), Some("sk-ot-test-123456"));
    assert_eq!(ui.label(), "一键配置 3 个工具");
}

/// 部分失败：失败的项显示叹号，鼠标移上去立刻出现原因浮层（原因 + 处理建议）；
/// 点叹号只看原因，不取消勾选。「Claude」一项任一失败就显示失败，浮层分别写明。
fn partial_failure_shows_reason_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.view.update(&mut ui.cx, |v, _| {
        v.use_demo_runner_with(
            |_| 200,
            |t| match t {
                Tool::Desktop => Some("HTTP 401 — Invalid API key"),
                Tool::Coexist(opentoken_core::services::coexist::CoexistTool::Opencode) => Some("请求超时（30秒）"),
                _ => None,
            },
        )
    });
    ui.type_text("sk-ot-test-123456");
    ui.click(TABS[OPENCODE]);
    ui.click("go");
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    let st = ui.read(|v, _| v.statuses());
    assert_eq!((st[CLAUDE], st[CODEX], st[OPENCODE]), (Some(St::Fail), Some(St::Ok), Some(St::Fail)));
    // 部分成功：Key 照样记住；不是全部失败，Key 下面不提示
    assert!(ui.read(|v, _| v.prefs().key.is_some()));
    assert!(!ui.has("key-hint"));

    // 悬停叹号：浮层出现，写原因和建议
    assert!(!ui.has("err-tip"));
    let at = ui.cx.debug_bounds(ST[OPENCODE]).unwrap().center();
    ui.cx.simulate_mouse_move(at, None, Modifiers::none());
    ui.frame();
    assert!(ui.has("err-tip"));
    assert_eq!(ui.read(|v, _| v.tip_shown()), Some(OPENCODE));
    let tip = ui.read(|v, _| v.tip_text(OPENCODE)).unwrap();
    assert_eq!(tip, "OpenCode 配置失败\n网关没有响应 超时 30s\n检查网关地址和网络，稍后重试");
    // 浮层在叹号下方（不挡叹号），也不进标题栏
    let tip_b = ui.cx.debug_bounds("err-tip").unwrap();
    let st_b = ui.cx.debug_bounds(ST[OPENCODE]).unwrap();
    assert!(tip_b.top() >= st_b.bottom(), "{tip_b:?} {st_b:?}");
    assert!(tip_b.top() >= px(56.), "{tip_b:?}");
    // 移开就消失
    ui.cx.simulate_mouse_move(Point::default(), None, Modifiers::none());
    ui.frame();
    assert!(!ui.has("err-tip"));

    // 点叹号：只看原因，不取消勾选
    ui.click(ST[CLAUDE]);
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CLAUDE, CODEX, OPENCODE]);
    assert!(ui.has("err-tip"));
    let tip = ui.read(|v, _| v.tip_text(CLAUDE)).unwrap();
    assert!(tip.starts_with("Claude 配置失败\n"), "{tip}");
    assert!(tip.contains("Claude Code：配置成功，已写入 ~/.claude/settings.json\n"), "{tip}");
    assert!(tip.contains("Claude Desktop：API Key 无效或已过期 HTTP 401\n检查 Key 是否复制完整，或在控制台重新生成"), "{tip}");
    // 成功的项没有失败浮层
    assert_eq!(ui.read(|v, _| v.tip_text(CODEX)).unwrap(), "Codex：配置成功，已写入 ~/.codex/config.toml");
}

/// DeepSeek Harness：成功时和其它工具一样只写写入的桌面端配置；网关没有 DeepSeek 模型时失败原因说清楚。
fn dsh_tip_and_failure_impl(cx: &mut TestAppContext) {
    use opentoken_core::services::coexist::CoexistTool;
    let mut ui = Ui::open(cx);
    assert_eq!(APPS[DSH].name, "DeepSeek Harness");
    assert_eq!(APPS[DSH].tools, [Tool::Coexist(CoexistTool::Dsh)]);
    ui.view.update(&mut ui.cx, |v, _| v.use_demo_runner_with(|_| 200, |_| None));
    ui.type_text("sk-ot-test-123456");
    ui.click(TABS[DSH]);
    ui.click(TABS[OPENCODE]);
    ui.click("go");
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.statuses()[DSH]), Some(St::Ok));
    assert_eq!(
        ui.read(|v, _| v.tip_text(DSH)).unwrap(),
        "DeepSeek Harness：配置成功，已写入 ~/.dsh/profiles/desktop/cordis.patch.yml"
    );
    assert_eq!(
        ui.read(|v, _| v.tip_text(OPENCODE)).unwrap(),
        "OpenCode：配置成功，已写入 ~/.config/opencode/opencode.json"
    );

    ui.view.update(&mut ui.cx, |v, _| {
        v.use_demo_runner_with(
            |_| 200,
            |t| match t {
                Tool::Coexist(CoexistTool::Dsh | CoexistTool::Hermes) => Some("HTTP 404 — model not found: x"),
                _ => None,
            },
        )
    });
    ui.click(TABS[OPENCODE]);
    ui.click(TABS[HERMES]);
    ui.click("go");
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    ui.click(ST[DSH]);
    assert_eq!(
        ui.read(|v, _| v.tip_text(DSH)).unwrap(),
        "DeepSeek Harness 配置失败\n网关上没有测试用的 DeepSeek 模型 HTTP 404\n在网关开通 DeepSeek 模型后重试"
    );
    // 其它工具的说法不变
    ui.click(ST[HERMES]);
    assert!(ui.read(|v, _| v.tip_text(HERMES)).unwrap().contains("网关上没有这个工具默认用的模型"));
}

/// 全部失败（Key 或网关不对）：Key 下面写设计稿的提示，不记 Key；改 Key 时提示和图标一起清掉。
fn all_failed_hint_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.view.update(&mut ui.cx, |v, _| {
        v.use_demo_runner_with(|_| 200, |_| Some("API Key 无效或无权访问模型列表（HTTP 401）"))
    });
    ui.type_text("sk-ot-bad-123456");
    ui.click("go");
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.statuses()[CLAUDE]), Some(St::Fail));
    assert_eq!(ui.read(|v, _| v.statuses()[CODEX]), Some(St::Fail));
    assert!(ui.has("key-hint"));
    assert_eq!(ui.read(|v, _| v.prefs().key.clone()), None);
    let tip = ui.read(|v, _| v.tip_text(CODEX)).unwrap();
    assert!(tip.contains("API Key 无效或已过期 HTTP 401"), "{tip}");

    ui.click("key-input");
    ui.type_text("7");
    assert!(!ui.has("key-hint"));
    assert_eq!(ui.read(|v, _| v.statuses()), vec![None; 8]);
}

/// 写入前的检查不通过（地址不对、Key 无效）：一个工具都不写，全部标失败，原因写清楚，不记 Key。
fn preflight_failure_writes_nothing_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.view.update(&mut ui.cx, |v, _| v.use_demo_preflight_fail("HTTP 404 (https://x.io/v1/models)"));
    ui.type_text("sk-ot-test-123456");
    ui.click("go");
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
    for i in ui.read(|v, _| v.selected_ids()) {
        assert_eq!(ui.read(|v, _| v.statuses()[i]), Some(St::Fail), "{i}");
        // 没有写入：结果里没有写入的文件
        assert!(ui.read(|v, _| v.outcome(i, 0).is_some_and(|o| o.file.is_none())), "{i}");
    }
    let tip = ui.read(|v, _| v.tip_text(CODEX)).unwrap();
    assert!(tip.contains("请求地址不是可用的网关地址"), "{tip}");
    assert!(ui.has("key-hint"));
    assert_eq!(ui.read(|v, _| v.prefs().key.clone()), None);
}

/// 改完请求地址直接点「一键配置」或按 ⌘↵：用输入框里的地址开始，不用确认。
fn run_uses_typed_gateway_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.type_text("sk-ot-test-123456");
    ui.click("gw-input");
    ui.keys("cmd-a");
    ui.type_text("https://gw.example.com");
    ui.click("go");
    assert!(ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.prefs().gateway()), "https://gw.example.com");
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));

    ui.click("gw-input");
    ui.keys("cmd-a");
    ui.type_text("https://gw2.example.com");
    ui.cx.update(|_, cx| super::view::bind_keys(cx));
    ui.keys(super::view::keys::CONFIGURE);
    assert!(ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), "https://gw2.example.com");
    ui.wait_until(Duration::from_secs(3), |ui| !ui.read(|v, _| v.is_busy()));
}

/// 版本按钮：版本号 → 检查中 → 已是最新，2 秒后回到版本号。
fn version_latest_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    let cur = crate::state::update::CURRENT;
    let mut m = crate::state::update::demo_manifest();
    m.version = cur.into();
    ui.view.update(&mut ui.cx, |v, _| v.use_demo_updater(Ok(m)));
    assert_eq!(ui.read(|v, _| v.ver_state()), "idle");
    ui.click("ver");
    assert_eq!(ui.read(|v, _| v.ver_state()), "checking");
    // 检查中再点不响应
    ui.click("ver");
    assert_eq!(ui.read(|v, _| v.ver_state()), "checking");
    ui.wait_until(Duration::from_secs(2), |ui| ui.read(|v, _| v.ver_state()) != "checking");
    assert_eq!(ui.read(|v, _| v.ver_state()), "latest");
    ui.wait_until(Duration::from_secs(3), |ui| ui.read(|v, _| v.ver_state()) == "idle");
}

/// 拉取失败按「检查失败」处理，2 秒后恢复，不影响配置。
fn version_check_failed_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.view
        .update(&mut ui.cx, |v, _| v.use_demo_updater(Err("无法连接更新服务器".into())));
    ui.click("ver");
    ui.wait_until(Duration::from_secs(2), |ui| ui.read(|v, _| v.ver_state()) != "checking");
    assert_eq!(ui.read(|v, _| v.ver_state()), "failed");
    ui.wait_until(Duration::from_secs(3), |ui| ui.read(|v, _| v.ver_state()) == "idle");
    ui.type_text("sk-ot-test-123456");
    ui.click("go");
    assert!(ui.read(|v, _| v.is_busy()));
}

/// 有新版本：按钮变成新版本号，点一下直接下载（不弹层），下载中按钮显示百分比且不可点，下完变成「重启安装」。
fn version_update_download_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.click("ver");
    ui.wait_until(Duration::from_secs(2), |ui| ui.read(|v, _| v.ver_state()) != "checking");
    assert_eq!(ui.read(|v, _| v.ver_state()), "update");

    ui.click("ver");
    assert_eq!(ui.read(|v, _| v.ver_state()), "downloading");
    assert!(ui.has("ver-pct"));
    // 没有更新说明弹层
    assert!(!ui.has("ver-pop") && !ui.has("vp-dl"));
    // 下载中再点不响应
    ui.click("ver");
    assert_eq!(ui.read(|v, _| v.ver_state()), "downloading");
    ui.wait_until(Duration::from_secs(3), |ui| ui.read(|v, _| v.ver_state()) == "ready");
    assert!(!ui.has("ver-pct"));
    assert_eq!(ui.read(|v, _| v.installs()), 0);
    ui.click("ver");
    assert_eq!(ui.read(|v, _| v.installs()), 1);
    // 准备新版本时显示「安装中」，不可再点
    assert_eq!(ui.read(|v, _| v.ver_state()), "installing");
    ui.click("ver");
    assert_eq!(ui.read(|v, _| v.installs()), 1);
}

/// 窗口大小固定：配置前后卡片都不变高，没有单独的结果区；头部（版本、主题按钮）一直在。
fn fixed_window_no_result_area_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open_sized(cx, super::view::WINDOW_W, super::view::WINDOW_H);
    assert!(ui.has("go"));
    let go = ui.cx.debug_bounds("go").unwrap();
    assert!(!ui.has("fade-bottom") && !ui.has("fade-top"));
    for scene in ["result-all", "running", "failed"] {
        ui.cx.update(|window, cx| {
            ui.view.update(cx, |v, cx| v.demo(scene, window, cx));
        });
        ui.frame();
        assert!(ui.has(ST[PI]) || scene == "running");
        assert!(!ui.has("res-list"), "{scene}");
        assert_eq!(ui.cx.debug_bounds("go").unwrap(), go, "{scene}");
        assert!(!ui.has("fade-bottom") && !ui.has("fade-top"), "{scene}");
    }
    let vp = ui.cx.update(|window, _| window.viewport_size());
    assert_eq!(vp.height, px(super::view::WINDOW_H));
    let ver = ui.cx.debug_bounds("ver").unwrap();
    assert!(ver.top() < px(20.), "{ver:?}");
    // 「failed」场景：OpenCode 失败浮层在窗口里，没被裁掉
    assert!(ui.has("err-tip"));
    let tip = ui.cx.debug_bounds("err-tip").unwrap();
    assert!(tip.left() >= px(0.) && tip.right() <= px(super::view::WINDOW_W) && tip.top() >= px(0.), "{tip:?}");
    assert_eq!(ui.read(|v, _| v.statuses()[HERMES]), Some(St::Fail));
}

/// 三个保存选项先不显示，一律按默认值（等同 CLI 不带 --overwrite / --no-switch / --no-ccswitch）。
fn options_hidden_use_defaults_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    for sel in ["opt-overwrite", "opt-no-switch", "opt-no-ccswitch"] {
        assert!(!ui.has(sel), "{sel} should be hidden");
    }
    assert_eq!(ui.read(|v, _| v.options()), Options::default());
}

/// macOS 卡片头部兼做标题栏：在空白处按下准备拖动窗口（移动时才真正拖，测试平台不支持拖窗口，只看状态），
/// 松开取消；按在版本、主题按钮上不拖，按钮照常响应。
fn head_drags_window_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open_sized(cx, super::view::WINDOW_W, super::view::WINDOW_H);
    let head = ui.cx.debug_bounds("head").unwrap();
    assert_eq!(head.top(), px(0.));
    assert_eq!(head.size.height, px(57.));
    let blank = gpui_kit::point(head.left() + px(40.), head.center().y);
    ui.cx.simulate_mouse_down(blank, gpui_kit::MouseButton::Left, Modifiers::none());
    assert_eq!(ui.read(|v, _| v.head_dragging()), super::view::CUSTOM_TITLEBAR);
    ui.cx.simulate_mouse_up(blank, gpui_kit::MouseButton::Left, Modifiers::none());
    assert!(!ui.read(|v, _| v.head_dragging()));

    for sel in ["ver", "theme"] {
        let b = ui.cx.debug_bounds(sel).unwrap();
        ui.cx.simulate_mouse_down(b.center(), gpui_kit::MouseButton::Left, Modifiers::none());
        assert!(!ui.read(|v, _| v.head_dragging()), "{sel}");
        ui.cx.simulate_mouse_up(b.center(), gpui_kit::MouseButton::Left, Modifiers::none());
        ui.frame();
    }
    assert_eq!(ui.read(|v, _| v.ver_state()), "checking");
    assert_eq!(ui.read(|v, _| v.prefs().theme), Some(ThemePref::Light));
}

fn is_dark(ui: &mut Ui) -> bool {
    ui.cx.update(|_, cx| Theme::global(cx).is_dark())
}

fn system_appearance(ui: &mut Ui, a: WindowAppearance) {
    let view = ui.view.clone();
    ui.cx
        .update(|window, cx| view.update(cx, |v, cx| v.system_appearance_changed(a, window, cx)));
    ui.frame();
}

/// 主题按钮：默认跟随系统，点一下换一种：跟随系统 → 浅色 → 深色 → 跟随系统；不弹菜单。
/// 悬停提示只写当前模式；选了浅色 / 深色后系统外观变化不跟。
fn theme_button_cycles_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    assert_eq!(ui.read(|v, _| v.prefs().theme), None);
    assert_eq!(ui.read(|v, _| v.theme_tip()), "跟随系统");
    // 跟随系统：测试窗口是浅色，系统变深就变深、变浅就变浅
    assert!(!is_dark(&mut ui));
    system_appearance(&mut ui, WindowAppearance::Dark);
    assert!(is_dark(&mut ui));
    system_appearance(&mut ui, WindowAppearance::Light);
    assert!(!is_dark(&mut ui));

    ui.click("theme");
    assert_eq!(ui.read(|v, _| v.prefs().theme), Some(ThemePref::Light));
    assert!(!is_dark(&mut ui));
    assert_eq!(ui.read(|v, _| v.theme_tip()), "浅色");
    assert!(!ui.has("theme-menu"));
    system_appearance(&mut ui, WindowAppearance::Dark);
    assert!(!is_dark(&mut ui));

    ui.click("theme");
    assert_eq!(ui.read(|v, _| v.prefs().theme), Some(ThemePref::Dark));
    assert!(is_dark(&mut ui));
    assert_eq!(ui.read(|v, _| v.theme_tip()), "深色");
    system_appearance(&mut ui, WindowAppearance::Light);
    assert!(is_dark(&mut ui));

    // 回到跟随系统：立即按系统外观（测试窗口是浅色）
    ui.click("theme");
    assert_eq!(ui.read(|v, _| v.prefs().theme), None);
    assert!(!is_dark(&mut ui));
    assert_eq!(ui.read(|v, _| v.theme_tip()), "跟随系统");
}

/// 主题选择记进偏好，重开后恢复；已有 light / dark 偏好的保持。
fn theme_pref_survives_reopen_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.click("theme");
    ui.click("theme");
    let prefs = ui.read(|v, _| v.prefs().clone());
    assert_eq!(prefs.theme, Some(ThemePref::Dark));
    let mut ui = Ui::reopen(cx, prefs);
    assert_eq!(ui.read(|v, _| v.prefs().theme), Some(ThemePref::Dark));
    // 重开后接着循环：深色 → 跟随系统
    ui.click("theme");
    assert_eq!(ui.read(|v, _| v.prefs().theme), None);
    let prefs = ui.read(|v, _| v.prefs().clone());
    let mut ui = Ui::reopen(cx, prefs);
    assert_eq!(ui.read(|v, _| v.prefs().theme), None);

    let light = Prefs {
        theme: Some(ThemePref::Light),
        ..Default::default()
    };
    let mut ui2 = Ui::reopen(cx, light);
    assert_eq!(ui2.read(|v, _| v.theme_tip()), "浅色");
}

#[test]
fn theme_cycle_order() {
    use super::view::next_theme;
    assert_eq!(next_theme(None), Some(ThemePref::Light));
    assert_eq!(next_theme(Some(ThemePref::Light)), Some(ThemePref::Dark));
    assert_eq!(next_theme(Some(ThemePref::Dark)), None);
}

/// Key 下面平时没有提示行，只在有话要说时出现；焦点不在输入框时 ⌘↵ 也能开始。
fn key_hint_and_shortcut_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    assert!(!ui.has("key-hint"));
    ui.type_text("sk-ot test");
    assert!(ui.has("key-hint"));
    ui.keys("backspace backspace backspace backspace backspace");
    ui.type_text("-test-123456");
    assert!(!ui.has("key-hint"));

    ui.click("tab-1");
    ui.cx.update(|_, cx| super::view::bind_keys(cx));
    ui.keys(super::view::keys::CONFIGURE);
    assert!(ui.read(|v, _| v.is_busy()));
}

/// 改过的请求地址、勾选记进偏好，重开后恢复（输入框里也是）；「恢复默认」后重开是默认地址。
fn prefs_survive_reopen_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    assert_eq!(ui.read(|v, _| v.prefs().clone()), Prefs::default());
    ui.click("gw-input");
    ui.keys("cmd-a");
    ui.type_text("https://gw.example.com");
    ui.click(TABS[CLAUDE]);
    ui.click(TABS[GEMINI]);
    ui.click(TABS[PI]);
    let prefs = ui.read(|v, _| v.prefs().clone());
    assert!(prefs.theme.is_none());
    assert_eq!(prefs.tools, Some(vec!["Codex".into(), "Gemini CLI".into(), "PI".into()]));

    let mut ui = Ui::reopen(cx, prefs);
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), "https://gw.example.com");
    assert_eq!(ui.read(|v, cx| v.gateway_text(cx)), "https://gw.example.com");
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CODEX, GEMINI, PI]);
    assert_eq!(ui.label(), "一键配置 3 个工具");

    ui.click("gw-reset");
    let prefs = ui.read(|v, _| v.prefs().clone());
    let mut ui = Ui::reopen(cx, prefs);
    assert_eq!(ui.read(|v, _| v.gateway().to_string()), GW_DEFAULT);
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CODEX, GEMINI, PI]);
}

/// 已有偏好记录的用户不受新默认勾选影响；旧版本分开记的 Claude Code / Claude Desktop
/// 任一勾过就勾上「Claude」，下次保存写成新名称。
fn old_selection_record_migrates_impl(cx: &mut TestAppContext) {
    let names = |v: &[&str]| Prefs {
        tools: Some(v.iter().map(|s| s.to_string()).collect()),
        ..Default::default()
    };
    let mut ui = Ui::reopen(cx, names(&["Claude Code", "Codex"]));
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CLAUDE, CODEX]);
    let mut ui = Ui::reopen(cx, names(&["Claude Desktop", "Hermes"]));
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CLAUDE, HERMES]);
    ui.click(TABS[PI]);
    assert_eq!(
        ui.read(|v, _| v.prefs().tools.clone()),
        Some(vec!["Claude".into(), "Hermes".into(), "PI".into()])
    );
    let mut ui = Ui::reopen(cx, names(&["Gemini CLI"]));
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![GEMINI]);
    // 旧版本没有勾 Claude 的记录，迁移后也不勾
    let mut ui = Ui::reopen(cx, names(&["Codex", "Atomcode"]));
    assert_eq!(ui.read(|v, _| v.selected_ids()), vec![CODEX]);
}

/// Key 配置成功后才记住，重开自动填入；换了新 Key 再配置，以新的为准。
fn key_remembered_after_success_impl(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx);
    ui.click("key-input");
    ui.type_text("sk-ot-first1");
    // 还没配置：不记
    assert_eq!(ui.read(|v, _| v.prefs().key.clone()), None);
    ui.keys("enter");
    ui.wait_until(Duration::from_secs(5), |ui| !ui.read(|v, _| v.is_busy()));
    assert_eq!(ui.read(|v, _| v.prefs().key.clone()).as_deref(), Some("sk-ot-first1"));

    let prefs = ui.read(|v, _| v.prefs().clone());
    let mut ui = Ui::reopen(cx, prefs);
    assert_eq!(ui.read(|v, cx| v.key_text(cx)), "sk-ot-first1");

    // 清空换新 Key 再配置
    ui.click("key-input");
    ui.keys("cmd-a backspace");
    ui.type_text("sk-ot-second2");
    ui.keys("enter");
    ui.wait_until(Duration::from_secs(5), |ui| !ui.read(|v, _| v.is_busy()));
    let prefs = ui.read(|v, _| v.prefs().clone());
    assert_eq!(prefs.key.as_deref(), Some("sk-ot-second2"));
    let mut ui = Ui::reopen(cx, prefs);
    assert_eq!(ui.read(|v, cx| v.key_text(cx)), "sk-ot-second2");
}

#[test]
fn seven_items_registered() {
    assert_eq!(APPS.len(), TABS.len());
}

// ---------- 入口：带宏的函数只做转发 ----------

#[gpui_kit::test]
fn tabs_toggle_and_button_label_follows(cx: &mut TestAppContext) {
    tabs_toggle_and_button_label_follows_impl(cx)
}

#[gpui_kit::test]
fn key_eye_toggles_mask(cx: &mut TestAppContext) {
    key_eye_toggles_mask_impl(cx)
}

#[gpui_kit::test]
fn gateway_inline_input(cx: &mut TestAppContext) {
    gateway_inline_input_impl(cx)
}

#[gpui_kit::test]
fn prefs_survive_reopen(cx: &mut TestAppContext) {
    prefs_survive_reopen_impl(cx)
}

#[gpui_kit::test]
fn old_selection_record_migrates(cx: &mut TestAppContext) {
    old_selection_record_migrates_impl(cx)
}

#[gpui_kit::test]
fn key_remembered_after_success(cx: &mut TestAppContext) {
    key_remembered_after_success_impl(cx)
}

#[gpui_kit::test]
fn run_status_icons_beside_names(cx: &mut TestAppContext) {
    run_status_icons_beside_names_impl(cx)
}

#[gpui_kit::test]
fn statuses_update_one_by_one(cx: &mut TestAppContext) {
    statuses_update_one_by_one_impl(cx)
}

#[gpui_kit::test]
fn dsh_tip_and_failure(cx: &mut TestAppContext) {
    dsh_tip_and_failure_impl(cx)
}

#[gpui_kit::test]
fn partial_failure_shows_reason(cx: &mut TestAppContext) {
    partial_failure_shows_reason_impl(cx)
}

#[gpui_kit::test]
fn preflight_failure_writes_nothing(cx: &mut TestAppContext) {
    preflight_failure_writes_nothing_impl(cx)
}

#[gpui_kit::test]
fn all_failed_hint(cx: &mut TestAppContext) {
    all_failed_hint_impl(cx)
}

#[gpui_kit::test]
fn run_uses_typed_gateway(cx: &mut TestAppContext) {
    run_uses_typed_gateway_impl(cx)
}

#[gpui_kit::test]
fn key_hint_and_shortcut(cx: &mut TestAppContext) {
    key_hint_and_shortcut_impl(cx)
}

#[gpui_kit::test]
fn options_hidden_use_defaults(cx: &mut TestAppContext) {
    options_hidden_use_defaults_impl(cx)
}

#[gpui_kit::test]
fn version_latest(cx: &mut TestAppContext) {
    version_latest_impl(cx)
}

#[gpui_kit::test]
fn version_check_failed(cx: &mut TestAppContext) {
    version_check_failed_impl(cx)
}

#[gpui_kit::test]
fn version_update_download(cx: &mut TestAppContext) {
    version_update_download_impl(cx)
}

#[gpui_kit::test]
fn fixed_window_no_result_area(cx: &mut TestAppContext) {
    fixed_window_no_result_area_impl(cx)
}

#[gpui_kit::test]
fn head_drags_window(cx: &mut TestAppContext) {
    head_drags_window_impl(cx)
}

#[gpui_kit::test]
fn theme_button_cycles(cx: &mut TestAppContext) {
    theme_button_cycles_impl(cx)
}

#[gpui_kit::test]
fn theme_pref_survives_reopen(cx: &mut TestAppContext) {
    theme_pref_survives_reopen_impl(cx)
}
