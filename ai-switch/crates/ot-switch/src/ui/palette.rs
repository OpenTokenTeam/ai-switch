//! 设计稿 simple.html 的色阶，映射到 gpui-kit 主题。
//!
//! 界面只用一条墨灰色阶 + 一个强调色；品牌色只出现在工具标识和配置文件键名上。

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{App, Hsla, Pixels, px, rgb};

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub deep: Hsla,
    pub bg: Hsla,
    pub card: Hsla,
    pub card2: Hsla,
    pub tx: Hsla,
    pub tx2: Hsla,
    pub tx3: Hsla,
    /// `--line`：前景 8%。
    pub line: Hsla,
    /// `--line-2`：前景 14%。
    pub line2: Hsla,
    pub ac: Hsla,
    pub on_ac: Hsla,
    pub pri_bg: Hsla,
    pub pri_tx: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub err: Hsla,
}

pub const R: Pixels = px(5.);
pub const R_SM: Pixels = px(4.);
pub const R_XS: Pixels = px(3.);
pub const R_CARD: Pixels = px(8.);

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Palette {
    pub fn light() -> Self {
        let tx = c(0x111827);
        Self {
            dark: false,
            deep: c(0xffffff),
            bg: c(0xf5f7fa),
            card: c(0xffffff),
            card2: c(0xeceff4),
            tx,
            tx2: c(0x4b5565),
            tx3: c(0x6b7487),
            line: tx.alpha(0.08),
            line2: tx.alpha(0.14),
            ac: c(0x2f5fd0),
            on_ac: c(0xffffff),
            pri_bg: c(0x2f5fd0),
            pri_tx: c(0xffffff),
            ok: c(0x15803d),
            warn: c(0xb45309),
            err: c(0xc8322b),
        }
    }

    pub fn dark() -> Self {
        let tx = c(0xeef0f5);
        Self {
            dark: true,
            deep: c(0x07080d),
            bg: c(0x0b0d14),
            card: c(0x11141c),
            card2: c(0x1a1e28),
            tx,
            tx2: c(0xa3a9b8),
            tx3: c(0x7a8296),
            line: tx.alpha(0.08),
            line2: tx.alpha(0.14),
            ac: c(0x6f9bff),
            on_ac: c(0x0b0d14),
            // 深色下主按钮用近白，强调色留给选中态
            pri_bg: c(0xeef0f5),
            pri_tx: c(0x0b0d14),
            ok: c(0x4cc38a),
            warn: c(0xf0b04a),
            err: c(0xff7a72),
        }
    }

    pub fn get(cx: &App) -> Self {
        if cx.theme().is_dark() {
            Self::dark()
        } else {
            Self::light()
        }
    }

    /// `color-mix(in srgb, a p, b)` 的近似。
    pub fn mix(a: Hsla, b: Hsla, p: f32) -> Hsla {
        let (a, b) = (a.to_rgb(), b.to_rgb());
        let m = |x: f32, y: f32| x * p + y * (1. - p);
        gpui_kit::Rgba {
            r: m(a.r, b.r),
            g: m(a.g, b.g),
            b: m(a.b, b.b),
            a: m(a.a, b.a),
        }
        .into()
    }
}

/// 切换明暗并把设计稿色阶写进 gpui-kit 主题，让 Input、Button、Dialog 等组件跟着走。
pub fn apply(mode: ThemeMode, cx: &mut App) {
    // `change` 会加载该模式的内置主题并覆盖颜色，所以颜色要在之后的 `update` 里改。
    Theme::change(mode, None, cx);
    let p = if mode.is_dark() {
        Palette::dark()
    } else {
        Palette::light()
    };
    Theme::update(cx, |t| {
        t.background = p.bg;
        t.foreground = p.tx;
        t.border = p.line;
        t.input = p.line2;
        t.ring = p.line2;
        t.caret = p.tx;
        t.selection = p.ac.alpha(0.25);
        t.primary = p.ac;
        t.primary_hover = p.ac;
        t.primary_active = p.ac;
        t.primary_foreground = p.on_ac;
        t.muted_foreground = p.tx3;
        t.secondary_foreground = p.tx3;
        t.secondary_hover = p.tx.alpha(0.08);
        t.secondary_active = p.tx.alpha(0.12);
        t.link = p.ac;
        t.link_hover = p.ac;
        t.link_active = p.ac;
        t.popover = p.card;
        t.popover_foreground = p.tx;
        t.overlay = p.deep.alpha(0.62);
        t.scrollbar_thumb = p.line2;
        t.scrollbar_thumb_hover = p.tx3;
        t.radius = R;
        t.radius_lg = R_CARD;
        // 设计稿：焦点不画光圈、不换边框色
        t.focus_ring = false;
        t.shadow = false;
    });
}
