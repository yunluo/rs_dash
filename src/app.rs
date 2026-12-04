use crate::bridge::MqttHandle;
use crate::state::AppState;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::*;

pub struct RootView {
    pub state: gpui::Entity<AppState>,
    pub mqtt: MqttHandle,
    pub status: gpui::Entity<crate::widgets::status_bar::StatusBarView>,
}

impl Render for RootView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.clone();

        v_flex()
            .size_full()
            .font_family("Microsoft YaHei")
            .child(self.render_menu_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(px(280.))
                            .h_full()
                            .border_r_1()
                            .border_color(cx.theme().colors.border)
                            .child("命令面板（Task 12 实现）"),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().flex_1().min_h_0().child("消息日志（Task 11 实现）"))
                            .child(div().h(px(96.)).child("发布栏（Task 10 实现）")),
                    ),
            )
            .child(status)
    }
}

impl RootView {
    fn render_menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .w_full()
            .h(px(32.))
            .px_1()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().colors.border)
            .child(
                Button::new("menu-app")
                    .ghost()
                    .label("程式")
                    .dropdown_menu(|menu, _, _| {
                        menu.item(PopupMenuItem::new("关于软件").on_click(|_, window, cx| {
                            crate::widgets::dialogs::open_about_dialog(window, cx);
                        }))
                        .separator()
                        .item(PopupMenuItem::new("退出软件").on_click(|_, _, cx| {
                            cx.quit();
                        }))
                    }),
            )
            .child(
                Button::new("menu-conn")
                    .ghost()
                    .label("连接")
                    .dropdown_menu(|menu, _, _| {
                        menu.item(PopupMenuItem::new("MQTT连接").on_click(|_, window, cx| {
                            crate::widgets::dialogs::open_connect_dialog_stub(window, cx);
                        }))
                        .item(PopupMenuItem::new("断开连接").on_click(|_, _, _| {
                            // Task 8 接线
                        }))
                        .item(PopupMenuItem::new("订阅管理").on_click(|_, window, cx| {
                            crate::widgets::dialogs::open_subscribe_dialog_stub(window, cx);
                        }))
                    }),
            )
            .child(
                Button::new("menu-tools")
                    .ghost()
                    .label("工具")
                    .dropdown_menu(|menu, _, _| {
                        menu.item(PopupMenuItem::new("主题发现").on_click(|_, _, _| {
                            // Task 13 接线
                        }))
                    }),
            )
    }
}
