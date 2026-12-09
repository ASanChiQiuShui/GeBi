#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! 隔壁：Rust + GPUI 的局域网文件/文件夹互传（纯原生，无 WebView）。

mod app;
mod assets;
mod text_input;
mod theme;
mod ui;
mod win;

use gpui::prelude::*;
use gpui::{App, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

use peerbeam_core::profile::Profile;

fn main() {
    // 先读身份档案：聊天图片的资源加载器需要知道聊天目录
    let profile = Profile::load_or_create();
    profile.ensure_dirs();
    let chat_assets = assets::ChatAssets::new(profile.chat_dir.clone());
    let assets_dir = chat_assets.handle();

    Application::new()
        .with_assets(chat_assets)
        .run(move |cx: &mut App| {
            let boot = match app::Boot::start(profile, assets_dir) {
                Ok(boot) => boot,
                Err(err) => {
                    eprintln!("隔壁启动失败: {err:#}");
                    std::process::exit(1);
                }
            };

            let bounds = Bounds::centered(None, size(px(1180.0), px(820.0)), cx);
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitlebarOptions {
                            title: Some("隔壁 · 局域网互传".into()),
                            appears_transparent: false,
                            traffic_light_position: None,
                        }),
                        window_min_size: Some(size(px(980.0), px(640.0))),
                        app_id: Some("gebi".into()),
                        ..Default::default()
                    },
                    move |_window, cx| {
                        let view = cx.new(|cx| app::BeamApp::new(cx, boot));
                        // 实体建好后接线输入框回调（回调里要用 WeakEntity<BeamApp>）
                        view.update(cx, |app, cx| app.after_mount(cx));
                        view
                    },
                )
                .expect("无法创建主窗口");

            let _ = window;
            cx.activate(true);
        });
}
