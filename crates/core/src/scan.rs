//! 把用户挑选的文件/文件夹展开成可传输的条目清单。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::protocol::ItemMeta;

/// 本地待发条目：线上只传 `meta`，发送时用 `abs` 打开文件。
#[derive(Clone, Debug)]
pub struct LocalItem {
    pub meta: ItemMeta,
    pub abs: PathBuf,
}

/// 一次扫描的结果。
#[derive(Clone, Debug, Default)]
pub struct ScanOutcome {
    pub items: Vec<LocalItem>,
    /// 用户实际挑选的根路径（用于界面展示）。
    pub roots: Vec<PathBuf>,
    pub total_bytes: u64,
    pub total_files: u32,
    pub warnings: Vec<String>,
}

impl ScanOutcome {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 顶层名字，用于"已选 2 个文件夹 / 3 个文件"这类展示。
    pub fn top_level_names(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|item| !item.meta.path.contains('/'))
            .map(|item| item.meta.path.clone())
            .collect()
    }
}

/// 递归展开挑选的路径。符号链接会被跳过（避免环与越界），读取失败的条目记入 warnings。
pub fn scan_paths(roots: &[PathBuf]) -> ScanOutcome {
    let mut outcome = ScanOutcome {
        roots: roots.to_vec(),
        ..Default::default()
    };
    let mut used_names: HashSet<String> = HashSet::new();

    for root in roots {
        let meta = match std::fs::symlink_metadata(root) {
            Ok(meta) => meta,
            Err(err) => {
                outcome
                    .warnings
                    .push(format!("无法读取 {}: {err}", root.display()));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            outcome
                .warnings
                .push(format!("跳过符号链接 {}", root.display()));
            continue;
        }

        let mut name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "item".to_string());
        name = sanitize_component(&name);
        // 两个不同目录下的同名根，加后缀避免在接收端互相覆盖
        if !used_names.insert(name.clone()) {
            let mut n = 2;
            loop {
                let candidate = format!("{name} ({n})");
                if used_names.insert(candidate.clone()) {
                    name = candidate;
                    break;
                }
                n += 1;
            }
        }

        if meta.is_dir() {
            outcome.items.push(LocalItem {
                meta: ItemMeta {
                    path: name.clone(),
                    size: 0,
                    is_dir: true,
                },
                abs: root.clone(),
            });
            walk_dir(root, &name, 0, &mut outcome);
        } else if meta.is_file() {
            outcome.items.push(LocalItem {
                meta: ItemMeta {
                    path: name,
                    size: meta.len(),
                    is_dir: false,
                },
                abs: root.clone(),
            });
        } else {
            outcome
                .warnings
                .push(format!("跳过特殊文件 {}", root.display()));
        }
    }

    sort_items(&mut outcome.items);
    outcome.total_bytes = outcome
        .items
        .iter()
        .filter(|item| !item.meta.is_dir)
        .map(|item| item.meta.size)
        .sum();
    outcome.total_files = outcome
        .items
        .iter()
        .filter(|item| !item.meta.is_dir)
        .count() as u32;
    outcome
}

fn walk_dir(dir: &Path, rel_prefix: &str, depth: usize, outcome: &mut ScanOutcome) {
    if depth > 64 {
        outcome
            .warnings
            .push(format!("目录层级过深，已跳过 {}", dir.display()));
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            outcome
                .warnings
                .push(format!("无法读取目录 {}: {err}", dir.display()));
            return;
        }
    };
    let mut names: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    names.sort_by_key(|entry| entry.file_name());

    for entry in names {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(t) => t,
            Err(err) => {
                outcome
                    .warnings
                    .push(format!("无法读取 {}: {err}", path.display()));
                continue;
            }
        };
        if file_type.is_symlink() {
            outcome
                .warnings
                .push(format!("跳过符号链接 {}", path.display()));
            continue;
        }
        let name = sanitize_component(&entry.file_name().to_string_lossy());
        let rel = format!("{rel_prefix}/{name}");
        if file_type.is_dir() {
            outcome.items.push(LocalItem {
                meta: ItemMeta {
                    path: rel.clone(),
                    size: 0,
                    is_dir: true,
                },
                abs: path.clone(),
            });
            walk_dir(&path, &rel, depth + 1, outcome);
        } else if file_type.is_file() {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            outcome.items.push(LocalItem {
                meta: ItemMeta {
                    path: rel,
                    size,
                    is_dir: false,
                },
                abs: path,
            });
        }
    }
}

/// 按 `/` 分段排序，保证父目录一定排在子项之前。
fn sort_items(items: &mut [LocalItem]) {
    items.sort_by(|a, b| {
        let a_parts: Vec<&str> = a.meta.path.split('/').collect();
        let b_parts: Vec<&str> = b.meta.path.split('/').collect();
        a_parts.cmp(&b_parts)
    });
}

fn sanitize_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '/' || c == '\\' || c == ':' { '_' } else { c })
        .collect();
    if cleaned.is_empty() {
        "item".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "peerbeam-test-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scans_nested_folder() {
        let root = temp_root("scan");
        fs::create_dir_all(root.join("album/2024")).unwrap();
        fs::write(root.join("album/a.txt"), b"hello").unwrap();
        fs::write(root.join("album/2024/b.bin"), vec![0u8; 1024]).unwrap();

        let outcome = scan_paths(&[root.join("album")]);
        assert_eq!(outcome.total_files, 2);
        assert_eq!(outcome.total_bytes, 5 + 1024);
        let paths: Vec<String> = outcome
            .items
            .iter()
            .map(|item| item.meta.path.clone())
            .collect();
        assert_eq!(
            paths,
            vec![
                "album",
                "album/2024",
                "album/2024/b.bin",
                "album/a.txt"
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn dedups_top_level_names() {
        let root = temp_root("dedupe");
        fs::create_dir_all(root.join("one/photos")).unwrap();
        fs::create_dir_all(root.join("two/photos")).unwrap();
        fs::write(root.join("one/photos/x.jpg"), b"x").unwrap();
        fs::write(root.join("two/photos/y.jpg"), b"y").unwrap();

        let outcome = scan_paths(&[root.join("one/photos"), root.join("two/photos")]);
        let tops = outcome.top_level_names();
        assert_eq!(tops, vec!["photos".to_string(), "photos (2)".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }
}
