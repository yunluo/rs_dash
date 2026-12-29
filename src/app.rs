//! 应用根视图：自绘标题栏、菜单栏、主体（命令面板 + 消息日志 + 发布栏）、状态栏。
//!
//! cpui 是即时模式：没有 View/Entity 树，`RootApp` 持有全部状态，
//! 每帧由 `ui()` 把界面重新描述一遍。

use crate::bridge::{MqttEvent, MqttHandle};
use crate::state::AppState;
use crate::widgets::{
    command_panel, dialogs, message_log, publish_bar, status_bar, topic_search,
};
use cpui::{App, AppControl, IconName, Key, Shortcut, Ui};
use std::sync::mpsc::Receiver;

// 全局动作（快捷键绑定在 `Options::keymap` 上）。
cpui::actions! {
    pub enum Action {
        FocusSearch = "focus-search",
        ToggleFullscreen = "toggle-fullscreen",
        OpenTopicSearch = "open-topic-search",
        ScrollLogHome = "scroll-log-home",
        ScrollLogEnd = "scroll-log-end",
        ScrollLogPageUp = "scroll-log-page-up",
        ScrollLogPageDown = "scroll-log-page-down",
    }
}

/// 桥线程 → UI 的批次队列容量（有界；满时桥线程阻塞形成背压）
const BRIDGE_BATCHES: usize = 4;
/// 单次 update 最多消化的批次数（每批 ≤256 条）：洪峰时分帧消化，避免界面卡死
const MAX_BATCHES_PER_UPDATE: usize = 8;

pub struct RootApp {
    pub state: AppState,
    pub mqtt: MqttHandle,
    pub log: message_log::MessageLogView,
    pub panel: command_panel::CommandPanelView,
    pub publish: publish_bar::PublishBarView,
    pub status: status_bar::StatusBarView,
    pub search: topic_search::TopicSearchView,
    pub dialogs: dialogs::DialogsView,
    /// 当前生效的主题名（切换时先记在这里，下一帧统一应用）
    pub applied_theme: String,
    /// 发布栏高度（消息日志与发布栏之间的分隔条拖动结果；0=尚未初始化）
    publish_height: f32,
    /// 后台事件（MQTT / 软件 ID 清单）→ UI 的原始通道
    events: Option<async_channel::Receiver<MqttEvent>>,
    /// 事件桥线程 → UI 的批次通道
    batches: Option<Receiver<Vec<MqttEvent>>>,
    /// 后台事件到达时的唤醒器（积压时预约下一帧继续消化）
    waker: Option<cpui::Waker>,
    bridge_started: bool,
    fullscreen: bool,
    /// 菜单「全屏显示/退出全屏」的切换请求，下一帧帧首应用
    pending_fullscreen: Option<bool>,
    /// 布局采用的全屏状态。`set_fullscreen` 是「帧后才生效」的请求：
    /// 等窗口尺寸真的变化（第一帧 resize 到达）才翻转，让标题栏显隐、
    /// 分栏高度与窗口几何始终处于同一状态，进入/退出的过渡帧不再错位
    visual_fullscreen: bool,
    /// 上一帧的窗口逻辑尺寸（用于观察 resize 到达）
    last_win_size: Option<(f32, f32)>,
    /// 上一帧输入里是否按着 F11：winit 的按键重复（按住不放 ~30Hz 连发
    /// Pressed 事件）会被 cpui 当成新的按下，不做边沿检测会反复切换全屏
    f11_was_down: bool,
    /// 最近一次写盘的窗口/界面状态（db/ui_state.json）
    last_saved_ui: crate::store::UiState,
    /// 上次检查/写盘时间（节流到约 1s 一次）
    last_save_at: Option<std::time::Instant>,
    /// 上次主题历史写盘时间（发布置脏后按 1s 节流落盘）
    last_topic_save_at: Option<std::time::Instant>,
    /// 启动时恢复的最大化状态，首帧应用一次
    pending_maximized: bool,
}

impl RootApp {
    pub fn new(
        state: AppState,
        mqtt: MqttHandle,
        events: async_channel::Receiver<MqttEvent>,
    ) -> Self {
        Self {
            state,
            mqtt,
            log: message_log::MessageLogView::new(),
            panel: command_panel::CommandPanelView::new(),
            publish: publish_bar::PublishBarView::new(),
            status: status_bar::StatusBarView::new(),
            search: topic_search::TopicSearchView::new(),
            dialogs: dialogs::DialogsView::default(),
            applied_theme: String::new(),
            publish_height: 0.0,
            events: Some(events),
            batches: None,
            waker: None,
            bridge_started: false,
            fullscreen: false,
            pending_fullscreen: None,
            visual_fullscreen: false,
            last_win_size: None,
            f11_was_down: false,
            last_saved_ui: crate::store::UiState::default(),
            last_save_at: None,
            last_topic_save_at: None,
            pending_maximized: false,
        }
    }

    /// 恢复上次保存的窗口/界面状态（main 启动时调用）
    pub fn restore_ui_state(&mut self, state: crate::store::UiState) {
        self.log.font_size = state.log_font_size;
        self.publish_height = state.publish_height.unwrap_or(0.0);
        self.pending_maximized = state.maximized;
        self.last_saved_ui = state;
    }

    /// 采集当前窗口/界面状态；最大化/全屏时保留上次还原态的宽高与位置
    /// （全屏时窗口尺寸是屏幕尺寸、位置是 0,0，写入会把下次启动窗口撑满屏幕）
    fn capture_ui_state(&self, ui: &Ui<'_>) -> crate::store::UiState {
        let (w, h) = ui.window_size();
        let maximized = ui.window_maximized();
        let mut saved = self.last_saved_ui.clone();
        // 全屏（含已请求退出、窗口还没恢复的过渡帧）不采集几何：
        // 此刻窗口尺寸是屏幕尺寸、位置是 0,0，写入会把下次启动窗口撑满屏幕
        if !self.fullscreen && !self.visual_fullscreen {
            if !maximized {
                if w.is_finite() && w >= 1.0 {
                    saved.width = w.clamp(crate::store::UiState::MIN_WIDTH, 10000.0);
                }
                if h.is_finite() && h >= 1.0 {
                    saved.height = h.clamp(crate::store::UiState::MIN_HEIGHT, 10000.0);
                }
                if let Some((x, y)) = ui.window_position() {
                    if x.is_finite() && y.is_finite() {
                        saved.x = Some(x);
                        saved.y = Some(y);
                    }
                }
            }
            saved.maximized = maximized;
        }
        saved.log_font_size = self.log.font_size.clamp(8.0, 24.0);
        saved.publish_height = (self.publish_height > 0.0).then_some(self.publish_height);
        saved
    }

    /// 切换全屏：进入前先保存当前窗口几何（避免全屏尺寸污染 ui_state），
    /// 退出后由常规自动保存/关闭保存写回还原态。
    fn apply_fullscreen(&mut self, ui: &mut Ui<'_>, on: bool) {
        if self.fullscreen == on {
            return;
        }
        if on {
            self.save_ui_state_now(ui);
        }
        self.fullscreen = on;
        ui.set_fullscreen(on);
    }

    fn save_ui_state_now(&mut self, ui: &Ui<'_>) {
        let state = self.capture_ui_state(ui);
        if state != self.last_saved_ui {
            if let Err(e) = state.save(std::path::Path::new("db/ui_state.json")) {
                log::warn!("保存窗口状态失败: {e}");
            } else {
                self.last_saved_ui = state;
            }
        }
    }

    /// 空闲每秒一帧时检查一次，有变化才写盘（拖动/缩放期间也不会频繁落盘）
    fn maybe_save_ui_state(&mut self, ui: &Ui<'_>) {
        let now = std::time::Instant::now();
        match self.last_save_at {
            None => {
                self.last_save_at = Some(now);
                return;
            }
            Some(t) if now.duration_since(t) < std::time::Duration::from_secs(1) => return,
            _ => {}
        }
        self.last_save_at = Some(now);
        self.save_ui_state_now(ui);
    }

    /// 主题历史立即落盘（节流到期 / 退出前 flush 共用）
    fn flush_topic_history(&mut self) {
        if !self.state.topic_history_dirty {
            return;
        }
        self.state.topic_history_dirty = false;
        self.last_topic_save_at = Some(std::time::Instant::now());
        if let Err(e) = crate::store::save_topic_history(
            std::path::Path::new("db/topic_history.json"),
            &self.state.topic_history,
        ) {
            log::warn!("保存主题历史失败: {e}");
        }
    }

    /// 主题历史：发布只置脏（publish_bar::do_publish），这里按 1s 节流统一落盘
    fn maybe_save_topic_history(&mut self) {
        if !self.state.topic_history_dirty {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(t) = self.last_topic_save_at {
            if now.duration_since(t) < std::time::Duration::from_secs(1) {
                return;
            }
        }
        self.flush_topic_history();
    }

    /// 把发布/重发提示转成对话框层状态（由 dialogs::render 每帧声明）
    fn route_publish_notice(&mut self, notice: publish_bar::PublishNotice) {
        use publish_bar::PublishNotice as N;
        match notice {
            N::EmptyTopic => {
                self.dialogs.publish_notice =
                    Some(("提示".to_string(), "请输入要发布的主题".to_string()));
                self.dialogs.pending_open = Some("publish_failed");
            }
            N::EmptyPayload => {
                self.dialogs.publish_notice =
                    Some(("提示".to_string(), "请输入要发送的消息内容".to_string()));
                self.dialogs.pending_open = Some("publish_failed");
            }
            N::NotConnected => {
                self.dialogs.publish_notice = Some((
                    "发布失败".to_string(),
                    "未连接到 Broker，请先在「连接 → MQTT 连接」建立连接".to_string(),
                ));
                self.dialogs.pending_open = Some("publish_failed");
            }
            N::TooLarge => {
                self.dialogs.publish_notice = Some((
                    "发布失败".to_string(),
                    format!(
                        "消息过大：主题与内容总大小超过 {} KB 上限，请缩小后再发布",
                        crate::mqtt_worker::MAX_PACKET_BYTES / 1024
                    ),
                ));
                self.dialogs.pending_open = Some("publish_failed");
            }
            N::BlockedDelete(target) => {
                self.dialogs.blocked_delete = Some(target);
                self.dialogs.pending_open = Some("blocked_delete");
            }
        }
    }

    /// 启动事件桥：后台线程把异步通道里的事件搬到同步通道，并唤醒 UI。
    fn ensure_bridge(&mut self, app: &mut AppControl<'_>) {
        if self.bridge_started {
            return;
        }
        let Some(async_rx) = self.events.take() else {
            return;
        };
        self.bridge_started = true;
        // 桥队列必须**有界**：队列满时桥线程阻塞在 send，async 有界通道（1024）
        // 才会真正积压并把背压经 ev_tx.send().await 传回 MQTT 线程；否则桥线程
        // 立刻把有界通道搬空进无界队列，洪峰下内存无上限增长（原实现）。
        // 每批最多 256 条，BRIDGE_BATCHES 批 ≈ 最多 1024 条排队事件。
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<MqttEvent>>(BRIDGE_BATCHES);
        self.batches = Some(rx);
        let waker = app.waker();
        self.waker = Some(waker.clone());
        std::thread::spawn(move || {
            while let Ok(first) = async_rx.recv_blocking() {
                // 批量取走（一次最多 256 条，与原版批处理一致）
                let mut batch = vec![first];
                while batch.len() < 256 {
                    match async_rx.try_recv() {
                        Ok(ev) => batch.push(ev),
                        Err(_) => break,
                    }
                }
                if tx.send(batch).is_err() {
                    return;
                }
                waker.wake();
            }
        });
    }

    /// 把事件应用到状态。
    fn drain_events(&mut self) {
        // 先把接收端取出来（避免与 self 的可变借用冲突），排空后再放回去。
        let Some(rx) = self.batches.take() else { return };
        let mut batches = 0usize;
        while batches < MAX_BATCHES_PER_UPDATE {
            let Ok(batch) = rx.try_recv() else { break };
            for ev in batch {
                self.apply_event(ev);
            }
            batches += 1;
        }
        self.batches = Some(rx);
        // 本帧额度用满：可能还有积压，预约下一次 update 继续消化，
        // 避免洪峰下单帧长时间卡在事件应用里（界面「假死」）。
        if batches == MAX_BATCHES_PER_UPDATE {
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
    }

    fn apply_event(&mut self, ev: MqttEvent) {
        let state = &mut self.state;
        match ev {
            MqttEvent::Connecting => state.conn = crate::state::ConnState::Connecting,
            MqttEvent::Connected {
                host,
                port,
                client_id,
            } => {
                state.conn = crate::state::ConnState::Connected;
                state.host = host;
                state.port = port;
                state.client_id = client_id;
                state.started_at = Some(std::time::Instant::now());
                // 连接成功后 worker 会自动广播 cmd:hello：清空旧树并把各厂别 hello
                // 响应标记为自动探测（响应入发现树但不刷消息日志）
                state.discovery.begin_auto_probe();
            }
            MqttEvent::Disconnected => {
                state.conn = crate::state::ConnState::Disconnected;
                state.started_at = None;
                state.discovery.clear();
            }
            MqttEvent::Message { topic, payload } => {
                // 订阅主题黑名单：命中即整条忽略（不进日志/发现树/计数/截图捕获）
                if crate::blacklist::is_blocked(&state.topic_blacklist, &topic) {
                    return;
                }
                let effect = state.discovery.on_message(&topic, &payload);
                if effect.added {
                    log::info!("发现设备: {topic}");
                }
                // 截图回包捕获（独立机台 5 段主题 + 固定前缀）：须在移走 topic/payload 之前做
                let screen_url = crate::state::extract_screen_url(
                    &topic,
                    &payload,
                    &state.settings.screen_base_url,
                );
                if !effect.suppressed && !state.echo.suppressed(&topic, &payload) {
                    // topic/payload 已是 owned 值：检查完后直接移动进 entries，避免整份 payload 再拷一次
                    state.push_entry(topic, payload, false);
                }
                if let Some(url) = screen_url {
                    state.screen_url = Some(url);
                }
            }
            MqttEvent::ThreadDead => {
                state.conn = crate::state::ConnState::Disconnected;
                state.started_at = None;
                state.discovery.clear();
            }
            MqttEvent::SoftwareIds(map) => state.software_ids = map,
        }
    }

    /// 自绘标题栏：窗口没有系统标题栏（`decorations(false)`），
    /// 这一条自己画，空白处可拖动窗口。
    ///
    /// 窗口按钮照搬 gpui-kit 的 `TitleBar`：34×34、图标居中、悬停/按下有底色，
    /// 关闭按钮用危险色。
    fn title_bar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let maximized = ui.window_maximized();
        // gpui-kit 用 secondary_hover/secondary_active，这里按语义色派生
        let hover_bg = t.secondary.mix(t.foreground, 0.12);
        let active_bg = t.secondary.mix(t.foreground, 0.20);
        let close_hover = t.danger;
        let close_active = t.danger_active;
        ui.row()
            .w_fill()
            .h(34.0)
            // 标题文字左侧留白；右侧不留白，让最小化/最大化/关闭按钮贴到窗口右边缘
            .pl(12.0)
            .items_center()
            .bg(t.surface)
            .drag_window()
            .children(|ui| {
                // 品牌 Logo + 产品名
                ui.row().gap(8.0).items_center().children(|ui| {
                    if let Some(logo) = crate::logo::bitmap() {
                        ui.image(logo).size(20.0, 20.0).alt("rs_dash Logo");
                    }
                    ui.text("MQTT 智能化客户端").font_medium();
                });
                ui.spacer();
                // 最小化
                let (_, btn) = ui
                    .row()
                    .w(34.0)
                    .h(34.0)
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(active_bg))
                    .children_with_response(|ui| {
                        ui.icon(IconName::Minus);
                    });
                ui.tooltip(&btn, "最小化");
                if btn.clicked() {
                    ui.minimize_window();
                }
                // 最大化 / 还原
                let icon = if maximized {
                    IconName::WindowRestore
                } else {
                    IconName::WindowMaximize
                };
                let (_, btn) = ui
                    .row()
                    .w(34.0)
                    .h(34.0)
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(active_bg))
                    .children_with_response(|ui| {
                        ui.icon(icon);
                    });
                ui.tooltip(&btn, "最大化 / 还原");
                if btn.clicked() {
                    ui.set_window_maximized(!maximized);
                }
                // 关闭
                let (_, btn) = ui
                    .row()
                    .w(34.0)
                    .h(34.0)
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(close_hover))
                    .active(move |s| s.bg(close_active))
                    .children_with_response(|ui| {
                        ui.icon(IconName::Close);
                    });
                ui.tooltip(&btn, "关闭");
                if btn.clicked() {
                    self.save_ui_state_now(ui);
                    ui.close_window();
                }
            });
    }

    /// 菜单栏：程式 / 连接 / 工具。
    fn menu_bar(&mut self, ui: &mut Ui<'_>) {
        ui.menu_bar().children(|ui| {
            ui.menu("程式").children(|ui| {
                if ui.menu_item("关于软件").clicked() {
                    dialogs::open_about(&mut self.dialogs);
                }
                ui.menu_separator();
                ui.submenu("主题").children(|ui| {
                    let current = self.state.current_theme.clone();
                    let mut last_dark: Option<bool> = None;
                    for name in crate::theme::theme_names() {
                        let dark = crate::theme::is_dark(name);
                        if last_dark != Some(dark) {
                            ui.menu_label(if dark { "暗色" } else { "亮色" });
                            last_dark = Some(dark);
                        }
                        // 固定勾选列宽（✓ 与空格占位），保证未选中项文字基本对齐。
                        // 不用 `.checked()`：cpui 里它是开关语义，选完不会收起菜单。
                        let mark = if name == current { "✓ " } else { "    " };
                        if ui.menu_item(format!("{mark}{name}")).clicked() {
                            // 只记下选择，主题在下一帧统一应用：
                            // 在菜单项的点击回调里直接换主题会让弹层重排，
                            // 点击状态被重复消费，连锁切到相邻的主题。
                            self.state.current_theme = name.to_string();
                            if let Err(e) =
                                crate::store::save_theme_name(std::path::Path::new("db/theme.json"), name)
                            {
                                log::warn!("保存主题选择失败: {e}");
                            }
                        }
                    }
                });
                ui.menu_separator();
                if ui.menu_item("退出软件").clicked() {
                    self.save_ui_state_now(ui);
                    ui.quit();
                }
            });
            ui.menu("连接").children(|ui| {
                if ui.menu_item("MQTT 连接").clicked() {
                    dialogs::open_connect(&self.state, &mut self.dialogs);
                }
                if ui
                    .menu_item("断开连接")
                    .disabled(self.state.conn != crate::state::ConnState::Connected)
                    .clicked()
                {
                    self.mqtt.disconnect();
                    self.state.conn = crate::state::ConnState::Disconnected;
                    self.state.started_at = None;
                    self.state.discovery.clear();
                }
                if ui.menu_item("订阅管理").clicked() {
                    dialogs::open_subscribe(&mut self.dialogs);
                }
            });
            ui.menu("工具").children(|ui| {
                if ui.menu_item("主题发现").clicked() {
                    // 重新探测：清空旧树（下线的设备不再残留）并抑制本轮自动 hello 响应
                    if self.state.conn == crate::state::ConnState::Connected {
                        self.state.discovery.begin_auto_probe();
                    }
                    self.mqtt.rediscover();
                }
                if ui.menu_item("搜索主题").clicked() {
                    topic_search::open(ui);
                }
                if ui.menu_item("导出数据").clicked() {
                    dialogs::open_export(&mut self.dialogs);
                }
                let fullscreen_label = if self.fullscreen {
                    "退出全屏"
                } else {
                    "全屏显示"
                };
                if ui.menu_item(fullscreen_label).clicked() {
                    // 下一帧帧首统一应用（与主题切换同理，避免点击帧布局抖动）
                    self.pending_fullscreen = Some(!self.fullscreen);
                }
                ui.menu_separator();
                if ui.menu_item("设置").clicked() {
                    dialogs::open_settings(&self.state, &mut self.dialogs);
                }
            });
        });
    }
}

impl App for RootApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // 恢复上次最大化状态：Options 没有 maximized 字段，首帧补一次
        if self.pending_maximized {
            self.pending_maximized = false;
            ui.set_window_maximized(true);
        }
        // 主题切换：菜单里只记录选择，这里统一应用（避免在弹层里换主题导致连锁）
        if !self.state.current_theme.is_empty() && self.state.current_theme != self.applied_theme {
            let applied = crate::theme::apply_named(&self.state.current_theme, ui);
            self.state.current_theme = applied.to_string();
            self.applied_theme = applied.to_string();
        }
        // 速率统计的滑窗清理（原版是 1s 定时器，这里每帧顺带做，成本极低）
        self.state.prune_rate();
        // 每秒重画一帧：状态栏的时长/速率读数（原 gpui 版是 1s 定时器任务）
        ui.request_repaint_after(std::time::Duration::from_secs(1));

        // 观察窗口实际尺寸：set_fullscreen 在帧后才生效，窗口尺寸真的变化
        // （第一帧 resize 到达）时才把布局用的全屏状态翻转过去
        let (win_w, win_h) = ui.window_size();
        if self.last_win_size != Some((win_w, win_h)) {
            self.last_win_size = Some((win_w, win_h));
            if self.fullscreen != self.visual_fullscreen {
                self.visual_fullscreen = self.fullscreen;
            }
        }
        // 全屏切换：菜单请求（上一帧记下）与 F11 快捷键
        if let Some(on) = self.pending_fullscreen.take() {
            self.apply_fullscreen(ui, on);
        }
        // F11 只在「上一帧没有 F11」的边沿触发：按住不放时 winit 以 ~30Hz
        // 连发重复按键事件，cpui 不区分 repeat，不过滤会反复切换全屏（乱闪）
        let f11_down = ui
            .input()
            .shortcuts
            .iter()
            .any(|&s| s == Shortcut::new(Key::F11));
        if ui.action(Action::ToggleFullscreen) && !self.f11_was_down {
            let on = !self.fullscreen;
            self.apply_fullscreen(ui, on);
        }
        self.f11_was_down = f11_down;
        if ui.action(Action::OpenTopicSearch) {
            topic_search::open(ui);
        }

        // 全屏时隐藏自绘标题栏（系统全屏没有标题栏，菜单栏/状态栏保留）；
        // 以观察到的窗口状态为准，而不是切换请求，过渡帧不闪烁
        if !self.visual_fullscreen {
            self.title_bar(ui);
        }
        self.menu_bar(ui);

        let t = ui.theme();
        // 右侧栏可用宽度（= 窗口宽 - 左侧 280px），用于让左「快捷命令」标题行
        // 与右侧日志工具栏同高，两条底部分隔线在分栏处连续对齐
        let (main_win_w, _) = ui.window_size();
        let main_header_h = message_log::toolbar_height((main_win_w - 280.0).max(0.0));
        ui.row().w_fill().h_fill().children(|ui| {
            // 左侧命令面板：280px 宽，右边一条分隔线（原版 border_r_1）
            ui.row().w(280.0).h_fill().children(|ui| {
                ui.column().w(279.0).h_fill().children(|ui| {
                    command_panel::render(
                        &mut self.panel,
                        &mut self.state,
                        &mut self.dialogs,
                        main_header_h,
                        ui,
                    );
                });
                ui.container(cpui::Style::row().w(1.0).h_fill().bg(t.border));
            });
            // 右侧：消息日志 + 发布栏，中间是可上下拖动的分隔条
            ui.column().w_fill().h_fill().children(|ui| {
                // 与 title_bar / menu_bar / status_bar 一致的外框高度
                const TITLE_BAR_H: f32 = 34.0;
                // cpui menu_bar：上下内边距 2×2 + 24px 控件行 + 1px 底线
                const MENU_BAR_H: f32 = 29.0;
                // 与 cpui resizable 的拖动条高度一致（1px 线 + 上下各 2px 抓取区）
                const SPLIT_HANDLE_H: f32 = 5.0;

                let (win_w, win_h) = ui.window_size();
                let title_h = if self.visual_fullscreen { 0.0 } else { TITLE_BAR_H };
                let total_h =
                    (win_h - title_h - MENU_BAR_H - status_bar::height(win_w)).max(0.0);
                let publish_min = publish_bar::min_height(ui);
                if self.publish_height <= 0.0 {
                    // 首次进入按 4 行载荷的完整高度显示
                    self.publish_height = publish_min;
                }
                // 发布栏最小不低于 4 行内容；最大给消息日志留出同样大小的最小高度
                let publish_max = (total_h - SPLIT_HANDLE_H - publish_min).max(publish_min);
                self.publish_height = self.publish_height.clamp(publish_min, publish_max);
                let publish_h = self.publish_height;
                let mut log_h = total_h - SPLIT_HANDLE_H - publish_h;
                let before = log_h;
                let rest = ui
                    .resizable(&mut log_h)
                    .vertical()
                    .min(publish_min)
                    .first(|ui| {
                        message_log::render(
                            &mut self.log,
                            &mut self.state,
                            &mut self.mqtt,
                            ui,
                        );
                    });
                rest.second(|ui| {
                    publish_bar::render(
                        &mut self.publish,
                        &mut self.state,
                        &mut self.mqtt,
                        publish_h,
                        ui,
                    );
                });
                // 拖动改变的是日志高度，换算回发布栏高度存起来
                if (log_h - before).abs() > 0.01 {
                    self.publish_height = total_h - SPLIT_HANDLE_H - log_h;
                }
            });
        });

        // 发布/重发被校验拦截（空主题、空内容、未连接、delete_file 受保护）：
        // 转交对话框层弹窗提示。必须在 dialogs::render 之前，它会在本帧顶部
        // 统一 open_dialog 并每帧声明。
        if let Some(notice) = self.publish.pending_notice.take() {
            self.route_publish_notice(notice);
        }
        if let Some(notice) = self.log.pending_notice.take() {
            self.route_publish_notice(notice);
        }

        status_bar::render(
            &mut self.status,
            &mut self.state,
            &mut self.dialogs,
            ui,
        );

        // 对话框（内容仅在打开时构建）
        dialogs::render(&mut self.dialogs, &mut self.state, &mut self.mqtt, ui);
        topic_search::render(&mut self.search, &mut self.state, ui);

        // 窗口位置/大小/最大化、日志字号、发布栏高度：约 1s 检查一次，变化才写盘
        self.maybe_save_ui_state(ui);
        // 主题历史：发布时置脏，这里按 1s 节流落盘
        self.maybe_save_topic_history();
    }

    /// Waker 唤醒时先跑这里：取走后台事件，然后才画帧。
    fn update(&mut self, app: &mut AppControl<'_>) {
        // 窗口全部关闭后退出事件循环。这是 App::update 默认实现的语义，这里覆写了
        // 就必须自己保留：点标题栏 ❌ 走的是 close_window（只删窗口），漏掉这条会
        // 出现「界面消失但 rs_dash.exe 残留」。
        if app.windows().is_empty() {
            // 退出兜底：节流窗口内最后一次发布的历史也要落盘
            self.flush_topic_history();
            app.quit();
            return;
        }
        self.ensure_bridge(app);
        self.drain_events();
    }
}