//! 软件 ID 清单：后台线程每小时拉取（对齐 mqtt_dash `_fetch_ftp_ids`
//! + 3600000ms QTimer）。
//!
//! 来源由设置里的 `ids_source` 决定：`"ftp"`（默认）走 FTP `nlst`（本模块），
//! `"s3"` 走 S3 `ListObjectsV2`（[`crate::s3`]，私有内网 MinIO 等，
//! path-style 加纯 HTTP）。配置在「工具 → 设置」录入（db/settings.json）；
//! 线程每轮从磁盘重读设置，保存设置会通过 [`request_refetch`] 立即触发拉取。

use crate::bridge::MqttEvent;
use crate::store::Settings;
use std::collections::BTreeMap;
use std::net::ToSocketAddrs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use suppaftp::FtpStream;

/// 厂别清单（与发现模块同一套；S3 拉取也按此遍历）
pub(crate) const FACTORIES: [&str; 5] = ["ha01", "ha02", "ha03", "ha05", "rpcb"];
/// 拉取周期（原版 3600000ms）
const FETCH_INTERVAL: Duration = Duration::from_secs(3600);
/// FTP 连接/操作超时（原版 socket 级 timeout=30s，覆盖全部后续操作）
const FTP_TIMEOUT: Duration = Duration::from_secs(30);
/// 后台线程的唤醒步长（用于提前响应 refetch 请求）
const WAKE_STEP: Duration = Duration::from_secs(10);

/// 设置保存后置位：后台线程提前结束休眠、立即重拉
static REFETCH: AtomicBool = AtomicBool::new(false);

pub fn request_refetch() {
    REFETCH.store(true, Ordering::Relaxed);
}

/// 休眠 FETCH_INTERVAL，期间每 WAKE_STEP 检查一次 refetch 请求
fn wait_interval() {
    let mut waited = Duration::ZERO;
    while waited < FETCH_INTERVAL {
        if REFETCH.swap(false, Ordering::Relaxed) {
            return;
        }
        let step = WAKE_STEP.min(FETCH_INTERVAL - waited);
        std::thread::sleep(step);
        waited += step;
    }
}

/// 拉取软件 ID 清单。
///
/// 返回 `None` = 所有厂别的 `nlst` 都失败（网络类故障，调用方保留旧清单）；
/// `Some(map)` = 至少一个厂别成功（`map` 可为空表：服务器清单确实为空，
/// 对齐原版「无论成败都 emit」的清空语义）。
pub fn fetch_ftp_ids(cfg: &Settings) -> Option<BTreeMap<String, Vec<String>>> {
    let mut result = BTreeMap::new();

    let base_path = if cfg.ftp_base_path.trim().is_empty() {
        // 用户清空了路径：回落默认，避免退化成根目录下的 /厂别
        Settings::default().ftp_base_path
    } else {
        cfg.ftp_base_path.clone()
    };

    // 解析主机（可能是域名，多地址时逐个尝试）→ 带超时连接
    let addrs = match (cfg.ftp_host.as_str(), 21).to_socket_addrs() {
        Ok(it) => it.collect::<Vec<_>>(),
        Err(e) => {
            log::warn!("软件ID FTP 地址解析失败 {}: {e}", cfg.ftp_host);
            return None;
        }
    };
    if addrs.is_empty() {
        log::warn!("软件ID FTP 地址解析结果为空: {}", cfg.ftp_host);
        return None;
    }
    let mut ftp = None;
    for addr in &addrs {
        match FtpStream::connect_timeout(*addr, FTP_TIMEOUT) {
            Ok(f) => {
                ftp = Some(f);
                break;
            }
            Err(e) => log::warn!("软件ID FTP 连接 {addr} 失败: {e}"),
        }
    }
    let mut ftp = ftp?;
    // connect_timeout 只覆盖 TCP 握手；给控制 socket 设读写超时，
    // 防止服务器半开/静默时 login/nlst 永久阻塞（对齐原版 socket 级 timeout）
    if let Err(e) = ftp.get_ref().set_read_timeout(Some(FTP_TIMEOUT)) {
        log::warn!("设置 FTP 读超时失败: {e}");
    }
    if let Err(e) = ftp.get_ref().set_write_timeout(Some(FTP_TIMEOUT)) {
        log::warn!("设置 FTP 写超时失败: {e}");
    }

    if let Err(e) = ftp.login(&cfg.ftp_user, &cfg.ftp_pass) {
        log::warn!("软件ID FTP 登录失败（用户 {}）: {e}", cfg.ftp_user);
        return None;
    }

    let base = base_path.trim_end_matches('/');
    let mut fetched_any = false;
    for factory in FACTORIES {
        let dir = format!("{base}/{factory}");
        let entries = match ftp.nlst(Some(&dir)) {
            Ok(v) => {
                fetched_any = true;
                v
            }
            Err(e) => {
                log::warn!("软件ID FTP {dir} 列目录失败: {e}");
                continue; // 该厂别失败 → 跳过（对齐原版 except continue）
            }
        };
        let mut ids = Vec::new();
        let mut mlst_failed = false;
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
                .unwrap_or_else(|_| {
                    if !mlst_failed {
                        mlst_failed = true;
                        log::info!("软件ID FTP 服务器不支持 MLST，按目录处理全部条目");
                    }
                    true
                });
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
    if fetched_any {
        Some(result)
    } else {
        None
    }
}

/// 启动软件 ID 后台线程：立即拉一次，之后每小时一次
/// （设置保存触发的 `request_refetch` 可提前唤醒）。
/// 每轮从磁盘重读 db/settings.json——设置保存后立即或最迟一个周期生效。
pub fn spawn_fetch_thread(events: async_channel::Sender<MqttEvent>) {
    std::thread::Builder::new()
        .name("ids-fetch".to_string())
        .spawn(move || loop {
            let cfg = Settings::load(Path::new("db/settings.json"));
            // 来源分派：s3 走 ListObjectsV2，其余（含空值）一律 FTP——
            // 未知值回退 FTP 保证升级旧 settings.json 行为不变
            let listing = match cfg.ids_source.as_str() {
                "s3" => crate::s3::fetch_s3_ids(&cfg),
                _ => fetch_ftp_ids(&cfg),
            };
            // 网络类全失败（None）不推送：保留 UI 上最近一次有效清单；
            // 至少一个厂别成功则推送（含空表：服务器清单确实被清空了）
            if let Some(map) = listing {
                let _ = events.send_blocking(MqttEvent::SoftwareIds(map));
            }
            wait_interval();
        })
        .expect("spawn ids-fetch thread");
}
