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
}
