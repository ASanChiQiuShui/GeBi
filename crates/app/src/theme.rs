//! 暖纸色工作台：米白底、白卡片、墨色胶囊按钮、蓝色速度曲线。
//! 对照「信息密集型原生工作区」那张参考图，全部由 GPUI 直接画，没有网页层。

use gpui::{IntoElement, Rgba, div, prelude::*, px, relative, rgb, rgba};

pub const ICON: &str = "Segoe MDL2 Assets";

/// 窗口 / 页面底色（暖米白）
pub const BG_TOP: u32 = 0xf4f1ea;
pub const BG_BOTTOM: u32 = 0xf4f1ea;

pub const RAIL: u32 = 0xf4f1ea;
pub const RAIL_HOVER: u32 = 0xe9e4da;
pub const LIST: u32 = 0xf4f1ea;
pub const BG: u32 = 0xf4f1ea;
pub const PANEL: u32 = 0xffffff;
pub const CARD_HOVER: u32 = 0xfaf8f4;
pub const BORDER: u32 = 0xe6e1d6;
pub const TRACK: u32 = 0xe7e2d8;
pub const TEXT: u32 = 0x1c1b19;
pub const MUTED: u32 = 0x8a857c;
pub const FAINT: u32 = 0xb5afa4;
/// 主按钮：近黑墨色，比大面积彩色更耐看
pub const INK: u32 = 0x242320;
pub const INK_HOVER: u32 = 0x3a3834;
/// 曲线 / 进行中：参考图里的蓝
pub const ACCENT: u32 = 0x3d74e8;
pub const ACCENT_DARK: u32 = 0x2f5ec4;
pub const ACCENT_SOFT: u32 = 0xe8eefb;
/// 曲线下面的淡填充（约 18% 透明度）
pub const ACCENT_FILL: u32 = 0x3d74e82e;
pub const STAGE: u32 = 0xf7f4ee;
pub const GREEN: u32 = 0x2f9d62;
pub const GREEN_SOFT: u32 = 0xe5f4eb;
pub const INK_GREEN: u32 = 0x217a49;
pub const RED: u32 = 0xc4544a;
pub const RED_SOFT: u32 = 0xf8ecea;
pub const AMBER: u32 = 0xb7812a;
pub const AMBER_SOFT: u32 = 0xf8f1e3;
pub const BUBBLE_MINE: u32 = 0xe7eefb;
pub const BUBBLE_OTHER: u32 = 0xffffff;

/// 卡片底色。参数留着是为了少改旧调用，现在一律纯白。
pub fn glass(_percent: u8) -> Rgba {
    rgba(0xffffffff)
}

pub fn glass_edge(_percent: u8) -> Rgba {
    rgba(0xe6e1d6ff)
}

pub fn glass_panel() -> gpui::Div {
    div()
        .rounded_xl()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(BORDER))
        .shadow_sm()
}

pub fn progress_bar(fraction: f32, color: u32) -> impl IntoElement {
    let fraction = fraction.clamp(0.0, 1.0);
    div()
        .h(px(6.0))
        .w_full()
        .bg(rgb(TRACK))
        .rounded_full()
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fraction))
                .bg(rgb(color))
                .rounded_full(),
        )
}

pub fn dot(color: u32, size: f32) -> impl IntoElement {
    div().size(px(size)).rounded_full().bg(rgb(color)).flex_shrink_0()
}
