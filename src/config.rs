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

/// 读 Config.ini；UTF-8 BOM 兼容；eqpid/ftp_log_path 小写规范化并回写（尽力而为）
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
        // 回写小写（尽力而为，失败不影响启动）
        if let Ok(mut w) = Ini::load_from_str(&text) {
            if let Some(s) = w.section_mut(Some("INFO")) {
                s.insert("eqpid", cfg.eqpid.clone());
            }
            let _ = w.write_to_file_opt(path, ini::WriteOption::default());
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
}
