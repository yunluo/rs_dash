use crate::bridge::ConnParams;
use crate::commands::Command;
use crate::discovery::DiscoveryParser;
use crate::echo_filter::EchoFilter;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_LOG: usize = 5000;
pub const MAX_PAYLOAD_HISTORY: usize = 50;
const RATE_WINDOW: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConnState {
    Disconnected,
    Connecting,
    Connected,
}

#[derive(Clone, Debug)]
pub struct MsgEntry {
    pub id: u64,
    pub time: String,
    pub topic: String,
    pub payload: String,
    pub qos: u8,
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
    pub payload_history: Vec<String>,
    pub subscribe_all: bool,
    pub subscribe_result: bool,
    pub subscriptions: Vec<String>,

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
            payload_history: Vec::new(),
            subscribe_all,
            subscribe_result,
            subscriptions: Vec::new(),
            draft: None,
        }
    }

    /// 测试专用（真实构造走 new）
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
    pub fn push_entry(&mut self, topic: String, payload: String, qos: u8, sent: bool) {
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.next_id += 1;
        self.entries.push_back(MsgEntry {
            id: self.next_id,
            time,
            topic,
            payload,
            qos,
            sent,
        });
        if sent {
            self.stats_sent += 1;
        } else {
            self.stats_recv += 1;
            self.rate.push_back(Instant::now());
        }
        while self.entries.len() > MAX_LOG {
            self.entries.pop_front();
        }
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
    pub fn rate_per_sec(&self) -> u64 {
        self.rate.len() as u64 / 5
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

    /// 取走草稿（一次性；publish_bar 是唯一消费者，需在 state.update 内调用）
    pub fn take_draft(&mut self) -> Option<DraftFill> {
        self.draft.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_entry_caps_at_5000_and_counts() {
        let mut s = AppState::new_for_test();
        for i in 0..5005 {
            s.push_entry(format!("t/{i}"), "p".to_string(), 0, false);
        }
        assert_eq!(s.entries.len(), 5000);
        assert_eq!(s.stats_recv, 5005);
        assert_eq!(s.entries.front().unwrap().topic, "t/5"); // 前裁剪
    }

    #[test]
    fn sent_entries_count_separately() {
        let mut s = AppState::new_for_test();
        s.push_entry("t".into(), "p".into(), 0, true);
        s.push_entry("t".into(), "p".into(), 0, false);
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
    fn rate_per_sec_is_floor_of_window_count() {
        let mut s = AppState::new_for_test();
        for _ in 0..8 {
            s.rate.push_back(std::time::Instant::now());
        }
        assert_eq!(s.rate_per_sec(), 1); // 8/5 向下取整，区别于未剪枝的 14/5=2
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
