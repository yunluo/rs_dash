use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ParamKind {
    String,
    Number,
    Combo { options: Vec<String> },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CmdParam {
    pub name: String,
    pub kind: ParamKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Command {
    pub name: String,
    #[serde(default)]
    pub topic: String,
    pub payload: String,
    #[serde(default)]
    pub params: Vec<CmdParam>,
    #[serde(default)]
    pub favorite: bool,
}

fn cmd(name: &str, payload: &str, params: &[(&str, ParamKind)]) -> Command {
    Command {
        name: name.to_string(),
        topic: String::new(),
        payload: payload.to_string(),
        params: params
            .iter()
            .map(|(n, k)| CmdParam { name: n.to_string(), kind: k.clone() })
            .collect(),
        favorite: false,
    }
}

// 计划残留：name 参数实际未使用，加 `_` 前缀消警告（保留签名以贴近计划文本）
fn s(_name: &str) -> ParamKind { ParamKind::String }
fn n(_name: &str) -> ParamKind { ParamKind::Number }

/// 31 条内置命令（与 mqtt_dash _BUILTIN_COMMANDS 对齐；参数化命令用 {param} 占位符）
pub fn builtin_commands() -> Vec<Command> {
    vec![
        cmd("系统信息", "cmd:sysinfo", &[]),
        cmd("进程列表", "cmd:process_list|{name}", &[("name", s(""))]),
        cmd("服务列表", "cmd:service_list", &[]),
        cmd("Ping", "cmd:ping|{host}|{count}", &[("host", s("")), ("count", n(""))]),
        cmd("Ipconfig", "cmd:ipconfig", &[]),
        cmd("Netstat", "cmd:netstat|{port}", &[("port", n(""))]),
        cmd("结束进程", "cmd:kill_process|{name}", &[("name", s(""))]),
        cmd("进程详情", "cmd:process_info|{pid}", &[("pid", n(""))]),
        cmd("启动服务", "cmd:start_service|{name}", &[("name", s(""))]),
        cmd("停止服务", "cmd:stop_service|{name}", &[("name", s(""))]),
        cmd("目录列表", "cmd:dir_list|{path}", &[("path", s(""))]),
        cmd("删除文件", "cmd:delete_file|{file_path}", &[("file_path", s(""))]),
        cmd("下载文件", "cmd:download_file|{ftp_path}", &[("ftp_path", s(""))]),
        cmd("上传文件", "cmd:upload_file|{local_path}", &[("local_path", s(""))]),
        cmd("上传日志", "cmd:upload_logs", &[]),
        cmd("安装应用", "cmd:install_app|{zip_path}|{local_dir}", &[("zip_path", s("")), ("local_dir", s(""))]),
        cmd("Hello", "cmd:hello", &[]),
        cmd("打开目录", "cmd:open_dir|{dir}", &[("dir", s(""))]),
        cmd("Agent状态", "cmd:agent_status", &[]),
        cmd("重启Agent", "cmd:agent_restart", &[]),
        cmd("远程截屏", "cmd:screen", &[]),
        cmd("桌面通知", "cmd:notify|{message}|{title}", &[("message", s("")), ("title", s(""))]),
        cmd("API检测", "cmd:check_api|{url}", &[("url", s(""))]),
        cmd("同步EQPID", "cmd:sync_eqpid", &[]),
        cmd("重启软件", "cmd:py_agent|restart", &[]),
        cmd("更新软件", "cmd:py_agent|update", &[]),
        cmd("安装依赖", "cmd:py_agent|install_dep|{package}", &[("package", s(""))]),
        cmd("上传日志(软件)", "cmd:py_agent|upload_log", &[]),
        cmd("上传配置", "cmd:py_agent|upload_config", &[]),
        cmd("下载配置", "cmd:py_agent|download_config", &[]),
        cmd("agent_config - 操作配置", "cmd:kaoxiang|agent_config|get|PATH|log_dir", &[]),
    ]
}

/// 把 payload 中的 {name} 占位符替换为 values[name]；无对应值时保留占位符
pub fn substitute(payload: &str, values: &HashMap<String, String>) -> String {
    let mut out = payload.to_string();
    for (k, v) in values {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

/// delete_file 防误删：参数等于受保护目录本身（归一化后）时返回 true
pub fn is_protected_dir(path: &str) -> bool {
    const BLOCKLIST: [&str; 9] = [
        "c:/pyapp", "d:/pyapp", "c:/", "c:/windows", "c:/windows/system32",
        "c:/program files", "c:/program files (x86)", "c:/programdata", "c:/users",
    ];
    let norm = path.replace('\\', "/").to_lowercase();
    let norm = norm.trim_end_matches('/');
    let norm = if norm.is_empty() { "/" } else { norm };
    BLOCKLIST.iter().any(|b| {
        let b = b.trim_end_matches('/');
        let b = if b.is_empty() { "/" } else { b };
        norm == b
    })
}

/// 读 db/commands.json；缺省/空/损坏 → 回落内置 31 条
pub fn load_commands(path: &Path) -> Vec<Command> {
    match std::fs::read(path) {
        Ok(bytes) if !bytes.is_empty() => serde_json::from_slice(&bytes).unwrap_or_else(|_| builtin_commands()),
        _ => builtin_commands(),
    }
}

/// 保存（2 空格缩进，与 mqtt_dash 观感一致）
pub fn save_commands(path: &Path, commands: &[Command]) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(commands)?;
    std::fs::write(path, json)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn builtin_list_has_31_commands() {
        assert_eq!(builtin_commands().len(), 31);
    }

    #[test]
    fn builtin_payloads_have_no_unresolved_placeholders_for_paramless_cmds() {
        for c in builtin_commands() {
            if c.params.is_empty() {
                assert!(!c.payload.contains('{'), "paramless cmd {} has placeholder", c.name);
            }
        }
    }

    #[test]
    fn substitute_replaces_named_placeholders() {
        let mut vals = HashMap::new();
        vals.insert("host".to_string(), "8.8.8.8".to_string());
        vals.insert("count".to_string(), "4".to_string());
        assert_eq!(substitute("cmd:ping|{host}|{count}", &vals), "cmd:ping|8.8.8.8|4");
    }

    #[test]
    fn substitute_keeps_unknown_placeholders() {
        let vals = HashMap::new();
        assert_eq!(substitute("cmd:x|{nope}", &vals), "cmd:x|{nope}");
    }

    #[test]
    fn protected_dirs_block_exact_matches_only() {
        assert!(is_protected_dir("C:\\Windows"));
        assert!(is_protected_dir("c:/windows/"));
        assert!(is_protected_dir("C:/PYAPP"));
        assert!(is_protected_dir("D:\\PYAPP"));
        assert!(!is_protected_dir("C:\\Windows\\System32\\drivers")); // 子路径放行
        assert!(!is_protected_dir("C:\\Windows\\notepad.exe"));
        assert!(!is_protected_dir("D:/logs"));
    }

    #[test]
    fn commands_json_roundtrip() {
        let dir = std::env::temp_dir().join("rs_dash_test_commands");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commands.json");
        let cmds = builtin_commands();
        save_commands(&path, &cmds).unwrap();
        let loaded = load_commands(&path);
        assert_eq!(loaded.len(), 31);
        assert_eq!(loaded[0].payload, cmds[0].payload);
    }

    #[test]
    fn load_falls_back_to_builtin_on_missing_or_invalid() {
        let dir = std::env::temp_dir().join("rs_dash_test_commands2");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commands.json");
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(load_commands(&path).len(), 31);
        let missing = dir.join("nope.json");
        assert_eq!(load_commands(&missing).len(), 31);
    }
}
