//! 命令行发送端，用来在没有第二个人的情况下演示/自测 GUI 的接收流程。
//!
//! ```text
//! cargo run -p peerbeam-core --example send_demo -- 127.0.0.1:47822 .\some\folder
//! ```

use peerbeam_core::protocol::DeviceInfo;
use peerbeam_core::scan::scan_paths;
use peerbeam_core::transfer::{self, Events};
use std::net::SocketAddr;
use uuid::Uuid;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let addr: SocketAddr = args
        .next()
        .expect("用法: send_demo <ip:port> <文件或目录>")
        .parse()
        .expect("地址格式应为 ip:port");
    let path = args.next().expect("缺少要发送的文件或目录");

    let outcome = scan_paths(&[path.into()]);
    println!(
        "准备发送 {} 个文件（{} 字节）到 {addr}",
        outcome.total_files, outcome.total_bytes
    );
    if outcome.items.is_empty() {
        eprintln!("没有可发送的内容");
        std::process::exit(1);
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            println!("{event:?}");
        }
    });

    transfer::send_to(
        Uuid::new_v4(),
        addr,
        DeviceInfo::new("演示发送端", 0),
        outcome.items,
        Events::new(tx),
    )
    .await;
}
