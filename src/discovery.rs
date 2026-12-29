//! Agent 发现：连接后向 5 个厂别的 py_agent 广播 cmd:hello，
//! 解析 /result 响应与实时消息，构建「厂别 → 群组 → 设备」三级树。
//!
//! 只对接 py_agent（原版 mqtt_dash 的协议），不支持 rs_agent。

use std::collections::{BTreeMap, HashSet};

pub const HELLO: &str = "cmd:hello";
pub const FACTORIES: [&str; 5] = ["ha01", "ha02", "ha03", "ha05", "rpcb"];

#[derive(Clone, Debug, PartialEq)]
pub struct AgentInfo {
    pub factory: String,
    pub group: String,
    pub device: String,
    /// 设备主题（不含 /result），可直接用于下发命令
    pub topic: String,
}

/// 探测消息：5 厂别广播 cmd:hello
pub fn probe_messages() -> Vec<(String, String)> {
    FACTORIES
        .iter()
        .map(|f| (format!("{f}/py_agent"), HELLO.to_string()))
        .collect()
}

/// 连接成功后的自动订阅（qos 0）
pub fn discovery_subscriptions() -> Vec<(String, u8)> {
    FACTORIES
        .iter()
        .map(|f| (format!("{f}/py_agent/result"), 0u8))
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

/// 群组显示名：去掉「厂别/」与「py_agent/」前缀（mqtt_dash 规则）。
/// 状态栏主题菜单与主题搜索共用；返回借用切片（无前缀时原样返回）。
pub fn group_display<'a>(factory: &str, group: &'a str) -> &'a str {
    let rest = group
        .strip_prefix(factory)
        .and_then(|r| r.strip_prefix('/'))
        .unwrap_or(group);
    rest.strip_prefix("py_agent/").unwrap_or(rest)
}

/// 解析 hello 响应：`{f}/py_agent/result`，payload JSON 含 filename=cmd:hello + client_id（"群组/设备"）。
/// hello 响应只需要 filename 与 client_id 两个字段（其余字段跳过不分配）。
#[derive(serde::Deserialize)]
struct HelloPayload<'a> {
    #[serde(borrow)]
    filename: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    client_id: Option<std::borrow::Cow<'a, str>>,
}

pub fn parse_result(topic: &str, payload: &str) -> Option<AgentInfo> {
    let rest = topic.strip_suffix("/result")?;
    let mut seg = rest.split('/');
    let factory_seg = seg.next()?;
    if seg.next()? != "py_agent" || seg.next().is_some() {
        return None;
    }
    let json: HelloPayload = serde_json::from_str(payload).ok()?;
    if json.filename.as_deref() != Some(HELLO) {
        return None;
    }
    let client_id = json.client_id.as_deref()?;
    let (group, device) = client_id.split_once('/')?;
    let factory = factory_of(factory_seg)?.to_string();
    Some(AgentInfo {
        topic: format!("{factory}/py_agent/{group}/{device}"),
        factory,
        group: group.to_string(),
        device: device.to_string(),
    })
}

/// 实时发现：非 result 且首段命中厂别前缀的 4 段 py_agent 主题
pub fn parse_live(topic: &str) -> Option<AgentInfo> {
    if topic.ends_with("/result") {
        return None;
    }
    let mut seg = topic.split('/');
    let factory = seg.next()?;
    if seg.next()? != "py_agent" {
        return None;
    }
    let group = seg.next()?;
    let device = seg.next()?;
    if seg.next().is_some() {
        return None;
    }
    factory_of(factory)?;
    Some(AgentInfo {
        factory: factory.to_string(),
        group: group.to_string(),
        device: device.to_string(),
        topic: topic.to_string(),
    })
}

/// 一条消息对发现树与消息日志的影响。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MessageEffect {
    /// 是否新加入设备（用于日志「发现设备」）
    pub added: bool,
    /// 自动探测 hello 的响应 / 回显：加入发现树但不进消息日志（对齐 mqtt_dash）
    pub suppressed: bool,
}

/// 发现树 {厂别: {群组: [设备]}} + 去重集合；断线 clear() 后重建
#[derive(Default)]
pub struct DiscoveryParser {
    tree: BTreeMap<String, BTreeMap<String, Vec<AgentInfo>>>,
    seen: HashSet<String>,
    /// 自动探测过 cmd:hello 的厂别：这些厂别的 hello 响应不进日志，
    /// 直到用户手动向该厂别发送 cmd:hello 或重新探测/重连（对齐 mqtt_dash）
    auto_hello: HashSet<String>,
}

impl DiscoveryParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.tree.clear();
        self.seen.clear();
        self.auto_hello.clear();
    }

    /// 开始一轮自动 hello 探测：清空旧树并抑制各厂别的 hello 响应显示
    pub fn begin_auto_probe(&mut self) {
        self.clear();
        self.auto_hello.extend(FACTORIES.iter().map(|f| f.to_string()));
    }

    /// 用户手动发布 cmd:hello 到某厂别主题：解除该厂别的自动响应抑制
    pub fn release_auto_hello(&mut self, topic: &str, payload: &str) {
        if payload.trim() != HELLO {
            return;
        }
        let topic = topic.trim();
        for factory in FACTORIES {
            if topic.starts_with(factory) {
                self.auto_hello.remove(factory);
                break;
            }
        }
    }

    pub fn tree(&self) -> &BTreeMap<String, BTreeMap<String, Vec<AgentInfo>>> {
        &self.tree
    }

    pub fn total(&self) -> usize {
        self.seen.len()
    }

    fn insert(&mut self, info: AgentInfo) -> bool {
        let devices = self
            .tree
            .entry(info.factory.clone())
            .or_default()
            .entry(info.group.clone())
            .or_default();
        // 按设备名有序插入：状态栏主题菜单直接按树序遍历，不再每帧 clone+排序。
        // 同群组同名设备（device 含 IP，正常唯一）视为同一条。
        let pos = devices.binary_search_by(|d| d.device.as_str().cmp(info.device.as_str()));
        if pos.is_ok() {
            return false;
        }
        if !self.seen.insert(info.topic.clone()) {
            return false;
        }
        devices.insert(pos.unwrap_err(), info);
        true
    }

    pub fn on_message(&mut self, topic: &str, payload: &str) -> MessageEffect {
        // 自动探测发出的 `{factory}/py_agent` cmd:hello 被 `#` 订阅回显：同样降噪
        if payload.trim() == HELLO {
            if let Some((first, second)) = topic.split_once('/') {
                if second == "py_agent" {
                    if let Some(factory) = factory_of(first) {
                        if self.auto_hello.contains(factory) {
                            return MessageEffect {
                                added: false,
                                suppressed: true,
                            };
                        }
                    }
                }
            }
        }
        if let Some(info) = parse_result(topic, payload) {
            let suppressed = self.auto_hello.contains(info.factory.as_str());
            let added = self.insert(info);
            return MessageEffect { added, suppressed };
        }
        match parse_live(topic) {
            Some(info) => MessageEffect {
                added: self.insert(info),
                suppressed: false,
            },
            None => MessageEffect::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        discovery_subscriptions, factory_of, parse_live, parse_result, probe_messages,
        DiscoveryParser, HELLO,
    };

    const PY_RESULT: &str = r#"{"filename":"cmd:hello","success":true,"client_id":"ha01_cxj/ha01_cxj_01_10.89.112.187","message":"hello"}"#;

    #[test]
    fn probe_messages_cover_5_factories() {
        let probes = probe_messages();
        assert_eq!(probes.len(), 5);
        assert!(probes.iter().any(|(t, _)| t == "ha01/py_agent"));
        assert!(probes.iter().all(|(_, p)| p == HELLO));
        assert!(probes.iter().all(|(t, _)| !t.contains("rs_agent")));
    }

    #[test]
    fn discovery_subscriptions_only_py_agent_result() {
        let subs = discovery_subscriptions();
        assert_eq!(subs.len(), 5);
        assert!(subs.iter().any(|(t, q)| t == "ha03/py_agent/result" && *q == 0));
        assert!(subs.iter().all(|(t, _)| !t.contains("rs_agent")));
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
        assert_eq!(info.group, "ha01_cxj");
        assert_eq!(info.device, "ha01_cxj_01_10.89.112.187");
        assert_eq!(info.topic, "ha01/py_agent/ha01_cxj/ha01_cxj_01_10.89.112.187");
    }

    #[test]
    fn parse_result_rejects_rs_agent_topics() {
        let rs = r#"{"filename":"CMD:hello","success":true,"client_id":"ha01_cxj_01_10.89.112.187","message":"hello"}"#;
        assert!(parse_result("ha01/rs_agent/ha01_cxj/ha01_cxj_01_10.89.112.187/result", rs).is_none());
        assert!(parse_result("ha01/rs_agent/result", PY_RESULT).is_none());
        // filename 严格匹配 cmd:hello（不再兼容 rs_agent 的大写 CMD:hello）
        let upper = r#"{"filename":"CMD:hello","success":true,"client_id":"ha01_cxj/dev"}"#;
        assert!(parse_result("ha01/py_agent/result", upper).is_none());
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
        assert!(parse_live("zzz/py_agent/g1/dev").is_none());
        assert!(parse_live("ha02/py_agent/result").is_none()); // result 不走 live
        assert!(parse_live("ha02/rs_agent/g1/dev_10.1.1.1").is_none()); // 不支持 rs_agent
    }

    #[test]
    fn parser_tree_dedup_and_clear() {
        let mut p = DiscoveryParser::new();
        assert!(p.on_message("ha01/py_agent/result", PY_RESULT).added);
        assert!(!p.on_message("ha01/py_agent/result", PY_RESULT).added); // 去重
        let other = r#"{"filename":"cmd:hello","client_id":"g2/d_10.0.0.2"}"#;
        assert!(p.on_message("ha01/py_agent/result", other).added);
        let tree = p.tree();
        assert_eq!(tree.get("ha01").and_then(|g| g.get("ha01_cxj")).map(|v| v.len()), Some(1));
        assert_eq!(tree.get("ha01").and_then(|g| g.get("g2")).map(|v| v.len()), Some(1));
        p.clear();
        assert!(p.tree().is_empty());
    }

    #[test]
    fn auto_probe_suppresses_hello_responses_and_clears_old_tree() {
        let mut p = DiscoveryParser::new();
        p.begin_auto_probe();
        let effect = p.on_message("ha01/py_agent/result", PY_RESULT);
        assert!(effect.added, "自动 hello 响应仍应进入发现树");
        assert!(effect.suppressed, "自动 hello 响应不应进消息日志");
        // 非 hello 的普通消息不受抑制
        let live = p.on_message("ha01/py_agent/g/dev", "payload");
        assert!(live.added);
        assert!(!live.suppressed);
        // 重新探测会清空旧树
        p.begin_auto_probe();
        assert_eq!(p.total(), 0);
        assert!(p.on_message("ha01/py_agent/result", PY_RESULT).added);
    }

    #[test]
    fn manual_hello_releases_suppression_for_matching_factory() {
        let mut p = DiscoveryParser::new();
        p.begin_auto_probe();
        p.release_auto_hello("ha01/py_agent", "cmd:hello");
        // ha01 已解除抑制，ha02 仍然抑制
        assert!(!p.on_message("ha01/py_agent/result", PY_RESULT).suppressed);
        let ha02 = r#"{"filename":"cmd:hello","client_id":"g/d_10.0.0.2"}"#;
        assert!(p.on_message("ha02/py_agent/result", ha02).suppressed);
        // 非 hello 载荷不会解除
        p.release_auto_hello("ha02/py_agent", "cmd:ping");
        assert!(p.on_message("ha02/py_agent/result", ha02).suppressed);
    }

    #[test]
    fn auto_probe_echo_is_suppressed_but_manual_not_flagged() {
        let mut p = DiscoveryParser::new();
        p.begin_auto_probe();
        // 自己发的自动探测被 # 订阅回显
        let echo = p.on_message("ha03/py_agent", "cmd:hello");
        assert!(echo.suppressed);
        assert!(!echo.added);
        // 已解除抑制的厂别回显不再 suppress（是否进日志由 echo 过滤决定）
        p.release_auto_hello("ha03/py_agent", "cmd:hello");
        let manual = p.on_message("ha03/py_agent", "cmd:hello");
        assert!(!manual.suppressed);
        assert!(!manual.added);
        // clear（断开）后抑制状态清空
        p.begin_auto_probe();
        p.clear();
        assert!(!p.on_message("ha01/py_agent/result", PY_RESULT).suppressed);
    }

    #[test]
    fn parse_result_rejects_unknown_factory() {
        let payload = r#"{"filename":"cmd:hello","client_id":"g/d"}"#;
        assert!(parse_result("zzz/py_agent/result", payload).is_none());
        assert!(parse_result("ha01/rs_agent/result", payload).is_none());
    }

    #[test]
    fn mixed_shape_dedup_and_total() {
        let mut p = DiscoveryParser::new();
        // 同一设备：live 路径先到，py result 后到 → 去重为一条
        assert!(p.on_message("ha01/py_agent/ha01_cxj/ha01_cxj_01_10.89.112.187", "").added);
        assert!(!p.on_message("ha01/py_agent/result", PY_RESULT).added);
        assert_eq!(p.total(), 1);
        let tree = p.tree();
        assert_eq!(
            tree.get("ha01").map(|g| g.values().map(|v| v.len()).sum::<usize>()),
            Some(1)
        );
        p.clear();
        assert_eq!(p.total(), 0);
    }

    #[test]
    fn parse_result_rejects_bad_shapes() {
        let payload = r#"{"filename":"cmd:hello","client_id":"nodevice"}"#;
        // client_id 无 "/"（拒绝）
        assert!(parse_result("ha01/py_agent/result", payload).is_none());
        // 非 2 段 result 主题（拒绝）
        let ok_payload = r#"{"filename":"cmd:hello","client_id":"g/d"}"#;
        assert!(parse_result("ha01/py_agent/g/result", ok_payload).is_none());
        assert!(parse_result("ha01/py_agent/a/b/c/result", ok_payload).is_none());
    }
}
