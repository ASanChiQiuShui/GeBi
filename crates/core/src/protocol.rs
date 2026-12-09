//! 线协议：长度前缀帧 + JSON 控制消息 + 二进制数据块。
//!
//! ```text
//! +--------+--------+-----------------------------+
//! | len:4B | tag:1B | body: len-1 字节             |
//! +--------+--------+-----------------------------+
//! len  = "长度字段之后"的字节数（tag + body），小端
//! tag  = 1 控制消息(JSON) / 2 文件数据块(body = index:4B + payload)
//! ```

use serde::{Deserialize, Serialize};
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

/// 协议版本，双方必须一致才会互传。
///
/// v1 → v2：校验算法从 SHA-256 换成 BLAKE3。
/// v2 → v3：设备信息增加头像；新增聊天消息。
pub const PROTOCOL_VERSION: u16 = 3;
/// 应用标识，用于过滤局域网里的无关 UDP 包。
pub const APP_ID: &str = "peerbeam";
/// 发现/广播端口。
pub const DISCOVERY_PORT: u16 = 47821;
/// 默认传输端口（被占用时会自动退到系统分配的端口）。
pub const TRANSFER_PORT: u16 = 47822;
/// 单个数据块大小。
pub const CHUNK_SIZE: usize = 512 * 1024;
/// 单帧上限，防止恶意/损坏的长度字段吃光内存。
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

const TAG_MESSAGE: u8 = 1;
const TAG_CHUNK: u8 = 2;
const TAG_BLOB: u8 = 3;
/// 数据块的头部长度：len(4) + tag(1) + index(4)。
const CHUNK_HEADER_LEN: usize = 9;

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("连接中断: {0}")]
    Io(#[from] io::Error),
    #[error("数据格式错误: {0}")]
    Json(#[from] serde_json::Error),
    #[error("协议错误: {0}")]
    Protocol(String),
}

pub type Result<T> = std::result::Result<T, WireError>;

/// 一台局域网内的设备。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceInfo {
    /// 稳定标识（来自本地档案），IP/昵称变化都不影响它。
    pub id: Uuid,
    /// 展示名，默认取主机名，可在设置里改。
    pub name: String,
    /// "windows" / "linux" / "macos"。
    pub os: String,
    /// 本机 TCP 监听端口。
    pub transfer_port: u16,
    /// 应用版本。
    pub version: String,
    /// 头像底色 0xRRGGBB。
    #[serde(default = "default_avatar_color")]
    pub avatar_color: u32,
    /// 头像字符（1–2 个）。
    #[serde(default)]
    pub avatar_glyph: String,
}

fn default_avatar_color() -> u32 {
    0x4c8dff
}

impl DeviceInfo {
    pub fn new(name: impl Into<String>, transfer_port: u16) -> Self {
        let name = name.into();
        Self {
            id: Uuid::new_v4(),
            avatar_color: crate::util::avatar_color_for(&name),
            avatar_glyph: crate::util::avatar_glyph_for(&name),
            name,
            os: std::env::consts::OS.to_string(),
            transfer_port,
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    /// 用本地档案构造：身份、昵称、头像都来自磁盘，重启/IP 变化后保持不变。
    pub fn from_profile(profile: &crate::profile::Profile, transfer_port: u16) -> Self {
        Self {
            id: profile.device_id,
            name: profile.name.clone(),
            os: std::env::consts::OS.to_string(),
            transfer_port,
            version: env!("CARGO_PKG_VERSION").to_string(),
            avatar_color: profile.avatar_color,
            avatar_glyph: profile.avatar_glyph.clone(),
        }
    }
}

/// 一个待传输条目（文件或目录），路径始终是相对路径、以 `/` 分隔。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ItemMeta {
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
}

/// 发送方发起的一次传输。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Offer {
    pub transfer_id: Uuid,
    pub sender: DeviceInfo,
    pub items: Vec<ItemMeta>,
    pub total_bytes: u64,
    pub total_files: u32,
}

/// 接收方对 Offer 的答复。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OfferReply {
    pub accept: bool,
    pub message: Option<String>,
}

/// 聊天里的图片描述：正文之后紧跟一帧二进制数据（`TAG_BLOB`）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ChatImage {
    /// 文件名（已去掉路径，接收方会重新命名落盘）。
    pub name: String,
    /// 二进制长度，必须与随后的 Blob 帧一致。
    pub len: u32,
}

/// 控制消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Message {
    Hello {
        protocol: u16,
        device: DeviceInfo,
    },
    Offer(Offer),
    OfferReply(OfferReply),
    FileStart {
        index: u32,
        size: u64,
    },
    FileEnd {
        index: u32,
        checksum: String,
    },
    FileAck {
        index: u32,
        ok: bool,
        error: Option<String>,
    },
    Finished {
        ok: bool,
        message: Option<String>,
    },
    Cancel {
        reason: String,
    },
    /// 一条聊天消息（不带文件，接收方落盘后回 ChatAck）。
    Chat {
        text: String,
        at_ms: u64,
        /// 有图片时，紧接着会发一帧 `TAG_BLOB`。
        #[serde(default)]
        image: Option<ChatImage>,
    },
    ChatAck {
        ok: bool,
    },
}

/// 读出的帧。
#[derive(Debug)]
pub enum WireFrame {
    Message(Message),
    Chunk { index: u32, data: Vec<u8> },
    /// 一段裸二进制（目前只有聊天图片用）。
    Blob(Vec<u8>),
}

/// 借用形式的数据块帧：`data` 直接指向调用方提供的缓冲区，零拷贝。
#[derive(Debug)]
pub enum WireFrameRef<'a> {
    Message(Message),
    Chunk { index: u32, data: &'a [u8] },
    Blob(&'a [u8]),
}

pub async fn write_message<W>(writer: &mut W, message: &Message) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let body = serde_json::to_vec(message)?;
    let len = (1 + body.len()) as u32;
    writer.write_all(&len.to_le_bytes()).await?;
    writer.write_all(&[TAG_MESSAGE]).await?;
    writer.write_all(&body).await?;
    writer.flush().await?;
    Ok(())
}

/// 写一个文件数据块。头和数据走同一次 `write_vectored`，避免每块多一个 TCP 小包。
pub async fn write_chunk<W>(writer: &mut W, index: u32, data: &[u8]) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    // len 只统计"长度字段之后"的字节：tag(1) + index(4) + data
    let len = (5 + data.len()) as u32;
    let mut header = [0u8; CHUNK_HEADER_LEN];
    header[0..4].copy_from_slice(&len.to_le_bytes());
    header[4] = TAG_CHUNK;
    header[5..9].copy_from_slice(&index.to_le_bytes());

    if writer.is_write_vectored() {
        let total = header.len() + data.len();
        let mut written = 0usize;
        while written < total {
            let bufs: [io::IoSlice<'_>; 2] = if written < header.len() {
                [
                    io::IoSlice::new(&header[written..]),
                    io::IoSlice::new(data),
                ]
            } else {
                [
                    io::IoSlice::new(&data[written - header.len()..]),
                    io::IoSlice::new(&[]),
                ]
            };
            let n = writer.write_vectored(&bufs).await?;
            if n == 0 {
                return Err(WireError::Io(io::Error::from(io::ErrorKind::WriteZero)));
            }
            written += n;
        }
    } else {
        writer.write_all(&header).await?;
        writer.write_all(data).await?;
    }
    Ok(())
}

/// 写一段裸二进制（长度上限同样是 `MAX_FRAME_BYTES`）。
pub async fn write_blob<W>(writer: &mut W, data: &[u8]) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    if data.len() + 1 > MAX_FRAME_BYTES {
        return Err(WireError::Protocol(format!("二进制块太大: {} 字节", data.len())));
    }
    let len = (1 + data.len()) as u32;
    let mut header = [0u8; 5];
    header[0..4].copy_from_slice(&len.to_le_bytes());
    header[4] = TAG_BLOB;
    writer.write_all(&header).await?;
    writer.write_all(data).await?;
    Ok(())
}

/// 读一帧，复用调用方的缓冲区（热路径用这个，避免每块都分配一次内存）。
///
/// `buf` 会在需要时扩容，之后一直复用；返回的 `data` 借用它。
pub async fn read_frame_into<'a, R>(
    reader: &mut R,
    buf: &'a mut Vec<u8>,
) -> Result<WireFrameRef<'a>>
where
    R: AsyncRead + Unpin,
{
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(WireError::Protocol(format!("帧长度非法: {len}")));
    }
    if buf.len() < len {
        buf.resize(len, 0);
    }
    reader.read_exact(&mut buf[..len]).await?;
    match buf[0] {
        TAG_MESSAGE => Ok(WireFrameRef::Message(serde_json::from_slice(&buf[1..len])?)),
        TAG_BLOB => Ok(WireFrameRef::Blob(&buf[1..len])),
        TAG_CHUNK => {
            if len < 5 {
                return Err(WireError::Protocol("数据块过短".into()));
            }
            // buf = [tag][index:4][data...]
            let index = u32::from_le_bytes([buf[1], buf[2], buf[3], buf[4]]);
            Ok(WireFrameRef::Chunk {
                index,
                data: &buf[5..len],
            })
        }
        other => Err(WireError::Protocol(format!("未知帧类型: {other}"))),
    }
}

pub async fn read_frame<R>(reader: &mut R) -> Result<WireFrame>
where
    R: AsyncRead + Unpin,
{
    let mut buf = Vec::new();
    match read_frame_into(reader, &mut buf).await? {
        WireFrameRef::Message(message) => Ok(WireFrame::Message(message)),
        WireFrameRef::Chunk { index, data } => Ok(WireFrame::Chunk {
            index,
            data: data.to_vec(),
        }),
        WireFrameRef::Blob(data) => Ok(WireFrame::Blob(data.to_vec())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_roundtrip() {
        let mut wire: Vec<u8> = Vec::new();
        let msg = Message::Hello {
            protocol: PROTOCOL_VERSION,
            device: DeviceInfo::new("测试机", 4321),
        };
        write_message(&mut wire, &msg).await.unwrap();
        write_chunk(&mut wire, 7, b"hello world").await.unwrap();

        let mut cursor: &[u8] = &wire;
        match read_frame(&mut cursor).await.unwrap() {
            WireFrame::Message(Message::Hello { protocol, device }) => {
                assert_eq!(protocol, PROTOCOL_VERSION);
                assert_eq!(device.name, "测试机");
            }
            other => panic!("unexpected frame: {other:?}"),
        }
        match read_frame(&mut cursor).await.unwrap() {
            WireFrame::Chunk { index, data } => {
                assert_eq!(index, 7);
                assert_eq!(data, b"hello world");
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    #[tokio::test]
    async fn rejects_absurd_length() {
        let wire = u32::MAX.to_le_bytes().to_vec();
        let mut cursor: &[u8] = &wire;
        let err = read_frame(&mut cursor).await.unwrap_err();
        assert!(matches!(err, WireError::Protocol(_)));
    }
}
