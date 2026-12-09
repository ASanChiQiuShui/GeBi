//! 本地身份档案：设备 ID、昵称、头像、各类目录。
//!
//! 关键点：`device_id` 一旦生成就固定存在磁盘上，**局域网 IP 变化、重装网络、
//! 重启程序都不会改变身份**，所以别人看到的昵称、头像、聊天对象始终是同一个人。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

const PROFILE_FILE: &str = "profile.json";

/// 头像配色（索引到调色板）。
pub const AVATAR_COLORS: [u32; 8] = [
    0x4c8dff, // 蓝
    0x33c27f, // 绿
    0xf0b045, // 橙
    0xef5b5b, // 红
    0x9b7bff, // 紫
    0x2fc4c9, // 青
    0xff8ab5, // 粉
    0x8b96a8, // 灰
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    /// 稳定身份，创建后不再变化。
    pub device_id: Uuid,
    pub name: String,
    /// 头像底色（0xRRGGBB）。
    pub avatar_color: u32,
    /// 头像上的字符（通常取名字首字）。
    pub avatar_glyph: String,
    /// 默认接收目录。
    pub save_dir: PathBuf,
    /// 聊天记录目录（可改）。
    pub chat_dir: PathBuf,
}

impl Profile {
    /// 配置根目录：`%APPDATA%\隔壁`（Windows）或 `~/.config/gebi`。
    ///
    /// 可用环境变量 `PEERBEAM_CONFIG_DIR` 覆盖——同一台机器跑多个实例做测试，
    /// 或者把程序做成"绿色便携版"时很有用。
    pub fn config_dir() -> PathBuf {
        if let Ok(custom) = std::env::var("PEERBEAM_CONFIG_DIR") {
            if !custom.trim().is_empty() {
                return PathBuf::from(custom);
            }
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                let base = PathBuf::from(appdata);
                let named = base.join("隔壁");
                // 以前用过 PeerBeam、GeBi 这两个目录，档案还在的话搬到「隔壁」下面
                if !named.exists() {
                    for old in ["GeBi", "PeerBeam"] {
                        let old_dir = base.join(old);
                        if old_dir.exists() {
                            let _ = std::fs::rename(&old_dir, &named);
                            break;
                        }
                    }
                }
                return named;
            }
        }
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("gebi");
            }
        }
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        home.join(".config").join("gebi")
    }

    pub fn profile_path() -> PathBuf {
        Self::config_dir().join(PROFILE_FILE)
    }

    /// 读取档案；不存在或损坏就生成一份新的。
    pub fn load_or_create() -> Self {
        if let Ok(text) = std::fs::read_to_string(Self::profile_path()) {
            if let Ok(mut profile) = serde_json::from_str::<Profile>(&text) {
                profile.normalize();
                let _ = profile.save();
                return profile;
            }
        }
        let profile = Profile::fresh();
        let _ = std::fs::create_dir_all(Self::config_dir());
        let _ = profile.save();
        profile
    }

    fn fresh() -> Self {
        let name = crate::util::default_device_name();
        Self {
            device_id: Uuid::new_v4(),
            avatar_color: crate::util::avatar_color_for(&name),
            avatar_glyph: crate::util::avatar_glyph_for(&name),
            name,
            save_dir: crate::util::default_save_dir(),
            chat_dir: Self::config_dir().join("chats"),
        }
    }

    fn normalize(&mut self) {
        if self.name.trim().is_empty() {
            self.name = crate::util::default_device_name();
        }
        self.name = self.name.trim().to_string();
        if self.avatar_glyph.trim().is_empty() {
            self.avatar_glyph = crate::util::avatar_glyph_for(&self.name);
        }
        self.avatar_glyph = truncate_glyph(&self.avatar_glyph);
        if self.save_dir.as_os_str().is_empty() {
            self.save_dir = crate::util::default_save_dir();
        }
        if self.chat_dir.as_os_str().is_empty() {
            self.chat_dir = Self::config_dir().join("chats");
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let dir = Self::config_dir();
        std::fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        // 先写临时文件再改名，避免写一半断电把档案弄坏
        let tmp = dir.join("profile.json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, Self::profile_path())?;
        Ok(())
    }

    pub fn set_name(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed == self.name {
            return false;
        }
        // 头像字符如果是"自动取首字"来的，改名时跟着换；用户自定义过的就保留
        let auto_glyph = crate::util::avatar_glyph_for(&self.name);
        let was_auto = self.avatar_glyph.trim() == auto_glyph;
        self.name = trimmed.to_string();
        if was_auto || self.avatar_glyph.trim().is_empty() {
            self.avatar_glyph = crate::util::avatar_glyph_for(&self.name);
        }
        true
    }

    pub fn set_avatar(&mut self, color: u32, glyph: &str) {
        self.avatar_color = color;
        self.avatar_glyph = truncate_glyph(glyph);
    }

    pub fn set_save_dir(&mut self, dir: PathBuf) {
        self.save_dir = dir;
    }

    /// 改聊天记录目录；会把旧目录里的记录复制过去（不删原件）。
    pub fn set_chat_dir(&mut self, dir: PathBuf) {
        if dir == self.chat_dir {
            return;
        }
        if let (Ok(entries), true) = (std::fs::read_dir(&self.chat_dir), dir.is_dir()) {
            for entry in entries.flatten() {
                let target = dir.join(entry.file_name());
                if !target.exists() {
                    let _ = std::fs::copy(entry.path(), &target);
                }
            }
        }
        self.chat_dir = dir;
    }

    pub fn ensure_dirs(&self) {
        let _ = std::fs::create_dir_all(&self.save_dir);
        let _ = std::fs::create_dir_all(&self.chat_dir);
    }
}

/// 头像字符最多 2 个 char，避免撑破圆形。
fn truncate_glyph(glyph: &str) -> String {
    let trimmed = glyph.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.chars().take(2).collect()
}

/// 供 UI 预览：把 0xRRGGBB 转成元组。
pub fn rgb_tuple(color: u32) -> (u8, u8, u8) {
    (
        ((color >> 16) & 0xff) as u8,
        ((color >> 8) & 0xff) as u8,
        (color & 0xff) as u8,
    )
}

/// 判断目录是否可写（用于"改聊天目录"时的即时校验）。
pub fn dir_is_writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".peerbeam_write_test");
    match std::fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_is_trimmed_to_two_chars() {
        assert_eq!(truncate_glyph(" 阿 "), "阿");
        assert_eq!(truncate_glyph("AB"), "AB");
        assert_eq!(truncate_glyph("ABC"), "AB");
        assert_eq!(truncate_glyph(""), "");
    }

    #[test]
    fn rename_keeps_identity() {
        let mut profile = Profile {
            device_id: Uuid::new_v4(),
            name: "旧名字".into(),
            avatar_color: AVATAR_COLORS[0],
            avatar_glyph: "旧".into(),
            save_dir: PathBuf::from("x"),
            chat_dir: PathBuf::from("y"),
        };
        let id = profile.device_id;
        assert!(profile.set_name("新名字"));
        assert_eq!(profile.name, "新名字");
        assert_eq!(profile.device_id, id, "改名不能改身份");
        assert!(!profile.set_name("  "), "空名字应被忽略");
    }

    #[test]
    fn color_conversion() {
        assert_eq!(rgb_tuple(0x12_34_56), (0x12, 0x34, 0x56));
    }
}
