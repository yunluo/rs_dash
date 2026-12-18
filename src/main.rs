//! GUI 子系统：避免启动时弹出黑色控制台窗口。
//! `not(test)` 保证 cargo test 的测试 harness 仍是控制台子系统，测试输出不受影响。
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod blacklist;
mod bridge;
mod commands;
mod config;
mod discovery;
mod echo_filter;
mod export;
mod ftp;
mod logo;
mod logger;
mod mqtt_worker;
mod single_instance;
mod state;
mod store;
mod software;
mod theme;
mod time_util;
mod version;
mod widgets;
mod win32;

use app::{Action, RootApp};
use bridge::{MqttEvent, MqttHandle};
use cpui::{Keymap, Options};
use state::{AppState, ConnState};
use std::io::Write as _;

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

    // 主题：恢复上次选择（db/theme.json；缺省德拉库拉），即时生效
    let saved_theme = store::load_theme_name(std::path::Path::new("db/theme.json")).unwrap_or_default();
    let (palette, theme) = theme::theme_by_name(&saved_theme);
    // 窗口/界面状态（db/ui_state.json；缺省 1200×800）
    let ui_state =
        store::UiState::load(std::path::Path::new("db/ui_state.json")).sane();

    let mut state = AppState::new(
        cmd_list,
        topic_history,
        sub_cfg.subscribe_all,
        sub_cfg.subscribe_result,
    );
    // 应用设置（db/settings.json；缺省值 = 原硬编码地址）
    state.settings = store::Settings::load(std::path::Path::new("db/settings.json"));
    state.topic_blacklist = sub_cfg.topic_blacklist.clone();
    state.current_theme = palette.name.to_string();

    // 有界事件通道：洪峰下 producer（poll 任务）等待 UI 消费形成背压，
    // 而不是让事件无限堆积直到内存耗尽。1024 条 × 数 KB payload ≈ 上限几 MB。
    let (ev_tx, events) = async_channel::bounded::<MqttEvent>(1024);
    // MQTT 请求通道（无界）：UI → worker
    let (req_tx, req_rx) = async_channel::unbounded::<bridge::MqttRequest>();
    // 保活：Sender 必须存活到进程退出，否则 worker 会立刻收到通道关闭并退出。
    // 由 RootApp/StatusBar 持有该句柄。
    let mqtt = MqttHandle::new(req_tx);
    mqtt_worker::start(req_rx, ev_tx.clone());
    // 软件 ID 后台线程（每小时从 FTP 拉取；复用事件通道推送）
    software::spawn_fetch_thread(ev_tx);

    // 启动时恢复“自动订阅 #”预设（worker 在 ConnAck 后重放订阅集合）
    if sub_cfg.subscribe_all {
        if !state.subscriptions.iter().any(|t| t == "#") {
            state.subscriptions.push("#".to_string());
            state.stats_subs = state.subscriptions.len() as u64;
        }
        mqtt.subscribe("#".to_string(), 0);
    }

    // 快捷键：与原 gpui 版一致
    let keymap = Keymap::new()
        .bind("ctrl-f", Action::FocusSearch)
        .bind("f11", Action::ToggleFullscreen)
        .bind("ctrl-shift-f", Action::OpenTopicSearch)
        .bind("home", Action::ScrollLogHome)
        .bind("end", Action::ScrollLogEnd)
        .bind("pageup", Action::ScrollLogPageUp)
        .bind("pagedown", Action::ScrollLogPageDown);

    // 字体与原 gpui 版一致：界面 Microsoft YaHei，消息日志 Consolas
    let mut fonts = cpui::FontSet::default();
    fonts.ui = vec![cpui::FontSpec::Name("Microsoft YaHei".into())];
    fonts.mono = vec![cpui::FontSpec::Name("Consolas".into())];

    let mut options = Options::new(version::APP_TITLE)
        .size(ui_state.width, ui_state.height)
        .min_size(store::UiState::MIN_WIDTH, store::UiState::MIN_HEIGHT)
        // 无系统标题栏：由 RootView 自绘标题栏（拖动/最小化/最大化/关闭）
        .decorations(false)
        .appearance(palette.appearance())
        .keymap(keymap);
    if let (Some(x), Some(y)) = (ui_state.x, ui_state.y) {
        options = options.position(x, y);
    }
    options.themes = (theme, theme);
    options.fonts = fonts;

    let mut app = RootApp::new(state, mqtt, events);
    app.applied_theme = palette.name.to_string();
    app.restore_ui_state(ui_state);
    if let Err(e) = cpui::run(options, app) {
        startup_fail(&format!("窗口创建失败: {e}"));
    }
}

/// 供测试与探针复用：连接状态文字。
#[allow(dead_code)]
fn conn_text(conn: ConnState) -> &'static str {
    match conn {
        ConnState::Connected => "已连接",
        ConnState::Connecting => "连接中",
        ConnState::Disconnected => "未连接",
    }
}