//! 订阅主题黑名单：命中规则的消息直接忽略（不进日志/发现树/计数）。
//!
//! 匹配采用 MQTT 主题通配符语义（与订阅一致）：`+` 匹配单层，`#` 匹配剩余
//! 任意层级（含零层，如 `a/#` 匹配 `a`），支持精确主题与通配模式混用。

/// 黑名单条目上限，避免配置文件被异常写爆。
pub const MAX_BLACKLIST: usize = 200;
/// 单条模式最大字符数（字符而非字节，中文也按 1 计）。
pub const MAX_PATTERN_CHARS: usize = 256;

/// MQTT 主题过滤器匹配（`pattern` 可含 `+` / `#`，`topic` 为实际收到的主题）。
pub fn matches(pattern: &str, topic: &str) -> bool {
    if pattern.is_empty() || topic.is_empty() {
        return false;
    }
    // MQTT 规范：以 $ 开头的系统主题不被通配符开头的过滤器匹配
    if topic.starts_with('$') {
        if let Some(first) = pattern.split('/').next() {
            if first == "#" || first == "+" {
                return false;
            }
        }
    }
    // 逐段比较（不分配 Vec；每条消息都会按黑名单数量调用）
    let mut pat = pattern.split('/');
    let mut top = topic.split('/');
    loop {
        match (pat.next(), top.next()) {
            // # 只能作为最后一级；非末级的 # 视为非法模式，不匹配
            (Some("#"), _) => return pat.next().is_none(),
            (Some(p), Some(t)) => {
                if p != "+" && p != t {
                    return false;
                }
            }
            (Some(_), None) | (None, Some(_)) => return false,
            (None, None) => return true,
        }
    }
}

/// 主题是否命中任意黑名单条目。
pub fn is_blocked(patterns: &[String], topic: &str) -> bool {
    patterns.iter().any(|p| matches(p, topic))
}

/// 去空白后加入黑名单；空串、重复、超过上限时返回 false。
pub fn add(patterns: &mut Vec<String>, pattern: &str) -> bool {
    let p = pattern.trim();
    if p.is_empty() || p.chars().count() > MAX_PATTERN_CHARS {
        return false;
    }
    if patterns.iter().any(|x| x == p) || patterns.len() >= MAX_BLACKLIST {
        return false;
    }
    patterns.push(p.to_string());
    true
}

/// 从黑名单移除精确条目（界面改为按索引移除后仅测试在用）。
#[cfg(test)]
pub fn remove(patterns: &mut Vec<String>, pattern: &str) -> bool {
    let before = patterns.len();
    patterns.retain(|x| x != pattern);
    patterns.len() != before
}

#[cfg(test)]
mod tests {
    use super::{add, is_blocked, matches, remove, MAX_BLACKLIST};

    #[test]
    fn exact_and_wildcard_matching() {
        assert!(matches("a/b/c", "a/b/c"));
        assert!(!matches("a/b/c", "a/b"));
        assert!(!matches("a/b", "a/b/c"));
        // + 匹配单层（含空层）
        assert!(matches("a/+/c", "a/b/c"));
        assert!(matches("a/+/c", "a//c"));
        assert!(!matches("a/+/c", "a/b/d/c"));
        assert!(!matches("a/+", "a"));
        // # 匹配剩余各层（含零层）
        assert!(matches("a/#", "a"));
        assert!(matches("a/#", "a/b"));
        assert!(matches("a/#", "a/b/c"));
        assert!(!matches("a/#", "b/a"));
        assert!(matches("#", "anything/at/all"));
        // 非末级 # 属于非法模式
        assert!(!matches("a/#/c", "a/b/c"));
        // 空输入不匹配
        assert!(!matches("", "a"));
        assert!(!matches("a", ""));
    }

    #[test]
    fn system_topics_not_matched_by_leading_wildcard() {
        assert!(!matches("#", "$SYS/broker/load"));
        assert!(!matches("+/broker/load", "$SYS/broker/load"));
        assert!(matches("$SYS/#", "$SYS/broker/load"));
    }

    #[test]
    fn is_blocked_checks_any_pattern() {
        let patterns = vec!["noise/#".to_string(), "ha01/py_agent/result".to_string()];
        assert!(is_blocked(&patterns, "noise/heartbeat"));
        assert!(is_blocked(&patterns, "ha01/py_agent/result"));
        assert!(!is_blocked(&patterns, "ha01/py_agent/ha01_cxj/dev"));
        assert!(!is_blocked(&[], "noise/heartbeat"));
    }

    #[test]
    fn add_trims_dedups_and_caps() {
        let mut list: Vec<String> = Vec::new();
        assert!(add(&mut list, "  noise/#  "));
        assert_eq!(list, vec!["noise/#".to_string()]);
        assert!(!add(&mut list, "noise/#"), "重复条目不加入");
        assert!(!add(&mut list, "   "), "空白条目不加入");
        assert!(!add(&mut list, &"x".repeat(300)), "超长模式不加入");
        for i in 1..MAX_BLACKLIST {
            assert!(add(&mut list, &format!("p/{i}")));
        }
        assert_eq!(list.len(), MAX_BLACKLIST);
        assert!(!add(&mut list, "overflow"));
        assert!(remove(&mut list, "noise/#"));
        assert!(!remove(&mut list, "noise/#"));
    }
}
