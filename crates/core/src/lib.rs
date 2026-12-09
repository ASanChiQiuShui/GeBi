//! 隔壁的核心库：线协议、局域网发现、文件/文件夹传输。
//!
//! 这里不含任何 UI 依赖，可以被 GUI、CLI 或测试直接复用。

pub mod chat;
pub mod discovery;
pub mod profile;
pub mod protocol;
pub mod scan;
pub mod transfer;
pub mod util;

pub use chat::ChatMessage;
pub use discovery::{DiscoveryEvent, DiscoveryHandle, Peer};
pub use profile::Profile;
pub use protocol::{DeviceInfo, ItemMeta, Message, Offer, OfferReply, PROTOCOL_VERSION};
pub use scan::{scan_paths, LocalItem, ScanOutcome};
pub use transfer::{
    run_server, send_chat, send_chat_many, send_to, Direction, Events, OfferDecision, TransferEvent,
};
