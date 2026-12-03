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
}

#[derive(Clone)]
pub struct MqttHandle {
    tx: async_channel::Sender<MqttRequest>,
}

impl MqttHandle {
    pub fn new(tx: async_channel::Sender<MqttRequest>) -> Self {
        Self { tx }
    }

    pub fn connect(&self, p: ConnParams) {
        let _ = self.tx.send_blocking(MqttRequest::Connect(p));
    }

    pub fn disconnect(&self) {
        let _ = self.tx.send_blocking(MqttRequest::Disconnect);
    }

    pub fn publish(&self, topic: String, payload: String) {
        let _ = self.tx.send_blocking(MqttRequest::Publish { topic, payload });
    }

    pub fn subscribe(&self, topic: String, qos: u8) {
        let _ = self.tx.send_blocking(MqttRequest::Subscribe { topic, qos });
    }

    pub fn unsubscribe(&self, topic: String) {
        let _ = self.tx.send_blocking(MqttRequest::Unsubscribe { topic });
    }

    pub fn rediscover(&self) {
        let _ = self.tx.send_blocking(MqttRequest::Rediscover);
    }
}

/// 随机 client_id：rs_dash_ + 12 位 hex
pub fn gen_client_id() -> String {
    use rand::RngCore;
    let mut buf = [0u8; 6];
    rand::rng().fill_bytes(&mut buf);
    format!(
        "rs_dash_{}",
        buf.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}
