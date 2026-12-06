use log::{LevelFilter, Log, Metadata, Record};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 单条日志保留天数（启动时清理更早的文件）
const LOG_RETENTION_DAYS: i64 = 30;

struct LogFile {
    day: String, // 当前文件对应的 YYYYMMDD
    file: File,
}

struct DualLogger {
    dir: PathBuf,
    inner: Mutex<LogFile>,
}

impl DualLogger {
    /// 跨零点时切换到新一天的日志文件（尽力而为：失败则继续写旧文件）。
    ///
    /// 注意：调用方持有 `inner` 锁，这里**不能**用 `log::warn!`（会重入
    /// `DualLogger::log` 对同一把非重入 Mutex 二次 lock，永久死锁），
    /// 错误只写 stderr。
    fn ensure_day(&self, guard: &mut LogFile, today: &str) {
        if guard.day == today {
            return;
        }
        match OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(format!("{today}.log")))
        {
            Ok(f) => {
                guard.file = f;
                guard.day = today.to_string();
            }
            Err(e) => {
                let _ = std::io::stderr().write_all(
                    format!("切换日志文件失败，继续写 {}: {e}\n", guard.day).as_bytes(),
                );
            }
        }
    }
}

impl Log for DualLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = chrono::Local::now();
        let line = format!(
            "{} [{}] [{}] {}\n",
            now.format("%Y-%m-%d %H:%M:%S%.3f"),
            record.level(),
            record.target(),
            record.args()
        );
        // GUI 子系统下 stdout 可能不可用（无控制台），print! 写失败会 panic，
        // 这里忽略错误：日志以文件为准，控制台只是尽力而为。
        let _ = std::io::stdout().write_all(line.as_bytes());
        let today = now.format("%Y%m%d").to_string();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_day(&mut guard, &today);
        // 锁中毒（持锁期间 panic）时继续用里面的 File：日志不应把进程带崩，
        // 也不应让 panic hook 里的日志写入二次 panic。
        let _ = guard.file.write_all(line.as_bytes());
    }

    fn flush(&self) {
        let _ = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .file
            .flush();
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

/// 删除 log_dir 下超过保留期的 `YYYYMMDD.log`。
fn cleanup_old_logs(log_dir: &Path, keep_days: i64) {
    let cutoff = chrono::Local::now().date_naive() - chrono::Duration::days(keep_days);
    let Ok(entries) = std::fs::read_dir(log_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".log") else {
            continue;
        };
        if stem.len() != 8 || !stem.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(day) = chrono::NaiveDate::parse_from_str(stem, "%Y%m%d") else {
            continue;
        };
        if day < cutoff {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// 控制台 + log/ 按天文件（跨零点自动切换）；RS_DASH_DEBUG=1 切 DEBUG
pub fn init(log_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(log_dir)?;
    cleanup_old_logs(log_dir, LOG_RETENTION_DAYS);
    let level = if std::env::var("RS_DASH_DEBUG").ok().as_deref() == Some("1") {
        LevelFilter::Debug
    } else {
        LevelFilter::Info
    };
    let today = chrono::Local::now().format("%Y%m%d").to_string();
    let file_path = log_dir.join(format!("{today}.log"));
    let file = OpenOptions::new().create(true).append(true).open(file_path)?;
    log::set_boxed_logger(Box::new(DualLogger {
        dir: log_dir.to_path_buf(),
        inner: Mutex::new(LogFile {
            day: today,
            file,
        }),
    }))?;
    log::set_max_level(level);
    install_panic_hook();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::cleanup_old_logs;
    use std::fs;

    #[test]
    fn cleanup_old_logs_removes_only_expired() {
        let dir = std::env::temp_dir().join(format!("rs_dash_test_logs_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let ancient = dir.join("20000101.log");
        let fresh = dir.join(format!(
            "{}.log",
            chrono::Local::now().format("%Y%m%d")
        ));
        let unrelated = dir.join("notes.txt");
        fs::write(&ancient, "old").unwrap();
        fs::write(&fresh, "today").unwrap();
        fs::write(&unrelated, "keep").unwrap();

        cleanup_old_logs(&dir, 30);

        assert!(!ancient.exists(), "超期日志应被删除");
        assert!(fresh.exists(), "当天日志应保留");
        assert!(unrelated.exists(), "非日志文件不应动");
        let _ = fs::remove_dir_all(&dir);
    }
}
