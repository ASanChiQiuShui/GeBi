//! 传输引擎：TCP 长连接，发送方流式推文件，接收方逐文件校验落盘。
//!
//! 一次传输 = 一条 TCP 连接：
//! ```text
//! 发送方                               接收方
//!  Hello(device)                     ->
//!  Offer(items)                      ->
//!                                    <- OfferReply(accept)
//!  FileStart(0)                      ->
//!  Chunk(0) * N                      ->
//!  FileEnd(0, 校验值)                ->
//!                                    <- FileAck(0, ok)
//!  ... 下一个文件 ...
//!  Finished(ok)                      ->
//! ```
//! 目录不占数据帧，接收方按 Offer 的条目顺序自己建目录。
//!
//! 排查问题时设置环境变量 `PEERBEAM_TRACE=1`，会在 stderr 打出关键节点日志。

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use blake3::Hasher as Checksum;
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Semaphore};
use tokio::time::timeout;
use uuid::Uuid;

use crate::protocol::{
    self, read_frame_into, ItemMeta, Message, Offer, OfferReply, WireError, WireFrame, WireFrameRef,
    CHUNK_SIZE, PROTOCOL_VERSION,
};
use crate::scan::LocalItem;
use crate::util;

/// 等待对方确认接收的最长时间。
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(300);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 进度事件的最小间隔，避免刷屏拖慢 UI。
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);

pub type Result<T> = std::result::Result<T, WireError>;

/// 是否输出调试日志（`PEERBEAM_TRACE=1`）。
pub(crate) fn trace_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("PEERBEAM_TRACE").is_some())
}

macro_rules! trace {
    ($($arg:tt)*) => {
        if crate::transfer::trace_enabled() {
            eprintln!("[peerbeam] {}", format!($($arg)*));
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Outgoing,
    Incoming,
}

impl Direction {
    pub fn is_outgoing(self) -> bool {
        matches!(self, Direction::Outgoing)
    }
}

/// 接收方对一次传输的答复。
#[derive(Debug, Clone)]
pub struct OfferDecision {
    pub accept: bool,
    pub destination: PathBuf,
    pub message: Option<String>,
}

impl OfferDecision {
    pub fn accept(destination: PathBuf) -> Self {
        Self {
            accept: true,
            destination,
            message: None,
        }
    }

    pub fn decline(reason: impl Into<String>) -> Self {
        Self {
            accept: false,
            destination: PathBuf::new(),
            message: Some(reason.into()),
        }
    }
}

/// 引擎 -> UI 的事件流。
#[derive(Debug)]
pub enum TransferEvent {
    /// 有人要发东西过来，UI 必须在 `reply` 上回话（超时则自动拒绝）。
    IncomingOffer {
        id: Uuid,
        peer_name: String,
        peer_addr: SocketAddr,
        items: Vec<ItemMeta>,
        total_bytes: u64,
        reply: oneshot::Sender<OfferDecision>,
    },
    /// 发送方：对方点了接收。
    Accepted { id: Uuid },
    /// 发送方：对方拒绝了。
    Declined { id: Uuid, reason: String },
    Started {
        id: Uuid,
        direction: Direction,
        peer: String,
        total_bytes: u64,
        files: u32,
    },
    FileStarted {
        id: Uuid,
        direction: Direction,
        index: u32,
        path: String,
        size: u64,
    },
    Progress {
        id: Uuid,
        direction: Direction,
        transferred: u64,
        total_bytes: u64,
    },
    FileFinished {
        id: Uuid,
        direction: Direction,
        index: u32,
        path: String,
        ok: bool,
        message: Option<String>,
    },
    Finished {
        id: Uuid,
        direction: Direction,
        ok: bool,
        message: Option<String>,
    },
    Failed {
        id: Uuid,
        direction: Direction,
        message: String,
    },
    /// 与具体传输无关的提示（例如连接被异常断开）。
    Notice(String),
    /// 收到一条聊天消息（已经过接收端确认，UI 负责落盘和展示）。
    ChatReceived {
        peer_id: Uuid,
        peer_name: String,
        text: String,
        at_ms: u64,
        avatar_color: u32,
        avatar_glyph: String,
        /// 图片：(文件名, 原始字节)。UI 负责存到自己的 media 目录。
        image: Option<(String, Vec<u8>)>,
    },
}

/// 事件发送器的小包装，忽略接收端已销毁的情况。
#[derive(Clone)]
pub struct Events(mpsc::UnboundedSender<TransferEvent>);

impl Events {
    pub fn new(tx: mpsc::UnboundedSender<TransferEvent>) -> Self {
        Self(tx)
    }

    pub fn send(&self, event: TransferEvent) {
        let _ = self.0.send(event);
    }
}

struct Throttle {
    last: Instant,
    interval: Duration,
}

impl Throttle {
    fn new(interval: Duration) -> Self {
        Self {
            last: Instant::now() - interval,
            interval,
        }
    }

    fn ready(&mut self) -> bool {
        if self.last.elapsed() >= self.interval {
            self.last = Instant::now();
            true
        } else {
            false
        }
    }
}

/// 监听并处理所有入站连接。一直运行到 listener 出错。
pub async fn run_server(listener: TcpListener, events: Events) {
    let permits = std::sync::Arc::new(Semaphore::new(8));
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                let events = events.clone();
                let permits = permits.clone();
                tokio::spawn(async move {
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return;
                    };
                    if let Err(err) = serve(stream, addr, events.clone()).await {
                        trace!("{addr} 连接结束: {err}");
                        if !is_peer_gone(&err) {
                            events.send(TransferEvent::Notice(format!("{addr} 的连接中断: {err}")));
                        }
                    }
                });
            }
            Err(err) => {
                events.send(TransferEvent::Notice(format!("监听失败: {err}")));
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
    }
}

/// 单条聊天图片上限。
pub const MAX_CHAT_IMAGE: usize = 8 * 1024 * 1024;

/// 把文件名清理成安全的单段名字。
fn safe_file_name(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("image.jpg")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect::<String>();
    if base.is_empty() {
        "image.jpg".to_string()
    } else {
        base.chars().take(64).collect()
    }
}

/// 处理一条入站聊天消息：校验长度并转给 UI。
fn handle_chat(
    sender: &protocol::DeviceInfo,
    text: &str,
    at_ms: u64,
    image: Option<(String, Vec<u8>)>,
    events: &Events,
) -> bool {
    const MAX_CHAT_BYTES: usize = 4096;
    let has_image = image.is_some();
    if text.len() > MAX_CHAT_BYTES {
        trace!("拒绝聊天消息（长度 {}）", text.len());
        return false;
    }
    if text.trim().is_empty() && !has_image {
        return false;
    }
    trace!(
        "收到来自 {} 的消息：{}（图片: {}）",
        sender.name,
        text,
        has_image
    );
    events.send(TransferEvent::ChatReceived {
        peer_id: sender.id,
        peer_name: sender.name.clone(),
        text: text.to_string(),
        at_ms,
        avatar_color: sender.avatar_color,
        avatar_glyph: sender.avatar_glyph.clone(),
        image: image.map(|(name, bytes)| (safe_file_name(&name), bytes)),
    });
    true
}

/// 给某台设备发一条聊天消息（可带一张图片）。返回是否被对方接收。
pub async fn send_chat(
    peer: SocketAddr,
    device: protocol::DeviceInfo,
    text: String,
    image: Option<(String, Vec<u8>)>,
) -> Result<()> {
    let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(peer))
        .await
        .map_err(|_| WireError::Protocol(format!("连接 {peer} 超时")))??;
    stream.set_nodelay(true).ok();
    let (mut reader, mut writer) = stream.into_split();

    protocol::write_message(
        &mut writer,
        &Message::Hello {
            protocol: PROTOCOL_VERSION,
            device,
        },
    )
    .await?;

    let meta = image.as_ref().map(|(name, bytes)| protocol::ChatImage {
        name: safe_file_name(name),
        len: bytes.len() as u32,
    });
    protocol::write_message(
        &mut writer,
        &Message::Chat {
            text,
            at_ms: crate::chat::now_ms(),
            image: meta,
        },
    )
    .await?;
    if let Some((_, bytes)) = image.as_ref() {
        protocol::write_blob(&mut writer, bytes).await?;
    }

    let ack = timeout(Duration::from_secs(10), protocol::read_frame(&mut reader))
        .await
        .map_err(|_| WireError::Protocol("等待对方确认超时".to_string()))??;
    match ack {
        WireFrame::Message(Message::ChatAck { ok: true }) => Ok(()),
        WireFrame::Message(Message::ChatAck { ok: false }) => {
            Err(WireError::Protocol("对方拒收了这条消息".into()))
        }
        WireFrame::Message(Message::Cancel { reason }) => Err(WireError::Protocol(reason)),
        _ => Err(WireError::Protocol("对方返回了意外的响应".into())),
    }
}

/// 群聊广播：把同一条消息发给列表里的每个人。
///
/// 返回 (成功数, 失败数)。每个人一条独立连接，互不影响：
/// 有人正好下线，也只是少送达一个人，不影响其他人收到。
pub async fn send_chat_many(
    peers: Vec<SocketAddr>,
    device: protocol::DeviceInfo,
    text: String,
    image: Option<(String, Vec<u8>)>,
) -> (usize, usize) {
    let mut tasks = tokio::task::JoinSet::new();
    for addr in peers {
        let device = device.clone();
        let text = text.clone();
        let image = image.clone();
        tasks.spawn(async move { send_chat(addr, device, text, image).await.is_ok() });
    }
    let (mut ok, mut failed) = (0usize, 0usize);
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok(true) => ok += 1,
            _ => failed += 1,
        }
    }
    (ok, failed)
}

fn is_peer_gone(err: &WireError) -> bool {
    match err {
        WireError::Io(io) => matches!(
            io.kind(),
            std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::BrokenPipe
        ),
        _ => false,
    }
}

/// 发送一批条目给某台设备。调用方负责 `tokio::spawn`。
pub async fn send_to(
    id: Uuid,
    peer: SocketAddr,
    device: protocol::DeviceInfo,
    items: Vec<LocalItem>,
    events: Events,
) {
    if let Err(err) = send_inner(id, peer, device, &items, &events).await {
        trace!("发送失败: {err}");
        events.send(TransferEvent::Failed {
            id,
            direction: Direction::Outgoing,
            message: err.to_string(),
        });
    }
}

async fn send_inner(
    id: Uuid,
    peer: SocketAddr,
    device: protocol::DeviceInfo,
    items: &[LocalItem],
    events: &Events,
) -> Result<()> {
    let total_bytes: u64 = items
        .iter()
        .filter(|item| !item.meta.is_dir)
        .map(|item| item.meta.size)
        .sum();
    let files = items.iter().filter(|item| !item.meta.is_dir).count() as u32;

    trace!("发送端连接 {peer}（{files} 个文件 / {total_bytes} 字节）");
    let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(peer))
        .await
        .map_err(|_| WireError::Protocol(format!("连接 {peer} 超时")))??;
    stream.set_nodelay(true).ok();
    let (mut reader, mut writer) = stream.into_split();

    protocol::write_message(
        &mut writer,
        &Message::Hello {
            protocol: PROTOCOL_VERSION,
            device: device.clone(),
        },
    )
    .await?;

    events.send(TransferEvent::Started {
        id,
        direction: Direction::Outgoing,
        peer: device.name.clone(),
        total_bytes,
        files,
    });

    protocol::write_message(
        &mut writer,
        &Message::Offer(Offer {
            transfer_id: id,
            sender: device.clone(),
            items: items.iter().map(|item| item.meta.clone()).collect(),
            total_bytes,
            total_files: files,
        }),
    )
    .await?;

    let reply = loop {
        let frame = timeout(ACCEPT_TIMEOUT, protocol::read_frame(&mut reader))
            .await
            .map_err(|_| WireError::Protocol("等待对方接收超时".to_string()))??;
        match frame {
            WireFrame::Message(Message::OfferReply(reply)) => break reply,
            WireFrame::Message(Message::Cancel { reason }) => {
                return Err(WireError::Protocol(format!("对方取消了传输: {reason}")));
            }
            _ => continue,
        }
    };

    if !reply.accept {
        let reason = reply
            .message
            .unwrap_or_else(|| "对方拒绝了本次传输".to_string());
        events.send(TransferEvent::Declined {
            id,
            reason: reason.clone(),
        });
        events.send(TransferEvent::Finished {
            id,
            direction: Direction::Outgoing,
            ok: false,
            message: Some(reason),
        });
        return Ok(());
    }
    trace!("对方已接收，开始发送");
    events.send(TransferEvent::Accepted { id });

    let mut transferred: u64 = 0;
    let mut throttle = Throttle::new(PROGRESS_INTERVAL);
    let (mut t_read, mut t_write, mut t_ack) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);

    for (index, item) in items.iter().enumerate() {
        if item.meta.is_dir {
            continue;
        }
        let index = index as u32;
        let mut file = File::open(&item.abs).await.map_err(|err| {
            WireError::Protocol(format!("读取 {} 失败: {err}", item.abs.display()))
        })?;
        protocol::write_message(
            &mut writer,
            &Message::FileStart {
                index,
                size: item.meta.size,
            },
        )
        .await?;
        events.send(TransferEvent::FileStarted {
            id,
            direction: Direction::Outgoing,
            index,
            path: item.meta.path.clone(),
            size: item.meta.size,
        });

        let mut hasher = Checksum::new();
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut chunks: u64 = 0;
        loop {
            let t0 = Instant::now();
            let read = file.read(&mut buf).await.map_err(|err| {
                WireError::Protocol(format!("读取 {} 失败: {err}", item.abs.display()))
            })?;
            t_read += t0.elapsed();
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
            let t1 = Instant::now();
            protocol::write_chunk(&mut writer, index, &buf[..read]).await?;
            t_write += t1.elapsed();
            transferred += read as u64;
            chunks += 1;
            if throttle.ready() {
                events.send(TransferEvent::Progress {
                    id,
                    direction: Direction::Outgoing,
                    transferred,
                    total_bytes,
                });
            }
        }

        let checksum = util::to_hex(hasher.finalize().as_bytes());
        trace!("文件 #{} 已发完：{} 块 / {} 字节", index, chunks, item.meta.size);
        protocol::write_message(
            &mut writer,
            &Message::FileEnd { index, checksum },
        )
        .await?;

        // 等这一文件的回执
        let t_ack0 = Instant::now();
        let ack = loop {
            match protocol::read_frame(&mut reader).await? {
                WireFrame::Message(Message::FileAck { index: i, ok, error }) if i == index => {
                    break (ok, error);
                }
                WireFrame::Message(Message::Cancel { reason }) => {
                    return Err(WireError::Protocol(format!("对方取消了传输: {reason}")));
                }
                _ => continue,
            }
        };
        t_ack += t_ack0.elapsed();
        trace!("文件 #{} 收到回执 ok={}", index, ack.0);
        events.send(TransferEvent::FileFinished {
            id,
            direction: Direction::Outgoing,
            index,
            path: item.meta.path.clone(),
            ok: ack.0,
            message: ack.1.clone(),
        });
        if !ack.0 {
            let message = ack.1.unwrap_or_else(|| "对方写入文件失败".to_string());
            protocol::write_message(
                &mut writer,
                &Message::Finished {
                    ok: false,
                    message: Some(message.clone()),
                },
            )
            .await
            .ok();
            events.send(TransferEvent::Finished {
                id,
                direction: Direction::Outgoing,
                ok: false,
                message: Some(message),
            });
            return Ok(());
        }
    }

    trace!(
        "发送耗时明细: 读盘 {:.0}ms / 写网络 {:.0}ms / 等回执 {:.0}ms",
        t_read.as_secs_f64() * 1000.0,
        t_write.as_secs_f64() * 1000.0,
        t_ack.as_secs_f64() * 1000.0
    );
    // 每个文件的 FileAck 才是成功判据，都已确认过了。
    let _ = protocol::write_message(
        &mut writer,
        &Message::Finished {
            ok: true,
            message: None,
        },
    )
    .await;
    events.send(TransferEvent::Progress {
        id,
        direction: Direction::Outgoing,
        transferred: total_bytes,
        total_bytes,
    });
    events.send(TransferEvent::Finished {
        id,
        direction: Direction::Outgoing,
        ok: true,
        message: None,
    });
    trace!("发送完成");
    Ok(())
}

async fn serve(stream: TcpStream, peer_addr: SocketAddr, events: Events) -> Result<()> {
    stream.set_nodelay(true).ok();
    let (mut reader, mut writer) = stream.into_split();

    let sender = match protocol::read_frame(&mut reader).await? {
        WireFrame::Message(Message::Hello { protocol, device }) => {
            if protocol != PROTOCOL_VERSION {
                let _ = protocol::write_message(
                    &mut writer,
                    &Message::Cancel {
                        reason: format!("协议版本不一致 (本机 v{PROTOCOL_VERSION})"),
                    },
                )
                .await;
                return Err(WireError::Protocol(format!("协议版本不匹配: {protocol}")));
            }
            device
        }
        _ => return Err(WireError::Protocol("首个消息不是 Hello".into())),
    };
    trace!("收到来自 {} ({peer_addr}) 的连接", sender.name);

    let offer = match protocol::read_frame(&mut reader).await? {
        WireFrame::Message(Message::Offer(offer)) => offer,
        // 同一条连接也承载聊天：第一条业务消息是 Chat 就走聊天分支
        WireFrame::Message(Message::Chat {
            text,
            at_ms,
            image,
        }) => {
            let mut image_data = None;
            if let Some(meta) = image {
                if meta.len as usize > MAX_CHAT_IMAGE {
                    let _ = protocol::write_message(&mut writer, &Message::ChatAck { ok: false }).await;
                    return Err(WireError::Protocol(format!(
                        "图片太大（上限 {} MB）",
                        MAX_CHAT_IMAGE / 1024 / 1024
                    )));
                }
                match protocol::read_frame(&mut reader).await? {
                    WireFrame::Blob(bytes) if bytes.len() == meta.len as usize => {
                        image_data = Some((meta.name, bytes));
                    }
                    _ => {
                        let _ =
                            protocol::write_message(&mut writer, &Message::ChatAck { ok: false }).await;
                        return Err(WireError::Protocol("图片数据与声明的长度不一致".into()));
                    }
                }
            }
            let ok = handle_chat(&sender, &text, at_ms, image_data, &events);
            let _ = protocol::write_message(&mut writer, &Message::ChatAck { ok }).await;
            return Ok(());
        }
        WireFrame::Message(Message::Cancel { reason }) => {
            return Err(WireError::Protocol(reason));
        }
        _ => return Err(WireError::Protocol("第二个消息不是 Offer/Chat".into())),
    };
    let id = offer.transfer_id;

    let (reply_tx, reply_rx) = oneshot::channel();
    events.send(TransferEvent::IncomingOffer {
        id,
        peer_name: sender.name.clone(),
        peer_addr,
        items: offer.items.clone(),
        total_bytes: offer.total_bytes,
        reply: reply_tx,
    });

    let decision = match timeout(ACCEPT_TIMEOUT, reply_rx).await {
        Ok(Ok(decision)) => decision,
        _ => OfferDecision::decline("接收方未响应"),
    };

    if !decision.accept {
        let message = decision
            .message
            .clone()
            .unwrap_or_else(|| "对方拒绝了本次传输".to_string());
        protocol::write_message(
            &mut writer,
            &Message::OfferReply(OfferReply {
                accept: false,
                message: Some(message.clone()),
            }),
        )
        .await?;
        events.send(TransferEvent::Finished {
            id,
            direction: Direction::Incoming,
            ok: false,
            message: Some(message),
        });
        return Ok(());
    }

    protocol::write_message(
        &mut writer,
        &Message::OfferReply(OfferReply {
            accept: true,
            message: None,
        }),
    )
    .await?;

    fs::create_dir_all(&decision.destination)
        .await
        .map_err(|err| WireError::Protocol(format!("创建目录失败: {err}")))?;

    events.send(TransferEvent::Started {
        id,
        direction: Direction::Incoming,
        peer: sender.name.clone(),
        total_bytes: offer.total_bytes,
        files: offer.total_files,
    });

    // 目标目录里已有同名内容时，改为 "名字 (1)"，避免静默覆盖
    let remap = disambiguate(&offer.items, &decision.destination);

    let mut transferred: u64 = 0;
    let mut throttle = Throttle::new(PROGRESS_INTERVAL);
    // 复用同一个缓冲区读帧：热路径上每块都不再分配内存
    let mut frame_buf: Vec<u8> = Vec::with_capacity(CHUNK_SIZE + 16);
    // 分项计时（PEERBEAM_TRACE 时输出）
    let (mut t_read, mut t_write, mut t_hash) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);

    for (index, item) in offer.items.iter().enumerate() {
        let index = index as u32;
        let relative = renamed_path(&item.path, &remap);
        let Some(target) = util::safe_join(&decision.destination, &relative) else {
            return Err(WireError::Protocol(format!("非法目标路径: {}", item.path)));
        };
        if item.is_dir {
            fs::create_dir_all(&target)
                .await
                .map_err(|err| WireError::Protocol(format!("创建目录失败: {err}")))?;
            continue;
        }

        // 等该文件的 FileStart
        let declared_size = loop {
            match read_frame_into(&mut reader, &mut frame_buf).await? {
                WireFrameRef::Message(Message::FileStart { index: i, size }) if i == index => {
                    break size;
                }
                WireFrameRef::Message(Message::Cancel { reason }) => {
                    return Err(WireError::Protocol(reason));
                }
                _ => continue,
            }
        };

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|err| WireError::Protocol(format!("创建目录失败: {err}")))?;
        }
        let mut file = File::create(&target)
            .await
            .map_err(|err| WireError::Protocol(format!("创建文件失败: {err}")))?;

        events.send(TransferEvent::FileStarted {
            id,
            direction: Direction::Incoming,
            index,
            path: item.path.clone(),
            size: declared_size,
        });

        let mut hasher = Checksum::new();
        let mut received: u64 = 0;
        let mut chunks: u64 = 0;
        let expected_checksum = loop {
            let t0 = Instant::now();
            let frame = read_frame_into(&mut reader, &mut frame_buf).await?;
            t_read += t0.elapsed();
            match frame {
                WireFrameRef::Chunk { index: i, data } if i == index => {
                    let t1 = Instant::now();
                    file.write_all(data)
                        .await
                        .map_err(|err| WireError::Protocol(format!("写入失败: {err}")))?;
                    t_write += t1.elapsed();
                    let t2 = Instant::now();
                    hasher.update(data);
                    t_hash += t2.elapsed();
                    received += data.len() as u64;
                    transferred += data.len() as u64;
                    chunks += 1;
                    if chunks % 4096 == 0 {
                        trace!("文件 #{} 已收 {} 块 / {} 字节", index, chunks, received);
                    }
                    if throttle.ready() {
                        events.send(TransferEvent::Progress {
                            id,
                            direction: Direction::Incoming,
                            transferred,
                            total_bytes: offer.total_bytes,
                        });
                    }
                }
                WireFrameRef::Message(Message::FileEnd { index: i, checksum }) if i == index => {
                    trace!("文件 #{} 收到 FileEnd（{} 块 / {} 字节）", index, chunks, received);
                    break checksum;
                }
                WireFrameRef::Message(Message::Cancel { reason }) => {
                    return Err(WireError::Protocol(reason));
                }
                _ => continue,
            }
        };

        file.flush().await.ok();
        drop(file);

        let actual = util::to_hex(hasher.finalize().as_bytes());
        let mut error = None;
        if received != declared_size {
            error = Some(format!("大小不一致：收到 {received} / 声明 {declared_size}"));
        } else if actual != expected_checksum {
            error = Some("内容校验失败（BLAKE3），文件已丢弃".to_string());
        }
        let ok = error.is_none();
        trace!("文件 #{} 校验 ok={}", index, ok);
        if !ok {
            let _ = fs::remove_file(&target).await;
        }
        let _ = protocol::write_message(
            &mut writer,
            &Message::FileAck {
                index,
                ok,
                error: error.clone(),
            },
        )
        .await;

        events.send(TransferEvent::FileFinished {
            id,
            direction: Direction::Incoming,
            index,
            path: item.path.clone(),
            ok,
            message: error.clone(),
        });

        if let Some(message) = error {
            let _ = protocol::write_message(
                &mut writer,
                &Message::Finished {
                    ok: false,
                    message: Some(message.clone()),
                },
            )
            .await;
            events.send(TransferEvent::Finished {
                id,
                direction: Direction::Incoming,
                ok: false,
                message: Some(message),
            });
            return Ok(());
        }
    }

    let _ = protocol::write_message(
        &mut writer,
        &Message::Finished {
            ok: true,
            message: None,
        },
    )
    .await;
    trace!(
        "接收耗时明细: 读帧 {:.0}ms / 写盘 {:.0}ms / 校验 {:.0}ms",
        t_read.as_secs_f64() * 1000.0,
        t_write.as_secs_f64() * 1000.0,
        t_hash.as_secs_f64() * 1000.0
    );
    events.send(TransferEvent::Progress {
        id,
        direction: Direction::Incoming,
        transferred: offer.total_bytes,
        total_bytes: offer.total_bytes,
    });
    events.send(TransferEvent::Finished {
        id,
        direction: Direction::Incoming,
        ok: true,
        message: None,
    });
    trace!("接收完成");
    Ok(())
}

/// 目标目录里已存在同名顶层条目时，为它找一个不冲突的新名字（"名字 (1)"）。
fn disambiguate(items: &[ItemMeta], destination: &Path) -> HashMap<String, String> {
    let mut remap = HashMap::new();
    for item in items {
        let top = item.path.split('/').next().unwrap_or("");
        if top.is_empty() || remap.contains_key(top) {
            continue;
        }
        let Some(existing) = util::safe_join(destination, top) else {
            continue;
        };
        if !existing.exists() {
            continue;
        }
        let mut counter = 1;
        loop {
            let candidate = format!("{top} ({counter})");
            let free = util::safe_join(destination, &candidate)
                .map(|path| !path.exists())
                .unwrap_or(false);
            if free {
                remap.insert(top.to_string(), candidate);
                break;
            }
            counter += 1;
            if counter > 999 {
                break;
            }
        }
    }
    remap
}

/// 只替换顶层名字，其余层级保持不变。
fn renamed_path(path: &str, remap: &HashMap<String, String>) -> String {
    match path.split_once('/') {
        Some((top, rest)) => match remap.get(top) {
            Some(new_top) => format!("{new_top}/{rest}"),
            None => path.to_string(),
        },
        None => remap.get(path).cloned().unwrap_or_else(|| path.to_string()),
    }
}
