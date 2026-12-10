// Windows 打包版不弹控制台窗口：编成 GUI 程序，内部日志（eprintln）不显示给用户。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod dock;
mod runtime;
#[cfg(feature = "screenshot")]
mod screenshot;
mod state;
mod ui;

use gpui_kit::assets::Assets;
use gpui_kit::component::ThemeMode;
use gpui_kit::*;

use crate::state::prefs::{Prefs, ThemePref};
use crate::ui::view::{WINDOW_H, WINDOW_W};

actions!(ot_switch, [Quit, CloseWindow]);

fn bind_app_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(ui::view::keys::QUIT, Quit, None),
        KeyBinding::new(ui::view::keys::CLOSE, CloseWindow, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &CloseWindow, cx| {
        if let Some(w) = cx.active_window() {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        }
    });
    // 只有一个窗口：关掉就退出（macOS 默认会留在 Dock 里，这里不需要）
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    cx.set_menus([
        Menu::new("AI Switch").items([MenuItem::action("退出 AI Switch", Quit)]),
        Menu::new("窗口").items([MenuItem::action("关闭窗口", CloseWindow)]),
    ]);
}

fn main() {
    gpui_kit::application().with_assets(Assets).run(|cx| {
        gpui_kit::init(cx);
        #[cfg(target_os = "macos")]
        dock::set_icon();
        // Windows 自动更新后删掉旧版本留下的 .old（见 state::install）
        #[cfg(windows)]
        std::thread::spawn(state::install::cleanup_old);
        runtime::Tokio::init(cx);
        bind_app_keys(cx);
        ui::view::bind_keys(cx);
        #[cfg(feature = "screenshot")]
        let shots = std::env::var_os("OT_SWITCH_SHOTS").is_some();
        #[cfg(not(feature = "screenshot"))]
        let shots = false;
        // 截图时不碰本机偏好
        let prefs = if shots { Prefs::default() } else { Prefs::load() };
        // OT_SWITCH_THEME=dark|light 强制指定；否则用上次手动选的；都没有就跟随系统
        let dark = match (std::env::var("OT_SWITCH_THEME").as_deref(), prefs.theme) {
            (Ok("dark"), _) => true,
            (Ok("light"), _) => false,
            (_, Some(t)) => t == ThemePref::Dark,
            _ => matches!(
                cx.window_appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        ui::palette::apply(
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            cx,
        );

        let options = WindowOptions {
            // 窗口固定为设计稿卡片的大小，居中打开，不能拖动改变大小；内容多了在卡片里滚动
            window_bounds: Some(WindowBounds::centered(size(px(WINDOW_W), px(WINDOW_H)), cx)),
            is_resizable: false,
            // macOS 标题栏透明、不显示文字，卡片头部兼做标题栏并负责拖动窗口
            titlebar: Some(ui::view::titlebar()),
            app_owns_titlebar_drag: ui::view::CUSTOM_TITLEBAR,
            ..Default::default()
        };
        let (_window, _view) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                let mut v = ui::view::OtSwitch::new(window, cx);
                if !shots {
                    v.attach_system(prefs, window, cx);
                }
                v
            })
        })
        .expect("failed to open window");
        // 只留关闭和最小化，不能全屏
        #[cfg(target_os = "macos")]
        dock::remove_zoom_button();
        cx.activate(true);

        #[cfg(feature = "screenshot")]
        if let Ok(dir) = std::env::var("OT_SWITCH_SHOTS") {
            screenshot::run(_window, _view, dir.into(), cx);
        }
    });
}
