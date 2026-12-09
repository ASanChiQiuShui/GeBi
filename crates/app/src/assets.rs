//! 聊天图片的资源加载器。
//!
//! GPUI 的 `img()` 不直接吃本地路径，而是走 `AssetSource`。
//! 这里把 "media/xxx.jpg" 解析到聊天目录下的 media/，图片改动后重启即可看到新的。

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use gpui::{AssetSource, Result, SharedString};

pub struct ChatAssets {
    dir: Arc<RwLock<PathBuf>>,
}

impl ChatAssets {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir: Arc::new(RwLock::new(dir)),
        }
    }

    /// 共享同一个目录句柄：用户在设置里改了聊天目录，这里也跟着变。
    pub fn handle(&self) -> Arc<RwLock<PathBuf>> {
        self.dir.clone()
    }
}

impl AssetSource for ChatAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let base = self
            .dir
            .read()
            .map(|dir| dir.clone())
            .unwrap_or_else(|_| PathBuf::from("."));
        let file = base.join(path);
        match std::fs::read(&file) {
            Ok(bytes) => Ok(Some(Cow::Owned(bytes))),
            Err(_) => Ok(None),
        }
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
