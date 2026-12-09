//! 端到端集成测试：同一台机器上起两个"设备"，通过真实 TCP 传一个文件夹。

use std::path::PathBuf;
use std::time::Duration;

use peerbeam_core::protocol::{DeviceInfo, Message};
use peerbeam_core::scan::{scan_paths, LocalItem};
use peerbeam_core::transfer::{
    self, Direction, Events, OfferDecision, TransferEvent,
};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "peerbeam-it-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_source(root: &PathBuf) -> Vec<LocalItem> {
    let payload = root.join("相册");
    std::fs::create_dir_all(payload.join("2025")).unwrap();
    std::fs::write(payload.join("说明.txt"), "PeerBeam 测试".as_bytes()).unwrap();
    std::fs::write(payload.join("2025").join("big.bin"), vec![7u8; 300 * 1024]).unwrap();
    std::fs::write(payload.join("empty.txt"), b"").unwrap();
    scan_paths(&[payload]).items
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transfers_a_folder_over_loopback() {
    let source_root = temp_dir("source");
    let dest_root = temp_dir("dest");
    let items = build_source(&source_root);
    assert_eq!(items.len(), 5, "目录 + 3 个文件 + 子目录");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(transfer::run_server(
        listener,
        Events::new(tx.clone()),
    ));

    // 接收端自动答应，并把事件转发出来
    let (done_tx, mut done_rx) = mpsc::unbounded_channel();
    let dest_for_task = dest_root.clone();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            match event {
                TransferEvent::IncomingOffer { reply, .. } => {
                    let _ = reply.send(OfferDecision::accept(dest_for_task.clone()));
                }
                other => {
                    if done_tx.send(other).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let sender_id = Uuid::new_v4();
    transfer::send_to(
        sender_id,
        addr,
        DeviceInfo::new("本机测试", 1234),
        items,
        Events::new(tx.clone()),
    )
    .await;

    // 收集直到收发两侧都 Finished
    let mut outgoing_ok = false;
    let mut incoming_ok = false;
    timeout(Duration::from_secs(15), async {
        while let Some(event) = done_rx.recv().await {
            if let TransferEvent::Finished { direction, ok, .. } = event {
                match direction {
                    Direction::Outgoing => outgoing_ok = ok,
                    Direction::Incoming => incoming_ok = ok,
                }
                if outgoing_ok && incoming_ok {
                    break;
                }
            }
        }
    })
    .await
    .expect("传输超时");

    assert!(outgoing_ok, "发送端应报告成功");
    assert!(incoming_ok, "接收端应报告成功");

    // 落盘校验
    let received = dest_root.join("相册");
    assert_eq!(
        std::fs::read_to_string(received.join("说明.txt")).unwrap(),
        "PeerBeam 测试"
    );
    assert_eq!(
        std::fs::read(received.join("2025").join("big.bin")).unwrap(),
        vec![7u8; 300 * 1024]
    );
    assert_eq!(std::fs::metadata(received.join("empty.txt")).unwrap().len(), 0);

    let _ = std::fs::remove_dir_all(&source_root);
    let _ = std::fs::remove_dir_all(&dest_root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn declined_offer_is_reported_not_written() {
    let source_root = temp_dir("decline-src");
    let dest_root = temp_dir("decline-dst");
    std::fs::write(source_root.join("a.txt"), b"hello").unwrap();
    let items = scan_paths(&[source_root.join("a.txt")]).items;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(transfer::run_server(listener, Events::new(tx.clone())));

    let (done_tx, mut done_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            match event {
                TransferEvent::IncomingOffer { reply, .. } => {
                    let _ = reply.send(OfferDecision::decline("测试拒绝"));
                }
                other => {
                    if done_tx.send(other).is_err() {
                        break;
                    }
                }
            }
        }
    });

    transfer::send_to(
        Uuid::new_v4(),
        addr,
        DeviceInfo::new("拒绝测试", 1234),
        items,
        Events::new(tx.clone()),
    )
    .await;

    let mut declined = false;
    timeout(Duration::from_secs(10), async {
        while let Some(event) = done_rx.recv().await {
            if let TransferEvent::Declined { .. } = event {
                declined = true;
                break;
            }
        }
    })
    .await
    .expect("等待拒绝超时");
    assert!(declined, "应收到 Declined 事件");

    assert!(
        !dest_root.join("a.txt").exists(),
        "被拒绝时不应写入任何文件"
    );
    let _ = std::fs::remove_dir_all(&source_root);
    let _ = std::fs::remove_dir_all(&dest_root);
}

/// 协议握手：版本不一致时接收端应主动拒绝。
#[tokio::test]
async fn rejects_protocol_mismatch() {
    use peerbeam_core::protocol::{write_message, WireFrame};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    tokio::spawn(transfer::run_server(listener, Events::new(tx)));

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    write_message(
        &mut stream,
        &Message::Hello {
            protocol: 999,
            device: DeviceInfo::new("未来版本", 1),
        },
    )
    .await
    .unwrap();

    let reply = peerbeam_core::protocol::read_frame(&mut stream)
        .await
        .expect("应收到一条消息");
    match reply {
        WireFrame::Message(Message::Cancel { reason }) => {
            assert!(reason.contains("协议版本"));
        }
        other => panic!("期望 Cancel，实际 {other:?}"),
    }
}

/// 目标目录已有同名文件夹时，第二次接收应落到 "名字 (1)"，不覆盖。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn avoids_overwriting_existing_folder() {
    let source_root = temp_dir("collide-src");
    let dest_root = temp_dir("collide-dst");
    std::fs::create_dir_all(source_root.join("照片")).unwrap();
    std::fs::write(source_root.join("照片/a.jpg"), b"new").unwrap();
    std::fs::create_dir_all(dest_root.join("照片")).unwrap();
    std::fs::write(dest_root.join("照片/a.jpg"), b"old").unwrap();

    let items = scan_paths(&[source_root.join("照片")]).items;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(transfer::run_server(listener, Events::new(tx.clone())));

    let (done_tx, mut done_rx) = mpsc::unbounded_channel();
    let dest_for_task = dest_root.clone();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            match event {
                TransferEvent::IncomingOffer { reply, .. } => {
                    let _ = reply.send(OfferDecision::accept(dest_for_task.clone()));
                }
                other => {
                    if done_tx.send(other).is_err() {
                        break;
                    }
                }
            }
        }
    });

    transfer::send_to(
        Uuid::new_v4(),
        addr,
        DeviceInfo::new("冲突测试", 1234),
        items,
        Events::new(tx.clone()),
    )
    .await;

    let mut finished_ok = false;
    timeout(Duration::from_secs(10), async {
        while let Some(event) = done_rx.recv().await {
            if let TransferEvent::Finished {
                direction: Direction::Incoming,
                ok,
                ..
            } = event
            {
                finished_ok = ok;
                break;
            }
        }
    })
    .await
    .expect("传输超时");
    assert!(finished_ok);

    assert_eq!(std::fs::read(dest_root.join("照片/a.jpg")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(dest_root.join("照片 (1)/a.jpg")).unwrap(),
        b"new"
    );

    let _ = std::fs::remove_dir_all(&source_root);
    let _ = std::fs::remove_dir_all(&dest_root);
}

/// 聊天：发一条消息，接收端应收到同一个文本，并回 ChatAck。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sends_a_chat_message() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(transfer::run_server(listener, Events::new(tx.clone())));

    let (got_tx, mut got_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if let TransferEvent::ChatReceived { text, peer_name, .. } = event {
                let _ = got_tx.send((text, peer_name));
            }
        }
    });

    transfer::send_chat(
        addr,
        DeviceInfo::new("聊天测试", 0),
        "你好，这是一条测试消息".to_string(),
        None,
    )
    .await
    .expect("对方应确认收到");

    let (text, peer_name) = timeout(Duration::from_secs(5), got_rx.recv())
        .await
        .expect("等待聊天消息超时")
        .expect("通道被关闭");
    assert_eq!(text, "你好，这是一条测试消息");
    assert_eq!(peer_name, "聊天测试");
}

/// 超长/空白消息应被接收端拒绝（返回错误而不是静默成功）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_oversized_chat() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    tokio::spawn(transfer::run_server(listener, Events::new(tx)));

    let huge = "x".repeat(5000);
    let result = transfer::send_chat(addr, DeviceInfo::new("刷屏", 0), huge, None).await;
    assert!(result.is_err(), "超长消息应被拒绝");
}

/// 聊天带图片：接收端应拿到同样的字节。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sends_chat_image() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(transfer::run_server(listener, Events::new(tx.clone())));

    let (got_tx, mut got_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if let TransferEvent::ChatReceived { image, .. } = event {
                let _ = got_tx.send(image);
            }
        }
    });

    let payload = vec![0xABu8; 300 * 1024];
    transfer::send_chat(
        addr,
        DeviceInfo::new("图片测试", 0),
        String::new(),
        Some(("shot.png".to_string(), payload.clone())),
    )
    .await
    .expect("对方应确认收到");

    let received = timeout(Duration::from_secs(10), got_rx.recv())
        .await
        .expect("等待图片超时")
        .expect("通道被关闭")
        .expect("应带图片");
    assert_eq!(received.0, "shot.png");
    assert_eq!(received.1, payload, "图片字节应原样送达");
}
