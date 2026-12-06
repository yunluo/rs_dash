use crate::bridge::MqttHandle;
use crate::state::{AppState, ConnState};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, TitleBar};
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
            // 拖动与双击最大化也由它处理。注意不要把普通按钮放进 TitleBar——
            // 整条 bar 是 WindowControlArea::Drag，点击会被平台当作拖动吞掉；
            // 全屏入口在 工具 → 全屏显示 与 F11。
            .child(
                TitleBar::new()
                    .child(h_flex().items_center().child(Label::new("MQTT智能化客户端"))),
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
        let theme_state = self.state.clone();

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
                    .dropdown_menu(move |menu, window, cx| {
                        let theme_state = theme_state.clone();
                        menu.item(PopupMenuItem::new("关于软件").on_click(|_, window, cx| {
                            crate::widgets::dialogs::open_about_dialog(window, cx);
                        }))                        .separator()
                        // 主题子菜单：点击即时切换（Theme::update 刷新全部窗口）并落盘
                        .submenu("主题", window, cx, move |m2, _window, cx| {
                            let current = theme_state.read(cx).current_theme.clone();
                            let mut m2 = m2;
                            for name in crate::theme::theme_names() {
                                let state_t = theme_state.clone();
                                let label = if name == current {
                                    format!("✓ {name}")
                                } else {
                                    name.to_string()
                                };
                                m2 = m2.item(
                                    PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                        let applied = crate::theme::apply_named(name, cx);
                                        state_t.update(cx, |s, cx| {
                                            s.current_theme = applied.to_string();
                                            cx.notify();
                                        });
                                        if let Err(e) = crate::store::save_theme_name(
                                            std::path::Path::new("db/theme.json"),
                                            applied,
                                        ) {
                                            log::warn!("保存主题选择失败: {e}");
                                        }
                                    }),
                                );
                            }
                            m2
                        })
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
                        let settings_state = self.state.clone();
                        let search_state = self.state.clone();
                        move |menu, _, _| {
                            menu.item(PopupMenuItem::new("主题发现").on_click({
                                let mqtt = mqtt.clone();
                                move |_, _, _| mqtt.rediscover()
                            }))
                            .item(
                                PopupMenuItem::new("搜索主题").on_click({
                                    let search_state = search_state.clone();
                                    move |_, window, cx| {
                                        crate::widgets::topic_search::
                                            open_topic_search_dialog(
                                                window, cx, search_state.clone(),
                                            );
                                    }
                                }),
                            )
                            .item(
                                PopupMenuItem::new("全屏显示")
                                    .on_click(|_, window, _| window.toggle_fullscreen()),
                            )
                            .separator()
                            .item(PopupMenuItem::new("设置").on_click({
                                let settings_state = settings_state.clone();
                                move |_, window, cx| {
                                    crate::widgets::dialogs::open_settings_dialog(
                                        window,
                                        cx,
                                        settings_state.clone(),
                                    );
                                }
                            }))
                        }
                    }),
            )
    }
}
