use crate::bridge::{gen_client_id, ConnParams, MqttHandle};
use crate::commands::{substitute, Command, ParamKind};
use crate::state::{AppState, ConnState, DraftFill};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Sizable as _, WindowExt as _,
};
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

// 连接缺省凭据（用户要求保持硬编码；服务器/端口/心跳已改为「工具 → 设置」录入，
// 存 db/settings.json，连接对话框从这里取默认值）
const DEFAULT_USER: &str = "52190675";
const DEFAULT_PASS: &str = "52190675.";

fn field(label: &'static str, input: &gpui::Entity<InputState>) -> impl IntoElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(
            div()
                .w(px(88.))
                .child(Label::new(label).id(format!("field-label-{label}"))),
        )
        .child(div().flex_1().min_w_0().child(Input::new(input).small()))
}

/// 软件 ID 清单来源切换行：两个小按钮做 segmented toggle（选中态 primary）。
/// 点击只置 Cell 并 refresh——对话框 builder 闭包每帧重调，下一帧即换字段组。
fn source_row(cell: Rc<Cell<&'static str>>) -> impl IntoElement {
    let current = cell.get();
    h_flex()
        .gap_2()
        .items_center()
        .child(
            div()
                .w(px(88.))
                .child(Label::new("来源").id("field-label-来源")),
        )
        .child(
            h_flex()
                .gap_1()
                .child(source_button("btn-src-ftp", "FTP", "ftp", current, cell.clone()))
                .child(source_button("btn-src-s3", "S3", "s3", current, cell)),
        )
}

fn source_button(
    id: &'static str,
    label: &'static str,
    value: &'static str,
    current: &'static str,
    cell: Rc<Cell<&'static str>>,
) -> impl IntoElement {
    let btn = Button::new(id).label(label).xsmall();
    let btn = if value == current { btn.primary() } else { btn.ghost() };
    btn.on_click(move |_, window, _| {
        cell.set(value);
        window.refresh();
    })
}

/// 按当前来源渲染 FTP 或 S3 字段组（另一组的 Entity 保持原值，保存时一并写回）
fn listing_fields(
    source: &'static str,
    ftp: [&gpui::Entity<InputState>; 4],
    s3: [&gpui::Entity<InputState>; 5],
) -> Vec<AnyElement> {
    if source == "s3" {
        let [endpoint, bucket, prefix, ak, sk] = s3;
        vec![
            field("S3地址", endpoint).into_any_element(),
            field("桶", bucket).into_any_element(),
            field("S3路径", prefix).into_any_element(),
            field("AK", ak).into_any_element(),
            field("SK", sk).into_any_element(),
        ]
    } else {
        let [host, path, user, pass] = ftp;
        vec![
            field("FTP地址", host).into_any_element(),
            field("FTP路径", path).into_any_element(),
            field("FTP用户", user).into_any_element(),
            field("FTP密码", pass).into_any_element(),
        ]
    }
}

/// 设置对话框：录入原硬编码的地址类配置，存 db/settings.json。
/// 回车（on_ok）= 保存；校验不过不关窗。
pub fn open_settings_dialog(window: &mut Window, cx: &mut App, state: gpui::Entity<AppState>) {
    let (
        host_s,
        port_s,
        keepalive_s,
        screen_s,
        ftp_host_s,
        ftp_path_s,
        ftp_user_s,
        ftp_pass_s,
        s3_endpoint_s,
        s3_bucket_s,
        s3_prefix_s,
        s3_ak_s,
        s3_sk_s,
    ) = {
        let s = state.read(cx);
        (
            s.settings.host.clone(),
            s.settings.port.to_string(),
            s.settings.keepalive.to_string(),
            s.settings.screen_base_url.clone(),
            s.settings.ftp_host.clone(),
            s.settings.ftp_base_path.clone(),
            s.settings.ftp_user.clone(),
            s.settings.ftp_pass.clone(),
            s.settings.s3_endpoint.clone(),
            s.settings.s3_bucket.clone(),
            s.settings.s3_prefix.clone(),
            s.settings.s3_ak.clone(),
            s.settings.s3_sk.clone(),
        )
    };

    let host = cx.new(|cx| InputState::new(window, cx).default_value(host_s));
    let port = cx.new(|cx| InputState::new(window, cx).default_value(port_s));
    let keepalive = cx.new(|cx| InputState::new(window, cx).default_value(keepalive_s));
    let screen = cx.new(|cx| InputState::new(window, cx).default_value(screen_s));
    let ftp_host = cx.new(|cx| InputState::new(window, cx).default_value(ftp_host_s));
    let ftp_path = cx.new(|cx| InputState::new(window, cx).default_value(ftp_path_s));
    let ftp_user = cx.new(|cx| InputState::new(window, cx).default_value(ftp_user_s));
    let ftp_pass = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(ftp_pass_s)
            .masked(true)
    });
    let s3_endpoint = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("如 http://10.0.0.1:9000")
            .default_value(s3_endpoint_s)
    });
    let s3_bucket = cx.new(|cx| InputState::new(window, cx).default_value(s3_bucket_s));
    let s3_prefix = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("如 pypi/log")
            .default_value(s3_prefix_s)
    });
    let s3_ak = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("留空 = 匿名访问")
            .default_value(s3_ak_s)
    });
    let s3_sk = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(s3_sk_s)
            .masked(true)
    });

    // 清单来源切换：对话框 builder 每帧重调，Cell 即时生效；
    // 旧 settings.json 无此字段（空值）时默认 FTP
    let ids_source = Rc::new(Cell::new(match state.read(cx).settings.ids_source.as_str() {
        "s3" => "s3",
        _ => "ftp",
    }));

    let first_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first_focus.replace(false) {
            host.focus_handle(cx).focus(window, cx);
        }

        type ConfirmFn = Rc<dyn Fn(&mut Window, &mut App) -> bool>;
        let confirm_save: ConfirmFn = {
            let host_v = host.clone();
            let port_v = port.clone();
            let keepalive_v = keepalive.clone();
            let screen_v = screen.clone();
            let ftp_host_v = ftp_host.clone();
            let ftp_path_v = ftp_path.clone();
            let ftp_user_v = ftp_user.clone();
            let ftp_pass_v = ftp_pass.clone();
            let s3_endpoint_v = s3_endpoint.clone();
            let s3_bucket_v = s3_bucket.clone();
            let s3_prefix_v = s3_prefix.clone();
            let s3_ak_v = s3_ak.clone();
            let s3_sk_v = s3_sk.clone();
            let src_cell = ids_source.clone();
            let state_ok = state.clone();
            Rc::new(move |_window, cx| {
                let host = host_v.read(cx).value().trim().to_string();
                if host.is_empty() {
                    return false;
                }
                let port = match port_v.read(cx).value().trim().parse::<u16>() {
                    Ok(p) if p > 0 => p,
                    _ => return false, // 端口须为 1–65535
                };
                let keepalive = match keepalive_v.read(cx).value().trim().parse::<u64>() {
                    Ok(k) if k >= 10 => k,
                    _ => return false, // 心跳至少 10 秒
                };
                let screen_base_url = screen_v.read(cx).value().trim().to_string();
                let ftp_host = ftp_host_v.read(cx).value().trim().to_string();
                let ftp_base_path = ftp_path_v.read(cx).value().trim().to_string();
                let ftp_user = ftp_user_v.read(cx).value().trim().to_string();
                let ftp_pass = ftp_pass_v.read(cx).value().to_string();
                let s3_endpoint = s3_endpoint_v.read(cx).value().trim().to_string();
                let s3_bucket = s3_bucket_v.read(cx).value().trim().to_string();
                let s3_prefix = s3_prefix_v.read(cx).value().trim().to_string();
                let s3_ak = s3_ak_v.read(cx).value().trim().to_string();
                let s3_sk = s3_sk_v.read(cx).value().to_string();
                let ids_source = src_cell.get();
                // 校验跟随来源：当前来源的服务器字段必填（另一组隐藏字段的
                // Entity 保持打开对话框时的原值，写回无副作用）
                if ids_source == "s3" {
                    if s3_endpoint.is_empty() || s3_bucket.is_empty() {
                        return false;
                    }
                } else if ftp_host.is_empty() {
                    return false;
                }
                state_ok.update(cx, |s, cx| {
                    s.settings.host = host;
                    s.settings.port = port;
                    s.settings.keepalive = keepalive;
                    s.settings.screen_base_url = screen_base_url;
                    s.settings.ftp_host = ftp_host;
                    s.settings.ftp_base_path = ftp_base_path;
                    s.settings.ftp_user = ftp_user;
                    s.settings.ftp_pass = ftp_pass;
                    s.settings.ids_source = ids_source.to_string();
                    s.settings.s3_endpoint = s3_endpoint;
                    s.settings.s3_bucket = s3_bucket;
                    s.settings.s3_prefix = s3_prefix;
                    s.settings.s3_ak = s3_ak;
                    s.settings.s3_sk = s3_sk;
                    cx.notify();
                });
                if let Err(e) =
                    state_ok.read(cx).settings.save(std::path::Path::new("db/settings.json"))
                {
                    log::warn!("保存设置失败: {e}");
                }
                // 清单配置可能改了：让后台线程跳过剩余休眠、立即重拉
                crate::software::request_refetch();
                true
            })
        };

        dialog
            .title("设置")
            .w(px(460.))
            .child(
                v_flex()
                    .gap_2()
                    .child(field("服务器", &host))
                    .child(field("端口", &port))
                    .child(field("心跳(秒)", &keepalive))
                    .child(field("截图URL", &screen))
                    .child(Label::new("软件 ID 清单").text_size(px(12.)))
                    .child(source_row(ids_source.clone()))
                    .children(listing_fields(
                        ids_source.get(),
                        [&ftp_host, &ftp_path, &ftp_user, &ftp_pass],
                        [&s3_endpoint, &s3_bucket, &s3_prefix, &s3_ak, &s3_sk],
                    )),
            )
            .footer(
                DialogFooter::new()
                    .child(Button::new("settings-cancel").label("取消").on_click(
                        |_, window, cx| {
                            window.close_dialog(cx);
                        },
                    ))
                    .child(
                        Button::new("settings-ok")
                            .primary()
                            .label("保存")
                            .on_click({
                                let confirm_save = confirm_save.clone();
                                move |_, window, cx| {
                                    if confirm_save(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }
                            }),
                    ),
            )
            // 回车默认保存
            .on_ok(move |_, window, cx| confirm_save(window, cx))
    });
}

/// MQTT 连接对话框（重复打开允许重新配置并重连）
pub fn open_connect_dialog(
    window: &mut Window,
    cx: &mut App,
    state: gpui::Entity<AppState>,
    mqtt: MqttHandle,
) {
    let (host_s, port_s, keepalive_s, client_id_s, user_s, pass_s) = {
        let s = state.read(cx);
        match s.last_conn.as_ref() {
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
                s.settings.host.clone(),
                s.settings.port.to_string(),
                s.settings.keepalive.to_string(),
                gen_client_id(),
                DEFAULT_USER.to_string(),
                DEFAULT_PASS.to_string(),
            ),
        }
    };

    let host = cx.new(|cx| InputState::new(window, cx).default_value(host_s));
    let port = cx.new(|cx| InputState::new(window, cx).default_value(port_s));
    let keepalive = cx.new(|cx| InputState::new(window, cx).default_value(keepalive_s));
    let client_id = cx.new(|cx| InputState::new(window, cx).default_value(client_id_s));
    let username = cx.new(|cx| InputState::new(window, cx).default_value(user_s));
    let password = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(pass_s)
            .masked(true)
    });

    let first_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first_focus.replace(false) {
            host.focus_handle(cx).focus(window, cx);
        }

        // 确认逻辑：回车（Dialog 的 enter→Confirm→on_ok）与「连接」按钮共用；
        // 返回 false（校验未过）时对话框保持打开。
        type ConfirmFn = Rc<dyn Fn(&mut Window, &mut App) -> bool>;
        let confirm_connect: ConfirmFn = {
            let host_v = host.clone();
            let port_v = port.clone();
            let keepalive_v = keepalive.clone();
            let client_id_v = client_id.clone();
            let username_v = username.clone();
            let password_v = password.clone();
            let state_ok = state.clone();
            let mqtt_ok = mqtt.clone();
            Rc::new(move |_window, cx| {
                let host = host_v.read(cx).value().trim().to_string();
                if host.is_empty() {
                    return false;
                }
                                let params = ConnParams {
                                    host,
                                    port: match port_v.read(cx).value().trim().parse::<u16>() {
                                        Ok(p) if p > 0 => p,
                                        _ => return false, // 非法端口不关窗（与设置对话框一致）
                                    },
                                    keepalive: match keepalive_v
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .parse::<u64>()
                                    {
                                        Ok(k) if k >= 10 => k,
                                        _ => return false, // 心跳至少 10 秒
                                    },
                                    client_id: client_id_v.read(cx).value().trim().to_string(),
                                    username: Some(username_v.read(cx).value().trim().to_string())
                                        .filter(|s| !s.is_empty()),
                                    password: Some(password_v.read(cx).value().to_string())
                                        .filter(|s| !s.is_empty()),
                                };
                state_ok.update(cx, |s, cx| {
                    s.last_conn = Some(params.clone());
                    s.conn = ConnState::Connecting;
                    s.host = params.host.clone();
                    s.port = params.port;
                    s.client_id = params.client_id.clone();
                    s.started_at = None;
                    cx.notify();
                });
                mqtt_ok.connect(params);
                true
            })
        };

        dialog
            .title("MQTT 连接")
            .w(px(460.))
            .child(
                v_flex()
                    .gap_2()
                    .child(field("服务器", &host))
                    .child(field("端口", &port))
                    .child(field("心跳(秒)", &keepalive))
                    .child(field("客户端 ID", &client_id))
                    .child(field("用户名", &username))
                    .child(field("密码", &password)),
            )
            .footer(
                DialogFooter::new()
                    .child(Button::new("conn-cancel").label("取消").on_click(
                        |_, window, cx| {
                            window.close_dialog(cx);
                        },
                    ))
                    .child(
                        Button::new("conn-ok")
                            .primary()
                            .label("连接")
                            .on_click({
                                let confirm_connect = confirm_connect.clone();
                                move |_, window, cx| {
                                    if confirm_connect(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }
                            }),
                    ),
            )
            // 回车默认确认（gpui Dialog 的 enter→Confirm 动作走这里；默认回调会直接关窗）
            .on_ok(move |_, window, cx| confirm_connect(window, cx))
    });
}

fn save_subscribe_config(s: &AppState) {
    let cfg = crate::store::SubscribeConfig {
        subscribe_all: s.subscribe_all,
        subscribe_result: s.subscribe_result,
    };
    if let Err(e) = cfg.save(std::path::Path::new("db/subscribe_config.json")) {
        log::warn!("保存订阅配置失败: {e}");
    }
}

/// 订阅管理对话框
pub fn open_subscribe_dialog(
    window: &mut Window,
    cx: &mut App,
    state: gpui::Entity<AppState>,
    mqtt: MqttHandle,
) {
    let topic = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("主题（支持 # 和 + 通配）")
            .clean_on_escape()
    });
    let first_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if first_focus.replace(false) {
            topic.focus_handle(cx).focus(window, cx);
        }

        let topic_top = topic.clone();

        let s = state.read(cx);
        let mut sub_rows: Vec<AnyElement> = s
            .subscriptions
            .iter()
            .map(|t| {
                let topic_row = t.clone();
                let mqtt_row = mqtt.clone();
                let state_row = state.clone();
                let remove = topic_row.clone();
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(Label::new(topic_row.clone()).id(format!("sub-label-{topic_row}")))
                    .child(
                        Button::new(format!("unsub-{topic_row}"))
                            .ghost()
                            .small()
                            .label("取消订阅")
                            .on_click(move |_, _, cx| {
                                mqtt_row.unsubscribe(remove.clone());
                                state_row.update(cx, |s, cx| {
                                    s.subscriptions.retain(|x| *x != remove);
                                    // 手动退订也清掉自动订阅记录，避免 LRU 之后又退订一次
                                    s.auto_result_subs.retain(|x| *x != remove);
                                    s.stats_subs = s.subscriptions.len() as u64;
                                    cx.notify();
                                });
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        if sub_rows.is_empty() {
            sub_rows.push(
                Label::new("（暂无订阅）")
                    .id("sub-empty")
                    .into_any_element(),
            );
        }
        let subscribe_all_checked = s.subscribe_all;
        let subscribe_result_checked = s.subscribe_result;

        dialog
            .title("订阅管理")
            .w(px(560.))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&topic).small()))
                            .child(
                                Button::new("sub-add")
                                    .primary()
                                    .small()
                                    .label("订阅")
                                    .on_click({
                                        let topic = topic_top.clone();
                                        let state = state.clone();
                                        let mqtt = mqtt.clone();
                                        move |_, window, cx| {
                                            let t = topic.read(cx).value().trim().to_string();
                                            if t.is_empty() {
                                                return;
                                            }
                                            mqtt.subscribe(t.clone(), 0);
                                            state.update(cx, |s, cx| {
                                                if !s.subscriptions.contains(&t) {
                                                    s.subscriptions.push(t.clone());
                                                    s.stats_subs =
                                                        s.subscriptions.len() as u64;
                                                }
                                                // 手动订阅优先于自动订阅：从 LRU 记录移除，
                                                // 之后自动订阅淘汰不会退订这条手动订阅
                                                s.auto_result_subs.retain(|x| *x != t);
                                                cx.notify();
                                            });
                                            topic.update(cx, |input, cx| {
                                                input.set_value("", window, cx);
                                            });
                                        }
                                    }),
                            )
                            .child(
                                Button::new("sub-all")
                                    .small()
                                    .label("订阅 #（全部）")
                                    .on_click({
                                        let state = state.clone();
                                        let mqtt = mqtt.clone();
                                        move |_, _, cx| {
                                            mqtt.subscribe("#".to_string(), 0);
                                            state.update(cx, |s, cx| {
                                                if !s.subscriptions.iter().any(|x| x == "#") {
                                                    s.subscriptions.push("#".to_string());
                                                    s.stats_subs =
                                                        s.subscriptions.len() as u64;
                                                }
                                                s.subscribe_all = true;
                                                save_subscribe_config(s);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .items_center()
                            .child(subscribe_all_checkbox(
                                state.clone(),
                                mqtt.clone(),
                                subscribe_all_checked,
                            ))
                            .child(subscribe_result_checkbox(
                                state.clone(),
                                subscribe_result_checked,
                            )),
                    )
                    .child(
                        div()
                            .border_t_1()
                            .border_color(cx.theme().colors.border),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .max_h(px(280.))
                            .children(sub_rows),
                    ),
            )
            .footer(
                DialogFooter::new().child(Button::new("sub-close").label("关闭").on_click(
                    |_, window, cx| {
                        window.close_dialog(cx);
                    },
                )),
            )
    });
}

fn subscribe_all_checkbox(
    state: gpui::Entity<AppState>,
    mqtt: MqttHandle,
    checked: bool,
) -> impl IntoElement {
    Checkbox::new("subscribe-all")
        .label("启动时自动订阅 #")
        .checked(checked)
        .on_change(move |v, _, cx| {
            let on = *v;
            if on {
                mqtt.subscribe("#".to_string(), 0);
            } else {
                mqtt.unsubscribe("#".to_string());
            }
            state.update(cx, |s, cx| {
                s.subscribe_all = on;
                if on {
                    if !s.subscriptions.iter().any(|x| x == "#") {
                        s.subscriptions.push("#".to_string());
                    }
                } else {
                    s.subscriptions.retain(|x| x != "#");
                }
                s.stats_subs = s.subscriptions.len() as u64;
                save_subscribe_config(s);
                cx.notify();
            });
        })
}

fn subscribe_result_checkbox(
    state: gpui::Entity<AppState>,
    checked: bool,
) -> impl IntoElement {
    Checkbox::new("subscribe-result")
        .label("发布后自动订阅 {topic}/result")
        .checked(checked)
        .on_change(move |v, _, cx| {
            let on = *v;
            state.update(cx, |s, cx| {
                s.subscribe_result = on;
                save_subscribe_config(s);
                cx.notify();
            });
        })
}

/// 关于对话框（对齐 mqtt_dash AboutDialog 的信息结构）
pub fn open_about_dialog(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let border = cx.theme().colors.border;
        dialog
            .title("关于软件")
            .w(px(460.))
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new(format!("rs_dash v{}", crate::version::APP_VERSION))
                            .id("about-version")
                            .text_size(px(14.)),
                    )
                    .child(Label::new("MQTT 智能化客户端（Rust 版）").id("about-sub"))
                    .child(Label::new("技术栈：Rust · gpui-kit · rumqttc").id("about-stack"))
                    .child(Label::new("兼容：py_agent / rs_agent").id("about-compat"))
                    .child(Label::new("作者：52190675").id("about-author"))
                    .child(div().border_t_1().border_color(border))
                    .child(Label::new("使用说明").id("about-help-title"))
                    .child(Label::new("① 连接：菜单栏 连接 → MQTT 连接").id("about-help-1"))
                    .child(
                        Label::new("② 发布：底部输入主题与消息内容，Enter 发送")
                            .id("about-help-2"),
                    )
                    .child(
                        Label::new("③ 命令：双击左侧命令图标，带参数命令自动弹窗")
                            .id("about-help-3"),
                    )
                    .child(
                        Label::new("④ 主题发现：工具 → 主题发现，状态栏「主题」查看设备")
                            .id("about-help-4"),
                    )
                    .child(
                        Label::new("⑤ 远程运维：向设备主题下发 cmd:sysinfo 等命令")
                            .id("about-help-5"),
                    ),
            )
            .footer(DialogFooter::new().child(
                Button::new("about-close").label("关闭").on_click(|_, window, cx| {
                    window.close_dialog(cx);
                }),
            ))
    });
}

// ============================================
// 快捷命令：激活 / 参数 / 编辑 / 管理
// ============================================

/// 命令激活统一入口（面板双击、状态栏「常用」菜单共用）：
/// 无参命令直接填充发布栏草稿；带参命令弹参数对话框。
///
/// 只填 payload、**不动发布栏主题**：与 mqtt_dash `on_command_click`
/// （`myevent.py:628-649` → `publish_bar.set_payload`，`publish_bar.py:243-245`）一致。
/// 命令的 `topic` 字段在原版只用于展示，发布始终取发布栏当前主题。
pub fn activate_command(
    window: &mut Window,
    cx: &mut App,
    state: gpui::Entity<AppState>,
    index: usize,
) {
    let Some(cmd) = state.read(cx).commands.get(index).cloned() else {
        return;
    };
    if cmd.params.is_empty() {
        state.update(cx, |s, cx| {
            s.draft = Some(DraftFill {
                topic: None,
                payload: cmd.payload.clone(),
            });
            cx.notify();
        });
        return;
    }
    open_param_dialog(window, cx, state, index);
}

/// 参数设置对话框：确认后把 {param} 替换为输入值并填充发布栏
pub fn open_param_dialog(
    window: &mut Window,
    cx: &mut App,
    state: gpui::Entity<AppState>,
    cmd_index: usize,
) {
    let (name, topic, payload, params) = {
        let s = state.read(cx);
        let Some(c) = s.commands.get(cmd_index) else {
            return;
        };
        (c.name.clone(), c.topic.clone(), c.payload.clone(), c.params.clone())
    };

    let inputs: Vec<gpui::Entity<InputState>> = params
        .iter()
        .map(|p| {
            let def = match &p.kind {
                ParamKind::Combo { options } => options.first().cloned().unwrap_or_default(),
                ParamKind::String | ParamKind::Number => String::new(),
            };
            let placeholder = format!("请输入{}", p.name);
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(def))
        })
        .collect();
    let first_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        if first_focus.replace(false) {
            if let Some(first) = inputs.first() {
                first.focus_handle(cx).focus(window, cx);
            }
        }

        let topic_hint = if topic.is_empty() {
            "（使用发布栏当前主题）".to_string()
        } else {
            topic.clone()
        };
        let rows: Vec<AnyElement> = params
            .iter()
            .zip(inputs.iter())
            .map(|(p, input)| {
                let hint = match &p.kind {
                    ParamKind::Combo { options } => {
                        format!("{}（可选: {}）", p.name, options.join("/"))
                    }
                    ParamKind::Number => format!("{}（数字）", p.name),
                    ParamKind::String => p.name.clone(),
                };
                v_flex()
                    .gap_1()
                    .child(
                        Label::new(hint)
                            .id(format!("param-label-{}", p.name))
                            .text_size(px(12.)),
                    )
                    .child(Input::new(input).small())
                    .into_any_element()
            })
            .collect();

        dialog
            .title(format!("参数设置: {name}"))
            .w(px(420.))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        Label::new(format!("主题: {topic_hint}"))
                            .id("param-topic")
                            .text_size(px(12.)),
                    )
                    .children(rows),
            )
            .footer(
                DialogFooter::new()
                    .child(Button::new("param-cancel").label("取消").on_click(
                        |_, window, cx| {
                            window.close_dialog(cx);
                        },
                    ))
                    .child(
                        Button::new("param-ok").primary().label("插入").on_click({
                            let inputs = inputs.clone();
                            let state = state.clone();
                            let payload = payload.clone();
                            let params = params.clone();
                            move |_, window, cx| {
                                let mut vals: HashMap<String, String> = HashMap::new();
                                let mut invalid = false;
                                for (p, input) in params.iter().zip(inputs.iter()) {
                                    let v = input.read(cx).value().trim().to_string();
                                    if v.is_empty() {
                                        invalid = true;
                                        break;
                                    }
                                    if matches!(p.kind, ParamKind::Number)
                                        && v.parse::<f64>().is_err()
                                    {
                                        invalid = true;
                                        break;
                                    }
                                    vals.insert(p.name.clone(), v);
                                }
                                // v1：空/非法参数保持对话框打开，等待修正
                                if invalid {
                                    return;
                                }
                                let filled = substitute(&payload, &vals);
                                // 防误删：受保护目录本身直接拒绝
                                if crate::commands::is_blocked_delete(&filled) {
                                    let target = crate::commands::delete_file_target(&filled)
                                        .unwrap_or_default();
                                    window.close_dialog(cx);
                                    window.open_alert_dialog(cx, move |alert, _, _| {
                                        alert
                                            .title("禁止删除")
                                            .description(format!(
                                                "目标路径在禁止清单内，无法删除:\n{target}"
                                            ))
                                    });
                                    return;
                                }
                                state.update(cx, |s, cx| {
                                    // 同 activate_command：只填 payload，不覆盖发布栏主题
                                    s.draft = Some(DraftFill {
                                        topic: None,
                                        payload: filled,
                                    });
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            }
                        }),
                    ),
            )
    });
}

/// 命令添加/编辑对话框；`edit: Some(index)` 为编辑
pub fn open_command_edit_dialog(
    window: &mut Window,
    cx: &mut App,
    state: gpui::Entity<AppState>,
    edit: Option<usize>,
) {
    let existing: Option<Command> = edit.and_then(|i| state.read(cx).commands.get(i).cloned());

    let name = cx.new(|cx| InputState::new(window, cx).placeholder("命令名称"));
    let topic = cx.new(|cx| {
        InputState::new(window, cx).placeholder("主题（可选，留空使用发布栏当前主题）")
    });
    let payload = cx.new(|cx| {
        TextareaState::new(window, cx)
            .rows(3)
            .placeholder("消息内容，用 {参数名} 标记占位符\n例: cmd:ping|{host}|{count}")
    });
    let params_text = cx.new(|cx| {
        TextareaState::new(window, cx)
            .rows(3)
            .placeholder("每行一个参数：名称[:类型[:选项1|选项2]]\n类型 ∈ string/number/combo")
    });
    let favorite = Rc::new(Cell::new(
        existing.as_ref().map(|c| c.favorite).unwrap_or(false),
    ));

    if let Some(c) = &existing {
        name.update(cx, |s, cx| s.set_value(c.name.clone(), window, cx));
        topic.update(cx, |s, cx| s.set_value(c.topic.clone(), window, cx));
        payload.update(cx, |s, cx| s.set_value(c.payload.clone(), window, cx));
        params_text.update(cx, |s, cx| {
            s.set_value(crate::commands::serialize_params(&c.params), window, cx)
        });
    }

    window.open_dialog(cx, move |dialog, _, _cx| {
        let (name, topic, payload, params_text) = (
            name.clone(),
            topic.clone(),
            payload.clone(),
            params_text.clone(),
        );
        let state = state.clone();
        let favorite = favorite.clone();

        dialog
            .title(if edit.is_some() { "编辑命令" } else { "添加命令" })
            .w(px(480.))
            .child(
                v_flex()
                    .gap_2()
                    .child(field("名称", &name))
                    .child(field("主题", &topic))
                    .child(Label::new("消息内容").id("cmd-edit-payload").text_size(px(12.)))
                    .child(Textarea::new(&payload).small())
                    .child(Label::new("参数定义").id("cmd-edit-params").text_size(px(12.)))
                    .child(Textarea::new(&params_text).small())
                    .child(
                        Checkbox::new("cmd-edit-favorite")
                            .label("设为常用命令（显示在底部状态栏）")
                            .checked(favorite.get())
                            .on_change({
                                let favorite = favorite.clone();
                                move |v, _, _| favorite.set(*v)
                            }),
                    ),
            )
            .footer(
                DialogFooter::new()
                    .child(Button::new("cmd-cancel").label("取消").on_click(|_, window, cx| {
                        window.close_dialog(cx);
                    }))
                    .child(
                        Button::new("cmd-save").primary().label("保存").on_click({
                            let (name, topic, payload, params_text) = (
                                name.clone(),
                                topic.clone(),
                                payload.clone(),
                                params_text.clone(),
                            );
                            let state = state.clone();
                            let favorite = favorite.clone();
                            move |_, window, cx| {
                                let cmd = Command {
                                    name: name.read(cx).value().trim().to_string(),
                                    topic: topic.read(cx).value().trim().to_string(),
                                    payload: payload.read(cx).value().trim().to_string(),
                                    params: crate::commands::parse_params(
                                        &params_text.read(cx).value(),
                                    ),
                                    favorite: favorite.get(),
                                };
                                if cmd.name.is_empty() || cmd.payload.is_empty() {
                                    return;
                                }
                                state.update(cx, |s, cx| {
                                    match edit {
                                        Some(i) => s.set_command(i, cmd.clone()),
                                        None => s.add_command(cmd.clone()),
                                    }
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                                // 管理对话框（若仍开着）需要按新数据重建行
                                window.refresh();
                            }
                        }),
                    ),
            )
    });
}

/// 命令管理对话框：编辑/上移/下移/收藏/删除（每行独立操作；行列表用变高虚拟列表，可滚动）
pub fn open_command_manage_dialog(
    window: &mut Window,
    cx: &mut App,
    state: gpui::Entity<AppState>,
) {
    let list_state = ListState::new(0, ListAlignment::Top, px(200.));
    let last_sig: Rc<Cell<Option<u64>>> = Rc::new(Cell::new(None));

    window.open_dialog(cx, move |dialog, _, cx| {
        let state = state.clone();
        // (主列表索引, 名称, 是否常用)
        let rows: Rc<Vec<(usize, String, bool)>> = {
            let s = state.read(cx);
            Rc::new(
                s.commands
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (i, c.name.clone(), c.favorite))
                    .collect(),
            )
        };
        let sig = crate::commands::commands_signature(&state.read(cx).commands);
        if last_sig.get() != Some(sig) {
            list_state.reset(rows.len());
            last_sig.set(Some(sig));
        }

        let body: AnyElement = if rows.is_empty() {
            Label::new("暂无命令")
                .id("cmd-manage-empty")
                .into_any_element()
        } else {
            div()
                .h(px(360.))
                .child(
                    list(list_state.clone(), {
                        let rows = rows.clone();
                        let state = state.clone();
                        move |ix, _, _| {
                            let Some((i, name, favorite)) = rows.get(ix).cloned() else {
                                return div().into_any_element();
                            };
                            let state_edit = state.clone();
                            let state_up = state.clone();
                            let state_down = state.clone();
                            let state_fav = state.clone();
                            let state_del = state.clone();
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .py_0p5()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .min_w_0()
                                        .child(
                                            Label::new(if favorite { "★" } else { " " })
                                                .id(format!("cmd-star-{i}"))
                                                .text_size(px(12.)),
                                        )
                                        .child(
                                            Label::new(name)
                                                .id(format!("cmd-mname-{i}"))
                                                .text_size(px(13.)),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child(
                                            Button::new(format!("cmd-edit-{i}"))
                                                .ghost()
                                                .xsmall()
                                                .label("编辑")
                                                .on_click(move |_, window, cx| {
                                                    open_command_edit_dialog(
                                                        window,
                                                        cx,
                                                        state_edit.clone(),
                                                        Some(i),
                                                    );
                                                }),
                                        )
                                        .child(
                                            Button::new(format!("cmd-up-{i}"))
                                                .ghost()
                                                .xsmall()
                                                .label("↑")
                                                .on_click(move |_, window, cx| {
                                                    state_up.update(cx, |s, cx| {
                                                        s.move_command(i, -1);
                                                        cx.notify();
                                                    });
                                                    window.refresh();
                                                }),
                                        )
                                        .child(
                                            Button::new(format!("cmd-down-{i}"))
                                                .ghost()
                                                .xsmall()
                                                .label("↓")
                                                .on_click(move |_, window, cx| {
                                                    state_down.update(cx, |s, cx| {
                                                        s.move_command(i, 1);
                                                        cx.notify();
                                                    });
                                                    window.refresh();
                                                }),
                                        )
                                        .child(
                                            Button::new(format!("cmd-fav-{i}"))
                                                .ghost()
                                                .xsmall()
                                                .label(if favorite { "取消收藏" } else { "收藏" })
                                                .on_click(move |_, window, cx| {
                                                    state_fav.update(cx, |s, cx| {
                                                        s.toggle_favorite(i);
                                                        cx.notify();
                                                    });
                                                    window.refresh();
                                                }),
                                        )
                                        .child(
                                            Button::new(format!("cmd-del-{i}"))
                                                .ghost()
                                                .xsmall()
                                                .label("删除")
                                                .on_click(move |_, window, cx| {
                                                    state_del.update(cx, |s, cx| {
                                                        s.delete_command(i);
                                                        cx.notify();
                                                    });
                                                    window.refresh();
                                                }),
                                        ),
                                )
                                .into_any_element()
                        }
                    })
                    .size_full(),
                )
                .into_any_element()
        };

        dialog
            .title("管理快捷命令")
            .w(px(560.))
            .child(
                v_flex()
                    .gap_1()
                    .child(Label::new("所有快捷命令:").id("cmd-manage-title").text_size(px(12.)))
                    .child(div().border_t_1().border_color(cx.theme().colors.border))
                    .child(body),
            )
            .footer(DialogFooter::new().child(
                Button::new("cmd-manage-close").label("关闭").on_click(|_, window, cx| {
                    window.close_dialog(cx);
                }),
            ))
    });
}
