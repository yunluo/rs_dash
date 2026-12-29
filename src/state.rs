use crate::bridge::ConnParams;
use crate::commands::Command;
use crate::discovery::DiscoveryParser;
use crate::echo_filter::EchoFilter;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_LOG: usize = 5000;
pub const MAX_PAYLOAD_HISTORY: usize = 50;
/// 单条消息 payload 字节上限：entries 虽有 5000 条上限，但不限字节时
/// 几条超大 payload（如误订阅到文件/图片主题）就能占掉数 GB 且永久驻留。
pub const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
/// 消息历史 payload 总字节预算：5000 条 × 64KB 最坏可达 320MB，超过预算时
/// 提前淘汰最旧消息（典型小消息 5000 条仅几百 KB，不受影响）。
pub const MAX_TOTAL_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
/// 截断尾注前缀（幂等判断用）
const TRUNCATED_PREFIX: &str = "\n…[已截断，原始 ";

/// 超长 payload 截断到字符边界，并标注原始长度。
///
/// worker 入队前会先调用一次（避免事件通道里堆积超大 payload），这里对已带
/// 截断尾注的输入原样返回，保证二次调用幂等、不会破坏尾注。
pub fn truncate_payload(payload: String) -> String {
    if payload.len() <= MAX_PAYLOAD_BYTES {
        return payload;
    }
    if let Some(idx) = payload.rfind(TRUNCATED_PREFIX) {
        // 已截断输出的总长不会超过上限 + 尾注（≤51 字节）；超长输入即使
        // 末尾恰好带同样的标记也不认（否则可构造绕过 64KB 截断）。
        if payload.ends_with(']')
            && payload.len() - idx <= 80
            && payload.len() <= MAX_PAYLOAD_BYTES + 80
        {
            return payload;
        }
    }
    let original_len = payload.len();
    let mut end = MAX_PAYLOAD_BYTES;
    while !payload.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = payload[..end].to_string();
    out.push_str(&format!("\n…[已截断，原始 {} 字节]", original_len));
    out
}

/// 截图回包前缀（与 mqtt_dash `_SCREEN_PREFIX` 一致）
const SCREEN_PREFIX: &str = "screenshot uploaded: ";

/// 检查消息是否为独立机台的截图回包，返回拼好基础地址的截图 URL。
///
/// 原版规则（mqtt_dash `_update_screen_url`）：topic 恰为 5 段（独立机台
/// `eqp_id/xxx/xxx/xxx/xxx`），payload 含前缀，路径截到首个引号/去首斜杠。
/// 基础地址为空视为禁用截图链接。
pub fn extract_screen_url(topic: &str, payload: &str, base: &str) -> Option<String> {
    if base.trim().is_empty() || topic.split('/').count() != 5 {
        return None;
    }
    let idx = payload.find(SCREEN_PREFIX)?;
    let raw = &payload[idx + SCREEN_PREFIX.len()..];
    let path = raw
        .split(['"', '\''])
        .next()
        .unwrap_or(raw)
        .trim()
        .trim_start_matches('/')
        .to_string();
    if path.is_empty() {
        return None;
    }
    Some(format!("{}/{}", base.trim_end_matches('/'), path))
}
const RATE_WINDOW: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConnState {
    Disconnected,
    Connecting,
    Connected,
}

impl ConnState {
    /// 连接状态文字（状态栏/关于弹窗共用，原三处重复映射收敛于此）
    pub fn text(self) -> &'static str {
        match self {
            ConnState::Connected => "已连接",
            ConnState::Connecting => "连接中",
            ConnState::Disconnected => "未连接",
        }
    }
}

#[derive(Clone, Debug)]
pub struct MsgEntry {
    pub id: u64,
    /// 消息到达时刻；显示/导出时才格式化（`timestamp()`），
    /// 避免每条消息入队时都分配一次时间字符串
    pub time: crate::time_util::DateTime,
    pub topic: String,
    pub payload: String,
    pub sent: bool,
}

/// 发布栏填充请求（publish_bar 是唯一消费者）
#[derive(Clone, Debug)]
pub struct DraftFill {
    pub topic: Option<String>,
    pub payload: String,
}

pub struct AppState {
    pub conn: ConnState,
    pub host: String,
    pub port: u16,
    pub client_id: String,
    pub last_conn: Option<ConnParams>,

    pub entries: VecDeque<MsgEntry>,
    /// entries 中 payload 的当前总字节数（受 MAX_TOTAL_PAYLOAD_BYTES 约束）
    payload_bytes: usize,
    pub next_id: u64,
    pub stats_recv: u64,
    pub stats_sent: u64,
    pub stats_subs: u64,
    pub rate: VecDeque<Instant>,
    pub started_at: Option<Instant>,

    pub discovery: DiscoveryParser,
    pub echo: EchoFilter,

    pub commands: Vec<Command>,
    /// 命令落盘路径（默认 db/commands.json；测试指向临时目录）
    pub commands_path: std::path::PathBuf,
    pub topic_history: Vec<String>,
    /// 主题历史有未落盘的变更（发布时置脏，UI 按 1s 节流写盘，
    /// 退出前 flush——原来每次发布都同步写一次盘）
    pub topic_history_dirty: bool,
    pub payload_history: Vec<String>,
    pub subscribe_all: bool,
    pub subscribe_result: bool,
    /// 订阅主题黑名单（MQTT 通配符模式；命中消息忽略，持久化在 subscribe_config.json）
    pub topic_blacklist: Vec<String>,
    pub subscriptions: Vec<String>,
    /// 自动订阅的 `{topic}/result`（最旧在前）；与手动订阅分开记录，
    /// LRU 淘汰时只退订自己加的，不动用户手动订阅的主题。
    pub auto_result_subs: Vec<String>,
    /// 当前主题名（持久化在 db/theme.json；切换入口在「程式 → 主题」）
    pub current_theme: String,
    /// 应用设置（db/settings.json 持久化；编辑入口在「工具 → 设置」）
    pub settings: crate::store::Settings,
    /// 软件 ID 清单（FTP 后台线程每小时拉取；状态栏「软件ID」按钮菜单）
    pub software_ids: std::collections::BTreeMap<String, Vec<String>>,
    /// 最近一次截图回包拼出的 URL（状态栏「截图」按钮的 tooltip 与打开目标）
    pub screen_url: Option<String>,

    pub draft: Option<DraftFill>,
}

impl AppState {
    pub fn new(
        commands: Vec<Command>,
        topic_history: Vec<String>,
        subscribe_all: bool,
        subscribe_result: bool,
    ) -> Self {
        Self {
            conn: ConnState::Disconnected,
            host: String::new(),
            port: 0,
            client_id: String::new(),
            last_conn: None,
            entries: VecDeque::new(),
            payload_bytes: 0,
            next_id: 0,
            stats_recv: 0,
            stats_sent: 0,
            stats_subs: 0,
            rate: VecDeque::new(),
            started_at: None,
            discovery: DiscoveryParser::new(),
            echo: EchoFilter::new(),
            commands,
            commands_path: std::path::PathBuf::from("db/commands.json"),
            topic_history,
            topic_history_dirty: false,
            payload_history: Vec::new(),
            subscribe_all,
            subscribe_result,
            topic_blacklist: Vec::new(),
            subscriptions: Vec::new(),
            auto_result_subs: Vec::new(),
            current_theme: String::new(),
            settings: crate::store::Settings::default(),
            software_ids: std::collections::BTreeMap::new(),
            screen_url: None,
            draft: None,
        }
    }

    /// 测试专用（真实构造走 new）
    #[cfg(test)]
    pub fn new_for_test() -> Self {
        let mut s = Self::new(Vec::new(), Vec::new(), false, false);
        s.commands_path = std::env::temp_dir()
            .join("rs_dash_test_state")
            .join("commands.json");
        s
    }

    // ===== 命令管理（增删改/移动/收藏 + 落盘） =====

    pub fn save_commands_to_disk(&self) {
        if let Err(e) = crate::commands::save_commands(&self.commands_path, &self.commands) {
            log::warn!("保存命令失败: {e}");
        }
    }

    /// pos 相对移动（-1 上移 / +1 下移）；越界时不做任何事
    pub fn move_command(&mut self, index: usize, pos: i32) {
        let to = index as i64 + pos as i64;
        if index >= self.commands.len() || to < 0 || to >= self.commands.len() as i64 {
            return;
        }
        self.commands.swap(index, to as usize);
        self.save_commands_to_disk();
    }

    pub fn set_command(&mut self, index: usize, cmd: Command) {
        if index >= self.commands.len() {
            return;
        }
        self.commands[index] = cmd;
        self.save_commands_to_disk();
    }

    pub fn add_command(&mut self, cmd: Command) {
        self.commands.push(cmd);
        self.save_commands_to_disk();
    }

    pub fn delete_command(&mut self, index: usize) {
        if index >= self.commands.len() {
            return;
        }
        self.commands.remove(index);
        self.save_commands_to_disk();
    }

    pub fn toggle_favorite(&mut self, index: usize) {
        if index >= self.commands.len() {
            return;
        }
        self.commands[index].favorite = !self.commands[index].favorite;
        self.save_commands_to_disk();
    }

    /// 收到/发出一条消息（sent=true 时计入发送并做回声过滤由调用方决定）
    pub fn push_entry(&mut self, topic: String, payload: String, sent: bool) {
        let payload = truncate_payload(payload);
        let time = crate::time_util::now_local();
        self.next_id += 1;
        self.payload_bytes += payload.len();
        self.entries.push_back(MsgEntry {
            id: self.next_id,
            time,
            topic,
            payload,
            sent,
        });
        if sent {
            self.stats_sent += 1;
        } else {
            self.stats_recv += 1;
            self.rate.push_back(Instant::now());
        }
        while self.entries.len() > MAX_LOG
            || (self.payload_bytes > MAX_TOTAL_PAYLOAD_BYTES && self.entries.len() > 1)
        {
            if let Some(old) = self.entries.pop_front() {
                self.payload_bytes = self.payload_bytes.saturating_sub(old.payload.len());
            } else {
                break;
            }
        }
    }

    /// 清空消息历史并释放已占用的容量（工具栏「清空日志」）。
    pub fn clear_entries(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.payload_bytes = 0;
    }

    pub fn prune_rate(&mut self) {
        let now = Instant::now();
        while let Some(front) = self.rate.front() {
            if now.duration_since(*front) > RATE_WINDOW {
                self.rate.pop_front();
            } else {
                break;
            }
        }
    }

    /// 每秒消息速率（5s 窗口均值；窗口剪枝由 1s 定时器的 prune_rate 负责）
    pub fn rate_per_sec(&self) -> f64 {
        self.rate.len() as f64 / 5.0
    }

    pub fn push_payload_history(&mut self, payload: String) {
        if self
            .payload_history
            .first()
            .map(|p| p == &payload)
            .unwrap_or(false)
        {
            return;
        }
        self.payload_history.insert(0, payload);
        self.payload_history.truncate(MAX_PAYLOAD_HISTORY);
    }

    /// 发布后自动订阅 `{topic}/result`（LRU，上限 50）。
    ///
    /// 重复发布同一主题只刷新热度不重复订阅；超过上限时退订最旧的一条
    /// （同步从 `subscriptions` 移除，统计随之更新）。
    /// 返回 (要订阅的主题, 要退订的主题)。
    pub fn auto_subscribe_result(&mut self, topic: &str) -> (Option<String>, Option<String>) {
        const MAX_AUTO_RESULT_SUBS: usize = 50;
        let rt = format!("{}/result", topic.trim_end_matches('/'));
        if let Some(pos) = self.auto_result_subs.iter().position(|x| x == &rt) {
            let v = self.auto_result_subs.remove(pos);
            self.auto_result_subs.push(v); // 刷新为最近使用
            return (None, None);
        }
        self.auto_result_subs.push(rt.clone());
        let mut unsubscribe = None;
        if self.auto_result_subs.len() > MAX_AUTO_RESULT_SUBS {
            let oldest = self.auto_result_subs.remove(0);
            self.subscriptions.retain(|x| x != &oldest);
            unsubscribe = Some(oldest);
        }
        self.subscriptions.push(rt.clone());
        self.stats_subs = self.subscriptions.len() as u64;
        (Some(rt), unsubscribe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_entry_caps_at_5000_and_counts() {
        let mut s = AppState::new_for_test();
        for i in 0..5005 {
            s.push_entry(format!("t/{i}"), "p".to_string(), false);
        }
        assert_eq!(s.entries.len(), 5000);
        assert_eq!(s.stats_recv, 5005);
        assert_eq!(s.entries.front().unwrap().topic, "t/5"); // 前裁剪
    }

    #[test]
    fn sent_entries_count_separately() {
        let mut s = AppState::new_for_test();
        s.push_entry("t".into(), "p".into(), true);
        s.push_entry("t".into(), "p".into(), false);
        assert_eq!(s.stats_sent, 1);
        assert_eq!(s.stats_recv, 1);
    }

    #[test]
    fn prune_rate_drops_stale() {
        let mut s = AppState::new_for_test();
        // 注入 6 条 6 秒前的过期记录 + 8 条新鲜记录
        for _ in 0..6 {
            s.rate.push_back(std::time::Instant::now() - std::time::Duration::from_secs(6));
        }
        for _ in 0..8 {
            s.rate.push_back(std::time::Instant::now());
        }
        s.prune_rate();
        assert_eq!(s.rate.len(), 8);
    }

    #[test]
    fn rate_per_sec_is_window_count_over_five() {
        let mut s = AppState::new_for_test();
        for _ in 0..8 {
            s.rate.push_back(std::time::Instant::now());
        }
        assert_eq!(s.rate_per_sec(), 1.6); // 8/5=1.6，一位小数可表达 <5 条/s 的低速
        let mut s2 = AppState::new_for_test();
        s2.rate.push_back(std::time::Instant::now());
        assert_eq!(s2.rate_per_sec(), 0.2); // 1/5=0.2，不再是整数除法下的恒 0
    }

    #[test]
    fn payload_budget_evicts_oldest_when_oversized() {
        let mut s = AppState::new_for_test();
        // 每条 8KB：超过 16MB 预算后应提前淘汰最旧消息（而不是等攒满 5000 条）
        let big = "a".repeat(8 * 1024);
        for i in 0..3000 {
            s.push_entry(format!("t/{i}"), big.clone(), false);
        }
        let max_entries = MAX_TOTAL_PAYLOAD_BYTES / (8 * 1024);
        assert!(s.entries.len() <= max_entries + 1, "len={}", s.entries.len());
        assert_eq!(s.stats_recv, 3000, "统计仍按收到的总条数累计");
        assert_eq!(s.entries.back().unwrap().topic, "t/2999");
        // 清空后预算归零、容量释放
        s.clear_entries();
        assert!(s.entries.is_empty());
        assert_eq!(s.payload_bytes, 0);
    }

    #[test]
    fn truncate_payload_is_idempotent() {
        let first = truncate_payload("测".repeat(40 * 1024));
        assert!(first.len() > MAX_PAYLOAD_BYTES);
        assert!(first.contains("已截断，原始"));
        let second = truncate_payload(first.clone());
        assert_eq!(second, first, "worker 与 UI 双重截断不应重复加尾注");
    }

    #[test]
    fn truncate_payload_rejects_spoofed_marker_in_oversized_input() {
        // 超过上限且末尾恰好带“已截断”标记：不能被当成已截断而放行原样返回
        let mut spoof = "a".repeat(MAX_PAYLOAD_BYTES + 1024);
        spoof.push_str("\n…[已截断，原始 5 字节]");
        let out = truncate_payload(spoof);
        assert!(out.len() <= MAX_PAYLOAD_BYTES + 80, "len={}", out.len());
        assert!(out.contains("已截断，原始"), "应重新截断并带尾注");
    }

    #[test]
    fn push_entry_truncates_oversized_payload() {
        let mut s = AppState::new_for_test();
        // 120KB，且 64KB 处不在字符边界（"汉"=3 字节，65536 % 3 = 1）
        let big = "汉".repeat(40 * 1024);
        s.push_entry("t".into(), big, false);
        let e = s.entries.back().unwrap();
        assert!(
            e.payload.len() <= crate::state::MAX_PAYLOAD_BYTES + 64,
            "截断后应不超过上限加标注长度"
        );
        assert!(e.payload.contains("已截断"), "应带截断标注");
        assert!(e.payload.ends_with("已截断，原始 122880 字节]"));
        // 短消息原样保留
        s.push_entry("t".into(), "小消息".into(), false);
        assert_eq!(s.entries.back().unwrap().payload, "小消息");
    }

    #[test]
    fn auto_subscribe_result_lru_evicts_oldest() {
        let mut s = AppState::new_for_test();
        for i in 0..50 {
            let expected = format!("t/{i}/result");
            let (sub, unsub) = s.auto_subscribe_result(&format!("t/{i}"));
            assert_eq!(sub.as_deref(), Some(expected.as_str()));
            assert!(unsub.is_none(), "上限内不应退订");
        }
        assert_eq!(s.auto_result_subs.len(), 50);
        // 第 51 个：最旧的 t/0 被退订
        let (sub, unsub) = s.auto_subscribe_result("t/50");
        assert_eq!(sub.as_deref(), Some("t/50/result"));
        assert_eq!(unsub.as_deref(), Some("t/0/result"));
        assert!(!s.subscriptions.iter().any(|x| x == "t/0/result"));
        // 重复发布只刷新热度
        let (sub, unsub) = s.auto_subscribe_result("t/1");
        assert!(sub.is_none() && unsub.is_none());
        // t/1 已刷新为最新 → 下一个淘汰的是 t/2 而不是 t/1
        let (_, unsub) = s.auto_subscribe_result("t/51");
        assert_eq!(unsub.as_deref(), Some("t/2/result"));
    }

    #[test]
    fn extract_screen_url_matches_mqtt_dash_rules() {
        let base = "http://10.89.48.101:8080";
        // 5 段主题 + 前缀 → 拼 URL（路径在前，引号/单引号截断其后内容）
        let payload = "screenshot uploaded: screens/eqp1/a.png \"taken\"";
        assert_eq!(
            extract_screen_url("eqp1/line/station/dev/cam", payload, base).as_deref(),
            Some("http://10.89.48.101:8080/screens/eqp1/a.png")
        );
        // 路径带首斜杠
        let payload2 = "screenshot uploaded: /x/y.png";
        assert_eq!(
            extract_screen_url("a/b/c/d/e", payload2, base).as_deref(),
            Some("http://10.89.48.101:8080/x/y.png")
        );
        // 单引号截断
        assert_eq!(
            extract_screen_url("a/b/c/d/e", "screenshot uploaded: x.png '12:00'", base)
                .as_deref(),
            Some("http://10.89.48.101:8080/x.png")
        );
        // 4 段主题（非独立机台）→ 忽略
        assert!(extract_screen_url("ha01/py_agent/result", payload, base).is_none());
        // 无前缀 → 忽略
        assert!(extract_screen_url("a/b/c/d/e", "hello world", base).is_none());
        // 前缀后为空 → 忽略
        assert!(extract_screen_url("a/b/c/d/e", "screenshot uploaded:   ", base).is_none());
        // 基础地址留空 → 禁用
        assert!(extract_screen_url("a/b/c/d/e", payload, "").is_none());
        // 基础地址带尾斜杠 → 不产生双斜杠
        assert_eq!(
            extract_screen_url("a/b/c/d/e", "screenshot uploaded: x.png", "http://h:1/")
                .as_deref(),
            Some("http://h:1/x.png")
        );
    }

    #[test]
    fn payload_history_dedup_consecutive_and_caps_50() {
        let mut s = AppState::new_for_test();
        s.push_payload_history("a".into());
        s.push_payload_history("a".into()); // 连续去重
        assert_eq!(s.payload_history.len(), 1);
        for i in 0..60 {
            s.push_payload_history(format!("v{i}"));
        }
        assert_eq!(s.payload_history.len(), 50);
        assert_eq!(s.payload_history[0], "v59");
    }

    fn cmd(name: &str, payload: &str) -> crate::commands::Command {
        crate::commands::Command {
            name: name.to_string(),
            topic: String::new(),
            payload: payload.to_string(),
            params: Vec::new(),
            favorite: false,
        }
    }

    #[test]
    fn move_command_swaps_and_respects_bounds() {
        let mut s = AppState::new_for_test();
        s.commands = vec![cmd("a", "1"), cmd("b", "2"), cmd("c", "3")];
        s.move_command(1, -1);
        assert_eq!(s.commands[0].name, "b");
        assert_eq!(s.commands[1].name, "a");
        s.move_command(0, -1); // 已在顶部：不动
        assert_eq!(s.commands[0].name, "b");
        s.move_command(2, 1); // 已在底部：不动
        assert_eq!(s.commands[2].name, "c");
        s.move_command(9, -1); // 越界索引：不动
        assert_eq!(s.commands.len(), 3);
    }

    #[test]
    fn set_add_delete_and_favorite_persist() {
        let mut s = AppState::new_for_test();
        s.commands = vec![cmd("a", "1")];
        s.set_command(0, cmd("a2", "11"));
        assert_eq!(s.commands[0].payload, "11");
        s.add_command(cmd("b", "2"));
        assert_eq!(s.commands.len(), 2);
        s.toggle_favorite(1);
        assert!(s.commands[1].favorite);
        s.toggle_favorite(1);
        assert!(!s.commands[1].favorite);
        s.delete_command(0);
        assert_eq!(s.commands.len(), 1);
        assert_eq!(s.commands[0].name, "b");
        // 越界操作不 panic
        s.set_command(5, cmd("x", "x"));
        s.delete_command(5);
        s.toggle_favorite(5);
        assert_eq!(s.commands.len(), 1);

        // 落盘后可重新读回（save_commands_to_disk 已由上面的操作触发）
        let loaded = crate::commands::load_commands(&s.commands_path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "b");
    }
}
