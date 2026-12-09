//! 命令行聊天端：给界面喂一条聊天消息（可带一张图片），方便自测。
//!
//! ```text
//! cargo run -p peerbeam-core --example send_chat_demo -- 127.0.0.1:47822 "你好"
//! cargo run -p peerbeam-core --example send_chat_demo -- 127.0.0.1:47822 "看这个" .\shot.png
//! ```

use peerbeam_core::protocol::DeviceInfo;
use peerbeam_core::transfer::send_chat;
use std::net::SocketAddr;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let addr: SocketAddr = args
        .next()
        .expect("用法: send_chat_demo <ip:port> <消息> [图片路径]")
        .parse()
        .expect("地址格式应为 ip:port");
    let text = args.next().unwrap_or_else(|| "你好，这是一条测试消息".to_string());
    let image = args.next().map(|path| {
        let path = std::path::PathBuf::from(path);
        let bytes = std::fs::read(&path).expect("读取图片失败");
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "shot.png".to_string());
        println!("图片: {name}（{} KB）", bytes.len() / 1024);
        (name, bytes)
    });

    let device = DeviceInfo::new("演示聊天端", 0);
    match send_chat(addr, device, text, image).await {
        Ok(()) => println!("已送达 {addr}"),
        Err(err) => {
            println!("发送失败: {err}");
            std::process::exit(1);
        }
    }
}
