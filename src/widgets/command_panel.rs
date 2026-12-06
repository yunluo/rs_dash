use crate::commands::commands_signature;
use crate::state::AppState;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

pub struct CommandPanelView {
    state: gpui::Entity<AppState>,
    list: ListState,
    /// 命令集合签名，变化时 reset 列表
    last_sig: Option<u64>,
    /// 选中的命令（主列表索引）
    selected: Option<usize>,
}

impl CommandPanelView {
    pub fn new(state: gpui::Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            last_sig: None,
            selected: None,
        }
    }
}

impl Render for CommandPanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// 可见命令行：(主列表索引, 名称, 是否带参数)
        type VisibleCommands = Rc<Vec<(usize, String, bool)>>;
        let (visible, sig): (VisibleCommands, u64) = {
            let s = self.state.read(cx);
            let visible: Vec<(usize, String, bool)> = s
                .commands
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.favorite) // 常用命令不在此展示，转到状态栏「常用」菜单
                .map(|(i, c)| (i, c.name.clone(), !c.params.is_empty()))
                .collect();
            (Rc::new(visible), commands_signature(&s.commands))
        };

        if self.last_sig != Some(sig) {
            self.list.reset(visible.len());
            self.last_sig = Some(sig);
        }

        let selected = self.selected;
        let state = self.state.clone();
        let view = cx.entity();
        let hover_bg = cx.theme().secondary_hover;
        let sel_bg = cx.theme().accent;
        let muted = cx.theme().muted_foreground;

        v_flex()
            .size_full()
            .min_h_0()
            .child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .items_center()
                    .child(Label::new("快捷命令").id("cmd-panel-title").text_size(px(13.))),
            )
            .child(
                div().flex_1().min_h_0().child(
                    list(self.list.clone(), {
                        let visible = visible.clone();
                        let state = state.clone();
                        let view = view.clone();
                        move |ix, _, _| {
                            let Some((master_ix, name, has_params)) = visible.get(ix).cloned()
                            else {
                                return div().into_any_element();
                            };
                            let is_sel = selected == Some(master_ix);
                            div()
                                .id(("cmd-row", master_ix))
                                .w_full()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .when(is_sel, |d| d.bg(sel_bg))
                                .hover(move |st| st.bg(hover_bg))
                                .on_click({
                                    let state = state.clone();
                                    let view = view.clone();
                                    move |ev: &gpui::ClickEvent, window, cx| {
                                        let double = ev.click_count() >= 2;
                                        view.update(cx, |this, cx| {
                                            this.selected = Some(master_ix);
                                            cx.notify();
                                        });
                                        if double {
                                            crate::widgets::dialogs::activate_command(
                                                window,
                                                cx,
                                                state.clone(),
                                                master_ix,
                                            );
                                        }
                                    }
                                })
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Label::new(name)
                                                .id(format!("cmd-name-{master_ix}"))
                                                .text_size(px(13.)),
                                        )
                                        .when(has_params, |row| {
                                            row.child(
                                                Label::new("⚙")
                                                    .id(format!("cmd-gear-{master_ix}"))
                                                    .text_size(px(10.))
                                                    .text_color(muted),
                                            )
                                        }),
                                )
                                .into_any_element()
                        }
                    })
                    .size_full(),
                ),
            )
            .when(visible.is_empty(), |panel| {
                panel.child(
                    Label::new("暂无命令")
                        .id("cmd-empty")
                        .text_size(px(12.))
                        .text_color(muted),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .child(
                        Button::new("cmd-add")
                            .ghost()
                            .xsmall()
                            .label("+ 添加")
                            .on_click({
                                let state = state.clone();
                                move |_, window, cx| {
                                    crate::widgets::dialogs::open_command_edit_dialog(
                                        window,
                                        cx,
                                        state.clone(),
                                        None,
                                    );
                                }
                            }),
                    )
                    .child(
                        Button::new("cmd-manage")
                            .ghost()
                            .xsmall()
                            .label("⚙ 管理")
                            .on_click({
                                let state = state.clone();
                                move |_, window, cx| {
                                    crate::widgets::dialogs::open_command_manage_dialog(
                                        window,
                                        cx,
                                        state.clone(),
                                    );
                                }
                            }),
                    ),
            )
    }
}
