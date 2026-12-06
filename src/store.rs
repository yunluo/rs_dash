use serde::{Deserialize, Serialize};
use std::path::Path;

/// 主题历史：去重置顶，上限 20
pub fn add_topic(history: Vec<String>, topic: &str) -> Vec<String> {
    let mut h: Vec<String> = history.into_iter().filter(|t| t != topic).collect();
    h.insert(0, topic.to_string());
    h.truncate(20);
    h
}

pub fn load_topic_history(path: &Path) -> Vec<String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_topic_history(path: &Path, history: &[String]) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match serde_json::to_string_pretty(history).map_err(|e| anyhow::anyhow!(e)).and_then(|json| {
        std::fs::write(path, json).map_err(|e| anyhow::anyhow!(e))
    }) {
        Ok(()) => Ok(()),
        Err(e) => {
            log::warn!("保存 topic_history.json 失败: {e}");
            Err(e)
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SubscribeConfig {
    pub subscribe_all: bool,
    pub subscribe_result: bool,
}

impl Default for SubscribeConfig {
    fn default() -> Self {
        Self { subscribe_all: false, subscribe_result: true }
    }
}

impl SubscribeConfig {
    pub fn load(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match serde_json::to_string_pretty(self).map_err(|e| anyhow::anyhow!(e)).and_then(|json| {
            std::fs::write(path, json).map_err(|e| anyhow::anyhow!(e))
        }) {
            Ok(()) => Ok(()),
            Err(e) => {
                log::warn!("保存 subscribe_config.json 失败: {e}");
                Err(e)
            }
        }
    }
}

/// 应用设置（db/settings.json）：原先硬编码在代码里的地址改为设置界面录入。
/// 缺省值即原硬编码值；`#[serde(default)]` 保证旧文件缺字段时向后兼容。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// MQTT 默认服务器（连接对话框缺省值）
    pub host: String,
    /// MQTT 默认端口
    pub port: u16,
    /// MQTT 默认心跳（秒）
    pub keepalive: u64,
    /// 截图回包拼接的基础 URL（留空则不生成截图链接）
    pub screen_base_url: String,
    /// 软件 ID 清单的 FTP 服务器
    pub ftp_host: String,
    /// FTP 上软件清单的根路径（其下按厂别分子目录）
    pub ftp_base_path: String,
    pub ftp_user: String,
    /// FTP 密码（原版为 base64 硬编码；此处存明文，db/ 不入库）
    pub ftp_pass: String,
    /// 软件 ID 清单来源："ftp"（默认）或 "s3"；其他值按 ftp 处理
    pub ids_source: String,
    /// S3 endpoint，如 http://10.89.48.101:9000（不带 scheme 默认 http；
    /// 本构建按内网明文策略无 TLS 栈，显式 https 会在拉取时报错）
    pub s3_endpoint: String,
    /// S3 桶名（path-style：http://endpoint/bucket/）
    pub s3_bucket: String,
    /// S3 根前缀（其下按厂别分子前缀），如 pypi/log
    pub s3_prefix: String,
    /// S3 AccessKey（与 ak 均空时按匿名请求，不发 Authorization）
    pub s3_ak: String,
    /// S3 SecretKey（与 ftp_pass 同策略：明文存 db/，不入库）
    pub s3_sk: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            host: "10.89.65.196".to_string(),
            port: 1883,
            keepalive: 60,
            screen_base_url: "http://10.89.48.101:8080".to_string(),
            ftp_host: "10.89.48.101".to_string(),
            ftp_base_path: "/pypi/log".to_string(),
            ftp_user: "nidecuser".to_string(),
            // 原版 myevent.py 硬编码 base64 "YXZhcnk4OCE=" 的解码值
            ftp_pass: "Avary88!".to_string(),
            ids_source: String::new(), // 空 = ftp（缺省维持 FTP 行为不变）
            s3_endpoint: String::new(),
            s3_bucket: String::new(),
            s3_prefix: "pypi/log".to_string(),
            s3_ak: String::new(),
            s3_sk: String::new(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) if !bytes.is_empty() => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                // 损坏的设置文件静默回落默认值会让「连不上 broker」难以排查
                log::warn!("settings.json 解析失败，使用默认设置: {e}");
                Self::default()
            }),
            _ => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        // temp + rename 原子写：写盘中途被杀/掉电不会留下半截 JSON
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// 启动目录初始化：db/ log/ 必须存在（等价 mqtt_dash dir_init）
pub fn dir_init() -> anyhow::Result<()> {
    std::fs::create_dir_all("db")?;
    std::fs::create_dir_all("log")?;
    Ok(())
}

/// 主题选择持久化：读 db/theme.json（缺失/损坏返回 None）
pub fn load_theme_name(path: &Path) -> Option<String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(_) => None,
    }
}

/// 主题选择持久化：写 db/theme.json
pub fn save_theme_name(path: &Path, name: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string(name)?;
    std::fs::write(path, json)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_topic_newest_first_dedup_cap20() {
        let mut h: Vec<String> = Vec::new();
        for i in 0..25 {
            h = add_topic(h, &format!("t/{i}"));
        }
        assert_eq!(h.len(), 20);
        assert_eq!(h[0], "t/24");
        h = add_topic(h, "t/10");
        assert_eq!(h[0], "t/10"); // 提到最前
        let before = h.len();
        h = add_topic(h, "t/10");
        assert_eq!(h.len(), before); // 不重复计数
    }

    #[test]
    fn topic_history_json_roundtrip() {
        let dir = std::env::temp_dir().join("rs_dash_test_store");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("topic_history.json");
        save_topic_history(&path, &["a/t".to_string(), "b/t".to_string()]).unwrap();
        assert_eq!(load_topic_history(&path), vec!["a/t".to_string(), "b/t".to_string()]);
        assert_eq!(load_topic_history(&dir.join("nope.json")), Vec::<String>::new());
    }

    #[test]
    fn subscribe_config_default_and_roundtrip() {
        let dir = std::env::temp_dir().join("rs_dash_test_store");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("subscribe_config.json");
        let _ = std::fs::remove_file(&path); // 清理上次运行残留，保证默认值断言确定性
        let cfg = SubscribeConfig::load(&path);
        assert!(!cfg.subscribe_all);
        assert!(cfg.subscribe_result); // 对齐 mqtt_dash 运行值
        SubscribeConfig { subscribe_all: true, subscribe_result: false }.save(&path).unwrap();
        let cfg = SubscribeConfig::load(&path);
        assert!(cfg.subscribe_all && !cfg.subscribe_result);
    }

    #[test]
    fn subscribe_config_save_overwrites_cleanly() {
        let dir = std::env::temp_dir().join("rs_dash_test_store");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("subscribe_config_overwrite.json");
        let _ = std::fs::remove_file(&path);
        SubscribeConfig::default().save(&path).unwrap();
        SubscribeConfig { subscribe_all: true, subscribe_result: false }.save(&path).unwrap();
        let cfg = SubscribeConfig::load(&path);
        assert!(cfg.subscribe_all && !cfg.subscribe_result);
    }

    #[test]
    fn settings_roundtrip_and_backward_compat() {
        let dir = std::env::temp_dir().join("rs_dash_test_store");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let _ = std::fs::remove_file(&path);
        // 缺文件 → 默认值（即原硬编码值）
        assert_eq!(Settings::load(&path), Settings::default());
        // 保存后读回一致
        let s = Settings {
            host: "10.0.0.9".into(),
            port: 1884,
            keepalive: 120,
            screen_base_url: "http://10.1.1.1:9999".into(),
            ftp_host: "10.2.2.2".into(),
            ftp_base_path: "/pypi/log".into(),
            ftp_user: "u1".into(),
            ftp_pass: "p1".into(),
            ..Settings::default()
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        // 旧版缺字段文件 → serde(default) 兼容
        std::fs::write(&path, r#"{"host":"10.0.0.1"}"#).unwrap();
        let legacy = Settings::load(&path);
        assert_eq!(legacy.host, "10.0.0.1");
        assert_eq!(legacy.port, 1883);
        // 损坏文件 → 回落默认
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
    }
}
