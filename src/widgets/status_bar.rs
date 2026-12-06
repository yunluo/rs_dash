//! 底部状态栏：连接状态、broker、客户端、软件 ID 清单、主题发现、常用命令、截图，
//! 右侧是时长/速率/订阅/消息/发送等统计。
//!
//! 布局照搬原 gpui 版本：左侧 LED + 状态 + 服务器 + 客户端，中间一排下拉按钮，
//! 右侧统计读数（标签灰、数值亮且等宽）。

use crate::discovery::AgentInfo;
use crate::state::{AppState, ConnState, DraftFill};
use crate::version::APP_VERSION;
use cpui::{Color, Style, Ui};

/// 群组内设备数超过该阈值时，显示名去掉「群组_」前缀（对齐 mqtt_dash）
const SIMPLIFY_THRESHOLD: usize = 100;

/// 状态栏自身的 UI 状态（当前只有主题切换后的提示）。
#[derive(Default)]
pub struct StatusBarView;

impl StatusBarView {
    pub fn new() -> Self {
        Self
    }

    /// 状态点颜色：取主题语义色（成功/警告/危险），与按钮、日志方向色同一体系。
    fn dot_color(conn: ConnState, t: &cpui::Theme) -> Color {
        match conn {
            ConnState::Connected => t.success,
            ConnState::Connecting => t.warning,
            ConnState::Disconnected => t.danger,
        }
    }

    fn status_text(conn: ConnState) -> &'static str {
        match conn {
            ConnState::Connected => "已连接",
            ConnState::Connecting => "连接中",
            ConnState::Disconnected => "未连接",
        }
    }
}

/// 统计项：标签灰、数值亮且等宽（仪器面板式读数）
fn stat(ui: &mut Ui<'_>, label: &'static str, value: String, muted: Color) {
    ui.row().gap(4).items_center().children(|ui| {
        ui.text(label).text_color(muted);
        ui.text(value).mono();
    });
}

pub fn render(
    view: &mut StatusBarView,
    state: &mut AppState,
    dialogs: &mut crate::widgets::dialogs::DialogsView,
    ui: &mut Ui<'_>,
) {
    let _ = view;
    let t = ui.theme();
    let conn = state.conn;
    let dot_color = StatusBarView::dot_color(conn, &t);
    let muted = t.muted_foreground;
    let border = t.border;
    let surface = t.surface;

    // 断开后不再显示旧 broker（只保留语义占位）
    let host_port = if conn == ConnState::Disconnected || state.host.is_empty() {
        "未连接".to_string()
    } else {
        format!("{}:{}", state.host, state.port)
    };
    let client = if state.client_id.is_empty() {
        "-".to_string()
    } else {
        state.client_id.clone()
    };
    let duration = state
        .started_at
        .map(|t0| {
            let secs = t0.elapsed().as_secs();
            format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
        })
        .unwrap_or_else(|| "--".to_string());
    let (rate, subs, recv, sent) = (
        state.rate_per_sec(),
        state.stats_subs,
        state.stats_recv,
        state.stats_sent,
    );
    let discovery_count = state.discovery.total();
    let fav_count = state.commands.iter().filter(|c| c.favorite).count();
    let screen_tooltip = state
        .screen_url
        .clone()
        .unwrap_or_else(|| "截图链接（发送 cmd:screen 后自动更新）".to_string());
    let software_total: usize = state.software_ids.values().map(|v| v.len()).sum();

    ui.column().w_fill().children(|ui| {
        // 上边框：原版是 border_t_1，这里用一条分隔线
        ui.container(cpui::Style::row().w_fill().h(1.0).bg(border));
        ui.row()
        .w_fill()
        .h(27.0)
        .px(8.0)
        .items_center()
        .gap(12.0)
        .text_size(12.0)
        .bg(surface)
        .children(|ui| {
            // LED + 状态文字 + 服务器 + 客户端（连接信息等宽）
            ui.container(Style::row().size(8.0, 8.0).rounded(4.0).bg(dot_color));
            ui.text(StatusBarView::status_text(conn)).text_color(dot_color);
            ui.text(host_port).mono();
            ui.text("客户端:").text_color(muted);
            ui.text(client).mono();

            // 软件 ID 清单（FTP 每小时拉取）：厂别子菜单 → 点击复制软件 ID
            let software_btn = ui.button(if software_total == 0 {
                "软件ID".to_string()
            } else {
                format!("软件ID({software_total})")
            })
            .ghost()
            .small()
            .response();
            ui.tooltip(&software_btn, "点击查看软件ID列表");
            let tree = state.software_ids.clone();
            ui.dropdown_menu(&software_btn).children(|ui| {
                if tree.is_empty() {
                    ui.menu_item("（无数据）");
                    return;
                }
                for (factory, ids) in tree {
                    ui.submenu(factory).children(|ui| {
                        for id in ids {
                            if ui.menu_item(id.clone()).clicked() {
                                ui.copy_text(id.clone());
                            }
                        }
                    });
                }
            });

            // 主题发现：厂别 → 群组 → 设备；点击复制完整主题并填入发布栏
            let disc_btn = ui.button(if discovery_count == 0 {
                "主题".to_string()
            } else {
                format!("主题({discovery_count})")
            })
            .ghost()
            .small()
            .response();
            ui.tooltip(&disc_btn, "点击查看发现的在线Agent（可搜索 IP / 设备名）");
            let disc_tree = {
                let mut tree: Vec<(String, Vec<(String, Vec<AgentInfo>)>)> = Vec::new();
                for (factory, groups) in state.discovery.tree() {
                    tree.push((
                        factory.clone(),
                        groups
                            .iter()
                            .map(|(group, devices)| (group.clone(), devices.clone()))
                            .collect(),
                    ));
                }
                tree
            };
            ui.dropdown_menu(&disc_btn).children(|ui| {
                // 首项「搜索主题…」：无数据时置灰（对齐 mqtt_dash 的 setEnabled(total > 0)）
                if ui
                    .menu_item("搜索主题…")
                    .disabled(disc_tree.is_empty())
                    .clicked()
                {
                    ui.open_dialog("topic_search");
                }
                ui.menu_separator();
                if disc_tree.is_empty() {
                    ui.menu_item("（无数据）").disabled(true);
                    return;
                }
                for (factory, groups) in &disc_tree {
                    let factory_label = factory.clone();
                    ui.submenu(factory_label).children(|ui| {
                        for (group, devices) in groups {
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
                                        if let Some(rest) = label.strip_prefix(&name_prefix) {
                                            if !rest.is_empty() {
                                                label = rest.to_string();
                                            }
                                        }
                                    }
                                    (label, d.clone())
                                })
                                .collect();
                            items.sort_by(|a, b| a.0.cmp(&b.0));
                            ui.submenu(group_label.clone()).children(|ui| {
                                for (label, d) in &items {
                                    let badge = format!("[{}]", d.app.label());
                                    let topic = d.topic.clone();
                                    if ui.menu_item(format!("{badge} {label}")).clicked() {
                                        // 复制完整主题 + 填充发布栏主题
                                        ui.copy_text(topic.clone());
                                        state.draft = Some(DraftFill {
                                            topic: Some(topic.clone()),
                                            payload: String::new(),
                                        });
                                    }
                                }
                            });
                        }
                    });
                }
            });

            // 常用命令
            let fav_btn = ui.button(format!("常用({fav_count})")).ghost().small().response();
            ui.tooltip(&fav_btn, "点击查看常用命令");
            let favs: Vec<(usize, String)> = state
                .commands
                .iter()
                .enumerate()
                .filter(|(_, c)| c.favorite)
                .map(|(i, c)| (i, c.name.clone()))
                .collect();
            ui.dropdown_menu(&fav_btn).children(|ui| {
                if favs.is_empty() {
                    ui.menu_item("（无收藏）");
                    return;
                }
                for (i, name) in favs {
                    if ui.menu_item(name).clicked() {
                        crate::widgets::dialogs::activate_command(state, dialogs, i, ui);
                    }
                }
            });

            // 截图：tooltip=最近截图 URL，点击用系统默认程序打开（对齐 mqtt_dash btn_screen）
            let screen_btn = ui.button("截图").ghost().small().response();
            ui.tooltip(&screen_btn, screen_tooltip);
            if screen_btn.clicked() {
                match state.screen_url.clone() {
                    Some(url) => crate::win32::open_url(&url),
                    None => {
                        ui.alert_dialog("screen_none", "截图")
                            .description("暂无截图链接——向独立机台发送 cmd:screen 后自动更新")
                            .confirm("知道了");
                    }
                }
            }

            // 右侧统计：标签灰 / 数值亮且等宽
            ui.spacer();
            stat(ui, "时长:", duration, muted);
            stat(ui, "速率:", format!("{rate:.1}/s"), muted);
            stat(ui, "订阅:", subs.to_string(), muted);
            stat(ui, "消息:", recv.to_string(), muted);
            stat(ui, "发送:", sent.to_string(), muted);
            ui.text(format!("v{APP_VERSION}")).text_color(muted);
        });
    });
}

