use crate::discovery::AgentInfo;
use crate::state::{AppState, ConnState, DraftFill};
use crate::version::APP_VERSION;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, ActiveTheme as _};
use gpui_kit::*;

/// 群组内设备数超过该阈值时，显示名去掉「群组_」前缀（对齐 mqtt_dash）
const SIMPLIFY_THRESHOLD: usize = 100;

pub struct StatusBarView {
    state: gpui::Entity<AppState>,
}

impl StatusBarView {
    pub fn new(state: gpui::Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }

    fn dot_color(conn: ConnState, cx: &App) -> gpui::Hsla {
        // 主题语义色（Dracula success/warning/danger），与按钮/日志方向色同一体系
        let c = &cx.theme().colors;
        match conn {
            ConnState::Connected => c.success,
            ConnState::Connecting => c.warning,
            ConnState::Disconnected => c.danger,
        }
    }

    fn status_text(conn: ConnState) -> &'static str {
        match conn {
            ConnState::Connected => "已连接",
            ConnState::Connecting => "连接中",
            ConnState::Disconnected => "未连接",
        }
    }

    /// 统计项：标签灰、数值亮且等宽（仪器面板式读数）
    fn stat(label: &'static str, value: String, muted: gpui::Hsla) -> impl IntoElement {
        h_flex()
            .gap_1()
            .child(Label::new(label).text_color(muted))
            .child(
                div()
                    .font_family("Consolas")
                    .child(Label::new(value)),
            )
    }
}

impl Render for StatusBarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let conn = s.conn;
        let dot_color = Self::dot_color(conn, cx);
        let muted = cx.theme().muted_foreground;
        // 断开后不再显示旧 broker（只保留语义占位）
        let host_port = if conn == ConnState::Disconnected || s.host.is_empty() {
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
            .unwrap_or_else(|| "--".to_string());
        let (rate, subs, recv, sent) = (s.rate_per_sec(), s.stats_subs, s.stats_recv, s.stats_sent);
        let discovery_count = s.discovery.total();
        let fav_count = s.commands.iter().filter(|c| c.favorite).count();
        let state_menu = self.state.clone();

        h_flex()
            .w_full()
            .h(px(28.))
            .px_2()
            .items_center()
            .gap_3()
            .text_size(px(12.))
            .border_t_1()
            .border_color(cx.theme().colors.border)
            // 左侧：LED + 状态文字 + 服务器 + 客户端（连接信息等宽）
            .child(div().size(px(8.)).rounded_full().bg(dot_color))
            .child(Label::new(Self::status_text(conn)).text_color(dot_color))
            .child(
                div()
                    .font_family("Consolas")
                    .child(Label::new(host_port)),
            )
            .child(Label::new("客户端:").text_color(muted))
            .child(
                div()
                    .font_family("Consolas")
                    .child(Label::new(client)),
            )
            .child(
                Button::new("btn-discovery")
                    .ghost()
                    .label(if discovery_count == 0 {
                        "主题".to_string()
                    } else {
                        format!("主题({discovery_count})")
                    })
                    .dropdown_menu({
                        let state = state_menu.clone();
                        move |menu, window, cx| {
                            /// 发现树快照：(厂别, [(群组, [设备])])
                            type DiscoveryTree = Vec<(String, Vec<(String, Vec<AgentInfo>)>)>;
                            // 菜单展开时按最新发现树重建（与 mqtt_dash aboutToShow 一致）
                            let tree: DiscoveryTree = {
                                let s = state.read(cx);
                                s.discovery
                                    .tree()
                                    .iter()
                                    .map(|(factory, groups)| {
                                        (
                                            factory.clone(),
                                            groups
                                                .iter()
                                                .map(|(group, devices)| {
                                                    (group.clone(), devices.clone())
                                                })
                                                .collect(),
                                        )
                                    })
                                    .collect()
                            };
                            if tree.is_empty() {
                                return menu.item(
                                    PopupMenuItem::new("（无数据）").on_click(|_, _, _| {}),
                                );
                            }
                            let mut menu = menu.accessibility_label("主题发现");
                            for (factory, groups) in tree {
                                let state = state.clone();
                                let factory_label = factory.clone();
                                menu = menu.submenu(
                                    factory_label,
                                    window,
                                    cx,
                                    move |m2, window, cx| {
                                    let mut m2 = m2;
                                    for (group, devices) in groups.clone() {
                                        // 群组显示名：去掉厂级与 py_agent 前缀（mqtt_dash 规则）
                                        let mut group_label = group.clone();
                                        let prefix = format!("{factory}/");
                                        if let Some(rest) = group_label.strip_prefix(&prefix) {
                                            group_label = rest.to_string();
                                        }
                                        if let Some(rest) = group_label.strip_prefix("py_agent/") {
                                            group_label = rest.to_string();
                                        }
                                        // 条目数超阈值时显示名去掉「群组_」前缀（仅显示简化）
                                        let simplify = devices.len() > SIMPLIFY_THRESHOLD;
                                        let name_prefix = format!("{group_label}_");
                                        let mut items: Vec<(String, AgentInfo)> = devices
                                            .iter()
                                            .map(|d| {
                                                let mut label = d.device.clone();
                                                if simplify {
                                                    if let Some(rest) =
                                                        label.strip_prefix(&name_prefix)
                                                    {
                                                        if !rest.is_empty() {
                                                            label = rest.to_string();
                                                        }
                                                    }
                                                }
                                                (label, d.clone())
                                            })
                                            .collect();
                                        items.sort_by(|a, b| a.0.cmp(&b.0));

                                        let state = state.clone();
                                        m2 = m2.submenu(
                                            group_label,
                                            window,
                                            cx,
                                            move |m3, _, _| {
                                                let mut m3 = m3;
                                                for (label, d) in items.clone() {
                                                    let badge = format!("[{}]", d.app.label());
                                                    let topic = d.topic.clone();
                                                    let state = state.clone();
                                                    m3 = m3.item(
                                                        PopupMenuItem::new(format!(
                                                            "{badge} {label}"
                                                        ))
                                                        .on_click(move |_, _, cx| {
                                                            // 复制完整主题 + 填充发布栏主题
                                                            cx.write_to_clipboard(
                                                                ClipboardItem::new_string(
                                                                    topic.clone(),
                                                                ),
                                                            );
                                                            state.update(cx, |s, cx| {
                                                                s.draft = Some(DraftFill {
                                                                    topic: Some(topic.clone()),
                                                                    payload: String::new(),
                                                                });
                                                                cx.notify();
                                                            });
                                                        }),
                                                    );
                                                }
                                                m3
                                            },
                                        );
                                    }
                                    m2
                                    },
                                );
                            }
                            menu
                        }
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
            // 右侧统计：标签灰 / 数值亮且等宽
            .child(div().flex_1())
            .child(Self::stat("时长:", duration, muted))
            .child(Self::stat("速率:", format!("{rate:.1}/s"), muted))
            .child(Self::stat("订阅:", subs.to_string(), muted))
            .child(Self::stat("消息:", recv.to_string(), muted))
            .child(Self::stat("发送:", sent.to_string(), muted))
            .child(Label::new(format!("v{APP_VERSION}")).text_color(muted))
    }
}
