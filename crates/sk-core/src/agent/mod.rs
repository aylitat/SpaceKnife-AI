//! Agent 工具层：把扫描结果与删除篮封装成 AI 可调用的一组工具（docs/agent-plan.md §4）。
//!
//! 本模块只依赖 `sk_store` / `sk_core`，不依赖协议与网络。权限边界在执行器里：
//! 工具注册表只有 8 个工具，其中唯一的写操作是 `basket_add`，删除执行类方法根本不注册。

pub mod credentials;
pub mod export;
pub mod llm;
pub mod ops;
pub mod tools;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::{Mutex, RwLock};
use sk_store::lookup::PathIndex;
use sk_store::snapshot::{self, SnapshotHeader};
use sk_store::Store;

use crate::ops::Basket;

pub use tools::{Tool, ToolError, ToolOutput, dispatch, schemas};

/// 一个已打开的快照，供工具层复用其节点表与路径索引。
pub struct ScanHandle {
    /// 对外暴露的扫描 id。
    pub id: String,
    /// 列式节点表的所有者。
    pub store: Store,
    /// 快照文件路径。
    pub source: PathBuf,
    /// 快照的创建时间（Unix 秒）。
    pub created_at: u64,
    /// 快照头里记录的扫描根（展示用路径字符串）。
    pub roots: Vec<String>,
    /// 路径→节点缓存；`PathIndex` 不是 Sync，放在 Mutex 内。
    pub index: Mutex<PathIndex>,
}

/// 一个快照的摘要（供 `list_snapshots` / `open_scan` 返回）。
#[derive(Clone, Debug, serde::Serialize)]
pub struct SnapshotInfo {
    /// 快照文件路径。
    pub path: String,
    /// 创建时间（Unix 秒）。
    pub created_at: u64,
    /// 扫描根列表。
    pub roots: Vec<String>,
    /// 节点数。
    pub node_count: u64,
    /// 快照格式版本。
    pub format: u32,
    /// 写入快照的应用版本。
    pub app_version: String,
    /// 文件字节数。
    pub bytes: u64,
}

/// 从快照头与文件元数据构造摘要。
fn info_of(path: &Path, header: &SnapshotHeader, bytes: u64) -> SnapshotInfo {
    SnapshotInfo {
        path: path.to_string_lossy().into_owned(),
        created_at: header.created_at,
        roots: header.roots.clone(),
        node_count: header.node_count,
        format: header.format,
        app_version: header.app_version.clone(),
        bytes,
    }
}

/// Agent 的运行时上下文：已打开的扫描 + 共享的删除篮。
pub struct AgentContext {
    /// scan_id → 扫描句柄。
    scans: RwLock<HashMap<String, Arc<ScanHandle>>>,
    /// 删除篮（与服务端其它入口共享同一实例）。
    basket: Arc<Basket>,
}

impl AgentContext {
    /// 创建上下文，自带一个空的删除篮。
    pub fn new() -> Self {
        Self::with_basket(Arc::new(Basket::new(None)))
    }

    /// 用给定的删除篮创建上下文。
    pub fn with_basket(basket: Arc<Basket>) -> Self {
        Self {
            scans: RwLock::new(HashMap::new()),
            basket,
        }
    }

    /// 返回共享的删除篮。
    pub fn basket(&self) -> Arc<Basket> {
        self.basket.clone()
    }

    /// 列出目录中的 `.sks` 快照，默认取 `snapshots_dir()`；按创建时间倒序。
    pub fn list_snapshots(&self, root: Option<&Path>) -> Result<Vec<SnapshotInfo>, ToolError> {
        let dir = root.map_or_else(crate::paths::snapshots_dir, PathBuf::from);
        let mut out = Vec::new();
        let entries = std::fs::read_dir(&dir)?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("sks") {
                continue;
            }
            let bytes = entry.metadata().map_or(0, |m| m.len());
            if let Ok(header) = snapshot::read_header(&path) {
                out.push(info_of(&path, &header, bytes));
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(out)
    }

    /// 打开一个快照，注册为 `id`（缺省用路径字符串），并返回摘要。
    pub fn open_scan(&self, path: &Path, id: Option<&str>) -> Result<SnapshotInfo, ToolError> {
        let (store, header) =
            snapshot::load(path).map_err(|e| ToolError::Snapshot(e.to_string()))?;
        let id = id.map_or_else(|| path.to_string_lossy().into_owned(), str::to_owned);
        let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
        let info = info_of(path, &header, bytes);
        let handle = Arc::new(ScanHandle {
            id: id.clone(),
            store,
            source: path.to_owned(),
            created_at: header.created_at,
            roots: header.roots.clone(),
            index: Mutex::new(PathIndex::new()),
        });
        self.scans.write().insert(id, handle);
        Ok(info)
    }

    /// 把一个已有的 `Store`（来自服务端的扫描）挂到上下文里，供工具层查询。
    pub fn attach_scan(&self, id: &str, store: Store, roots: Vec<String>) -> Arc<ScanHandle> {
        let handle = Arc::new(ScanHandle {
            id: id.to_owned(),
            store,
            source: PathBuf::new(),
            created_at: 0,
            roots,
            index: Mutex::new(PathIndex::new()),
        });
        self.scans.write().insert(id.to_owned(), handle.clone());
        handle
    }

    /// 取一个已打开的扫描句柄。
    pub fn get_scan(&self, id: &str) -> Option<Arc<ScanHandle>> {
        self.scans.read().get(id).cloned()
    }

    /// 关闭一个扫描（只释放内存，不影响磁盘上的快照）。
    pub fn close_scan(&self, id: &str) -> bool {
        self.scans.write().remove(id).is_some()
    }

    /// 当前 Unix 秒，供过滤式的「年龄」条件使用。
    pub fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    }
}

impl Default for AgentContext {
    fn default() -> Self {
        Self::new()
    }
}
