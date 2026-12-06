//! 底部发布栏：主题输入（带历史下拉）+ 载荷输入（多行）+ 发布/清空按钮。
//!
//! 照搬原 gpui 版布局：上行「主题 + 输入框 + ▼历史 + 发布 + 清空」，
//! 下行「↑/↓ 历史 + 载荷文本域」。
//!
//! 与原版的差异：cpui 的多行输入框里回车是换行，无法同时做到「回车发布」，
//! 因此发布改为「Ctrl+Enter 发布」+ 发布按钮。

use crate::bridge::MqttHandle;
use crate::state::{AppState, ConnState, DraftFill};
use cpui::{IconName, Ui};

pub struct PublishBarView {
    /// 发布主题草稿
    pub topic: String,
    /// 发布载荷草稿
    pub payload: String,
    /// ↑/↓ 历史浏览游标（None=不在浏览模式）
    pub hist_idx: Option<usize>,
    /// 进入浏览模式前的草稿
    pub hist_draft: Option<String>,
}

impl Default for PublishBarView {
    fn default() -> Self {
        Self {
            topic: String::new(),
            payload: String::new(),
            hist_idx: None,
            hist_draft: None,
        }
    }
}

impl PublishBarView {
    pub fn new() -> Self {
        Self::default()
    }

    /// 取历史中的上一条（更旧）载荷。
    fn hist_prev(&mut self, state: &AppState, payload: &mut String) {
        let len = state.payload_history.len();
        if len == 0 {
            return;
        }
        // payload_history[0] 为最新；首次 ↑ 进入最新，之后逐条向更旧移动
        let cur = match self.hist_idx {
            None => 0,
            Some(i) => (i + 1).min(len - 1),
        };
        if self.hist_idx.is_none() {
            self.hist_draft = Some(payload.clone());
        }
        *payload = state.payload_history[cur].clone();
        self.hist_idx = Some(cur);
    }

    /// 取历史中的下一条（更新）载荷；到底回到草稿。
    fn hist_next(&mut self, state: &AppState, payload: &mut String) {
        let Some(idx) = self.hist_idx else { return };
        if idx == 0 {
            // 回到草稿
            if let Some(d) = self.hist_draft.clone() {
                *payload = d;
            }
            self.hist_idx = None;
            self.hist_draft = None;
            return;
        }
        let idx = idx - 1;
        *payload = state.payload_history[idx].clone();
        self.hist_idx = Some(idx);
    }
}

/// 执行发布：与原版一致（未连接拦截、delete_file 拦截、回声抑制、历史落盘、
/// 自动订阅 {topic}/result）。
pub fn do_publish(
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    topic: &str,
    payload: &str,
    ui: &mut Ui<'_>,
) {
    let topic = topic.trim().to_string();
    if topic.is_empty() {
        return;
    }
    // 未连接时不假装已发送：弹提示并停止（防止 echo 被误标记）
    if state.conn != ConnState::Connected {
        ui.alert_dialog("publish_failed", "发布失败")
            .description("未连接到 Broker，请先在「连接 → MQTT 连接」建立连接")
            .confirm("知道了");
        return;
    }
    // delete_file 防误删：受保护目录本身直接拦截（与 mqtt_dash 发布前校验一致）
    if crate::commands::is_blocked_delete(payload) {
        let target = crate::commands::delete_file_target(payload).unwrap_or_default();
        log::warn!("delete_file 被拦截，目标在禁止清单: {target}");
        ui.alert_dialog("blocked_delete", "禁止删除")
            .description(format!("目标路径在禁止清单内，无法删除:\n{target}"))
            .confirm("知道了");
        return;
    }

    // 回声：2s 内同 topic+payload 不入日志（仍照常发布，等价 mqtt_dash）
    let suppressed = state.echo.suppressed(&topic, payload);
    state.echo.mark(&topic, payload);
    mqtt.publish(topic.clone(), payload.to_string());
    if !suppressed {
        state.push_entry(topic.clone(), payload.to_string(), true);
    }
    if !payload.trim().is_empty() {
        state.push_payload_history(payload.to_string());
    }
    state.topic_history = crate::store::add_topic(std::mem::take(&mut state.topic_history), &topic);
    if let Err(e) = crate::store::save_topic_history(
        std::path::Path::new("db/topic_history.json"),
        &state.topic_history,
    ) {
        log::warn!("保存主题历史失败: {e}");
    }
    // 自动订阅 {topic}/result（LRU 上限 50，超出退订最旧，防长期挂机累积）
    if state.subscribe_result {
        let (subscribe, unsubscribe) = state.auto_subscribe_result(&topic);
        if let Some(u) = unsubscribe {
            mqtt.unsubscribe(u);
        }
        if let Some(s) = subscribe {
            mqtt.subscribe(s, 0);
        }
    }
}

pub fn render(
    view: &mut PublishBarView,
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    ui: &mut Ui<'_>,
) {
    let t = ui.theme();
    let border = t.border;
    let surface = t.surface;
    let muted = t.muted_foreground;

    // 草稿填充（命令面板/发现菜单 唯一消费者）：空 payload 表示「只换主题」
    if let Some(DraftFill { topic, payload }) = state.draft.take() {
        if let Some(tp) = topic {
            view.topic = tp;
        }
        if !payload.is_empty() {
            view.payload = payload;
        }
    }

    let mut topic = view.topic.clone();
    let mut payload = view.payload.clone();
    let connected = state.conn == ConnState::Connected;

    ui.column().w_fill().children(|ui| {
        // 上边框：原版是 border_t_1，这里用一条分隔线
        ui.container(cpui::Style::row().w_fill().h(1.0).bg(border));
        ui.column()
            .w_fill()
            // 行1(32) + 间距(4) + 载荷框(64) + 上下留白(8) = 108
            .h(108.0)
            .px(8.0)
            .py(4.0)
            .gap(4.0)
            .bg(surface)
            .children(|ui| {
                // 行 1：主题 + 历史 + 发布 + 清空
                ui
                    .row()
                    .w_fill()
                    .gap(8.0)
                    .items_center()
                    .children(|ui| {
                    ui.text("主题").text_color(muted);
                    // 主题框撑满整行（原版 gpui 的输入框就是撑满的），占位符也是「主题」
                    let topic_input = ui
                        .text_input(&mut topic)
                        .small()
                        .w_fill()
                        .placeholder("主题");
                    if topic_input.changed() {
                        view.topic = topic.clone();
                    }
                    // 主题历史下拉（输入即过滤，最多 20 条）
                    // cpui 的输入框没有 suffix 按钮位，这里用独立的小箭头按钮（cpui 自身的惯例）
                    let (_, hist_btn) = ui
                        .row()
                        .w(24.0)
                        .h(24.0)
                        .items_center()
                        .justify_center()
                        .children_with_response(|ui| {
                            ui.icon(IconName::ChevronDown);
                        });
                    ui.tooltip(&hist_btn, "主题历史");
                    let q = topic.to_lowercase();
                    let history: Vec<String> = state
                        .topic_history
                        .iter()
                        .filter(|t| q.is_empty() || t.to_lowercase().contains(&q))
                        .take(20)
                        .cloned()
                        .collect();
                    ui.dropdown_menu(&hist_btn).children(|ui| {
                        if history.is_empty() {
                            ui.menu_item("（无历史）");
                            return;
                        }
                        for item in history {
                            if ui.menu_item(item.clone()).clicked() {
                                view.topic = item.clone();
                                topic = item;
                            }
                        }
                    });

                    let publish_btn = ui.button("发布").primary().disabled(!connected).response();
                    if publish_btn.clicked() {
                        do_publish(state, mqtt, &topic, &payload, ui);
                        view.hist_idx = None;
                        view.hist_draft = None;
                    }
                    // 只清空 payload，不取消任何流程——按钮名要诚实
                    // 尺寸与「发布」一致（原版两个按钮都是默认尺寸）
                    if ui.button("清空").clicked() {
                        payload.clear();
                        view.payload.clear();
                        view.hist_idx = None;
                        view.hist_draft = None;
                    }
                    });
                // 行 2：历史按钮 + 载荷（行必须占满，否则载荷输入框的 w_fill 会塌成 0 宽）
                ui.row().w_fill().gap(4.0).items_start().children(|ui| {
                    ui.column().gap(4.0).children(|ui| {
                        if ui.button("↑").ghost().small().clicked() {
                            view.hist_prev(state, &mut payload);
                            view.payload = payload.clone();
                        }
                        if ui.button("↓").ghost().small().clicked() {
                            view.hist_next(state, &mut payload);
                            view.payload = payload.clone();
                        }
                    });
                    // 4 行文本域（原版 gpui 的 Textarea 高 56px，这里给到 ~64px）
                    let payload_input = ui
                        .text_input(&mut payload)
                        .small()
                        .multiline(4)
                        .w_fill()
                        .placeholder("消息内容（Ctrl+Enter 发布）");
                    if payload_input.changed() {
                        view.payload = payload.clone();
                    }
                });
            });
    });
}