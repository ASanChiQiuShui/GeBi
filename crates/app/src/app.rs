//! 应用状态、网络启动与事件处理。

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use gpui::{px, AppContext as _, Context, Entity, WeakEntity};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use peerbeam_core::chat::{self, ChatMessage};
use peerbeam_core::discovery::{self, DiscoveryEvent, DiscoveryHandle, Peer};
use peerbeam_core::profile::Profile;
use peerbeam_core::protocol::{DeviceInfo, ItemMeta, DISCOVERY_PORT, TRANSFER_PORT};
use peerbeam_core::scan::{scan_paths, LocalItem, ScanOutcome};
use peerbeam_core::transfer::{self, Direction, Events, OfferDecision, TransferEvent};
use peerbeam_core::util;

use crate::text_input::TextInput;

/// 主区域当前显示哪一页。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Transfers,
    Chat,
}

/// UI 线程收到的所有异步消息。
pub enum UiEvent {
    Transfer(TransferEvent),
    Discovery(DiscoveryEvent),
    /// 用户在系统对话框里挑好了路径。
    Picked(Vec<PathBuf>),
    /// 用户为"接收"选择了目录。
    SaveDirPicked(PathBuf),
    /// 用户为聊天记录选择了目录。
    ChatDirPicked(PathBuf),
    /// 选好并压缩过的图片，等待发送。
    ImagePicked {
        name: String,
        bytes: Vec<u8>,
    },
    /// 文件夹扫描完成。token 对不上说明用户已经清空或又选了新的，结果作废。
    Scanned {
        token: u64,
        outcome: Box<ScanOutcome>,
    },
    /// 与具体操作无关的提示。
    Notice(String),
}

/// 启动一次：tokio runtime、监听端口、发现服务、事件桥。
pub struct Boot {
    pub runtime: tokio::runtime::Runtime,
    pub device: DeviceInfo,
    /// 本地档案（稳定身份、昵称、头像、目录）。
    pub profile: Profile,
    /// 与发现服务共享的设备信息，改名/换头像后写这里即可。
    pub shared_device: Arc<RwLock<DeviceInfo>>,
    pub events_tx: mpsc::UnboundedSender<TransferEvent>,
    pub ui_tx: mpsc::UnboundedSender<UiEvent>,
    pub ui_rx: mpsc::UnboundedReceiver<UiEvent>,
    /// 聊天图片资源目录（与 `ChatAssets` 共享）。
    pub assets_dir: Arc<RwLock<PathBuf>>,
    _discovery: DiscoveryHandle,
}

impl Boot {
    pub fn start(
        profile: Profile,
        assets_dir: Arc<RwLock<PathBuf>>,
    ) -> anyhow::Result<Boot> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("peerbeam-net")
            .build()?;

        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let (disc_tx, disc_rx) = mpsc::unbounded_channel();
        let (ui_tx, ui_rx) = mpsc::unbounded_channel();

        // 端口可用环境变量覆盖：同一台机器跑多个实例、或端口被别的程序占用时很有用
        let transfer_port = util::env_u16("PEERBEAM_PORT", TRANSFER_PORT);
        let discovery_port = util::env_u16("PEERBEAM_DISCOVERY_PORT", DISCOVERY_PORT);

        // 优先用固定端口（方便说明/防火墙），被占用就退到系统分配端口
        let listener = runtime.block_on(async {
            match TcpListener::bind(("0.0.0.0", transfer_port)).await {
                Ok(listener) => Ok::<_, std::io::Error>(listener),
                Err(_) => TcpListener::bind(("0.0.0.0", 0)).await,
            }
        })?;
        let port = listener
            .local_addr()
            .map(|addr| addr.port())
            .unwrap_or(TRANSFER_PORT);

        // 身份来自磁盘：重启、换 IP 都不会变
        profile.ensure_dirs();
        let device = DeviceInfo::from_profile(&profile, port);
        let shared_device = Arc::new(RwLock::new(device.clone()));

        runtime.spawn(transfer::run_server(listener, Events::new(events_tx.clone())));

        let discovery = {
            let _guard = runtime.enter();
            discovery::spawn(shared_device.clone(), disc_tx, discovery_port)
        };

        // 把两个引擎通道汇聚成一个 UI 通道，界面只轮询一处
        let transfer_ui_tx = ui_tx.clone();
        runtime.spawn(async move {
            let mut rx = events_rx;
            while let Some(event) = rx.recv().await {
                if transfer_ui_tx.send(UiEvent::Transfer(event)).is_err() {
                    break;
                }
            }
        });
        let discovery_ui_tx = ui_tx.clone();
        runtime.spawn(async move {
            let mut rx = disc_rx;
            while let Some(event) = rx.recv().await {
                if discovery_ui_tx.send(UiEvent::Discovery(event)).is_err() {
                    break;
                }
            }
        });

        Ok(Boot {
            runtime,
            device,
            profile,
            shared_device,
            events_tx,
            ui_tx,
            ui_rx,
            assets_dir,
            _discovery: discovery,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    /// 已发出报价，等对方点接收
    Waiting,
    Active,
    Done,
    Declined,
    Failed,
}

pub struct TransferRow {
    pub id: Uuid,
    pub direction: Direction,
    pub peer: String,
    pub title: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub files_total: u32,
    pub files_done: u32,
    pub state: RowState,
    pub current: String,
    pub speed: f64,
    pub message: Option<String>,
    /// 速度曲线采样：(相对开始秒数, 字节/秒)
    pub samples: Vec<(f64, f64)>,
    pub started_at: Instant,
    /// 界面上的进度（每帧 lerp 逼近真实值，避免跳变）
    pub shown: f32,
    last_sample: Instant,
    last_bytes: u64,
}

impl TransferRow {
    fn new(
        id: Uuid,
        direction: Direction,
        peer: String,
        title: String,
        total_bytes: u64,
        files_total: u32,
    ) -> Self {
        Self {
            id,
            direction,
            peer,
            title,
            total_bytes,
            done_bytes: 0,
            files_total,
            files_done: 0,
            state: RowState::Waiting,
            current: String::new(),
            speed: 0.0,
            message: None,
            samples: Vec::new(),
            started_at: Instant::now(),
            shown: 0.0,
            last_sample: Instant::now(),
            last_bytes: 0,
        }
    }

    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            if matches!(self.state, RowState::Done) {
                1.0
            } else {
                0.0
            }
        } else {
            (self.done_bytes as f32 / self.total_bytes as f32).clamp(0.0, 1.0)
        }
    }

    fn sample_speed(&mut self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_sample).as_secs_f64();
        if elapsed >= 0.15 {
            let delta = self.done_bytes.saturating_sub(self.last_bytes) as f64;
            self.speed = delta / elapsed;
            self.last_sample = now;
            self.last_bytes = self.done_bytes;
        }
    }
}

/// 待处理的入站报价（界面上是一个确认弹窗）。
pub struct Incoming {
    pub peer_name: String,
    pub peer_addr: String,
    pub items: Vec<ItemMeta>,
    pub total_bytes: u64,
    pub reply: Option<oneshot::Sender<OfferDecision>>,
    pub destination: PathBuf,
}

pub struct BeamApp {
    pub device: DeviceInfo,
    pub profile: Profile,
    pub save_dir: PathBuf,
    pub chat_dir: PathBuf,
    pub peers: Vec<Peer>,
    pub selected: Option<Uuid>,
    pub staged: Vec<LocalItem>,
    pub staged_roots: Vec<PathBuf>,
    pub staged_bytes: u64,
    pub staged_files: u32,
    pub staged_dirs: u32,
    pub staged_warnings: Vec<String>,
    pub scanning: u32,
    /// 每次重新扫描加一。过期的扫描结果直接丢掉，避免清空之后又被填回来。
    scan_token: u64,
    pub transfers: Vec<TransferRow>,
    pub incoming: Option<Incoming>,
    pub toast: Option<Toast>,
    pub transfer_port: u16,
    pub tab: Tab,
    /// 群聊记录（整个局域网一个群）。
    pub chat_log: Vec<ChatMessage>,
    /// 启动时从旧版单聊合并过来的条数（>0 时提示一下）。
    migrated: usize,
    pub settings_open: bool,
    /// 表情面板是否展开。
    pub emoji_open: bool,
    pub chat_scroll: gpui::ScrollHandle,
    /// 拖动滚动条时的起点：(按下时的鼠标 y, 当时的滚动偏移)，单位都是像素。
    pub chat_scroll_drag: Option<(f32, f32)>,
    /// 页面切换 / 新消息的动画起点（渲染时按经过时间算透明度）
    pub page_started: std::time::Instant,
    pub last_message_at: std::time::Instant,
    /// 循环动画用的时钟起点
    pub clock: std::time::Instant,
    /// 下一条消息到达/切到聊天页时，把列表滚到底部。
    chat_scroll_pending: bool,
    pub name_input: Entity<TextInput>,
    pub glyph_input: Entity<TextInput>,
    pub chat_input: Entity<TextInput>,
    shared_device: Arc<RwLock<DeviceInfo>>,
    assets_dir: Arc<RwLock<PathBuf>>,
    runtime: tokio::runtime::Runtime,
    events_tx: mpsc::UnboundedSender<TransferEvent>,
    ui_tx: mpsc::UnboundedSender<UiEvent>,
    _discovery: DiscoveryHandle,
}

impl BeamApp {
    pub fn new(cx: &mut Context<Self>, boot: Boot) -> Self {
        let mut ui_rx = boot.ui_rx;
        let transfer_port = boot.device.transfer_port;
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            while let Some(event) = ui_rx.recv().await {
                if this
                    .update(cx, |this, cx| this.on_ui_event(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let name_input = cx.new(|cx| TextInput::new("输入新昵称，回车生效", cx));
        let glyph_input = cx.new(|cx| TextInput::new("头像字符（1-2 个字）", cx));
        let chat_input = cx.new(|cx| TextInput::new("输入消息，回车发送给所有人", cx));

        // 旧版本是"一人一个文件"的单聊，这里自动并入群聊
        let chat_dir = boot.profile.chat_dir.clone();
        let migrated = chat::migrate_per_peer(&chat_dir);
        let chat_log = chat::load(&chat_dir);

        Self {
            device: boot.device,
            save_dir: boot.profile.save_dir.clone(),
            chat_dir,
            profile: boot.profile,
            peers: Vec::new(),
            selected: None,
            staged: Vec::new(),
            staged_roots: Vec::new(),
            staged_bytes: 0,
            staged_files: 0,
            staged_dirs: 0,
            staged_warnings: Vec::new(),
            scanning: 0,
            scan_token: 0,
            transfers: Vec::new(),
            incoming: None,
            toast: None,
            transfer_port,
            tab: Tab::Transfers,
            chat_log,
            settings_open: false,
            emoji_open: false,
            chat_scroll: gpui::ScrollHandle::new(),
            chat_scroll_drag: None,
            page_started: std::time::Instant::now(),
            last_message_at: std::time::Instant::now() - std::time::Duration::from_secs(5),
            clock: std::time::Instant::now(),
            chat_scroll_pending: true,
            name_input,
            glyph_input,
            chat_input,
            shared_device: boot.shared_device,
            assets_dir: boot.assets_dir,
            runtime: boot.runtime,
            events_tx: boot.events_tx,
            ui_tx: boot.ui_tx,
            _discovery: boot._discovery,
            migrated,
        }
    }

    /// 拿到实体之后接线输入框的回调（构造时还拿不到自己的 WeakEntity）。
    pub fn after_mount(&mut self, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        let name = self.profile.name.clone();
        self.name_input.update(cx, |input, cx| {
            input.set_text(name, cx);
            let weak = weak.clone();
            input.on_submit = Some(Box::new(move |text, _window, cx| {
                let text = text.to_string();
                let _ = weak.update(cx, |app, cx| app.apply_name(text, cx));
            }));
        });

        let weak = cx.weak_entity();
        let glyph = self.profile.avatar_glyph.clone();
        self.glyph_input.update(cx, |input, cx| {
            input.set_text(glyph, cx);
            input.on_submit = Some(Box::new(move |text, _window, cx| {
                let text = text.to_string();
                let _ = weak.update(cx, |app, cx| app.apply_glyph(text, cx));
            }));
        });

        crate::win::apply_rounded_corners("隔壁 · 局域网互传");
    // 动效帧驱动：只在有动画时高频刷新
    cx.spawn(async move |this: WeakEntity<BeamApp>, cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(16))
                .await;
            let alive = this.update(cx, |app, cx| {
                if app.tick_animation() {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
        let weak = cx.weak_entity();
        self.chat_input.update(cx, |input, _cx| {
            input.on_submit = Some(Box::new(move |text, _window, cx| {
                let text = text.to_string();
                let _ = weak.update(cx, |app, cx| app.send_chat_text(text, cx));
            }));
        });

        // Ctrl+V：剪贴板里是图片就直接发，否则按文本粘贴
        let weak = cx.weak_entity();
        self.chat_input.update(cx, |input, _cx| {
            input.on_paste = Some(Box::new(move |_window, cx| {
                weak.update(cx, |app, cx| app.paste_image_from_clipboard(cx))
                    .unwrap_or(false)
            }));
        });

        if self.migrated > 0 {
            let count = self.migrated;
            self.show_info(format!("已把 {count} 条单聊记录合并进群聊"));
        }
    }

    fn on_ui_event(&mut self, event: UiEvent, cx: &mut Context<Self>) {
        match event {
            UiEvent::Transfer(event) => self.on_transfer_event(event),
            UiEvent::Discovery(event) => self.on_discovery_event(event),
            UiEvent::Picked(paths) => self.add_paths(paths),
            UiEvent::Scanned { token, outcome } => self.apply_scan(token, *outcome),
            UiEvent::SaveDirPicked(dir) => {
                self.profile.set_save_dir(dir.clone());
                let _ = self.profile.save();
                self.save_dir = dir.clone();
                if let Some(incoming) = self.incoming.as_mut() {
                    incoming.destination = dir;
                }
            }
            UiEvent::ChatDirPicked(dir) => {
                self.profile.set_chat_dir(dir.clone());
                let _ = self.profile.save();
                self.chat_dir = dir.clone();
                if let Ok(mut assets) = self.assets_dir.write() {
                    *assets = dir.clone();
                }
                self.chat_log = chat::load(&self.chat_dir);
                self.show_info(format!("聊天记录已改到 {}", dir.display()));
            }
            UiEvent::ImagePicked { name, bytes } => {
                let caption = self.chat_input.read(cx).text().trim().to_string();
                self.send_image_with_caption(name, bytes, caption, cx);
                // 按钮路径不在输入框自己的回调里，这里清理是安全的
                self.chat_input.update(cx, |input, cx| input.clear(cx));
            }
            UiEvent::Notice(message) => self.show_error(message),
        }
        cx.notify();
    }

    fn on_discovery_event(&mut self, event: DiscoveryEvent) {
        match event {
            DiscoveryEvent::Appeared(peer) => {
                if self.peers.iter().all(|p| p.device.id != peer.device.id) {
                    self.peers.push(peer);
                    self.sort_peers();
                }
            }
            DiscoveryEvent::Refreshed(peer) => {
                if let Some(existing) = self
                    .peers
                    .iter_mut()
                    .find(|p| p.device.id == peer.device.id)
                {
                    *existing = peer;
                } else {
                    self.peers.push(peer);
                    self.sort_peers();
                }
            }
            DiscoveryEvent::Vanished(_id) => {
                // 不删：保留为灰色联系人，聊天记录仍然可以打开；
                // 是否在线由 last_seen 判断（见 is_online）。
            }
            DiscoveryEvent::Error(message) => {
                self.show_error(message);
            }
        }
    }

    /// 心跳 5 秒没刷新就算离线（发现服务也是这个阈值）。
    pub fn is_online(peer: &Peer) -> bool {
        peer.last_seen.elapsed() < std::time::Duration::from_secs(6)
    }

    fn sort_peers(&mut self) {
        self.peers.sort_by(|a, b| a.device.name.cmp(&b.device.name));
        if self.selected.is_none() {
            self.selected = self.peers.first().map(|p| p.device.id);
        }
    }

    fn on_transfer_event(&mut self, event: TransferEvent) {
        match event {
            TransferEvent::IncomingOffer {
                id: _,
                peer_name,
                peer_addr,
                items,
                total_bytes,
                reply,
            } => {
                // 同时只处理一个弹窗；多余的直接拒绝
                if self.incoming.is_some() {
                    let _ = reply.send(OfferDecision::decline("正在处理另一个传输请求"));
                    return;
                }
                // 调试用：设置 PEERBEAM_AUTO_ACCEPT=1 时跳过确认弹窗（仅 debug 构建）
                if cfg!(debug_assertions) && std::env::var("PEERBEAM_AUTO_ACCEPT").is_ok() {
                    let _ = reply.send(OfferDecision::accept(self.save_dir.clone()));
                    self.show_info("调试模式：已自动接收");
                    return;
                }
                self.incoming = Some(Incoming {
                    peer_name,
                    peer_addr: peer_addr.to_string(),
                    items,
                    total_bytes,
                    reply: Some(reply),
                    destination: self.save_dir.clone(),
                });
            }
            TransferEvent::Accepted { id } => {
                if let Some(row) = self.row_mut(id) {
                    row.state = RowState::Active;
                }
            }
            TransferEvent::Declined { id, reason } => {
                if let Some(row) = self.row_mut(id) {
                    row.state = RowState::Declined;
                    row.message = Some(reason);
                }
            }
            TransferEvent::Started {
                id,
                direction,
                peer,
                total_bytes,
                files,
            } => {
                if let Some(row) = self
                    .transfers
                    .iter_mut()
                    .find(|row| row.id == id && row.direction == direction)
                {
                    row.state = RowState::Active;
                    row.total_bytes = total_bytes;
                    row.files_total = files;
                    if row.title.is_empty() {
                        row.title = format!("{files} 个文件");
                    }
                    if row.samples.is_empty() {
                        row.samples.push((0.0, 0.0));
                    }
                } else {
                    let mut row = TransferRow::new(
                        id,
                        direction,
                        peer,
                        format!("{files} 个文件"),
                        total_bytes,
                        files,
                    );
                    row.state = RowState::Active;
                    self.transfers.insert(0, row);
                }
            }
            TransferEvent::FileStarted {
                id,
                direction,
                index: _,
                path,
                size: _,
            } => {
                if let Some(row) = self.find_row(id, direction) {
                    row.current = path;
                    row.state = RowState::Active;
                }
            }
            TransferEvent::Progress {
                id,
                direction,
                transferred,
                total_bytes,
            } => {
                if let Some(row) = self.find_row(id, direction) {
                    row.done_bytes = transferred;
                    row.total_bytes = total_bytes;
                    row.sample_speed();
                    // 曲线只在真正传输中采样，已完成的行不再追加
                    if matches!(row.state, RowState::Active) {
                        let t = row.started_at.elapsed().as_secs_f64();
                        row.samples.push((t, row.speed));
                        if row.samples.len() > 600 {
                            row.samples.remove(0);
                        }
                    }
                }
            }
            TransferEvent::FileFinished {
                id,
                direction,
                index: _,
                path,
                ok,
                message,
            } => {
                if let Some(row) = self.find_row(id, direction) {
                    if ok {
                        row.files_done += 1;
                    } else {
                        row.state = RowState::Failed;
                        row.message = message;
                    }
                    if row.current == path {
                        row.current.clear();
                    }
                }
            }
            TransferEvent::Finished {
                id,
                direction,
                ok,
                message,
            } => {
                let peer = self
                    .find_row(id, direction)
                    .map(|row| row.peer.clone())
                    .unwrap_or_default();
                if let Some(row) = self.find_row(id, direction) {
                    row.speed = 0.0;
                    if ok {
                        row.state = RowState::Done;
                        row.done_bytes = row.total_bytes;
                        row.files_done = row.files_total;
                        // 太快的传输采样点不够，补一个终点，曲线至少是一条直线
                        if row.samples.len() < 2 {
                            let elapsed = row.started_at.elapsed().as_secs_f64().max(0.001);
                            row.samples
                                .push((elapsed, row.total_bytes as f64 / elapsed));
                        }
                    } else {
                        row.state = RowState::Failed;
                        row.message = message.clone();
                    }
                }
                if ok {
                    self.show_success(match direction {
                        Direction::Outgoing => format!("已发送给 {peer}"),
                        Direction::Incoming => format!("已接收来自 {peer} 的文件"),
                    });
                } else if let Some(message) = message {
                    self.show_error(message);
                }
            }
            TransferEvent::Failed {
                id,
                direction,
                message,
            } => {
                if let Some(row) = self.find_row(id, direction) {
                    row.state = RowState::Failed;
                    row.message = Some(message.clone());
                    row.speed = 0.0;
                } else {
                    self.transfers.insert(
                        0,
                        TransferRow {
                            id,
                            direction,
                            peer: String::new(),
                            title: "传输失败".into(),
                            total_bytes: 0,
                            done_bytes: 0,
                            files_total: 0,
                            files_done: 0,
                            state: RowState::Failed,
                            current: String::new(),
                            speed: 0.0,
                            message: Some(message.clone()),
                            samples: Vec::new(),
                            started_at: Instant::now(),
            shown: 0.0,
                            last_sample: Instant::now(),
                            last_bytes: 0,
                        },
                    );
                }
                self.show_error(message);
            }
            TransferEvent::Notice(message) => {
                self.show_error(message);
            }
            TransferEvent::ChatReceived {
                peer_id,
                peer_name,
                text,
                at_ms,
                avatar_color,
                avatar_glyph,
                image,
            } => {
                let image_name = image.and_then(|(name, bytes)| {
                    chat::save_image(&self.chat_dir, &name, &bytes).ok()
                });
                let message = ChatMessage {
                    at_ms,
                    from_me: false,
                    text: text.clone(),
                    peer_id,
                    peer_name: peer_name.clone(),
                    avatar_color: Some(avatar_color),
                    avatar_glyph: Some(avatar_glyph),
                    image: image_name,
                };
                self.append_chat(message);
                // 群聊里不再给陌生发送者建"联系人"行：
                // 否则每个临时 ID 都会多出一行，列表很快就爆了。
                let viewing = self.tab == Tab::Chat;
                if !viewing {
                    let preview = if text.trim().is_empty() {
                        "发来一张图片".to_string()
                    } else {
                        text.clone()
                    };
                    self.show_info(format!("{peer_name}: {preview}"));
                }
            }
        }
    }

    fn row_mut(&mut self, id: Uuid) -> Option<&mut TransferRow> {
        self.transfers.iter_mut().find(|row| row.id == id)
    }

    fn find_row(&mut self, id: Uuid, direction: Direction) -> Option<&mut TransferRow> {
        self.transfers
            .iter_mut()
            .find(|row| row.id == id && row.direction == direction)
    }

    pub fn show_error(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast {
            text: message.into(),
            kind: ToastKind::Error,
        });
    }

    fn show_success(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast {
            text: message.into(),
            kind: ToastKind::Success,
        });
    }

    fn show_info(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast {
            text: message.into(),
            kind: ToastKind::Info,
        });
    }

    // ---- 用户操作 ----

    pub fn select_peer(&mut self, id: Uuid) {
        self.selected = Some(id);
    }

    // ---- 身份 / 设置 ----

    /// 把档案里的昵称、头像同步到网络身份，并让发现服务立刻广播新信息。
    fn refresh_identity(&mut self) {
        self.device = DeviceInfo::from_profile(&self.profile, self.transfer_port);
        if let Ok(mut shared) = self.shared_device.write() {
            *shared = self.device.clone();
        }
    }

    fn apply_name(&mut self, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.show_error("昵称不能为空");
            return;
        }
        if !self.profile.set_name(&name) {
            self.show_info("昵称没有变化");
            return;
        }
        self.refresh_identity();
        let _ = self.profile.save();
        // 注意：这里不能再动 name_input —— 现在就在它自己的回调里，重复借用会 panic
        self.show_info("昵称已更新，对方那边马上会变");
        cx.notify();
    }

    /// 设置面板里"保存"按钮：从输入框读昵称再提交（中文输入法下按回车不可靠）。
    pub fn save_name_from_input(&mut self, cx: &mut Context<Self>) {
        let text = self.name_input.read(cx).text().trim().to_string();
        if text.is_empty() {
            self.show_error("昵称不能为空");
            return;
        }
        self.apply_name(text, cx);
    }

    /// 设置面板里"保存"按钮：提交头像字符。
    pub fn save_glyph_from_input(&mut self, cx: &mut Context<Self>) {
        let text = self.glyph_input.read(cx).text().trim().to_string();
        if text.is_empty() {
            // 留空表示"跟随昵称首字"
            self.profile.avatar_glyph = util::avatar_glyph_for(&self.profile.name);
            self.refresh_identity();
            let _ = self.profile.save();
            self.show_info("头像字符已重置为昵称首字");
            cx.notify();
            return;
        }
        self.apply_glyph(text, cx);
        self.show_info("头像已更新");
    }

    fn apply_glyph(&mut self, glyph: String, cx: &mut Context<Self>) {
        let color = self.profile.avatar_color;
        self.profile.set_avatar(color, &glyph);
        if self.profile.avatar_glyph.is_empty() {
            self.profile.avatar_glyph = util::avatar_glyph_for(&self.profile.name);
        }
        self.refresh_identity();
        let _ = self.profile.save();
        cx.notify();
    }

    pub fn pick_avatar_color(&mut self, color: u32, cx: &mut Context<Self>) {
        self.profile.avatar_color = color;
        self.refresh_identity();
        let _ = self.profile.save();
        cx.notify();
    }

    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        if self.settings_open {
            let name = self.profile.name.clone();
            let glyph = self.profile.avatar_glyph.clone();
            self.name_input.update(cx, |input, cx| input.set_text(name, cx));
            self.glyph_input.update(cx, |input, cx| input.set_text(glyph, cx));
        }
        cx.notify();
    }

    pub fn pick_chat_dir(&mut self) {
        let current = self.chat_dir.clone();
        let tx = self.ui_tx.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("选择聊天记录存放目录")
                .set_directory(&current)
                .pick_folder()
            {
                let _ = tx.send(UiEvent::ChatDirPicked(path));
            }
        });
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.page_started = std::time::Instant::now();
        }
        self.tab = tab;
        if tab == Tab::Chat {
            self.chat_scroll_pending = true;
        }
        cx.notify();
    }

    /// 每帧推进动画；返回 true 表示这一帧确实有东西在动（需要重绘）。
    pub fn tick_animation(&mut self) -> bool {
        let now = std::time::Instant::now();
        let mut active = false;
        if now.duration_since(self.page_started) < std::time::Duration::from_millis(220) {
            active = true;
        }
        if now.duration_since(self.last_message_at) < std::time::Duration::from_millis(220) {
            active = true;
        }
        // 进度条：每帧 lerp 逼近目标（系数 0.18），并锁最小可见宽度
        for row in self.transfers.iter_mut() {
            let target = row.fraction();
            if (target - row.shown).abs() > 0.0005 {
                row.shown += (target - row.shown) * 0.18;
                active = true;
            } else {
                row.shown = target;
            }
        }
        let busy = self
            .transfers
            .iter()
            .any(|row| matches!(row.state, RowState::Active | RowState::Waiting));
        // 传文件页的网络线有空闲呼吸和传输跑点，只在这一页、且系统没关动画时持续刷新
        if self.tab == Tab::Transfers && !crate::win::reduce_motion() {
            active = true;
        }
        active || busy
    }

    /// 页面/新消息的淡入透明度（180ms，进入曲线）。
    pub fn fade_alpha(started: std::time::Instant) -> f32 {
        // 尊重系统"减少动态效果"：直接到终态
        if crate::win::reduce_motion() {
            return 1.0;
        }
        let t = (started.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0);
        // cubic-bezier(0.2, 0.8, 0.2, 1) 近似：t^0.6 起步快收尾慢
        t.powf(0.6)
    }

    /// 渲染时调用：如果有新消息，把列表贴到底部（滚动请求在下一帧布局时生效）。
    pub fn apply_pending_scroll(&mut self) {
        if self.chat_scroll_pending {
            self.chat_scroll.scroll_to_bottom();
            self.chat_scroll_pending = false;
        }
    }

    /// 滚动条几何：返回 (轨道高, 滑块高, 滑块顶偏移)，单位逻辑像素。
    /// 内容没有超出视口时返回 None（不显示滚动条）。
    pub fn chat_scrollbar_geometry(&self) -> Option<(f32, f32, f32)> {
        let viewport = self.chat_scroll.bounds().size.height / px(1.0);
        let max = self.chat_scroll.max_offset().height / px(1.0);
        if viewport <= 2.0 || max <= 1.0 {
            return None;
        }
        let track = (viewport - 8.0).max(1.0);
        let content = viewport + max;
        let thumb = (track * viewport / content).clamp(24.0, track);
        // 注意：GPUI 里向下滚时 offset 是负数（0 → -max），这里换成 0..max 的进度
        let offset = (-(self.chat_scroll.offset().y / px(1.0))).clamp(0.0, max);
        let travel = (track - thumb).max(1.0);
        let top = (offset / max) * travel;
        Some((track, thumb, top))
    }

    pub fn on_scrollbar_drag_start(
        &mut self,
        event: &gpui::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.chat_scroll_drag = Some((
            event.position.y / px(1.0),
            // 同样换成 0..max 的正向偏移
            -(self.chat_scroll.offset().y / px(1.0)),
        ));
        cx.notify();
    }

    pub fn on_scrollbar_drag_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some((start_y, start_offset)) = self.chat_scroll_drag else {
            return;
        };
        let Some((track, thumb, _)) = self.chat_scrollbar_geometry() else {
            return;
        };
        let max = self.chat_scroll.max_offset().height / px(1.0);
        let travel = (track - thumb).max(1.0);
        let delta = (event.position.y / px(1.0)) - start_y;
        let target = (start_offset + delta * (max / travel)).clamp(0.0, max);
        self.chat_scroll
            .set_offset(gpui::point(px(0.0), px(-target)));
        cx.notify();
    }

    pub fn on_scrollbar_drag_end(&mut self, cx: &mut Context<Self>) {
        if self.chat_scroll_drag.take().is_some() {
            cx.notify();
        }
    }

    pub fn toggle_emoji(&mut self, cx: &mut Context<Self>) {
        self.emoji_open = !self.emoji_open;
        cx.notify();
    }

    pub fn insert_emoji(&mut self, emoji: &str, cx: &mut Context<Self>) {
        self.chat_input
            .update(cx, |input, cx| input.insert_text(emoji, cx));
        cx.notify();
    }

    // ---- 群聊 ----

    /// 点"发送"按钮时用：从输入框取文本再走 send_chat_text。
    pub fn submit_chat(&mut self, cx: &mut Context<Self>) {
        let text = self.chat_input.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.send_chat_text(text, cx);
        // 按钮路径不在输入框自己的回调里，这里清理是安全的
        self.chat_input.update(cx, |input, cx| input.clear(cx));
    }

    pub fn chat_log(&self) -> &[ChatMessage] {
        &self.chat_log
    }

    /// 当前在线（会被广播到）的人数。
    pub fn online_count(&self) -> usize {
        self.peers
            .iter()
            .filter(|peer| Self::is_online(peer))
            .count()
    }

    fn append_chat(&mut self, message: ChatMessage) {
        let _ = chat::append(&self.chat_dir, &message);
        self.chat_log.push(message);
        self.last_message_at = std::time::Instant::now();
        self.chat_scroll_pending = true;
        // 界面上不可能无限渲染，保留最近 2000 条（磁盘上仍然全量）
        if self.chat_log.len() > 2000 {
            let drop_count = self.chat_log.len() - 2000;
            self.chat_log.drain(0..drop_count);
        }
    }

    /// 群聊发送：同一句话广播给所有在线设备（每人一条独立连接）。
    pub fn send_chat_text(&mut self, text: String, cx: &mut Context<Self>) {
        let targets: Vec<std::net::SocketAddr> = self
            .peers
            .iter()
            .filter(|peer| Self::is_online(peer))
            .map(|peer| peer.socket_addr())
            .collect();
        if targets.is_empty() {
            self.show_error("局域网里暂时没有其他在线设备");
            return;
        }
        let count = targets.len();
        let message = ChatMessage {
            at_ms: chat::now_ms(),
            from_me: true,
            text: text.clone(),
            peer_id: self.profile.device_id,
            peer_name: self.profile.name.clone(),
            avatar_color: Some(self.profile.avatar_color),
            avatar_glyph: Some(self.profile.avatar_glyph.clone()),
            image: None,
        };
        self.append_chat(message);

        let device = self.device.clone();
        let ui_tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let (ok, failed) = transfer::send_chat_many(targets, device, text, None).await;
            if failed > 0 {
                let _ = ui_tx.send(UiEvent::Notice(format!(
                    "已发送给 {ok}/{count} 人（{failed} 人未送达）"
                )));
            }
        });
        // 注意：这里不能清空 chat_input —— 回车路径下本函数就在它自己的回调里，
        // 重复借用会 panic；输入框在 submit 时已经自己清空了。
        cx.notify();
    }

    pub fn pick_image(&mut self) {
        let tx = self.ui_tx.clone();
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new()
                .set_title("选择要发送的图片")
                .add_filter("图片", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                .pick_file()
            else {
                return;
            };
            match prepare_image(&path) {
                Ok((name, bytes)) => {
                    let _ = tx.send(UiEvent::ImagePicked { name, bytes });
                }
                Err(err) => {
                    let _ = tx.send(UiEvent::Notice(format!("图片处理失败：{err}")));
                }
            }
        });
    }

    /// 发送一张图片（配文由调用方给，函数内不碰输入框）。
    fn send_image_with_caption(
        &mut self,
        name: String,
        bytes: Vec<u8>,
        caption: String,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<std::net::SocketAddr> = self
            .peers
            .iter()
            .filter(|peer| Self::is_online(peer))
            .map(|peer| peer.socket_addr())
            .collect();
        if targets.is_empty() {
            self.show_error("局域网里暂时没有其他在线设备");
            return;
        }
        let count = targets.len();
        let stored = chat::save_image(&self.chat_dir, &name, &bytes).ok();
        let message = ChatMessage {
            at_ms: chat::now_ms(),
            from_me: true,
            text: caption.clone(),
            peer_id: self.profile.device_id,
            peer_name: self.profile.name.clone(),
            avatar_color: Some(self.profile.avatar_color),
            avatar_glyph: Some(self.profile.avatar_glyph.clone()),
            image: stored,
        };
        self.append_chat(message);

        let device = self.device.clone();
        let ui_tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let (ok, failed) =
                transfer::send_chat_many(targets, device, caption, Some((name, bytes))).await;
            if failed > 0 {
                let _ = ui_tx.send(UiEvent::Notice(format!(
                    "图片已发送给 {ok}/{count} 人（{failed} 人未送达）"
                )));
            }
        });
        cx.notify();
    }

    /// Ctrl+V：剪贴板里是图片就直接发出去。返回 true 表示已消费这次粘贴。
    pub fn paste_image_from_clipboard(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let image = item.entries().iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::Image(image) => Some(image.clone()),
            _ => None,
        });
        let Some(image) = image else {
            // 剪贴板里是"资源管理器复制的文件"时，拿到的是路径文本：
            // 路径指向本地图片文件，就按图片发出去。
            if let Some(text) = item.text() {
                let candidate = text.lines().next().unwrap_or("").trim().trim_matches('"');
                let path = std::path::Path::new(candidate);
                let ext = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let is_image = matches!(
                    ext.as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff"
                );
                if is_image && path.is_file() {
                    match prepare_image(path) {
                        Ok((name, bytes)) => {
                            self.send_image_with_caption(name, bytes, String::new(), cx);
                        }
                        Err(err) => self.show_error(format!("粘贴的图片处理失败：{err}")),
                    }
                    return true;
                }
            }
            return false;
        };
        match prepare_image_bytes(&image.bytes) {
            Ok((name, bytes)) => {
                self.send_image_with_caption(name, bytes, String::new(), cx);
                true
            }
            Err(err) => {
                self.show_error(format!("粘贴的图片处理失败：{err}"));
                true
            }
        }
    }

    pub fn dismiss_toast(&mut self) {
        self.toast = None;
    }

    pub fn pick_files(&mut self) {
        let tx = self.ui_tx.clone();
        std::thread::spawn(move || {
            if let Some(paths) = rfd::FileDialog::new()
                .set_title("选择要发送的文件")
                .pick_files()
            {
                if !paths.is_empty() {
                    let _ = tx.send(UiEvent::Picked(paths));
                }
            }
        });
    }

    pub fn pick_folder(&mut self) {
        let tx = self.ui_tx.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("选择要发送的文件夹")
                .pick_folder()
            {
                let _ = tx.send(UiEvent::Picked(vec![path]));
            }
        });
    }

    pub fn pick_save_dir(&mut self) {
        let tx = self.ui_tx.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("选择接收目录")
                .pick_folder()
            {
                let _ = tx.send(UiEvent::SaveDirPicked(path));
            }
        });
    }

    /// 把新挑选的路径加入待发列表，并重新扫描全部根路径（保证命名去重正确）。
    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        let mut changed = false;
        for path in paths {
            if !self.staged_roots.contains(&path) {
                self.staged_roots.push(path);
                changed = true;
            }
        }
        if changed {
            self.start_scan();
        }
    }

    /// 从待发送里拿掉一项（文件或文件夹），再按剩下的重新统计。
    pub fn remove_staged_root(&mut self, path: PathBuf) {
        let before = self.staged_roots.len();
        self.staged_roots.retain(|item| item != &path);
        if self.staged_roots.len() == before {
            return;
        }
        if self.staged_roots.is_empty() {
            self.clear_staged();
            return;
        }
        self.start_scan();
    }

    fn start_scan(&mut self) {
        if self.staged_roots.is_empty() {
            self.clear_staged();
            return;
        }
        self.scan_token = self.scan_token.wrapping_add(1);
        let token = self.scan_token;
        let roots = self.staged_roots.clone();
        self.scanning = self.scanning.saturating_add(1);
        let tx = self.ui_tx.clone();
        std::thread::spawn(move || {
            let outcome = scan_paths(&roots);
            let _ = tx.send(UiEvent::Scanned {
                token,
                outcome: Box::new(outcome),
            });
        });
    }

    fn apply_scan(&mut self, token: u64, outcome: ScanOutcome) {
        self.scanning = self.scanning.saturating_sub(1);
        if token != self.scan_token {
            return;
        }
        self.staged = outcome.items;
        self.staged_bytes = outcome.total_bytes;
        self.staged_files = outcome.total_files;
        self.staged_dirs = self.staged.iter().filter(|item| item.meta.is_dir).count() as u32;
        self.staged_warnings = outcome.warnings;
        if !self.staged_warnings.is_empty() {
            let first = self.staged_warnings[0].clone();
            let extra = self.staged_warnings.len().saturating_sub(1);
            if extra > 0 {
                self.show_error(format!("{first}（另有 {extra} 项被跳过）"));
            } else {
                self.show_error(first);
            }
        }
    }

    pub fn clear_staged(&mut self) {
        // 只作废进行中的扫描，不把计数清零。旧结果回来时自己减一，
        // 这样不会把「清空之后又立刻选了新文件」的那次扫描减没。
        self.scan_token = self.scan_token.wrapping_add(1);
        self.staged.clear();
        self.staged_roots.clear();
        self.staged_bytes = 0;
        self.staged_files = 0;
        self.staged_dirs = 0;
        self.staged_warnings.clear();
    }

    pub fn start_send(&mut self) {
        let Some(peer_id) = self.selected else {
            self.show_error("先在左侧选择一台设备");
            return;
        };
        let Some(peer) = self.peers.iter().find(|p| p.device.id == peer_id).cloned() else {
            self.show_error("对方已离线，刷新后重试");
            return;
        };
        if !Self::is_online(&peer) {
            self.show_error("对方不在线，发不了文件");
            return;
        }
        if self.staged.is_empty() {
            self.show_error("还没有选择要发送的内容");
            return;
        }
        let items = self.staged.clone();
        let files = self.staged_files;
        let bytes = self.staged_bytes;
        let title = if files == 1 {
            items
                .iter()
                .find(|item| !item.meta.is_dir)
                .map(|item| util::short_name(&item.meta.path))
                .unwrap_or_else(|| "1 个文件".into())
        } else {
            format!("{files} 个文件")
        };
        let id = Uuid::new_v4();
        let row = TransferRow::new(
            id,
            Direction::Outgoing,
            peer.device.name.clone(),
            title,
            bytes,
            files,
        );
        self.transfers.insert(0, row);

        let device = self.device.clone();
        let events = Events::new(self.events_tx.clone());
        let addr = peer.socket_addr();
        self.runtime.spawn(async move {
            transfer::send_to(id, addr, device, items, events).await;
        });

        self.clear_staged();
    }

    pub fn accept_incoming(&mut self) {
        let Some(mut incoming) = self.incoming.take() else {
            return;
        };
        let destination = incoming.destination.clone();
        if let Some(reply) = incoming.reply.take() {
            let _ = reply.send(OfferDecision::accept(destination.clone()));
            self.show_info(format!("已接受，保存到 {}", destination.display()));
        }
    }

    pub fn decline_incoming(&mut self) {
        let Some(mut incoming) = self.incoming.take() else {
            return;
        };
        if let Some(reply) = incoming.reply.take() {
            let _ = reply.send(OfferDecision::decline("对方拒绝接收"));
        }
    }

    pub fn selected_peer_name(&self) -> Option<String> {
        self.selected
            .and_then(|id| self.peers.iter().find(|p| p.device.id == id))
            .map(|peer| peer.device.name.clone())
    }
}

/// 把用户选的图片压成适合聊天的尺寸：最长边 1400px、JPEG 质量 85。
fn prepare_image(path: &std::path::Path) -> anyhow::Result<(String, Vec<u8>)> {
    let bytes = std::fs::read(path).map_err(|err| anyhow::anyhow!("读取图片失败: {err}"))?;
    prepare_image_bytes(&bytes)
}

/// 同上，输入是图片的原始字节（选文件、粘贴剪贴板都走这里）。
fn prepare_image_bytes(input: &[u8]) -> anyhow::Result<(String, Vec<u8>)> {
    use anyhow::Context as _;
    let image = image::load_from_memory(input).context("无法识别图片格式")?;
    let (width, height) = (image.width(), image.height());
    let image = if width > 1400 || height > 1400 {
        image.thumbnail(1400, 1400)
    } else {
        image
    };
    let rgb = image.to_rgb8();
    let mut out: Vec<u8> = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
    encoder
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .context("图片编码失败")?;
    const MAX: usize = 6 * 1024 * 1024;
    if out.len() > MAX {
        anyhow::bail!(
            "图片压缩后仍有 {} MB，超过 6MB 上限",
            out.len() / 1024 / 1024
        );
    }
    Ok(("photo.jpg".to_string(), out))
}
