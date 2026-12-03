use std::collections::VecDeque;
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(2);

/// 发布回声抑制：2s 内同 topic+payload 的消息不再写入日志（发布本身照常进行）。
/// 调用模式（见 state.rs 的 publish/receive 路径）：
///   let suppressed = echo.suppressed(&t, &p); // 先查
///   echo.mark(&t, &p);                        // 无论结果都标记
///   if !suppressed { /* 写日志 */ }
/// `mark` 会顺带清理过期记录；`suppressed` 只读不过滤存储。
pub struct EchoFilter {
    entries: VecDeque<(String, String, Instant)>,
}

impl EchoFilter {
    pub fn new() -> Self {
        Self { entries: Default::default() }
    }

    pub fn mark(&mut self, topic: &str, payload: &str) {
        self.prune();
        self.entries.push_back((topic.to_string(), payload.to_string(), Instant::now()));
    }

    pub fn suppressed(&self, topic: &str, payload: &str) -> bool {
        let now = Instant::now();
        self.entries
            .iter()
            .any(|(t, p, at)| t == topic && p == payload && now.duration_since(*at) <= TTL)
    }

    fn prune(&mut self) {
        let now = Instant::now();
        while let Some((_, _, at)) = self.entries.front() {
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
    use super::*;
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
        f.entries.push_back(("a".into(), "b".into(), Instant::now() - Duration::from_secs(3)));
        assert!(!f.suppressed("a", "b"));
        // prune 后内部为空
        f.mark("x", "y");
        assert_eq!(f.entries.len(), 1);
    }

    #[test]
    fn mark_prunes_expired_first() {
        let mut f = EchoFilter { entries: Default::default() };
        f.entries.push_back(("a".into(), "b".into(), Instant::now() - Duration::from_secs(3)));
        f.mark("n", "m");
        assert_eq!(f.entries.len(), 1);
        assert_eq!(f.entries.front().unwrap().0, "n");
    }
}
