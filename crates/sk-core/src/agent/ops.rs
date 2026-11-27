//! 8 个工具的具体实现（docs/agent-plan.md §4）。
//! 全部是同步函数：读操作拿 `store.read()` 的守卫，写操作只有 `basket_add`。

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use sk_store::{NodeId, Nodes};

use super::tools::{ToolError, ToolOutput};
use super::{AgentContext, ScanHandle};

/// 取必填字符串参数。
fn s(args: &Value, key: &str) -> Result<String, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| ToolError::MissingArg(key.into()))
}

/// 取可选字符串参数（缺省值）。
fn opt_s(args: &Value, key: &str, default: &str) -> String {
    args.get(key)
        .and_then(Value::as_str)
        .map_or_else(|| default.into(), str::to_owned)
}

/// 取可选整数参数（缺省值）。
fn opt_u(args: &Value, key: &str, default: u64) -> u64 {
    args.get(key).and_then(Value::as_u64).unwrap_or(default)
}

/// 取 `scan_id` 对应的已打开扫描。
fn scan(ctx: &AgentContext, args: &Value) -> Result<Arc<ScanHandle>, ToolError> {
    let id = s(args, "scan_id")?;
    ctx.get_scan(&id).ok_or_else(|| ToolError::UnknownScan(id))
}

/// 定位节点：优先 `node`，否则用 `path`（经路径索引）。
fn resolve(handle: &ScanHandle, args: &Value) -> Result<NodeId, ToolError> {
    if let Some(n) = args.get("node").and_then(Value::as_u64) {
        let id = u32::try_from(n).map_err(|_| ToolError::BadArg("node too large".into()))?;
        if id as usize >= handle.store.read().len() {
            return Err(ToolError::BadNode(id));
        }
        return Ok(id);
    }
    let path = s(args, "path")?;
    let view = handle.store.read();
    let (found, _) = handle.index.lock().locate(&view, path.as_bytes());
    found.ok_or_else(|| ToolError::BadArg(format!("path not in scan: {path}")))
}

/// 把一个节点转成工具输出用的通用结构。
fn node_info(view: &Nodes, id: NodeId) -> Value {
    let (size, alloc) = view.effective_size(id);
    json!({
        "id": id,
        "name": view.name(id),
        "path": view.path_lossy(id),
        "kind": format!("{:?}", view.kind(id)),
        "size": size,
        "alloc": alloc,
        "tot_size": view.tot_size(id),
        "tot_alloc": view.tot_alloc(id),
        "files": view.tot_files(id),
        "dirs": view.tot_dirs(id),
        "depth": view.depth(id),
        "mtime": view.mtime(id),
    })
}

/// 列出可用快照；`root` 可选。
pub fn list_snapshots(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let root = args
        .get("root")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    Ok(json!(ctx.list_snapshots(root.as_deref())?))
}

/// 打开快照并注册 scan_id。
pub fn open_scan(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let path = s(args, "path")?;
    Ok(json!(ctx.open_scan(&PathBuf::from(&path), None)?))
}

/// 扫描总量与各根分解。
pub fn scan_summary(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let handle = scan(ctx, args)?;
    let view = handle.store.read();
    let mut files = 0i64;
    let mut dirs = 0i64;
    let mut size = 0i64;
    let mut alloc = 0i64;
    let mut roots = Vec::new();
    for root in view.roots() {
        let (s, a) = view.effective_size(root);
        let f = i64::from(view.tot_files(root));
        let d = i64::from(view.tot_dirs(root));
        files += f;
        dirs += d;
        size += s;
        alloc += a;
        roots.push(json!({
            "path": view.path_lossy(root), "size": s, "alloc": a, "files": f, "dirs": d
        }));
    }
    Ok(json!({
        "scan_id": handle.id,
        "node_count": view.len(),
        "total": {"files": files, "dirs": dirs, "size": size, "alloc": alloc},
        "roots": roots,
    }))
}

/// 分页浏览文件夹子项；缺省从每个扫描根开始。
pub fn browse_children(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let handle = scan(ctx, args)?;
    let view = handle.store.read();
    let folder = if args.get("node").is_some() || args.get("path").is_some() {
        resolve(&handle, args)?
    } else {
        // 缺省给第一个扫描根的子项（通常是盘符下的顶层文件夹）
        view.roots().next().ok_or_else(|| ToolError::BadArg("empty scan".into()))?
    };
    let mut ids: Vec<NodeId> = view.children(folder).collect();
    if opt_s(args, "sort", "size") == "name" {
        ids.sort_by(|a, b| view.name(*a).to_lowercase().cmp(&view.name(*b).to_lowercase()));
    } else {
        ids.sort_by(|a, b| view.effective_size(*b).1.cmp(&view.effective_size(*a).1));
    }
    let total = ids.len();
    let offset = opt_u(args, "offset", 0) as usize;
    let limit = opt_u(args, "limit", 50).min(500) as usize;
    let items: Vec<Value> = ids
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|id| node_info(&view, id))
        .collect();
    Ok(json!({"parent": node_info(&view, folder), "total": total, "items": items}))
}

/// 用 SKF 过滤式找文件；命中集合来自项目现成的过滤引擎。
pub fn find_files(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let handle = scan(ctx, args)?;
    let text = s(args, "filter")?;
    let parsed = sk_protocol::filter_syntax::parse(&text, None, None);
    let normal = parsed
        .normal
        .filter(|n| !n.is_empty())
        .ok_or_else(|| ToolError::BadArg(format!("invalid or empty filter: {text}")))?;
    let view = handle.store.read();
    let filter_ctx = crate::filter::FilterContext {
        now: AgentContext::now(),
        classes: crate::filter::ClassMap::active(),
        folder_classes: None,
        tags: None,
        names: None,
    };
    let result = crate::filter::evaluate(&view, &normal, &filter_ctx);
    let mut ids: Vec<NodeId> = (0..result.matched.len())
        .filter(|&i| result.matched[i])
        .map(|i| i as NodeId)
        .collect();
    ids.sort_by(|a, b| view.effective_size(*b).1.cmp(&view.effective_size(*a).1));
    let (files, alloc, size) = result.totals(0);
    let offset = opt_u(args, "offset", 0) as usize;
    let limit = opt_u(args, "limit", 50).min(500) as usize;
    let items: Vec<Value> = ids
        .iter()
        .skip(offset)
        .take(limit)
        .map(|&id| node_info(&view, id))
        .collect();
    Ok(json!({
        "filter": text, "total": ids.len(), "files": files, "alloc": alloc, "size": size,
        "items": items,
    }))
}

/// 按绝对路径定位节点，附直接子项预览。
pub fn find_by_path(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let handle = scan(ctx, args)?;
    let id = resolve(&handle, args)?;
    let view = handle.store.read();
    let children: Vec<Value> = view
        .children(id)
        .take(20)
        .map(|c| node_info(&view, c))
        .collect();
    Ok(json!({"node": node_info(&view, id), "children": children}))
}

/// 节点详情：现成的分类、标签与 insights 理由。
pub fn inspect_node(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let handle = scan(ctx, args)?;
    let id = resolve(&handle, args)?;
    let view = handle.store.read();
    let mut info = node_info(&view, id);

    // 分类：用活跃的类表（含用户自定义类），按扩展名取第一个归属类。
    let map = crate::filter::ClassMap::active();
    let ext = view
        .name(id)
        .rsplit_once('.')
        .map_or_else(String::new, |(_, e)| e.to_lowercase());
    let class = map.classes().get(map.color_class(&ext));
    info["class_id"] = json!(class.map_or_else(|| "other".into(), |c| c.id.clone()));
    info["class_name"] = json!(class.map_or_else(|| "其他".into(), |c| c.name.clone()));

    // 标签：调用方可传 tags_file 读取持久化标签；不传则视为无标签。
    let tag = args
        .get("tags_file")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .map(|f| crate::view::tags::TagStore::new(Some(f)))
        .and_then(|mut t| t.of(&view, id).map(|c| c.as_str().to_owned()));
    info["tag"] = json!(tag);

    // 理由：insights 规则给出 title/reason/note/cleanup/command；command 只展示不执行。
    let insight = crate::insights::match_node(&view, id, None).map(|i| {
        json!({
            "rule": i.rule, "title": i.title, "reason": i.reason, "note": i.note,
            "kind": i.kind.as_str(), "cleanup": i.cleanup.as_str(), "command": i.command,
            "app": i.app, "path": i.path, "inside": i.inside,
        })
    });
    info["insight"] = json!(insight);
    Ok(info)
}

/// 对比两个快照，列出增长最多的项（只读，进程内计算，不碰删除篮）。
pub fn compare_growth(_ctx: &AgentContext, args: &Value) -> ToolOutput {
    use crate::diff::{self, CompareOptions, Direction, DOMINANT, MINOR};

    let base = s(args, "base")?;
    let target = s(args, "target")?;
    let limit = opt_u(args, "limit", 15).min(200) as usize;

    let base_path = PathBuf::from(&base);
    let target_path = PathBuf::from(&target);
    let (base_store, _) = sk_store::snapshot::load(&base_path)
        .map_err(|e| ToolError::Snapshot(format!("base: {e}")))?;
    let (target_store, _) = sk_store::snapshot::load(&target_path)
        .map_err(|e| ToolError::Snapshot(format!("target: {e}")))?;

    let base_view = base_store.read();
    let target_view = target_store.read();
    let tree = diff::compare_with(&base_view, &target_view, CompareOptions::default())
        .map_err(|e| ToolError::BadArg(format!("对比失败: {e}")))?;
    // scope=0、amount=None：全局增长项，按增长量降序。
    let changes = tree.changes(Direction::Grow, limit, 0, None, DOMINANT, MINOR);

    let rules = crate::insights::active_rules();
    let items: Vec<Value> = changes
        .iter()
        .map(|c| {
            let reason = rules
                .match_path(&c.path, c.kind, Some(c.target_alloc), None)
                .map(|i| i.reason)
                .unwrap_or_default();
            json!({
                "path": c.path,
                "kind": format!("{:?}", c.kind).to_lowercase(),
                "status": format!("{:?}", c.status).to_lowercase(),
                "growth": c.amount,
                "delta": c.delta,
                "base_alloc": c.base_alloc,
                "target_alloc": c.target_alloc,
                "base_size": c.base_size,
                "target_size": c.target_size,
                "members": c.members,
                "reason": reason,
            })
        })
        .collect();
    let total_growth: i64 = changes.iter().map(|c| c.amount).sum();
    Ok(json!({
        "base": base,
        "target": target,
        "total_growth": total_growth,
        "count": items.len(),
        "items": items,
    }))
}

/// 查看删除篮里已暂存的项（只读，不改变任何文件）。
pub fn basket_view(ctx: &AgentContext, _args: &Value) -> ToolOutput {
    let basket = ctx.basket();
    let items: Vec<Value> = basket
        .items()
        .iter()
        .map(|i| {
            json!({
                "id": i.id,
                "path": i.path,
                "name": i.name,
                "kind": format!("{:?}", i.kind).to_lowercase(),
                "size": i.size,
                "alloc": i.alloc,
                "files": i.files,
                "dirs": i.dirs,
                "volume": i.volume,
                "status": format!("{:?}", i.status).to_lowercase(),
                "note": i.note,
                "rev": i.rev,
            })
        })
        .collect();
    let freeable: i64 = basket.freeable().values().sum();
    Ok(json!({
        "count": items.len(),
        "freeable": freeable,
        "items": items,
    }))
}

/// 唯一的写操作：把节点放入删除篮（不执行删除）。
pub fn basket_add(ctx: &AgentContext, args: &Value) -> ToolOutput {
    let handle = scan(ctx, args)?;
    let nodes = args
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::MissingArg("nodes".into()))?;
    let mut ids = Vec::with_capacity(nodes.len());
    for n in nodes {
        let raw = n.as_u64().ok_or_else(|| ToolError::BadArg("nodes must be integers".into()))?;
        let id = u32::try_from(raw).map_err(|_| ToolError::BadArg("node too large".into()))?;
        ids.push(i64::from(id));
    }
    // 节点编号在树重新编号后会失效：传了 generation 就先校验。
    if let Some(g) = args.get("generation").and_then(Value::as_u64)
        && g != handle.store.generation()
    {
        return Err(ToolError::BadArg("stale generation".into()));
    }
    let view = handle.store.read();
    let result = ctx
        .basket()
        .add(&view, &handle.id, &ids, None)
        .map_err(|e| ToolError::BadArg(e.to_string()))?;
    Ok(json!({
        "added": result.added,
        "merged": result.merged.iter().map(|m| json!({"path": m.path, "into": m.into})).collect::<Vec<_>>(),
        "absorbed": result.absorbed,
        "refused": result.refused.iter().map(|r| json!({"path": r.path, "reason": r.reason})).collect::<Vec<_>>(),
    }))
}
