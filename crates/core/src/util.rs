//! 小工具：人类可读的尺寸、本机地址、安全路径拼接等。

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

/// 1536 -> "1.5 KB"
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// 字节/秒 -> "12.3 MB/s"
pub fn human_speed(bytes_per_sec: f64) -> String {
    format!("{}/s", human_size(bytes_per_sec.max(0.0) as u64))
}

/// 本机所有非回环 IPv4 地址，`primary_first` 会把最常见的私有网段排前面。
pub fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut addrs = Vec::new();
    if let Ok(interfaces) = if_addrs::get_if_addrs() {
        for iface in interfaces {
            if iface.is_loopback() {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                if !v4.ip.is_link_local() && !v4.ip.is_unspecified() {
                    addrs.push(v4.ip);
                }
            }
        }
    }
    addrs.sort_by_key(|ip| (!is_private(ip), ip.octets()));
    addrs.dedup();
    addrs
}

pub fn is_private(ip: &Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// 展示用的"本机地址"，找不到时给 127.0.0.1。
pub fn display_address() -> String {
    local_ipv4()
        .first()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

/// 主机名，取不到时给一个温和的默认值。
///
/// 可用环境变量 `PEERBEAM_NAME` 覆盖（同一台机器跑多个实例做演示时很有用）。
pub fn default_device_name() -> String {
    if let Ok(name) = std::env::var("PEERBEAM_NAME") {
        let name = name.trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    for key in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(name) = std::env::var(key) {
            let name = name.trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
    }
    "我的电脑".to_string()
}

/// 默认接收目录：`<用户目录>/Downloads/隔壁`（不存在则退回用户目录）。
pub fn default_save_dir() -> PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    let downloads = home.join("Downloads");
    let base = if downloads.is_dir() { downloads } else { home };
    let dir = base.join("隔壁");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 把相对路径安全地拼到目标目录下，拒绝 `..`、绝对路径、盘符与空段。
///
/// 这是接收侧最关键的一道防线：对端可以发来任意字符串。
pub fn safe_join(base: &Path, relative: &str) -> Option<PathBuf> {
    if relative.len() > 4096 {
        return None;
    }
    let mut out = base.to_path_buf();
    let mut pushed = 0usize;
    for part in relative.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        // Windows 上 `C:` 之类的盘符段、以及 NTFS 备用数据流 "a:b"
        if part.contains(':') || part.contains('\0') {
            return None;
        }
        out.push(part);
        pushed += 1;
    }
    if pushed == 0 {
        return None;
    }
    Some(out)
}

/// 哈希摘要的十六进制表示。
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// 只显示文件名，路径太长时截断前面。
pub fn short_name(path: &str) -> String {
    const MAX: usize = 48;
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= MAX {
        return path.to_string();
    }
    let tail: String = chars[chars.len() - (MAX - 1)..].iter().collect();
    format!("…{tail}")
}

/// 从环境变量读端口，读不到或格式不对就用默认值。
pub fn env_u16(key: &str, default: u16) -> u16 {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| *port > 0)
        .unwrap_or(default)
}

/// 头像上的字符：取昵称第一个字（英文转大写）。
pub fn avatar_glyph_for(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".to_string())
}

/// 根据昵称算一个稳定的头像底色（同一个名字永远是同一个颜色）。
pub fn avatar_color_for(name: &str) -> u32 {
    let mut hash: u32 = 2166136261;
    for byte in name.trim().bytes() {
        hash ^= byte as u32;
        hash = hash.wrapping_mul(16777619);
    }
    crate::profile::AVATAR_COLORS[(hash as usize) % crate::profile::AVATAR_COLORS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1024), "1.0 KB");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn joins_only_inside_base() {
        let base = Path::new("D:/recv");
        assert_eq!(
            safe_join(base, "a/b.txt"),
            Some(PathBuf::from("D:/recv/a/b.txt"))
        );
        assert_eq!(safe_join(base, "../evil.txt"), None);
        assert_eq!(safe_join(base, "a/../../evil.txt"), None);
        assert_eq!(safe_join(base, "C:/Windows/evil.txt"), None);
        assert_eq!(safe_join(base, ""), None);
    }

    #[test]
    fn hex_matches() {
        assert_eq!(to_hex(&[0x00, 0x0f, 0xff]), "000fff");
    }

    #[test]
    fn avatar_helpers() {
        assert_eq!(avatar_glyph_for("alice"), "A");
        assert_eq!(avatar_glyph_for("张三"), "张");
        assert_eq!(avatar_glyph_for("   "), "?");
        // 同名同色、换名换色（大概率）
        assert_eq!(avatar_color_for("张三"), avatar_color_for("张三"));
        assert_ne!(avatar_color_for("张三"), avatar_color_for("李四"));
    }
}
