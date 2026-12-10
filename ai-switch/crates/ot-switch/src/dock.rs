//! Dock 图标：打包成 .app 时系统用 `Info.plist` 里的 `AppIcon.icns`；直接运行可执行文件
//! （`cargo run`、`cargo install` 后的 `ot-switch`）时没有 bundle，Dock 显示通用的可执行文件图标。
//! 启动时把编译进二进制的 PNG 设成应用图标，两种方式看到的都是 OpenToken 图标。

use objc2::{AnyThread as _, MainThreadMarker};
#[cfg(feature = "screenshot")]
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::NSData;

/// 与 `packaging/macos/AppIcon.icns` 同一套图标，来源见 docs/development.md「应用图标」。
const ICON_PNG: &[u8] = include_bytes!("../assets/app-icon.png");

/// 在主线程、NSApplication 创建之后调用（GPUI 的 `run` 回调里）。
pub fn set_icon() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(ICON_PNG);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        eprintln!("[dock] 应用图标解码失败");
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: 主线程调用，传入的是有效的 NSImage
    unsafe { app.setApplicationIconImage(Some(&image)) };
}

/// 去掉红绿灯里的全屏（绿色）按钮，只留关闭和最小化；同时禁止进入全屏
/// （双击标题栏、「进入全屏幕」菜单、⌃⌘F 都走 `toggleFullScreen:`，`FullScreenNone` 下系统不响应）。
/// 窗口大小固定，本来也不能缩放。在窗口打开后、主线程调用。
pub fn remove_zoom_button() {
    use objc2_app_kit::{NSWindowButton, NSWindowCollectionBehavior};
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    for w in NSApplication::sharedApplication(mtm).windows().iter() {
        let b = w.collectionBehavior();
        w.setCollectionBehavior(
            (b - NSWindowCollectionBehavior::FullScreenPrimary) | NSWindowCollectionBehavior::FullScreenNone,
        );
        if let Some(zoom) = w.standardWindowButton(NSWindowButton::ZoomButton) {
            // GPUI 只会移动红绿灯的位置，不会重新显示
            zoom.setHidden(true);
            zoom.setEnabled(false);
        }
    }
}

/// 把当前 Dock 图标（`NSApp.applicationIconImage`）导出成 TIFF，截图验收时确认图标已经换上。
#[cfg(feature = "screenshot")]
pub fn dump_icon(path: &std::path::Path) -> std::io::Result<()> {
    let mtm = MainThreadMarker::new().ok_or(std::io::ErrorKind::Other)?;
    let image: Retained<NSImage> = NSApplication::sharedApplication(mtm)
        .applicationIconImage()
        .ok_or(std::io::ErrorKind::NotFound)?;
    let tiff = image.TIFFRepresentation().ok_or(std::io::ErrorKind::InvalidData)?;
    std::fs::write(path, tiff.to_vec())
}

/// 截图验收：打印主窗口大小、GPUI 视图大小、是否可缩放（styleMask 里有没有 Resizable）
/// 和标题栏是否透明（透明时视图铺满整个窗口，没有单独的标题栏）。
#[cfg(feature = "screenshot")]
pub fn describe_window() -> Option<String> {
    use objc2_app_kit::NSWindowStyleMask;
    let mtm = MainThreadMarker::new()?;
    let windows = NSApplication::sharedApplication(mtm).windows();
    let w = windows.iter().next()?;
    let frame = w.frame().size;
    let view = w.contentView()?.frame().size;
    let resizable = w.styleMask().contains(NSWindowStyleMask::Resizable);
    let zoom_hidden = w
        .standardWindowButton(objc2_app_kit::NSWindowButton::ZoomButton)
        .is_none_or(|b| b.isHidden());
    let no_fullscreen = w
        .collectionBehavior()
        .contains(objc2_app_kit::NSWindowCollectionBehavior::FullScreenNone);
    Some(format!(
        "frame {}x{} view {}x{} resizable={resizable} transparent_titlebar={} zoom_hidden={zoom_hidden} fullscreen_none={no_fullscreen}",
        frame.width,
        frame.height,
        view.width,
        view.height,
        w.titlebarAppearsTransparent()
    ))
}

/// 截图验收：`render_to_image` 只画 GPUI 的内容，不含系统画的红绿灯。把红绿灯所在的标题栏容器
/// （透明标题栏下贴着窗口顶边、和窗口同宽）单独画成 TIFF，叠到截图左上角就是窗口顶部的真实样子。
/// 返回红绿灯三个按钮在窗口里的位置（左上角为原点，单位 pt）。
#[cfg(feature = "screenshot")]
pub fn dump_titlebar(path: &std::path::Path) -> Option<String> {
    use objc2_app_kit::NSWindowButton;
    let mtm = MainThreadMarker::new()?;
    let windows = NSApplication::sharedApplication(mtm).windows();
    let w = windows.iter().next()?;
    let win_h = w.frame().size.height;
    let close = w.standardWindowButton(NSWindowButton::CloseButton)?;
    // SAFETY: 主线程读视图层级
    let container = unsafe { close.superview()?.superview()? };
    let bounds = container.bounds();
    let rep = container.bitmapImageRepForCachingDisplayInRect(bounds)?;
    container.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    std::fs::write(path, rep.TIFFRepresentation()?.to_vec()).ok()?;
    let frames: Vec<String> = [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ]
    .into_iter()
    .filter_map(|b| w.standardWindowButton(b))
    .filter(|b| !b.isHidden())
    .map(|b| {
        // 按钮坐标相对标题栏容器（原点在左下），容器贴着窗口顶边
        let f = b.frame();
        let top = win_h - container.frame().origin.y - f.origin.y - f.size.height;
        format!("({}, {}) {}x{}", f.origin.x, top, f.size.width, f.size.height)
    })
    .collect();
    Some(format!(
        "container {}x{} at y={} buttons {}",
        bounds.size.width,
        bounds.size.height,
        container.frame().origin.y,
        frames.join(" ")
    ))
}
