use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const HELLO: &str = "cmd:hello";
pub const FACTORIES: [&str; 5] = ["ha01", "ha02", "ha03", "ha05", "rpcb"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentApp {
    PyAgent,
    RsAgent,
}

impl AgentApp {
    pub fn label(self) -> &'static str {
        match self {
            AgentApp::PyAgent => "py",
            AgentApp::RsAgent => "rs",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentInfo {
    pub factory: String,
    pub app: AgentApp,
    pub group: String,
    pub device: String,
    /// 设备主题（不含 /result），可直接用于下发命令
    pub topic: String,
}

/// 探测消息：5 厂别 × 2 appid 广播 cmd:hello
pub fn probe_messages() -> Vec<(String, String)> {
    FACTORIES
        .iter()
        .flat_map(|f| {
            vec![
                (format!("{f}/py_agent"), HELLO.to_string()),
                (format!("{f}/rs_agent"), HELLO.to_string()),
            ]
        })
        .collect()
}

/// 连接成功后的自动订阅（qos 0）
pub fn discovery_subscriptions() -> Vec<(String, u8)> {
    FACTORIES
        .iter()
        .flat_map(|f| {
            vec![
                (format!("{f}/py_agent/result"), 0u8),
                (format!("{f}/rs_agent/+/+/result"), 0u8),
            ]
        })
        .collect()
}

/// 首段厂别前缀匹配（最长优先）
pub fn factory_of(first_segment: &str) -> Option<&'static str> {
    FACTORIES
        .iter()
        .filter(|f| first_segment.starts_with(**f))
        .max_by_key(|f| f.len())
        .copied()
}

fn app_of(seg: &str) -> Option<AgentApp> {
    match seg {
        "py_agent" => Some(AgentApp::PyAgent),
        "rs_agent" => Some(AgentApp::RsAgent),
        _ => None,
    }
}

/// 解析 hello 响应：topic 以 /result 结尾，payload JSON 含 filename≈探测payload + client_id
///
/// 两种响应形态统一解析：
/// - rs_agent：`{f}/rs_agent/{群组}/{设备}/result`，去掉 /result 后 4 段，群组/设备取自主题；
/// - py_agent：`{f}/py_agent/result`（固定主题），去掉 /result 后 2 段，群组/设备取自 client_id（"群组/设备"）。
pub fn parse_result(topic: &str, payload: &str) -> Option<AgentInfo> {
    let dev = topic.strip_suffix("/result")?;
    let seg: Vec<&str> = dev.split('/').collect();
    let json: serde_json::Value = serde_json::from_str(payload).ok()?;
    let filename = json.get("filename")?.as_str()?;
    if !filename.eq_ignore_ascii_case(HELLO) {
        return None;
    }
    let client_id = json.get("client_id")?.as_str()?;
    let (factory, app, group, device) = match seg.as_slice() {
        // rs_agent：群组/设备在主题里
        [f, a, g, d] => (factory_of(f)?, app_of(a)?, g.to_string(), d.to_string()),
        // py_agent：群组/设备在 client_id 里
        [f, a] => {
            let (g, d) = client_id.split_once('/')?;
            (factory_of(f)?, app_of(a)?, g.to_string(), d.to_string())
        }
        _ => return None,
    };
    let factory = factory.to_string();
    Some(AgentInfo {
        topic: format!("{factory}/{}/{group}/{device}", app_of_str(app)),
        factory,
        app,
        group,
        device,
    })
}

fn app_of_str(app: AgentApp) -> &'static str {
    match app {
        AgentApp::PyAgent => "py_agent",
        AgentApp::RsAgent => "rs_agent",
    }
}

/// 实时发现：非 result 且首段命中厂别前缀的 4 段主题
pub fn parse_live(topic: &str) -> Option<AgentInfo> {
    if topic.ends_with("/result") {
        return None;
    }
    let seg: Vec<&str> = topic.split('/').collect();
    if seg.len() != 4 {
        return None;
    }
    factory_of(seg[0])?;
    Some(AgentInfo {
        factory: seg[0].to_string(),
        app: app_of(seg[1])?,
        group: seg[2].to_string(),
        device: seg[3].to_string(),
        topic: topic.to_string(),
    })
}

/// 发现树 {厂别: {群组: [设备]}} + 去重集合；断线 clear() 后重建
#[derive(Default)]
pub struct DiscoveryParser {
    tree: BTreeMap<String, BTreeMap<String, Vec<AgentInfo>>>,
    seen: HashSet<String>,
}

impl DiscoveryParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.tree.clear();
        self.seen.clear();
    }

    pub fn tree(&self) -> &BTreeMap<String, BTreeMap<String, Vec<AgentInfo>>> {
        &self.tree
    }

    pub fn total(&self) -> usize {
        self.seen.len()
    }

    /// 返回是否新加入设备
    pub fn on_message(&mut self, topic: &str, payload: &str) -> bool {
        let info = match parse_result(topic, payload) {
            Some(i) => i,
            None => match parse_live(topic) {
                Some(i) => i,
                None => return false,
            },
        };
        if !self.seen.insert(info.topic.clone()) {
            return false;
        }
        self.tree
            .entry(info.factory.clone())
            .or_default()
            .entry(info.group.clone())
            .or_default()
            .push(info);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PY_RESULT: &str = r#"{"filename":"cmd:hello","success":true,"client_id":"ha01_cxj/ha01_cxj_01_10.89.112.187","message":"hello"}"#;
    const RS_RESULT: &str = r#"{"filename":"CMD:hello","success":true,"client_id":"ha01_cxj_01_10.89.112.187","message":"hello"}"#;

    #[test]
    fn probe_messages_cover_5_factories_x_2_appids() {
        let probes = probe_messages();
        assert_eq!(probes.len(), 10);
        assert!(probes.iter().any(|(t, _)| t == "ha01/py_agent"));
        assert!(probes.iter().any(|(t, _)| t == "ha01/rs_agent"));
        assert!(probes.iter().all(|(_, p)| p == HELLO));
    }

    #[test]
    fn discovery_subscriptions_have_both_patterns() {
        let subs = discovery_subscriptions();
        assert!(subs.iter().any(|(t, _)| t == "ha03/py_agent/result"));
        assert!(subs.iter().any(|(t, _)| t == "ha03/rs_agent/+/+/result"));
        assert_eq!(subs.len(), 10);
    }

    #[test]
    fn factory_of_longest_prefix() {
        assert_eq!(factory_of("ha01_cxj"), Some("ha01"));
        assert_eq!(factory_of("rpcb_x"), Some("rpcb"));
        assert_eq!(factory_of("unknown_xx"), None);
    }

    #[test]
    fn parse_py_agent_result() {
        let info = parse_result("ha01/py_agent/result", PY_RESULT).unwrap();
        assert_eq!(info.factory, "ha01");
        assert_eq!(info.app, AgentApp::PyAgent);
        assert_eq!(info.group, "ha01_cxj");
        assert_eq!(info.device, "ha01_cxj_01_10.89.112.187");
        assert_eq!(info.topic, "ha01/py_agent/ha01_cxj/ha01_cxj_01_10.89.112.187");
    }

    #[test]
    fn parse_rs_agent_result_case_insensitive_filename() {
        let info = parse_result("ha01/rs_agent/ha01_cxj/ha01_cxj_01_10.89.112.187/result", RS_RESULT).unwrap();
        assert_eq!(info.app, AgentApp::RsAgent);
        assert_eq!(info.group, "ha01_cxj");
        assert_eq!(info.topic, "ha01/rs_agent/ha01_cxj/ha01_cxj_01_10.89.112.187");
    }

    #[test]
    fn parse_result_rejects_bad_payload() {
        assert!(parse_result("ha01/py_agent/result", "not json").is_none());
        assert!(parse_result("ha01/py_agent/result", r#"{"filename":"cmd:sysinfo","client_id":"x"}"#).is_none());
        assert!(parse_result("ha01/py_agent", PY_RESULT).is_none()); // 不以 /result 结尾
    }

    #[test]
    fn parse_live_adds_non_result_topics_with_factory_prefix() {
        let info = parse_live("ha02/py_agent/g1/dev_10.1.1.1").unwrap();
        assert_eq!(info.factory, "ha02");
        let none = parse_live("zzz/py_agent/g1/dev").is_none();
        assert!(none);
        assert!(parse_live("ha02/py_agent/result").is_none()); // result 不走 live
    }

    #[test]
    fn parser_tree_dedup_and_clear() {
        let mut p = DiscoveryParser::new();
        assert!(p.on_message("ha01/py_agent/result", PY_RESULT));
        assert!(!p.on_message("ha01/py_agent/result", PY_RESULT)); // 去重
        assert!(p.on_message("ha01/rs_agent/g1/d_10.0.0.2/result", RS_RESULT));
        let tree = p.tree();
        assert_eq!(tree.get("ha01").and_then(|g| g.get("ha01_cxj")).map(|v| v.len()), Some(1));
        assert_eq!(tree.get("ha01").and_then(|g| g.get("g1")).map(|v| v.len()), Some(1));
        p.clear();
        assert!(p.tree().is_empty());
    }

    #[test]
    fn parse_result_rejects_unknown_factory() {
        let payload = r#"{"filename":"cmd:hello","client_id":"g/d"}"#;
        assert!(parse_result("zzz/py_agent/result", payload).is_none());
        assert!(parse_result("weird/rs_agent/g/d/result", payload).is_none());
    }

    #[test]
    fn mixed_shape_dedup_and_total() {
        let mut p = DiscoveryParser::new();
        // 同一设备：live 路径先到，py result 后到 → 去重为一条
        assert!(p.on_message("ha01/py_agent/ha01_cxj/ha01_cxj_01_10.89.112.187", ""));
        assert!(!p.on_message("ha01/py_agent/result", PY_RESULT));
        assert!(p.on_message("ha01/rs_agent/g1/d_10.0.0.2/result", RS_RESULT));
        assert_eq!(p.total(), 2);
        let tree = p.tree();
        assert_eq!(
            tree.get("ha01").map(|g| g.values().map(|v| v.len()).sum::<usize>()),
            Some(2)
        );
        p.clear();
        assert_eq!(p.total(), 0);
    }

    #[test]
    fn parse_result_rejects_bad_shapes() {
        let payload = r#"{"filename":"cmd:hello","client_id":"nodevice"}"#;
        // client_id 无 "/"（py 分支拒绝）
        assert!(parse_result("ha01/py_agent/result", payload).is_none());
        // 3 段 / 5 段 result 主题（两个分支都拒绝）
        let ok_payload = r#"{"filename":"cmd:hello","client_id":"g/d"}"#;
        assert!(parse_result("ha01/rs_agent/g/result", ok_payload).is_none());
        assert!(parse_result("ha01/rs_agent/a/b/c/result", ok_payload).is_none());
    }
}
