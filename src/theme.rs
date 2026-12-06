//! 内置主题：9 套（4 暗 + 5 亮），色值参考 Winc 编辑器（github.com/DEEIX-AI/Winc
//! 的 theme/palettes.rs），外加沿用至今的德拉库拉。
//!
//! 切换走 `Theme::change`（加载该模式注册的框架主题：radius/字体）+
//! `Theme::update`（覆盖颜色并同步 tokens/Base、刷新全部窗口）——
//! `update` 是唯一不会漂移的写入路径；直接改 `global_mut` 会让
//! colors / tokens / Base 三份拷贝不一致。
//!
//! 全部主题 Windows 10 风格方角：三个圆角字段归零（radius 归零会连带
//! radius_tokens()/radius_full() 等派生档位一起变方）。

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

/// 一套主题的调色板。少量 token 即可派生整套 `ThemeColor`。
pub struct Palette {
    pub name: &'static str,
    pub dark: bool,
    /// 窗框/标题栏/状态栏/侧栏
    pub frame: u32,
    /// 主体背景
    pub card: u32,
    /// 弹层（菜单/tooltip/对话框外层）
    pub popup: u32,
    /// 输入框底
    pub input: u32,
    /// 边框
    pub border: u32,
    pub text: u32,
    pub muted_fg: u32,
    /// 主色（按钮/选中框/焦点环）
    pub accent: u32,
    /// 主色按压态
    pub accent_fill: u32,
    /// 选中底
    pub selection: u32,
    pub red: u32,
    pub green: u32,
    pub yellow: u32,
    pub cyan: u32,
    pub magenta: u32,
    pub orange: u32,
}

/// 9 套内置主题（顺序即菜单顺序：暗色在前）。
pub static THEMES: &[Palette] = &[
    // —— 暗色 ——
    Palette { name: "墨蓝", dark: true,
        frame: 0x101114, card: 0x181A1E, popup: 0x212328, input: 0x1E2126, border: 0x2C2F35,
        text: 0xDFE1E5, muted_fg: 0x8C9098, accent: 0x548AF7, accent_fill: 0x3574F0,
        selection: 0x214283, red: 0xF75464, green: 0x5FB865, yellow: 0xF2C55C,
        cyan: 0x4CC3CE, magenta: 0xD896CB, orange: 0xD6AE58 },
    Palette { name: "炭火", dark: true,
        frame: 0x313335, card: 0x2B2B2B, popup: 0x3C3F41, input: 0x323232, border: 0x4B4D4F,
        text: 0xBBBBBB, muted_fg: 0x8C8C8C, accent: 0x589DF6, accent_fill: 0x365880,
        selection: 0x214283, red: 0xFF6B68, green: 0xA8C023, yellow: 0xD6BF55,
        cyan: 0x299999, magenta: 0xAE8ABE, orange: 0xCC7832 },
    Palette { name: "深夜", dark: true,
        frame: 0x181A1C, card: 0x121514, popup: 0x1E2022, input: 0x16191B, border: 0x26292C,
        text: 0xC0C2C1, muted_fg: 0x8C8E90, accent: 0x3FA2CC, accent_fill: 0x2A7BA3,
        selection: 0x264F78, red: 0xF48771, green: 0x0DBC79, yellow: 0xCCA700,
        cyan: 0x29B8DB, magenta: 0xBC3FBC, orange: 0xD6AE58 },
    Palette { name: "暮紫", dark: true,
        frame: 0x1E2227, card: 0x282C34, popup: 0x2F343E, input: 0x2D323B, border: 0x3A3F4B,
        text: 0xABB2BF, muted_fg: 0x929BAB, accent: 0x61AFEF, accent_fill: 0x4D78CC,
        selection: 0x3E4451, red: 0xE06C75, green: 0x98C379, yellow: 0xE5C07B,
        cyan: 0x56B6C2, magenta: 0xC678DD, orange: 0xD19A66 },
    Palette { name: "德拉库拉", dark: true,
        frame: 0x21222C, card: 0x282A36, popup: 0x21222C, input: 0x343746, border: 0x44475A,
        text: 0xF8F8F2, muted_fg: 0x7A8AB8, accent: 0xBD93F9, accent_fill: 0xA87BE8,
        selection: 0x44475A, red: 0xFF5555, green: 0x50FA7B, yellow: 0xF1FA8C,
        cyan: 0x8BE9FD, magenta: 0xFF79C6, orange: 0xFFB86C },
    // —— 亮色 ——
    Palette { name: "晴空", dark: false,
        frame: 0xEBECF0, card: 0xFFFFFF, popup: 0xFFFFFF, input: 0xF7F8FA, border: 0xD5D9E0,
        text: 0x1E1F22, muted_fg: 0x6C707E, accent: 0x3574F0, accent_fill: 0x3574F0,
        selection: 0xA6D2FF, red: 0xE55765, green: 0x067D17, yellow: 0xC27D04,
        cyan: 0x0E8C9E, magenta: 0xA33EB5, orange: 0xD97C00 },
    Palette { name: "素纸", dark: false,
        frame: 0xEFEAE2, card: 0xFBF9F4, popup: 0xFFFDF9, input: 0xF4F0E8, border: 0xD9D2C4,
        text: 0x3D3A34, muted_fg: 0x8A8274, accent: 0x3E7C59, accent_fill: 0x2F6244,
        selection: 0xDCE9E1, red: 0xC4432B, green: 0x2E7D46, yellow: 0x9C6F14,
        cyan: 0x2B7A8C, magenta: 0x9A4E8C, orange: 0xB25E1F },
    Palette { name: "朱砂", dark: false,
        frame: 0xE6EBF2, card: 0xFFFFFF, popup: 0xFFFFFF, input: 0xF3F6FA, border: 0xC9D3DF,
        text: 0x1C2B3A, muted_fg: 0x5D6B7C, accent: 0x1E5AA8, accent_fill: 0x174780,
        selection: 0xC7D9F5, red: 0xC42B1C, green: 0x146C2F, yellow: 0x8F6400,
        cyan: 0x1B6E7D, magenta: 0x7C4CB8, orange: 0xB45309 },
    Palette { name: "晨雾", dark: false,
        frame: 0xE2E7E9, card: 0xF4F7F8, popup: 0xFFFFFF, input: 0xEDF1F2, border: 0xCFD8DA,
        text: 0x33414A, muted_fg: 0x64737C, accent: 0x0E7490, accent_fill: 0x0B5C73,
        selection: 0xD3E3E7, red: 0xD64541, green: 0x27835B, yellow: 0x9A7015,
        cyan: 0x0891B2, magenta: 0x8E4B9E, orange: 0xC2740A },
];

pub const DEFAULT_THEME: &str = "德拉库拉";

/// 全部主题名（菜单顺序）
pub fn theme_names() -> Vec<&'static str> {
    THEMES.iter().map(|t| t.name).collect()
}

fn by_name(name: &str) -> Option<&'static Palette> {
    THEMES.iter().find(|t| t.name == name)
}

/// `#RRGGBB` → `Hsla`
fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

/// 按名字应用主题（不存在则用默认）并记录为当前主题。返回实际应用的名字。
pub fn apply_named(name: &str, cx: &mut App) -> &'static str {
    let def = by_name(name).unwrap_or_else(|| by_name(DEFAULT_THEME).expect("默认主题存在"));
    apply_palette(def, cx);
    set_current(def.name);
    def.name
}

fn apply_palette(def: &Palette, cx: &mut App) {
    // 先切模式：加载该模式注册的主题（radius/字体框架），
    // 颜色放第二次 update 里改，避免被加载覆盖。
    let mode = if def.dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, None, cx);

    Theme::update(cx, |theme| {
        // 主题级字体：对话框、下拉菜单、tooltip 挂在根节点之外，
        // 只有主题级字体才会被它们继承。
        theme.font_family = "Microsoft YaHei".into();

        // Windows 10 风格方角：三个圆角字段全部归零（radius 归零连带全部派生档位变方）
        theme.radius = px(0.);
        theme.radius_lg = px(0.);
        theme.window_radius = px(0.);

        let c = &mut theme.colors;
        let (frame, card, popup, input, border) =
            (hex(def.frame), hex(def.card), hex(def.popup), hex(def.input), hex(def.border));
        let (text, muted_fg) = (hex(def.text), hex(def.muted_fg));
        let (accent, accent_fill, selection) =
            (hex(def.accent), hex(def.accent_fill), hex(def.selection));
        let (red, green, yellow, cyan, magenta, orange) = (
            hex(def.red), hex(def.green), hex(def.yellow),
            hex(def.cyan), hex(def.magenta), hex(def.orange),
        );

        // —— 基础 ——
        c.background = card;
        c.foreground = text;
        c.border = border;
        c.window_border = border;
        c.muted = input;
        c.muted_foreground = muted_fg;
        c.accent = selection;
        c.accent_foreground = text;
        c.selection = selection;
        c.ring = accent;
        c.caret = text;
        c.input = input;
        c.popover = popup;
        c.popover_foreground = text;
        c.title_bar = frame;
        c.title_bar_border = border;
        c.status_bar = frame;
        c.status_bar_border = border;
        c.accordion = card;
        c.group_box = frame;
        c.group_box_foreground = text;
        c.skeleton = input;
        c.description_list_label = input;
        c.description_list_label_foreground = text;
        c.drag_border = accent;
        c.drop_target = selection;

        // —— 主色（accent）——
        c.primary = accent;
        c.primary_hover = accent_fill;
        c.primary_active = accent_fill;
        // 主色按钮文字：亮色主题蓝底白字，暗色主题同理
        c.primary_foreground = hex(0xFFFFFF);

        // —— 次色（弹层灰）——
        c.secondary = popup;
        c.secondary_hover = border;
        c.secondary_active = input;
        c.secondary_foreground = text;

        // —— 语义色 ——
        c.danger = red;
        c.danger_hover = red;
        c.danger_active = red;
        c.danger_foreground = hex(0xFFFFFF);
        c.success = green;
        c.success_hover = green;
        c.success_active = green;
        c.success_foreground = hex(0xFFFFFF);
        c.warning = orange;
        c.warning_hover = orange;
        c.warning_active = orange;
        c.warning_foreground = hex(0xFFFFFF);
        c.info = cyan;
        c.info_hover = cyan;
        c.info_active = cyan;
        c.info_foreground = hex(0xFFFFFF);
        c.link = cyan;
        c.link_hover = cyan;
        c.link_active = cyan;

        // —— 按钮 ——
        c.button = popup;
        c.button_hover = border;
        c.button_active = input;
        c.button_foreground = text;
        c.button_primary = accent;
        c.button_primary_hover = accent_fill;
        c.button_primary_active = accent_fill;
        c.button_primary_foreground = hex(0xFFFFFF);
        c.button_secondary = popup;
        c.button_secondary_hover = border;
        c.button_secondary_active = input;
        c.button_secondary_foreground = text;
        c.button_danger = red;
        c.button_danger_hover = red;
        c.button_danger_active = red;
        c.button_danger_foreground = hex(0xFFFFFF);
        c.button_success = green;
        c.button_success_hover = green;
        c.button_success_active = green;
        c.button_success_foreground = hex(0xFFFFFF);
        c.button_warning = orange;
        c.button_warning_hover = orange;
        c.button_warning_active = orange;
        c.button_warning_foreground = hex(0xFFFFFF);
        c.button_info = cyan;
        c.button_info_hover = cyan;
        c.button_info_active = cyan;
        c.button_info_foreground = hex(0xFFFFFF);

        // —— 列表 / 表格 ——
        c.list = card;
        c.list_even = frame;
        c.list_head = input;
        c.list_hover = selection;
        c.list_active = selection;
        c.list_active_border = accent;
        c.list_highlight_foreground = text;
        c.table = card;
        c.table_even = frame;
        c.table_head = input;
        c.table_head_foreground = text;
        c.table_foot = input;
        c.table_foot_foreground = text;
        c.table_hover = selection;
        c.table_active = selection;
        c.table_active_border = accent;
        c.table_row_border = border;

        // —— 侧边栏 ——
        c.sidebar = frame;
        c.sidebar_foreground = text;
        c.sidebar_border = border;
        c.sidebar_accent = selection;
        c.sidebar_accent_foreground = text;
        c.sidebar_primary = accent;
        c.sidebar_primary_foreground = hex(0xFFFFFF);

        // —— 标签页 / 开关 / 滑块 / 进度 ——
        c.tab = card;
        c.tab_foreground = text;
        c.tab_active = input;
        c.tab_active_foreground = text;
        c.tab_bar = frame;
        c.tab_bar_segmented = input;
        c.switch = border;
        c.switch_thumb = text;
        c.slider_bar = border;
        c.slider_thumb = accent;
        c.progress_bar = accent;

        // —— 滚动条 ——
        c.scrollbar = card;
        c.scrollbar_thumb = border;
        c.scrollbar_thumb_hover = muted_fg;

        // —— 图表与调色板 ——
        c.chart_bullish = green;
        c.chart_bearish = red;
        c.chart_grid = border;
        c.red = red;
        c.red_light = red;
        c.green = green;
        c.green_light = green;
        c.blue = cyan;
        c.blue_light = cyan;
        c.yellow = yellow;
        c.yellow_light = yellow;
        c.magenta = magenta;
        c.magenta_light = magenta;
        c.cyan = cyan;
        c.cyan_light = cyan;
    });
}

// —— 搜索高亮/日志方向色（组件引用的派生色，随主题走）——

/// 搜索高亮背景（主题黄）
pub fn highlight_bg() -> u32 {
    by_name(current())  // 占位，见下
        .map(|t| t.yellow)
        .unwrap_or(0xF1FA8C)
}

/// 当前匹配高亮背景（主题橙）
pub fn highlight_active_bg() -> u32 {
    by_name(current()).map(|t| t.orange).unwrap_or(0xFFB86C)
}

/// 高亮背景上的文字色（用主题底色保证对比）
pub fn highlight_fg() -> u32 {
    by_name(current()).map(|t| t.card).unwrap_or(0x282A36)
}

/// 日志「发送」方向色（主题紫/主色）
pub fn dir_sent() -> u32 {
    by_name(current()).map(|t| t.accent).unwrap_or(0xBD93F9)
}

/// 日志「接收」方向色（主题绿）
pub fn dir_recv() -> u32 {
    by_name(current()).map(|t| t.green).unwrap_or(0x50FA7B)
}

// —— 当前主题记录（进程内；持久化在 db/theme.json，由 store/main 管理）——

use std::cell::Cell;
thread_local! {
    static CURRENT: Cell<&'static str> = const { Cell::new(DEFAULT_THEME) };
}

/// 当前主题名（仅供日志/调试；UI 状态以 AppState.current_theme 为准）
pub fn current() -> &'static str {
    CURRENT.with(|c| c.get())
}

fn set_current(name: &'static str) {
    CURRENT.with(|c| c.set(name));
}
