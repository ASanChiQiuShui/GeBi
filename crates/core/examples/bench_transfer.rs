//! 吞吐基准：在本机回环上跑完整的"发送端 → TCP → 接收端 → 落盘"链路。
//!
//! ```text
//! cargo run -p peerbeam-core --release --example bench_transfer -- large 512
//! cargo run -p peerbeam-core --release --example bench_transfer -- many 2000 50
//! ```
//!
//! `large`：一个大文件（MB）；`many`：N 个小文件（每个 KB），用来观察每文件开销。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use peerbeam_core::protocol::DeviceInfo;
use peerbeam_core::scan::{scan_paths, LocalItem};
use peerbeam_core::transfer::{self, Direction, Events, OfferDecision, TransferEvent};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("peerbeam-bench-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 写一个伪随机内容的文件（避免全零被文件系统"稀疏化"影响读数）。
fn write_random(path: &std::path::Path, size: u64) {
    use std::io::Write;
    let mut file = std::fs::File::create(path).unwrap();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut left = size;
    while left > 0 {
        for chunk in buf.chunks_mut(8) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let bytes = state.to_le_bytes();
            let n = chunk.len().min(8);
            chunk[..n].copy_from_slice(&bytes[..n]);
        }
        let n = left.min(buf.len() as u64) as usize;
        file.write_all(&buf[..n]).unwrap();
        left -= n as u64;
    }
    file.sync_all().unwrap();
}

/// 只测磁盘：按接收端的方式（1 MiB 一次 WriteFile）写，再顺序读回来。
fn raw_io_bench(mb: u64) {
    use std::io::{Read, Write};
    let dir = temp_dir("rawio");
    let path = dir.join("rawio.bin");
    let buf = vec![7u8; 1024 * 1024];

    let started = Instant::now();
    let mut file = std::fs::File::create(&path).unwrap();
    for _ in 0..mb {
        file.write_all(&buf).unwrap();
    }
    file.flush().unwrap();
    let write_secs = started.elapsed().as_secs_f64();
    drop(file);

    let started = Instant::now();
    let mut file = std::fs::File::open(&path).unwrap();
    let mut sink = vec![0u8; 1024 * 1024];
    let mut read_total = 0u64;
    loop {
        let n = file.read(&mut sink).unwrap();
        if n == 0 {
            break;
        }
        read_total += n as u64;
    }
    let read_secs = started.elapsed().as_secs_f64();

    println!("磁盘写: {:.0} MiB/s", mb as f64 / write_secs);
    println!(
        "磁盘读: {:.0} MiB/s（{} MiB）",
        read_total as f64 / 1024.0 / 1024.0 / read_secs,
        read_total / 1024 / 1024
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 只测回环 TCP：1 MiB 一次写，接收端读进同一块缓冲区丢掉（不落盘、不校验）。
async fn tcp_bench(mb: u64) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let receiver = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = stream;
        let mut buf = vec![0u8; 1024 * 1024];
        let mut total = 0u64;
        loop {
            let n = stream.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            total += n as u64;
        }
        total
    });

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.set_nodelay(true).ok();
    let payload = vec![9u8; 1024 * 1024];
    let started = Instant::now();
    for _ in 0..mb {
        stream.write_all(&payload).await.unwrap();
    }
    stream.shutdown().await.ok();
    let secs = started.elapsed().as_secs_f64();
    let received = receiver.await.unwrap();
    println!(
        "回环 TCP: {:.0} MiB/s（发送 {} MiB / 接收 {} MiB）",
        received as f64 / 1024.0 / 1024.0 / secs,
        mb,
        received / 1024 / 1024
    );
}

/// 只测协议封帧：用真实 write_chunk/read_frame 走回环 TCP，接收端丢掉数据。
async fn framing_bench(mb: u64) {
    use peerbeam_core::protocol::{read_frame_into, write_chunk, WireFrameRef};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let receiver = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = Vec::with_capacity(1024 * 1024 + 16);
        let mut total = 0u64;
        loop {
            match read_frame_into(&mut stream, &mut buf).await {
                Ok(WireFrameRef::Chunk { data, .. }) => total += data.len() as u64,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        total
    });

    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.set_nodelay(true).ok();
    let mut stream = stream;
    let payload = vec![9u8; 1024 * 1024];
    let started = Instant::now();
    for _ in 0..mb {
        write_chunk(&mut stream, 0, &payload).await.unwrap();
    }
    let _ = tokio::io::AsyncWriteExt::shutdown(&mut stream).await;
    let secs = started.elapsed().as_secs_f64();
    let received = receiver.await.unwrap();
    println!(
        "封帧 + 回环 TCP: {:.0} MiB/s（接收 {} MiB）",
        received as f64 / 1024.0 / 1024.0 / secs,
        received / 1024 / 1024
    );
}

/// 只测 tokio::fs：异步 1 MiB 读写循环（不经过网络）。
async fn tokio_io_bench(mb: u64) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = temp_dir("tokioio");
    let path = dir.join("tokio.bin");
    let payload = vec![7u8; 1024 * 1024];

    let started = Instant::now();
    let mut file = tokio::fs::File::create(&path).await.unwrap();
    for _ in 0..mb {
        file.write_all(&payload).await.unwrap();
    }
    file.flush().await.unwrap();
    let write_secs = started.elapsed().as_secs_f64();
    drop(file);

    let started = Instant::now();
    let mut file = tokio::fs::File::open(&path).await.unwrap();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).await.unwrap();
        if n == 0 {
            break;
        }
        total += n as u64;
    }
    let read_secs = started.elapsed().as_secs_f64();
    println!("tokio 写: {:.0} MiB/s", mb as f64 / write_secs);
    println!(
        "tokio 读: {:.0} MiB/s（{} MiB）",
        total as f64 / 1024.0 / 1024.0 / read_secs,
        total / 1024 / 1024
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 只测"按接收端的方式创建很多小文件"：create_dir_all + create + write + flush，不经过网络。
async fn tokio_files_bench(count: usize, kb: u64) {
    use tokio::io::AsyncWriteExt;
    let dir = temp_dir("tokiofiles");
    let payload = vec![7u8; (kb * 1024) as usize];
    let started = Instant::now();
    for i in 0..count {
        let path = dir.join(format!("f{i:05}.bin"));
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await.unwrap();
        }
        let mut file = tokio::fs::File::create(&path).await.unwrap();
        file.write_all(&payload).await.unwrap();
        file.flush().await.unwrap();
    }
    let secs = started.elapsed().as_secs_f64();
    println!(
        "tokio 建文件: {:.1} ms/文件 · {:.0} 文件/s · {:.1} MiB/s",
        secs * 1000.0 / count as f64,
        count as f64 / secs,
        (count as f64 * kb as f64 / 1024.0) / secs
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "large".to_string());

    // 分项定位用：只测磁盘读写 / 只测回环 TCP，不跑完整链路
    if mode == "rawio" {
        let mb: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(1024);
        raw_io_bench(mb);
        return;
    }
    if mode == "tcp" {
        let mb: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(1024);
        tcp_bench(mb).await;
        return;
    }
    if mode == "framing" {
        let mb: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(1024);
        framing_bench(mb).await;
        return;
    }
    if mode == "tokioio" {
        let mb: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(1024);
        tokio_io_bench(mb).await;
        return;
    }

    if mode == "tokiofiles" {
        let count: usize = args.next().and_then(|v| v.parse().ok()).unwrap_or(2000);
        let kb: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(512);
        tokio_files_bench(count, kb).await;
        return;
    }

    let source_root = temp_dir("src");
    let dest_root = temp_dir("dst");

    let (items, total_bytes, files, label): (Vec<LocalItem>, u64, usize, String) = match mode.as_str() {
        "many" => {
            let count: usize = args.next().and_then(|v| v.parse().ok()).unwrap_or(1000);
            let kb: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(50);
            let folder = source_root.join("many");
            std::fs::create_dir_all(&folder).unwrap();
            for i in 0..count {
                write_random(&folder.join(format!("file-{i:05}.bin")), kb * 1024);
            }
            let outcome = scan_paths(&[folder]);
            let label = format!("{count} 个文件 × {kb} KB");
            (outcome.items, outcome.total_bytes, outcome.total_files as usize, label)
        }
        _ => {
            let mb: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(512);
            let file = source_root.join(format!("big-{mb}mb.bin"));
            write_random(&file, mb * 1024 * 1024);
            let outcome = scan_paths(&[file]);
            let label = format!("1 个文件 × {mb} MB");
            (outcome.items, outcome.total_bytes, 1, label)
        }
    };

    // 起接收端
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

    println!("模式: {label}，总大小 {:.1} MB", total_bytes as f64 / 1024.0 / 1024.0);
    let copy_source = items
        .iter()
        .find(|item| !item.meta.is_dir)
        .map(|item| item.abs.clone());
    let started = Instant::now();
    transfer::send_to(
        Uuid::new_v4(),
        addr,
        DeviceInfo::new("基准发送端", 0),
        items,
        Events::new(tx.clone()),
    )
    .await;

    let mut ok = false;
    timeout(Duration::from_secs(600), async {
        while let Some(event) = done_rx.recv().await {
            if let TransferEvent::Finished {
                id: _,
                direction: Direction::Outgoing,
                ok: done_ok,
                message,
            } = event
            {
                ok = done_ok;
                if !done_ok {
                    eprintln!("失败: {message:?}");
                }
                break;
            }
        }
    })
    .await
    .expect("基准超时");

    let elapsed = started.elapsed();
    let mib = total_bytes as f64 / 1024.0 / 1024.0;
    let secs = elapsed.as_secs_f64();
    println!(
        "结果: {} · 耗时 {:.2}s · {:.1} MiB/s · {:.0} 文件/s",
        if ok { "成功" } else { "失败" },
        secs,
        mib / secs,
        files as f64 / secs
    );

    // 参照：同盘裸拷贝（同样的页缓存条件）
    if mode != "many" {
        let src = copy_source.expect("至少要有一个文件");
        let dst = dest_root.join("raw-copy.bin");
        let copy_started = Instant::now();
        std::fs::copy(&src, &dst).unwrap();
        let copy_secs = copy_started.elapsed().as_secs_f64();
        println!(
            "参照: 裸拷贝 {:.1} MiB/s（隔壁为它的 {:.0}%）",
            mib / copy_secs,
            (mib / secs) / (mib / copy_secs) * 100.0
        );
    }

    let _ = std::fs::remove_dir_all(&source_root);
    let _ = std::fs::remove_dir_all(&dest_root);
}
