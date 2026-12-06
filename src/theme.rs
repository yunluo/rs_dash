//! Dracula 主题（<https://draculatheme.com/>）+ Windows 10 风格方角（全部圆角归零）。
//!
//! gpui-component 0.12 没有内置 Dracula 预设：先切到暗色模式加载已注册的暗色主题，
//! 再用 [`Theme::update`] 覆盖 `ThemeColor`。`update` 是唯一不会漂移的写入路径——
//! 它把 colors 同步到 tokens、重建 Base 投影并刷新所有窗口；
//! 直接改 `Theme::global_mut` 会让 colors / tokens / Base 三份拷贝不一致。

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

// Dracula 官方调色板
const BG: u32 = 0x282A36;
const BG_DARK: u32 = 0x21222C; // 面板/标题栏/弹层
const BG_LIGHT: u32 = 0x343746; // 输入框/表头/次级面
const CURRENT_LINE: u32 = 0x44475A; // 选中/悬停/边框
const FG: u32 = 0xF8F8F2;
const COMMENT: u32 = 0x6272A4; // 次要文字
const CYAN: u32 = 0x8BE9FD;
const GREEN: u32 = 0x50FA7B;
const ORANGE: u32 = 0xFFB86C;
const PINK: u32 = 0xFF79C6;
const PURPLE: u32 = 0xBD93F9;
const RED: u32 = 0xFF5555;
const YELLOW: u32 = 0xF1FA8C;

// —— 供组件引用的主题色（避免散落硬编码）——
/// 搜索高亮背景（Dracula 黄）
pub const HIGHLIGHT_BG: u32 = YELLOW;
/// 当前匹配高亮背景（Dracula 橙）
pub const HIGHLIGHT_ACTIVE_BG: u32 = ORANGE;
/// 高亮背景上的文字色（Dracula 背景，保证对比）
pub const HIGHLIGHT_FG: u32 = BG;
/// 日志「发送」方向色（Dracula 紫）
pub const DIR_SENT: u32 = PURPLE;
/// 日志「接收」方向色（Dracula 绿）
pub const DIR_RECV: u32 = GREEN;
/// 次要文字（在 COMMENT #6272A4 基础上提亮，12px 中文可读）
const MUTED_FG: u32 = 0x7A8AB8;

/// `#RRGGBB` → `Hsla`
fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

pub fn apply_dracula(cx: &mut App) {
    // 先切模式：它会加载该模式注册的主题（连同 radius/字体一起），
    // 所以颜色必须放在第二次 update 里改，否则会被加载覆盖。
    Theme::change(ThemeMode::Dark, None, cx);

    Theme::update(cx, |theme| {
        // 写进主题而不是只写在 RootView 上：对话框、下拉菜单、tooltip 挂在根节点之外，
        // 只有主题级字体才会被它们继承。
        theme.font_family = "Microsoft YaHei".into();

        // Windows 10 风格方角：三个圆角字段全部归零。
        // radius 归零会连带 radius_tokens()/radius_full()/radius_2xl() 等派生档位一起变方，
        // 一处设置即可覆盖按钮/输入框/列表/对话框/弹出层/滚动条等全部组件。
        theme.radius = px(0.);
        theme.radius_lg = px(0.);
        theme.window_radius = px(0.);

        let c = &mut theme.colors;

        // —— 基础 ——
        c.background = hex(BG);
        c.foreground = hex(FG);
        c.border = hex(CURRENT_LINE);
        c.window_border = hex(CURRENT_LINE);
        c.muted = hex(BG_LIGHT);
        c.muted_foreground = hex(MUTED_FG);
        c.accent = hex(CURRENT_LINE);
        c.accent_foreground = hex(FG);
        c.selection = hex(CURRENT_LINE);
        c.ring = hex(PURPLE);
        c.caret = hex(FG);
        c.input = hex(BG_LIGHT);
        c.popover = hex(BG_DARK);
        c.popover_foreground = hex(FG);
        c.title_bar = hex(BG_DARK);
        c.title_bar_border = hex(CURRENT_LINE);
        c.status_bar = hex(BG_DARK);
        c.status_bar_border = hex(CURRENT_LINE);
        c.accordion = hex(BG);
        c.group_box = hex(BG_DARK);
        c.group_box_foreground = hex(FG);
        c.skeleton = hex(BG_LIGHT);
        c.description_list_label = hex(BG_LIGHT);
        c.description_list_label_foreground = hex(FG);
        c.drag_border = hex(PURPLE);
        c.drop_target = hex(CURRENT_LINE);

        // —— 主色（紫）——
        c.primary = hex(PURPLE);
        c.primary_hover = hex(0xCDB0FA);
        c.primary_active = hex(0xA87BE8);
        c.primary_foreground = hex(BG);

        // —— 次色 ——
        c.secondary = hex(CURRENT_LINE);
        c.secondary_hover = hex(0x4E5167);
        c.secondary_active = hex(0x3B3E52);
        c.secondary_foreground = hex(FG);

        // —— 语义色 ——
        c.danger = hex(RED);
        c.danger_hover = hex(0xFF7373);
        c.danger_active = hex(0xE04545);
        c.danger_foreground = hex(BG);
        c.success = hex(GREEN);
        c.success_hover = hex(0x7AFB9A);
        c.success_active = hex(0x3FD966);
        c.success_foreground = hex(BG);
        c.warning = hex(ORANGE);
        c.warning_hover = hex(0xFFC88A);
        c.warning_active = hex(0xE8A25A);
        c.warning_foreground = hex(BG);
        c.info = hex(CYAN);
        c.info_hover = hex(0xA6EFFE);
        c.info_active = hex(0x74D4E8);
        c.info_foreground = hex(BG);
        c.link = hex(CYAN);
        c.link_hover = hex(0xA6EFFE);
        c.link_active = hex(0x74D4E8);

        // —— 按钮 ——
        c.button = hex(CURRENT_LINE);
        c.button_hover = hex(0x4E5167);
        c.button_active = hex(0x3B3E52);
        c.button_foreground = hex(FG);
        c.button_primary = hex(PURPLE);
        c.button_primary_hover = hex(0xCDB0FA);
        c.button_primary_active = hex(0xA87BE8);
        c.button_primary_foreground = hex(BG);
        c.button_secondary = hex(CURRENT_LINE);
        c.button_secondary_hover = hex(0x4E5167);
        c.button_secondary_active = hex(0x3B3E52);
        c.button_secondary_foreground = hex(FG);
        c.button_danger = hex(RED);
        c.button_danger_hover = hex(0xFF7373);
        c.button_danger_active = hex(0xE04545);
        c.button_danger_foreground = hex(BG);
        c.button_success = hex(GREEN);
        c.button_success_hover = hex(0x7AFB9A);
        c.button_success_active = hex(0x3FD966);
        c.button_success_foreground = hex(BG);
        c.button_warning = hex(ORANGE);
        c.button_warning_hover = hex(0xFFC88A);
        c.button_warning_active = hex(0xE8A25A);
        c.button_warning_foreground = hex(BG);
        c.button_info = hex(CYAN);
        c.button_info_hover = hex(0xA6EFFE);
        c.button_info_active = hex(0x74D4E8);
        c.button_info_foreground = hex(BG);

        // —— 列表 / 表格 ——
        c.list = hex(BG);
        c.list_even = hex(0x2C2E3B);
        c.list_head = hex(BG_LIGHT);
        c.list_hover = hex(CURRENT_LINE);
        c.list_active = hex(CURRENT_LINE);
        c.list_active_border = hex(PURPLE);
        c.list_highlight_foreground = hex(FG);
        c.table = hex(BG);
        c.table_even = hex(0x2C2E3B);
        c.table_head = hex(BG_LIGHT);
        c.table_head_foreground = hex(FG);
        c.table_foot = hex(BG_LIGHT);
        c.table_foot_foreground = hex(FG);
        c.table_hover = hex(CURRENT_LINE);
        c.table_active = hex(CURRENT_LINE);
        c.table_active_border = hex(PURPLE);
        c.table_row_border = hex(CURRENT_LINE);

        // —— 侧边栏 ——
        c.sidebar = hex(BG_DARK);
        c.sidebar_foreground = hex(FG);
        c.sidebar_border = hex(CURRENT_LINE);
        c.sidebar_accent = hex(CURRENT_LINE);
        c.sidebar_accent_foreground = hex(FG);
        c.sidebar_primary = hex(PURPLE);
        c.sidebar_primary_foreground = hex(BG);

        // —— 标签页 / 开关 / 滑块 / 进度 ——
        c.tab = hex(BG);
        c.tab_foreground = hex(FG);
        c.tab_active = hex(BG_LIGHT);
        c.tab_active_foreground = hex(FG);
        c.tab_bar = hex(BG_DARK);
        c.tab_bar_segmented = hex(BG_LIGHT);
        c.switch = hex(CURRENT_LINE);
        c.switch_thumb = hex(FG);
        c.slider_bar = hex(CURRENT_LINE);
        c.slider_thumb = hex(PURPLE);
        c.progress_bar = hex(PURPLE);

        // —— 滚动条 ——
        c.scrollbar = hex(BG);
        c.scrollbar_thumb = hex(CURRENT_LINE);
        c.scrollbar_thumb_hover = hex(COMMENT);

        // —— 图表与调色板 ——
        c.chart_bullish = hex(GREEN);
        c.chart_bearish = hex(RED);
        c.chart_grid = hex(CURRENT_LINE);
        c.red = hex(RED);
        c.red_light = hex(0xFF8A8A);
        c.green = hex(GREEN);
        c.green_light = hex(0x8DFCA8);
        c.blue = hex(CYAN);
        c.blue_light = hex(0xB4F0FE);
        c.yellow = hex(YELLOW);
        c.yellow_light = hex(0xF6FCB4);
        c.magenta = hex(PINK);
        c.magenta_light = hex(0xFF9DD6);
        c.cyan = hex(CYAN);
        c.cyan_light = hex(0xB4F0FE);
    });
}
