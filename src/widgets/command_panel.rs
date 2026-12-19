//! 左侧「快捷命令」面板：命令列表（不含收藏，收藏在状态栏「常用」菜单）+ 添加/管理入口。
//!
//! 照搬原 gpui 版布局：标题行 → 虚拟列表（选中高亮、悬停底色、带参数的命令右侧带 ⚙）
//! → 空态提示 → 底部「添加」「管理」两个小按钮。

use crate::state::AppState;
use cpui::{IconName, Style, Ui};

#[derive(Default)]
pub struct CommandPanelView {
    /// 选中的命令（命令列表下标）
    pub selected: Option<usize>,
}

impl CommandPanelView {
    pub fn new() -> Self {
        Self::default()
    }
}

/// 拆出「名称 - 描述」两段，便于名称主色、描述次要色分层显示。
fn split_command_name(name: &str) -> (&str, &str) {
    match name.split_once(" - ") {
        Some((n, d)) => (n, d),
        None => (name, ""),
    }
}

pub fn render(
    view: &mut CommandPanelView,
    state: &mut AppState,
    dialogs: &mut crate::widgets::dialogs::DialogsView,
    header_h: f32,
    ui: &mut Ui<'_>,
) {
    let t = ui.theme();
    let muted = t.muted_foreground;
    let surface = t.surface;
    let hover_bg = surface.mix(t.foreground, 0.07);
    let sel_bg = t.selection;
    let sel_fg = t.foreground;
    let accent = t.accent;
    let border = t.border;

    // 可见命令行：只记命令下标（名称/描述在可见行回调里现拆，
    // 避免每帧克隆全部命令名与描述）
    let visible: Vec<usize> = state
        .commands
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.favorite) // 常用命令不在此展示，转到状态栏「常用」菜单
        .map(|(i, _)| i)
        .collect();

    let selected = view.selected;
    ui.column()
        .w_fill()
        .h_fill()
        .bg(surface)
        .children(|ui| {
            // 标题行：与右侧日志工具栏同高、同底色，底部分隔线与右侧连续对齐
            ui.row()
                .w_fill()
                .h(header_h)
                .px(8.0)
                .items_center()
                .bg(t.background)
                .children(|ui| {
                    ui.text("快捷命令")
                        .text_sm()
                        .font_medium()
                        .text_color(muted);
                });
            ui.container(Style::row().w_fill().h(1.0).bg(border));
            ui.list(visible.len())
                .row_height(26.0)
                .h_fill()
                .show(|ui, row| {
                    let Some(&master_ix) = visible.get(row) else {
                        return;
                    };
                    let Some(cmd) = state.commands.get(master_ix) else {
                        return;
                    };
                    let (name, desc) = split_command_name(&cmd.name);
                    let has_params = !cmd.params.is_empty();
                    let is_sel = selected == Some(master_ix);
                    let fg = if is_sel { sel_fg } else { t.foreground };
                    let desc_fg = if is_sel { sel_fg } else { muted };
                    let (_, resp) = ui
                        .row()
                        .w_fill()
                        .px(8.0)
                        .py(4.0)
                        .gap(6.0)
                        .items_center()
                        .when(is_sel, |r| r.bg(sel_bg))
                        // 悬停不能盖掉选中态：否则鼠标停在刚点的那一行上，
                        // 选中底色被悬停底色覆盖，看起来像没选中
                        .hover(move |s| if is_sel { s } else { s.bg(hover_bg) })
                        .children_with_response(|ui| {
                            // 选中标记条：方角、主色；未选中行留白占位保持文字左对齐
                            ui.container(
                                Style::row()
                                    .w(3.0)
                                    .h(16.0)
                                    .when(is_sel, |s| s.bg(accent)),
                            );
                            ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                                ui.text(name)
                                    .text_size(13.0)
                                    .text_color(fg)
                                    .truncate();
                                if !desc.is_empty() {
                                    ui.text(desc)
                                        .text_sm()
                                        .text_color(desc_fg)
                                        .truncate();
                                }
                            });
                            if has_params {
                                ui.text("⚙").text_size(10.0).text_color(muted);
                            }
                        });
                    if resp.clicked() {
                        view.selected = Some(master_ix);
                    }
                    if resp.double_clicked() {
                        crate::widgets::dialogs::activate_command(state, dialogs, master_ix);
                    }
                });
            if visible.is_empty() {
                ui.text("暂无命令").text_size(12.0).text_color(muted);
            }
            ui.container(Style::row().w_fill().h(1.0).bg(border));
            ui.row()
                .w_fill()
                .px(8.0)
                .py(4.0)
                .gap(8.0)
                .children(|ui| {
                    if ui
                        .button("添加")
                        .icon(IconName::Plus)
                        .outline()
                        .small()
                        .clicked()
                    {
                        // 走 pending_open（下一帧打开），不能在本帧直接 open_dialog：
                        // 同一帧的点击会被新弹窗遮罩判定为「点了遮罩」，弹窗一帧即关
                        crate::widgets::dialogs::open_command_edit(state, dialogs, None);
                    }
                    if ui
                        .button("管理")
                        .icon(IconName::Gear)
                        .outline()
                        .small()
                        .clicked()
                    {
                        dialogs.pending_open = Some("command_manage");
                    }
                });
        });
}

/// 面板样式：固定宽度 + 右边框（照搬原版 280px 侧栏）。
#[allow(dead_code)]
pub fn panel_style(t: &cpui::Theme) -> Style {
    Style::column().w(280.0).h_fill().bg(t.surface).border(1.0, t.border)
}
