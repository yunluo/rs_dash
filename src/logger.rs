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
        print!("{line}");
        let _ = self.file.lock().unwrap().write_all(line.as_bytes());
    }

    fn flush(&self) {
        let _ = self.file.lock().unwrap().flush();
    }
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
    Ok(())
}
