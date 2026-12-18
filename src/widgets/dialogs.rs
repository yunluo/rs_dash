//! 各类对话框：设置、MQTT 连接、订阅管理、关于、命令参数、命令添加/编辑、命令管理。
//!
//! cpui 的对话框每帧重建内容，因此输入草稿统一放在 `DialogsView` 里；
//! 「打开」函数负责把草稿填成当前值再 `ui.open_dialog(key)`。

use crate::bridge::{gen_client_id, ConnParams, MqttHandle};
use crate::commands::{substitute, Command, ParamKind};
use crate::state::{AppState, ConnState, DraftFill};
use cpui::{FileDialogOutcome, IconName, Style, Tone, Ui};
use std::collections::HashMap;

// 连接缺省凭据（用户要求保持硬编码；服务器/端口/心跳已改为「工具 → 设置」录入，
// 存 db/settings.json，连接对话框从这里取默认值）
const DEFAULT_USER: &str = "52190675";
const DEFAULT_PASS: &str = "52190675.";

/// 导出结果提示（成功/失败由单按钮对话框展示）
#[derive(Clone, Debug)]
pub struct ExportNotice {
    pub ok: bool,
    pub text: String,
}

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
    pub sub_blacklist_input: String,
    // —— 导出数据 ——
    /// 导出格式："json"（默认）| "csv"
    pub export_format: String,
    /// 已弹出系统保存对话框、等待返回的格式
    pub export_pending: Option<String>,
    /// 上次导出的结果提示
    pub export_notice: Option<ExportNotice>,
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
    // —— 确认 / 提示弹窗状态 ——
    /// 待确认删除的命令下标（AlertDialog "delete_command"）
    pub confirm_delete: Option<usize>,
    /// 被拦截的删除目标（AlertDialog "blocked_delete"）
    pub blocked_delete: Option<String>,
    /// 发布/重发被拦截或校验失败的提示（dialog "publish_failed"：标题, 文案）
    pub publish_notice: Option<(String, String)>,
    // —— 关于 ——
    /// 本次打开期间是否已点击「复制诊断信息」
    pub about_copied: bool,
}

/// 一行「标签 + 输入框」，返回输入框的结果（回车提交等）。
fn field(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    placeholder: &str,
    masked: bool,
) -> cpui::Response {
    let t = ui.theme();
    let muted = t.muted_foreground;
    // 行必须占满：否则输入框的 w_fill 在自适应宽度的行里会塌成 0 宽。
    ui.row().w_fill().gap(8.0).items_center().children(|ui| {
        ui.text(label).w(88.0).text_color(muted);
        let input = ui.text_input(value).small().w_fill();
        let input = if masked { input.password() } else { input };
        input.placeholder(placeholder).response()
    })
}

/// 保存订阅配置（启动时自动订阅 # / 发布后自动订阅 result / 主题黑名单）。
pub(crate) fn save_subscribe_config(s: &AppState) {
    let cfg = crate::store::SubscribeConfig {
        subscribe_all: s.subscribe_all,
        subscribe_result: s.subscribe_result,
        topic_blacklist: s.topic_blacklist.clone(),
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
    view.sub_blacklist_input.clear();
    view.pending_open = Some("subscribe");
}

/// 关于对话框（对齐 mqtt_dash AboutDialog 的信息结构，并补充运行信息与诊断复制）
pub fn open_about(view: &mut DialogsView) {
    view.about_copied = false;
    view.pending_open = Some("about");
}

/// 导出数据对话框（格式选择 → 系统保存对话框 → 结果提示）
pub fn open_export(view: &mut DialogsView) {
    view.pending_open = Some("export");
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
    // 系统保存对话框是非阻塞的，关闭后选中的路径在后续帧通过 Input 送回
    poll_export_file_dialog(view, state, ui);
    render_settings(view, state, ui);
    render_connect(view, state, mqtt, ui);
    render_subscribe(view, state, mqtt, ui);
    render_export(view, state, ui);
    render_about(view, state, ui);
    render_command_manage(view, state, ui);
    render_param(view, state, ui);
    render_command_edit(view, state, ui);

    // 提示/确认弹窗：每帧声明（cpui 只保留每帧声明过的 dialog），
    // 放在最后声明，保证叠在管理命令等对话框之上。
    // 单按钮提示用普通 dialog 自绘（cpui AlertDialog 固定渲染两个按钮，
    // 不指定 cancel 时还会显示英文 "Cancel"）。
    let _ = ui.dialog("screen_none").title("截图").children(|ui| {
        ui.column().w_fill().gap(12.0).children(|ui| {
            ui.text("暂无截图链接 —— 向独立机台发送 cmd:screen 后自动更新")
                .muted();
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button("知道了").primary().clicked() {
                    ui.close_dialog("screen_none");
                }
            });
        });
    });
    // 导出结果提示（成功/失败共用单按钮对话框）
    if let Some(notice) = view.export_notice.clone() {
        let title = if notice.ok { "导出成功" } else { "导出失败" };
        let closed = ui.dialog("export_result").title(title).children(|ui| {
            let mut close = false;
            ui.column().w_fill().gap(12.0).children(|ui| {
                ui.text(notice.text.clone()).muted();
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button("知道了").primary().clicked() {
                        ui.close_dialog("export_result");
                        close = true;
                    }
                });
            });
            close
        });
        if closed == Some(true) || !ui.is_dialog_open("export_result") {
            view.export_notice = None;
        }
    }
    // 发布/重发校验或拦截提示（单按钮；标题与文案随原因变化）
    if let Some((title, text)) = view.publish_notice.clone() {
        let closed = ui
            .dialog("publish_failed")
            .title(title)
            .children(|ui| {
                let mut close = false;
                ui.column().w_fill().gap(12.0).children(|ui| {
                    ui.text(text.clone()).muted();
                    ui.row().w_fill().justify_end().children(|ui| {
                        if ui.button("知道了").primary().clicked() {
                            ui.close_dialog("publish_failed");
                            close = true;
                        }
                    });
                });
                close
            });
        if closed == Some(true) || !ui.is_dialog_open("publish_failed") {
            view.publish_notice = None;
        }
    }
    if let Some(target) = view.blocked_delete.clone() {
        let closed = ui
            .dialog("blocked_delete")
            .title("禁止删除")
            .children(|ui| {
                let mut close = false;
                ui.column().w_fill().gap(12.0).children(|ui| {
                    ui.text(format!("目标路径在禁止清单内，无法删除：\n{target}"))
                        .muted();
                    ui.row().w_fill().justify_end().children(|ui| {
                        if ui.button("知道了").primary().clicked() {
                            ui.close_dialog("blocked_delete");
                            close = true;
                        }
                    });
                });
                close
            });
        if closed == Some(true) || !ui.is_dialog_open("blocked_delete") {
            view.blocked_delete = None;
        }
    }
    if let Some(i) = view.confirm_delete {
        let name = state
            .commands
            .get(i)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let confirmed = ui
            .alert_dialog("delete_command", "删除命令")
            .description(format!("确定要删除「{name}」吗？此操作不可撤销。"))
            .confirm("删除")
            .cancel("取消")
            .danger()
            .confirmed();
        if confirmed {
            state.delete_command(i);
            view.confirm_delete = None;
        } else if !ui.is_dialog_open("delete_command") {
            view.confirm_delete = None;
        }
    }
}

/// 设置对话框
fn render_settings(view: &mut DialogsView, state: &mut AppState, ui: &mut Ui<'_>) {
    let mut save = false;
    ui.dialog("settings").title("设置").children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            field(ui, "服务器", &mut view.set_host, "127.0.0.1", false);
            field(ui, "端口", &mut view.set_port, "1883", false);
            field(ui, "心跳（秒）", &mut view.set_keepalive, "60", false);
            field(ui, "截图 URL", &mut view.set_screen, "", false);
            ui.separator();
            ui.text("软件 ID 清单")
                .text_size(12.0)
                .font_medium()
                .muted();
            // 来源切换：分段控件（浅底选中，不与「保存」争抢主色）
            ui.row().gap(8.0).items_center().children(|ui| {
                let t = ui.theme();
                ui.text("来源").w(88.0).text_color(t.muted_foreground);
                let current = if view.set_source == "s3" { "s3" } else { "ftp" };
                if let Some(v) =
                    crate::widgets::segmented(ui, current, &[("FTP", "ftp"), ("S3", "s3")])
                {
                    view.set_source = v.to_string();
                }
            });
            if view.set_source == "s3" {
                field(ui, "S3 地址", &mut view.set_s3_endpoint, "如 http://10.0.0.1:9000", false);
                field(ui, "桶", &mut view.set_s3_bucket, "", false);
                field(ui, "S3 路径", &mut view.set_s3_prefix, "如 pypi/log", false);
                field(ui, "AK", &mut view.set_s3_ak, "留空 = 匿名访问", false);
                field(ui, "SK", &mut view.set_s3_sk, "", true);
            } else {
                field(ui, "FTP 地址", &mut view.set_ftp_host, "", false);
                field(ui, "FTP 路径", &mut view.set_ftp_path, "", false);
                field(ui, "FTP 用户", &mut view.set_ftp_user, "", false);
                field(ui, "FTP 密码", &mut view.set_ftp_pass, "", true);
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
            field(ui, "心跳（秒）", &mut view.conn_keepalive, "60", false);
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
    let mut add_blacklist = false;
    let mut subscribe_all = state.subscribe_all;
    let mut subscribe_result = state.subscribe_result;
    ui.dialog("subscribe").title("订阅管理").children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            // 行必须 w_fill：否则输入框的 w_fill 在自适应宽度的行里会塌成一小格
            ui.row().w_fill().gap(8.0).items_center().children(|ui| {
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
            // 已订阅列表（数量多时滚动，不再无裁剪地溢出）
            if state.subscriptions.is_empty() {
                ui.text("（暂无订阅）").muted();
            } else {
                let subs = state.subscriptions.clone();
                // 行高约 24 + gap 2：内容高度刚好贴合，超出 280 才出现滚动条
                let list_h = (subs.len() as f32 * 26.0 - 2.0).clamp(24.0, 280.0);
                ui.scroll().w_fill().h(list_h).gap(2.0).children(|ui| {
                    for topic in subs {
                        ui.row().w_fill().items_center().gap(8.0).children(|ui| {
                            ui.row().w_fill().items_center().children(|ui| {
                                ui.text(topic.clone()).truncate();
                            });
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
            ui.separator();
            // 订阅主题黑名单：命中（含 # / + 通配）的消息直接忽略，避免订阅 # 后被噪声刷屏
            ui.text("订阅主题黑名单")
                .text_size(12.0)
                .font_medium()
                .muted();
            ui.text("命中的消息不会出现在消息日志、发现树，也不计入统计（支持 # 和 + 通配）")
                .text_size(11.0)
                .muted();
            ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                let input = ui
                    .text_input(&mut view.sub_blacklist_input)
                    .small()
                    .w_fill()
                    .placeholder("黑名单主题（如 noise/#）")
                    .response();
                if input.submitted() {
                    add_blacklist = true;
                }
                if ui.button("添加").small().clicked() {
                    add_blacklist = true;
                }
            });
            if state.topic_blacklist.is_empty() {
                ui.text("（暂无黑名单）").muted();
            } else {
                let patterns = state.topic_blacklist.clone();
                let list_h = (patterns.len() as f32 * 26.0 - 2.0).clamp(24.0, 150.0);
                ui.scroll().w_fill().h(list_h).gap(2.0).children(|ui| {
                    for pattern in patterns {
                        ui.row().w_fill().items_center().gap(8.0).children(|ui| {
                            ui.row().w_fill().items_center().children(|ui| {
                                ui.text(pattern.clone()).truncate();
                            });
                            if ui.button("移除").ghost().small().clicked() {
                                crate::blacklist::remove(&mut state.topic_blacklist, &pattern);
                                save_subscribe_config(state);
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
    if add_blacklist {
        let p = view.sub_blacklist_input.trim().to_string();
        if crate::blacklist::add(&mut state.topic_blacklist, &p) {
            log::info!("加入主题黑名单: {p}");
            save_subscribe_config(state);
            view.sub_blacklist_input.clear();
        } else if !p.is_empty() {
            // 重复条目：保留输入框内容，不重复保存
            log::debug!("主题黑名单未变化（重复或已达上限）: {p}");
        }
    }
}

/// 等待系统保存对话框返回并执行导出。
///
/// cpui 的系统文件对话框非阻塞：点击导出后先 `show_file_dialog` 登记，
/// 选完路径后由后续帧的 `Input.file_dialog` 送回，这里负责写文件与结果提示。
fn poll_export_file_dialog(view: &mut DialogsView, state: &AppState, ui: &mut Ui<'_>) {
    enum Outcome {
        Chosen(std::path::PathBuf),
        Cancelled,
        Unavailable,
    }
    let outcome = match ui.file_dialog_outcome("export_messages") {
        Some(FileDialogOutcome::Chosen(paths)) => {
            paths.first().cloned().map(Outcome::Chosen)
        }
        Some(FileDialogOutcome::Cancelled) => Some(Outcome::Cancelled),
        Some(FileDialogOutcome::Unavailable) => Some(Outcome::Unavailable),
        // 枚举带 #[non_exhaustive]
        Some(_) => None,
        None => return,
    };
    let Some(outcome) = outcome else { return };
    let key = view
        .export_pending
        .take()
        .unwrap_or_else(|| view.export_format.clone());
    let format = crate::export::ExportFormat::from_key(&key);
    match outcome {
        Outcome::Chosen(mut path) => {
            crate::export::with_default_extension(&mut path, format);
            let notice = match crate::export::export_to_file(&path, &state.entries, format) {
                Ok(n) => ExportNotice {
                    ok: true,
                    text: format!("已导出 {n} 条消息至:\n{}", path.display()),
                },
                Err(e) => {
                    log::error!("导出失败: {e}");
                    ExportNotice {
                        ok: false,
                        text: format!("导出失败：{e}"),
                    }
                }
            };
            view.export_notice = Some(notice);
            ui.close_dialog("export");
            ui.open_dialog("export_result");
        }
        Outcome::Cancelled => {}
        Outcome::Unavailable => {
            view.export_notice = Some(ExportNotice {
                ok: false,
                text: "系统文件对话框不可用，无法选择保存路径".to_string(),
            });
            ui.close_dialog("export");
            ui.open_dialog("export_result");
        }
    }
}

/// 导出数据对话框
fn render_export(view: &mut DialogsView, state: &AppState, ui: &mut Ui<'_>) {
    let mut pick_path = false;
    let count = state.entries.len();
    ui.dialog("export").title("导出数据").children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            ui.text(format!("将导出当前消息历史中的 {count} 条消息"));
            ui.text("JSON 保留字段结构；CSV 带 UTF-8 BOM，可直接用 Excel 打开")
                .text_size(12.0)
                .muted();
            ui.row().gap(8.0).items_center().children(|ui| {
                let t = ui.theme();
                ui.text("格式").w(88.0).text_color(t.muted_foreground);
                let current = if view.export_format == "csv" {
                    "csv"
                } else {
                    "json"
                };
                if let Some(v) =
                    crate::widgets::segmented(ui, current, &[("JSON", "json"), ("CSV", "csv")])
                {
                    view.export_format = v.to_string();
                }
            });
            ui.row().w_fill().gap(8.0).justify_end().children(|ui| {
                if ui.button("取消").clicked() {
                    ui.close_dialog("export");
                }
                if ui
                    .button("选择保存位置并导出…")
                    .primary()
                    .disabled(count == 0)
                    .clicked()
                {
                    pick_path = true;
                }
            });
        });
    });
    if pick_path {
        let format = crate::export::ExportFormat::from_key(&view.export_format);
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let default_name = format!("messages_{stamp}.{}", format.extension());
        ui.show_file_dialog(
            "export_messages",
            cpui::FileDialog::save_file()
                .title("选择导出路径")
                .filter(format.filter_name(), &[format.extension()])
                .file_name(default_name),
        );
        view.export_pending = Some(format.key().to_string());
    }
}

/// 「关于」里的运行信息指标（上方小标签 + 下方值）
fn about_metric(ui: &mut Ui<'_>, label: &str, value: String) {
    let t = ui.theme();
    ui.column().w_fill().gap(2.0).children(|ui| {
        ui.text(label).text_size(11.0).text_color(t.muted_foreground);
        ui.text(value).text_size(13.0).font_medium().truncate();
    });
}

/// 「关于 → 快捷使用」里的一条说明
fn about_tip(ui: &mut Ui<'_>, title: &str, text: &str) {
    let t = ui.theme();
    ui.row().w_fill().gap(6.0).items_start().children(|ui| {
        ui.text("•").w(8.0).text_size(12.0).text_color(t.accent);
        ui.text(title).w(66.0).text_size(12.0).font_medium();
        ui.text(text)
            .text_size(12.0)
            .text_color(t.muted_foreground)
            .w_fill();
    });
}

/// 连接状态简述（关于/诊断共用）
fn about_conn_text(state: &AppState) -> String {
    match state.conn {
        ConnState::Connected if !state.host.is_empty() => {
            format!("已连接 {}:{}", state.host, state.port)
        }
        ConnState::Connected => "已连接".to_string(),
        ConnState::Connecting => "连接中".to_string(),
        ConnState::Disconnected => "未连接".to_string(),
    }
}

/// 「复制诊断信息」写入剪贴板的文本
fn about_diagnostic_text(state: &AppState) -> String {
    let fav = state.commands.iter().filter(|c| c.favorite).count();
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "-".to_string());
    format!(
        "rs_dash {}\n主题: {}\n连接: {}\n快捷命令: {} 条（收藏 {} 条）\n主题黑名单: {} 条\n工作目录: {}",
        crate::version::APP_VERSION,
        state.current_theme,
        about_conn_text(state),
        state.commands.len(),
        fav,
        state.topic_blacklist.len(),
        cwd
    )
}

/// 关于对话框：产品信息 + 运行信息 + 快捷使用 + 复制诊断信息
fn render_about(view: &mut DialogsView, state: &AppState, ui: &mut Ui<'_>) {
    let mut copy_diag = false;
    ui.dialog("about").title("关于软件").children(|ui| {
        let t = ui.theme();
        let muted = t.muted_foreground;
        ui.column().w_fill().gap(12.0).children(|ui| {
            // 头部：图标 + 产品名/副标题 + 版本徽章
            ui.container(
                Style::row()
                    .w_fill()
                    .gap(12.0)
                    .p(12.0)
                    .items_center()
                    .bg(t.muted)
                    .border(1.0, t.border),
            )
            .children(|ui| {
                ui.row()
                    .w(44.0)
                    .h(44.0)
                    .center()
                    .bg(t.accent)
                    .children(|ui| {
                        ui.icon(IconName::Info)
                            .size(24.0)
                            .text_color(t.accent_foreground);
                    });
                ui.column().w_fill().gap(2.0).children(|ui| {
                    ui.text("MQTT 智能化客户端").text_size(16.0).font_bold();
                    ui.text("rs_dash · Rust 原生桌面运维面板")
                        .text_size(12.0)
                        .text_color(muted);
                });
                ui.badge(format!("v{}", crate::version::APP_VERSION))
                    .tone(Tone::Accent);
            });

            // 运行信息（动态数据）
            ui.text("运行信息")
                .text_size(12.0)
                .font_medium()
                .text_color(muted);
            let fav = state.commands.iter().filter(|c| c.favorite).count();
            let conn = about_conn_text(state);
            let cwd = std::env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "-".to_string());
            ui.container(
                Style::column()
                    .w_fill()
                    .gap(10.0)
                    .p(10.0)
                    .bg(t.background)
                    .border(1.0, t.border),
            )
            .children(|ui| {
                ui.row().w_fill().gap(16.0).children(|ui| {
                    about_metric(ui, "当前主题", state.current_theme.clone());
                    about_metric(ui, "连接状态", conn.clone());
                });
                ui.row().w_fill().gap(16.0).children(|ui| {
                    about_metric(
                        ui,
                        "快捷命令",
                        format!("{} 条（收藏 {} 条）", state.commands.len(), fav),
                    );
                    about_metric(
                        ui,
                        "主题黑名单",
                        format!("{} 条", state.topic_blacklist.len()),
                    );
                });
                ui.column().w_fill().gap(2.0).children(|ui| {
                    ui.text("工作目录").text_size(11.0).text_color(muted);
                    ui.text(cwd).text_size(11.0).mono().truncate();
                });
            });

            // 快捷使用（对齐原版 AboutDialog 的信息结构，按当前界面更新）
            ui.text("快捷使用")
                .text_size(12.0)
                .font_medium()
                .text_color(muted);
            ui.column().w_fill().gap(4.0).children(|ui| {
                about_tip(ui, "连接", "菜单「连接 → MQTT 连接」，配置后回车确认");
                about_tip(ui, "发布", "输入主题和消息，回车发布，Ctrl+Enter 换行");
                about_tip(ui, "快捷命令", "左侧双击执行，带参命令会弹参数框");
                about_tip(ui, "主题发现", "「工具 → 主题发现」，状态栏「主题」查看设备");
                about_tip(ui, "主题黑名单", "订阅管理或日志右键拉黑，命中消息自动忽略");
                about_tip(ui, "导出数据", "「工具 → 导出数据」，支持 JSON / CSV");
                about_tip(ui, "主题切换", "菜单「程式 → 主题」，内置 9 套配色");
                about_tip(ui, "快捷键", "Ctrl+F 日志 · Ctrl+Shift+F 主题 · F11 全屏");
            });

            // 底部操作区
            ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                if ui
                    .button(if view.about_copied {
                        "已复制诊断信息"
                    } else {
                        "复制诊断信息"
                    })
                    .outline()
                    .small()
                    .tooltip("复制版本、主题、连接、计数与工作目录到剪贴板")
                    .clicked()
                {
                    copy_diag = true;
                }
                ui.spacer();
                if ui.button("关闭").primary().clicked() {
                    ui.close_dialog("about");
                }
            });
        });
    });
    if copy_diag {
        ui.copy_text(about_diagnostic_text(state));
        view.about_copied = true;
        log::info!("已复制诊断信息");
    }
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
        .title(format!("参数设置：{}", cmd.name))
        .children(|ui| {
            ui.column().w_fill().gap(8.0).children(|ui| {
                let topic_hint = if cmd.topic.is_empty() {
                    "（使用发布栏当前主题）".to_string()
                } else {
                    cmd.topic.clone()
                };
                ui.text(format!("主题：{topic_hint}"))
                    .text_size(12.0)
                    .muted();
                for (i, p) in cmd.params.iter().enumerate() {
                    let hint = match &p.kind {
                        ParamKind::Combo { options } if options.is_empty() => p.name.clone(),
                        ParamKind::Combo { options } => {
                            format!("{}（可选：{}）", p.name, options.join(" / "))
                        }
                        ParamKind::Number => format!("{}（数字）", p.name),
                        ParamKind::String => p.name.clone(),
                    };
                    ui.text(hint).text_size(12.0).muted();
                    if let Some(v) = view.param_values.get_mut(i) {
                        let input = ui.text_input(v).small().w_fill();
                        input.placeholder(format!("请输入 {}", p.name));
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
            view.blocked_delete = Some(target);
            ui.open_dialog("blocked_delete");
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
                ui.text("消息内容").text_size(12.0).muted();
                ui.text_input(&mut view.cmd_payload)
                    .small()
                    .multiline(3)
                    .w_fill()
                    .placeholder("消息内容，用 {参数名} 标记占位符\n例: cmd:ping|{host}|{count}");
                ui.text("参数定义").text_size(12.0).muted();
                ui.text_input(&mut view.cmd_params)
                    .small()
                    .multiline(3)
                    .w_fill()
                    .placeholder("每行一个参数：名称[:类型[:选项1|选项2]]\n类型可选：string / number / combo");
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
                ui.text("暂无命令").muted();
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
                    // 名称区吃满剩余宽度并截断，避免超长命令名把右侧操作按钮挤出去
                    ui.row()
                        .w_fill()
                        .items_center()
                        .gap(8.0)
                        .children(|ui| {
                            ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                                ui.text(if favorite { "★" } else { " " }).text_size(12.0);
                                ui.text(name.clone()).text_size(13.0).truncate();
                            });
                            ui.row().gap(6.0).children(|ui| {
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
                                    // 二次确认（AlertDialog 在 render 末尾统一声明）
                                    view.confirm_delete = Some(i);
                                    ui.open_dialog("delete_command");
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