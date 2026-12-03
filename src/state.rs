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
        Self::new(Vec::new(), Vec::new(), false, false)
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

    /// 每秒消息速率（5s 窗口均值）
    pub fn rate_per_sec(&mut self) -> u64 {
        self.prune_rate();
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
    fn rate_counts_only_last_5s() {
        let mut s = AppState::new_for_test();
        s.push_entry("t".into(), "p".into(), 0, false);
        // 注入 6 秒前的时间戳
        s.rate.push_front(std::time::Instant::now() - std::time::Duration::from_secs(6));
        assert_eq!(s.rate_per_sec(), 0); // 旧窗口被剪掉，仅剩 1 条 / 5s = 0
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
}
