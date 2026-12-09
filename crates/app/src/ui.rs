//! 暖纸色工作台：左侧导航 + 会话列表 + 右侧聊天 / 传文件。
//! 全部是 GPUI 原生控件，不嵌网页。

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, ExternalPaths, FontWeight, IntoElement, MouseButton, ObjectFit, PathBuilder,
    Render, SharedString, Window, canvas, div, img, point, prelude::*, px, rgb,
};

use peerbeam_core::chat::{self, ChatMessage};
use peerbeam_core::protocol::ItemMeta;
use peerbeam_core::profile;
use peerbeam_core::util;

use crate::app::{BeamApp, RowState, Tab, ToastKind, TransferRow};
use crate::theme;

const FONT: &str = "Microsoft YaHei UI";

impl BeamApp {
    fn panel(&self) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(theme::glass(0x8c))
            .border_1()
            .border_color(theme::glass(0x66))
            .shadow_sm()
    }

    // ---------- 通用按钮 ----------

    /// 胶囊按钮。`raised` 为真时加一层轻阴影，用于「发送 / 接收」这种主操作。
    fn button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        bg: u32,
        hover: u32,
        fg: u32,
        border: u32,
        raised: bool,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let label: SharedString = label.into();
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .h(px(34.0))
            .px(px(16.0))
            .rounded_full()
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .text_color(rgb(fg))
            .text_size(px(13.0))
            .font_weight(FontWeight(560.0))
            .when(raised, |element| element.shadow_sm())
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(hover)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _event, _window, cx| on_click(this, cx)),
            )
            .child(label)
            .into_any_element()
    }

    fn ghost_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        self.button(
            id,
            label,
            theme::PANEL,
            theme::CARD_HOVER,
            theme::TEXT,
            theme::BORDER,
            false,
            cx,
            on_click,
        )
    }

    fn primary_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        self.button(
            id,
            label,
            theme::INK,
            theme::INK_HOVER,
            0xffffff,
            theme::INK,
            true,
            cx,
            on_click,
        )
    }

    fn danger_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        self.button(
            id,
            label,
            theme::RED_SOFT,
            0xf4ddd8,
            theme::RED,
            theme::RED_SOFT,
            false,
            cx,
            on_click,
        )
    }

    fn quiet_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        self.button(
            id,
            label,
            theme::TRACK,
            theme::TRACK,
            theme::FAINT,
            theme::TRACK,
            false,
            cx,
            on_click,
        )
    }

    // ---------- 左栏 ----------

    fn render_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.tab;
        let online = self.online_count();
        let status = if online == 0 {
            "本机 · 等待发现".to_string()
        } else {
            format!("本机 · {online} 人在线")
        };
        div()
            .flex()
            .flex_col()
            .w(px(196.0))
            .h_full()
            .px_3()
            .py_4()
            .gap_1()
            .bg(rgb(theme::RAIL))
            .child(
                div()
                    .id("rail-avatar")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pb_3()
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _event, _window, cx| this.toggle_settings(cx)),
                    )
                    .child(avatar_circle(
                        self.profile.avatar_color,
                        &self.profile.avatar_glyph,
                        36.0,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight(600.0))
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child(self.profile.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child("局域网"),
                            ),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .pt_1()
                    .pb_2()
                    .text_xs()
                    .text_color(rgb(theme::FAINT))
                    .child("工作区"),
            )
            .child(rail_icon(
                "rail-transfer",
                "\u{E724}",
                "传文件",
                tab == Tab::Transfers,
                cx.listener(|this, _event, _window, cx| this.set_tab(Tab::Transfers, cx)),
            ))
            .child(rail_icon(
                "rail-chat",
                "\u{E8BD}",
                "聊天",
                tab == Tab::Chat,
                cx.listener(|this, _event, _window, cx| this.set_tab(Tab::Chat, cx)),
            ))
            .child(div().flex_1())
            .child(rail_icon(
                "rail-settings",
                "\u{E713}",
                "设置",
                self.settings_open,
                cx.listener(|this, _event, _window, cx| this.toggle_settings(cx)),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pt_3()
                    .child(theme::dot(theme::GREEN, 7.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(status),
                    ),
            )
            .into_any_element()
    }

    // ---------- 会话列表 ----------

    fn render_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.tab;
        // 传文件页的设备已经以卡片形式排在上方，左侧再列一遍是重复信息
        if tab == Tab::Transfers {
            return div().w(px(0.0)).h_full().into_any_element();
        }
        let rows: Vec<AnyElement> = match tab {
            Tab::Chat => self.chat_list_rows(cx),
            Tab::Transfers => self.device_list_rows(cx),
        };
        let title = match tab {
            Tab::Chat => "聊天",
            Tab::Transfers => "传输",
        };
        div()
            .flex()
            .flex_col()
            .w(px(268.0))
            .h_full()
            .bg(rgb(theme::BG))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(56.0))
                    .px_4()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight(600.0))
                            .text_color(rgb(theme::TEXT))
                            .child(title),
                    ),
            )
            .child(
                div()
                    .id("list-scroll")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .min_h(px(0.0))
                    .px_2()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }

    fn chat_list_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let online = self.online_count();
        let last = self.chat_log().last().cloned();
        let preview = last
            .as_ref()
            .map(|message| {
                let who = if message.from_me {
                    "我".to_string()
                } else {
                    message.peer_name.clone()
                };
                let body = if message.text.trim().is_empty() {
                    "［图片］".to_string()
                } else {
                    util::short_name(&message.text)
                };
                format!("{who}: {body}")
            })
            .unwrap_or_else(|| "还没有消息".to_string());

        let mut rows = vec![conversation_row(
            "conv-group",
            "群".to_string(),
            theme::ACCENT,
            "局域网群聊".to_string(),
            preview,
            format!("{online} 人"),
            true,
            cx.listener(|this, _event, _window, cx| this.set_tab(Tab::Chat, cx)),
        )];

        if !self.peers.is_empty() {
            rows.push(section_label("在线成员"));
            for peer in &self.peers {
                let online_peer = BeamApp::is_online(peer);
                rows.push(member_row(peer, online_peer));
            }
        }
        rows
    }

    fn device_list_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.peers.is_empty() {
            return vec![div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child("还没有发现设备"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::FAINT))
                        .child("让对方也打开「隔壁」，并处于同一局域网"),
                )
                .into_any_element()];
        }

        // 选中的排最前，其余按名字
        let selected = self.selected;
        let mut peers = self.peers.clone();
        peers.sort_by_key(|peer| (selected != Some(peer.device.id), peer.device.name.clone()));

        peers
            .iter()
            .map(|peer| {
                let id = peer.device.id;
                let online = BeamApp::is_online(peer);
                let addr = if online {
                    format!("{}:{}", peer.addr, peer.device.transfer_port)
                } else {
                    "离线".to_string()
                };
                conversation_row(
                    Box::leak(format!("dev-{id}").into_boxed_str()),
                    peer.device.avatar_glyph.clone(),
                    peer.device.avatar_color,
                    peer.device.name.clone(),
                    addr,
                    String::new(),
                    selected == Some(id),
                    cx.listener(move |this, _event, _window, cx| {
                        this.select_peer(id);
                        cx.notify();
                    }),
                )
            })
            .collect()
    }

    // ---------- 主区域 ----------

    fn render_main(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.tab {
            Tab::Chat => self.render_chat(cx),
            Tab::Transfers => self.render_transfer_desk(cx),
        }
    }

    fn render_transfer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let name = self
            .selected_peer_name()
            .unwrap_or_else(|| "未选择设备".to_string());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(56.0))
                    .px_5()
                    .border_b_1()
                    .border_color(rgb(theme::BORDER))
                    .bg(rgb(theme::PANEL))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight(600.0))
                            .text_color(rgb(theme::TEXT))
                            .child(format!("发送到 {name}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .p_4()
                    .gap_3()
                    .child(self.render_compose(cx))
                    .child(self.render_transfers(cx)),
            )
            .into_any_element()
    }

    /// 传文件工作台：上面选人，中间看速度和两端设备，下面是待发送清单。
    fn render_transfer_desk(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let my_name = self.device.name.clone();
        let my_glyph = self.profile.avatar_glyph.clone();
        let my_color = self.profile.avatar_color;
        let port = self.device.transfer_port;
        let selected_id = self.selected;
        let selected_peer = self
            .peers
            .iter()
            .find(|peer| Some(peer.device.id) == selected_id)
            .cloned();
        let target_name = selected_peer
            .as_ref()
            .map(|peer| peer.device.name.clone())
            .unwrap_or_else(|| "未选择".to_string());
        let target_online = selected_peer.as_ref().map(BeamApp::is_online).unwrap_or(false);
        let target_avatar = selected_peer
            .as_ref()
            .map(|peer| (peer.device.avatar_color, peer.device.avatar_glyph.clone()));

        let lives: Vec<LiveTransfer> = self.transfers.iter().map(LiveTransfer::from_row).collect();
        let active_count = lives
            .iter()
            .filter(|row| matches!(row.state, RowState::Active | RowState::Waiting))
            .count();
        let focus = lives
            .iter()
            .find(|row| matches!(row.state, RowState::Active | RowState::Waiting))
            .cloned()
            .or_else(|| {
                if self.staged.is_empty() {
                    lives.first().cloned()
                } else {
                    None
                }
            });

        let staged_files = self.staged_files;
        let staged_dirs = self.staged_dirs;
        let staged_bytes = self.staged_bytes;
        let scanning = self.scanning > 0;
        let roots = self.staged_roots.clone();
        let has_roots = !roots.is_empty();
        let can_send = !self.staged.is_empty() && target_online;

        let mut cards: Vec<AnyElement> = Vec::new();
        for peer in &self.peers {
            let id = peer.device.id;
            let active = selected_id == Some(id);
            let online = BeamApp::is_online(peer);
            cards.push(
                div()
                    .id(SharedString::from(format!("desk-{id}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .w(px(188.0))
                    .h(px(72.0))
                    .px_3()
                    .rounded_xl()
                    .bg(rgb(if active { theme::ACCENT_SOFT } else { theme::PANEL }))
                    .border_1()
                    .border_color(rgb(if active { theme::ACCENT } else { theme::BORDER }))
                    .when(active, |element| element.shadow_sm())
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            this.select_peer(id);
                            cx.notify();
                        }),
                    )
                    .child(avatar_circle(
                        peer.device.avatar_color,
                        &peer.device.avatar_glyph,
                        36.0,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight(560.0))
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child(peer.device.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .truncate()
                                    .child(if online {
                                        peer.addr.to_string()
                                    } else {
                                        "离线".to_string()
                                    }),
                            ),
                    )
                    .child(theme::dot(if online { theme::GREEN } else { theme::FAINT }, 7.0))
                    .into_any_element(),
            );
        }

        let queue: Vec<AnyElement> = lives.iter().map(queue_card).collect();

        let mut root_rows: Vec<AnyElement> = Vec::new();
        for (index, path) in roots.iter().enumerate() {
            let remove_path = path.clone();
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let kind = if path.is_dir() { "文件夹" } else { "文件" };
            let icon = if path.is_dir() { "\u{E8B7}" } else { "\u{E8A5}" };
            root_rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(theme::STAGE))
                    .child(
                        div()
                            .font_family(theme::ICON)
                            .text_size(px(14.0))
                            .text_color(rgb(theme::MUTED))
                            .child(icon),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_sm()
                            .text_color(rgb(theme::TEXT))
                            .truncate()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(kind),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("root-x-{index}")))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(22.0))
                            .rounded_full()
                            .text_sm()
                            .text_color(rgb(theme::MUTED))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme::RED_SOFT)).text_color(rgb(theme::RED)))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    this.remove_staged_root(remove_path.clone());
                                    cx.notify();
                                }),
                            )
                            .child("×"),
                    )
                    .into_any_element(),
            );
        }

        let summary = if !has_roots {
            "还没有选择文件".to_string()
        } else if scanning {
            "正在统计文件…".to_string()
        } else {
            format!(
                "{staged_files} 个文件{} · {}",
                if staged_dirs > 0 {
                    format!(" · {staged_dirs} 个文件夹")
                } else {
                    String::new()
                },
                util::human_size(staged_bytes)
            )
        };

        let hero = hero_view(
            focus.as_ref(),
            &my_name,
            &my_glyph,
            my_color,
            &target_name,
            target_avatar.as_ref(),
            target_online,
            selected_id.is_some(),
            scanning,
            has_roots,
            staged_files,
            staged_dirs,
            staged_bytes,
        );

        let send = if can_send {
            self.primary_button("send", "发送", cx, |this, cx| {
                this.start_send();
                cx.notify();
            })
        } else {
            self.quiet_button("send", "发送", cx, |this, cx| {
                this.start_send();
                cx.notify();
            })
        };

        let staged_card = div()
            .id("transfer-drop")
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::PANEL))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .shadow_sm()
            .can_drop(|_value, _window, _cx| true)
            .on_drop::<ExternalPaths>(move |paths, _window, cx| {
                let paths: Vec<PathBuf> = paths.paths().to_vec();
                if paths.is_empty() {
                    return;
                }
                entity.update(cx, |this, cx| {
                    this.add_paths(paths);
                    cx.notify();
                });
            })
            .drag_over::<ExternalPaths>(|style, _paths, _window, _cx| {
                style
                    .bg(rgb(theme::ACCENT_SOFT))
                    .border_color(rgb(theme::ACCENT))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight(600.0))
                            .text_color(rgb(theme::TEXT))
                            .child("待发送"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(summary),
                    ),
            )
            .when(!has_roots, |element| {
                element.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .h(px(112.0))
                        .w_full()
                        .rounded_lg()
                        .border_1()
                        .border_dashed()
                        .border_color(rgb(theme::BORDER))
                        .bg(rgb(theme::STAGE))
                        .child(
                            div()
                                .font_family(theme::ICON)
                                .text_size(px(22.0))
                                .text_color(rgb(theme::FAINT))
                                .child("\u{E8A5}"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::TEXT))
                                .child("把文件或文件夹拖到这里"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child("松开就会加进待发送，也可以点下面的按钮"),
                        ),
                )
            })
            .when(has_roots, |element| {
                element
                    .child(
                        div()
                            .id("staged-list")
                            .flex()
                            .flex_col()
                            .gap_1()
                            .max_h(px(180.0))
                            .overflow_y_scroll()
                            .children(root_rows),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child("继续拖进来可以追加，点 × 可以拿掉"),
                    )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(self.ghost_button("pick-files", "选择文件", cx, |this, _cx| {
                        this.pick_files()
                    }))
                    .child(self.ghost_button("pick-folder", "选择文件夹", cx, |this, _cx| {
                        this.pick_folder()
                    }))
                    .when(has_roots, |element| {
                        element.child(self.ghost_button("clear", "清空", cx, |this, cx| {
                            this.clear_staged();
                            cx.notify();
                        }))
                    })
                    .child(div().flex_1())
                    .child(send),
            );

        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .p_5()
            .gap_4()
            .child(
                div()
                    .id("transfer-main")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .gap_4()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(26.0))
                                            .font_weight(FontWeight(640.0))
                                            .text_color(rgb(theme::TEXT))
                                            .child("传文件"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child("点对点，只发给你选中的那一台"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("本机 {my_name} · 端口 {port}")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child("选择对方"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_3()
                            .when(cards.is_empty(), |element| {
                                element.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .w_full()
                                        .px_4()
                                        .py_4()
                                        .rounded_xl()
                                        .bg(rgb(theme::PANEL))
                                        .border_1()
                                        .border_color(rgb(theme::BORDER))
                                        .child(avatar_circle(theme::TRACK, "?", 36.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .text_color(rgb(theme::TEXT))
                                                        .child("还没有发现其他设备"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(theme::MUTED))
                                                        .child("让对方也打开「隔壁」，并连着同一个 Wi-Fi 或交换机"),
                                                ),
                                        ),
                                )
                            })
                            .children(cards),
                    )
                    .child(hero_card(
                        &hero,
                        if crate::win::reduce_motion() {
                            0.0
                        } else {
                            self.clock.elapsed().as_secs_f32()
                        },
                    ))
                    .child(staged_card),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(320.0))
                    .h_full()
                    .p_4()
                    .gap_3()
                    .rounded_xl()
                    .bg(rgb(theme::PANEL))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .shadow_sm()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight(600.0))
                                    .text_color(rgb(theme::TEXT))
                                    .child("传输记录"),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(rgb(if active_count > 0 {
                                        theme::ACCENT_SOFT
                                    } else {
                                        theme::STAGE
                                    }))
                                    .text_xs()
                                    .text_color(rgb(if active_count > 0 {
                                        theme::ACCENT
                                    } else {
                                        theme::MUTED
                                    }))
                                    .child(if active_count > 0 {
                                        format!("{active_count} 进行中")
                                    } else if lives.is_empty() {
                                        "暂无".to_string()
                                    } else {
                                        format!("{} 条", lives.len())
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("queue-scroll")
                            .flex()
                            .flex_col()
                            .gap_2()
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .when(queue.is_empty(), |element| {
                                element.child(
                                    div()
                                        .px_1()
                                        .py_4()
                                        .text_xs()
                                        .text_color(rgb(theme::FAINT))
                                        .child("发送或接收之后，进度会列在这里。进行中的是蓝色，完成的是绿色。"),
                                )
                            })
                            .children(queue),
                    ),
            )
            .into_any_element()
    }

    #[allow(dead_code)]
    fn render_transfer_v2(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected;
        let peers = self.peers.clone();
        let online = self.online_count();

        // 设备卡片
        let mut cards: Vec<AnyElement> = Vec::new();
        for (i, peer) in peers.iter().enumerate() {
            let id = peer.device.id;
            let active = selected == Some(id);
            let tone = [0xe9e4f7u32, 0xdcecfa, 0xf6ecdd][i % 3];
            cards.push(
                div()
                    .id(SharedString::from(format!("dc-{id}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .w(px(158.0))
                    .h(px(72.0))
                    .px_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(if active { theme::ACCENT } else { theme::BORDER }))
                    .bg(rgb(if active { 0xfdf1ea } else { theme::PANEL }))
                    .shadow_sm()
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            this.select_peer(id);
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .size(px(40.0))
                            .rounded_lg()
                            .bg(rgb(tone))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme::ICON)
                            .text_size(px(20.0))
                            .text_color(rgb(theme::MUTED))
                            .child("\u{E7F8}"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child(peer.device.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("{}", peer.addr)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(theme::dot(
                        if BeamApp::is_online(peer) {
                            theme::GREEN
                        } else {
                            theme::FAINT
                        },
                        6.0,
                    ))
                    .into_any_element(),
            );
        }

        // 传输队列（右栏）
        let rows: Vec<AnyElement> = self
            .transfers
            .iter()
            .take(4)
            .map(|row| {
                let outgoing = matches!(row.direction, peerbeam_core::transfer::Direction::Outgoing);
                let color = if matches!(row.state, RowState::Done) {
                    theme::INK_GREEN
                } else {
                    theme::ACCENT
                };
                let peer = if row.peer.is_empty() {
                    "对方".to_string()
                } else {
                    row.peer.clone()
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_xl()
                    .bg(rgb(theme::BG))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT))
                                    .child(util::short_name(&row.current)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(color))
                                    .child(format!("{:.0}%", row.fraction() * 100.0)),
                            ),
                    )
                    .child(theme::progress_bar(row.shown.max(0.02), color))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(if matches!(row.state, RowState::Done) {
                                "已完成".to_string()
                            } else {
                                util::human_speed(row.speed)
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(if outgoing {
                                format!("本机 → {peer}")
                            } else {
                                format!("{peer} → 本机")
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        let active_count = self
            .transfers
            .iter()
            .filter(|row| matches!(row.state, RowState::Active | RowState::Waiting))
            .count();

        // 最近传输
        let recent: Vec<AnyElement> = self
            .transfers
            .iter()
            .filter(|row| matches!(row.state, RowState::Done))
            .take(4)
            .map(|row| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w(px(180.0))
                    .h(px(64.0))
                    .px_3()
                    .rounded_xl()
                    .bg(rgb(theme::PANEL))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .shadow_sm()
                    .child(
                        div()
                            .font_family(theme::ICON)
                            .text_size(px(16.0))
                            .text_color(rgb(theme::ACCENT))
                            .child("\u{E8A5}"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child(util::short_name(&row.current)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::FAINT))
                                    .child(util::human_size(row.total_bytes)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(theme::dot(theme::INK_GREEN, 8.0))
                    .into_any_element()
            })
            .collect();

        let active_row = self
            .transfers
            .iter()
            .find(|row| matches!(row.state, RowState::Active));
        let current = active_row.map(|row| (row.speed, row.fraction(), util::short_name(&row.current), row.peer.clone()));
        let (speed_text, fraction) = current
            .as_ref()
            .map(|(speed, frac, _, _)| {
                (
                    format!("{} · 进度 {:.0}%", util::human_speed(*speed), frac * 100.0),
                    *frac,
                )
            })
            .unwrap_or_else(|| ("等待选择文件并发送".to_string(), 0.0));

        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .p_5()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight(600.0))
                                    .text_color(rgb(theme::TEXT))
                                    .child("传文件"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child("点对点 · 只发给你选中的设备"),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("本机 {} · 端口 {}", self.device.name, self.device.transfer_port)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child("选择接收设备"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .when(cards.is_empty(), |element| {
                                element.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .w_full()
                                        .px_5()
                                        .py_6()
                                        .rounded_xl()
                                        .border_1()
                                        .border_color(rgb(theme::BORDER))
                                        .bg(rgb(theme::PANEL))
                                        .child(
                                            div()
                                                .size(px(40.0))
                                                .rounded_lg()
                                                .bg(rgb(theme::ACCENT_SOFT))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .font_family(theme::ICON)
                                                .text_size(px(18.0))
                                                .text_color(rgb(theme::ACCENT))
                                                .child("\u{E7F4}"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .text_color(rgb(theme::TEXT))
                                                        .child("还没有发现其他设备"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(theme::MUTED))
                                                        .child("让对方也打开「隔壁」，并处于同一个局域网 / 同一 Wi-Fi"),
                                                ),
                                        ),
                                )
                            })
                            .children(cards),
                    )
                    .child(
                        // 传送舞台
                        div()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .p_4()
                            .rounded_xl()
                            .bg(rgb(theme::PANEL))
                            .shadow_sm()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_4()
                                    .relative()
                                    .h(px(180.0))
                                    .px_6()
                                    .rounded_xl()
                                    .bg(rgb(theme::STAGE))

                                    .child(stage_device("本机", theme::RAIL, "\u{E7F8}"))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .gap_2()
                                            .child(div().text_xs().text_color(rgb(theme::MUTED)).child(
                                                current
                                                    .as_ref()
                                                    .map(|(_, _, name, _)| name.clone())
                                                    .unwrap_or_else(|| "把文件拖进来".to_string()),
                                            ))
                                            .child(
                                                div()
                                                    .h(px(10.0))
                                                    .w_full()
                                                    .rounded_full()
                                                    .bg(rgb(0xe3dfd8))
                                                    .relative()
                                                    .overflow_hidden()
                                                    .child(shimmer(self.loop_progress(2.6)))
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(gpui::relative(fraction.max(0.02)))
                                                            .rounded_full()
                                                            .bg(rgb(theme::ACCENT)),
                                                    ),
                                            ),
                                    )
                                    .child(stage_device(
                                        current
                                            .as_ref()
                                            .map(|(_, _, _, peer)| peer.clone())
                                            .unwrap_or_else(|| "目标设备".to_string())
                                            .as_str(),
                                        theme::RAIL,
                                        "\u{E7F8}",
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::MUTED))
                                            .child(speed_text),
                                    )
                                    .child(
                                        div()
                                            .h(px(6.0))
                                            .w_full()
                                            .rounded_full()
                                            .bg(rgb(theme::TRACK))
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(gpui::relative(fraction))
                                                    .rounded_full()
                                                    .bg(rgb(theme::ACCENT)),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pt_1()
                            .child(self.ghost_button("pick-files", "选择文件", cx, |this, _cx| {
                                this.pick_files()
                            }))
                            .child(self.ghost_button(
                                "pick-folder",
                                "选择文件夹",
                                cx,
                                |this, _cx| this.pick_folder(),
                            ))
                            .child(div().flex_1())
                            .child(self.primary_button("send", "发送", cx, |this, cx| {
                                this.start_send();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                // 右栏：传输队列
                div()
                    .flex()
                    .flex_col()
                    .w(px(300.0))
                    .h_full()
                    .p_4()
                    .gap_3()
                    .rounded_xl()
                    .bg(theme::glass(0x8c))
                    .shadow_sm()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight(600.0))
                                    .text_color(rgb(theme::TEXT))
                                    .child("传输队列"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(if active_count > 0 {
                                        format!("{active_count} 进行中")
                                    } else {
                                        format!("{online} 人在线")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .flex_1()
                            .min_h(px(0.0))
                            .children(rows),
                    )
                    .when(!recent.is_empty(), |element| {
                        element
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .pt_2()
                                    .child(
                                        div()
                                            .w(px(3.0))
                                            .h(px(14.0))
                                            .rounded_full()
                                            .bg(rgb(theme::ACCENT)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::TEXT))
                                            .child("最近传输"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .max_h(px(220.0))
                                    .children(recent),
                            )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child("关闭窗口后继续在后台传输"),
                    ),
            )
            .into_any_element()
    }

    fn render_chat(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let online = self.online_count();
        let messages: Vec<ChatMessage> = self.chat_log().to_vec();
        // 只对"刚到达的那条"做 160ms 淡入，历史消息不逐条播
        let msg_alpha = BeamApp::fade_alpha(self.last_message_at);
        let total = messages.len();
        let rows: Vec<AnyElement> = messages
            .iter()
            .enumerate()
            .map(|(i, message)| {
                let element = chat_bubble(message);
                if i + 1 == total && msg_alpha < 1.0 {
                    div().opacity(msg_alpha).child(element).into_any_element()
                } else {
                    element
                }
            })
            .collect();
        let has_messages = !messages.is_empty();
        self.apply_pending_scroll();

        let members: Vec<AnyElement> = self
            .peers
            .iter()
            .filter(|peer| BeamApp::is_online(peer))
            .take(5)
            .map(|peer| {
                div()
                    .id(SharedString::from(format!("member-{}", peer.device.id)))
                    .child(avatar_circle(
                        peer.device.avatar_color,
                        &peer.device.avatar_glyph,
                        24.0,
                    ))
                    .into_any_element()
            })
            .collect();

        let empty = if has_messages {
            None
        } else {
            Some(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .py_10()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::MUTED))
                            .child("群里还没有人说话"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child("说一句试试——在线的人都会收到"),
                    )
                    .into_any_element(),
            )
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(56.0))
                    .px_5()
                    .border_b_1()
                    .border_color(rgb(theme::BORDER))
                    .bg(rgb(theme::BG))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight(600.0))
                                    .text_color(rgb(theme::TEXT))
                                    .child("局域网群聊"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("{online} 人在线")),
                            )
                            .children(members),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(format!("{} 条消息", messages.len())),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .bg(rgb(theme::BG))
                    .on_mouse_move(cx.listener(
                        |this, event: &gpui::MouseMoveEvent, _window, cx| {
                            this.on_scrollbar_drag_move(event, cx)
                        },
                    ))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _event, _window, cx| this.on_scrollbar_drag_end(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _event, _window, cx| this.on_scrollbar_drag_end(cx)),
                    )
                    .child(
                        div()
                            .id("chat-list")
                            .size_full()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .p_4()
                            .pr_3()
                            .track_scroll(&self.chat_scroll)
                            .overflow_y_scroll()
                            .on_scroll_wheel(cx.listener(|_this, _event, _window, cx| cx.notify()))
                            .children(rows)
                            .children(empty),
                    )
                    .children(self.chat_scrollbar(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .bg(rgb(theme::BG))
                    .when(self.emoji_open, |element| {
                        element.child(emoji_panel(cx))
                    })
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap_2()
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(icon_button(
                                                "emoji-btn",
                                                "\u{E76E}",
                                                "emoji-btn",
                                                cx.listener(|this, _event, _window, cx| {
                                                    this.toggle_emoji(cx)
                                                }),
                                            ))
                                            .child(icon_button(
                                                "image-btn",
                                                "\u{E723}",
                                                "image-btn",
                                                cx.listener(|this, _event, _window, _cx| {
                                                    this.pick_image()
                                                }),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .h(px(44.0))
                                            .px_4()
                                            .py_2()
                                            .rounded_full()
                                            .bg(rgb(theme::PANEL))
                                            .border_1()
                                            .border_color(rgb(theme::BORDER))
                                            .shadow_sm()
                                            .child(self.chat_input.clone()),
                                    ),
                            )
                            .child(self.primary_button("chat-send", "发送", cx, |this, cx| {
                                this.submit_chat(cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_compose(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let staged_count = self.staged_files;
        let staged_bytes = self.staged_bytes;
        let staged_dirs = self.staged_dirs;
        let has_staged = !self.staged.is_empty();
        let scanning = self.scanning > 0;

        let staged_rows: Vec<AnyElement> = self
            .staged
            .iter()
            .filter(|item| !item.meta.is_dir)
            .take(5)
            .map(|item| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT))
                            .truncate()
                            .child(item.meta.path.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(util::human_size(item.meta.size)),
                    )
                    .into_any_element()
            })
            .collect();
        let more = self.staged_files.saturating_sub(5);

        let summary = if has_staged {
            format!(
                "{staged_count} 个文件{}{} · {}",
                if staged_dirs > 0 {
                    format!(" · {staged_dirs} 个文件夹")
                } else {
                    String::new()
                },
                if more > 0 {
                    format!("（另有 {more} 个）")
                } else {
                    String::new()
                },
                util::human_size(staged_bytes)
            )
        } else if scanning {
            "正在统计文件…".to_string()
        } else {
            "还没有选择内容".to_string()
        };

        let can_send = has_staged && self.selected.is_some();
        let send_button = if can_send {
            self.primary_button("send", "发送", cx, |this, cx| {
                this.start_send();
                cx.notify();
            })
        } else {
            self.quiet_button("send", "发送", cx, |this, cx| {
                this.start_send();
                cx.notify();
            })
        };

        self.panel()
            .p_3()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(summary),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.ghost_button("pick-files", "选择文件", cx, |this, _cx| {
                                this.pick_files()
                            }))
                            .child(self.ghost_button(
                                "pick-folder",
                                "选择文件夹",
                                cx,
                                |this, _cx| this.pick_folder(),
                            ))
                            .child(self.ghost_button("clear", "清空", cx, |this, _cx| {
                                this.clear_staged()
                            }))
                            .child(send_button),
                    ),
            )
            .when(has_staged, |element| {
                element.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(theme::BG))
                        .children(staged_rows),
                )
            })
            .when(!has_staged, |element| element.child(self.render_drop_zone(cx)))
    }

    fn render_drop_zone(&mut self, cx: &Context<Self>) -> AnyElement {
        let entity = cx.entity();
        div()
            .id("dropzone")
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .h(px(120.0))
            .w_full()
            .rounded_md()
            .border_1()
            .border_dashed()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::BG))
            .can_drop(|_value, _window, _cx| true)
            .on_drop::<ExternalPaths>(move |paths, _window, cx| {
                let paths: Vec<PathBuf> = paths.paths().to_vec();
                if paths.is_empty() {
                    return;
                }
                entity.update(cx, |this, cx| {
                    this.add_paths(paths);
                    cx.notify();
                });
            })
            .child(div().text_2xl().text_color(rgb(theme::FAINT)).child("⤓"))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::MUTED))
                    .child("把文件或文件夹拖到这里"),
            )
            .into_any_element()
    }

    fn render_transfers(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = self
            .transfers
            .iter()
            .map(|row| self.render_transfer_row(row))
            .collect();
        let empty = if self.transfers.is_empty() {
            Some(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .text_xs()
                    .text_color(rgb(theme::FAINT))
                    .child("传输记录会显示在这里")
                    .into_any_element(),
            )
        } else {
            None
        };
        let _ = cx;
        self.panel()
            .flex_1()
            .min_h(px(0.0))
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::FAINT))
                    .child("传输任务"),
            )
            .child(
                div()
                    .id("transfer-list")
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .children(rows)
                    .children(empty),
            )
    }

    fn render_transfer_row(&self, row: &TransferRow) -> AnyElement {
        let (arrow, color, kind) = match row.direction {
            peerbeam_core::transfer::Direction::Outgoing => ("↑", theme::ACCENT, "发送"),
            peerbeam_core::transfer::Direction::Incoming => ("↓", theme::GREEN, "接收"),
        };
        let state_color = match row.state {
            RowState::Done => theme::GREEN,
            RowState::Failed => theme::RED,
            RowState::Declined => theme::AMBER,
            RowState::Waiting => theme::MUTED,
            RowState::Active => color,
        };
        let state_text = match row.state {
            RowState::Waiting => "等待确认".to_string(),
            RowState::Active => {
                if row.speed > 1024.0 * 1024.0 {
                    util::human_speed(row.speed)
                } else {
                    "传输中".to_string()
                }
            }
            RowState::Done => "已完成".to_string(),
            RowState::Declined => "已拒绝".to_string(),
            RowState::Failed => "失败".to_string(),
        };
        let detail = if let Some(message) = row.message.clone() {
            message
        } else if !row.current.is_empty() {
            util::short_name(&row.current)
        } else {
            format!(
                "{} / {}",
                util::human_size(row.done_bytes),
                util::human_size(row.total_bytes)
            )
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(rgb(theme::BG))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(color))
                                    .child(format!("{arrow} {kind}")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT))
                                    .child(row.peer.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(state_color))
                            .child(state_text),
                    ),
            )
            .child(theme::progress_bar(row.shown.max(0.02), state_color))
            .when(row.samples.len() >= 2, |element| {
                element.child(speed_graph(&row.samples, state_color))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .truncate()
                            .child(detail),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(format!(
                                "{}/{} · {}",
                                row.files_done,
                                row.files_total,
                                util::human_size(row.total_bytes)
                            )),
                    ),
            )
            .into_any_element()
    }

    fn chat_scrollbar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (track, thumb, top) = self.chat_scrollbar_geometry()?;
        let dragging = self.chat_scroll_drag.is_some();
        Some(
            div()
                .absolute()
                .top(px(6.0))
                .right(px(2.0))
                .w(px(8.0))
                .h(px(track))
                .rounded_full()
                .bg(rgb(theme::TRACK))
                .child(
                    div()
                        .absolute()
                        .left(px(1.0))
                        .w(px(6.0))
                        .top(px(top))
                        .h(px(thumb))
                        .rounded_full()
                        .bg(rgb(if dragging {
                            theme::MUTED
                        } else {
                            theme::FAINT
                        }))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                                this.on_scrollbar_drag_start(event, cx)
                            }),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_incoming(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(incoming) = self.incoming.as_ref() else {
            return div().into_any_element();
        };
        let peer_name = incoming.peer_name.clone();
        let peer_addr = incoming.peer_addr.clone();
        let total_bytes = incoming.total_bytes;
        let destination = incoming.destination.display().to_string();
        let file_count = incoming.items.iter().filter(|item| !item.is_dir).count();
        let dir_count = incoming.items.iter().filter(|item| item.is_dir).count();
        let preview: Vec<AnyElement> = incoming
            .items
            .iter()
            .filter(|item| !item.is_dir)
            .take(6)
            .map(preview_row)
            .collect();
        let more = file_count.saturating_sub(6);

        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(480.0))
            .p_5()
            .rounded_xl()
            .bg(rgb(theme::PANEL))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight(600.0))
                            .text_color(rgb(theme::TEXT))
                            .child(format!("{peer_name} 想发送文件给你")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(format!(
                                "来自 {peer_addr} · {file_count} 个文件{}{} · {}",
                                if dir_count > 0 {
                                    format!(" · {dir_count} 个文件夹")
                                } else {
                                    String::new()
                                },
                                if more > 0 {
                                    format!("（另有 {more} 个）")
                                } else {
                                    String::new()
                                },
                                util::human_size(total_bytes)
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(theme::BG))
                    .children(preview),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::FAINT))
                                    .child("保存到"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .truncate()
                                    .child(destination),
                            ),
                    )
                    .child(self.ghost_button("incoming-dir", "更改", cx, |this, _cx| {
                        this.pick_save_dir()
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(self.danger_button("incoming-no", "拒绝", cx, |this, cx| {
                        this.decline_incoming();
                        cx.notify();
                    }))
                    .child(self.primary_button("incoming-yes", "接收", cx, |this, cx| {
                        this.accept_incoming();
                        cx.notify();
                    })),
            );

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(gpui::rgba(0x1c1b1955))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
            .into_any_element()
    }

    fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let current_color = self.profile.avatar_color;
        let swatches: Vec<AnyElement> = profile::AVATAR_COLORS
            .iter()
            .map(|color| {
                let color = *color;
                let selected = color == current_color;
                div()
                    .id(SharedString::from(format!("swatch-{color:06x}")))
                    .size(px(26.0))
                    .rounded_full()
                    .bg(rgb(color))
                    .border_2()
                    .border_color(rgb(if selected { theme::ACCENT } else { theme::BORDER }))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            this.pick_avatar_color(color, cx)
                        }),
                    )
                    .into_any_element()
            })
            .collect();

        let save_dir = self.save_dir.display().to_string();
        let chat_dir = self.chat_dir.display().to_string();

        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(520.0))
            .p_5()
            .rounded_xl()
            .bg(rgb(theme::PANEL))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight(600.0))
                            .text_color(rgb(theme::TEXT))
                            .child("我的身份"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child(format!("ID {}", &self.profile.device_id.to_string()[..8])),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(avatar_circle(
                        self.profile.avatar_color,
                        &self.profile.avatar_glyph,
                        52.0,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::FAINT))
                                    .child("昵称（改完点保存；中文输入法下回车可能被输入法吃掉）"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(36.0))
                                            .px_3()
                                            .rounded_md()
                                            .bg(rgb(theme::BG))
                                            .border_1()
                                            .border_color(rgb(theme::BORDER))
                                            .child(self.name_input.clone()),
                                    )
                                    .child(self.primary_button("save-name", "保存", cx, |this, cx| {
                                        this.save_name_from_input(cx)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child("头像颜色"),
                    )
                    .child(div().flex().items_center().gap_2().children(swatches))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(120.0))
                                    .h(px(34.0))
                                    .px_3()
                                    .rounded_md()
                                    .bg(rgb(theme::BG))
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .child(self.glyph_input.clone()),
                            )
                            .child(self.ghost_button("save-glyph", "保存", cx, |this, cx| {
                                this.save_glyph_from_input(cx)
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::FAINT))
                                    .child("头像上的字（1-2 个，留空=昵称首字）"),
                            ),
                    ),
            )
            .child(divider())
            .child(dir_row(
                "接收目录",
                &save_dir,
                "change-save",
                cx.listener(|this, _event, _window, _cx| this.pick_save_dir()),
            ))
            .child(dir_row(
                "聊天记录目录",
                &chat_dir,
                "change-chat",
                cx.listener(|this, _event, _window, _cx| this.pick_chat_dir()),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::FAINT))
                            .child("身份存在 %APPDATA%\\隔壁\\profile.json，换 IP 不变"),
                    )
                    .child(self.primary_button("settings-close", "完成", cx, |this, cx| {
                        this.toggle_settings(cx)
                    })),
            );

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(gpui::rgba(0x1c1b1955))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
            .into_any_element()
    }

    fn render_toast(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(toast) = self.toast.as_ref() else {
            return div().into_any_element();
        };
        let color = match toast.kind {
            ToastKind::Success => theme::GREEN,
            ToastKind::Error => theme::RED,
            ToastKind::Info => theme::ACCENT,
        };
        let text = toast.text.clone();

        div()
            .absolute()
            .bottom_4()
            .right_4()
            .max_w(px(520.0))
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .rounded_xl()
            .bg(rgb(theme::PANEL))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .shadow_lg()
            .child(theme::dot(color, 8.0))
            .child(div().text_xs().text_color(rgb(theme::TEXT)).child(text))
            .child(
                div()
                    .id("toast-close")
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _event, _window, _cx| this.dismiss_toast()),
                    )
                    .child("×"),
            )
            .into_any_element()
    }
}

// ---------- 自由函数 ----------

fn stage_device(label: &str, bg: u32, glyph: &'static str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(
            div()
                .size(px(56.0))
                .rounded_xl()
                .bg(rgb(bg))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme::ICON)
                .text_size(px(22.0))
                .text_color(rgb(theme::MUTED))
                .child(glyph),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .child(label.to_string()),
        )
        .into_any_element()
}

fn rail_icon(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    active: bool,
    on_click: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .w_full()
        .h(px(40.0))
        .px_3()
        .rounded_lg()
        .when(active, |element| element.bg(rgb(theme::PANEL)).shadow_sm())
        .when(!active, |element| {
            element.hover(|style| style.bg(rgb(theme::RAIL_HOVER)))
        })
        .cursor_pointer()
        .on_mouse_up(MouseButton::Left, on_click)
        .child(
            div()
                .font_family(theme::ICON)
                .text_size(px(16.0))
                .text_color(rgb(if active { theme::TEXT } else { theme::MUTED }))
                .child(glyph),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight(if active { 600.0 } else { 450.0 }))
                .text_color(rgb(if active { theme::TEXT } else { theme::MUTED }))
                .child(label),
        )
        .into_any_element()
}

fn icon_button(
    id: &'static str,
    glyph: &'static str,
    _tag: &'static str,
    on_click: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg()
        .font_family(theme::ICON)
        .text_size(px(17.0))
        .text_color(rgb(theme::MUTED))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::RAIL_HOVER)).text_color(rgb(theme::TEXT)))
        .on_mouse_up(MouseButton::Left, on_click)
        .child(glyph)
        .into_any_element()
}

fn conversation_row(
    id: &'static str,
    glyph: String,
    color: u32,
    title: String,
    preview: String,
    meta: String,
    active: bool,
    on_click: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_2()
        .rounded_lg()
        .when(active, |element| element.bg(rgb(theme::PANEL)).shadow_sm())
        .when(!active, |element| {
            element.hover(|style| style.bg(rgb(theme::RAIL_HOVER)))
        })
        .cursor_pointer()
        .on_mouse_up(MouseButton::Left, on_click)
        .child(avatar_circle(color, &glyph, 40.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::TEXT))
                                .truncate()
                                .child(title),
                        )
                        .child(div().text_xs().text_color(rgb(theme::FAINT)).child(meta)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .truncate()
                        .child(preview),
                ),
        )
        .into_any_element()
}

fn member_row(peer: &peerbeam_core::discovery::Peer, online: bool) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .child(avatar_circle(
            peer.device.avatar_color,
            &peer.device.avatar_glyph,
            28.0,
        ))
        .child(
            div()
                .text_xs()
                .text_color(rgb(if online { theme::TEXT } else { theme::MUTED }))
                .child(peer.device.name.clone()),
        )
        .child(div().flex_1())
        .child(theme::dot(
            if online { theme::GREEN } else { theme::FAINT },
            6.0,
        ))
        .into_any_element()
}

fn section_label(label: &'static str) -> AnyElement {
    div()
        .px_2()
        .pt_3()
        .pb_1()
        .text_xs()
        .text_color(rgb(theme::FAINT))
        .child(label)
        .into_any_element()
}

fn avatar_circle(color: u32, glyph: &str, size: f32) -> AnyElement {
    let text = if glyph.trim().is_empty() {
        "?".to_string()
    } else {
        glyph.to_string()
    };
    div()
        .size(px(size))
        .rounded_full()
        .bg(rgb(color))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .text_color(rgb(0xffffff))
        .text_size(px(size * 0.42))
        .child(text)
        .into_any_element()
}

fn divider() -> AnyElement {
    div().h(px(1.0)).w_full().bg(rgb(theme::BORDER)).into_any_element()
}

fn dir_row(
    label: &'static str,
    value: &str,
    id: &'static str,
    on_click: impl Fn(&gpui::MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.0))
                .child(div().text_xs().text_color(rgb(theme::FAINT)).child(label))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .truncate()
                        .child(value.to_string()),
                ),
        )
        .child(
            div()
                .id(id)
                .flex()
                .items_center()
                .h(px(30.0))
                .px_3()
                .rounded_full()
                .bg(rgb(theme::PANEL))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .text_xs()
                .text_color(rgb(theme::TEXT))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::CARD_HOVER)))
                .on_mouse_up(MouseButton::Left, on_click)
                .child("更改"),
        )
        .into_any_element()
}

const EMOJIS: [&str; 40] = [
    "😀", "😄", "😁", "😆", "😅", "😂", "🙂", "😉", "😊", "😍", "😘", "😜", "🤔", "🙄", "😴",
    "😢", "😭", "😡", "👍", "👎", "👏", "🙏", "💪", "🤝", "🎉", "🔥", "❤️", "💔", "⭐", "✅",
    "❌", "⚠️", "📎", "📁", "🎵", "☕", "🍺", "🌞", "🌙", "💡",
];

fn emoji_panel(cx: &Context<BeamApp>) -> AnyElement {
    let buttons: Vec<AnyElement> = EMOJIS
        .iter()
        .map(|emoji| {
            div()
                .id(SharedString::from(format!("emoji-{emoji}")))
                .size(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_lg()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::CARD_HOVER)))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| this.insert_emoji(emoji, cx)),
                )
                .child(*emoji)
                .into_any_element()
        })
        .collect();

    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(buttons)
        .into_any_element()
}

fn chat_bubble(message: &ChatMessage) -> AnyElement {
    let mine = message.from_me;
    let time = chat::format_time(message.at_ms);

    let mut body = div()
        .flex()
        .flex_col()
        .gap_1()
        .max_w(px(460.0))
        .px_3()
        .py_2()
        .rounded_xl()
        .when(mine, |element| {
            element.bg(rgb(theme::BUBBLE_MINE)).rounded_tr_sm()
        })
        .when(!mine, |element| {
            element
                .bg(rgb(theme::BUBBLE_OTHER))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .rounded_tl_sm()
        });

    if let Some(image) = message.image.as_ref() {
        body = body.child(
            img(SharedString::from(format!("media/{image}")))
                .w(px(260.0))
                .h(px(195.0))
                .object_fit(ObjectFit::Contain)
                .rounded_md(),
        );
    }
    if !message.text.trim().is_empty() {
        body = body.child(
            div()
                .text_sm()
                .text_color(rgb(theme::TEXT))
                .child(message.text.clone()),
        );
    }
    body = body.child(
        div()
            .text_xs()
            .text_color(rgb(theme::FAINT))
            .child(time),
    );

    if mine {
        return div()
            .flex()
            .w_full()
            .items_start()
            .justify_end()
            .gap_2()
            .child(body)
            .child(avatar_circle(
                message.avatar_color.unwrap_or(theme::ACCENT),
                message.avatar_glyph.as_deref().unwrap_or("我"),
                36.0,
            ))
            .into_any_element();
    }

    let color = message
        .avatar_color
        .unwrap_or_else(|| util::avatar_color_for(&message.peer_name));
    let glyph = message
        .avatar_glyph
        .clone()
        .unwrap_or_else(|| util::avatar_glyph_for(&message.peer_name));

    div()
        .flex()
        .w_full()
        .items_start()
        .gap_2()
        .child(avatar_circle(color, &glyph, 36.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(message.peer_name.clone()),
                )
                .child(body),
        )
        .into_any_element()
}

/// 右侧队列和中间大图共用的一条传输快照。
#[derive(Clone)]
struct LiveTransfer {
    outgoing: bool,
    peer: String,
    title: String,
    current: String,
    total_bytes: u64,
    done_bytes: u64,
    files_total: u32,
    files_done: u32,
    state: RowState,
    speed: f64,
    shown: f32,
    message: Option<String>,
    samples: Vec<(f64, f64)>,
}

impl LiveTransfer {
    fn from_row(row: &TransferRow) -> Self {
        Self {
            outgoing: matches!(row.direction, peerbeam_core::transfer::Direction::Outgoing),
            peer: row.peer.clone(),
            title: row.title.clone(),
            current: row.current.clone(),
            total_bytes: row.total_bytes,
            done_bytes: row.done_bytes,
            files_total: row.files_total,
            files_done: row.files_done,
            state: row.state,
            speed: row.speed,
            shown: row.shown,
            message: row.message.clone(),
            samples: row.samples.clone(),
        }
    }

    fn fraction(&self) -> f32 {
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
}

/// 两台设备之间那条线现在在干什么。
#[derive(Clone, Copy)]
enum LanePace {
    /// 没在传：细虚线慢慢往前蹭，像心跳。
    Idle,
    /// 等对方点接收：线是暖黄的，中间一个点一胀一缩。
    Waiting,
    /// 正在传：蓝线上有几个小点往对面跑。
    Flow,
    /// 已经结束：一条安静的实线，不再跑点。
    Quiet,
}

struct HeroView {
    number: String,
    unit: String,
    pill: String,
    pill_bg: u32,
    pill_fg: u32,
    caption: String,
    samples: Vec<(f64, f64)>,
    bar_color: u32,
    pace: LanePace,
    lane_caption: String,
    left_role: &'static str,
    left_name: String,
    left_glyph: String,
    left_color: u32,
    right_role: &'static str,
    right_name: String,
    right_glyph: String,
    right_color: u32,
    stats: Vec<(&'static str, String)>,
}

fn split_measure(text: &str) -> (String, String) {
    match text.rsplit_once(' ') {
        Some((number, unit)) => (number.to_string(), unit.to_string()),
        None => (text.to_string(), String::new()),
    }
}

fn file_label(row: &LiveTransfer) -> String {
    if !row.current.is_empty() {
        util::short_name(&row.current)
    } else if !row.title.is_empty() {
        row.title.clone()
    } else {
        "文件".to_string()
    }
}

fn eta_text(row: &LiveTransfer) -> String {
    if !matches!(row.state, RowState::Active) || row.speed < 8.0 * 1024.0 {
        return "—".to_string();
    }
    let remain = row.total_bytes.saturating_sub(row.done_bytes) as f64;
    let secs = remain / row.speed;
    if secs < 1.0 {
        "不到 1 秒".to_string()
    } else if secs < 60.0 {
        format!("{secs:.0} 秒")
    } else if secs < 3600.0 {
        format!("{} 分 {:02.0} 秒", (secs / 60.0).floor(), secs % 60.0)
    } else {
        format!("{:.1} 小时", secs / 3600.0)
    }
}

fn hero_view(
    focus: Option<&LiveTransfer>,
    my_name: &str,
    my_glyph: &str,
    my_color: u32,
    target_name: &str,
    target_avatar: Option<&(u32, String)>,
    target_online: bool,
    has_target: bool,
    scanning: bool,
    has_roots: bool,
    staged_files: u32,
    staged_dirs: u32,
    staged_bytes: u64,
) -> HeroView {
    let (peer_color, peer_glyph, peer_name) = if let Some(row) = focus {
        let (color, glyph) = if target_avatar.is_some() && row.peer == target_name {
            let (color, glyph) = target_avatar.unwrap();
            (*color, glyph.clone())
        } else if row.peer.is_empty() {
            (theme::TRACK, "?".to_string())
        } else {
            (util::avatar_color_for(&row.peer), util::avatar_glyph_for(&row.peer))
        };
        (color, glyph, if row.peer.is_empty() { "对方".to_string() } else { row.peer.clone() })
    } else if let Some((color, glyph)) = target_avatar {
        (*color, glyph.clone(), target_name.to_string())
    } else {
        (theme::TRACK, "?".to_string(), "未选择".to_string())
    };

    let outgoing = focus.map(|row| row.outgoing).unwrap_or(true);
    let (left_role, left_name, left_glyph, left_color, right_role, right_name, right_glyph, right_color) =
        if outgoing {
            (
                "本机",
                my_name.to_string(),
                my_glyph.to_string(),
                my_color,
                "对方",
                peer_name,
                peer_glyph,
                peer_color,
            )
        } else {
            (
                "对方",
                peer_name,
                peer_glyph,
                peer_color,
                "本机",
                my_name.to_string(),
                my_glyph.to_string(),
                my_color,
            )
        };

    let (number, unit, pill, pill_bg, pill_fg, caption, samples, bar_color, pace, lane_caption, stats) =
        if let Some(row) = focus {
            let file = file_label(row);
            let percent = format!("{:.0}%", row.fraction() * 100.0);
            let (number, unit, pill, pill_bg, pill_fg, caption) = match row.state {
                RowState::Active => {
                    let (number, unit) = split_measure(&util::human_speed(row.speed));
                    let caption = if row.outgoing {
                        format!("正在发给 {} · {file}", row.peer)
                    } else {
                        format!("正在从 {} 接收 · {file}", row.peer)
                    };
                    (number, unit, percent, theme::ACCENT_SOFT, theme::ACCENT, caption)
                }
                RowState::Waiting => {
                    let (number, unit) = split_measure(&util::human_size(row.total_bytes));
                    (
                        number,
                        unit,
                        "等待确认".to_string(),
                        theme::AMBER_SOFT,
                        theme::AMBER,
                        format!("等 {} 点接收", row.peer),
                    )
                }
                RowState::Done => {
                    let (number, unit) = split_measure(&util::human_size(row.total_bytes));
                    (
                        number,
                        unit,
                        "已完成".to_string(),
                        theme::GREEN_SOFT,
                        theme::INK_GREEN,
                        format!("和 {} 的这次传输已经完成", row.peer),
                    )
                }
                RowState::Declined => (
                    "0".to_string(),
                    "%".to_string(),
                    "已拒绝".to_string(),
                    theme::AMBER_SOFT,
                    theme::AMBER,
                    format!("{} 拒绝了这次传输", row.peer),
                ),
                RowState::Failed => {
                    let (number, unit) = split_measure(&util::human_size(row.done_bytes));
                    (
                        number,
                        unit,
                        "失败".to_string(),
                        theme::RED_SOFT,
                        theme::RED,
                        row.message.clone().unwrap_or_else(|| "传输没有完成".to_string()),
                    )
                }
            };
            let stats = vec![
                ("已传输", util::human_size(row.done_bytes)),
                ("还剩", util::human_size(row.total_bytes.saturating_sub(row.done_bytes))),
                ("文件", format!("{}/{}", row.files_done, row.files_total)),
                ("预计", eta_text(row)),
            ];
            (
                number,
                unit,
                pill,
                pill_bg,
                pill_fg,
                caption,
                row.samples.clone(),
                match row.state {
                    RowState::Done => theme::GREEN,
                    RowState::Failed => theme::RED,
                    RowState::Waiting | RowState::Declined => theme::AMBER,
                    RowState::Active => theme::ACCENT,
                },
                match row.state {
                    RowState::Active => LanePace::Flow,
                    RowState::Waiting => LanePace::Waiting,
                    RowState::Done | RowState::Failed | RowState::Declined => LanePace::Quiet,
                },
                file,
                stats,
            )
        } else {
            let (number, unit) = if staged_files == 0 && staged_bytes == 0 {
                ("0".to_string(), "个文件".to_string())
            } else {
                split_measure(&util::human_size(staged_bytes))
            };
            let pill = if !has_roots {
                "空闲".to_string()
            } else if scanning {
                "统计中".to_string()
            } else {
                format!("{staged_files} 个文件")
            };
            let caption = if !has_roots {
                "把文件拖进下面的区域，或点「选择文件」".to_string()
            } else if scanning {
                "正在统计文件大小…".to_string()
            } else if !has_target {
                "先在上面点一台设备，再发送".to_string()
            } else if !target_online {
                format!("{target_name} 现在不在线，暂时发不了")
            } else {
                format!("准备发给 {target_name}")
            };
            let stats = vec![
                ("待发送", util::human_size(staged_bytes)),
                ("文件", staged_files.to_string()),
                ("文件夹", staged_dirs.to_string()),
                ("发给", target_name.to_string()),
            ];
            (
                number,
                unit,
                pill,
                theme::STAGE,
                theme::MUTED,
                caption,
                Vec::new(),
                theme::MUTED,
                LanePace::Idle,
                "网络空闲".to_string(),
                stats,
            )
        };

    HeroView {
        number,
        unit,
        pill,
        pill_bg,
        pill_fg,
        caption,
        samples,
        bar_color,
        pace,
        lane_caption,
        left_role,
        left_name,
        left_glyph,
        left_color,
        right_role,
        right_name,
        right_glyph,
        right_color,
        stats,
    }
}

/// 两台设备中间的网络线。空闲是慢虚线，传输中有小点往对面跑。
fn network_line(phase: f32, pace: LanePace, color: u32) -> AnyElement {
    div()
        .h(px(22.0))
        .w_full()
        .child(
            canvas(
                move |_bounds, _window, _cx| (phase, pace, color),
                move |bounds, (phase, pace, color), window, _cx| {
                    let y = bounds.origin.y + bounds.size.height * 0.5;
                    let x0 = bounds.origin.x + bounds.size.width * 0.02;
                    let x1 = bounds.origin.x + bounds.size.width * 0.98;
                    match pace {
                        LanePace::Idle => {
                            paint_wire(window, x0, x1, y, px(1.0), gpui::rgba(0xb5afa466));
                            paint_dashes(window, x0, x1, y, phase * 6.0, rgb(color));
                            let t = (phase / 5.2).fract();
                            paint_disc(window, x0 + (x1 - x0) * t, y, px(2.3), rgb(color));
                        }
                        LanePace::Waiting => {
                            paint_wire(window, x0, x1, y, px(1.35), rgb(color));
                            let breathe = (phase * std::f32::consts::TAU / 1.35).sin();
                            paint_disc(
                                window,
                                x0 + (x1 - x0) * 0.5,
                                y,
                                px(2.4 + breathe * 1.1),
                                rgb(color),
                            );
                        }
                        LanePace::Flow => {
                            paint_wire(window, x0, x1, y, px(1.5), rgb(color));
                            for index in 0..3 {
                                let t = (phase / 1.15 + index as f32 / 3.0).fract();
                                let x = x0 + (x1 - x0) * t;
                                paint_disc(window, x, y, px(5.0), gpui::rgba(0x3d74e840));
                                paint_disc(window, x, y, px(2.6), gpui::rgba(0xffffffff));
                            }
                        }
                        LanePace::Quiet => {
                            paint_wire(window, x0, x1, y, px(1.5), rgb(color));
                        }
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn paint_wire(
    window: &mut Window,
    x0: gpui::Pixels,
    x1: gpui::Pixels,
    y: gpui::Pixels,
    width: gpui::Pixels,
    color: impl Into<gpui::Background>,
) {
    let mut stroke = PathBuilder::stroke(width);
    stroke.move_to(point(x0, y));
    stroke.line_to(point(x1, y));
    if let Ok(path) = stroke.build() {
        window.paint_path(path, color);
    }
}

fn paint_dashes(
    window: &mut Window,
    x0: gpui::Pixels,
    x1: gpui::Pixels,
    y: gpui::Pixels,
    shift_px: f32,
    color: gpui::Rgba,
) {
    let dash = px(7.0);
    let gap = px(9.0);
    let step = dash + gap;
    let mut start = x0 - px(shift_px % 16.0);
    while start < x1 {
        let end = start + dash;
        let left = if start < x0 { x0 } else { start };
        let right = if end > x1 { x1 } else { end };
        if right > left {
            paint_wire(window, left, right, y, px(1.35), color);
        }
        start = start + step;
    }
}

fn paint_disc(
    window: &mut Window,
    x: gpui::Pixels,
    y: gpui::Pixels,
    radius: gpui::Pixels,
    color: impl Into<gpui::Background>,
) {
    let mut fill = PathBuilder::fill();
    let right = point(x + radius, y);
    let left = point(x - radius, y);
    fill.move_to(right);
    fill.arc_to(point(radius, radius), px(0.0), true, true, left);
    fill.arc_to(point(radius, radius), px(0.0), true, true, right);
    fill.close();
    if let Ok(path) = fill.build() {
        window.paint_path(path, color);
    }
}

fn hero_card(hero: &HeroView, phase: f32) -> AnyElement {
    let metrics: Vec<AnyElement> = hero
        .stats
        .iter()
        .map(|(label, value)| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(*label),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight(600.0))
                        .text_color(rgb(theme::TEXT))
                        .truncate()
                        .child(value.clone()),
                )
                .into_any_element()
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .rounded_xl()
        .bg(rgb(theme::PANEL))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .shadow_sm()
        .child(
            div()
                .flex()
                .items_end()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(px(36.0))
                                .font_weight(FontWeight(640.0))
                                .text_color(rgb(theme::TEXT))
                                .child(hero.number.clone()),
                        )
                        .child(
                            div()
                                .pb(px(7.0))
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child(hero.unit.clone()),
                        ),
                )
                .child(
                    div()
                        .mb(px(8.0))
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(rgb(hero.pill_bg))
                        .text_xs()
                        .font_weight(FontWeight(600.0))
                        .text_color(rgb(hero.pill_fg))
                        .child(hero.pill.clone()),
                ),
        )
        .child(
            div()
                .text_sm()
                .text_color(rgb(theme::MUTED))
                .truncate()
                .child(hero.caption.clone()),
        )
        .when(hero.samples.len() >= 2, |element| {
            element.child(speed_chart(&hero.samples, 132.0, theme::ACCENT))
        })
        .child(div().flex().items_start().gap_3().children(metrics))
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .pt_1()
                .child(lane_person(
                    hero.left_color,
                    &hero.left_glyph,
                    hero.left_role,
                    &hero.left_name,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap_2()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .flex()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .truncate()
                                .child(hero.lane_caption.clone()),
                        )
                        .child(network_line(phase, hero.pace, hero.bar_color)),
                )
                .child(lane_person(
                    hero.right_color,
                    &hero.right_glyph,
                    hero.right_role,
                    &hero.right_name,
                )),
        )
        .into_any_element()
}

fn lane_person(color: u32, glyph: &str, role: &str, name: &str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .w(px(88.0))
        .child(avatar_circle(color, glyph, 40.0))
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::FAINT))
                .child(role.to_string()),
        )
        .child(
            div()
                .w_full()
                .text_xs()
                .text_center()
                .text_color(rgb(theme::TEXT))
                .truncate()
                .child(name.to_string()),
        )
        .into_any_element()
}

fn queue_card(row: &LiveTransfer) -> AnyElement {
    let (wash, ink, label) = match row.state {
        RowState::Active => (theme::ACCENT_SOFT, theme::ACCENT, "传输中"),
        RowState::Waiting => (theme::AMBER_SOFT, theme::AMBER, "等待确认"),
        RowState::Done => (theme::GREEN_SOFT, theme::INK_GREEN, "已完成"),
        RowState::Declined => (theme::AMBER_SOFT, theme::AMBER, "已拒绝"),
        RowState::Failed => (theme::RED_SOFT, theme::RED, "失败"),
    };
    let direction = if row.outgoing {
        format!("本机 → {}", row.peer)
    } else {
        format!("{} → 本机", row.peer)
    };
    let name = file_label(row);
    let percent = format!("{:.0}%", row.fraction() * 100.0);
    let detail = match row.state {
        RowState::Active => format!("{} · {}/{}", util::human_speed(row.speed), row.files_done, row.files_total),
        RowState::Done => format!("{} · {}/{}", util::human_size(row.total_bytes), row.files_done, row.files_total),
        _ => format!("{label} · {}/{}", row.files_done, row.files_total),
    };

    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_xl()
        .bg(rgb(wash))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(ink))
                        .child(direction),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight(640.0))
                        .text_color(rgb(ink))
                        .child(percent),
                ),
        )
        .child(
            div()
                .text_sm()
                .text_color(rgb(theme::TEXT))
                .truncate()
                .child(name),
        )
        .child(theme::progress_bar(row.shown.max(0.02), ink))
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .child(detail),
        )
        .into_any_element()
}

fn chart_ceiling(samples: &[(f64, f64)]) -> f64 {
    let mut values: Vec<f64> = samples.iter().map(|(_, value)| *value).collect();
    if values.is_empty() {
        return 1.0;
    }
    values.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let median = values[values.len() / 2];
    let peak = *values.last().unwrap_or(&1.0);
    (median * 2.2).max(1.0).min(peak.max(1.0)).max(1.0)
}

/// 速度曲线：蓝线 + 淡色填充，没有数据时只画一条静静的底线。
fn speed_chart(samples: &[(f64, f64)], height: f32, color: u32) -> AnyElement {
    let samples = samples.to_vec();
    div()
        .h(px(height))
        .w_full()
        .child(
            canvas(
                move |_bounds, _window, _cx| samples,
                move |bounds, samples, window, _cx| {
                    let origin_x = bounds.origin.x;
                    let origin_y = bounds.origin.y;
                    let width = bounds.size.width;
                    let height = bounds.size.height;
                    if samples.len() < 2 {
                        let mut axis = PathBuilder::stroke(px(1.25));
                        let y = origin_y + height * 0.72;
                        axis.move_to(point(origin_x + width * 0.02, y));
                        axis.line_to(point(origin_x + width * 0.98, y));
                        if let Ok(path) = axis.build() {
                            window.paint_path(path, rgb(theme::TRACK));
                        }
                        return;
                    }
                    let max_v = chart_ceiling(&samples);
                    let max_t = samples.iter().map(|(t, _)| *t).fold(0.001_f64, f64::max);
                    let top = origin_y + height * 0.08;
                    let plot_h = height * 0.78;
                    let baseline = top + plot_h;
                    let mut pts = Vec::with_capacity(samples.len());
                    for (t, value) in &samples {
                        let x = origin_x + width * ((*t / max_t) as f32);
                        let ratio = (*value / max_v).clamp(0.0, 1.0) as f32;
                        let y = top + plot_h * (1.0 - ratio);
                        pts.push((x, y));
                    }
                    let mut fill = PathBuilder::fill();
                    fill.move_to(point(pts[0].0, baseline));
                    for (x, y) in &pts {
                        fill.line_to(point(*x, *y));
                    }
                    fill.line_to(point(pts[pts.len() - 1].0, baseline));
                    fill.close();
                    if let Ok(path) = fill.build() {
                        window.paint_path(path, gpui::rgba(theme::ACCENT_FILL));
                    }
                    let mut stroke = PathBuilder::stroke(px(2.0));
                    for (index, (x, y)) in pts.iter().enumerate() {
                        if index == 0 {
                            stroke.move_to(point(*x, *y));
                        } else {
                            stroke.line_to(point(*x, *y));
                        }
                    }
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, rgb(color));
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn speed_graph(samples: &[(f64, f64)], color: u32) -> AnyElement {
    speed_chart(samples, 40.0, color)
}

fn preview_row(item: &ItemMeta) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .truncate()
                .child(util::short_name(&item.path)),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::FAINT))
                .child(util::human_size(item.size)),
        )
        .into_any_element()
}

impl Render for BeamApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rail = self.render_rail(cx);
        let list = self.render_list(cx);
        let page_alpha = BeamApp::fade_alpha(self.page_started);
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .opacity(page_alpha)
            .child(self.render_main(cx));
        let mut root = div()
            .flex()
            .flex_row()
            .size_full()
            .bg(rgb(theme::BG_TOP))
            .text_color(rgb(theme::TEXT))
            .font_family(FONT)
            .text_size(px(13.0))
            .child(rail)
            .child(list)
            .child(main);

        if self.incoming.is_some() {
            let overlay = self.render_incoming(cx);
            root = root.child(overlay);
        }
        if self.settings_open {
            let overlay = self.render_settings(cx);
            root = root.child(overlay);
        }
        if self.toast.is_some() {
            let toast = self.render_toast(cx);
            root = root.child(toast);
        }
        root
    }
}

/// 漂浮文件卡的垂直偏移：loop_offset(周期, 相位) 返回 -7..7 像素。
impl BeamApp {
    pub fn loop_offset(&self, period: f32, phase: f32) -> f32 {
        let t = self.clock.elapsed().as_secs_f32();
        ((t - phase) / period * std::f32::consts::TAU).sin() * 7.0
    }

    pub fn loop_progress(&self, period: f32) -> f32 {
        let t = self.clock.elapsed().as_secs_f32();
        (t / period).fract()
    }
}

/// 通道流光：64px 高光带，2.6s 从左侧扫到右侧。
fn shimmer(progress: f32) -> AnyElement {
    let x = -90.0 + progress * 520.0;
    div()
        .absolute()
        .left(px(x))
        .top_0()
        .h_full()
        .w(px(64.0))
        .bg(gpui::rgba(0xffffff66))
        .into_any_element()
}

/// 舞台上漂浮的小文件卡。
fn floating_card(
    name: &str,
    meta: &str,
    dy: f32,
    left: gpui::Pixels,
    top: gpui::Pixels,
) -> AnyElement {
    div()
        .absolute()
        .left(left)
        .top(top + px(dy))
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(rgb(theme::PANEL))
        .shadow_sm()
        .child(
            div()
                .font_family(theme::ICON)
                .text_size(px(14.0))
                .text_color(rgb(theme::ACCENT))
                .child("\u{E8A5}"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT))
                        .child(name.to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::FAINT))
                        .child(meta.to_string()),
                ),
        )
        .into_any_element()
}
impl BeamApp {
    /// 聊天页右侧的在线成员面板（300px），传文件页不显示。
    fn render_members(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.tab != Tab::Chat {
            return None;
        }
        let peers = self.peers.clone();
        let rows: Vec<AnyElement> = peers
            .iter()
            .map(|peer| {
                let id = peer.device.id;
                let online = BeamApp::is_online(peer);
                div()
                    .id(SharedString::from(format!("mrow-{id}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .hover(|style| style.bg(rgb(theme::BG)))
                    .cursor_pointer()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _event, _window, cx| {
                            this.select_peer(id);
                            this.set_tab(Tab::Transfers, cx);
                        }),
                    )
                    .child(avatar_circle(
                        peer.device.avatar_color,
                        &peer.device.avatar_glyph,
                        34.0,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT))
                                    .truncate()
                                    .child(peer.device.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .truncate()
                                    .child(format!("{}", peer.addr)),
                            ),
                    )
                    .child(theme::dot(
                        if online { theme::GREEN } else { theme::FAINT },
                        7.0,
                    ))
                    .into_any_element()
            })
            .collect();
        let count = self.online_count();

        Some(
            div()
                .flex()
                .flex_col()
                .w(px(300.0))
                .h_full()
                .p_4()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight(600.0))
                                .text_color(rgb(theme::TEXT))
                                .child("在线成员"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(format!("{count}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_h(px(0.0))
                        .when(rows.is_empty(), |element| {
                            element.child(
                                div()
                                    .px_3()
                                    .py_4()
                                    .text_xs()
                                    .text_color(rgb(theme::FAINT))
                                    .child("还没有其他设备在线"),
                            )
                        })
                        .children(rows),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(theme::BG))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(format!("本机 {}", self.device.name)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::FAINT))
                                .child(format!("端口 {}", self.device.transfer_port)),
                        ),
                )
                .into_any_element(),
        )
    }
}