//! 内置主题：9 套（4 暗 + 5 亮），色值参考 Winc 编辑器（github.com/DEEIX-AI/Winc
//! 的 theme/palettes.rs），外加沿用至今的德拉库拉。
//!
//! 切换走 `Ui::set_themes` + `Ui::set_appearance`：把该调色板同时写进浅色/深色
//! 两个槽位（我们的调色板自带明暗信息，不需要跟随系统切换），再按调色板的
//! `dark` 标记切外观。全部主题 Windows 10 风格方角：圆角字段归零。

use cpui::{Appearance, Color, Theme, Ui};

/// 一套主题的调色板。少量 token 即可派生整套 `Theme`。
#[allow(dead_code)]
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

/// 文本框聚焦用的主题变体：去掉 cpui text_input 聚焦时的 3px 外焦点环，
/// 只保留 1px 主色边框（焦点环经 `with_theme` 仅作用于输入框，不影响按钮/菜单的键盘焦点环）。
pub fn input_theme(mut theme: Theme) -> Theme {
    theme.ring = theme.ring.alpha(0.0);
    theme
}

/// 全部主题名（菜单顺序）
pub fn theme_names() -> Vec<&'static str> {
    THEMES.iter().map(|t| t.name).collect()
}

/// 该主题是否为暗色（主题菜单按明暗分组）。
pub fn is_dark(name: &str) -> bool {
    by_name(name).map(|p| p.dark).unwrap_or(true)
}

fn by_name(name: &str) -> Option<&'static Palette> {
    THEMES.iter().find(|t| t.name == name)
}

/// 亮度：0 = 黑，255 = 白。用于决定强调色上的文字取黑还是白。
fn luminance(v: u32) -> f32 {
    let r = ((v >> 16) & 0xFF) as f32;
    let g = ((v >> 8) & 0xFF) as f32;
    let b = (v & 0xFF) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
}

/// 强调色之上的文字色：底色亮则用黑，底色暗则用白。
fn on_color(v: u32) -> Color {
    if luminance(v) > 0.55 {
        Color::hex(0x000000)
    } else {
        Color::hex(0xFFFFFF)
    }
}

impl Palette {
    /// 派生成 cpui 的 `Theme`。
    ///
    /// 颜色按用途映射：窗框→background、主体→surface、输入框→muted、
    /// 边框→border、主色→accent、选中底→selection，语义色取调色板里的
    /// red/green/yellow。尺寸沿用 cpui 默认，仅把圆角归零（Windows 10 方角）。
    pub fn to_theme(&self) -> Theme {
        let mut t = if self.dark { Theme::dark() } else { Theme::light() };
        let hex = |v: u32| Color::hex(v);
        let frame = hex(self.frame);
        let card = hex(self.card);
        let popup = hex(self.popup);
        let input = hex(self.input);
        let border = hex(self.border);
        let text = hex(self.text);
        let accent = hex(self.accent);

        t.background = frame;
        t.foreground = text;
        t.surface = card;
        t.muted = input;
        t.muted_foreground = hex(self.muted_fg);
        t.border = border;
        t.border_strong = border.mix(text, 0.25);
        t.accent = accent;
        t.accent_hover = accent.mix(popup, 0.18);
        t.accent_active = hex(self.accent_fill);
        t.accent_foreground = on_color(self.accent);
        t.secondary = input;
        t.secondary_foreground = text;
        t.danger = hex(self.red);
        t.danger_hover = hex(self.red).mix(popup, 0.18);
        t.danger_active = hex(self.red).mix(text, 0.18);
        t.danger_foreground = on_color(self.red);
        t.success = hex(self.green);
        t.success_foreground = on_color(self.green);
        t.warning = hex(self.yellow);
        t.warning_foreground = on_color(self.yellow);
        // 焦点环用半透明主色（与 cpui 默认 Theme 的 ring alpha 一致：亮 0.28 / 暗 0.4）。
        // 直接用 accent 会把 3px 焦点环画成实心主色，输入框聚焦时边缘过重。
        t.ring = accent.alpha(if self.dark { 0.4 } else { 0.28 });
        t.shadow = Color::hex(0x000000).alpha(0.35);
        t.scrim = Color::hex(0x000000).alpha(0.45);
        t.tooltip = popup;
        t.tooltip_foreground = text;
        t.selection = hex(self.selection);

        // Windows 10 风格方角：三个圆角字段归零。
        t.radius_sm = 0.0;
        t.radius = 0.0;
        t.radius_lg = 0.0;
        // 关闭主题渐变：cpui 的主题切换默认是 0.24s 的颜色渐变，而应用空闲时
        // 不再出帧，渐变会停在半途（背景没换、强调色换了）。原 gpui 版是瞬时切换。
        t.motion = 0.0;
        t
    }

    /// 该调色板对应的外观（暗/亮）。
    pub fn appearance(&self) -> Appearance {
        if self.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        }
    }
}

/// 按名字取主题（不存在则用默认）。供启动时设置 `Options` 使用。
pub fn theme_by_name(name: &str) -> (&'static Palette, Theme) {
    let p = by_name(name).unwrap_or_else(|| {
        by_name(DEFAULT_THEME).expect("默认主题存在")
    });
    (p, p.to_theme())
}

/// 应用主题：把调色板写进浅色/深色两个槽位，再切外观。
/// 返回实际应用的主题名。
pub fn apply_named(name: &str, ui: &mut Ui<'_>) -> &'static str {
    let p = by_name(name).unwrap_or_else(|| {
        by_name(DEFAULT_THEME).expect("默认主题存在")
    });
    let t = p.to_theme();
    ui.set_themes(t, t);
    ui.set_appearance(p.appearance());
    p.name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_names_are_unique_and_include_default() {
        let names = theme_names();
        assert!(names.contains(&DEFAULT_THEME));
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn palette_maps_to_theme_colors() {
        let p = by_name(DEFAULT_THEME).expect("默认主题");
        let t = p.to_theme();
        assert_eq!(t.background, Color::hex(p.frame));
        assert_eq!(t.foreground, Color::hex(p.text));
        assert_eq!(t.accent, Color::hex(p.accent));
        assert_eq!(t.selection, Color::hex(p.selection));
        // 方角
        assert_eq!(t.radius, 0.0);
        assert_eq!(t.radius_lg, 0.0);
    }

    #[test]
    fn on_color_follows_luminance() {
        assert_eq!(on_color(0xFFFFFF), Color::hex(0x000000));
        assert_eq!(on_color(0x000000), Color::hex(0xFFFFFF));
    }
}