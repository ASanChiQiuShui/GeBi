//! 把图标和版本信息嵌进 exe（Windows 资源）。
//!
//! 只影响 Windows 目标；找不到资源编译器时只打印警告，不阻断构建。

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/peerbeam.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let mut resource = winresource::WindowsResource::new();
    // 必须是绝对路径：rc.exe 的工作目录是 OUT_DIR，相对路径会找不到
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let icon = Path::new(&manifest_dir).join("assets").join("peerbeam.ico");
    if icon.is_file() {
        resource.set_icon(&icon.to_string_lossy());
    } else {
        println!("cargo:warning=找不到图标文件 {}", icon.display());
    }
    resource.set("ProductName", "隔壁");
    resource.set("FileDescription", "隔壁 局域网文件互传");
    resource.set("CompanyName", "隔壁");
    resource.set("LegalCopyright", "MIT License");
    resource.set("OriginalFilename", "隔壁.exe");
    resource.set("FileVersion", &version);
    resource.set("ProductVersion", &version);

    // 默认走注册表找 rc.exe；有的机器注册表里没有，就自己扫 SDK 目录
    if let Some(bin) = find_rc_bin() {
        resource.set_toolkit_path(&bin);
    }

    if let Err(err) = resource.compile() {
        println!("cargo:warning=资源编译失败（exe 仍可运行，只是没有图标/版本信息）: {err}");
    }
}

/// 找 `...\Windows Kits\10\bin\<版本>\x64\rc.exe`，返回它所在的目录。
fn find_rc_bin() -> Option<String> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("WindowsSdkDir") {
        roots.push(PathBuf::from(dir));
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10"));

    for root in roots {
        let bin = root.join("bin");
        let Ok(entries) = std::fs::read_dir(&bin) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        versions.sort();
        for version_dir in versions.iter().rev() {
            let candidate = version_dir.join("x64").join("rc.exe");
            if candidate.is_file() {
                if let Some(parent) = candidate.parent() {
                    return Some(parent.to_string_lossy().to_string());
                }
            }
        }
    }
    let _ = Path::new("");
    None
}
