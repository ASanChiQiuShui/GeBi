//! Windows 窗口外观：圆角 + 减少动态效果检测。
//!
//! - Windows 11：DWM 圆角偏好（系统圆角，保留投影/吸附）。
//! - Windows 10：DWM 不支持，改用圆角剪裁区域（SetWindowRgn）。
//!
//! 窗口句柄不按标题查找（标题会被 gpui 延迟设置），而是枚举本进程的可见顶层窗口。

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const c_void, size: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRoundRectRgn(x1: i32, y1: i32, x2: i32, y2: i32, w: i32, h: i32) -> isize;
}

extern "system" {
    fn EnumWindows(callback: extern "system" fn(isize, isize) -> i32, param: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn SetWindowRgn(hwnd: isize, region: isize, redraw: i32) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, value: *mut c_void, update: u32) -> i32;
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
static FOUND: AtomicIsize = AtomicIsize::new(0);

extern "system" fn pick_window(hwnd: isize, _param: isize) -> i32 {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return 1;
        }
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w < 480 || h < 360 {
            return 1;
        }
        FOUND.store(hwnd, Ordering::Relaxed);
        0 // 找到就停止枚举
    }
}

fn find_main_window() -> isize {
    FOUND.store(0, Ordering::Relaxed);
    unsafe {
        EnumWindows(pick_window, 0);
    }
    FOUND.load(Ordering::Relaxed)
}

/// 给窗口套圆角，并持续跟随窗口尺寸变化（拉伸、最大化后仍保持圆角）。
pub fn apply_rounded_corners(_title: &str) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(move || {
            // 等窗口真正出现
            let mut hwnd = 0;
            for _ in 0..50 {
                std::thread::sleep(std::time::Duration::from_millis(150));
                hwnd = find_main_window();
                if hwnd != 0 {
                    break;
                }
            }
            if hwnd == 0 {
                return;
            }

            // Win11：交给系统画圆角
            let round: u32 = 2;
            unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &round as *const u32 as *const c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }

            // Win10 不做区域裁剪：SetWindowRgn 会让系统标题栏的拖动在某些驱动下失效，
            // 用户已确认接受直角，这里直接结束线程。
            if std::env::var_os("GEBI_ROUND_REGION").is_none() {
                return;
            }
            let mut last = (0i32, 0i32);
            loop {
                std::thread::sleep(std::time::Duration::from_millis(300));
                let mut rect = Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
                    // 句柄失效（换了窗口）就重新找
                    hwnd = find_main_window();
                    continue;
                }
                let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
                if w <= 0 || h <= 0 || (w, h) == last {
                    continue;
                }
                last = (w, h);
                unsafe {
                    let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, 48, 48);
                    if region != 0 {
                        SetWindowRgn(hwnd, region, 1);
                    }
                }
            }
        });
    });
}

/// 系统是否开启了"减少动态效果"。
pub fn reduce_motion() -> bool {
    static CACHED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHED.get_or_init(|| {
        let mut enabled: i32 = 1;
        let ok =
            unsafe { SystemParametersInfoW(0x1042, 0, &mut enabled as *mut i32 as *mut c_void, 0) };
        ok != 0 && enabled == 0
    })
}
