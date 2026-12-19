use std::collections::hash_map::DefaultHasher;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(2);
/// 2s 窗口内最多保留的标记条数（高频发布时防止队列无界增长）
const MAX_ENTRIES: usize = 1024;

/// 发布回声抑制：2s 内同 topic+payload 的消息不再写入日志（发布本身照常进行）。
/// 调用模式（见 state.rs 的 publish/receive 路径）：
///   let suppressed = echo.suppressed(&t, &p); // 先查
///   echo.mark(&t, &p);                        // 无论结果都标记
///   if !suppressed { /* 写日志 */ }
/// `mark` 会顺带清理过期记录；`suppressed` 只读不过滤存储。
///
/// 为降低内存，只保存 topic+payload 的 64 位哈希与时间戳（不再复制整段 payload）。
pub struct EchoFilter {
    entries: VecDeque<(u64, Instant)>,
}

fn hash_pair(topic: &str, payload: &str) -> u64 {
    let mut h = DefaultHasher::new();
    topic.hash(&mut h);
    // 混入长度，避免拼接歧义
    payload.len().hash(&mut h);
    payload.hash(&mut h);
    h.finish()
}

impl EchoFilter {
    pub fn new() -> Self {
        Self { entries: Default::default() }
    }

    pub fn mark(&mut self, topic: &str, payload: &str) {
        self.prune();
        self.entries
            .push_back((hash_pair(topic, payload), Instant::now()));
        while self.entries.len() > MAX_ENTRIES {
            self.entries.pop_front();
        }
    }

    pub fn suppressed(&self, topic: &str, payload: &str) -> bool {
        // 绝大多数消息到达时队列为空（只有刚发布过才非空），
        // 空表直接返回可避免对最多 64KB 的 payload 做一次哈希。
        if self.entries.is_empty() {
            return false;
        }
        let now = Instant::now();
        let want = hash_pair(topic, payload);
        self.entries
            .iter()
            .any(|(h, at)| *h == want && now.duration_since(*at) <= TTL)
    }

    fn prune(&mut self) {
        let now = Instant::now();
        while let Some((_, at)) = self.entries.front() {
            if now.duration_since(*at) > TTL {
                self.entries.pop_front();
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{hash_pair, EchoFilter, MAX_ENTRIES};
    use std::time::{Duration, Instant};

    #[test]
    fn marks_then_suppresses_same_topic_payload() {
        let mut f = EchoFilter::new();
        f.mark("a/b", "cmd:hello");
        assert!(f.suppressed("a/b", "cmd:hello"));
    }

    #[test]
    fn does_not_suppress_other_payload() {
        let mut f = EchoFilter::new();
        f.mark("a/b", "cmd:hello");
        assert!(!f.suppressed("a/b", "cmd:sysinfo"));
        assert!(!f.suppressed("c/d", "cmd:hello"));
    }

    #[test]
    fn expires_after_ttl() {
        let mut f = EchoFilter { entries: Default::default() };
        // 直接注入 3 秒前的记录，绕过真实等待
        f.entries
            .push_back((hash_pair("a", "b"), Instant::now() - Duration::from_secs(3)));
        assert!(!f.suppressed("a", "b"));
        // prune 后内部为空
        f.mark("x", "y");
        assert_eq!(f.entries.len(), 1);
    }

    #[test]
    fn mark_prunes_expired_first() {
        let mut f = EchoFilter { entries: Default::default() };
        f.entries
            .push_back((hash_pair("a", "b"), Instant::now() - Duration::from_secs(3)));
        f.mark("n", "m");
        assert_eq!(f.entries.len(), 1);
        assert!(f.suppressed("n", "m"));
    }

    #[test]
    fn caps_queue_length() {
        let mut f = EchoFilter::new();
        for i in 0..MAX_ENTRIES + 50 {
            f.mark("t", &format!("p{i}"));
        }
        assert_eq!(f.entries.len(), MAX_ENTRIES);
        // 最旧的已被淘汰，最近一条仍可命中
        assert!(f.suppressed("t", &format!("p{}", MAX_ENTRIES + 49)));
        assert!(!f.suppressed("t", "p0"));
    }
}
