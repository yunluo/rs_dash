use crate::bridge::{ConnParams, MqttEvent, MqttRequest};
use crate::discovery;
use rumqttc::{AsyncClient, Event, EventLoop, MqttOptions, Packet, QoS};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const POLL_ERROR_RETRY: Duration = Duration::from_secs(2);
const CLIENT_CAP: usize = 256;
/// 单包（收/发）字节上限：rumqttc 默认仅 10KB，超过会判错并断开连接重连
/// （收到大消息或发布大 payload 都会掉线）。与 UI 侧 64KB payload 上限对齐留足余量。
pub const MAX_PACKET_BYTES: usize = 1024 * 1024;
/// 心跳秒数上限：rumqttc 写 CONNECT 包时把 keep_alive 按 u16 截断（as u16），
/// 超过 65535 会回绕（如 65536→0 等于关闭心跳），这里钳制到合法范围。
const MAX_KEEPALIVE_SECS: u64 = u16::MAX as u64;

fn keepalive_secs(v: u64) -> u64 {
    v.clamp(10, MAX_KEEPALIVE_SECS)
}

/// 由连接参数构造 rumqttc 选项（并发包上限/心跳钳制集中在这里，便于测试锁定）。
fn build_options(p: &ConnParams) -> MqttOptions {
    let mut opts = MqttOptions::new(p.client_id.clone(), p.host.clone(), p.port);
    opts.set_keep_alive(Duration::from_secs(keepalive_secs(p.keepalive)));
    if let (Some(u), Some(pw)) = (&p.username, &p.password) {
        opts.set_credentials(u.clone(), pw.clone());
    }
    opts.set_clean_session(true);
    opts.set_max_packet_size(MAX_PACKET_BYTES, MAX_PACKET_BYTES);
    opts
}

/// 请求处理任务与 eventloop 任务共享的连接状态。
///
/// 使用 `std::sync::Mutex`：临界区极短，且**不跨 await 持锁**（spawn 的 future 必须 Send）。
#[derive(Default)]
struct Shared {
    connected: bool,
    /// 手动订阅集合（发现主题不入此表，每次 ConnAck 按需补订；`#` 全订时不重复订阅）
    subs: HashMap<String, u8>,
    /// 首次连接失败已向 UI 报告过，避免每 2s 重发 Disconnected
    failure_reported: bool,
}

impl Shared {
    /// 重置**连接**相关状态；`subs` 跨连接持久化（启动预设的 `#`、手动订阅在断开/重连后保留）。
    fn reset_connection(&mut self) {
        self.connected = false;
        self.failure_reported = false;
    }
}

/// 补订发现主题（`#` 全订期间跳过、退订 `#` 后恢复）；已在手动订阅表里的跳过。
/// 一律用 try_*（同步非阻塞），避免与 eventloop 互锁。
fn subscribe_discovery(client: &AsyncClient, shared: &Arc<Mutex<Shared>>) {
    for (t, q) in discovery::discovery_subscriptions() {
        let already = shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subs
            .contains_key(&t);
        if !already {
            if let Err(e) = client.try_subscribe(&t, to_qos(q)) {
                log::warn!("发现订阅失败 {t}: {e}");
            }
        }
    }
}

/// 启动 mqtt 线程。panic 兜底：ThreadDead。
///
/// `events` 由调用方创建（有界，1024）并传入：软件 ID 后台线程也需要一个
/// 发送端（复用同一事件通道），所以通道不能在这里私有化创建。
pub fn start(
    requests: async_channel::Receiver<MqttRequest>,
    events: async_channel::Sender<MqttEvent>,
) {
    let ev_tx = events.clone();
    let ev_panic = events.clone();
    std::thread::Builder::new()
        .name("mqtt".to_string())
        .spawn(move || {
            let result =
                std::panic::catch_unwind(AssertUnwindSafe(|| run(ev_tx.clone(), requests)));
            if result.is_err() {
                log::error!("mqtt 线程 panic");
                let _ = ev_panic.send_blocking(MqttEvent::ThreadDead);
            }
        })
        .expect("spawn mqtt thread");
}

fn run(ev_tx: async_channel::Sender<MqttEvent>, requests: async_channel::Receiver<MqttRequest>) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async move {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut client: Option<AsyncClient> = None;
        let mut poll_task: Option<tokio::task::JoinHandle<()>> = None;

        // 请求处理任务：等待请求；所有客户端发送一律用 try_*（同步、非阻塞），
        // 绝不 await 客户端发送——否则会占满 rumqttc 请求通道后与 eventloop 互锁。
        while let Ok(req) = requests.recv().await {
            match req {
                MqttRequest::Connect(p) => {
                    if let Some(old) = &client {
                        let _ = old.try_disconnect();
                    }
                    if let Some(h) = poll_task.take() {
                        h.abort();
                    }
                    let opts = build_options(&p);
                    let (c, el) = AsyncClient::new(opts, CLIENT_CAP);
                    shared.lock().unwrap_or_else(|e| e.into_inner()).reset_connection();
                    client = Some(c.clone());
                    let _ = ev_tx.send(MqttEvent::Connecting).await;
                    // 事件循环独立任务：永不因请求处理被 cancel，避免半包写入被中断。
                    poll_task = Some(tokio::spawn(poll_loop(
                        el,
                        c,
                        shared.clone(),
                        ev_tx.clone(),
                        p,
                    )));
                }
                MqttRequest::Disconnect => {
                    if let Some(c) = &client {
                        let _ = c.try_disconnect();
                    }
                    if let Some(h) = poll_task.take() {
                        h.abort();
                    }
                    client = None;
                    shared.lock().unwrap_or_else(|e| e.into_inner()).reset_connection();
                    let _ = ev_tx.send(MqttEvent::Disconnected).await;
                }
                MqttRequest::Publish { topic, payload } => {
                    if !shared.lock().unwrap_or_else(|e| e.into_inner()).connected {
                        // QoS0 语义：未连接时丢弃，避免重连后把过期命令发出去
                        log::warn!("未连接，丢弃发布: {topic}");
                        continue;
                    }
                    if let Some(c) = &client {
                        if let Err(e) =
                            c.try_publish(&topic, QoS::AtMostOnce, false, payload.into_bytes())
                        {
                            log::warn!("发布失败 {topic}: {e}");
                        }
                    }
                }
                MqttRequest::Subscribe { topic, qos } => {
                    shared.lock().unwrap_or_else(|e| e.into_inner()).subs.insert(topic.clone(), qos);
                    if shared.lock().unwrap_or_else(|e| e.into_inner()).connected {
                        if let Some(c) = &client {
                            if let Err(e) = c.try_subscribe(&topic, to_qos(qos)) {
                                log::warn!("订阅失败 {topic}: {e}");
                            }
                        }
                    }
                }
                MqttRequest::Unsubscribe { topic } => {
                    let was_hash = topic == "#";
                    let connected = {
                        let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                        sh.subs.remove(&topic);
                        sh.connected
                    };
                    if connected {
                        if let Some(c) = &client {
                            if let Err(e) = c.try_unsubscribe(&topic) {
                                log::warn!("退订失败 {topic}: {e}");
                            }
                            if was_hash {
                                // 退订 # 后恢复发现主题订阅（连接时因 # 全订跳过了它们）
                                subscribe_discovery(c, &shared);
                            }
                        }
                    }
                }
                MqttRequest::Rediscover => {
                    if shared.lock().unwrap_or_else(|e| e.into_inner()).connected {
                        if let Some(c) = &client {
                            for (t, pl) in discovery::probe_messages() {
                                if let Err(e) =
                                    c.try_publish(&t, QoS::AtMostOnce, false, pl.into_bytes())
                                {
                                    log::warn!("探测发布失败 {t}: {e}");
                                }
                            }
                        }
                    }
                }
            }
        }

        // 请求通道关闭（UI 退出）
        if let Some(c) = &client {
            let _ = c.try_disconnect();
        }
        if let Some(h) = poll_task.take() {
            h.abort();
        }
        let _ = ev_tx.send(MqttEvent::Disconnected).await;
    });
}

/// 事件循环任务：独占 `EventLoop` 并持续 poll，永不被请求处理取消。
async fn poll_loop(
    mut el: EventLoop,
    client: AsyncClient,
    shared: Arc<Mutex<Shared>>,
    ev_tx: async_channel::Sender<MqttEvent>,
    p: ConnParams,
) {
    loop {
        match el.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                let (subs, has_hash) = {
                    let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                    sh.connected = true;
                    sh.failure_reported = false;
                    (sh.subs.clone(), sh.subs.contains_key("#"))
                };
                // 用 try_* 重放，绝不 await（避免占满 rumqttc 请求通道后自锁）
                for (t, q) in &subs {
                    if let Err(e) = client.try_subscribe(t, to_qos(*q)) {
                        log::warn!("重放订阅失败 {t}: {e}");
                    }
                }
                // `#` 全订时跳过发现主题，避免重复投递
                if !has_hash {
                    subscribe_discovery(&client, &shared);
                }
                // 主题发现探测
                for (t, pl) in discovery::probe_messages() {
                    if let Err(e) = client.try_publish(&t, QoS::AtMostOnce, false, pl.into_bytes())
                    {
                        log::warn!("探测发布失败 {t}: {e}");
                    }
                }
                let _ = ev_tx
                    .send(MqttEvent::Connected {
                        host: p.host.clone(),
                        port: p.port,
                        client_id: p.client_id.clone(),
                    })
                    .await;
            }
            Ok(Event::Incoming(Packet::Publish(pkt))) => {
                // 入队前按显示上限截断：有界事件通道（1024）里不会堆积超大 payload，
                // UI 侧 truncate_payload 幂等，不会再重复截断/重复标注。
                let payload = crate::state::truncate_payload(
                    String::from_utf8_lossy(&pkt.payload).into_owned(),
                );
                let _ = ev_tx
                    .send(MqttEvent::Message {
                        topic: pkt.topic,
                        payload,
                    })
                    .await;
            }
            Ok(_) => {}
            Err(e) => {
                log::warn!("mqtt eventloop error: {e}");
                let notify = {
                    let mut sh = shared.lock().unwrap_or_else(|e| e.into_inner());
                    let was = sh.connected;
                    sh.connected = false;
                    let notify = was || !sh.failure_reported;
                    sh.failure_reported = true;
                    notify
                };
                if notify {
                    let _ = ev_tx.send(MqttEvent::Disconnected).await;
                }
                tokio::time::sleep(POLL_ERROR_RETRY).await; // rumqttc 会自动重连，退避防热循环
            }
        }
    }
}

fn to_qos(q: u8) -> QoS {
    match q {
        1 => QoS::AtLeastOnce,
        2 => QoS::ExactlyOnce,
        _ => QoS::AtMostOnce,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_qos_maps_valid_levels() {
        assert_eq!(to_qos(0), QoS::AtMostOnce);
        assert_eq!(to_qos(1), QoS::AtLeastOnce);
        assert_eq!(to_qos(2), QoS::ExactlyOnce);
    }

    #[test]
    fn to_qos_clamps_invalid_levels_to_at_most_once() {
        assert_eq!(to_qos(3), QoS::AtMostOnce);
        assert_eq!(to_qos(255), QoS::AtMostOnce);
    }

    /// 断开/重连时订阅集合必须保留（启动预设的 `#`、手动订阅不能被 Connect 清空）。
    #[test]
    fn reset_connection_keeps_subscriptions() {
        let mut s = Shared::default();
        s.subs.insert("#".to_string(), 0);
        s.connected = true;
        s.failure_reported = true;
        s.reset_connection();
        assert!(!s.connected);
        assert!(!s.failure_reported);
        assert!(s.subs.contains_key("#"));
    }

    /// 请求通道关闭（UI 退出）→ worker 发出 Disconnected 后线程退出、事件通道关闭。
    #[test]
    fn worker_exits_when_request_channel_closes() {
        let (req_tx, req_rx) = async_channel::unbounded::<MqttRequest>();
        drop(req_tx);
        // 与生产路径一致：有界事件通道由调用方创建
        let (ev_tx, ev_rx) = async_channel::bounded::<MqttEvent>(1024);
        start(req_rx, ev_tx);
        assert!(matches!(ev_rx.recv_blocking(), Ok(MqttEvent::Disconnected)));
        assert!(ev_rx.recv_blocking().is_err()); // 全部发送端已 drop
    }

    #[test]
    fn keepalive_is_clamped_to_rumqttc_u16_range() {
        assert_eq!(keepalive_secs(0), 10);
        assert_eq!(keepalive_secs(9), 10);
        assert_eq!(keepalive_secs(60), 60);
        assert_eq!(keepalive_secs(65535), 65535);
        assert_eq!(keepalive_secs(65536), 65535);
        assert_eq!(keepalive_secs(70000), 65535);
    }

    /// rumqttc 默认包上限只有 10KB（超过会判错并断开连接重连）：构造选项时必须显式放大，
    /// 且要给 64KB payload 上限留足 topic/头部余量。
    #[test]
    fn options_raise_packet_limit_and_clamp_keepalive() {
        let p = ConnParams {
            host: "127.0.0.1".into(),
            port: 1883,
            keepalive: 65536,
            client_id: "c".into(),
            username: None,
            password: None,
        };
        let opts = build_options(&p);
        assert_eq!(opts.max_packet_size(), MAX_PACKET_BYTES);
        assert_eq!(opts.keep_alive(), Duration::from_secs(65535));
        assert!(opts.max_packet_size() >= crate::state::MAX_PAYLOAD_BYTES + 64 * 1024);
    }
}
