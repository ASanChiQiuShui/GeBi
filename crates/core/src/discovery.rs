//! 局域网自动发现：UDP 广播心跳。
//!
//! 每台设备在固定端口上广播自己的 `DeviceInfo`，同时在这个端口上接收别人的心跳。
//! 好处是不需要 mDNS/zeroconf 依赖，跨 Windows/Linux/macOS 行为一致；
//! 缺点是依赖广播域，跨网段（不同 VLAN）不生效。
//!
//! 如果发现端口已被占用（例如同一台机器开了两个实例，或别的程序占了 UDP 47821），
//! 会退化为"只广播、不接收"：别人仍能看见本机，本机列表需要等端口释放后自动恢复。

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::time::interval;
use uuid::Uuid;

use crate::protocol::{DeviceInfo, APP_ID, PROTOCOL_VERSION};
use crate::util;

/// 心跳间隔与判定离线的超时。
const BEACON_INTERVAL: Duration = Duration::from_millis(1500);
const PEER_TIMEOUT: Duration = Duration::from_millis(5000);
/// 发现端口被占用时的重试间隔。
const REBIND_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct Peer {
    pub device: DeviceInfo,
    pub addr: IpAddr,
    pub last_seen: Instant,
}

impl Peer {
    pub fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.addr, self.device.transfer_port)
    }
}

#[derive(Debug)]
pub enum DiscoveryEvent {
    Appeared(Peer),
    Refreshed(Peer),
    Vanished(Uuid),
    /// 只影响"发现"能力的问题（例如端口占用），不影响传输。
    Error(String),
}

/// 持有它就代表发现服务在跑；drop 后后台任务自行退出。
pub struct DiscoveryHandle {
    stop: Arc<AtomicBool>,
}

impl Drop for DiscoveryHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Serialize, Deserialize)]
struct Beacon {
    app: String,
    protocol: u16,
    device: DeviceInfo,
}

/// 启动发现服务。必须在 tokio runtime 上下文内调用。
///
/// 传入 `Arc<RwLock<DeviceInfo>>`：改名/换头像后只要更新它，下一次心跳就会广播新信息，
/// 不需要重启发现服务。
pub fn spawn(
    device: Arc<RwLock<DeviceInfo>>,
    events: mpsc::UnboundedSender<DiscoveryEvent>,
    port: u16,
) -> DiscoveryHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let task_stop = stop.clone();
    tokio::spawn(async move {
        if let Err(err) = run(device, events.clone(), task_stop, port).await {
            let _ = events.send(DiscoveryEvent::Error(format!("发现服务异常: {err}")));
        }
    });
    DiscoveryHandle { stop }
}

async fn run(
    device: Arc<RwLock<DeviceInfo>>,
    events: mpsc::UnboundedSender<DiscoveryEvent>,
    stop: Arc<AtomicBool>,
    port: u16,
) -> std::io::Result<()> {
    let sender = UdpSocket::bind(("0.0.0.0", 0)).await?;
    sender.set_broadcast(true)?;

    let self_id = device
        .read()
        .map(|d| d.id)
        .unwrap_or_else(|_| Uuid::nil());
    let targets = broadcast_targets();

    tokio::spawn(listen_task(self_id, events, stop.clone(), port));

    let mut ticker = interval(BEACON_INTERVAL);
    loop {
        ticker.tick().await;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        // 每次心跳都取当前设备信息，改名/换头像立刻生效
        let beacon = {
            let Ok(current) = device.read() else { continue };
            let Ok(bytes) = serde_json::to_vec(&Beacon {
                app: APP_ID.to_string(),
                protocol: PROTOCOL_VERSION,
                device: current.clone(),
            }) else {
                continue;
            };
            bytes
        };
        for target in &targets {
            let _ = sender
                .send_to(&beacon, SocketAddr::new(IpAddr::V4(*target), port))
                .await;
        }
    }
}

/// 收心跳 + 清理超时设备；端口被占用时定期重试。
async fn listen_task(
    self_id: Uuid,
    events: mpsc::UnboundedSender<DiscoveryEvent>,
    stop: Arc<AtomicBool>,
    port: u16,
) {
    let mut peers: HashMap<Uuid, Peer> = HashMap::new();
    let mut buf = vec![0u8; 8 * 1024];
    let mut socket: Option<UdpSocket> = None;
    let mut warned = false;
    let mut sweep_tick = interval(Duration::from_secs(1));

    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if socket.is_none() {
            match UdpSocket::bind(("0.0.0.0", port)).await {
                Ok(bound) => {
                    socket = Some(bound);
                    warned = false;
                }
                Err(_err) => {
                    if !warned {
                        warned = true;
                        let _ = events.send(DiscoveryEvent::Error(format!(
                            "发现端口 {port} 被占用（可能已有一个实例在跑），本机暂时只能被别人发现"
                        )));
                    }
                    tokio::time::sleep(REBIND_INTERVAL).await;
                    continue;
                }
            }
        }
        let bound = socket.as_ref().expect("刚刚绑定成功");

        tokio::select! {
            received = bound.recv_from(&mut buf) => {
                let (len, from) = match received {
                    Ok(value) => value,
                    Err(err) => {
                        let _ = events.send(DiscoveryEvent::Error(format!("接收心跳失败: {err}")));
                        continue;
                    }
                };
                let Ok(beacon) = serde_json::from_slice::<Beacon>(&buf[..len]) else { continue };
                if beacon.app != APP_ID || beacon.protocol != PROTOCOL_VERSION {
                    continue;
                }
                if beacon.device.id == self_id {
                    continue;
                }
                let ip = from.ip();
                match peers.get_mut(&beacon.device.id) {
                    Some(peer) => {
                        peer.last_seen = Instant::now();
                        peer.addr = ip;
                        peer.device.transfer_port = beacon.device.transfer_port;
                        let _ = events.send(DiscoveryEvent::Refreshed(peer.clone()));
                    }
                    None => {
                        let peer = Peer {
                            device: beacon.device.clone(),
                            addr: ip,
                            last_seen: Instant::now(),
                        };
                        peers.insert(peer.device.id, peer.clone());
                        let _ = events.send(DiscoveryEvent::Appeared(peer));
                    }
                }
            }
            _ = sweep_tick.tick() => {
                let now = Instant::now();
                let gone: Vec<Uuid> = peers
                    .iter()
                    .filter(|(_, peer)| now.duration_since(peer.last_seen) > PEER_TIMEOUT)
                    .map(|(id, _)| *id)
                    .collect();
                for id in gone {
                    peers.remove(&id);
                    if let Err(mpsc::error::SendError(_)) = events.send(DiscoveryEvent::Vanished(id)) {
                        return;
                    }
                }
            }
        }
    }
}

/// 有限广播地址 + 每个网卡的定向广播地址。
fn broadcast_targets() -> Vec<Ipv4Addr> {
    let mut targets = vec![Ipv4Addr::BROADCAST];
    if let Ok(interfaces) = if_addrs::get_if_addrs() {
        for iface in interfaces {
            if iface.is_loopback() {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                if let Some(broadcast) = v4.broadcast {
                    let broadcast = Ipv4Addr::from(broadcast);
                    if !targets.contains(&broadcast) {
                        targets.push(broadcast);
                    }
                }
            }
        }
    }
    targets
}

/// 手动添加一台已知设备（跨网段时用）。
pub fn manual_peer(addr: Ipv4Addr, port: u16, name: String) -> Peer {
    Peer {
        device: DeviceInfo::new(name, port),
        addr: IpAddr::V4(addr),
        last_seen: Instant::now(),
    }
}

/// 供界面展示：本机所有地址的 "ip:port" 列表。
pub fn listen_summary(port: u16) -> String {
    let addrs = util::local_ipv4();
    if addrs.is_empty() {
        return format!("127.0.0.1:{port}");
    }
    addrs
        .iter()
        .map(|ip| format!("{ip}:{port}"))
        .collect::<Vec<_>>()
        .join("  ")
}
