//! 聊天记录：整个局域网是一个"群"，所有消息写进同一个 JSONL。
//!
//! 早期版本是"每个对端一个文件"的单聊，这里保留了自动迁移：
//! 启动时把 `chats/<设备ID>.jsonl` 合并进 `chats/group.jsonl`，用户的历史不丢。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 群聊记录文件名。
const GROUP_FILE: &str = "group.jsonl";

/// 一条聊天消息（落盘格式，也是 UI 用的格式）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    /// 毫秒时间戳（Unix epoch）。
    pub at_ms: u64,
    /// true = 我发的，false = 别人发的。
    pub from_me: bool,
    pub text: String,
    /// 发送者的稳定设备 ID。
    #[serde(default)]
    pub peer_id: Uuid,
    /// 发送者当时的昵称。
    #[serde(default)]
    pub peer_name: String,
    /// 发送者头像底色 / 字符（群聊里按人头显示）。
    #[serde(default)]
    pub avatar_color: Option<u32>,
    #[serde(default)]
    pub avatar_glyph: Option<String>,
    /// 图片文件名（存放在聊天目录的 media/ 下）。
    #[serde(default)]
    pub image: Option<String>,
}

pub fn group_file(dir: &Path) -> PathBuf {
    dir.join(GROUP_FILE)
}

/// 聊天图片目录（聊天目录下的 `media/`）。
pub fn media_dir(dir: &Path) -> PathBuf {
    dir.join("media")
}

/// 保存一张收到的/要发的图片，返回文件名（相对 `media/`）。文件名带时间戳避免覆盖。
pub fn save_image(dir: &Path, original_name: &str, bytes: &[u8]) -> std::io::Result<String> {
    let media = media_dir(dir);
    std::fs::create_dir_all(&media)?;
    let ext = std::path::Path::new(original_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .filter(|ext| ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "png".to_string());
    let stamp = now_ms();
    for attempt in 0..1000 {
        let name = if attempt == 0 {
            format!("img-{stamp}.{ext}")
        } else {
            format!("img-{stamp}-{attempt}.{ext}")
        };
        let path = media.join(&name);
        if !path.exists() {
            std::fs::write(&path, bytes)?;
            return Ok(name);
        }
    }
    Err(std::io::Error::other("图片文件名冲突"))
}

/// 追加一条消息；目录不存在会自动创建。
pub fn append(dir: &Path, message: &ChatMessage) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let line = serde_json::to_string(message)
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(group_file(dir))?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    Ok(())
}

/// 读取全部群聊记录（按写入顺序）。损坏的行会被跳过。
pub fn load(dir: &Path) -> Vec<ChatMessage> {
    let Ok(text) = std::fs::read_to_string(group_file(dir)) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<ChatMessage>(line).ok())
        .collect()
}

/// 把旧版"一人一个文件"的单聊记录合并进群聊，返回合并的条数。
///
/// 合并成功后删掉旧文件（内容已经进群聊文件了），避免下次再导一遍。
pub fn migrate_per_peer(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut moved = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name == GROUP_FILE {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut lines: Vec<ChatMessage> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<ChatMessage>(line).ok())
            .collect();
        // 旧记录没有头像，按昵称补一个，群聊里显示才一致
        for message in &mut lines {
            if message.avatar_color.is_none() {
                message.avatar_color = Some(crate::util::avatar_color_for(&message.peer_name));
            }
            if message.avatar_glyph.is_none() {
                message.avatar_glyph = Some(crate::util::avatar_glyph_for(&message.peer_name));
            }
        }
        if lines.is_empty() {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        for message in &lines {
            if append(dir, message).is_err() {
                return moved;
            }
        }
        moved += lines.len();
        let _ = std::fs::remove_file(&path);
    }
    if moved > 0 {
        sort_file(dir);
    }
    moved
}

/// 合并后按时间排一次序，保证显示顺序正常。
fn sort_file(dir: &Path) {
    let mut messages = load(dir);
    messages.sort_by_key(|message| message.at_ms);
    let mut text = String::new();
    for message in &messages {
        if let Ok(line) = serde_json::to_string(message) {
            text.push_str(&line);
            text.push('\n');
        }
    }
    let _ = std::fs::write(group_file(dir), text);
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 把毫秒时间戳格式化成本地时间的 `HH:MM`。
pub fn format_time(at_ms: u64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(at_ms as i64).single() {
        Some(dt) => dt.format("%H:%M").to_string(),
        None => "--:--".to_string(),
    }
}

/// 本地时间 `MM-DD HH:MM`，用于跨天消息。
pub fn format_day_time(at_ms: u64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(at_ms as i64).single() {
        Some(dt) => dt.format("%m-%d %H:%M").to_string(),
        None => "--".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "peerbeam-chat-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn message(at: u64, from_me: bool, text: &str, peer: Uuid) -> ChatMessage {
        ChatMessage {
            at_ms: at,
            from_me,
            text: text.to_string(),
            peer_id: peer,
            peer_name: if from_me { "我".into() } else { "对端".into() },
            avatar_color: Some(0x4c8dff),
            avatar_glyph: Some("对".into()),
            image: None,
        }
    }

    #[test]
    fn group_append_and_load_roundtrip() {
        let dir = temp_dir("group");
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        append(&dir, &message(1000, true, "大家好啊", Uuid::nil())).unwrap();
        append(&dir, &message(2000, false, "你好", a)).unwrap();
        append(&dir, &message(3000, false, "在的", b)).unwrap();

        let loaded = load(&dir);
        assert_eq!(loaded.len(), 3, "所有人的消息都在同一个群里");
        assert_eq!(loaded[0].text, "大家好啊");
        assert_eq!(loaded[1].peer_id, a);
        assert_eq!(loaded[2].peer_id, b);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_old_per_peer_files() {
        let dir = temp_dir("migrate");
        let peer = Uuid::new_v4();
        // 手工造一份旧版单聊文件
        let old = serde_json::json!({
            "at_ms": 5000,
            "from_me": false,
            "text": "旧的单聊记录",
            "peer_id": peer,
            "peer_name": "老张"
        });
        std::fs::write(
            dir.join(format!("{peer}.jsonl")),
            format!("{old}\n"),
        )
        .unwrap();
        append(&dir, &message(9000, true, "新群里的话", Uuid::nil())).unwrap();

        let moved = migrate_per_peer(&dir);
        assert_eq!(moved, 1);
        let loaded = load(&dir);
        assert_eq!(loaded.len(), 2);
        // 按时间排序后，旧消息在前
        assert_eq!(loaded[0].text, "旧的单聊记录");
        assert_eq!(loaded[0].avatar_glyph.as_deref(), Some("老"));
        assert!(!dir.join(format!("{peer}.jsonl")).exists(), "旧文件应被清理");
        // 再迁移一次不应重复导入
        assert_eq!(migrate_per_peer(&dir), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn time_format_is_stable() {
        let text = format_time(1_700_000_000_000);
        assert_eq!(text.len(), 5, "HH:MM");
        assert_eq!(&text[2..3], ":");
    }
}
