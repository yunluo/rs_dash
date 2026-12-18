pub mod command_panel;
pub mod dialogs;
pub mod message_log;
pub mod publish_bar;
pub mod status_bar;
pub mod topic_search;

use cpui::{Style, Ui};

/// 分段控件（segmented control）：一组互斥选项装在同一个边框容器里。
/// 返回本帧被点击的新值（未点击为 None）。
///
/// 选中态用浅底 `selection` + 正文色，而不是实心主色，避免同屏多块主色
/// 与「发布/保存」等真正的主操作争抢视觉焦点。
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui<'_>,
    current: T,
    items: &[(&str, T)],
) -> Option<T> {
    let t = ui.theme();
    let border = t.border;
    let sel_bg = t.selection;
    let fg = t.foreground;
    let muted = t.muted_foreground;
    let hover_bg = t.muted;
    let mut picked = None;
    ui.row()
        .items_center()
        .border(1.0, border)
        .children(|ui| {
            for (i, (label, value)) in items.iter().enumerate() {
                if i > 0 {
                    ui.container(Style::row().w(1.0).h(14.0).bg(border));
                }
                let selected = *value == current;
                let (_, resp) = ui
                    .row()
                    .h(22.0)
                    .px(6.0)
                    .items_center()
                    .when(selected, |s| s.bg(sel_bg))
                    .hover(move |s| if selected { s } else { s.bg(hover_bg) })
                    .children_with_response(|ui| {
                        ui.text(*label)
                            .text_sm()
                            .text_color(if selected { fg } else { muted });
                    });
                if resp.clicked() {
                    picked = Some(*value);
                }
            }
        });
    picked
}

/// 工具栏里的 1px 竖分隔线。
pub fn vdivider(ui: &mut Ui<'_>) {
    let border = ui.theme().border;
    ui.container(Style::row().w(1.0).h(16.0).bg(border));
}
