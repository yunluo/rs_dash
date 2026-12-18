//! cpui 迁移探针（纵向切片）
//!
//! 只在 `cargo run --example cpui_probe` 下编译，不进入主程序 rs_dash 的构建。
//! 目的是验证 cpui 能否承载 rs_dash 的关键界面能力，为是否全量迁移提供依据：
//!
//!   1. 无边框窗口 + 自绘标题栏（拖动 / 最小化 / 最大化 / 关闭）
//!   2. 菜单栏 + 下拉菜单 + 子菜单 + 勾选项
//!   3. 消息日志：固定行高虚拟列表（cpui 的 `ui.list` 行高固定）、
//!      搜索高亮、过滤、自动跟随、双击看详情、5000 条压测
//!   4. 后台线程经 `Waker` 唤醒 UI，模拟 MQTT 推送
//!   5. 对话框表单（普通输入 / 密码）与中文输入法
//!   6. 状态栏：tooltip / 右键菜单 / 复制到剪贴板
//!
//! 运行：cargo run --release --example cpui_probe

use cpui::{App, AppControl, Appearance, IconName, Key, Options, Shortcut, Ui};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 日志条数上限，与 rs_dash 的 `state::MAX_LOG` 一致。
const MAX_LOG: usize = 5000;
/// 单条 payload 字节上限，与 rs_dash 的 `state::MAX_PAYLOAD_BYTES` 一致。
const MAX_PAYLOAD: usize = 64 * 1024;
/// 单行预览的字符上限：cpui 列表行高固定，长 payload 必须先压成一行。
const PREVIEW_CHARS: usize = 400;
/// 后台线程推送间隔。
const FEED_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    All,
    Received,
    Sent,
}

#[derive(Clone)]
struct Msg {
    time: String,
    topic: String,
    payload: String,
    sent: bool,
}

/// 后台线程推送到 UI 的一条消息（时间戳由 UI 侧补）。
struct Feed {
    topic: String,
    payload: String,
}

#[derive(Default)]
struct Settings {
    host: String,
    port: String,
    keepalive: String,
    client_id: String,
    username: String,
    password: String,
    /// 软件 ID 清单来源模拟项（探针示例保留的界面占位字段）。
    from_ftp: bool,
}

#[derive(Default)]
struct Publish {
    topic: String,
    payload: String,
}

struct Command {
    name: &'static str,
    topic: &'static str,
    payload: &'static str,
}

const COMMANDS: &[Command] = &[
    Command {
        name: "查询设备状态",
        topic: "eqp/A01/query/status",
        payload: "{\"cmd\":\"status\"}",
    },
    Command {
        name: "下发重启指令",
        topic: "eqp/A01/cmd/reboot",
        payload: "{\"cmd\":\"reboot\",\"delay\":3}",
    },
    Command {
        name: "读取实时温度",
        topic: "eqp/A01/query/temperature",
        payload: "{\"cmd\":\"temperature\"}",
    },
    Command {
        name: "订阅全部设备",
        topic: "eqp/+/telemetry",
        payload: "{\"cmd\":\"subscribe\",\"qos\":1}",
    },
    Command {
        name: "清除告警",
        topic: "eqp/A01/cmd/alarm/clear",
        payload: "{\"cmd\":\"alarm_clear\"}",
    },
    Command {
        name: "获取软件 ID 清单",
        topic: "factory/software/ids",
        payload: "{\"cmd\":\"software_ids\"}",
    },
];

struct Probe {
    msgs: VecDeque<Msg>,
    recv: u64,
    sent: u64,
    dir: Dir,
    /// true = 隐藏不匹配的行；false = 全部显示，命中处高亮。
    filter_mode: bool,
    query: String,
    font_size: f32,
    json_fmt: bool,
    connected: bool,
    started: Instant,
    settings: Settings,
    publish: Publish,
    detail: Option<Msg>,
    fullscreen: bool,
    focus_search: bool,
    rx: Option<Receiver<Feed>>,
    paused: Arc<AtomicBool>,
    seq: u64,
    /// 上一帧 `ui` 的耗时（微秒），用来观察立即模式每帧重建的成本。
    last_frame_us: u64,
}

impl Probe {
    fn new() -> Self {
        Self {
            msgs: VecDeque::new(),
            recv: 0,
            sent: 0,
            dir: Dir::All,
            filter_mode: true,
            query: String::new(),
            font_size: 12.0,
            json_fmt: true,
            connected: false,
            started: Instant::now(),
            settings: Settings {
                host: "127.0.0.1".into(),
                port: "1883".into(),
                keepalive: "60".into(),
                client_id: "rs_dash_probe".into(),
                username: String::new(),
                password: String::new(),
                from_ftp: true,
            },
            publish: Publish {
                topic: "eqp/A01/cmd/test".into(),
                payload: "{\"hello\":\"世界\"}".into(),
            },
            detail: None,
            fullscreen: false,
            focus_search: false,
            rx: None,
            paused: Arc::new(AtomicBool::new(false)),
            seq: 0,
            last_frame_us: 0,
        }
    }

    /// 收下一条消息：截断 payload、计数、超出上限时丢最旧的。
    fn push(&mut self, topic: String, payload: String, sent: bool) {
        let payload = truncate_payload(payload);
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() % 86400)
            .unwrap_or(0);
        let time = format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60);
        if sent {
            self.sent += 1;
        } else {
            self.recv += 1;
        }
        self.msgs.push_back(Msg {
            time,
            topic,
            payload,
            sent,
        });
        while self.msgs.len() > MAX_LOG {
            self.msgs.pop_front();
        }
    }

    /// 一次性灌入 n 条，测 5000 条时列表与过滤的每帧成本。
    fn burst(&mut self, n: usize) {
        for _ in 0..n {
            self.seq += 1;
            let (topic, payload) = fake_message(self.seq);
            self.push(topic, payload, false);
        }
    }

    /// 启动后台推送线程：模拟 MQTT worker -> 事件通道 -> UI 的路径。
    fn spawn_feeder(&mut self, app: &mut AppControl<'_>) {
        let (tx, rx) = channel::<Feed>();
        self.rx = Some(rx);
        let paused = self.paused.clone();
        let waker = app.waker();
        std::thread::spawn(move || {
            let mut seq = 0u64;
            loop {
                std::thread::sleep(FEED_INTERVAL);
                if paused.load(Ordering::Relaxed) {
                    continue;
                }
                seq += 1;
                let (topic, payload) = fake_message(seq);
                if tx.send(Feed { topic, payload }).is_err() {
                    return;
                }
                // 通知 UI 重新画一帧。
                waker.wake();
            }
        });
    }

    /// 把通道里积压的事件取走（一次最多 256 条，与 rs_dash 的批处理一致）。
    fn drain(&mut self) {
        let Some(rx) = &self.rx else { return };
        // 先把事件取出来，再改自己的状态（避免同时借用 self 的两个字段）。
        let mut batch = Vec::new();
        for _ in 0..256 {
            match rx.try_recv() {
                Ok(feed) => batch.push(feed),
                Err(_) => break,
            }
        }
        for feed in batch {
            self.push(feed.topic, feed.payload, false);
        }
    }

    /// 当前可见的消息下标（按方向过滤 + 搜索过滤）。
    fn visible_indices(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        self.msgs
            .iter()
            .enumerate()
            .filter(|(_, m)| match self.dir {
                Dir::All => true,
                Dir::Received => !m.sent,
                Dir::Sent => m.sent,
            })
            .filter(|(_, m)| {
                if self.filter_mode && !q.is_empty() {
                    m.payload.to_lowercase().contains(&q) || m.topic.to_lowercase().contains(&q)
                } else {
                    true
                }
            })
            .map(|(i, _)| i)
            .collect()
    }
}

impl App for Probe {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let frame_start = Instant::now();

        // 全局快捷键：Ctrl+F 聚焦搜索框，F11 全屏。
        if ui.shortcut_pressed(Shortcut::command('f')) {
            self.focus_search = true;
        }
        if ui.key_pressed(Key::F11) {
            self.fullscreen = !self.fullscreen;
            ui.set_fullscreen(self.fullscreen);
        }
        // 状态栏每秒刷新一次（时长等）。
        ui.request_repaint_after(Duration::from_secs(1));

        self.title_bar(ui);
        self.menu_bar(ui);

        ui.row().w_fill().h_fill().children(|ui| {
            self.command_panel(ui);
            ui.column().w_fill().h_fill().children(|ui| {
                self.log_toolbar(ui);
                self.log_list(ui);
                self.publish_bar(ui);
            });
        });

        self.status_bar(ui);
        self.dialogs(ui);

        self.last_frame_us = frame_start.elapsed().as_micros() as u64;
    }

    /// Waker 唤醒时先跑这里：取走后台线程推来的事件，然后才画帧。
    fn update(&mut self, app: &mut AppControl<'_>) {
        // PROBE_NO_FEED=1 时不启动后台推送线程（用于排查「持续重绘时点不动输入框」）。
        if self.rx.is_none() && std::env::var_os("PROBE_NO_FEED").is_none() {
            self.spawn_feeder(app);
        }
        self.drain();
    }
}

impl Probe {
    /// 自绘标题栏：`decorations(false)` 的窗口没有系统标题栏，
    /// 这一条自己画，并让空白处可以拖动窗口。
    fn title_bar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let maximized = ui.window_maximized();
        ui.row()
            .w_fill()
            .h(34)
            .px(10)
            .gap(4)
            .items_center()
            .bg(t.surface)
            .drag_window()
            .children(|ui| {
                ui.text("MQTT 智能化客户端").font_semibold();
                ui.text("· cpui 探针").muted();
                ui.spacer();
                if ui
                    .button("")
                    .icon(IconName::Minus)
                    .ghost()
                    .small()
                    .icon_only()
                    .tooltip("最小化")
                    .clicked()
                {
                    ui.minimize_window();
                }
                let icon = if maximized {
                    IconName::WindowRestore
                } else {
                    IconName::WindowMaximize
                };
                if ui
                    .button("")
                    .icon(icon)
                    .ghost()
                    .small()
                    .icon_only()
                    .tooltip("最大化 / 还原")
                    .clicked()
                {
                    ui.set_window_maximized(!maximized);
                }
                if ui
                    .button("")
                    .icon(IconName::Close)
                    .ghost()
                    .small()
                    .icon_only()
                    .tooltip("关闭")
                    .clicked()
                {
                    ui.close_window();
                }
            });
    }

    /// 菜单栏：下拉菜单、子菜单、勾选项。
    fn menu_bar(&mut self, ui: &mut Ui<'_>) {
        ui.menu_bar().children(|ui| {
            ui.menu("程式").children(|ui| {
                if ui.menu_item("关于软件").clicked() {
                    ui.open_dialog("about");
                }
                ui.menu_separator();
                if ui.menu_item("退出软件").clicked() {
                    ui.quit();
                }
            });
            ui.menu("连接").children(|ui| {
                if ui.menu_item("模拟连接").clicked() {
                    self.connected = true;
                }
                if ui.menu_item("断开连接").clicked() {
                    self.connected = false;
                }
                ui.menu_separator();
                if ui.menu_item("设置…").clicked() {
                    ui.open_dialog("settings");
                }
            });
            ui.menu("工具").children(|ui| {
                if ui.menu_item("压测 +5000 条").clicked() {
                    self.burst(5000);
                }
                if ui.menu_item("清空日志").clicked() {
                    self.msgs.clear();
                }
                ui.menu_separator();
                ui.submenu("主题").children(|ui| {
                    if ui.menu_item("浅色").clicked() {
                        ui.set_appearance(Appearance::Light);
                    }
                    if ui.menu_item("深色").clicked() {
                        ui.set_appearance(Appearance::Dark);
                    }
                    if ui.menu_item("跟随系统").clicked() {
                        ui.set_appearance(Appearance::System);
                    }
                });
                if ui.menu_item("切换全屏").clicked() {
                    self.fullscreen = !self.fullscreen;
                    ui.set_fullscreen(self.fullscreen);
                }
            });
        });
    }

    /// 左侧命令面板：搜索框 + 虚拟列表，点击填入发布栏。
    fn command_panel(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let mut filter = String::new();
        let mut chosen = None;
        ui.column()
            .w(260)
            .h_fill()
            .bg(t.surface)
            .border(1, t.border)
            .children(|ui| {
                ui.row().px(10).py(8).gap(6).items_center().children(|ui| {
                    ui.text("常用命令").font_semibold();
                    ui.spacer();
                    ui.text(format_args!("{} 条", COMMANDS.len()))
                        .muted()
                        .text_sm();
                });
                ui.text_input(&mut filter).placeholder("搜索命令…").small();
                let hits: Vec<usize> = COMMANDS
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| filter.is_empty() || c.name.contains(&filter))
                    .map(|(i, _)| i)
                    .collect();
                ui.list(hits.len()).row_height(28).h_fill().show(|ui, row| {
                    let Some(&idx) = hits.get(row) else { return };
                    let cmd = &COMMANDS[idx];
                    let (_, resp) = ui
                        .row()
                        .w_fill()
                        .h(28)
                        .px(10)
                        .items_center()
                        .hover(|s| s.bg(t.muted))
                        .children_with_response(|ui| {
                            ui.text(cmd.name).truncate();
                        });
                    if resp.clicked() {
                        chosen = Some(idx);
                    }
                });
            });
        if let Some(idx) = chosen {
            self.publish.topic = COMMANDS[idx].topic.to_string();
            self.publish.payload = COMMANDS[idx].payload.to_string();
        }
    }

    /// 日志工具栏：方向过滤、搜索、模式、字号、清空。
    fn log_toolbar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let mut query = self.query.clone();
        let focus = self.focus_search;
        self.focus_search = false;
        let dir = self.dir;
        let filter_mode = self.filter_mode;
        let font_size = self.font_size;

        ui.row()
            .w_fill()
            .px(8)
            .py(6)
            .gap(6)
            .items_center()
            .bg(t.muted)
            .children(|ui| {
                for (label, d) in [
                    ("所有消息", Dir::All),
                    ("已接收", Dir::Received),
                    ("已发送", Dir::Sent),
                ] {
                    let b = ui.button(label).small();
                    let b = if dir == d { b.primary() } else { b.ghost() };
                    if b.clicked() {
                        self.dir = d;
                    }
                }
                let input = ui.text_input(&mut query).small().w(240).placeholder("筛选 Payload…");
                let input = if focus { input.autofocus() } else { input };
                if input.changed() {
                    self.query = query.clone();
                }
                let b = ui.button("筛选").small();
                let b = if filter_mode { b.primary() } else { b.ghost() };
                if b.clicked() {
                    self.filter_mode = true;
                }
                let b = ui.button("高亮").small();
                let b = if !filter_mode { b.primary() } else { b.ghost() };
                if b.clicked() {
                    self.filter_mode = false;
                }
                ui.spacer();
                if ui.button("A-").small().ghost().clicked() {
                    self.font_size = (self.font_size - 2.0).max(8.0);
                }
                ui.text(format_args!("{font_size:.0}")).text_sm();
                if ui.button("A+").small().ghost().clicked() {
                    self.font_size = (self.font_size + 2.0).min(24.0);
                }
                if ui.button("清空日志").small().ghost().clicked() {
                    self.msgs.clear();
                }
            });
    }

    /// 消息日志：固定行高的虚拟列表。
    ///
    /// 这是 cpui 与现用 gpui 实现差别最大的地方：gpui 的 `ListState` 允许每行高度不同，
    /// cpui 的 `ui.list` 行高固定，所以这里把 payload 压成一行预览，
    /// 双击一行看完整内容（详情对话框里可选中复制）。
    fn log_list(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let query = self.query.clone();
        let filter_mode = self.filter_mode;
        let font_size = self.font_size;
        let row_h = font_size + 8.0;
        let visible = self.visible_indices();
        let msgs = &self.msgs;
        let mut open_detail = None;

        ui.list(visible.len())
            .row_height(row_h)
            .fill()
            .stick_to_end()
            .show(|ui, row| {
                let Some(&idx) = visible.get(row) else { return };
                let Some(msg) = msgs.get(idx) else { return };
                let payload = preview(&msg.payload);
                let arrow = if msg.sent { "→ " } else { "← " };
                let arrow_color = if msg.sent { t.accent } else { t.success };
                let resp = ui
                    .rich_text::<()>(|rt| {
                        rt.text(format_args!("{} ", msg.time)).mono().muted();
                        rt.text(arrow).mono().text_color(arrow_color);
                        rt.text(format_args!("{} ", msg.topic)).mono().muted();
                        if filter_mode || query.is_empty() {
                            rt.text(&payload).mono();
                        } else {
                            // 命中处高亮。
                            let ranges = find_ranges(&payload, &query);
                            let mut last = 0usize;
                            for (a, b) in ranges {
                                if a > last {
                                    rt.text(&payload[last..a]).mono();
                                }
                                rt.text(&payload[a..b])
                                    .mono()
                                    .bg(t.selection)
                                    .text_color(t.foreground);
                                last = b;
                            }
                            if last < payload.len() {
                                rt.text(&payload[last..]).mono();
                            }
                        }
                    })
                    .text_size(font_size)
                    .truncate()
                    .response();
                if resp.double_clicked() {
                    open_detail = Some(idx);
                }
            });

        if let Some(idx) = open_detail {
            self.detail = self.msgs.get(idx).cloned();
            ui.open_dialog("detail");
        }
    }

    /// 发布栏：主题 + 载荷 + 发送。
    fn publish_bar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let mut topic = self.publish.topic.clone();
        let mut payload = self.publish.payload.clone();
        ui.row()
            .w_fill()
            .px(8)
            .py(6)
            .gap(6)
            .items_center()
            .bg(t.surface)
            .border(1, t.border)
            .children(|ui| {
                ui.text("主题").muted();
                let topic_input = ui.text_input(&mut topic).small().w(260).placeholder("发布主题");
                if topic_input.changed() {
                    self.publish.topic = topic.clone();
                }
                ui.text("载荷").muted();
                let payload_input = ui.text_input(&mut payload).small().w_fill().placeholder("载荷");
                if payload_input.changed() {
                    self.publish.payload = payload.clone();
                }
                if ui.button("发送").primary().small().clicked() {
                    let t2 = self.publish.topic.clone();
                    let p2 = self.publish.payload.clone();
                    self.push(t2, p2, true);
                    ui.toast("已发送");
                }
            });
    }

    /// 状态栏：连接状态、计数、帧耗时、tooltip、右键菜单、复制。
    fn status_bar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let elapsed = self.started.elapsed().as_secs();
        let stats = format!(
            "收 {} / 发 {} / 缓冲 {}/{} / 运行 {}s",
            self.recv,
            self.sent,
            self.msgs.len(),
            MAX_LOG,
            elapsed
        );
        let conn = if self.connected { "已连接" } else { "未连接" };
        let conn_color = if self.connected {
            t.success
        } else {
            t.muted_foreground
        };
        ui.row()
            .w_fill()
            .h(28)
            .px(10)
            .gap(10)
            .items_center()
            .bg(t.surface)
            .children(|ui| {
                ui.text("●").text_color(conn_color);
                ui.text(conn).text_color(conn_color);
                ui.text(format_args!("运行时长 {elapsed}s")).text_sm();
                ui.text(format_args!("消息 {}/{}", self.msgs.len(), MAX_LOG)).text_sm();
                ui.text(format_args!("本帧 {}µs", self.last_frame_us)).text_sm();
                ui.text(format_args!(
                    "用户名[{}] 载荷[{}]",
                    self.settings.username, self.publish.payload
                ))
                .text_sm();
                ui.spacer();
                let btn = ui.button("复制统计").small().ghost().response();
                ui.tooltip(&btn, "复制统计信息到剪贴板");
                if btn.clicked() {
                    ui.copy_text(stats.clone());
                    ui.toast("已复制统计");
                }
                ui.context_menu(&btn).children(|ui| {
                    if ui.menu_item("清空日志").clicked() {
                        self.msgs.clear();
                    }
                    if ui.menu_item("压测 +5000 条").clicked() {
                        self.burst(5000);
                    }
                    if ui.menu_item("切换暂停/继续").clicked() {
                        let now = !self.paused.load(Ordering::Relaxed);
                        self.paused.store(now, Ordering::Relaxed);
                    }
                });
            });
    }

    /// 对话框：设置、关于、消息详情。
    fn dialogs(&mut self, ui: &mut Ui<'_>) {
        // 设置
        let mut save = false;
        ui.dialog("settings").title("设置").children(|ui| {
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("Broker 地址").w(110);
                ui.text_input(&mut self.settings.host).w_fill().placeholder("127.0.0.1");
            });
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("端口").w(110);
                ui.text_input(&mut self.settings.port).w_fill().placeholder("1883");
            });
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("心跳(秒)").w(110);
                ui.text_input(&mut self.settings.keepalive).w_fill().placeholder("60");
            });
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("Client ID").w(110);
                ui.text_input(&mut self.settings.client_id).w_fill();
            });
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("用户名").w(110);
                ui.text_input(&mut self.settings.username).w_fill();
            });
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("密码").w(110);
                ui.text_input(&mut self.settings.password).w_fill().password();
            });
            ui.row().w_fill().gap(8).children(|ui| {
                ui.text("软件 ID 清单来源").w(110);
                ui.checkbox(&mut self.settings.from_ftp, "FTP");
            });
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button("取消").clicked() {
                    ui.close_dialog("settings");
                }
                if ui.button("保存").primary().clicked() {
                    save = true;
                }
            });
        });
        if save {
            self.connected = true;
            ui.close_dialog("settings");
        }

        // 关于
        ui.dialog("about").title("关于").children(|ui| {
            ui.text("MQTT 智能化客户端");
            ui.text("cpui 迁移探针 · 仅用于验证 GUI 能力").muted();
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button("关闭").clicked() {
                    ui.close_dialog("about");
                }
            });
        });

        // 消息详情：完整 payload，可选中复制。
        if let Some(msg) = &self.detail {
            let body = if self.json_fmt {
                pretty_json(&msg.payload)
            } else {
                msg.payload.clone()
            };
            ui.dialog("detail").title("消息详情").children(|ui| {
                ui.text(format_args!("{}  {}", msg.time, msg.topic)).mono();
                ui.separator();
                ui.scroll().w_fill().h(320).children(|ui| {
                    ui.rich_text::<()>(|rt| {
                        rt.text(&body).mono();
                    })
                    .text_size(12)
                    .selectable()
                    .w_fill();
                });
                ui.row().w_fill().justify_end().gap(8).children(|ui| {
                    if ui.button("复制").clicked() {
                        ui.copy_text(body.clone());
                    }
                    if ui.button("关闭").primary().clicked() {
                        ui.close_dialog("detail");
                    }
                });
            });
        }
    }
}

/// payload 字节上限：超出部分截断并标注原始长度（与 rs_dash 一致）。
fn truncate_payload(payload: String) -> String {
    if payload.len() <= MAX_PAYLOAD {
        return payload;
    }
    let original_len = payload.len();
    let mut end = MAX_PAYLOAD;
    while !payload.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = payload[..end].to_string();
    out.push_str(&format!("\n…[已截断，原始 {original_len} 字节]"));
    out
}

/// 把 payload 压成一行预览：换行与连续空白折叠成空格，超长截断。
fn preview(payload: &str) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut pending_space = false;
    for ch in payload.chars() {
        if count >= PREVIEW_CHARS {
            out.push('…');
            break;
        }
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
            count += 1;
        }
    }
    out
}

/// 大小写不敏感的字节区间查找（用于搜索高亮）。
fn find_ranges(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let hay = haystack.to_lowercase();
    let ned = needle.to_lowercase();
    // 大小写折叠改变了字节长度（如 İ），此时区间无法对齐，直接放弃高亮。
    if hay.len() != haystack.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    while let Some(i) = hay[start..].find(&ned) {
        let a = start + i;
        let b = a + ned.len();
        out.push((a, b));
        start = b;
        if out.len() >= 64 {
            break;
        }
    }
    out
}

/// JSON 格式化（失败则原样返回）。
fn pretty_json(payload: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(payload) {
        Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_else(|_| payload.to_string()),
        Err(_) => payload.to_string(),
    }
}

/// 造一条假消息，格式贴近真实 MQTT 上报的 JSON。
fn fake_message(seq: u64) -> (String, String) {
    let topic = match seq % 3 {
        0 => format!("eqp/A{:02}/telemetry", seq % 12),
        1 => format!("eqp/B{:02}/status", seq % 8),
        _ => format!("factory/line{}/alarm", seq % 4),
    };
    let payload = match seq % 4 {
        0 => format!(
            "{{\"temp\":{:.1},\"hum\":{},\"status\":\"ok\",\"seq\":{}}}",
            20.0 + (seq % 100) as f64 / 10.0,
            seq % 100,
            seq
        ),
        1 => format!(
            "{{\"code\":{},\"msg\":\"设备上报正常\",\"detail\":{{\"line\":\"A{}\",\"count\":{}}}}}",
            seq % 7,
            seq % 12,
            seq % 50
        ),
        2 => format!("[1,2,3,{{\"k\":{}}}]", seq),
        _ => format!("plain text payload {seq}"),
    };
    (topic, payload)
}

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("MQTT 智能化客户端 · cpui 探针")
        .size(1200.0, 800.0)
        .min_size(900.0, 600.0)
        .decorations(false)
        .appearance(Appearance::Dark);
    cpui::run(options, Probe::new())
}