use crate::bridge::MqttHandle;
use crate::state::{AppState, ConnState};
use crate::version::APP_VERSION;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, ActiveTheme as _};
use gpui_kit::*;

pub struct StatusBarView {
    state: gpui::Entity<AppState>,
    mqtt: MqttHandle,
}

impl StatusBarView {
    pub fn new(state: gpui::Entity<AppState>, mqtt: MqttHandle, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state, mqtt }
    }

    fn dot_color(conn: ConnState) -> gpui::Hsla {
        match conn {
            ConnState::Connected => gpui::green(),
            ConnState::Connecting => gpui::yellow(),
            ConnState::Disconnected => gpui::red(),
        }
    }
}

impl Render for StatusBarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let conn = s.conn;
        let host_port = if s.host.is_empty() {
            "未连接".to_string()
        } else {
            format!("{}:{}", s.host, s.port)
        };
        let client = if s.client_id.is_empty() {
            "-".to_string()
        } else {
            s.client_id.clone()
        };
        let duration = s
            .started_at
            .map(|t| {
                let secs = t.elapsed().as_secs();
                format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
            })
            .unwrap_or_else(|| "00:00:00".to_string());
        let (rate, subs, recv, sent) = (s.rate_per_sec(), s.stats_subs, s.stats_recv, s.stats_sent);
        let discovery_count = s.discovery.total();
        let fav_count = s.commands.iter().filter(|c| c.favorite).count();
        let state_menu = self.state.clone();
        let mqtt = self.mqtt.clone();

        h_flex()
            .w_full()
            .h(px(28.))
            .px_2()
            .items_center()
            .gap_3()
            .text_size(px(12.))
            .border_t_1()
            .border_color(cx.theme().colors.border)
            // 左侧：指示灯 + 服务器 + 客户端
            .child(div().size(px(8.)).rounded_full().bg(Self::dot_color(conn)))
            .child(Label::new(host_port))
            .child(Label::new(format!("客户端: {client}")))
            .child(
                Button::new("btn-discovery")
                    .ghost()
                    .label(format!("主题({discovery_count})"))
                    .dropdown_menu(move |menu, _, _| {
                        // Task 13 在此构建三级发现菜单；先放占位项
                        let _ = mqtt.clone();
                        menu.item(PopupMenuItem::new("（未发现设备）").on_click(|_, _, _| {}))
                    }),
            )
            .child(
                Button::new("btn-favorites")
                    .ghost()
                    .label(format!("常用({fav_count})"))
                    .dropdown_menu({
                        let state = state_menu.clone();
                        move |menu, _, cx| {
                            let items: Vec<(usize, String)> = state
                                .read(cx)
                                .commands
                                .iter()
                                .enumerate()
                                .filter(|(_, c)| c.favorite)
                                .map(|(i, c)| (i, c.name.clone()))
                                .collect();
                            if items.is_empty() {
                                return menu
                                    .item(PopupMenuItem::new("（无收藏）").on_click(|_, _, _| {}));
                            }
                            let mut menu = menu;
                            for (i, name) in items {
                                let state = state.clone();
                                menu = menu.item(PopupMenuItem::new(name).on_click(
                                    move |_, window, cx| {
                                        crate::widgets::dialogs::activate_command(
                                            window,
                                            cx,
                                            state.clone(),
                                            i,
                                        );
                                    },
                                ));
                            }
                            menu
                        }
                    }),
            )
            // 右侧统计
            .child(div().flex_1())
            .child(Label::new(format!("时长 {duration}")))
            .child(Label::new(format!("速率 {rate}/s")))
            .child(Label::new(format!("订阅 {subs}")))
            .child(Label::new(format!("消息 {recv}")))
            .child(Label::new(format!("发送 {sent}")))
            .child(Label::new(format!("v{APP_VERSION}")))
    }
}
