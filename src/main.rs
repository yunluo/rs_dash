// GUI 子系统：避免启动时弹出黑色控制台窗口。
// `not(test)` 保证 cargo test 的测试 harness 仍是控制台子系统，测试输出不受影响。
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod bridge;
mod commands;
mod config;
mod discovery;
mod echo_filter;
mod logger;
mod mqtt_worker;
mod s3;
mod single_instance;
mod state;
mod store;
mod software;
mod theme;
mod version;
mod widgets;
mod win32;

use app::RootView;
use bridge::{MqttEvent, MqttHandle, MqttRequest};
use gpui_kit::component::{TitleBar, WindowExt as _};
use gpui_kit::*;
use state::{AppState, ConnState};
use std::io::Write as _;
use std::time::Duration;

gpui_kit::actions!(
    rs_dash,
    [
        FocusSearch,
        ToggleFullscreen,
        OpenTopicSearch,
        ScrollLogHome,
        ScrollLogEnd,
        ScrollLogPageUp,
        ScrollLogPageDown
    ]
);

/// Ctrl+F 的聚焦目标（由 MessageLogView 注册）
pub struct SearchTarget(pub Option<gpui::Entity<gpui_kit::component::input::InputState>>);

impl gpui::Global for SearchTarget {}

/// Ctrl+Shift+F 主题搜索对话框的状态目标（app_state 建好后注册）
pub struct TopicSearchTarget(pub gpui::Entity<AppState>);

impl gpui::Global for TopicSearchTarget {}

/// 消息日志滚动快捷键（Home/End/PgUp/PgDn）的路由目标（MessageLogView 建好时注册）
pub struct LogTarget(pub Option<gpui::Entity<widgets::message_log::MessageLogView>>);

impl gpui::Global for LogTarget {}

/// Home/End/PgUp/PgDn 统一路由：取全局 LogTarget，defer 到窗口更新栈外执行。
/// 任何聚焦的输入框（搜索框/发布栏/对话框输入）都会先消费这四键移动光标
/// （Input 的绑定挂在更深的 context 上优先派发），不会落到这里；
/// 对话框打开时忽略，避免操作后台日志。
fn route_scroll_log(
    cx: &mut App,
    f: impl Fn(
        &mut widgets::message_log::MessageLogView,
        &mut gpui::Context<widgets::message_log::MessageLogView>,
    ) + 'static,
) {
    let Some(target) = cx.try_global::<LogTarget>().and_then(|g| g.0.clone()) else {
        return;
    };
    cx.defer(move |cx| {
        let Some(handle) = cx.active_window() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            if window.has_active_dialog(cx) {
                return;
            }
            target.update(cx, f);
        });
    });
}

/// 启动阶段的致命失败：弹框告知用户 + 尽力写 stderr + 退出。
///
/// GUI 子系统下没有控制台，eprintln! 写失败还会 panic，所以可见反馈以弹框为准。
fn startup_fail(msg: &str) -> ! {
    win32::message_box_error(version::APP_TITLE, msg);
    let _ = std::io::stderr().write_all(format!("{msg}\n").as_bytes());
    std::process::exit(1);
}

fn main() {
    if !single_instance::acquire() {
        startup_fail("rs_dash 已在运行，请先关闭已启动的实例。");
    }
    if let Err(e) = store::dir_init() {
        startup_fail(&format!("目录初始化失败（无法创建 db/ 与 log/）: {e}"));
    }
    // 日志失败不阻止启动，但没有日志会很难排查，弹框告知后继续。
    if let Err(e) = logger::init(std::path::Path::new("log")) {
        win32::message_box_error(
            version::APP_TITLE,
            &format!("日志初始化失败，将继续启动但没有日志: {e}"),
        );
    }
    let cfg = config::load_config(std::path::Path::new("Config.ini"));
    let cmd_list = commands::load_commands(std::path::Path::new("db/commands.json"));
    let topic_history = store::load_topic_history(std::path::Path::new("db/topic_history.json"));
    let sub_cfg = store::SubscribeConfig::load(std::path::Path::new("db/subscribe_config.json"));
    log::info!(
        "rs_dash {} 启动 appid={} eqpid={}",
        version::APP_VERSION,
        cfg.appid,
        cfg.eqpid
    );

    application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            init(cx);
            // 主题：恢复上次选择（db/theme.json；缺省德拉库拉），即时生效
            let saved_theme = store::load_theme_name(std::path::Path::new("db/theme.json"))
                .unwrap_or_default();
            let current_theme = theme::apply_named(&saved_theme, cx);
            // 应用设置：地址类配置（db/settings.json；缺省 = 原硬编码值）
            let settings = store::Settings::load(std::path::Path::new("db/settings.json"));

            // Ctrl+F：聚焦消息日志搜索框（全局动作 + 全局路由，焦点在任何面板都生效）
            // F11：切换全屏（标题栏也有「全屏」按钮）
            // Ctrl+Shift+F：主题搜索对话框（工具菜单 / 状态栏「主题」菜单同入口）
            cx.bind_keys([
                KeyBinding::new("ctrl-f", FocusSearch, None),
                KeyBinding::new("f11", ToggleFullscreen, None),
                KeyBinding::new("ctrl-shift-f", OpenTopicSearch, None),
                // 消息日志滚动：全局绑定；焦点在输入框时被输入框绑定优先消费
                KeyBinding::new("home", ScrollLogHome, None),
                KeyBinding::new("end", ScrollLogEnd, None),
                KeyBinding::new("pageup", ScrollLogPageUp, None),
                KeyBinding::new("pagedown", ScrollLogPageDown, None),
            ]);
            cx.on_action(|_: &ToggleFullscreen, cx| {
                // 动作派发发生在窗口更新栈内，直接 handle.update 会失败（同 FocusSearch 的坑）
                cx.defer(move |cx| {
                    let Some(handle) = cx.active_window() else {
                        return;
                    };
                    let _ = handle.update(cx, |_, window, _| window.toggle_fullscreen());
                });
            });
            cx.on_action(|_: &FocusSearch, cx| {
                let Some(target) = cx.try_global::<SearchTarget>().and_then(|g| g.0.clone()) else {
                    return;
                };
                // 动作派发发生在窗口更新栈内，直接 update 会失败 → 推迟到本轮 effect 末尾
                cx.defer(move |cx| {
                    let Some(handle) = cx.active_window() else {
                        return;
                    };
                    let _ = handle.update(cx, move |_, window, cx| {
                        // 对话框打开时不抢焦点：否则后续按键会落到背景搜索框，
                        // 而模态对话框看起来像失去响应。
                        if window.has_active_dialog(cx) {
                            return;
                        }
                        target.update(cx, |s, cx| s.focus_handle(cx).focus(window, cx));
                    });
                });
            });

            cx.on_action(|_: &OpenTopicSearch, cx| {
                let Some(state) = cx.try_global::<TopicSearchTarget>().map(|g| g.0.clone()) else {
                    return;
                };
                // 动作派发发生在窗口更新栈内，开对话框推迟到本轮 effect 末尾（同 ToggleFullscreen）
                cx.defer(move |cx| {
                    let Some(handle) = cx.active_window() else {
                        return;
                    };
                    let _ = handle.update(cx, |_, window, cx| {
                        // 已有对话框（含搜索框自身）打开时忽略重复快捷键，避免叠层
                        if window.has_active_dialog(cx) {
                            return;
                        }
                        widgets::topic_search::open_topic_search_dialog(window, cx, state.clone());
                    });
                });
            });

            // 消息日志滚动快捷键
            cx.on_action(|_: &ScrollLogHome, cx| {
                route_scroll_log(cx, |v, cx| v.scroll_log_home(cx));
            });
            cx.on_action(|_: &ScrollLogEnd, cx| {
                route_scroll_log(cx, |v, cx| v.scroll_log_end(cx));
            });
            cx.on_action(|_: &ScrollLogPageUp, cx| {
                route_scroll_log(cx, |v, cx| v.scroll_log_page(true, cx));
            });
            cx.on_action(|_: &ScrollLogPageDown, cx| {
                route_scroll_log(cx, |v, cx| v.scroll_log_page(false, cx));
            });

            let app_state = cx.new(|_| {
                AppState::new(
                    cmd_list,
                    topic_history,
                    sub_cfg.subscribe_all,
                    sub_cfg.subscribe_result,
                )
            });
            app_state.update(cx, |s, _| {
                s.current_theme = current_theme.to_string();
                // 恢复应用设置（缺省值 = 原硬编码地址）
                s.settings = settings;
            });
            // 主题搜索（Ctrl+Shift+F）需要 app_state，注册到全局供动作路由取用
            cx.set_global(TopicSearchTarget(app_state.clone()));
            let (req_tx, req_rx) = async_channel::unbounded::<MqttRequest>();
            // 保活：Sender 必须存活到进程退出，否则 worker 会立刻收到通道关闭并退出。
            // 由 RootView/StatusBar 持有该句柄。
            let mqtt = MqttHandle::new(req_tx);
            // 启动时恢复“自动订阅 #”预设（worker 在 ConnAck 后重放订阅集合）
            if sub_cfg.subscribe_all {
                app_state.update(cx, |s, cx| {
                    if !s.subscriptions.iter().any(|t| t == "#") {
                        s.subscriptions.push("#".to_string());
                        s.stats_subs = s.subscriptions.len() as u64;
                    }
                    cx.notify();
                });
                mqtt.subscribe("#".to_string(), 0);
            }
            // 有界事件通道：洪峰下 producer（poll 任务）等待 UI 消费形成背压，
            // 而不是让事件无限堆积直到内存耗尽。1024 条 × 数 KB payload ≈ 上限几 MB。
            // Sender 需要再分一份给软件 ID 后台线程，所以在这里创建。
            let (ev_tx, events) = async_channel::bounded::<MqttEvent>(1024);
            mqtt_worker::start(req_rx, ev_tx.clone());
            // 软件 ID 后台线程（每小时从 FTP 拉取；复用事件通道推送）
            software::spawn_fetch_thread(ev_tx);

            // MQTT 事件 → AppState（UI 桥接任务）
            // 批量消费：一次 update 把通道里积压的事件最多取 256 条处理完，只 notify 一次；
            // 批间让出执行权，洪峰下绘制与 1s 定时器不被饿死（事件通道有界，见 mqtt_worker::start）。
            cx.spawn({
                let state = app_state.clone();
                async move |cx| {
                    while let Ok(first) = events.recv().await {
                        // ThreadDead 需要在批处理结束后弹框（弹框需要 Window，批内拿不到）
                        let mut thread_dead = false;
                        cx.update(|cx| {
                            state.update(cx, |s, cx| {
                                let mut pending = Some(first);
                                for _ in 0..256 {
                                    let ev = match pending.take() {
                                        Some(e) => e,
                                        None => match events.try_recv() {
                                            Ok(e) => e,
                                            Err(_) => break,
                                        },
                                    };
                                    match ev {
                                        MqttEvent::Connecting => {
                                            s.conn = ConnState::Connecting
                                        }
                                        MqttEvent::Connected {
                                            host,
                                            port,
                                            client_id,
                                        } => {
                                            s.conn = ConnState::Connected;
                                            s.host = host;
                                            s.port = port;
                                            s.client_id = client_id;
                                            s.started_at = Some(std::time::Instant::now());
                                            s.discovery.clear();
                                        }
                                        MqttEvent::Disconnected => {
                                            s.conn = ConnState::Disconnected;
                                            s.started_at = None;
                                            s.discovery.clear();
                                        }
                                        MqttEvent::Message { topic, payload } => {
                                            if !s.echo.suppressed(&topic, &payload) {
                                                s.push_entry(topic.clone(), payload.clone(), false);
                                                if s.discovery.on_message(&topic, &payload) {
                                                    log::info!("发现设备: {topic}");
                                                }
                                            }
                                            // 截图回包捕获（独立机台 5 段主题 + 固定前缀）
                                            if let Some(url) = state::extract_screen_url(
                                                &topic,
                                                &payload,
                                                &s.settings.screen_base_url,
                                            ) {
                                                s.screen_url = Some(url);
                                            }
                                        }
                                        MqttEvent::ThreadDead => {
                                            s.conn = ConnState::Disconnected;
                                            s.started_at = None;
                                            s.discovery.clear();
                                            thread_dead = true;
                                        }
                                        MqttEvent::SoftwareIds(map) => {
                                            s.software_ids = map;
                                        }
                                    }
                                }
                                cx.notify();
                            });
                            // MQTT 线程异常退出（终态）：弹框告知，不能无声无息
                            if thread_dead {
                                if let Some(handle) = cx.active_window() {
                                    let _ = handle.update(cx, |_, window, cx| {
                                        window.open_alert_dialog(cx, move |alert, _, _| {
                                            alert
                                                .title("MQTT 线程已停止")
                                                .description(
                                                    "MQTT 后台线程发生异常并已退出（不可恢复）。\n请重启 rs_dash 后重新连接。",
                                                )
                                        });
                                    });
                                }
                            }
                        });
                        // 批间让出：给绘制与 1s 定时器执行机会
                        cx.background_executor()
                            .timer(Duration::from_millis(1))
                            .await;
                    }
                }
            })
            .detach();

            // 1s 状态栏刷新（时长/速率）
            cx.spawn({
                let state = app_state.clone();
                async move |cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_secs(1))
                            .await;
                        cx.update(|cx| {
                            state.update(cx, |s, cx| {
                                s.prune_rate();
                                cx.notify();
                            });
                        });
                    }
                }
            })
            .detach();

            let status = cx.new(|cx| {
                widgets::status_bar::StatusBarView::new(app_state.clone(), cx)
            });
            // 用 TitleBar 配套的窗口选项：隐藏系统标题栏（appears_transparent），
            // 由 RootView 里自绘的 TitleBar 负责拖动与最小化/最大化/关闭按钮。
            let mut options = TitleBar::window_options();
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1200.), px(800.)),
                cx,
            )));
            if let Some(tb) = options.titlebar.as_mut() {
                // 任务栏 / Alt+Tab 显示的窗口标题（自绘标题栏的文案在 app.rs）
                tb.title = Some("MQTT智能化客户端".into());
            }
            open_window(
                options,
                cx,
                |window, cx| {
                    let pubbar = cx.new(|cx| {
                        widgets::publish_bar::PublishBarView::new(
                            app_state.clone(),
                            mqtt.clone(),
                            window,
                            cx,
                        )
                    });
                    let log = cx.new(|cx| {
                        widgets::message_log::MessageLogView::new(
                            app_state.clone(),
                            window,
                            cx,
                        )
                    });
                    let panel = cx.new(|cx| {
                        widgets::command_panel::CommandPanelView::new(app_state.clone(), cx)
                    });
                    cx.new(|_| RootView {
                        state: app_state.clone(),
                        mqtt: mqtt.clone(),
                        status,
                        log,
                        panel,
                        pubbar,
                    })
                },
            )
            .unwrap_or_else(|e| startup_fail(&format!("窗口创建失败: {e}")));
        });
}
