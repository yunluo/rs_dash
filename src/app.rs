use crate::bridge::MqttHandle;
use crate::state::{AppState, ConnState};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _, TitleBar};
use gpui_kit::*;

pub struct RootView {
    pub state: gpui::Entity<AppState>,
    pub mqtt: MqttHandle,
    pub status: gpui::Entity<crate::widgets::status_bar::StatusBarView>,
    pub log: gpui::Entity<crate::widgets::message_log::MessageLogView>,
    pub panel: gpui::Entity<crate::widgets::command_panel::CommandPanelView>,
    pub pubbar: gpui::Entity<crate::widgets::publish_bar::PublishBarView>,
}

impl Render for RootView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.clone();
        let log = self.log.clone();
        let panel = self.panel.clone();

        v_flex()
            .size_full()
            .font_family("Microsoft YaHei")
            // 自绘标题栏：Windows 的最小化/最大化/关闭由 TitleBar 绘制并交给平台命中测试，
            // 拖动与双击最大化也由它处理；「全屏」是应用自己的按钮（F11 同效）。
            .child(
                TitleBar::new()
                    .child(h_flex().items_center().child(Label::new("MQTT智能化客户端")))
                    .child(
                        Button::new("title-fullscreen")
                            .ghost()
                            .xsmall()
                            .label("全屏")
                            .on_click(|_, window, _| window.toggle_fullscreen()),
                    ),
            )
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
                            .child(panel),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(div().flex_1().min_h_0().child(log))
                            .child(self.pubbar.clone()),
                    ),
            )
            .child(status)
    }
}

impl RootView {
    fn render_menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let conn_state = self.state.clone();
        let conn_mqtt = self.mqtt.clone();
        let sub_state = self.state.clone();
        let sub_mqtt = self.mqtt.clone();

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
                    .dropdown_menu(move |menu, _, _| {
                        let s_conn = conn_state.clone();
                        let m_conn = conn_mqtt.clone();
                        let s_disc = conn_state.clone();
                        let m_disc = conn_mqtt.clone();
                        let s_sub = sub_state.clone();
                        let m_sub = sub_mqtt.clone();
                        menu.item(PopupMenuItem::new("MQTT连接").on_click(
                            move |_, window, cx| {
                                crate::widgets::dialogs::open_connect_dialog(
                                    window,
                                    cx,
                                    s_conn.clone(),
                                    m_conn.clone(),
                                );
                            },
                        ))
                        .item(PopupMenuItem::new("断开连接").on_click(move |_, _, cx| {
                            m_disc.disconnect();
                            s_disc.update(cx, |s, cx| {
                                s.conn = ConnState::Disconnected;
                                s.started_at = None;
                                s.discovery.clear();
                                cx.notify();
                            });
                        }))
                        .item(PopupMenuItem::new("订阅管理").on_click(
                            move |_, window, cx| {
                                crate::widgets::dialogs::open_subscribe_dialog(
                                    window,
                                    cx,
                                    s_sub.clone(),
                                    m_sub.clone(),
                                );
                            },
                        ))
                    }),
            )
            .child(
                Button::new("menu-tools")
                    .ghost()
                    .label("工具")
                    .dropdown_menu({
                        let mqtt = self.mqtt.clone();
                        move |menu, _, _| {
                            menu.item(PopupMenuItem::new("主题发现").on_click({
                                let mqtt = mqtt.clone();
                                move |_, _, _| mqtt.rediscover()
                            }))
                            .item(
                                PopupMenuItem::new("全屏显示")
                                    .on_click(|_, window, _| window.toggle_fullscreen()),
                            )
                        }
                    }),
            )
    }
}
