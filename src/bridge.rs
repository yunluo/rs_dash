#[derive(Clone, Debug)]
pub struct ConnParams {
    pub host: String,
    pub port: u16,
    pub keepalive: u64,
    pub client_id: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

/// UI → MQTT 线程请求
#[derive(Clone, Debug)]
pub enum MqttRequest {
    Connect(ConnParams),
    Disconnect,
    Publish { topic: String, payload: String },
    Subscribe { topic: String, qos: u8 },
    Unsubscribe { topic: String },
    Rediscover,
}

/// MQTT 线程 → UI 事件
#[derive(Clone, Debug)]
pub enum MqttEvent {
    Connecting,
    Connected { host: String, port: u16, client_id: String },
    Disconnected,
    Message { topic: String, payload: String },
    ThreadDead,
    /// 软件 ID 清单（FTP 后台线程每小时推送；复用同一事件通道）
    SoftwareIds(std::collections::BTreeMap<String, Vec<String>>),
}

#[derive(Clone)]
pub struct MqttHandle {
    tx: async_channel::Sender<MqttRequest>,
}

impl MqttHandle {
    /// 构造请求句柄。
    ///
    /// 契约：`tx` 必须是 **无界** 通道的发送端（main.rs 用 `async_channel::unbounded`）。
    /// 所有方法用 `send_blocking` 在 UI 线程上同步发送——通道一旦有界且占满，
    /// UI 线程会在 `state.update` 闭包内被 park 冻结。事件通道（worker→UI）相反，
    /// 是有界的（见 `mqtt_worker::start`），洪峰下由它形成背压。
    pub fn new(tx: async_channel::Sender<MqttRequest>) -> Self {
        Self { tx }
    }

    pub fn connect(&self, p: ConnParams) {
        if let Err(e) = self.tx.send_blocking(MqttRequest::Connect(p)) {
            log::warn!("mqtt 请求被丢弃（通道已关闭）: {e}");
        }
    }

    pub fn disconnect(&self) {
        if let Err(e) = self.tx.send_blocking(MqttRequest::Disconnect) {
            log::warn!("mqtt 请求被丢弃（通道已关闭）: {e}");
        }
    }

    pub fn publish(&self, topic: String, payload: String) {
        if let Err(e) = self.tx.send_blocking(MqttRequest::Publish { topic, payload }) {
            log::warn!("mqtt 请求被丢弃（通道已关闭）: {e}");
        }
    }

    pub fn subscribe(&self, topic: String, qos: u8) {
        if let Err(e) = self.tx.send_blocking(MqttRequest::Subscribe { topic, qos }) {
            log::warn!("mqtt 请求被丢弃（通道已关闭）: {e}");
        }
    }

    pub fn unsubscribe(&self, topic: String) {
        if let Err(e) = self.tx.send_blocking(MqttRequest::Unsubscribe { topic }) {
            log::warn!("mqtt 请求被丢弃（通道已关闭）: {e}");
        }
    }

    pub fn rediscover(&self) {
        if let Err(e) = self.tx.send_blocking(MqttRequest::Rediscover) {
            log::warn!("mqtt 请求被丢弃（通道已关闭）: {e}");
        }
    }
}

/// 随机 client_id：rs_dash_ + 12 位 hex
///
/// 用纳秒时间 + 进程号 + 进程内原子计数混合 xorshift64* 生成，
/// 替代 rand（仅此处使用，省掉 rand/rand_chacha/getrandom 依赖）。
pub fn gen_client_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut x = nanos
        ^ ((std::process::id() as u64) << 32)
        ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    format!("rs_dash_{:012x}", v & 0xFFFF_FFFF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::gen_client_id;
    use std::collections::HashSet;

    #[test]
    fn client_id_has_12_hex_digits_and_is_unique() {
        let mut seen = HashSet::new();
        for _ in 0..200 {
            let id = gen_client_id();
            let hex = id.strip_prefix("rs_dash_").expect("前缀");
            assert_eq!(hex.len(), 12);
            assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(seen.insert(id), "client_id 不应重复");
        }
    }
}
