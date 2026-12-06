//! 各类对话框：设置、MQTT 连接、订阅管理、关于、命令参数、命令添加/编辑、命令管理。
//!
//! cpui 的对话框每帧重建内容，因此输入草稿统一放在 `DialogsView` 里；
//! 「打开」函数负责把草稿填成当前值再 `ui.open_dialog(key)`。

use crate::bridge::{gen_client_id, ConnParams, MqttHandle};
use crate::commands::{substitute, Command, ParamKind};
use crate::state::{AppState, ConnState, DraftFill};
use cpui::{Style, Ui};
use std::collections::HashMap;

// 连接缺省凭据（用户要求保持硬编码；服务器/端口/心跳已改为「工具 → 设置」录入，
// 存 db/settings.json，连接对话框从这里取默认值）
const DEFAULT_USER: &str = "52190675";
const DEFAULT_PASS: &str = "52190675.";

/// 对话框草稿。
#[derive(Default)]
pub struct DialogsView {
    // —— 设置 ——
    pub set_host: String,
    pub set_port: String,
    pub set_keepalive: String,
    pub set_screen: String,
    pub set_ftp_host: String,
    pub set_ftp_path: String,
    pub set_ftp_user: String,
    pub set_ftp_pass: String,
    pub set_s3_endpoint: String,
    pub set_s3_bucket: String,
    pub set_s3_prefix: String,
    pub set_s3_ak: String,
    pub set_s3_sk: String,
    /// 清单来源："ftp" | "s3"
    pub set_source: String,
    // —— 连接 ——
    pub conn_host: String,
    pub conn_port: String,
    pub conn_keepalive: String,
    pub conn_client_id: String,
    pub conn_username: String,
    pub conn_password: String,
    // —— 订阅 ——
    pub sub_topic: String,
    // —— 命令参数 ——
    pub param_index: Option<usize>,
    pub param_values: Vec<String>,
    // —— 命令添加/编辑 ——
    pub cmd_edit_index: Option<usize>,
    /// 待打开的对话框 key。点击处理器里只记下 key，下一帧在 render 顶部统一
    /// `ui.open_dialog`：在弹窗内容里直接 open_dialog，同一帧的点击状态会被
    /// 新弹窗的遮罩判定当成「点了遮罩」，弹窗开一帧就被关掉（管理→编辑就是这个现象）。
    pub pending_open: Option<&'static str>,
    pub cmd_name: String,
    pub cmd_topic: String,
    pub cmd_payload: String,
    pub cmd_params: String,
    pub cmd_favorite: bool,
}

/// 一行「标签 + 输入框」，返回输入框的结果（回车提交等）。
fn field(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    placeholder: &str,
    masked: bool,
) -> cpui::Response {
    // 行必须占满：否则输入框的 w_fill 在自适应宽度的行里会塌成 0 宽。
    ui.row().w_fill().gap(8.0).items_center().children(|ui| {
        ui.text(label).w(88.0);
        let input = ui.text_input(value).small().w_fill();
        let input = if masked { input.password() } else { input };
        input.placeholder(placeholder).response()
    })
}

/// 保存订阅配置（启动时自动订阅 # / 发布后自动订阅 result）。
fn save_subscribe_config(s: &AppState) {
    let cfg = crate::store::SubscribeConfig {
        subscribe_all: s.subscribe_all,
        subscribe_result: s.subscribe_result,
    };
    if let Err(e) = cfg.save(std::path::Path::new("db/subscribe_config.json")) {
        log::warn!("保存订阅配置失败: {e}");
    }
}

// ============================================
// 打开
// ============================================

/// 设置对话框：录入原硬编码的地址类配置，存 db/settings.json。
pub fn open_settings(state: &AppState, view: &mut DialogsView) {
    let s = &state.settings;
    view.set_host = s.host.clone();
    view.set_port = s.port.to_string();
    view.set_keepalive = s.keepalive.to_string();
    view.set_screen = s.screen_base_url.clone();
    view.set_ftp_host = s.ftp_host.clone();
    view.set_ftp_path = s.ftp_base_path.clone();
    view.set_ftp_user = s.ftp_user.clone();
    view.set_ftp_pass = s.ftp_pass.clone();
    view.set_s3_endpoint = s.s3_endpoint.clone();
    view.set_s3_bucket = s.s3_bucket.clone();
    view.set_s3_prefix = s.s3_prefix.clone();
    view.set_s3_ak = s.s3_ak.clone();
    view.set_s3_sk = s.s3_sk.clone();
    // 旧 settings.json 无此字段（空值）时默认 FTP
    view.set_source = if s.ids_source == "s3" { "s3" } else { "ftp" }.to_string();
    view.pending_open = Some("settings");
}

/// MQTT 连接对话框（重复打开允许重新配置并重连）。
pub fn open_connect(state: &AppState, view: &mut DialogsView) {
    let (host, port, keepalive, client_id, user, pass) = match state.last_conn.as_ref() {
        Some(p) => (
            p.host.clone(),
            p.port.to_string(),
            p.keepalive.to_string(),
            p.client_id.clone(),
            p.username.clone().unwrap_or_default(),
            p.password.clone().unwrap_or_default(),
        ),
        // 无上次连接记录 → 用「工具 → 设置」里保存的缺省值
        None => (
            state.settings.host.clone(),
            state.settings.port.to_string(),
            state.settings.keepalive.to_string(),
            gen_client_id(),
            DEFAULT_USER.to_string(),
            DEFAULT_PASS.to_string(),
        ),
    };
    view.conn_host = host;
    view.conn_port = port;
    view.conn_keepalive = keepalive;
    view.conn_client_id = client_id;
    view.conn_username = user;
    view.conn_password = pass;
    view.pending_open = Some("connect");
}

/// 订阅管理对话框
pub fn open_subscribe(view: &mut DialogsView) {
    view.sub_topic.clear();
    view.pending_open = Some("subscribe");
}

/// 关于对话框（对齐 mqtt_dash AboutDialog 的信息结构）
pub fn open_about(view: &mut DialogsView) {
    view.pending_open = Some("about");
}

/// 参数设置对话框：确认后把 {param} 替换为输入值并填充发布栏
pub fn open_param(state: &AppState, view: &mut DialogsView, index: usize) {
    let Some(cmd) = state.commands.get(index) else {
        return;
    };
    view.param_index = Some(index);
    view.param_values = cmd
        .params
        .iter()
        .map(|p| match &p.kind {
            ParamKind::Combo { options } => options.first().cloned().unwrap_or_default(),
            ParamKind::String | ParamKind::Number => String::new(),
        })
        .collect();
    view.pending_open = Some("param");
}

/// 命令添加/编辑对话框；`edit: Some(index)` 为编辑
pub fn open_command_edit(state: &AppState, view: &mut DialogsView, edit: Option<usize>) {
    view.cmd_edit_index = edit;
    match edit.and_then(|i| state.commands.get(i)) {
        Some(c) => {
            view.cmd_name = c.name.clone();
            view.cmd_topic = c.topic.clone();
            view.cmd_payload = c.payload.clone();
            view.cmd_params = crate::commands::serialize_params(&c.params);
            view.cmd_favorite = c.favorite;
        }
        None => {
            view.cmd_name.clear();
            view.cmd_topic.clear();
            view.cmd_payload.clear();
            view.cmd_params.clear();
            view.cmd_favorite = false;
        }
    }
    view.pending_open = Some("command_edit");
}

/// 命令激活统一入口（面板双击、状态栏「常用」菜单共用）：
/// 无参命令直接填充发布栏草稿；带参命令弹参数对话框。
///
/// 只填 payload、**不动发布栏主题**：与 mqtt_dash `on_command_click` 一致。
pub fn activate_command(state: &mut AppState, view: &mut DialogsView, index: usize) {
    let Some(cmd) = state.commands.get(index).cloned() else {
        return;
    };
    if cmd.params.is_empty() {
        state.draft = Some(DraftFill {
            topic: None,
            payload: cmd.payload.clone(),
        });
        return;
    }
    open_param(state, view, index);
}

// ============================================
// 渲染
// ============================================

/// 声明全部对话框（内容仅在打开时构建）。
///
/// 声明顺序即叠放次序（后声明的在上层）：
/// 「管理命令」会打开「命令编辑」，所以管理在编辑之前声明。
pub fn render(view: &mut DialogsView, state: &mut AppState, mqtt: &mut MqttHandle, ui: &mut Ui<'_>) {
    // 上一帧记下的待打开对话框：在帧首统一打开（此刻点击状态已清空，
    // 不会被新弹窗的遮罩判定立即关闭）
    if let Some(key) = view.pending_open.take() {
        ui.open_dialog(key);
    }
    render_settings(view, state, ui);
    render_connect(view, state, mqtt, ui);
    render_subscribe(view, state, mqtt, ui);
    render_about(ui);
    render_command_manage(view, state, ui);
    render_param(view, state, ui);
    render_command_edit(view, state, ui);
}

/// 设置对话框
fn render_settings(view: &mut DialogsView, state: &mut AppState, ui: &mut Ui<'_>) {
    let mut save = false;
    ui.dialog("settings").title("设置").children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            field(ui, "服务器", &mut view.set_host, "127.0.0.1", false);
            field(ui, "端口", &mut view.set_port, "1883", false);
            field(ui, "心跳(秒)", &mut view.set_keepalive, "60", false);
            field(ui, "截图URL", &mut view.set_screen, "", false);
            ui.text("软件 ID 清单").text_size(12.0);
            // 来源切换：两个小按钮做 segmented toggle（选中态 primary）
            ui.row().gap(8.0).items_center().children(|ui| {
                ui.text("来源").w(88.0);
                for (label, value) in [("FTP", "ftp"), ("S3", "s3")] {
                    let b = ui.button(label).small();
                    let b = if view.set_source == value {
                        b.primary()
                    } else {
                        b.ghost()
                    };
                    if b.clicked() {
                        view.set_source = value.to_string();
                    }
                }
            });
            if view.set_source == "s3" {
                field(ui, "S3地址", &mut view.set_s3_endpoint, "如 http://10.0.0.1:9000", false);
                field(ui, "桶", &mut view.set_s3_bucket, "", false);
                field(ui, "S3路径", &mut view.set_s3_prefix, "如 pypi/log", false);
                field(ui, "AK", &mut view.set_s3_ak, "留空 = 匿名访问", false);
                field(ui, "SK", &mut view.set_s3_sk, "", true);
            } else {
                field(ui, "FTP地址", &mut view.set_ftp_host, "", false);
                field(ui, "FTP路径", &mut view.set_ftp_path, "", false);
                field(ui, "FTP用户", &mut view.set_ftp_user, "", false);
                field(ui, "FTP密码", &mut view.set_ftp_pass, "", true);
            }
            ui.row().w_fill().gap(8.0).justify_end().children(|ui| {
                if ui.button("取消").clicked() {
                    ui.close_dialog("settings");
                }
                if ui.button("保存").primary().clicked() {
                    save = true;
                }
            });
        });
    });
    if save && !save_settings(view, state) {
        // 校验不过：对话框保持打开
        return;
    }
    if save {
        ui.close_dialog("settings");
    }
}

/// 校验并保存设置；返回 false 表示校验未过（对话框保持打开）。
fn save_settings(view: &mut DialogsView, state: &mut AppState) -> bool {
    let host = view.set_host.trim().to_string();
    if host.is_empty() {
        return false;
    }
    let port = match view.set_port.trim().parse::<u16>() {
        Ok(p) if p > 0 => p,
        _ => return false, // 端口须为 1–65535
    };
    let keepalive = match view.set_keepalive.trim().parse::<u64>() {
        Ok(k) if k >= 10 => k,
        _ => return false, // 心跳至少 10 秒
    };
    // 校验跟随来源：当前来源的服务器字段必填
    if view.set_source == "s3" {
        if view.set_s3_endpoint.trim().is_empty() || view.set_s3_bucket.trim().is_empty() {
            return false;
        }
    } else if view.set_ftp_host.trim().is_empty() {
        return false;
    }
    let s = &mut state.settings;
    s.host = host;
    s.port = port;
    s.keepalive = keepalive;
    s.screen_base_url = view.set_screen.trim().to_string();
    s.ftp_host = view.set_ftp_host.trim().to_string();
    s.ftp_base_path = view.set_ftp_path.trim().to_string();
    s.ftp_user = view.set_ftp_user.trim().to_string();
    s.ftp_pass = view.set_ftp_pass.trim().to_string();
    s.ids_source = view.set_source.clone();
    s.s3_endpoint = view.set_s3_endpoint.trim().to_string();
    s.s3_bucket = view.set_s3_bucket.trim().to_string();
    s.s3_prefix = view.set_s3_prefix.trim().to_string();
    s.s3_ak = view.set_s3_ak.trim().to_string();
    s.s3_sk = view.set_s3_sk.trim().to_string();
    if let Err(e) = s.save(std::path::Path::new("db/settings.json")) {
        log::warn!("保存设置失败: {e}");
    }
    // 清单配置可能改了：让后台线程跳过剩余休眠、立即重拉
    crate::software::request_refetch();
    true
}

/// MQTT 连接对话框
fn render_connect(
    view: &mut DialogsView,
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    ui: &mut Ui<'_>,
) {
    let mut connect = false;
    ui.dialog("connect").title("MQTT 连接").children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            // 回车 = 连接（与原 gpui 版对话框的 on_ok 一致）
            let host_input = field(ui, "服务器", &mut view.conn_host, "127.0.0.1", false);
            if host_input.submitted() {
                connect = true;
            }
            field(ui, "端口", &mut view.conn_port, "1883", false);
            field(ui, "心跳(秒)", &mut view.conn_keepalive, "60", false);
            field(ui, "Client ID", &mut view.conn_client_id, "", false);
            field(ui, "用户名", &mut view.conn_username, "", false);
            field(ui, "密码", &mut view.conn_password, "", true);
            ui.row().w_fill().gap(8.0).justify_end().children(|ui| {
                if ui.button("取消").clicked() {
                    ui.close_dialog("connect");
                }
                if ui.button("连接").primary().clicked() {
                    connect = true;
                }
            });
        });
    });
    if connect {
        let host = view.conn_host.trim().to_string();
        if host.is_empty() {
            return; // 校验未过：对话框保持打开
        }
        let port = match view.conn_port.trim().parse::<u16>() {
            Ok(p) if p > 0 => p,
            _ => return,
        };
        let keepalive = match view.conn_keepalive.trim().parse::<u64>() {
            Ok(k) if k >= 10 => k,
            _ => return,
        };
        let params = ConnParams {
            host,
            port,
            keepalive,
            client_id: view.conn_client_id.trim().to_string(),
            username: Some(view.conn_username.trim().to_string()),
            password: Some(view.conn_password.clone()),
        };
        state.last_conn = Some(params.clone());
        mqtt.connect(params);
        ui.close_dialog("connect");
    }
}

/// 订阅管理对话框
fn render_subscribe(
    view: &mut DialogsView,
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    ui: &mut Ui<'_>,
) {
    let mut add = false;
    let mut subscribe_all = state.subscribe_all;
    let mut subscribe_result = state.subscribe_result;
    ui.dialog("subscribe").title("订阅管理").children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            ui.row().gap(8.0).items_center().children(|ui| {
                let input = ui
                    .text_input(&mut view.sub_topic)
                    .small()
                    .w_fill()
                    .placeholder("主题（支持 # 和 + 通配）");
                if input.changed() {
                    // 输入即留在草稿里，点「订阅」时才提交
                }
                if ui.button("订阅").primary().small().clicked() {
                    add = true;
                }
                if ui.button("订阅 #（全部）").small().clicked() {
                    mqtt.subscribe("#".to_string(), 0);
                    if !state.subscriptions.iter().any(|x| x == "#") {
                        state.subscriptions.push("#".to_string());
                        state.stats_subs = state.subscriptions.len() as u64;
                    }
                    state.subscribe_all = true;
                    save_subscribe_config(state);
                }
            });
            ui.row().gap(16.0).items_center().children(|ui| {
                if ui
                    .checkbox(&mut subscribe_all, "启动时自动订阅 #")
                    .changed()
                {
                    if subscribe_all {
                        mqtt.subscribe("#".to_string(), 0);
                    } else {
                        mqtt.unsubscribe("#".to_string());
                    }
                    state.subscribe_all = subscribe_all;
                    if subscribe_all {
                        if !state.subscriptions.iter().any(|x| x == "#") {
                            state.subscriptions.push("#".to_string());
                        }
                    } else {
                        state.subscriptions.retain(|x| x != "#");
                    }
                    state.stats_subs = state.subscriptions.len() as u64;
                    save_subscribe_config(state);
                }
                if ui
                    .checkbox(&mut subscribe_result, "发布后自动订阅 {topic}/result")
                    .changed()
                {
                    state.subscribe_result = subscribe_result;
                    save_subscribe_config(state);
                }
            });
            ui.separator();
            // 已订阅列表
            if state.subscriptions.is_empty() {
                ui.text("（暂无订阅）");
            } else {
                ui.container(Style::column().w_fill().max_h(280.0)).children(|ui| {
                    let subs = state.subscriptions.clone();
                    for topic in subs {
                        ui.row().w_fill().justify_between().items_center().children(|ui| {
                            ui.text(topic.clone());
                            if ui.button("取消订阅").ghost().small().clicked() {
                                mqtt.unsubscribe(topic.clone());
                                state.subscriptions.retain(|x| *x != topic);
                                // 手动退订也清掉自动订阅记录，避免 LRU 之后又退订一次
                                state.auto_result_subs.retain(|x| *x != topic);
                                state.stats_subs = state.subscriptions.len() as u64;
                            }
                        });
                    }
                });
            }
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button("关闭").clicked() {
                    ui.close_dialog("subscribe");
                }
            });
        });
    });
    if add {
        let t = view.sub_topic.trim().to_string();
        if !t.is_empty() {
            mqtt.subscribe(t.clone(), 0);
            if !state.subscriptions.contains(&t) {
                state.subscriptions.push(t.clone());
                state.stats_subs = state.subscriptions.len() as u64;
            }
            // 手动订阅优先于自动订阅：从 LRU 记录移除，
            // 之后自动订阅淘汰不会退订这条手动订阅
            state.auto_result_subs.retain(|x| *x != t);
            view.sub_topic.clear();
        }
    }
}

/// 关于对话框
fn render_about(ui: &mut Ui<'_>) {
    ui.dialog("about").title("关于软件").children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            ui.text("MQTT 智能化客户端");
            ui.text(format!("版本 {}", crate::version::APP_VERSION)).muted();
            ui.text("基于 cpui 的原生桌面客户端").muted();
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button("关闭").clicked() {
                    ui.close_dialog("about");
                }
            });
        });
    });
}

/// 参数设置对话框
fn render_param(view: &mut DialogsView, state: &mut AppState, ui: &mut Ui<'_>) {
    let Some(index) = view.param_index else {
        return;
    };
    let Some(cmd) = state.commands.get(index).cloned() else {
        return;
    };
    let mut insert = false;
    ui.dialog("param")
        .title(format!("参数设置: {}", cmd.name))
        .children(|ui| {
            ui.column().w_fill().gap(8.0).children(|ui| {
                let topic_hint = if cmd.topic.is_empty() {
                    "（使用发布栏当前主题）".to_string()
                } else {
                    cmd.topic.clone()
                };
                ui.text(format!("主题: {topic_hint}")).text_size(12.0);
                for (i, p) in cmd.params.iter().enumerate() {
                    let hint = match &p.kind {
                        ParamKind::Combo { options } => {
                            format!("{}（可选: {}）", p.name, options.join("/"))
                        }
                        ParamKind::Number => format!("{}（数字）", p.name),
                        ParamKind::String => p.name.clone(),
                    };
                    ui.text(hint).text_size(12.0);
                    if let Some(v) = view.param_values.get_mut(i) {
                        let input = ui.text_input(v).small().w_fill();
                        input.placeholder(&format!("请输入{}", p.name));
                    }
                }
                ui.row().w_fill().gap(8.0).justify_end().children(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close_dialog("param");
                    }
                    if ui.button("插入").primary().clicked() {
                        insert = true;
                    }
                });
            });
        });
    if insert {
        let mut vals: HashMap<String, String> = HashMap::new();
        let mut invalid = false;
        for (i, p) in cmd.params.iter().enumerate() {
            let v = view
                .param_values
                .get(i)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if v.is_empty() {
                invalid = true;
                break;
            }
            if matches!(p.kind, ParamKind::Number) && v.parse::<f64>().is_err() {
                invalid = true;
                break;
            }
            vals.insert(p.name.clone(), v);
        }
        // v1：空/非法参数保持对话框打开，等待修正
        if invalid {
            return;
        }
        let filled = substitute(&cmd.payload, &vals);
        // 防误删：受保护目录本身直接拒绝
        if crate::commands::is_blocked_delete(&filled) {
            let target = crate::commands::delete_file_target(&filled).unwrap_or_default();
            ui.close_dialog("param");
            ui.alert_dialog("blocked_delete", "禁止删除")
                .description(format!("目标路径在禁止清单内，无法删除:\n{target}"))
                .confirm("知道了");
            return;
        }
        // 同 activate_command：只填 payload，不覆盖发布栏主题
        state.draft = Some(DraftFill {
            topic: None,
            payload: filled,
        });
        ui.close_dialog("param");
    }
}

/// 命令添加/编辑对话框
fn render_command_edit(view: &mut DialogsView, state: &mut AppState, ui: &mut Ui<'_>) {
    let editing = view.cmd_edit_index.is_some();
    let mut save = false;
    ui.dialog("command_edit")
        .title(if editing { "编辑命令" } else { "添加命令" })
        .children(|ui| {
            ui.column().w_fill().gap(8.0).children(|ui| {
                field(ui, "名称", &mut view.cmd_name, "命令名称", false);
                field(
                    ui,
                    "主题",
                    &mut view.cmd_topic,
                    "主题（可选，留空使用发布栏当前主题）",
                    false,
                );
                ui.text("消息内容").text_size(12.0);
                ui.text_input(&mut view.cmd_payload)
                    .small()
                    .multiline(3)
                    .w_fill()
                    .placeholder("消息内容，用 {参数名} 标记占位符\n例: cmd:ping|{host}|{count}");
                ui.text("参数定义").text_size(12.0);
                ui.text_input(&mut view.cmd_params)
                    .small()
                    .multiline(3)
                    .w_fill()
                    .placeholder("每行一个参数：名称[:类型[:选项1|选项2]]\n类型 ∈ string/number/combo");
                ui.checkbox(&mut view.cmd_favorite, "设为常用命令（显示在底部状态栏）");
                ui.row().w_fill().gap(8.0).justify_end().children(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close_dialog("command_edit");
                    }
                    if ui.button("保存").primary().clicked() {
                        save = true;
                    }
                });
            });
        });
    if save {
        let cmd = Command {
            name: view.cmd_name.trim().to_string(),
            topic: view.cmd_topic.trim().to_string(),
            payload: view.cmd_payload.trim().to_string(),
            params: crate::commands::parse_params(&view.cmd_params),
            favorite: view.cmd_favorite,
        };
        if cmd.name.is_empty() || cmd.payload.is_empty() {
            return; // 校验不过：保持打开
        }
        match view.cmd_edit_index {
            Some(i) => state.set_command(i, cmd),
            None => state.add_command(cmd),
        }
        ui.close_dialog("command_edit");
    }
}

/// 命令管理对话框：编辑/上移/下移/收藏/删除
fn render_command_manage(view: &mut DialogsView, state: &mut AppState, ui: &mut Ui<'_>) {
    ui.dialog("command_manage").title("管理命令").children(|ui| {
        // 行操作按钮较宽，640 才放得下（cpui 按钮比 gpui 的 xsmall 宽）
        ui.column().w_fill().gap(8.0).children(|ui| {
            if state.commands.is_empty() {
                ui.text("暂无命令");
            } else {
                let rows: Vec<(usize, String, bool)> = state
                    .commands
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (i, c.name.clone(), c.favorite))
                    .collect();
                ui.list(rows.len()).row_height(30.0).h(360.0).show(|ui, row| {
                    let Some(&(i, ref name, favorite)) = rows.get(row) else {
                        return;
                    };
                    ui.row()
                        .w_fill()
                        .justify_between()
                        .items_center()
                        .gap(4.0)
                        .children(|ui| {
                            ui.row().gap(4.0).items_center().children(|ui| {
                                ui.text(if favorite { "★" } else { " " }).text_size(12.0);
                                ui.text(name.clone()).text_size(13.0);
                            });
                            ui.row().gap(4.0).children(|ui| {
                                if ui.button("编辑").ghost().small().clicked() {
                                    open_command_edit(state, view, Some(i));
                                }
                                if ui.button("↑").ghost().small().clicked() {
                                    state.move_command(i, -1);
                                }
                                if ui.button("↓").ghost().small().clicked() {
                                    state.move_command(i, 1);
                                }
                                if ui
                                    .button(if favorite { "取消收藏" } else { "收藏" })
                                    .ghost()
                                    .small()
                                    .clicked()
                                {
                                    state.toggle_favorite(i);
                                }
                                if ui.button("删除").ghost().small().clicked() {
                                    state.delete_command(i);
                                }
                            });
                        });
                });
            }
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button("关闭").clicked() {
                    ui.close_dialog("command_manage");
                }
            });
        });
    });
}

/// 连接状态文字（供状态栏复用）。
#[allow(dead_code)]
pub fn conn_text(conn: ConnState) -> &'static str {
    match conn {
        ConnState::Connected => "已连接",
        ConnState::Connecting => "连接中",
        ConnState::Disconnected => "未连接",
    }
}