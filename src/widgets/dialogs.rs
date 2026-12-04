use crate::bridge::{gen_client_id, ConnParams, MqttHandle};
use crate::state::{AppState, ConnState};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Sizable as _, WindowExt as _,
};
use gpui_kit::*;
use std::cell::Cell;

const DEFAULT_HOST: &str = "10.89.65.196";
const DEFAULT_PORT: &str = "1883";
const DEFAULT_KEEPALIVE: &str = "60";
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
            None => (
                DEFAULT_HOST.to_string(),
                DEFAULT_PORT.to_string(),
                DEFAULT_KEEPALIVE.to_string(),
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

        let host_v = host.clone();
        let port_v = port.clone();
        let keepalive_v = keepalive.clone();
        let client_id_v = client_id.clone();
        let username_v = username.clone();
        let password_v = password.clone();
        let state_ok = state.clone();
        let mqtt_ok = mqtt.clone();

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
                            .on_click(move |_, window, cx| {
                                let host = host_v.read(cx).value().trim().to_string();
                                if host.is_empty() {
                                    return;
                                }
                                let params = ConnParams {
                                    host,
                                    port: port_v
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .parse()
                                        .unwrap_or(1883),
                                    keepalive: keepalive_v
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .parse()
                                        .unwrap_or(60),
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
                                window.close_dialog(cx);
                            }),
                    ),
            )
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

// Task 14 将替换为真实现。
pub fn open_about_dialog(_window: &mut Window, _cx: &mut App) {}
