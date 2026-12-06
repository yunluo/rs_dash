//! 应用根视图：自绘标题栏、菜单栏、主体（命令面板 + 消息日志 + 发布栏）、状态栏。
//!
//! cpui 是即时模式：没有 View/Entity 树，`RootApp` 持有全部状态，
//! 每帧由 `ui()` 把界面重新描述一遍。

use crate::bridge::{MqttEvent, MqttHandle};
use crate::state::AppState;
use crate::widgets::{
    command_panel, dialogs, message_log, publish_bar, status_bar, topic_search,
};
use cpui::{App, AppControl, IconName, Ui};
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
    /// 后台事件（MQTT / 软件 ID 清单）→ UI 的原始通道
    events: Option<async_channel::Receiver<MqttEvent>>,
    /// 事件桥线程 → UI 的批次通道
    batches: Option<Receiver<Vec<MqttEvent>>>,
    bridge_started: bool,
    fullscreen: bool,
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
            events: Some(events),
            batches: None,
            bridge_started: false,
            fullscreen: false,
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
        let (tx, rx) = std::sync::mpsc::channel::<Vec<MqttEvent>>();
        self.batches = Some(rx);
        let waker = app.waker();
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
        while let Ok(batch) = rx.try_recv() {
            for ev in batch {
                self.apply_event(ev);
            }
        }
        self.batches = Some(rx);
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
                state.discovery.clear();
            }
            MqttEvent::Disconnected => {
                state.conn = crate::state::ConnState::Disconnected;
                state.started_at = None;
                state.discovery.clear();
            }
            MqttEvent::Message { topic, payload } => {
                if !state.echo.suppressed(&topic, &payload) {
                    state.push_entry(topic.clone(), payload.clone(), false);
                    if state.discovery.on_message(&topic, &payload) {
                        log::info!("发现设备: {topic}");
                    }
                }
                // 截图回包捕获（独立机台 5 段主题 + 固定前缀）
                if let Some(url) = crate::state::extract_screen_url(
                    &topic,
                    &payload,
                    &state.settings.screen_base_url,
                ) {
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
            .px(12.0)
            .items_center()
            .bg(t.surface)
            .drag_window()
            .children(|ui| {
                ui.text("MQTT智能化客户端");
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
                    ui.close_window();
                }
            });
    }

    /// 菜单栏：程式 / 连接 / 工具。
    fn menu_bar(&mut self, ui: &mut Ui<'_>) {
        ui.menu_bar().children(|ui| {
            ui.menu("程式").children(|ui| {
                if ui.menu_item("关于软件").clicked() {
                    dialogs::open_about(ui);
                }
                ui.menu_separator();
                ui.submenu("主题").children(|ui| {
                    let current = self.state.current_theme.clone();
                    for name in crate::theme::theme_names() {
                        let label = if name == current {
                            format!("✓ {name}")
                        } else {
                            name.to_string()
                        };
                        if ui.menu_item(label).checked(name == current).clicked() {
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
                    ui.quit();
                }
            });
            ui.menu("连接").children(|ui| {
                if ui.menu_item("MQTT连接").clicked() {
                    dialogs::open_connect(&self.state, &mut self.dialogs, ui);
                }
                if ui.menu_item("断开连接").clicked() {
                    self.mqtt.disconnect();
                    self.state.conn = crate::state::ConnState::Disconnected;
                    self.state.started_at = None;
                    self.state.discovery.clear();
                }
                if ui.menu_item("订阅管理").clicked() {
                    dialogs::open_subscribe(&mut self.dialogs, ui);
                }
            });
            ui.menu("工具").children(|ui| {
                if ui.menu_item("主题发现").clicked() {
                    self.mqtt.rediscover();
                }
                if ui.menu_item("搜索主题").clicked() {
                    topic_search::open(ui);
                }
                if ui.menu_item("全屏显示").clicked() {
                    self.fullscreen = true;
                    ui.set_fullscreen(true);
                }
                ui.menu_separator();
                if ui.menu_item("设置").clicked() {
                    dialogs::open_settings(&self.state, &mut self.dialogs, ui);
                }
            });
        });
    }
}

impl App for RootApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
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

        // 全局快捷键
        if ui.action(Action::FocusSearch) {
            self.log.focus_search = true;
        }
        if ui.action(Action::ToggleFullscreen) {
            self.fullscreen = !self.fullscreen;
            ui.set_fullscreen(self.fullscreen);
        }
        if ui.action(Action::OpenTopicSearch) {
            topic_search::open(ui);
        }

        self.title_bar(ui);
        self.menu_bar(ui);

        let t = ui.theme();
        ui.row().w_fill().h_fill().children(|ui| {
            // 左侧命令面板：280px 宽，右边一条分隔线（原版 border_r_1）
            ui.row().w(280.0).h_fill().children(|ui| {
                ui.column().w(279.0).h_fill().children(|ui| {
                    command_panel::render(
                        &mut self.panel,
                        &mut self.state,
                        &mut self.dialogs,
                        ui,
                    );
                });
                ui.container(cpui::Style::row().w(1.0).h_fill().bg(t.border));
            });
            // 右侧：日志 + 发布栏
            ui.column().w_fill().h_fill().children(|ui| {
                message_log::render(&mut self.log, &mut self.state, ui);
                publish_bar::render(&mut self.publish, &mut self.state, &mut self.mqtt, ui);
            });
        });

        status_bar::render(
            &mut self.status,
            &mut self.state,
            &mut self.dialogs,
            ui,
        );

        // 对话框（内容仅在打开时构建）
        dialogs::render(&mut self.dialogs, &mut self.state, &mut self.mqtt, ui);
        topic_search::render(&mut self.search, &mut self.state, ui);
    }

    /// Waker 唤醒时先跑这里：取走后台事件，然后才画帧。
    fn update(&mut self, app: &mut AppControl<'_>) {
        self.ensure_bridge(app);
        self.drain_events();
    }
}