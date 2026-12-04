use log::{LevelFilter, Log, Metadata, Record};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

struct DualLogger {
    file: Mutex<File>,
}

impl Log for DualLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} [{}] [{}] {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            record.level(),
            record.target(),
            record.args()
        );
        // GUI 子系统下 stdout 可能不可用（无控制台），print! 写失败会 panic，
        // 这里忽略错误：日志以文件为准，控制台只是尽力而为。
        let _ = std::io::stdout().write_all(line.as_bytes());
        // 锁中毒（持锁期间 panic）时继续用里面的 File：日志不应把进程带崩，
        // 也不应让 panic hook 里的日志写入二次 panic。
        let _ = self
            .file
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_all(line.as_bytes());
    }

    fn flush(&self) {
        let _ = self.file.lock().unwrap_or_else(|e| e.into_inner()).flush();
    }
}

/// panic 信息写进日志文件。
///
/// GUI 子系统下没有控制台，默认 panic hook 的输出用户看不到，崩溃现场会完全丢失。
/// `PanicHookInfo` 的 Display 已包含位置与消息。
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("PANIC {info}");
        log::error!("{msg}");
        let _ = std::io::stderr().write_all(format!("{msg}\n").as_bytes());
    }));
}

/// 控制台 + log/ 按天文件；RS_DASH_DEBUG=1 切 DEBUG
pub fn init(log_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(log_dir)?;
    let level = if std::env::var("RS_DASH_DEBUG").ok().as_deref() == Some("1") {
        LevelFilter::Debug
    } else {
        LevelFilter::Info
    };
    let file_path = log_dir.join(format!("{}.log", chrono::Local::now().format("%Y%m%d")));
    let file = OpenOptions::new().create(true).append(true).open(file_path)?;
    log::set_boxed_logger(Box::new(DualLogger {
        file: Mutex::new(file),
    }))?;
    log::set_max_level(level);
    install_panic_hook();
    Ok(())
}
