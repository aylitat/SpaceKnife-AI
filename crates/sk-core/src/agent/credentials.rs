//! LLM API key 的私有文件存取（docs/agent-plan.md §6）。
//!
//! 密钥不进普通设置项，避免明文落进 `settings.json` 或被 `settings.get` 下发前端。

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::paths::config_dir;

/// 磁盘上的格式；只有 api_key 一个字段。
#[derive(Serialize, Deserialize, Default)]
struct StoredKey {
    #[serde(default)]
    api_key: String,
}

/// 密钥文件路径（配置目录下的 agent.json）。
pub fn path() -> PathBuf {
    config_dir().join("agent.json")
}

/// 读取密钥；文件不存在或格式不对时返回 None。
pub fn read_key() -> Option<String> {
    let text = std::fs::read_to_string(path()).ok()?;
    let stored: StoredKey = serde_json::from_str(&text).ok()?;
    (!stored.api_key.is_empty()).then_some(stored.api_key)
}

/// 写入密钥：临时文件 + 重命名，Unix 上权限 0600。
pub fn write_key(key: &str) -> io::Result<()> {
    let target = path();
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = target.with_extension("tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    {
        use std::io::Write as _;
        let mut f = opts.open(&tmp)?;
        let data = serde_json::to_string(&StoredKey {
            api_key: key.to_owned(),
        })
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        f.write_all(data.as_bytes())?;
    }
    std::fs::rename(&tmp, &target)
}

/// 清除已保存的密钥。
pub fn clear_key() -> io::Result<()> {
    match std::fs::remove_file(path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
