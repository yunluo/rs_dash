//! 软件 ID 清单：后台线程每小时从 FTP 拉取（对齐 mqtt_dash `_fetch_ftp_ids`
//! + 3600000ms QTimer）。
//!
//! FTP 配置在「工具 → 设置」录入（db/settings.json）；线程每轮从磁盘重读设置，
//! 保存后最迟一个周期生效。

use crate::bridge::MqttEvent;
use crate::store::Settings;
use std::collections::BTreeMap;
use std::net::ToSocketAddrs;
use std::path::Path;
use std::time::Duration;
use suppaftp::FtpStream;

/// 厂别清单（与发现模块同一套）
const FACTORIES: [&str; 5] = ["ha01", "ha02", "ha03", "ha05", "rpcb"];
/// 拉取周期（原版 3600000ms）
const FETCH_INTERVAL: Duration = Duration::from_secs(3600);
/// FTP 连接/操作超时（原版 30s）
const FTP_TIMEOUT: Duration = Duration::from_secs(30);

/// 拉取软件 ID 清单：`{厂别: [软件ID]}`（BTreeMap 保证厂别与 ID 有序）。
/// 单个厂别失败跳过该厂别，整体失败返回空表（对齐原版 try/except 语义）。
pub fn fetch_ftp_ids(cfg: &Settings) -> BTreeMap<String, Vec<String>> {
    let mut result = BTreeMap::new();
    // 解析主机名（配置里通常就是 IP）→ 取首个地址，用带超时的连接
    let addr = match (cfg.ftp_host.as_str(), 21).to_socket_addrs() {
        Ok(mut it) => match it.next() {
            Some(a) => a,
            None => {
                log::warn!("软件ID FTP 地址解析失败: {}", cfg.ftp_host);
                return result;
            }
        },
        Err(e) => {
            log::warn!("软件ID FTP 地址解析失败 {}: {e}", cfg.ftp_host);
            return result;
        }
    };
    let mut ftp = match FtpStream::connect_timeout(addr, FTP_TIMEOUT) {
        Ok(f) => f,
        Err(e) => {
            log::warn!("软件ID FTP 连接失败 {}: {e}", cfg.ftp_host);
            return result;
        }
    };
    if let Err(e) = ftp.login(&cfg.ftp_user, &cfg.ftp_pass) {
        log::warn!("软件ID FTP 登录失败（用户 {}）: {e}", cfg.ftp_user);
        return result;
    }

    let base = cfg.ftp_base_path.trim_end_matches('/');
    for factory in FACTORIES {
        let dir = format!("{base}/{factory}");
        let entries = match ftp.nlst(Some(&dir)) {
            Ok(v) => v,
            Err(_) => continue, // 该厂别目录不存在 → 跳过（对齐原版 except continue）
        };
        let mut ids = Vec::new();
        for entry in entries {
            // nlst 返回的可能是全路径或裸名：取末段作为软件 ID
            let app_id = entry.rsplit('/').next().unwrap_or(&entry).trim().to_string();
            if app_id.is_empty() {
                continue;
            }
            // 只收目录（软件 ID 是目录名）。suppaftp 的 mlst 返回原始 MLST 行
            // （形如 `type=dir;size=...; /path`），直接查 type 事实；
            // 服务器不支持 MLST 时按目录处理——宁可多显示也不清空清单
            let is_dir = ftp
                .mlst(Some(&entry))
                .map(|line| line.to_ascii_lowercase().contains("type=dir"))
                .unwrap_or(true);
            if is_dir {
                ids.push(app_id);
            }
        }
        if !ids.is_empty() {
            ids.sort();
            result.insert(factory.to_string(), ids);
        }
    }
    let _ = ftp.quit();
    result
}

/// 启动软件 ID 后台线程：立即拉一次，之后每小时一次。
/// 每轮从磁盘重读 db/settings.json——设置保存后最迟一个周期生效。
pub fn spawn_fetch_thread(events: async_channel::Sender<MqttEvent>) {
    std::thread::Builder::new()
        .name("ftp-ids".to_string())
        .spawn(move || loop {
            let cfg = Settings::load(Path::new("db/settings.json"));
            let map = fetch_ftp_ids(&cfg);
            // 失败（空表）不推送：保留 UI 上最近一次有效清单
            if !map.is_empty() {
                let _ = events.send_blocking(MqttEvent::SoftwareIds(map));
            }
            std::thread::sleep(FETCH_INTERVAL);
        })
        .expect("spawn ftp-ids thread");
}
