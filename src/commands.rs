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

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct CmdParam {
    pub name: String,
    pub kind: ParamKind,
}

/// `CmdParam` 的反序列化中间结构，兼容两种 params 形态：
/// - 本项目：`{"name": "host", "kind": "string" | "number" | {"combo": {"options": [...]}}}`
/// - mqtt_dash：`{"name": "host", "label": "host", "type": "string" | "number" | "combo", "options": [...]}`
///
/// mqtt_dash 的 `label` 只用于它自己的参数对话框显示，这里忽略（未知字段默认跳过）。
#[derive(Deserialize)]
struct CmdParamRaw {
    name: String,
    #[serde(default)]
    kind: Option<ParamKind>,
    #[serde(default, rename = "type")]
    ty: Option<String>,
    #[serde(default)]
    options: Option<Vec<String>>,
}

impl<'de> Deserialize<'de> for CmdParam {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = CmdParamRaw::deserialize(deserializer)?;
        let kind = match (raw.kind, raw.ty.as_deref()) {
            // 本项目形态优先
            (Some(kind), _) => kind,
            (None, Some("number")) => ParamKind::Number,
            (None, Some("combo")) => ParamKind::Combo {
                options: raw.options.unwrap_or_default(),
            },
            // 未知/缺省 type 回落 string（与 mqtt_dash `_extract_param_entries` 一致）
            (None, _) => ParamKind::String,
        };
        Ok(CmdParam {
            name: raw.name,
            kind,
        })
    }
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

/// 内置命令统一形态：topic 固定 `cmd/request`、无参数定义。
///
/// 与 mqtt_dash `_BUILTIN_COMMANDS`（`command_panel.py:87-275`）逐字一致：
/// 原版内置命令的 payload 是**固定示例值**（不是 `{param}` 模板），`params` 全为空，
/// 因此双击即填充、不弹参数框。`topic` 字段在原版仅用于展示（管理对话框 tooltip /
/// 参数对话框标签），发布时始终取发布栏当前主题。
fn cmd(name: &str, payload: &str) -> Command {
    Command {
        name: name.to_string(),
        topic: "cmd/request".to_string(),
        payload: payload.to_string(),
        params: Vec::new(),
        favorite: false,
    }
}

/// 31 条内置命令，与 mqtt_dash `_BUILTIN_COMMANDS` 逐条对齐（顺序、名称、topic、payload、params）。
pub fn builtin_commands() -> Vec<Command> {
    vec![
        cmd("sysinfo - 系统信息", "cmd:sysinfo"),
        cmd("process_list - 进程列表", "cmd:process_list|python"),
        cmd("service_list - Windows服务", "cmd:service_list"),
        cmd("ping - 网络延迟", "cmd:ping|8.8.8.8|4"),
        cmd("ipconfig - 网卡IP配置", "cmd:ipconfig"),
        cmd("netstat - 网络连接", "cmd:netstat|8080"),
        cmd("kill_process - 终止进程", "cmd:kill_process|python.exe"),
        cmd("process_info - 进程详情", "cmd:process_info|1234"),
        cmd("start_service - 启动服务", "cmd:start_service|W32Time"),
        cmd("stop_service - 停止服务", "cmd:stop_service|W32Time"),
        cmd("dir_list - 列出目录", "cmd:dir_list|C:\\"),
        cmd("delete_file - 删除文件", "cmd:delete_file|C:\\temp.txt"),
        cmd("download_file - FTP下载文件", "cmd:download_file|/pypi/test.py"),
        cmd("upload_file - FTP上传文件", "cmd:upload_file|C:\\log\\1.txt"),
        cmd("upload_logs - 上传日志", "cmd:upload_logs"),
        cmd("install_app - 安装应用", "cmd:install_app|/tool/myapp.zip|D:\\apps"),
        cmd("hello - 健康检查", "cmd:hello"),
        cmd("open_dir - 打开目录", "cmd:open_dir|C:\\logs"),
        cmd("agent_status - Agent状态", "cmd:agent_status"),
        cmd("agent_restart - 重启Agent", "cmd:agent_restart"),
        cmd("screen - 截屏上传", "cmd:screen"),
        cmd("notify - 气泡通知", "cmd:notify|消息内容|通知标题"),
        cmd(
            "check_api - API连通检测",
            "cmd:check_api|http://10.89.65.50:8036/api/GetProductdetailByLot",
        ),
        cmd("sync_eqpid - 同步eqpid", "cmd:sync_eqpid"),
        cmd("restart - 重启APP", "cmd:py_agent|restart"),
        cmd("update - 更新APP", "cmd:py_agent|update"),
        cmd("install_dep - 安装Python依赖", "cmd:py_agent|install_dep|requests"),
        cmd("upload_log - 上传py_agent日志", "cmd:py_agent|upload_log"),
        cmd("upload_config - 上传py_agent配置", "cmd:py_agent|upload_config"),
        cmd("download_config - 下载py_agent配置", "cmd:py_agent|download_config"),
        cmd("agent_config - 操作配置", "cmd:kaoxiang|agent_config|get|PATH|log_dir"),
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
        "c:/pyapp", "d:/pyapp", "c:", "c:/windows", "c:/windows/system32",
        "c:/program files", "c:/program files (x86)", "c:/programdata", "c:/users",
    ];
    // 归一化：反斜杠→斜杠、小写、折叠连续斜杠、去掉 "." 段（含结尾的 "."），
    // ".." 不折叠（视为非受保护目录本身的写法，交给调用方拦截提示）
    let norm = path.replace('\\', "/").to_lowercase();
    let mut segs: Vec<&str> = Vec::new();
    for seg in norm.split('/') {
        match seg {
            "" | "." => {}
            s => segs.push(s),
        }
    }
    // 根形式 "C:"/"C:/" 归一为 "c:"（无空段可加）；带子路径时以 "/" 连接
    let norm = if segs.is_empty() {
        String::new()
    } else {
        segs.join("/")
    };
    BLOCKLIST.iter().any(|b| norm == *b)
}

/// 从 payload 提取 `cmd:delete_file|<path>` 的目标路径（前缀大小写不敏感）。
///
/// 必须用 `get` 而不是 `p[..n]`：前缀长 16 字节，普通中文消息的字节长度
/// 很容易 ≥16 且第 16 字节落在多字节字符中间——切片会 panic（发布路径
/// 每次都会调用本函数，属于崩溃级缺陷）。
pub fn delete_file_target(payload: &str) -> Option<String> {
    const PREFIX: &str = "cmd:delete_file|";
    let p = payload.trim();
    let head = p.get(..PREFIX.len())?;
    if !head.eq_ignore_ascii_case(PREFIX) {
        return None;
    }
    // 前缀匹配成功 ⇒ 前 16 字节全为 ASCII ⇒ 后续切片必在字符边界上，安全
    Some(p[PREFIX.len()..].trim().to_string())
}

/// payload 是否为应被拦截的 delete_file（目标恰为受保护目录本身）
pub fn is_blocked_delete(payload: &str) -> bool {
    delete_file_target(payload)
        .map(|t| is_protected_dir(&t))
        .unwrap_or(false)
}

/// 参数定义序列化：每行一个 `名称[:类型[:选项1|选项2]]`
pub fn serialize_params(params: &[CmdParam]) -> String {
    params
        .iter()
        .map(|p| match &p.kind {
            ParamKind::String => p.name.clone(),
            ParamKind::Number => format!("{}:number", p.name),
            ParamKind::Combo { options } => {
                format!("{}:combo:{}", p.name, options.join("|"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 解析参数定义文本；未知类型回落 string
pub fn parse_params(text: &str) -> Vec<CmdParam> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let segs: Vec<&str> = line.split(':').collect();
            let name = segs[0].trim().to_string();
            if name.is_empty() {
                return None;
            }
            let kind = match segs.get(1).map(|s| s.trim()) {
                Some("number") => ParamKind::Number,
                Some("combo") => ParamKind::Combo {
                    options: segs
                        .get(2)
                        .map(|s| {
                            s.split('|')
                                .map(|o| o.trim().to_string())
                                .filter(|o| !o.is_empty())
                                .collect()
                        })
                        .unwrap_or_default(),
                },
                _ => ParamKind::String,
            };
            Some(CmdParam { name, kind })
        })
        .collect()
}

/// 命令集合签名：任一字段变化都要重建列表（面板/管理对话框共用）
#[allow(dead_code)]
pub fn commands_signature(commands: &[Command]) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    commands.len().hash(&mut h);
    for c in commands {
        c.name.hash(&mut h);
        c.topic.hash(&mut h);
        c.payload.hash(&mut h);
        c.params.len().hash(&mut h);
        for p in &c.params {
            p.name.hash(&mut h);
        }
        c.favorite.hash(&mut h);
    }
    h.finish()
}

/// 读 db/commands.json；缺省/空/损坏 → 回落内置 31 条
pub fn load_commands(path: &Path) -> Vec<Command> {
    match std::fs::read(path) {
        Ok(bytes) if !bytes.is_empty() => match serde_json::from_slice(&bytes) {
            Ok(cmds) => cmds,
            Err(e) => {
                log::warn!("commands.json 解析失败，回落内置命令: {e}");
                backup_unparsable(path);
                builtin_commands()
            }
        },
        _ => builtin_commands(),
    }
}

/// 解析失败时把原文件另存为 `<path>.bak`。
/// 否则回落到内置命令后，任何一次命令变更（增删改/移动/收藏）都会用内置列表
/// 覆盖 `db/commands.json`，用户原有命令将不可恢复。
fn backup_unparsable(path: &Path) {
    let backup = std::path::PathBuf::from(format!("{}.bak", path.display()));
    match std::fs::copy(path, &backup) {
        Ok(_) => log::warn!("已将无法解析的命令文件备份到 {}", backup.display()),
        Err(e) => log::warn!("备份 {} 失败: {e}", backup.display()),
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

    /// 内置命令与 mqtt_dash `_BUILTIN_COMMANDS`（command_panel.py:87-275）逐字对齐，
    /// 顺序、名称、topic、payload、params 全部锁定，防止再次漂移。
    #[test]
    fn builtin_matches_mqtt_dash_exactly() {
        const EXPECTED: [(&str, &str); 31] = [
            ("sysinfo - 系统信息", "cmd:sysinfo"),
            ("process_list - 进程列表", "cmd:process_list|python"),
            ("service_list - Windows服务", "cmd:service_list"),
            ("ping - 网络延迟", "cmd:ping|8.8.8.8|4"),
            ("ipconfig - 网卡IP配置", "cmd:ipconfig"),
            ("netstat - 网络连接", "cmd:netstat|8080"),
            ("kill_process - 终止进程", "cmd:kill_process|python.exe"),
            ("process_info - 进程详情", "cmd:process_info|1234"),
            ("start_service - 启动服务", "cmd:start_service|W32Time"),
            ("stop_service - 停止服务", "cmd:stop_service|W32Time"),
            ("dir_list - 列出目录", "cmd:dir_list|C:\\"),
            ("delete_file - 删除文件", "cmd:delete_file|C:\\temp.txt"),
            ("download_file - FTP下载文件", "cmd:download_file|/pypi/test.py"),
            ("upload_file - FTP上传文件", "cmd:upload_file|C:\\log\\1.txt"),
            ("upload_logs - 上传日志", "cmd:upload_logs"),
            ("install_app - 安装应用", "cmd:install_app|/tool/myapp.zip|D:\\apps"),
            ("hello - 健康检查", "cmd:hello"),
            ("open_dir - 打开目录", "cmd:open_dir|C:\\logs"),
            ("agent_status - Agent状态", "cmd:agent_status"),
            ("agent_restart - 重启Agent", "cmd:agent_restart"),
            ("screen - 截屏上传", "cmd:screen"),
            ("notify - 气泡通知", "cmd:notify|消息内容|通知标题"),
            (
                "check_api - API连通检测",
                "cmd:check_api|http://10.89.65.50:8036/api/GetProductdetailByLot",
            ),
            ("sync_eqpid - 同步eqpid", "cmd:sync_eqpid"),
            ("restart - 重启APP", "cmd:py_agent|restart"),
            ("update - 更新APP", "cmd:py_agent|update"),
            ("install_dep - 安装Python依赖", "cmd:py_agent|install_dep|requests"),
            ("upload_log - 上传py_agent日志", "cmd:py_agent|upload_log"),
            ("upload_config - 上传py_agent配置", "cmd:py_agent|upload_config"),
            ("download_config - 下载py_agent配置", "cmd:py_agent|download_config"),
            ("agent_config - 操作配置", "cmd:kaoxiang|agent_config|get|PATH|log_dir"),
        ];

        let cmds = builtin_commands();
        assert_eq!(cmds.len(), EXPECTED.len());
        for (c, (name, payload)) in cmds.iter().zip(EXPECTED) {
            assert_eq!(c.name, name, "名称与 mqtt_dash 不一致");
            assert_eq!(c.payload, payload, "{name} 的 payload 与 mqtt_dash 不一致");
            assert_eq!(c.topic, "cmd/request", "{name} 的 topic 应为 cmd/request");
            assert!(c.params.is_empty(), "{name} 不应带参数定义");
            assert!(!c.favorite, "{name} 默认不收藏");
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
    fn protected_dirs_handle_root_and_oblique_forms() {
        // 根形式（带/不带斜杠）
        assert!(is_protected_dir("C:"));
        assert!(is_protected_dir("C:/"));
        assert!(is_protected_dir("c:\\"));
        // 前缀相邻目录不拦截（防止未来改成前缀匹配的回归）
        assert!(!is_protected_dir("C:/pyapp2"));
        assert!(!is_protected_dir("D:/pyapp_x"));
        // 已知加固行为：连续斜杠与 "." 段折叠
        assert!(is_protected_dir("c://windows"));
        assert!(is_protected_dir("C:/Windows/."));
        // ".." 不折叠：视为不同路径，不拦截（由参数对话框提示兜底）
        assert!(!is_protected_dir("C:/Windows/.."));
        // substitute 字面量匹配保证：{a} 不误伤 {ab}
        let mut vals = std::collections::HashMap::new();
        vals.insert("a".to_string(), "XX".to_string());
        assert_eq!(substitute("cmd:x|{ab}", &vals), "cmd:x|{ab}");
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

    #[test]
    fn cmd_param_accepts_native_and_mqtt_dash_shapes() {
        // 本项目形态
        let native: CmdParam = serde_json::from_str(r#"{"name":"host","kind":"string"}"#).unwrap();
        assert_eq!(
            native,
            CmdParam {
                name: "host".into(),
                kind: ParamKind::String
            }
        );
        let native_combo: CmdParam = serde_json::from_str(
            r#"{"name":"mode","kind":{"combo":{"options":["fast","slow"]}}}"#,
        )
        .unwrap();
        assert_eq!(
            native_combo.kind,
            ParamKind::Combo {
                options: vec!["fast".into(), "slow".into()]
            }
        );

        // mqtt_dash 形态：type + label + options（label 被忽略）
        let py: CmdParam =
            serde_json::from_str(r#"{"name":"count","label":"次数","type":"number"}"#).unwrap();
        assert_eq!(
            py,
            CmdParam {
                name: "count".into(),
                kind: ParamKind::Number
            }
        );
        let py_combo: CmdParam = serde_json::from_str(
            r#"{"name":"mode","label":"模式","type":"combo","options":["fast","slow"]}"#,
        )
        .unwrap();
        assert_eq!(
            py_combo.kind,
            ParamKind::Combo {
                options: vec!["fast".into(), "slow".into()]
            }
        );

        // 未知 type 回落 string；kind 与 type 并存时以 kind 为准
        let unknown: CmdParam = serde_json::from_str(r#"{"name":"x","type":"weird"}"#).unwrap();
        assert_eq!(unknown.kind, ParamKind::String);
        let both: CmdParam =
            serde_json::from_str(r#"{"name":"x","kind":"number","type":"string"}"#).unwrap();
        assert_eq!(both.kind, ParamKind::Number);

        // 缺 kind/type 仍回落 string，不再整份文件解析失败
        let bare: CmdParam = serde_json::from_str(r#"{"name":"x","label":"y"}"#).unwrap();
        assert_eq!(bare.kind, ParamKind::String);
    }

    #[test]
    fn delete_file_target_no_panic_on_multibyte_payload() {
        // 回归：第 16 字节落在多字节字符中间时不得 panic（发布路径每次都会调用）。
        // "通知：设备已重启" = 24 字节，字符边界在 3/6/9/12/15/18/21，16 不在其上。
        assert_eq!(delete_file_target("通知：设备已重启"), None);
        // 长度不足前缀的多字节 payload
        assert_eq!(delete_file_target("汉字内容"), None);
        // 边界恰好对齐的多字节 payload 也不误判
        assert_eq!(delete_file_target("汉字汉字汉字汉字汉字汉字"), None);
        // 正常提取不受影响
        assert_eq!(
            delete_file_target("cmd:delete_file|C:\\temp.txt").as_deref(),
            Some("C:\\temp.txt")
        );
        // 前缀后紧跟中文路径
        assert_eq!(
            delete_file_target("cmd:delete_file|D:\\数据\\文件.txt").as_deref(),
            Some("D:\\数据\\文件.txt")
        );
    }

    #[test]
    fn load_commands_accepts_mqtt_dash_file() {
        let dir = std::env::temp_dir().join("rs_dash_test_commands_py_shape");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commands.json");
        std::fs::write(
            &path,
            r#"[
              {"name":"sysinfo - 系统信息","topic":"cmd/request","payload":"cmd:sysinfo","params":[]},
              {"name":"custom ping","topic":"cmd/request","payload":"cmd:ping|{host}|{count}",
               "params":[{"name":"host","label":"host","type":"string"},
                         {"name":"count","label":"count","type":"number"}]}
            ]"#,
        )
        .unwrap();
        let cmds = load_commands(&path);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].topic, "cmd/request");
        assert_eq!(cmds[1].params.len(), 2);
        assert_eq!(cmds[1].params[0].kind, ParamKind::String);
        assert_eq!(cmds[1].params[1].kind, ParamKind::Number);
        // 不应产生备份（解析成功）
        assert!(!std::path::PathBuf::from(format!("{}.bak", path.display())).exists());
    }

    #[test]
    fn load_commands_backs_up_unparsable_file() {
        let dir = std::env::temp_dir().join("rs_dash_test_commands_backup");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commands.json");
        let broken = r#"[{"name":"x","payload":"cmd:x","params":[{"kind":"bogus"}]}]"#;
        std::fs::write(&path, broken).unwrap();

        assert_eq!(load_commands(&path).len(), 31);

        let backup = std::path::PathBuf::from(format!("{}.bak", path.display()));
        assert!(backup.exists(), "解析失败时应生成 .bak");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), broken);
    }

    #[test]
    fn delete_file_target_extracts_path_case_insensitively() {
        assert_eq!(
            delete_file_target("cmd:delete_file|C:\\temp.txt").as_deref(),
            Some("C:\\temp.txt")
        );
        assert_eq!(
            delete_file_target("  CMD:Delete_File| D:/logs/a.txt  ").as_deref(),
            Some("D:/logs/a.txt")
        );
        // 非 delete_file / 前缀不完整 → None
        assert!(delete_file_target("cmd:delete_file").is_none());
        assert!(delete_file_target("cmd:dir_list|C:\\").is_none());
    }

    #[test]
    fn blocked_delete_only_for_protected_dir_itself() {
        assert!(is_blocked_delete("cmd:delete_file|C:\\Windows"));
        assert!(is_blocked_delete("cmd:delete_file|c:/pyapp"));
        assert!(!is_blocked_delete("cmd:delete_file|C:\\Windows\\notepad.exe"));
        assert!(!is_blocked_delete("cmd:delete_file|D:/logs/a.txt"));
        assert!(!is_blocked_delete("cmd:sysinfo"));
    }

    #[test]
    fn params_serialize_parse_roundtrip() {
        let params = vec![
            CmdParam { name: "host".into(), kind: ParamKind::String },
            CmdParam { name: "count".into(), kind: ParamKind::Number },
            CmdParam {
                name: "mode".into(),
                kind: ParamKind::Combo { options: vec!["fast".into(), "slow".into()] },
            },
        ];
        let text = serialize_params(&params);
        assert_eq!(text, "host\ncount:number\nmode:combo:fast|slow");
        assert_eq!(parse_params(&text), params);
    }

    #[test]
    fn parse_params_defaults_and_skips_blanks() {
        let parsed = parse_params("\n  host  \n\ncount:number\nmode:combo\nweird:xyz\n");
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0], CmdParam { name: "host".into(), kind: ParamKind::String });
        assert_eq!(parsed[1].kind, ParamKind::Number);
        assert_eq!(parsed[2].kind, ParamKind::Combo { options: vec![] });
        // 未知类型回落 string
        assert_eq!(parsed[3].kind, ParamKind::String);
        assert!(parse_params("").is_empty());
    }
}
