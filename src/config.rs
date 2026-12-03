use ini::Ini; // rust-ini 0.21 的 lib target 名为 ini（非 rust_ini）
use std::path::Path;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub appid: String,
    pub eqpid: String,
    pub ftp_log_path: String,
    pub ftp_data_path: String,
    pub h2api: String,
    pub h3api: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            appid: "rs_dash".to_string(),
            eqpid: "test".to_string(),
            ftp_log_path: String::new(),
            ftp_data_path: String::new(),
            h2api: String::new(),
            h3api: String::new(),
        }
    }
}

/// 读 Config.ini；UTF-8 BOM 兼容；eqpid/ftp_log_path 小写规范化；eqpid 小写化后回写（仅在确有变化时，尽力而为）
pub fn load_config(path: &Path) -> AppConfig {
    let mut cfg = AppConfig::default();
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => return cfg,
    };
    let text = String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string();
    let ini = match Ini::load_from_str(&text) {
        Ok(i) => i,
        Err(e) => {
            log::warn!("Config.ini 解析失败，使用默认配置: {e}");
            return cfg;
        }
    };
    if let Some(v) = ini.section(Some("INFO")).and_then(|s| s.get("appid")) {
        cfg.appid = v.to_string();
    }
    if let Some(v) = ini.section(Some("INFO")).and_then(|s| s.get("eqpid")) {
        cfg.eqpid = v.to_lowercase();
        // 回写小写：仅在确有变化时执行（对齐 mqtt_dash，steady-state 文件不被重写）
        if cfg.eqpid != v {
            if let Ok(mut w) = Ini::load_from_str(&text) {
                if let Some(s) = w.section_mut(Some("INFO")) {
                    s.insert("eqpid", cfg.eqpid.clone());
                }
                let _ = w.write_to_file_opt(path, ini::WriteOption::default());
            }
        }
    }
    if let Some(v) = ini.section(Some("PATH")).and_then(|s| s.get("ftp_log_path")) {
        cfg.ftp_log_path = v.to_lowercase();
    }
    if let Some(v) = ini.section(Some("PATH")).and_then(|s| s.get("ftp_data_path")) {
        cfg.ftp_data_path = v.to_lowercase();
    }
    if let Some(v) = ini.section(Some("API")).and_then(|s| s.get("h2api")) {
        cfg.h2api = v.to_string();
    }
    if let Some(v) = ini.section(Some("API")).and_then(|s| s.get("h3api")) {
        cfg.h3api = v.to_string();
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ini_and_lowercases_eqpid() {
        let dir = std::env::temp_dir().join("rs_dash_test_config");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Config.ini");
        std::fs::write(&path, "\u{feff}[INFO]\r\nappid = rs_dash\r\neqpid = HA01_CXJ_01\r\n[PATH]\r\nftp_log_path = /Pypi/Log/ha01\r\n").unwrap();
        let cfg = load_config(&path);
        assert_eq!(cfg.appid, "rs_dash");
        assert_eq!(cfg.eqpid, "ha01_cxj_01"); // 小写规范化
        assert_eq!(cfg.ftp_log_path, "/pypi/log/ha01");
    }

    #[test]
    fn missing_file_returns_defaults() {
        let cfg = load_config(std::path::Path::new("Z:/nope/Config.ini"));
        assert_eq!(cfg.appid, "rs_dash");
        assert_eq!(cfg.eqpid, "test");
    }

    #[test]
    fn no_rewrite_when_eqpid_already_lowercase() {
        let dir = std::env::temp_dir().join("rs_dash_test_config");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Config_stable.ini");
        std::fs::write(&path, "[INFO]\r\nappid = rs_dash\r\neqpid = ha01_cxj_01\r\n[PATH]\r\nftp_log_path = /pypi/log/ha01\r\n; comment\r\n[DATA]\r\nx = y\r\n").unwrap();
        let before = std::fs::read(&path).unwrap();
        let cfg = load_config(&path);
        assert_eq!(cfg.eqpid, "ha01_cxj_01");
        let after = std::fs::read(&path).unwrap();
        assert_eq!(before, after); // steady-state 不重写
    }

    #[test]
    fn rewrite_preserves_other_sections() {
        let dir = std::env::temp_dir().join("rs_dash_test_config");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Config_rewrite.ini");
        std::fs::write(&path, "[INFO]\r\nappid = rs_dash\r\neqpid = HA01\r\n[DATA]\r\nx = y\r\n").unwrap();
        let cfg = load_config(&path);
        assert_eq!(cfg.eqpid, "ha01");
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(after.contains("[DATA]"), "其他 section 必须保留");
        assert!(after.contains("x = y") || after.contains("x=y"), "DATA 键值必须保留");
        assert!(after.contains("ha01"), "eqpid 已回写为小写");
    }
}
