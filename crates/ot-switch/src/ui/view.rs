//! 主界面：按设计稿 simple-v3.html 实现；「一键配置」调用 opentoken-core 的保存流程（见 `state::configure`）。
//! 配置进度不另开结果区，直接标在每个勾选项名称后面：测试中 → 配置中 → 配置成功 / 失败。

use std::cell::RefCell;
#[cfg(feature = "screenshot")]
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt as _;
use futures::future::LocalBoxFuture;

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, ThemeMode, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::runtime::Tokio;
use crate::state::apps::{APPS, AppSpec, GW_DEFAULT, Mark, default_selection};
use crate::state::install::{self, Installed};
use crate::state::configure::{
    self, Failure, Options, Outcome, Request, ST_FAIL, ST_OK, ST_TEST, Tool, tilde,
};
use crate::state::prefs::{Prefs, ThemePref};
use crate::state::update::{self, Manifest, Progress};
use crate::ui::icons::{
    ARC, AUTO, CHECK, DOWNLOAD, EYE, EYE_OFF, FAIL, MOON, OK, SUN, TEST, WARN,
};
use crate::ui::palette::{self, Palette, R, R_SM, R_XS};

actions!(ot_switch, [Configure]);

/// 是否显示「覆盖本地配置 / 不切换 / 不同步 CC Switch」三个选项。先不显示，固定用默认值：
/// 新增独立的 OpenToken 配置、保存后切换、同步 CC Switch（等同 CLI 不带这三个参数）。
const SHOW_OPTS: bool = false;
/// 窗口固定为设计稿卡片的大小：宽度是 `.wrap` 的 max-width，高度是 Chrome 无头渲染设计稿
/// 默认状态（未配置、无结果）时卡片的实际高度 440.5px，向上取整。不能拖动改变大小，内容多了在卡片里滚动。
pub const WINDOW_W: f32 = 560.;
pub const WINDOW_H: f32 = 441.;

/// macOS：标题栏透明、不显示标题文字，卡片铺到窗口顶部，红绿灯和卡片头部在同一行；
/// 窗口改由卡片头部拖动（见 `render_head`）。其它平台保留系统标题栏。
pub const CUSTOM_TITLEBAR: bool = cfg!(target_os = "macos");
/// 卡片头部高度：上下各 14px + 28px 按钮（不含底边线）。
const HEAD_H: f32 = 56.;

/// 窗口标题只在调度中心、「窗口」菜单里出现，标题栏上不显示（macOS）。
pub fn titlebar() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("AI Switch".into()),
        appears_transparent: CUSTOM_TITLEBAR,
        // 红绿灯按钮 14px 高，(56 - 14) / 2 = 21：在头部里竖直居中
        traffic_light_position: CUSTOM_TITLEBAR.then(|| point(px(20.), px(21.))),
    }
}

/// 快捷键：macOS 用 ⌘，其它平台用 Ctrl。`KeyBinding::new` 不认 `secondary-`（它不知道目标系统）。
pub mod keys {
    #[cfg(target_os = "macos")]
    pub const QUIT: &str = "cmd-q";
    #[cfg(target_os = "macos")]
    pub const CLOSE: &str = "cmd-w";
    #[cfg(target_os = "macos")]
    pub const CONFIGURE: &str = "cmd-enter";
    #[cfg(not(target_os = "macos"))]
    pub const QUIT: &str = "ctrl-q";
    #[cfg(not(target_os = "macos"))]
    pub const CLOSE: &str = "ctrl-w";
    #[cfg(not(target_os = "macos"))]
    pub const CONFIGURE: &str = "ctrl-enter";
}

/// 主界面的快捷键：焦点不在 Key 输入框时，⌘↵（其它平台 Ctrl+Enter）也能开始配置。
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(keys::CONFIGURE, Configure, Some("OtSwitch"))]);
}

/// 配置这一步的结果：写好了等测试，或写入失败的原因。
type Written = Result<configure::Written, Failure>;
type WriteFn = dyn Fn(Tool, Request, &App) -> LocalBoxFuture<'static, Written>;
type TestFn = dyn Fn(configure::Written, &App) -> LocalBoxFuture<'static, Outcome>;
type PreflightFn = dyn Fn(Request, &App) -> LocalBoxFuture<'static, Result<(), Failure>>;

/// 测试中至少显示这么久，闪电图标才看得见（设计稿演示里测试这一步是 600ms）。
const MIN_TEST: Duration = Duration::from_millis(600);

/// 执行一个工具的两步：配置（[`configure::write`]）→ 测试（[`configure::check`]，各工具用自己的配置分别发测试请求）。
/// 界面里走 tokio + opentoken-core；交互测试和截图换成不碰网络的假结果。
#[derive(Clone)]
struct Runner {
    /// 写入前检查网关和 Key（见 `configure::preflight`），不通过就一个工具都不写。
    preflight: Rc<PreflightFn>,
    write: Rc<WriteFn>,
    test: Rc<TestFn>,
}

fn real_runner() -> Runner {
    Runner {
        preflight: Rc::new(|req, cx| {
            let job = Tokio::run(cx, configure::preflight(req));
            async move {
                job.await
                    .unwrap_or_else(|e| Err(Failure::classify(&format!("内部错误：{e}"))))
            }
            .boxed_local()
        }),
        write: Rc::new(|tool, req, cx| {
            let job = Tokio::run(cx, configure::write(tool, req));
            async move {
                job.await
                    .unwrap_or_else(|e| Err(Failure::write(&format!("内部错误：{e}"))))
            }
            .boxed_local()
        }),
        test: Rc::new(|w, cx| {
            let job = Tokio::run(cx, configure::check(w));
            let min = cx.background_executor().timer(MIN_TEST);
            async move {
                let out = job
                    .await
                    .unwrap_or_else(|e| Outcome::failed(format!("内部错误：{e}")));
                min.await;
                out
            }
            .boxed_local()
        }),
    }
}

type CheckFn = dyn Fn(&App) -> LocalBoxFuture<'static, Result<Manifest, String>>;
type DownloadFn =
    dyn Fn(Manifest, Arc<Progress>, &App) -> LocalBoxFuture<'static, Result<PathBuf, String>>;
type InstallFn = dyn Fn(PathBuf, &App) -> LocalBoxFuture<'static, Result<Installed, String>>;

/// 检查更新、下载安装包、安装。界面里走网络；交互测试和截图换成假的。
#[derive(Clone)]
struct Updater {
    check: Rc<CheckFn>,
    download: Rc<DownloadFn>,
    install: Rc<InstallFn>,
    /// 假的安装被点了几次（交互测试用）。
    #[cfg(all(test, feature = "screenshot"))]
    installs: Rc<Cell<u32>>,
}

fn joined<T>(r: Result<Result<T, String>, tokio::task::JoinError>) -> Result<T, String> {
    r.unwrap_or_else(|e| Err(format!("内部错误：{e}")))
}

fn real_updater() -> Updater {
    Updater {
        check: Rc::new(|cx| {
            let job = Tokio::run(cx, update::fetch_latest(update::endpoints()));
            async move { joined(job.await) }.boxed_local()
        }),
        download: Rc::new(|m, progress, cx| {
            let job = Tokio::run(cx, update::download(m, update::download_dir(), progress));
            async move { joined(job.await) }.boxed_local()
        }),
        install: Rc::new(install),
        #[cfg(all(test, feature = "screenshot"))]
        installs: Rc::default(),
    }
}

/// 「重启安装」：在后台线程把新版本拷到旧应用旁边并起好替换进程（见 `state::install`），
/// 回来后界面退出，替换进程换好应用再打开。拷贝要一两秒，不能卡界面。
fn install(path: PathBuf, cx: &App) -> LocalBoxFuture<'static, Result<Installed, String>> {
    let job = cx.background_executor().spawn(async move { install::install(&path) });
    job.boxed_local()
}

/// 假的更新服务：0.9 秒后返回 `remote`；下载 1 秒走完，不落盘；安装只计数。
#[cfg(feature = "screenshot")]
fn demo_updater(remote: Result<Manifest, String>) -> Updater {
    let installs: Rc<Cell<u32>> = Rc::default();
    Updater {
        check: Rc::new(move |cx| {
            let wait = cx.background_executor().timer(Duration::from_millis(900));
            let remote = remote.clone();
            async move {
                wait.await;
                remote
            }
            .boxed_local()
        }),
        download: Rc::new(|m, progress, cx| {
            let ex = cx.background_executor().clone();
            async move {
                for i in 1..=10 {
                    ex.timer(Duration::from_millis(100)).await;
                    progress.set(i * 10, 100);
                }
                Ok(std::env::temp_dir().join(update::file_name(&m)))
            }
            .boxed_local()
        }),
        install: Rc::new({
            let installs = installs.clone();
            move |_, _| {
                installs.set(installs.get() + 1);
                async { Ok(Installed::Relaunch) }.boxed_local()
            }
        }),
        #[cfg(all(test, feature = "screenshot"))]
        installs,
    }
}

/// 右上角版本按钮：平时是版本号 → 检查中 → 已是最新 / 检查失败（2 秒后回到版本号），或者有新版本。
#[derive(Clone, Debug, PartialEq)]
enum Ver {
    Idle,
    Checking,
    Latest,
    Failed(String),
    Update(Manifest),
}

/// 安装包下载：有新版本时点版本按钮直接开始，进度显示在按钮上，下完按钮变成「重启安装」。
#[derive(Clone, Debug)]
enum Dl {
    None,
    Going(Arc<Progress>),
    Ready(PathBuf),
    /// 点了「重启安装」，正在准备新版本。
    Installing,
    Failed(String),
}

#[cfg(feature = "screenshot")]
fn demo_runner() -> Runner {
    demo_runner_with(|_| 300, |_| None)
}

/// 假的配置流程：每个工具配置、测试各等 `delay(tool) / 2` 毫秒，用来模拟先后完成；
/// `fail(tool)` 给出原始错误时，这个工具在测试这一步失败。
#[cfg(feature = "screenshot")]
fn demo_runner_with(delay: fn(Tool) -> u64, fail: fn(Tool) -> Option<&'static str>) -> Runner {
    let half = move |tool, cx: &App| {
        cx.background_executor()
            .timer(Duration::from_millis(delay(tool) / 2))
    };
    Runner {
        preflight: Rc::new(|_, _| async { Ok(()) }.boxed_local()),
        write: Rc::new(move |tool, _, cx| {
            let wait = half(tool, cx);
            async move {
                wait.await;
                Ok(configure::Written::demo(tool))
            }
            .boxed_local()
        }),
        test: Rc::new(move |w, cx| {
            let tool = w.tool();
            let wait = half(tool, cx);
            async move {
                wait.await;
                let mut o = Outcome::demo(tool);
                o.fail = fail(tool).map(|raw| Failure::classify(raw).for_tool(tool));
                o
            }
            .boxed_local()
        }),
    }
}

/// 一个工具这次配置走到哪一步。
#[derive(Clone, Debug)]
// 一共十来个工具，不值得为省内存装箱
#[allow(clippy::large_enum_variant)]
enum Step {
    Test,
    Cfg,
    Done(Outcome),
}

/// 勾选项名称后面的状态图标（设计稿 `.st[data-s]`）。「Claude」一项汇总两个工具：
/// 还有没走完的显示较早的那一步，都完成后都成功才是成功，任一失败就是失败。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum St {
    Test,
    Cfg,
    Ok,
    Fail,
}

/// 悬停说明里的一行。
enum TipLine {
    Text(String),
    /// `who` 只在「Claude」一项里给出（Claude Code / Claude Desktop）。
    Fail {
        who: Option<&'static str>,
        fail: Failure,
    },
}

pub struct OtSwitch {
    key: Entity<InputState>,
    gw_input: Entity<InputState>,
    /// 请求地址（用户在输入框里输入的原样，空时用默认）。写入配置前按 `configure::gateway_base` 整理。
    gw: String,
    /// 按 `APPS` 顺序的勾选状态，没有偏好记录时默认勾 Claude 和 Codex。
    sel: Vec<bool>,
    /// 保存方式：覆盖本地配置 / 不切换 / 不同步 CC Switch。
    opts: Options,
    /// 每一项里各工具（`AppSpec::tools`）这次配置的进度；None 是没有状态（没参与这次配置，或改了勾选后清掉了）。
    steps: Vec<Vec<Option<Step>>>,
    /// 第几次配置，用来让成功 / 失败图标每次都重新播一遍出现动画。
    epoch: u64,
    /// 正在显示失败原因浮层的项（悬停或点了叹号）。
    tip_for: Option<usize>,
    busy: bool,
    ver: Ver,
    dl: Dl,
    /// 上次「重启安装」失败的原因，悬停提示里显示。
    install_err: Option<String>,
    updater: Updater,
    /// 在卡片头部按下了鼠标，移动时开始拖动窗口（macOS 自绘标题栏）。
    head_drag: bool,
    /// 卡片头部下面的内容区（窗口大小固定，内容多了在这里滚动）。
    main_scroll: ScrollHandle,
    /// None：当前用户目录。截图时指向临时目录，不动本机配置。
    home: Option<std::path::PathBuf>,
    runner: Runner,
    prefs: Prefs,
    /// 接入了本机（偏好）。交互测试和截图不接，免得碰真实文件。
    system: bool,
    _save: Option<Task<()>>,
    _ver: Option<Task<()>>,
    _dl: Option<Task<()>>,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

fn appearance_mode(a: WindowAppearance) -> ThemeMode {
    match a {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
        _ => ThemeMode::Light,
    }
}

fn brand(a: &AppSpec, p: &Palette) -> Hsla {
    rgb(a.brand[p.dark as usize]).into()
}

fn ico(data: &'static [u8], size: f32, color: Hsla) -> Svg {
    svg()
        .data(data)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// 进行中的转圈：3/4 圆弧匀速旋转。
fn spin(id: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    ico(ARC, size, color).with_animation(
        id,
        Animation::new(Duration::from_millis(700)).repeat(),
        |s, d| s.with_transformation(Transformation::rotate(percentage(d))),
    )
}

/// 多色图标按字节缓存成 `Image`，免得每帧重新哈希。
fn image(data: &'static [u8]) -> Arc<Image> {
    thread_local! {
        static CACHE: RefCell<HashMap<usize, Arc<Image>>> = RefCell::default();
    }
    CACHE.with_borrow_mut(|c| {
        c.entry(data.as_ptr() as usize)
            .or_insert_with(|| {
                let format = if data.starts_with(b"\x89PNG") {
                    ImageFormat::Png
                } else {
                    ImageFormat::Svg
                };
                Arc::new(Image::from_bytes(format, data.to_vec()))
            })
            .clone()
    })
}

/// 工具标识：单色 logo 用品牌色，多色图片按明暗取图。
fn mark(a: &AppSpec, size: f32, p: &Palette) -> AnyElement {
    match a.mark {
        Mark::Svg(d) => ico(d, size, brand(a, p)).into_any_element(),
        Mark::Image(d) => img(image(d[p.dark as usize]))
            .size(px(size))
            .flex_none()
            .into_any_element(),
    }
}

/// 头部右侧 28px 的图标按钮（主题切换）。
fn hbtn(
    id: impl Into<ElementId>,
    group: &'static str,
    icon: &'static [u8],
    p: &Palette,
) -> Stateful<Div> {
    let (tx, hov) = (p.tx, p.tx.alpha(0.08));
    let id = id.into();
    let sel = id.to_string();
    div()
        .id(id)
        .debug_selector(|| sel)
        .group(group)
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(R_SM)
        .cursor_pointer()
        .hover(move |s| s.bg(hov))
        .child(ico(icon, 16., p.tx3).group_hover(group, move |s| s.text_color(tx)))
}

/// 带边框的小按钮（输入框里的眼睛、弹框的关闭）。
fn mini(
    id: impl Into<ElementId>,
    group: &'static str,
    icon: &'static [u8],
    size: f32,
    p: &Palette,
) -> Stateful<Div> {
    let (tx, card, line2) = (p.tx, p.card, p.line2);
    let id = id.into();
    let sel = id.to_string();
    div()
        .id(id)
        .debug_selector(|| sel)
        .group(group)
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(R_SM)
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .hover(move |s| s.bg(card).border_color(line2))
        .child(ico(icon, 16., p.tx3).group_hover(group, move |s| s.text_color(tx)))
}

/// 主题按钮的图标：跟随系统半圆、浅色太阳、深色月亮。
fn theme_icon(pref: Option<ThemePref>) -> &'static [u8] {
    match pref {
        None => AUTO,
        Some(ThemePref::Light) => SUN,
        Some(ThemePref::Dark) => MOON,
    }
}

fn theme_name(pref: Option<ThemePref>) -> &'static str {
    match pref {
        None => "跟随系统",
        Some(ThemePref::Light) => "浅色",
        Some(ThemePref::Dark) => "深色",
    }
}

/// 点击主题按钮后的模式：跟随系统 → 浅色 → 深色 → 跟随系统。
pub fn next_theme(pref: Option<ThemePref>) -> Option<ThemePref> {
    match pref {
        None => Some(ThemePref::Light),
        Some(ThemePref::Light) => Some(ThemePref::Dark),
        Some(ThemePref::Dark) => None,
    }
}

/// 主题按钮的悬停提示：只写当前模式。
fn theme_tip(pref: Option<ThemePref>) -> &'static str {
    theme_name(pref)
}

/// 设计稿的方形勾选框（工具勾选、保存选项共用）。
fn tick(on: bool, group: &'static str, p: &Palette) -> Div {
    let hov = p.tx.alpha(0.18);
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(R_XS)
        .bg(if on { p.ac } else { p.tx.alpha(0.11) })
        .when(!on, |d| d.group_hover(group, move |s| s.bg(hov)))
        .when(on, |d| d.child(ico(CHECK, 10., p.on_ac)))
}



/// 状态的悬停说明，字号、行高、内边距、圆角和边框照设计稿的 `.err-tip`（12px / 1.5，8px 10px，最宽 260px）。
fn tip_panel(text: SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    let p = Palette::get(cx);
    // 外框只留边框和底色，内边距、字号和换行放在里面这层：Tooltip 自带的文字不换行，限宽后会溢出
    Tooltip::element(move |_, _| {
        v_flex()
            .max_w(px(240.))
            .whitespace_normal()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.tx2)
            .children(text.split('\n').map(|l| div().child(SharedString::from(l.to_string()))))
    })
    .px(px(10.))
    .py(px(8.))
    .rounded(R)
    .bg(p.card)
    .border_color(p.line2)
    .build(window, cx)
}

/// 所有项都没有状态。
fn no_steps() -> Vec<Vec<Option<Step>>> {
    APPS.iter().map(|a| vec![None; a.tools.len()]).collect()
}

impl OtSwitch {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("sk-ot-...")
                .masked(true)
        });
        let gw_input = cx.new(|cx| InputState::new(window, cx).default_value(GW_DEFAULT));
        let _subscriptions = vec![
            cx.subscribe(&key, |this, _, ev: &InputEvent, cx| match ev {
                InputEvent::PressEnter { .. } => this.run(cx),
                // 设计稿：改 Key 时清掉下面的提示；状态图标对应上一次的 Key，也一起清掉
                InputEvent::Change => {
                    if !this.busy && this.all_failed() {
                        this.clear_steps();
                    }
                    cx.notify()
                }
                _ => {}
            }),
            // 设计稿：请求地址一直是输入框，输入即生效；清空后离开输入框回到默认地址
            cx.subscribe_in(&gw_input, window, |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { secondary: true, .. } => this.run(cx),
                InputEvent::PressEnter { .. } => this.key.focus_handle(cx).focus(window, cx),
                InputEvent::Change => {
                    let v = input.read(cx).value().trim().to_string();
                    this.set_gw(if v.is_empty() { GW_DEFAULT.into() } else { v }, cx);
                }
                InputEvent::Blur if input.read(cx).value().trim().is_empty() => {
                    input.update(cx, |s, cx| s.set_value(GW_DEFAULT, window, cx));
                }
                _ => {}
            }),
        ];
        key.focus_handle(cx).focus(window, cx);
        Self {
            key,
            gw_input,
            gw: GW_DEFAULT.into(),
            sel: default_selection(),
            opts: Options::default(),
            steps: no_steps(),
            epoch: 0,
            tip_for: None,
            busy: false,
            ver: Ver::Idle,
            dl: Dl::None,
            install_err: None,
            updater: real_updater(),
            head_drag: false,
            main_scroll: ScrollHandle::new(),
            home: None,
            runner: real_runner(),
            prefs: Prefs::default(),
            system: false,
            _save: None,
            _ver: None,
            _dl: None,
            _tasks: Vec::new(),
            _subscriptions,
        }
    }

    /// 恢复上次的网关、勾选和 Key（明暗在打开窗口前已经应用）。
    pub fn restore(&mut self, prefs: Prefs, window: &mut Window, cx: &mut Context<Self>) {
        self.gw = prefs.gateway();
        let gw = self.gw.clone();
        self.gw_input.update(cx, |s, cx| s.set_value(gw, window, cx));
        self.sel = prefs.selection();
        if let Some(k) = prefs.key.clone() {
            self.key.update(cx, |s, cx| s.set_value(k, window, cx));
        }
        self.prefs = prefs;
        cx.notify();
    }

    /// 接入本机：恢复偏好、跟随系统明暗，改动写回偏好文件。
    pub fn attach_system(&mut self, prefs: Prefs, window: &mut Window, cx: &mut Context<Self>) {
        self.restore(prefs, window, cx);
        self.system = true;
        // 改完 0.5 秒内就退出时，等不到延迟写入，退出前补写一次
        self._subscriptions.push(cx.on_app_quit(|this, _| {
            let pending = this._save.take().map(|_| this.prefs.clone());
            async move {
                if let Some(p) = pending {
                    p.save();
                }
            }
        }));
        self._subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            this.follow_system(window.appearance(), window, cx);
        }));

        // 启动后自动查一次更新，不挡首屏；查不到不打扰
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            let _ = this.update(cx, |v, cx| v.check_update(cx));
        })
        .detach();
    }

    /// 合并连续的切换，停下 0.5 秒后写一次。
    fn save_prefs(&mut self, cx: &mut Context<Self>) {
        if !self.system {
            return;
        }
        let prefs = self.prefs.clone();
        self._save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            cx.background_spawn(async move { prefs.save() }).await;
            let _ = this.update(cx, |v, _| v._save = None);
        }));
    }

    /// 交互测试、截图用：不碰网络和文件。
    #[cfg(feature = "screenshot")]
    pub fn use_demo_runner(&mut self) {
        self.runner = demo_runner();
        self.updater = demo_updater(Ok(update::demo_manifest()));
    }

    /// 交互测试用：写入前的检查失败，给出原始错误。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn use_demo_preflight_fail(&mut self, raw: &'static str) {
        self.runner.preflight = Rc::new(move |_, _| async move { Err(configure::preflight_failure(raw)) }.boxed_local());
    }

    /// 交互测试用：各工具按 `delay` 给的毫秒数先后完成，`fail` 给出错误的在测试这一步失败。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn use_demo_runner_with(&mut self, delay: fn(Tool) -> u64, fail: fn(Tool) -> Option<&'static str>) {
        self.runner = demo_runner_with(delay, fail);
    }

    /// 交互测试用：假的更新服务返回 `remote`。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn use_demo_updater(&mut self, remote: Result<Manifest, String>) {
        self.updater = demo_updater(remote);
    }

    /// 交互测试用：版本按钮和下载的状态。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn ver_state(&self) -> &'static str {
        match (&self.ver, &self.dl) {
            (Ver::Idle, _) => "idle",
            (Ver::Checking, _) => "checking",
            (Ver::Latest, _) => "latest",
            (Ver::Failed(_), _) => "failed",
            (Ver::Update(_), Dl::None) => "update",
            (Ver::Update(_), Dl::Going(_)) => "downloading",
            (Ver::Update(_), Dl::Ready(_)) => "ready",
            (Ver::Update(_), Dl::Installing) => "installing",
            (Ver::Update(_), Dl::Failed(_)) => "download-failed",
        }
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn installs(&self) -> u32 {
        self.updater.installs.get()
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn theme_tip(&self) -> &'static str {
        theme_tip(self.prefs.theme)
    }

    /// 交互测试用：模拟系统外观变化（测试平台的窗口外观改不了，直接走同一段处理）。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn system_appearance_changed(
        &mut self,
        a: WindowAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_system(a, window, cx);
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn head_dragging(&self) -> bool {
        self.head_drag
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn options(&self) -> Options {
        self.opts
    }

    /// 交互测试用：第 `i` 项里第 `j` 个工具的配置结果。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn outcome(&self, i: usize, j: usize) -> Option<&Outcome> {
        match &self.steps[i][j] {
            Some(Step::Done(o)) => Some(o),
            _ => None,
        }
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn selected_ids(&self) -> Vec<usize> {
        self.selected()
    }

    /// 交互测试用：每一项的状态图标。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn statuses(&self) -> Vec<Option<St>> {
        (0..APPS.len()).map(|i| self.st(i)).collect()
    }

    /// 交互测试用：悬停说明（失败时是浮层）的文字，一行一条。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn tip_text(&self, i: usize) -> Option<String> {
        let lines = self.tip_lines(i);
        if lines.is_empty() {
            return None;
        }
        let mut out: Vec<String> = Vec::new();
        if self.st(i) == Some(St::Fail) {
            out.push(format!("{} 配置失败", APPS[i].name));
        }
        for l in lines {
            match l {
                TipLine::Text(t) => out.push(t),
                TipLine::Fail { who, fail } => {
                    let who = who.map(|w| format!("{w}：")).unwrap_or_default();
                    out.push(format!("{who}{}", fail.line()));
                    out.push(fail.fix);
                }
            }
        }
        Some(out.join("\n"))
    }

    /// 交互测试用：显示失败浮层的项。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn tip_shown(&self) -> Option<usize> {
        self.tip_for.filter(|&i| self.st(i) == Some(St::Fail))
    }

    /// 交互测试用：还没走完的项。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn running_ids(&self) -> Vec<usize> {
        self.running()
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn key_masked(&self, cx: &App) -> bool {
        self.key.read(cx).presentation().is_masked()
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn gateway(&self) -> &str {
        &self.gw
    }

    /// 交互测试用：请求地址输入框里的文字。
    #[cfg(all(test, feature = "screenshot"))]
    pub fn gateway_text(&self, cx: &App) -> String {
        self.gw_input.read(cx).value().to_string()
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn key_text(&self, cx: &App) -> String {
        self.key.read(cx).value().to_string()
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn go_text(&self) -> String {
        self.go_label()
    }

    #[cfg(all(test, feature = "screenshot"))]
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    fn selected(&self) -> Vec<usize> {
        (0..APPS.len()).filter(|&i| self.sel[i]).collect()
    }

    /// 这次配置里还没走完的项。
    fn running(&self) -> Vec<usize> {
        (0..APPS.len())
            .filter(|&i| matches!(self.st(i), Some(St::Test | St::Cfg)))
            .collect()
    }

    /// 第 `i` 项的状态图标。
    fn st(&self, i: usize) -> Option<St> {
        let steps = &self.steps[i];
        if steps.iter().any(Option::is_none) {
            return None;
        }
        let has = |f: fn(&Step) -> bool| steps.iter().flatten().any(f);
        // 先配置后测试：还有在配置的就是配置中，否则还有在测试的就是测试中
        Some(if has(|s| matches!(s, Step::Cfg)) {
            St::Cfg
        } else if has(|s| matches!(s, Step::Test)) {
            St::Test
        } else if has(|s| matches!(s, Step::Done(o) if !o.ok())) {
            St::Fail
        } else {
            St::Ok
        })
    }

    /// 悬停说明：每个工具一行（设计稿 `ST_TXT`），成功时附写入的主配置文件，失败时是原因和处理建议。
    fn tip_lines(&self, i: usize) -> Vec<TipLine> {
        let a = &APPS[i];
        let merged = a.tools.len() > 1;
        let mut out = Vec::new();
        for (&tool, step) in a.tools.iter().zip(&self.steps[i]) {
            let name = a.tool_name(tool);
            match step {
                None => {}
                Some(Step::Test) => out.push(TipLine::Text(format!("{name}：{ST_TEST}"))),
                // 配置中不写悬停说明，进行中只说「测试中」
                Some(Step::Cfg) => {}
                Some(Step::Done(o)) => match &o.fail {
                    Some(f) => out.push(TipLine::Fail {
                        who: merged.then_some(name),
                        fail: f.clone(),
                    }),
                    None => {
                        let file = o
                            .file
                            .as_deref()
                            .map(|f| format!("，已写入 {}", tilde(f, self.home.as_deref())))
                            .unwrap_or_default();
                        out.push(TipLine::Text(format!("{name}：{ST_OK}{file}")));
                        // 设计稿没有：模型列表 / CC Switch / 切换有问题时照旧提醒
                        out.extend(o.notices().into_iter().map(TipLine::Text));
                    }
                },
            }
        }
        out
    }

    /// 这次配置的工具全部因为 Key 或网关的问题失败（不含写入失败）。
    fn all_failed(&self) -> bool {
        let done: Vec<&Outcome> = self
            .steps
            .iter()
            .flatten()
            .filter_map(|s| match s {
                Some(Step::Done(o)) => Some(o),
                _ => None,
            })
            .collect();
        !self.busy
            && !done.is_empty()
            && self.running().is_empty()
            && done.iter().all(|o| o.fail.as_ref().is_some_and(Failure::is_connection))
    }

    /// 清掉所有状态图标（设计稿：改了勾选，上一次的状态就对不上了）。
    fn clear_steps(&mut self) {
        self.steps = no_steps();
        self.tip_for = None;
    }

    fn key_valid(&self, cx: &App) -> bool {
        self.key.read(cx).value().trim().chars().count() >= 6
    }

    fn can_go(&self, cx: &App) -> bool {
        !self.busy && self.sel.iter().any(|&s| s) && self.key_valid(cx)
    }

    fn go_label(&self) -> String {
        let s = self.selected();
        let one = s.first().map_or("", |&i| APPS[i].name);
        if self.busy {
            let left = self.running();
            let n = left.len();
            let one = left.first().map_or(one, |&i| APPS[i].name);
            return if n > 1 {
                format!("正在配置 {n} 个工具…")
            } else {
                format!("正在配置 {one}…")
            };
        }
        match s.len() {
            0 => "一键配置".into(),
            1 => format!("一键配置 {one}"),
            n => format!("一键配置 {n} 个工具"),
        }
    }

    fn toggle_app(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        // 可以全部取消，按钮自己变灰；改了勾选，上一次的状态图标就不再对得上，全部清掉
        self.sel[i] = !self.sel[i];
        self.clear_steps();
        self.prefs.set_selection(&self.sel);
        self.save_prefs(cx);
        cx.notify();
    }

    // ---------- 主题 ----------

    /// 主题按钮：跟随系统 → 浅色 → 深色 → 跟随系统，依次循环。
    fn cycle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_theme(next_theme(self.prefs.theme), window, cx);
    }

    /// 立即切换并记住选择。None 是跟随系统。
    fn set_theme(&mut self, pref: Option<ThemePref>, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.theme = pref;
        let mode = match pref {
            Some(ThemePref::Dark) => ThemeMode::Dark,
            Some(ThemePref::Light) => ThemeMode::Light,
            None => appearance_mode(window.appearance()),
        };
        palette::apply(mode, cx);
        self.save_prefs(cx);
        window.refresh();
        cx.notify();
    }

    /// 系统外观变了：选的是跟随系统时跟着变（启动时用 OT_SWITCH_THEME 强制指定的不跟）。
    fn follow_system(&mut self, a: WindowAppearance, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.theme.is_none() && std::env::var_os("OT_SWITCH_THEME").is_none() {
            palette::apply(appearance_mode(a), cx);
            window.refresh();
        }
    }

    // ---------- 版本更新 ----------

    /// 拉版本清单比较版本号。手动点的检查失败时显示「检查失败」2 秒；启动时的自动检查失败不打扰。
    fn check_update_with(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.ver == Ver::Checking {
            return;
        }
        self.ver = Ver::Checking;
        cx.notify();
        let job = (self.updater.check)(cx);
        // 转圈至少转一会儿，太快了像是没反应
        let min = cx.background_executor().timer(Duration::from_millis(500));
        self._ver = Some(cx.spawn(async move |this, cx| {
            let res = job.await;
            min.await;
            let settled = this.update(cx, |v, cx| {
                v.ver = match res {
                    Ok(m) if update::is_newer(&m.version, update::CURRENT) => {
                        // 新清单换了版本：之前下好的包作废
                        if !matches!(&v.ver, Ver::Update(old) if old.version == m.version) {
                            v.dl = Dl::None;
                        }
                        Ver::Update(m)
                    }
                    Ok(_) => Ver::Latest,
                    Err(e) if manual => Ver::Failed(e),
                    Err(e) => {
                        eprintln!("[update] {e}");
                        Ver::Idle
                    }
                };
                cx.notify();
                matches!(v.ver, Ver::Latest | Ver::Failed(_))
            });
            if settled.unwrap_or(false) {
                cx.background_executor()
                    .timer(Duration::from_secs(2))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    if matches!(v.ver, Ver::Latest | Ver::Failed(_)) {
                        v.ver = Ver::Idle;
                        cx.notify();
                    }
                });
            }
        }));
    }

    fn check_update(&mut self, cx: &mut Context<Self>) {
        self.check_update_with(false, cx);
    }

    /// 版本按钮：有新版本时点一下直接下载，下载中不响应，下完点「重启安装」；其它时候点一下检查更新。
    fn click_ver(&mut self, cx: &mut Context<Self>) {
        match (&self.ver, &self.dl) {
            (Ver::Checking, _) | (Ver::Update(_), Dl::Going(_) | Dl::Installing) => {}
            (Ver::Update(_), Dl::Ready(path)) => {
                let path = path.clone();
                self.start_install(path, cx);
            }
            (Ver::Update(m), Dl::None | Dl::Failed(_)) => {
                let m = m.clone();
                self.start_download(m, cx);
            }
            _ => self.check_update_with(true, cx),
        }
    }

    /// 准备好新版本后退出；替换进程等应用退出后换上新版本并重新打开。
    /// 准备失败时按钮回到「重启安装」，悬停看原因，可以再点。
    fn start_install(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.dl = Dl::Installing;
        self.install_err = None;
        cx.notify();
        let job = (self.updater.install)(path.clone(), cx);
        self._dl = Some(cx.spawn(async move |this, cx| {
            let res = job.await;
            let _ = this.update(cx, |v, cx| match res {
                // 交互测试里不退出，停在「安装中」
                #[cfg(all(test, feature = "screenshot"))]
                Ok(_) => {}
                #[cfg(not(all(test, feature = "screenshot")))]
                Ok(_) => cx.quit(),
                Err(e) => {
                    eprintln!("[update] {e}");
                    v.install_err = Some(e);
                    v.dl = Dl::Ready(path);
                    cx.notify();
                }
            });
        }));
    }

    fn start_download(&mut self, m: Manifest, cx: &mut Context<Self>) {
        let progress = Arc::new(Progress::default());
        self.dl = Dl::Going(progress.clone());
        cx.notify();
        let job = (self.updater.download)(m, progress, cx);
        self._dl = Some(cx.spawn(async move |this, cx| {
            let res = job.await;
            let _ = this.update(cx, |v, cx| {
                v.dl = match res {
                    Ok(p) => Dl::Ready(p),
                    Err(e) => {
                        eprintln!("[update] {e}");
                        Dl::Failed(e)
                    }
                };
                cx.notify();
            });
        }));
        // 下载中定时重画进度
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let going = this.update(cx, |v, cx| {
                    cx.notify();
                    matches!(v.dl, Dl::Going(_))
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    // ---------- 网关 ----------

    /// 应用并记住请求地址；状态图标对应上一次的地址，改了就清掉（设计稿 clearStat）。
    fn set_gw(&mut self, gw: String, cx: &mut Context<Self>) {
        if gw == self.gw {
            return;
        }
        self.prefs.set_gateway(&gw);
        self.gw = gw;
        if !self.busy {
            self.clear_steps();
        }
        self.save_prefs(cx);
        cx.notify();
    }

    /// 恢复默认：输入框换回默认地址并生效，焦点留在输入框。
    fn gw_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gw_input.update(cx, |s, cx| {
            s.set_value(GW_DEFAULT, window, cx);
            s.focus(window, cx);
        });
        self.set_gw(GW_DEFAULT.into(), cx);
    }

    // ---------- 一键配置 ----------

    fn toggle_opt(&mut self, which: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let o = &mut self.opts;
        match which {
            0 => o.overwrite = !o.overwrite,
            1 => o.no_switch = !o.no_switch,
            _ => o.no_ccswitch = !o.no_ccswitch,
        }
        cx.notify();
    }

    fn request(&self, cx: &App) -> Request {
        Request {
            key: self.key.read(cx).value().trim().to_string(),
            // 默认网关 cn2 和 core 的默认地址不同，所以总是显式传地址（相当于 CLI 带 -u）
            gateway: Some(self.gw.clone()),
            opts: self.opts,
            home: self.home.clone(),
        }
    }

    /// 并行配置所有勾选的工具：每个工具先配置（写入）、再用自己的配置发测试请求，进度标在各项名称后面，哪个走完更新哪个。
    /// 「Claude」一项同时配置 Claude Code 和 Claude Desktop。
    fn run(&mut self, cx: &mut Context<Self>) {
        if !self.can_go(cx) {
            return;
        }
        let list = self.selected();
        let req = self.request(cx);
        self.busy = true;
        self.epoch += 1;
        self.clear_steps();
        // 先检查网关和 Key（状态图标显示「测试中」），通过了再写入，不通过一个都不写
        for &i in &list {
            self.steps[i].fill(Some(Step::Test));
        }
        cx.notify();
        let check = (self.runner.preflight)(req.clone(), cx);
        let epoch = self.epoch;
        self._tasks = vec![cx.spawn(async move |this, cx| {
            let res = check.await;
            let _ = this.update(cx, |v, cx| {
                if v.epoch != epoch {
                    return;
                }
                match res {
                    Ok(()) => v.write_all(list, req, cx),
                    Err(f) => {
                        for &i in &list {
                            v.steps[i] = APPS[i]
                                .tools
                                .iter()
                                .map(|&t| Some(Step::Done(Outcome::test_failed(f.clone().for_tool(t)))))
                                .collect();
                        }
                        v.finish(&req.key, cx);
                    }
                }
                cx.notify();
            });
        })];
    }

    /// 检查通过后：并行写入每个勾选的工具，各自再用写好的配置测试。
    fn write_all(&mut self, list: Vec<usize>, req: Request, cx: &mut Context<Self>) {
        for &i in &list {
            self.steps[i].fill(Some(Step::Cfg));
        }
        let jobs: Vec<(usize, usize, Tool)> = list
            .iter()
            .flat_map(|&i| APPS[i].tools.iter().enumerate().map(move |(j, &t)| (i, j, t)))
            .collect();
        self._tasks = jobs
            .into_iter()
            .map(|(i, j, tool)| {
                let runner = self.runner.clone();
                let write = (runner.write)(tool, req.clone(), cx);
                let key = req.key.clone();
                cx.spawn(async move |this, cx| {
                    let out = match write.await {
                        Err(f) => Outcome::test_failed(f),
                        Ok(w) => {
                            let job = this.update(cx, |v, cx| {
                                v.steps[i][j] = Some(Step::Test);
                                cx.notify();
                                (runner.test)(w, cx)
                            });
                            let Ok(job) = job else { return };
                            job.await
                        }
                    };
                    let _ = this.update(cx, |v, cx| {
                        v.steps[i][j] = Some(Step::Done(out));
                        if v.running().is_empty() {
                            v.finish(&key, cx);
                        }
                        cx.notify();
                    });
                })
            })
            .collect();
    }

    fn finish(&mut self, key: &str, cx: &mut Context<Self>) {
        // 至少一个工具配置成功就记住这次的 Key（以最新配置成功的为准）
        let any_ok = self
            .steps
            .iter()
            .flatten()
            .any(|s| matches!(s, Some(Step::Done(o)) if o.ok()));
        if any_ok {
            self.prefs.set_key(key);
            self.save_prefs(cx);
        }
        self.busy = false;
        cx.notify();
    }

    // ---------- 渲染 ----------

    /// 卡片头部：标题 + 版本号 + 主题按钮。macOS 上它就是标题栏：左边让出红绿灯，按住空白处拖动窗口。
    fn render_head(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let title = h_flex()
            .flex_1()
            .min_w_0()
            .pr_2()
            .items_baseline()
            .line_height(px(28.))
            .whitespace_nowrap()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("AI Switch"),
            )
            .child(
                // 全角括号在 GPUI 里按半宽排，补一点间距和设计稿对齐
                div()
                    .ml(px(4.))
                    .text_size(px(13.))
                    .text_color(p.tx2)
                    .child("（兼容 CC Switch）"),
            );
        h_flex()
            .id("head")
            .debug_selector(|| "head".into())
            .flex_none()
            .gap_1()
            // 红绿灯只有关闭和最小化（全屏按钮去掉了，见 `dock::remove_zoom_button`），占 x 20..57，后面留 16px
            .pl(px(if CUSTOM_TITLEBAR { 73. } else { 24. }))
            .pr(px(16.))
            .h(px(HEAD_H + 1.))
            .border_b_1()
            .border_color(p.line)
            .when(CUSTOM_TITLEBAR, |d| {
                // 和 gpui-component 的 TitleBar 一样：按下后真的移动了才开始拖，单击不动窗口
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, _| this.head_drag = true),
                )
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, _| this.head_drag = false))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, _| this.head_drag = false),
                )
                .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, window, _| {
                    if std::mem::take(&mut this.head_drag) {
                        window.start_window_move();
                    }
                }))
            })
            .child(title)
            // 按钮挡住头部的拖动，按下再移动也只是按钮的点击
            .child(self.render_ver(p, cx).occlude())
            .child({
                // 图标是当前模式：跟随系统半圆、浅色太阳、深色月亮；悬停只写当前模式
                let tip = theme_tip(self.prefs.theme);
                hbtn("theme", "hb-theme", theme_icon(self.prefs.theme), p)
                    .occlude()
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.cycle_theme(window, cx)))
            })
    }

    /// 版本按钮：高度和主题按钮一样 28px，状态切换时标题栏不跳。按设计稿 `.ver-btn`：
    /// 版本号 → 检查中 → 已是最新 / 检查失败；有新版本时强调色淡底 + 下载图标 + 新版本号，
    /// 点一下直接下载，下载中转圈 + 百分比 + 底部进度线（不可点），下完变成「重启安装」。
    fn render_ver(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let up = matches!(self.ver, Ver::Update(_));
        let going = up && matches!(self.dl, Dl::Going(_) | Dl::Installing);
        let disabled = self.ver == Ver::Checking || going;
        let (fg, bg, hov_fg, hov_bg) = if up {
            (p.ac, p.ac.alpha(0.12), p.ac, p.ac.alpha(0.18))
        } else {
            (p.tx3, transparent_black(), p.tx, p.tx.alpha(0.08))
        };
        let row = || h_flex().gap(px(6.));
        let (body, tip): (AnyElement, SharedString) = match (&self.ver, &self.dl) {
            (Ver::Idle, _) => (
                div().child(format!("v{}", update::CURRENT)).into_any_element(),
                "检查更新".into(),
            ),
            (Ver::Checking, _) => (
                row().child(spin("ver-spin", 12., fg)).child("检查中…").into_any_element(),
                "正在检查更新".into(),
            ),
            (Ver::Latest, _) => (
                row().child(ico(OK, 14., p.ok)).child("已是最新").into_any_element(),
                format!("当前已是最新版本 v{}", update::CURRENT).into(),
            ),
            (Ver::Failed(e), _) => (
                row().child(ico(WARN, 14., p.warn)).child("检查失败").into_any_element(),
                format!("检查更新失败：{e}").into(),
            ),
            (Ver::Update(m), Dl::Going(pr)) => (
                row()
                    .child(spin("ver-spin", 12., fg))
                    .child(
                        // 设计稿 .pct：至少 3 个字符宽、右对齐，数字跳动时按钮不抖
                        div()
                            .debug_selector(|| "ver-pct".into())
                            .min_w(px(22.))
                            .text_right()
                            .child(format!("{}%", pr.percent())),
                    )
                    .into_any_element(),
                // 清单里没有大小时用下载开始后拿到的 Content-Length
                match (m.size.as_str(), pr.total()) {
                    ("", 0) => format!("正在下载 v{}", m.version),
                    ("", t) => format!("正在下载 v{}（{}）", m.version, update::human_size(t)),
                    (s, _) => format!("正在下载 v{}（{s}）", m.version),
                }
                .into(),
            ),
            (Ver::Update(m), Dl::Ready(_)) => (
                row().child(ico(OK, 14., fg)).child("重启安装").into_any_element(),
                match &self.install_err {
                    Some(e) => format!("安装失败：{e}，点击重试"),
                    None => format!("v{} 已下载，点击重启并安装", m.version),
                }
                .into(),
            ),
            (Ver::Update(m), Dl::Installing) => (
                row().child(spin("ver-spin", 12., fg)).child("安装中…").into_any_element(),
                format!("正在安装 v{}，完成后自动重新打开", m.version).into(),
            ),
            (Ver::Update(m), dl) => {
                let tip = match dl {
                    Dl::Failed(e) => format!("下载失败：{e}，点击重新下载"),
                    _ if m.size.is_empty() => format!("发现新版本 v{}，点击下载", m.version),
                    _ => format!("发现新版本 v{}（{}），点击下载", m.version, m.size),
                };
                let body = row()
                    .child(
                        // 下载图标右上角一个小红点
                        div()
                            .relative()
                            .size(px(14.))
                            .flex_none()
                            .child(ico(DOWNLOAD, 14., fg))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(-2.))
                                    .right(px(-2.))
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(p.err)
                                    .border_1()
                                    .border_color(p.card),
                            ),
                    )
                    .child(format!("v{}", m.version));
                (body.into_any_element(), tip.into())
            }
        };
        let bar = match &self.dl {
            Dl::Going(pr) if up => Some(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .h(px(2.))
                    .w(relative(pr.percent() as f32 / 100.))
                    .bg(p.ac),
            ),
            _ => None,
        };
        h_flex()
            .id("ver")
            .debug_selector(|| "ver".into())
            .relative()
            .overflow_hidden()
            .flex_none()
            .h(px(28.))
            .px(px(8.))
            .rounded(R_SM)
            .whitespace_nowrap()
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(12.))
            .text_color(fg)
            .bg(bg)
            .when(disabled, |d| d.cursor_default())
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hov_bg).text_color(hov_fg))
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(body)
            .children(bar)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.click_ver(cx)))
    }

    /// 工具勾选：一组勾选项排成网格，没有外框也没有底色，状态全靠勾选框和文字颜色。
    /// 名称后面常驻一格 16px 的状态图标，没有状态时空着，图标出现消失都不挤动文字和网格。
    /// 最后一行没排满时最后一项占满剩下的列，长名称不被截断。
    fn render_tabs(&self, cols: u16, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let last = APPS.len() - 1;
        let last_span = cols - (last as u16 % cols);
        div()
            .grid()
            .grid_cols(cols)
            .gap_x(px(16.))
            .gap_y(px(8.))
            .mb(px(20.))
            .children(APPS.iter().enumerate().map(|(i, a)| {
                let on = self.sel[i];
                let tx = p.tx;
                let st = self.st(i);
                // 设计稿：失败时不挂普通悬停说明，原因在叹号的浮层里
                let tip = (st.is_some() && st != Some(St::Fail)).then(|| {
                    let lines: Vec<String> = self
                        .tip_lines(i)
                        .into_iter()
                        .filter_map(|l| match l {
                            TipLine::Text(t) => Some(t),
                            TipLine::Fail { .. } => None,
                        })
                        .collect();
                    SharedString::from(lines.join("\n"))
                });
                h_flex()
                    .id(("tab", i))
                    .debug_selector(move || format!("tab-{i}"))
                    .group("tab")
                    .when(i == last && last_span > 1, |d| d.col_span(last_span))
                    .min_w_0()
                    .gap_2()
                    .h(px(28.))
                    .whitespace_nowrap()
                    .when(self.busy, |d| d.cursor_default())
                    .when(!self.busy, |d| d.cursor_pointer())
                    .text_size(px(14.))
                    .text_color(if on { p.tx } else { p.tx2 })
                    .hover(move |s| s.text_color(tx))
                    .when_some(tip.filter(|t| !t.is_empty()), |d, t| {
                        d.tooltip(move |window, cx| tip_panel(t.clone(), window, cx))
                    })
                    .child(tick(on, "tab", p))
                    .child(mark(a, 16., p))
                    .child(div().min_w_0().truncate().child(a.name))
                    .child(self.render_st(i, st, p, cx))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle_app(i, cx)),
                    )
            }))
    }

    /// 名称后面的状态图标：测试中（闪烁的闪电）→ 配置中（转圈）→ 配置成功（绿色对号）/ 失败（叹号）。
    /// 鼠标移到叹号上立刻出现失败原因浮层；点叹号只看原因，不会顺手取消勾选。
    fn render_st(&self, i: usize, st: Option<St>, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        // 出现动画每次配置都重新播一遍
        let pop = |data: &'static [u8], color: Hsla, epoch: u64| {
            ico(data, 14., color)
                .with_animation(
                    ("st-in", epoch as usize * APPS.len() + i),
                    Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                    |s, d| {
                        let k = 0.6 + 0.4 * d;
                        s.opacity(d).with_transformation(Transformation::scale(size(k, k)))
                    },
                )
                .into_any_element()
        };
        let icon = match st {
            None => None,
            Some(St::Test) => Some(
                div()
                    .debug_selector(move || format!("st-test-icon-{i}"))
                    .child(ico(TEST, 14., p.tx3)
                    .with_animation(
                        "st-test",
                        Animation::new(Duration::from_millis(2000))
                            .repeat()
                            .with_easing(bounce(ease_in_out)),
                        |s, d| s.opacity(0.35 + 0.65 * d),
                    ))
                    .into_any_element(),
            ),
            Some(St::Cfg) => Some(spin("st-spin", 12., p.ac).into_any_element()),
            Some(St::Ok) => Some(pop(OK, p.ok, self.epoch)),
            Some(St::Fail) => Some(pop(FAIL, p.err, self.epoch)),
        };
        let fail = st == Some(St::Fail);
        div()
            .id(("st", i))
            .debug_selector(move || format!("st-{i}"))
            .relative()
            .size(px(16.))
            .flex_none()
            .ml(px(-2.))
            .flex()
            .items_center()
            .justify_center()
            .children(icon)
            .when(fail, |d| {
                d.cursor(CursorStyle::Arrow)
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.tip_for = Some(i);
                        } else if this.tip_for == Some(i) {
                            this.tip_for = None;
                        }
                        cx.notify();
                    }))
                    // 按下就拦住，勾选项收不到这次点击
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.tip_for = Some(i);
                            cx.notify();
                        }),
                    )
            })
            .when(fail && self.tip_for == Some(i), |d| d.child(self.render_fail_tip(i, p, cx)))
    }

    /// 失败原因浮层（设计稿 `.err-tip`）：在叹号下方（设计稿在上方，macOS 上会被标题栏按钮挡住），靠窗口边时贴边。
    /// 「Claude」一项分别写 Claude Code 和 Claude Desktop 的结果。
    fn render_fail_tip(&self, i: usize, p: &Palette, cx: &App) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let title = h_flex()
            .gap(px(6.))
            .mb(px(2.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.err)
            .child(ico(FAIL, 13., p.err))
            .child(format!("{} 配置失败", APPS[i].name));
        let lines = self.tip_lines(i).into_iter().map(|l| match l {
            TipLine::Text(t) => div().child(t).into_any_element(),
            TipLine::Fail { who, fail } => v_flex()
                .child(
                    // 原因和代码同一行（设计稿 `.why` + `code`），放不下时代码折到下一行
                    h_flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap_x(px(4.))
                        .text_color(p.tx)
                        .child(format!("{}{}", who.map(|w| format!("{w}：")).unwrap_or_default(), fail.why))
                        .when(!fail.code.is_empty(), |d| {
                            d.child(
                                div()
                                    .max_w_full()
                                    .whitespace_normal()
                                    .font_family(mono.clone())
                                    .text_size(px(11.))
                                    .text_color(p.tx3)
                                    .child(fail.code.clone()),
                            )
                        }),
                )
                .child(div().child(fail.fix))
                .into_any_element(),
        });
        let panel = v_flex()
            .debug_selector(|| "err-tip".into())
            .max_w(px(260.))
            .px(px(10.))
            .py(px(8.))
            .rounded(R)
            .bg(p.card)
            .border_1()
            .border_color(p.line2)
            .shadow_lg()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.tx2)
            .whitespace_normal()
            .child(title)
            .children(lines);
        // 叹号容器是居中排版，浮层直接放进去时定位基准会落在浮层自己的中心；
        // 套一层贴住叹号左上角的容器，位置就按叹号算：水平居中对齐叹号，顶边在叹号下方 6px
        div().absolute().top_0().left_0().size_full().child(deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                // 放在叹号下方：放上方时第一、二行的浮层会落进标题栏，被左上角的关闭 / 最小化按钮挡住
                .anchor(Anchor::TopCenter)
                .position(point(px(8.), px(16. + 6.)))
                // 顶部不进标题栏：macOS 上标题栏透明，左上角是关闭 / 最小化按钮，浮层贴顶会被挡住
                .snap_to_window_with_margin(Edges {
                    top: px(if CUSTOM_TITLEBAR { HEAD_H + 8. } else { 8. }),
                    right: px(8.),
                    bottom: px(8.),
                    left: px(8.),
                })
                .child(panel),
        )
        .with_priority(1))
    }

    fn render_key(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let masked = self.key.read(cx).presentation().is_masked();
        let eye = mini("eye", "eye", if masked { EYE } else { EYE_OFF }, 32., p).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| {
                let m = this.key.read(cx).presentation().is_masked();
                this.key.update(cx, |s, cx| {
                    s.set_masked(!m, window, cx);
                    s.focus(window, cx);
                });
            }),
        );
        let input = Input::new(&self.key)
            .id("key-input")
            .aria_label("API Key")
            .large()
            .suffix(eye)
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(14.))
            .bg(p.card2);
        // 提示放在「API Key」同一行右侧：出现和消失都不改变高度，下面的请求地址和主按钮不跳
        v_flex()
            .child(
                h_flex()
                    .mb_2()
                    .gap_3()
                    .items_baseline()
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("API Key"),
                    )
                    .children(self.render_key_hint(p, cx)),
            )
            .child(
                div()
                    .debug_selector(|| "key-input".into())
                    .child(Styled::h(input, px(48.))),
            )
    }

    /// Key 的提示（设计稿 `.hint.bad` 的文字和颜色）：放在「API Key」右侧，Key 格式有问题时出现；
    /// 全部工具都连接测试失败时写设计稿的 `ST_TXT.fail`。
    fn render_key_hint(&self, p: &Palette, cx: &App) -> Option<impl IntoElement> {
        let value = self.key.read(cx).value();
        let text = if value.trim().contains(char::is_whitespace) {
            "Key 里有空格，请检查是否粘贴完整"
        } else if self.all_failed() {
            ST_FAIL
        } else {
            return None;
        };
        Some(
            div()
                .debug_selector(|| "key-hint".into())
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .line_height(px(18.))
                .truncate()
                .text_color(p.err)
                .child(text),
        )
    }

    /// 设计稿 `.gw-row`：标签、一直可编辑的输入框、右侧「恢复默认」。已是默认地址或配置中时「恢复默认」置灰，位置不变。
    fn render_gw(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = cx.theme().mono_font_family.clone();
        let input = Input::new(&self.gw_input)
            .id("gw-input")
            .aria_label("请求地址")
            .font_family(mono)
            .text_size(px(13.))
            .bg(p.card2)
            .disabled(self.busy);
        let can_reset = !self.busy && self.gw != GW_DEFAULT;
        // 文字链接：平时不带下划线，悬停才有；置灰时浅色、半透明、不响应
        let reset = div()
            .id("gw-reset")
            .debug_selector(|| "gw-reset".into())
            .flex_none()
            .whitespace_nowrap()
            .mx(px(2.))
            .px(px(2.))
            .py(px(4.))
            .rounded(R_XS)
            .text_size(px(13.))
            .child("恢复默认");
        let reset = if can_reset {
            reset
                .text_color(p.ac)
                .cursor_pointer()
                .hover(|s| s.underline())
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.gw_reset(window, cx)))
        } else {
            reset.text_color(p.tx3).opacity(0.6)
        };
        div().mt(px(20.)).pt(px(16.)).border_t_1().border_color(p.line).child(
            h_flex()
                .gap_2()
                .h(px(32.))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(13.))
                        .text_color(p.tx3)
                        .child("请求地址"),
                )
                .child(
                    div()
                        .debug_selector(|| "gw-input".into())
                        .flex_1()
                        .min_w_0()
                        .child(Styled::h(input, px(32.))),
                )
                .child(reset),
        )
    }

    /// 保存选项，对应 CLI 的 --overwrite / --no-switch / --no-ccswitch。设计稿没有这一行，
    /// 放在网关下面、主按钮上面：都是「怎么写」的设置，和网关同属一组。
    /// 目前不显示（见 `SHOW_OPTS`），一律按默认值保存。
    fn render_opts(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        const OPTS: [(&str, &str, &str); 3] = [
            (
                "opt-overwrite",
                "覆盖本地配置",
                "直接改工具正在使用的配置，并同步指向同一网关的其它供应商；\n不勾选时新增独立的 AI Switch 配置，重复执行不会重复新增",
            ),
            (
                "opt-no-switch",
                "不切换",
                "只写入配置，不把工具当前使用的配置切换到 AI Switch",
            ),
            (
                "opt-no-ccswitch",
                "不同步 CC Switch",
                "只保存工具自己的配置，不写 CC Switch 的供应商列表",
            ),
        ];
        let on = [self.opts.overwrite, self.opts.no_switch, self.opts.no_ccswitch];
        h_flex()
            .flex_wrap()
            .gap_x(px(20.))
            .gap_y(px(4.))
            .mt(px(14.))
            .when(self.busy, |d| d.opacity(0.5))
            .children(OPTS.iter().enumerate().map(|(i, &(id, text, tip))| {
                let tx = p.tx;
                h_flex()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .group("opt")
                    .gap_2()
                    .h(px(28.))
                    .flex_none()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(if on[i] { p.tx } else { p.tx2 })
                    .hover(move |s| s.text_color(tx))
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .child(tick(on[i], "opt", p))
                    .child(text)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle_opt(i, cx)))
            }))
    }

    fn render_go(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let can = self.can_go(cx);
        let hover = if can {
            Palette::mix(p.pri_bg, p.tx3, 0.88)
        } else {
            p.pri_bg
        };
        let kbd = div()
            .text_size(px(12.))
            .line_height(px(16.))
            .px(px(5.))
            .py(px(1.))
            .rounded(R_XS)
            .border_1()
            .border_color(p.pri_tx.alpha(0.28))
            .text_color(p.pri_tx.alpha(0.72))
            .font_family(cx.theme().mono_font_family.clone())
            .child("↵");
        let tip = if self.busy {
            None
        } else if !self.sel.iter().any(|&s| s) {
            Some("先勾选至少一个工具")
        } else if !self.key_valid(cx) {
            Some("先填入 API Key")
        } else {
            None
        };
        // Custom 变体的底色会被混成 20% 透明，这里用实例样式直接给满色（实例样式最后生效）
        let btn = Button::new("go")
            .debug_selector(|| "go".into())
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(p.pri_bg)
                    .foreground(p.pri_tx)
                    .hover(hover)
                    .active(hover),
            )
            .bg(p.pri_bg)
            .text_color(p.pri_tx)
            .w_full()
            .h(px(48.))
            .rounded(R)
            // Button 默认是箭头光标；能点时手型，不能点时禁止符号（设计稿 .go:disabled）
            .map(|b| if can { b.cursor_pointer() } else { b.cursor_not_allowed() })
            .when_some(tip, |b, t| b.tooltip(t))
            .child(
                h_flex()
                    .gap_2()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .when(self.busy, |d| d.child(spin("go-spin", 14., p.pri_tx)))
                    .child(self.go_label())
                    .when(!self.busy, |d| d.child(kbd)),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.run(cx)));
        div().mt(px(20.)).when(!can, |d| d.opacity(0.4)).child(btn)
    }

    /// 内容区上下两道同色渐隐（设计稿 `.app-wrap::before/::after`）：有东西被滚出去时才出现，提示还能往哪滚。
    fn render_fades(&self, p: &Palette) -> impl IntoElement {
        let max = self.main_scroll.max_offset().y;
        let off = -self.main_scroll.offset().y;
        let over = max > px(2.);
        let fade = |top: bool| {
            let (a, b) = (p.card, p.card.alpha(0.));
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(24.))
                .when(top, |d| {
                    d.debug_selector(|| "fade-top".into()).top_0().bg(linear_gradient(
                        180.,
                        linear_color_stop(a, 0.),
                        linear_color_stop(b, 1.),
                    ))
                })
                .when(!top, |d| {
                    d.debug_selector(|| "fade-bottom".into()).bottom_0().bg(linear_gradient(
                        0.,
                        linear_color_stop(a, 0.),
                        linear_color_stop(b, 1.),
                    ))
                })
        };
        div()
            .when(over && off > px(2.), |d| d.child(fade(true)))
            .when(over && off < max - px(2.), |d| d.child(fade(false)))
    }

    /// 截图用：在临时目录里用真实 Key 跑一遍完整流程，返回后由调用方等待 `busy()` 变假。
    #[cfg(feature = "screenshot")]
    pub fn live(
        &mut self,
        key: &str,
        home: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ver = Ver::Idle;
        self.dl = Dl::None;
        self.runner = real_runner();
        self.home = Some(home);
        self.sel = vec![true; APPS.len()];
        self.key
            .update(cx, |s, cx| s.set_value(key.to_string(), window, cx));
        self.run(cx);
    }

    #[cfg(feature = "screenshot")]
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// 截图用：把界面摆到指定场景。
    #[cfg(feature = "screenshot")]
    pub fn demo(&mut self, scene: &str, window: &mut Window, cx: &mut Context<Self>) {
        const KEY: &str = "sk-ot-7c1e0b9d4a2f8e6b3f9a";
        let n = APPS.len();
        let set_key = |this: &mut Self, k: &str, window: &mut Window, cx: &mut Context<Self>| {
            this.key
                .update(cx, |s, cx| s.set_value(k.to_string(), window, cx));
        };
        let idx = |name: &str| APPS.iter().position(|a| a.name == name).unwrap();
        let done = |tool: Tool| Some(Step::Done(Outcome::demo(tool)));
        let fail = |raw: &str| Some(Step::Done(Outcome::test_failed(Failure::classify(raw))));
        set_key(self, "", window, cx);
        self.prefs.theme = None;
        self.busy = false;
        self.clear_steps();
        self.epoch += 1;
        self.sel = default_selection();
        self.opts = Options::default();
        self.main_scroll.set_offset(point(px(0.), px(0.)));
        self.ver = Ver::Idle;
        self.dl = Dl::None;
        self._ver = None;
        self._dl = None;
        match scene {
            "idle" => {}
            "status" => set_key(self, KEY, window, cx),
            "ready" => {
                set_key(self, KEY, window, cx);
                self.sel = vec![true; n];
            }
            "gateway" => {
                set_key(self, KEY, window, cx);
                self.gw_input.update(cx, |s, cx| {
                    s.set_value("https://gw.example.com/v1/", window, cx);
                    s.focus(window, cx);
                });
                self.set_gw("https://gw.example.com/v1/".into(), cx);
            }
            "running" => {
                // 勾了 6 个：Codex、OpenClaw 已成功，Claude（Desktop 已成功、Code 在配置）和 Gemini CLI 在配置，
                // OpenCode、Hermes 还在测试
                set_key(self, KEY, window, cx);
                self.busy = true;
                self.sel = vec![true; n];
                self.sel[idx("PI")] = false;
                self.steps[idx("Claude")] = vec![Some(Step::Cfg), done(Tool::Desktop)];
                self.steps[idx("Codex")] = vec![done(Tool::Codex)];
                self.steps[idx("Gemini CLI")] = vec![Some(Step::Cfg)];
                self.steps[idx("OpenCode")] = vec![Some(Step::Test)];
                self.steps[idx("OpenClaw")] = vec![done(APPS[idx("OpenClaw")].tools[0])];
                self.steps[idx("Hermes")] = vec![Some(Step::Test)];
            }
            "theme-system" | "theme-light" | "theme-dark" => {
                let pref = match scene {
                    "theme-light" => Some(ThemePref::Light),
                    "theme-dark" => Some(ThemePref::Dark),
                    _ => None,
                };
                self.set_theme(pref, window, cx);
            }
            "ver-checking" => self.ver = Ver::Checking,
            "ver-latest" => self.ver = Ver::Latest,
            "ver-update" => self.ver = Ver::Update(update::demo_manifest()),
            "ver-downloading" | "ver-ready" => {
                self.ver = Ver::Update(update::demo_manifest());
                if scene == "ver-downloading" {
                    let pr = Arc::new(Progress::default());
                    pr.set(62, 100);
                    self.dl = Dl::Going(pr);
                } else if scene == "ver-ready" {
                    self.dl = Dl::Ready(
                        update::download_dir().join(update::file_name(&update::demo_manifest())),
                    );
                }
            }
            "result" | "result-all" | "failed" | "failed-claude" | "failed-dsh" | "all-failed" => {
                set_key(self, KEY, window, cx);
                // 「result」：默认勾选的两项配完；其它场景全部勾选
                if scene != "result" {
                    self.sel = vec![true; n];
                }
                for i in self.selected() {
                    self.steps[i] = APPS[i].tools.iter().map(|&t| done(t)).collect();
                }
                match scene {
                    // 部分失败（和设计稿演示一样 OpenCode 超时），悬停叹号看原因
                    "failed" => {
                        let oc = idx("OpenCode");
                        self.steps[oc] = vec![fail("请求超时（30秒）")];
                        self.steps[idx("Hermes")] = vec![fail("HTTP 404 — model not found: gpt-5.6-sol")];
                        self.tip_for = Some(oc);
                    }
                    // Claude 一项里 Claude Desktop 写入失败、Claude Code 成功：汇总为失败，浮层分别写明
                    // Claude Code、Claude Desktop 都失败：浮层最高，顶到窗口上边时不能被左上角的关闭 / 最小化按钮挡住
                    "failed-claude" => {
                        let c = idx("Claude");
                        self.steps[c] = APPS[c]
                            .tools
                            .iter()
                            .map(|&t| Some(Step::Done(Outcome::test_failed(Failure::classify("HTTP 503 Service Unavailable").for_tool(t)))))
                            .collect();
                        self.tip_for = Some(c);
                    }
                    // DeepSeek（DeepSeek Harness）：网关上没有 DeepSeek 模型（测试请求 404）
                    "failed-dsh" => {
                        let d = idx("DeepSeek");
                        let f = Failure::classify("HTTP 404 — model not found: deepseek-v4-pro-0813");
                        let t = APPS[d].tools[0];
                        self.steps[d] = vec![Some(Step::Done(Outcome::test_failed(f.for_tool(t))))];
                        self.tip_for = Some(d);
                    }
                    // Key 无效：全部在测试这一步失败
                    "all-failed" => {
                        for i in self.selected() {
                            self.steps[i].fill(fail("API Key 无效或无权访问模型列表（HTTP 401）"));
                        }
                        self.tip_for = Some(idx("Codex"));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Render for OtSwitch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        // 窗口大小固定为设计稿卡片（宽 560，3 列勾选），内容就是这张卡片：铺满窗口，不留外边距，
        // 也不要阴影和圆角边框。头部固定，下面的内容比窗口高时（例如展开配置结果）在卡片里滚动，不撑大窗口。
        let body = div()
            .id("main-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.main_scroll)
            .on_scroll(cx.listener(|_, _: &ScrollEvent, _, cx| cx.notify()))
            .child(
                div()
                    .p(px(24.))
                    .child(self.render_tabs(3, &p, cx))
                    .child(self.render_key(&p, cx))
                    .child(self.render_gw(&p, cx))
                    .when(SHOW_OPTS, |d| d.child(self.render_opts(&p, cx)))
                    .child(self.render_go(&p, cx)),
            );

        v_flex()
            .id("main")
            .key_context("OtSwitch")
            .on_action(cx.listener(|this, _: &Configure, _, cx| this.run(cx)))
            .size_full()
            .bg(p.card)
            .text_color(p.tx)
            .text_size(px(14.))
            .child(self.render_head(&p, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .child(self.render_fades(&p))
                    .vertical_scrollbar(&self.main_scroll),
            )
    }
}
