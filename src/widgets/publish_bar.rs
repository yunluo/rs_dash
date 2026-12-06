use crate::bridge::MqttHandle;
use crate::state::{AppState, ConnState, DraftFill};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::*;

pub struct PublishBarView {
    state: gpui::Entity<AppState>,
    mqtt: MqttHandle,
    topic: gpui::Entity<InputState>,
    payload: gpui::Entity<TextareaState>,
    /// ↑/↓ 历史浏览游标（None=不在浏览模式）
    hist_idx: Option<usize>,
    /// 进入浏览模式前的草稿
    hist_draft: Option<String>,
}

impl PublishBarView {
    pub fn new(
        state: gpui::Entity<AppState>,
        mqtt: MqttHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let topic = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("主题")
                .clean_on_escape()
        });
        let payload = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .submit_on_enter(true)
                .placeholder("消息内容（Enter 发布 / Shift+Enter 换行）")
        });

        // 草稿填充（命令面板/发现菜单 唯一消费者）；set_value 需要 Window，
        // 因此推迟到 effect 末尾再取当前活动窗口执行。
        cx.observe(&state, |this, state, cx| {
            let draft = state.update(cx, |s, _| s.take_draft());
            if let Some(DraftFill { topic, payload }) = draft {
                let topic_entity = this.topic.clone();
                let payload_entity = this.payload.clone();
                cx.defer(move |cx| {
                    let Some(handle) = cx.active_window() else {
                        return;
                    };
                    let _ = handle.update(cx, move |_, window, cx| {
                        if let Some(t) = topic {
                            topic_entity
                                .update(cx, |s, cx| s.set_value(t, window, cx));
                        }
                        // 空 payload 表示「只换主题」（发现菜单点击），保留当前消息内容
                        if !payload.is_empty() {
                            payload_entity
                                .update(cx, |s, cx| s.set_value(payload, window, cx));
                        }
                    });
                });
            }
            cx.notify();
        })
        .detach();

        // Enter 发布（submit_on_enter 使 Enter 产生 PressEnter；Shift+Enter 仍换行）
        cx.subscribe(&payload, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                this.do_publish(cx);
            }
        })
        .detach();

        Self {
            state,
            mqtt,
            topic,
            payload,
            hist_idx: None,
            hist_draft: None,
        }
    }

    fn do_publish(&mut self, cx: &mut Context<Self>) {
        let topic = self.topic.read(cx).value().trim().to_string();
        if topic.is_empty() {
            return;
        }
        // 未连接时不假装已发送：弹提示并停止（原版行为，且防止 echo 被误标记）
        if self.state.read(cx).conn != ConnState::Connected {
            cx.defer(move |cx| {
                let Some(handle) = cx.active_window() else {
                    return;
                };
                let _ = handle.update(cx, move |_, window, cx| {
                    window.open_alert_dialog(cx, move |alert, _, _| {
                        alert
                            .title("发布失败")
                            .description("未连接到 Broker，请先在「连接 → MQTT 连接」建立连接")
                    });
                });
            });
            return;
        }
        let payload = self.payload.read(cx).value().to_string();
        // delete_file 防误删：受保护目录本身直接拦截（与 mqtt_dash 发布前校验一致）
        if crate::commands::is_blocked_delete(&payload) {
            let target = crate::commands::delete_file_target(&payload).unwrap_or_default();
            log::warn!("delete_file 被拦截，目标在禁止清单: {target}");
            cx.defer(move |cx| {
                let Some(handle) = cx.active_window() else {
                    return;
                };
                let _ = handle.update(cx, move |_, window, cx| {
                    window.open_alert_dialog(cx, move |alert, _, _| {
                        alert
                            .title("禁止删除")
                            .description(format!("目标路径在禁止清单内，无法删除:\n{target}"))
                    });
                });
            });
            return;
        }
        let state = self.state.clone();
        let mqtt = self.mqtt.clone();

        state.update(cx, |s, cx| {
            // 回声：2s 内同 topic+payload 不入日志（仍照常发布，等价 mqtt_dash）
            let suppressed = s.echo.suppressed(&topic, &payload);
            s.echo.mark(&topic, &payload);
            mqtt.publish(topic.clone(), payload.clone());
            if !suppressed {
                s.push_entry(topic.clone(), payload.clone(), true);
            }
            if !payload.trim().is_empty() {
                s.push_payload_history(payload.clone());
            }
            s.topic_history = crate::store::add_topic(std::mem::take(&mut s.topic_history), &topic);
            if let Err(e) = crate::store::save_topic_history(
                std::path::Path::new("db/topic_history.json"),
                &s.topic_history,
            ) {
                log::warn!("保存主题历史失败: {e}");
            }
            // 自动订阅 {topic}/result（LRU 上限 50，超出退订最旧，防长期挂机累积）
            if s.subscribe_result {
                let (subscribe, unsubscribe) = s.auto_subscribe_result(&topic);
                if let Some(u) = unsubscribe {
                    mqtt.unsubscribe(u);
                }
                if let Some(t) = subscribe {
                    mqtt.subscribe(t, 0);
                }
            }
            cx.notify();
        });

        // 浏览游标复位
        self.hist_idx = None;
        self.hist_draft = None;
    }

    fn hist_prev(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.state.read(cx).payload_history.len();
        if len == 0 {
            return;
        }
        // payload_history[0] 为最新；首次 ↑ 进入最新，之后逐条向更旧移动
        let cur = match self.hist_idx {
            None => 0,
            Some(i) => (i + 1).min(len - 1),
        };
        if self.hist_idx.is_none() {
            self.hist_draft = Some(self.payload.read(cx).value().to_string());
        }
        let val = self.state.read(cx).payload_history[cur].clone();
        self.payload
            .update(cx, |s, cx| s.set_value(&val, window, cx));
        self.hist_idx = Some(cur);
    }

    fn hist_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.hist_idx else { return };
        if idx == 0 {
            // 回到草稿
            if let Some(d) = self.hist_draft.clone() {
                self.payload
                    .update(cx, |s, cx| s.set_value(&d, window, cx));
            }
            self.hist_idx = None;
            self.hist_draft = None;
            return;
        }
        let idx = idx - 1;
        let val = self.state.read(cx).payload_history[idx].clone();
        self.payload
            .update(cx, |s, cx| s.set_value(&val, window, cx));
        self.hist_idx = Some(idx);
    }
}

impl Render for PublishBarView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let topic_menu = self.topic.clone();
        let state_menu = self.state.clone();

        v_flex()
            .w_full()
            .h(px(96.))
            .px_2()
            .py_1()
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().colors.border)
            // 行 1：主题 + 发布/取消
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Label::new("主题"))
                    .child(
                        Input::new(&self.topic).small().cleanable(true).suffix(
                            Button::new("topic-history")
                                .ghost()
                                .xsmall()
                                .label("▼")
                                .dropdown_menu(move |menu, _, cx| {
                                    // 菜单打开时实时读取输入框与历史（输入即过滤）
                                    let q = topic_menu.read(cx).value().to_lowercase();
                                    let history: Vec<String> = {
                                        let s = state_menu.read(cx);
                                        s.topic_history
                                            .iter()
                                            .filter(|t| {
                                                q.is_empty() || t.to_lowercase().contains(&q)
                                            })
                                            .take(20)
                                            .cloned()
                                            .collect()
                                    };
                                    let mut menu = menu;
                                    if history.is_empty() {
                                        menu = menu.item(
                                            PopupMenuItem::new("（无历史）")
                                                .on_click(|_, _, _| {}),
                                        );
                                    } else {
                                        for t in history {
                                            let topic_box = topic_menu.clone();
                                            let value = t.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(t).on_click(
                                                    move |_, window, cx| {
                                                        topic_box.update(cx, |s, cx| {
                                                            s.set_value(
                                                                value.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ),
                                            );
                                        }
                                    }
                                    menu
                                }),
                        ),
                    )
                    .child(
                        Button::new("publish")
                            .primary()
                            .label("发布")
                            .disabled(
                                self.state.read(cx).conn != ConnState::Connected,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.do_publish(cx))),
                    )
                    .child(
                        // 只清空 payload，不取消任何流程——按钮名要诚实
                        Button::new("clear-payload").label("清空").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.payload.update(cx, |s, cx| {
                                    s.set_value("", window, cx);
                                });
                                this.hist_idx = None;
                                this.hist_draft = None;
                            },
                        )),
                    ),
            )
            // 行 2：payload + 历史按钮
            .child(
                h_flex()
                    .gap_1()
                    .items_start()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                Button::new("hist-prev")
                                    .ghost()
                                    .xsmall()
                                    .label("↑")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.hist_prev(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("hist-next")
                                    .ghost()
                                    .xsmall()
                                    .label("↓")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.hist_next(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Textarea::new(&self.payload).small().h(px(56.))),
                    ),
            )
    }
}
