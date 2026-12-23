//! 底部发布栏：主题输入（带历史下拉）+ 载荷输入（多行）+ 发布/清空按钮。
//!
//! 照搬原 gpui 版布局：上行「主题 + 输入框 + ▼历史 + 发布 + 清空」，
//! 下行「↑/↓ 历史 + 载荷文本域」。
//!
//! 键盘：载荷框内「回车发布，Ctrl+Enter 换行」。cpui 的多行输入框默认把所有
//! Enter（含 Ctrl+Enter）都插入换行。载荷框聚焦且按下单独回车时：
//! - 常规（该帧没有同时输入文本）：这一帧把输入框临时标为 read_only，多行布局
//!   不变，Enter 被 editor 跳过（不插换行），再触发发布；
//! - 同帧还带着输入（快速连打/粘贴与回车合并到一帧）：正常多行渲染后，从文本
//!   差异里删掉回车插入的换行再发布（见 `strip_inserted_enters`）。
//!
//! Ctrl+Enter 等带修饰键的 Enter 仍走 cpui 默认的多行行为插入换行。

use crate::bridge::MqttHandle;
use crate::state::{AppState, ConnState, DraftFill};
use cpui::{Font, IconName, Key, KeyCode, Shortcut, Ui};

/// 发布被拦截时需要弹窗告知的原因。
///
/// 实际弹窗由 `DialogsView` 每帧声明并渲染（cpui 的 dialog 必须每帧声明，
/// 不能只在触发那一帧调用一次）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublishNotice {
    /// 主题为空
    EmptyTopic,
    /// 消息内容为空（含全空白）
    EmptyPayload,
    /// 未连接 Broker
    NotConnected,
    /// 主题 + 内容超过单包上限（rumqttc 超限会判错并断线重连，提前拦截）
    TooLarge,
    /// delete_file 目标在禁止清单内
    BlockedDelete(String),
}

/// 发布前输入校验（与原版 mqtt_dash 的校验顺序一致：先主题、再消息内容）。
pub fn validate_publish_input(topic: &str, payload: &str) -> Option<PublishNotice> {
    if topic.trim().is_empty() {
        return Some(PublishNotice::EmptyTopic);
    }
    if payload.trim().is_empty() {
        return Some(PublishNotice::EmptyPayload);
    }
    // +64 预留长度前缀/固定头等开销：超过 worker 的包上限会触发 eventloop 报错断线
    if topic.len() + payload.len() + 64 > crate::mqtt_worker::MAX_PACKET_BYTES {
        return Some(PublishNotice::TooLarge);
    }
    None
}

#[derive(Default)]
pub struct PublishBarView {
    /// 发布主题草稿
    pub topic: String,
    /// 发布载荷草稿
    pub payload: String,
    /// ↑/↓ 历史浏览游标（None=不在浏览模式）
    pub hist_idx: Option<usize>,
    /// 进入浏览模式前的草稿
    pub hist_draft: Option<String>,
    /// 待由 RootApp 转交 DialogsView 打开的提示
    pub pending_notice: Option<PublishNotice>,
    /// 上一帧载荷输入框是否聚焦（判断本帧回车是否应触发发布）
    payload_focused: bool,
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
///
/// 被拦截时返回对应提示，由调用方交给 `DialogsView` 弹窗；其余情况返回 `None`。
pub fn do_publish(
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    topic: &str,
    payload: &str,
) -> Option<PublishNotice> {
    let topic = topic.trim().to_string();
    if let Some(notice) = validate_publish_input(&topic, payload) {
        return Some(notice);
    }
    // 未连接时不假装已发送：弹提示并停止（防止 echo 被误标记）
    if state.conn != ConnState::Connected {
        return Some(PublishNotice::NotConnected);
    }
    // delete_file 防误删：受保护目录本身直接拦截（与 mqtt_dash 发布前校验一致）
    if crate::commands::is_blocked_delete(payload) {
        let target = crate::commands::delete_file_target(payload).unwrap_or_default();
        log::warn!("delete_file 被拦截，目标在禁止清单: {target}");
        return Some(PublishNotice::BlockedDelete(target));
    }

    // 回声：2s 内同 topic+payload 不入日志（仍照常发布，等价 mqtt_dash）
    let suppressed = state.echo.suppressed(&topic, payload);
    state.echo.mark(&topic, payload);
    mqtt.publish(topic.clone(), payload.to_string());
    // 手动向厂别主题发 cmd:hello：解除该厂别的自动 hello 响应抑制（对齐 mqtt_dash）
    state.discovery.release_auto_hello(&topic, payload);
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
    None
}

/// 载荷文本域的排版参数（与 cpui `text_input` 的 small 多行输入公式一致）：
/// 返回 (单行文字高, 上下内边距, 行距)。
fn payload_metrics(ui: &mut Ui<'_>) -> (f32, f32, f32) {
    let t = ui.theme();
    let m = ui.font_system().metrics(Font::ui(t.font_size_sm));
    let line = (m.ascent + m.descent).ceil();
    let pad_y = ((t.control_height_sm - line) / 2.0).max(2.0);
    let advance = (t.font_size_sm * 1.5).max(line).round();
    (line, pad_y, advance)
}

/// 发布栏最小高度：4 行载荷框完整显示（不含上方拖动分隔条）。
///
/// 根布局把它作为分隔条的下限，避免把发布栏拖到内容被裁剪。
pub fn min_height(ui: &mut Ui<'_>) -> f32 {
    let t = ui.theme();
    let (line, pad_y, advance) = payload_metrics(ui);
    let input_h = line + advance * 3.0 + 2.0 * pad_y;
    // 上下内边距 4×2 + 行1（默认尺寸按钮 control_height）+ 行间距 4
    8.0 + t.control_height + 4.0 + input_h
}

/// 是否是不带任何修饰键的 Enter（回车发布）。
///
/// Ctrl+Enter（换行）、Shift+Enter 等带修饰键的 Enter 不算，仍交给多行输入框插入换行。
fn is_plain_enter(shortcut: &Shortcut) -> bool {
    shortcut.key == KeyCode::Named(Key::Enter)
        && !shortcut.mods.ctrl
        && !shortcut.mods.alt
        && !shortcut.mods.shift
        && !shortcut.mods.cmd
}

/// 输入文本与回车合并到同一帧时的兜底：这一帧按正常多行渲染（不切换布局），
/// 再从 before→after 的差异片段末尾删掉回车插入的 `\n`（最多 `enters` 个，
/// 保留输入文本自身的换行）。
fn strip_inserted_enters(before: &str, after: &str, enters: usize) -> String {
    if enters == 0 || before == after {
        return after.to_string();
    }
    let (b, a) = (before.as_bytes(), after.as_bytes());
    let mut prefix = 0;
    while prefix < b.len() && prefix < a.len() && b[prefix] == a[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!before.is_char_boundary(prefix) || !after.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let max_suffix = b.len().min(a.len()) - prefix;
    let mut suffix = 0;
    while suffix < max_suffix && b[b.len() - 1 - suffix] == a[a.len() - 1 - suffix] {
        suffix += 1;
    }
    while suffix > 0
        && (!before.is_char_boundary(b.len() - suffix)
            || !after.is_char_boundary(a.len() - suffix))
    {
        suffix -= 1;
    }
    let end = a.len() - suffix;
    let mut cut = 0;
    for &ch in a[prefix..end].iter().rev() {
        if cut < enters && ch == b'\n' {
            cut += 1;
        } else {
            break;
        }
    }
    let mut out = String::with_capacity(after.len() - cut);
    out.push_str(&after[..end - cut]);
    out.push_str(&after[end..]);
    out
}

pub fn render(
    view: &mut PublishBarView,
    state: &mut AppState,
    mqtt: &mut MqttHandle,
    pane_height: f32,
    ui: &mut Ui<'_>,
) {
    let t = ui.theme();
    let surface = t.surface;
    let muted = t.muted_foreground;

    // 载荷框行数随发布栏高度伸缩：4 行起，向上拖高分隔条时多显示几行，
    // 向下拖动则回到 4 行（根布局保证不会低于 min_height）。
    let (line, pad_y, advance) = payload_metrics(ui);
    let chrome_h = 8.0 + t.control_height + 4.0;
    let avail = (pane_height - chrome_h - line - 2.0 * pad_y).max(0.0);
    let rows = ((avail / advance).floor() as u32 + 1).clamp(4, 24);

    // 草稿填充（命令面板/发现菜单 唯一消费者）：空 payload 表示「只换主题」
    if let Some(DraftFill { topic, payload }) = state.draft.take() {
        if let Some(tp) = topic {
            view.topic = tp;
        }
        if !payload.is_empty() {
            view.payload = payload;
        }
    }

    // 用 take 把草稿挪进局部变量（渲染完再写回），避免每帧克隆整份 payload
    let mut topic = std::mem::take(&mut view.topic);
    let mut payload = std::mem::take(&mut view.payload);
    let connected = state.conn == ConnState::Connected;
    // 行1 的「主题」标签与行2 的 ↑/↓ 按钮列占同一左列：
    // 标签宽 label_w + 间距 8，按钮列宽 (label_w + 4) + 间距 4 = 同样起点，
    // 这样上下两个输入框（主题框与消息内容框）的左边缘严格对齐。
    let label_w = ui
        .font_system()
        .measure(Font::ui(t.font_size), "主题")
        .ceil();

    // 高度由上方可拖动分隔条决定（根布局传入），这里撑满整块 pane；
    // 上边框由分隔条绘制，不再单独画一条线。
    ui.column()
        .w_fill()
        .h_fill()
        .px(8.0)
        .py(4.0)
        .gap(4.0)
        .bg(surface)
        .children(|ui| {
            // 行 1：主题 + 历史 + 发布 + 清空
            ui.row()
                .w_fill()
                .gap(8.0)
                .items_center()
                .children(|ui| {
                    ui.row()
                        .w(label_w)
                        .items_center()
                        .children(|ui| {
                            ui.text("主题").text_color(muted);
                        });
                    // 主题框撑满整行（原版 gpui 的输入框就是撑满的），占位符也是「主题」
                    let topic_theme = crate::theme::input_theme(ui.theme());
                    let topic_input = ui.with_theme(topic_theme, |ui| {
                        ui.text_input(&mut topic)
                            .small()
                            .w_fill()
                            .placeholder("输入或选择主题")
                            .response()
                    });
                    // 输入框直接改局部 topic，渲染结束统一写回 view（见函数末尾）
                    let _ = topic_input.changed();
                    // 主题历史下拉（输入即过滤，最多 20 条）
                    // cpui 的输入框没有 suffix 按钮位，这里用独立的小箭头按钮（cpui 自身的惯例）
                    let hist_btn = ui
                        .button("主题历史")
                        .icon(IconName::ChevronDown)
                        .outline()
                        .small()
                        .icon_only()
                        .tooltip("主题历史")
                        .response();
                    // 历史过滤只在下拉打开时才做（cpui 的 dropdown_menu children 打开前不执行）
                    ui.dropdown_menu(&hist_btn).children(|ui| {
                        let q = topic.to_lowercase();
                        let history: Vec<String> = state
                            .topic_history
                            .iter()
                            .filter(|t| q.is_empty() || t.to_lowercase().contains(&q))
                            .take(20)
                            .cloned()
                            .collect();
                        if history.is_empty() {
                            ui.menu_item("（无历史）").disabled(true);
                            return;
                        }
                        for item in history {
                            if ui.menu_item(item.clone()).clicked() {
                                topic = item;
                            }
                        }
                    });

                    // 未连接时用中性（非主色）按钮：主按钮禁用态是淡化的主色底，
                    // 亮色主题下白字对比度太低；中性按钮的 disabled 才是可读的灰。
                    let publish = if connected {
                        ui.button("发布").primary()
                    } else {
                        ui.button("发布")
                    };
                    let publish_btn = publish.disabled(!connected).response();
                    if publish_btn.clicked() {
                        if let Some(notice) = do_publish(state, mqtt, &topic, &payload) {
                            view.pending_notice = Some(notice);
                        }
                        view.hist_idx = None;
                        view.hist_draft = None;
                    }
                    // 只清空 payload，不取消任何流程——按钮名要诚实
                    // 尺寸与「发布」一致（原版两个按钮都是默认尺寸）
                    if ui.button("清空").clicked() {
                        payload.clear();
                        view.hist_idx = None;
                        view.hist_draft = None;
                    }
                });
            // 行 2：历史按钮 + 载荷（行必须占满，否则载荷输入框的 w_fill 会塌成 0 宽）
            ui.row().w_fill().gap(4.0).items_start().children(|ui| {
                // 宽度与行1 的「主题」标签列对齐（见 label_w 注释）
                ui.column().w(label_w + 4.0).gap(4.0).children(|ui| {
                    if ui
                        .button("上一条历史")
                        .icon(IconName::ArrowUp)
                        .outline()
                        .small()
                        .icon_only()
                        .tooltip("上一条历史载荷")
                        .clicked()
                    {
                        view.hist_prev(state, &mut payload);
                    }
                    if ui
                        .button("下一条历史")
                        .icon(IconName::ArrowDown)
                        .outline()
                        .small()
                        .icon_only()
                        .tooltip("下一条历史载荷")
                        .clicked()
                    {
                        view.hist_next(state, &mut payload);
                    }
                });
                // 载荷文本域：行数随发布栏高度伸缩（至少 4 行）
                // 回车发布 / Ctrl+Enter 换行（见模块文档）：
                let plain_enters = ui
                    .input()
                    .shortcuts
                    .iter()
                    .filter(|s| is_plain_enter(s))
                    .count();
                let has_typed = !ui.input().text.is_empty();
                let any_enter = view.payload_focused && plain_enters > 0;
                // 常规回车：read_only 让 editor 跳过 Enter（不插换行），多行布局保持不变；
                // 同帧还有文本输入时改走差异兜底（正常渲染后再删回车换行）。
                let swallow_enter = any_enter && !has_typed;
                let fallback_enter = any_enter && has_typed;
                let payload_before = if fallback_enter {
                    payload.clone()
                } else {
                    String::new()
                };
                let payload_theme = crate::theme::input_theme(ui.theme());
                let payload_response = ui.with_theme(payload_theme, |ui| {
                    let mut payload_input = ui
                        .text_input(&mut payload)
                        .small()
                        .multiline(rows)
                        .w_fill()
                        .placeholder("消息内容（回车发布，Ctrl+Enter 换行）");
                    if swallow_enter {
                        payload_input = payload_input.read_only();
                    }
                    payload_input.response()
                });
                let payload_has_focus = payload_response.focused();
                let _ = payload_response.changed();
                view.payload_focused = payload_has_focus;
                if payload_has_focus && fallback_enter {
                    payload =
                        strip_inserted_enters(&payload_before, &payload, plain_enters);
                }
                if payload_has_focus && (swallow_enter || fallback_enter) {
                    if let Some(notice) = do_publish(state, mqtt, &topic, &payload) {
                        view.pending_notice = Some(notice);
                    }
                    view.hist_idx = None;
                    view.hist_draft = None;
                }
            });
        });
    // 写回草稿（与 take 配对）
    view.topic = topic;
    view.payload = payload;
}

#[cfg(test)]
mod tests {
    use super::{
        is_plain_enter, strip_inserted_enters, validate_publish_input, PublishNotice,
    };
    use cpui::{Key, Shortcut};

    #[test]
    fn publish_validation_checks_topic_then_payload() {
        assert_eq!(
            validate_publish_input("", "payload"),
            Some(PublishNotice::EmptyTopic)
        );
        assert_eq!(
            validate_publish_input("   ", "payload"),
            Some(PublishNotice::EmptyTopic)
        );
        // 主题与内容都空时优先提示主题
        assert_eq!(
            validate_publish_input("", ""),
            Some(PublishNotice::EmptyTopic)
        );
        assert_eq!(
            validate_publish_input("cmd/request", ""),
            Some(PublishNotice::EmptyPayload)
        );
        assert_eq!(
            validate_publish_input("cmd/request", " \n\t "),
            Some(PublishNotice::EmptyPayload)
        );
        assert_eq!(validate_publish_input("t", "p"), None);
    }

    #[test]
    fn publish_validation_rejects_packet_over_limit() {
        // 单包超过 worker 的包大小上限：提前拦截，避免发出去后把连接打断
        let big = "a".repeat(crate::mqtt_worker::MAX_PACKET_BYTES);
        assert_eq!(
            validate_publish_input("t", &big),
            Some(PublishNotice::TooLarge)
        );
        // 上限以内正常放行
        let ok = "a".repeat(crate::mqtt_worker::MAX_PACKET_BYTES - 128);
        assert_eq!(validate_publish_input("t", &ok), None);
    }

    #[test]
    fn plain_enter_only_matches_unmodified_enter() {
        assert!(is_plain_enter(&Shortcut::new(Key::Enter)));
        assert!(!is_plain_enter(&Shortcut::new(Key::Enter).ctrl()));
        assert!(!is_plain_enter(&Shortcut::new(Key::Enter).shift()));
        assert!(!is_plain_enter(&Shortcut::new(Key::Enter).alt()));
        assert!(!is_plain_enter(&Shortcut::new(Key::Enter).ctrl().shift()));
        assert!(!is_plain_enter(&Shortcut::new('a')));
    }

    #[test]
    fn strip_inserted_enters_removes_only_the_enter_newline() {
        // 末尾输入后按回车
        assert_eq!(strip_inserted_enters("hello", "hello\n", 1), "hello");
        // 光标在中间时插入粘贴文本，再回车
        assert_eq!(
            strip_inserted_enters("abc", "ax\ny\nbc", 1),
            "ax\nybc"
        );
        // 粘贴文本自身以换行结尾：只删回车带来的那一个
        assert_eq!(
            strip_inserted_enters("ab", "ax\ny\n\nb", 1),
            "ax\ny\nb"
        );
        // 没有差异或没有回车时原样返回
        assert_eq!(strip_inserted_enters("same", "same", 1), "same");
        assert_eq!(strip_inserted_enters("a", "a\n", 0), "a\n");
    }
}