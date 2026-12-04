use crate::bridge::{MqttEvent, MqttRequest};
use crate::discovery;
use rumqttc::{AsyncClient, Event, EventLoop, MqttOptions, Packet, QoS};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

const POLL_ERROR_RETRY: Duration = Duration::from_secs(2);

/// 启动 mqtt 线程，返回事件接收端。panic 兜底：ThreadDead。
pub fn start(requests: async_channel::Receiver<MqttRequest>) -> async_channel::Receiver<MqttEvent> {
    let (ev_tx, ev_rx) = async_channel::unbounded::<MqttEvent>();
    std::thread::Builder::new()
        .name("mqtt".to_string())
        .spawn(move || {
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| run(ev_tx.clone(), requests.clone())));
            if result.is_err() {
                log::error!("mqtt 线程 panic");
                let _ = ev_tx.send_blocking(MqttEvent::ThreadDead);
            }
        })
        .expect("spawn mqtt thread");
    ev_rx
}

fn run(ev_tx: async_channel::Sender<MqttEvent>, requests: async_channel::Receiver<MqttRequest>) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async move {
        let mut client: Option<AsyncClient> = None;
        let mut eventloop: Option<EventLoop> = None;
        let mut conn: Option<crate::bridge::ConnParams> = None;
        let mut connected = false;
        let mut subs: HashMap<String, u8> = HashMap::new();

        loop {
            let next_event = async {
                match eventloop.as_mut() {
                    Some(el) => el.poll().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                req = requests.recv() => match req {
                    Ok(MqttRequest::Connect(p)) => {
                        let mut opts = MqttOptions::new(p.client_id.clone(), p.host.clone(), p.port);
                        opts.set_keep_alive(Duration::from_secs(p.keepalive.max(10)));
                        if let (Some(u), Some(pw)) = (&p.username, &p.password) {
                            opts.set_credentials(u.clone(), pw.clone());
                        }
                        opts.set_clean_session(true);
                        let (c, el) = AsyncClient::new(opts, 64);
                        client = Some(c);
                        eventloop = Some(el);
                        conn = Some(p);
                        let _ = ev_tx.send(MqttEvent::Connecting).await;
                    }
                    Ok(MqttRequest::Disconnect) => {
                        if let Some(c) = &client {
                            let _ = c.disconnect().await;
                        }
                        break;
                    }
                    Ok(MqttRequest::Publish { topic, payload }) => {
                        if let Some(c) = &client {
                            let _ = c.publish(&topic, QoS::AtMostOnce, false, payload.into_bytes()).await;
                        }
                    }
                    Ok(MqttRequest::Subscribe { topic, qos }) => {
                        subs.insert(topic.clone(), qos);
                        if connected {
                            if let Some(c) = &client {
                                let _ = c.subscribe(&topic, to_qos(qos)).await;
                            }
                        }
                    }
                    Ok(MqttRequest::Unsubscribe { topic }) => {
                        subs.remove(&topic);
                        if connected {
                            if let Some(c) = &client {
                                let _ = c.unsubscribe(&topic).await;
                            }
                        }
                    }
                    Ok(MqttRequest::Rediscover) => {
                        if let Some(c) = &client {
                            for (t, p) in discovery::probe_messages() {
                                let _ = c.publish(&t, QoS::AtMostOnce, false, p.into_bytes()).await;
                            }
                        }
                    }
                    Err(_) => break, // 请求通道关闭（UI 退出）
                },
                ev = next_event => match ev {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        connected = true;
                        if let (Some(c), Some(p)) = (&client, &conn) {
                            // 重连后重放全部订阅
                            for (t, q) in &subs {
                                let _ = c.subscribe(t, to_qos(*q)).await;
                            }
                            // 自动订阅发现主题（不入 subs，避免 # 全订时与手动订阅集混淆）
                            for (t, q) in discovery::discovery_subscriptions() {
                                if !subs.contains_key(&t) {
                                    let _ = c.subscribe(&t, to_qos(q)).await;
                                }
                            }
                            // 主题发现探测
                            for (t, p) in discovery::probe_messages() {
                                let _ = c.publish(&t, QoS::AtMostOnce, false, p.into_bytes()).await;
                            }
                            let _ = ev_tx.send(MqttEvent::Connected {
                                host: p.host.clone(),
                                port: p.port,
                                client_id: p.client_id.clone(),
                            }).await;
                        }
                    }
                    Ok(Event::Incoming(Packet::Publish(p))) => {
                        let payload = String::from_utf8_lossy(&p.payload).into_owned();
                        let _ = ev_tx.send(MqttEvent::Message { topic: p.topic, payload }).await;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        log::warn!("mqtt eventloop error: {e}");
                        if connected {
                            connected = false;
                            let _ = ev_tx.send(MqttEvent::Disconnected).await;
                        }
                        tokio::time::sleep(POLL_ERROR_RETRY).await; // rumqttc 会自动重连，退避防热循环
                    }
                }
            }
        }
        let _ = ev_tx.send(MqttEvent::Disconnected).await;
    });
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

    /// 请求通道关闭（UI 退出）→ worker 发出 Disconnected 后线程退出、事件通道关闭。
    #[test]
    fn worker_exits_when_request_channel_closes() {
        let (req_tx, req_rx) = async_channel::unbounded::<MqttRequest>();
        drop(req_tx);
        let ev_rx = start(req_rx);
        assert!(matches!(ev_rx.recv_blocking(), Ok(MqttEvent::Disconnected)));
        assert!(ev_rx.recv_blocking().is_err()); // 全部发送端已 drop
    }
}
