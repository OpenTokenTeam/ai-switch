//! 无人值守截图（`--features screenshot`）：依次切到各个场景，用 GPUI 的离屏渲染导出 PNG。
//!
//! 不依赖系统「屏幕录制」权限：`Window::render_to_image` 直接把当前帧的 Scene 渲染到纹理。

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::ThemeMode;
use gpui_kit::*;

use crate::ui::{palette, view::OtSwitch};

const SCENES: &[&str] = &[
    "idle", "status", "ready", "gateway", "running", "result", "result-all", "failed", "failed-claude", "failed-dsh", "all-failed",
    "theme-system", "theme-light", "theme-dark", "ver-checking", "ver-latest", "ver-update", "ver-downloading", "ver-ready",
];

/// 逐帧绘制一段时间后导出 PNG。窗口被遮挡时系统不发重绘，动画不会前进，所以主动画。
async fn shoot(window: AnyWindowHandle, path: PathBuf, cx: &mut AsyncApp) {
    shoot_frames(window, path, 30, cx).await
}

async fn shoot_frames(window: AnyWindowHandle, path: PathBuf, frames: usize, cx: &mut AsyncApp) {
    for _ in 0..frames {
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let res = window.update(cx, |_, window, _| window.render_to_image());
    match res {
        Ok(Ok(img)) => match img.save(&path) {
            Ok(()) => eprintln!("[shot] {}", path.display()),
            Err(e) => eprintln!("[shot] save {}: {e}", path.display()),
        },
        Ok(Err(e)) => eprintln!("[shot] render {}: {e}", path.display()),
        Err(e) => eprintln!("[shot] window {}: {e}", path.display()),
    }
}

/// `OT_SWITCH_LIVE_KEY` + `OT_SWITCH_LIVE_HOME`：用真实 Key 在临时目录里配置所有工具，截运行中和结果。
async fn live(window: AnyWindowHandle, view: Entity<OtSwitch>, dir: &std::path::Path, cx: &mut AsyncApp) {
    let (Ok(key), Ok(home)) = (
        std::env::var("OT_SWITCH_LIVE_KEY"),
        std::env::var("OT_SWITCH_LIVE_HOME"),
    ) else {
        return;
    };
    cx.update(|cx| palette::apply(ThemeMode::Light, cx));
    let _ = window.update(cx, |_, window, cx| {
        view.update(cx, |v, cx| v.live(&key, home.into(), window, cx))
    });
    // 每 150ms 截一张，留下配置中 / 测试中 / 成功的过程（各工具测试时长不同，Codex 会久一些）
    let mut n = 0;
    while cx.update(|cx| view.read(cx).busy()) && n < 40 {
        shoot_frames(window, dir.join(format!("live-step-{n:02}.png")), 2, cx).await;
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
        n += 1;
    }
    while cx.update(|cx| view.read(cx).busy()) {
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    shoot(window, dir.join("live-result.png"), cx).await;
}

pub fn run(window: AnyWindowHandle, view: Entity<OtSwitch>, dir: PathBuf, cx: &mut App) {
    std::fs::create_dir_all(&dir).expect("create screenshot dir");
    // 没有「屏幕录制」权限也能确认 Dock 图标：把 NSApp 当前的应用图标导出来
    #[cfg(target_os = "macos")]
    match crate::dock::dump_icon(&dir.join("dock-icon.tiff")) {
        Ok(()) => eprintln!("[shot] {}", dir.join("dock-icon.tiff").display()),
        Err(e) => eprintln!("[shot] dock icon: {e}"),
    }
    #[cfg(target_os = "macos")]
    if let Some(w) = crate::dock::describe_window() {
        eprintln!("[shot] window {w}");
    }
    view.update(cx, |v, _| v.use_demo_runner());
    cx.spawn(async move |cx| {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for scene in SCENES {
                cx.update(|cx| palette::apply(mode, cx));
                let _ = window.update(cx, |_, window, cx| {
                    view.update(cx, |v, cx| v.demo(scene, window, cx))
                });
                shoot(window, dir.join(format!("{}-{scene}.png", mode.name())), cx).await;
                // 红绿灯由系统画，布局好之后再单独导出（第一帧之前 GPUI 还没把它们挪到头部那一行）
                #[cfg(target_os = "macos")]
                if mode == ThemeMode::Light && *scene == "idle" {
                    let t = dir.join("titlebar.tiff");
                    if let Some(info) = cx.update(|_| crate::dock::dump_titlebar(&t)) {
                        eprintln!("[shot] titlebar {info}");
                    }
                }
            }
        }
        // 悬停说明：测试中的项、成功的项（鼠标停在名称上，等系统的悬停延迟过去再截）
        for (scene, tab, name) in [
            ("running", 3usize, "hover-test"),
            ("result", 1, "hover-ok"),
            ("result", 0, "hover-claude"),
            ("result-all", 7, "hover-dsh"),
        ] {
            cx.update(|cx| palette::apply(ThemeMode::Light, cx));
            let _ = window.update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.demo(scene, window, cx));
                window.refresh();
                window.draw(cx).clear(cx);
                // 勾选网格：头部 57px + 内边距 24px，3 列（列宽 (512 - 32) / 3、列距 16），行高 28、行距 8
                let col_w = (560. - 48. - 32.) / 3.;
                let (row, col) = ((tab / 3) as f32, (tab % 3) as f32);
                let at = point(px(24. + col * (col_w + 16.) + 60.), px(57. + 24. + row * 36. + 14.));
                window.simulate_mouse_move(at, cx);
            });
            cx.background_executor().timer(Duration::from_millis(700)).await;
            shoot(window, dir.join(format!("light-{name}.png")), cx).await;
            let _ = window.update(cx, |_, window, cx| window.simulate_mouse_move(Point::default(), cx));
        }
        live(window, view, &dir, cx).await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}
