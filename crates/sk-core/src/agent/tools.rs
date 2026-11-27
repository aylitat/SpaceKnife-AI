//! 工具定义：工具名、LLM function-calling schema 与白名单执行器（docs/agent-plan.md §4、§7）。

use serde_json::{json, Value};

use super::AgentContext;

/// 工具层错误。
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    /// 调用了注册表之外的工具。
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    /// scan_id 没有对应的已打开扫描。
    #[error("unknown scan: {0}")]
    UnknownScan(String),
    /// 缺少必填参数。
    #[error("missing argument: {0}")]
    MissingArg(String),
    /// 参数类型或取值不合法。
    #[error("bad argument: {0}")]
    BadArg(String),
    /// 节点 id 越界。
    #[error("node out of range: {0}")]
    BadNode(u32),
    /// 文件系统错误。
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// 快照读写错误。
    #[error("snapshot error: {0}")]
    Snapshot(String),
}

/// 单个工具调用的结果。
pub type ToolOutput = Result<Value, ToolError>;

/// AI 可调用的全部工具；顺序即提示词中的顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// 列出可用快照。
    ListSnapshots,
    /// 打开一个快照。
    OpenScan,
    /// 扫描总量与各根分解。
    ScanSummary,
    /// 分页浏览文件夹的子项。
    BrowseChildren,
    /// 用 SKF 过滤式找文件。
    FindFiles,
    /// 按绝对路径定位节点。
    FindByPath,
    /// 节点详情：分类、标签、insights 理由。
    InspectNode,
    /// 查看删除篮里已暂存的内容（只读）。
    BasketView,
    /// 对比两个快照，列出增长最多的项（只读）。
    CompareGrowth,
    /// 唯一的写操作：把节点放入删除篮。
    BasketAdd,
}

impl Tool {
    /// 注册表中的全部工具。
    pub const ALL: [Tool; 10] = [
        Tool::ListSnapshots,
        Tool::OpenScan,
        Tool::ScanSummary,
        Tool::BrowseChildren,
        Tool::FindFiles,
        Tool::FindByPath,
        Tool::InspectNode,
        Tool::BasketView,
        Tool::CompareGrowth,
        Tool::BasketAdd,
    ];

    /// 工具名（LLM function calling 的 name）。
    pub fn name(self) -> &'static str {
        match self {
            Tool::ListSnapshots => "list_snapshots",
            Tool::OpenScan => "open_scan",
            Tool::ScanSummary => "scan_summary",
            Tool::BrowseChildren => "browse_children",
            Tool::FindFiles => "find_files",
            Tool::FindByPath => "find_by_path",
            Tool::InspectNode => "inspect_node",
            Tool::BasketView => "basket_view",
            Tool::CompareGrowth => "compare_growth",
            Tool::BasketAdd => "basket_add",
        }
    }

    /// 从工具名解析；注册表之外的名字返回 None。
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    /// 是否写工具（只有 `basket_add`）。
    pub fn is_write(self) -> bool {
        matches!(self, Tool::BasketAdd)
    }

    /// OpenAI 兼容的 function schema（不含外层的 `type: function`）。
    pub fn schema(self) -> Value {
        match self {
            Tool::ListSnapshots => json!({
                "name": self.name(),
                "description": "列出可分析的 .sks 快照，含创建时间、扫描根、节点数。",
                "parameters": {"type":"object","properties":{"root":{"type":"string","description":"可选的快照目录，缺省为应用数据目录"}},"additionalProperties":false}
            }),
            Tool::OpenScan => json!({
                "name": self.name(),
                "description": "打开一个快照，返回 scan_id（后续工具都要传它）。只读取，不扫描磁盘。",
                "parameters": {"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}
            }),
            Tool::ScanSummary => json!({
                "name": self.name(),
                "description": "一次扫描的总量（文件数、目录数、占用、逻辑大小）与各扫描根分解。",
                "parameters": {"type":"object","properties":{"scan_id":{"type":"string"}},"required":["scan_id"],"additionalProperties":false}
            }),
            Tool::BrowseChildren => json!({
                "name": self.name(),
                "description": "分页浏览某个文件夹的子项；node 与 path 二选一，缺省为扫描根。",
                "parameters": {"type":"object","properties":{"scan_id":{"type":"string"},"node":{"type":"integer"},"path":{"type":"string"},"sort":{"type":"string","enum":["size","name"]},"offset":{"type":"integer"},"limit":{"type":"integer"}},"required":["scan_id"],"additionalProperties":false}
            }),
            Tool::FindFiles => json!({
                "name": self.name(),
                "description": "用 SpaceKnife 过滤语言（SKF）找文件，例如 *.mp4;>1gb、:class:视频、m>30d。返回匹配数、总大小与分页的文件列表。",
                "parameters": {"type":"object","properties":{"scan_id":{"type":"string"},"filter":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}},"required":["scan_id","filter"],"additionalProperties":false}
            }),
            Tool::FindByPath => json!({
                "name": self.name(),
                "description": "按绝对路径定位一个节点，返回它的详情与直接子项预览。",
                "parameters": {"type":"object","properties":{"scan_id":{"type":"string"},"path":{"type":"string"}},"required":["scan_id","path"],"additionalProperties":false}
            }),
            Tool::InspectNode => json!({
                "name": self.name(),
                "description": "查看节点的分类、标签与 insights 规则理由（title/reason/note/cleanup/command）；cleanup=safe 表示可安全删除，command 只展示不可执行。",
                "parameters": {"type":"object","properties":{"scan_id":{"type":"string"},"node":{"type":"integer"},"path":{"type":"string"},"tags_file":{"type":"string","description":"可选的标签 json 路径，用于读取已有标签"}},"required":["scan_id"],"additionalProperties":false}
            }),
            Tool::BasketView => json!({
                "name": self.name(),
                "description": "查看删除篮里已暂存的项（只读，不改变任何文件）：路径、大小、占用、状态与说明，以及可释放空间。用于避免重复入篮、回答篮里有什么。",
                "parameters": {"type":"object","properties":{},"additionalProperties":false}
            }),
            Tool::CompareGrowth => json!({
                "name": self.name(),
                "description": "对比两个快照，列出增长最多的项（只读）：绝对路径、增长量、变化前后占用、状态、理由。用 list_snapshots 拿两个快照路径传 base 与 target。要入篮时先用 find_by_path 在目标扫描里定位节点，再 basket_add。",
                "parameters": {"type":"object","properties":{"base":{"type":"string","description":"基准快照 .sks 路径"},"target":{"type":"string","description":"目标快照 .sks 路径"},"limit":{"type":"integer","description":"返回条数，默认 15，上限 200"}},"required":["base","target"],"additionalProperties":false}
            }),
            Tool::BasketAdd => json!({
                "name": self.name(),
                "description": "把节点放入删除篮（暂存，不删除任何文件）。受保护路径会被自动拒绝。这是 AI 唯一被允许的写操作。",
                "parameters": {"type":"object","properties":{"scan_id":{"type":"string"},"nodes":{"type":"array","items":{"type":"integer"}},"generation":{"type":"integer","description":"可选：节点编号所属的生成号，过期则拒绝"}},"required":["scan_id","nodes"],"additionalProperties":false}
            }),
        }
    }
}

/// 返回给 LLM 的全部工具定义（OpenAI `tools` 字段的形状）。
pub fn schemas() -> Vec<Value> {
    Tool::ALL
        .iter()
        .map(|t| json!({"type":"function","function": t.schema()}))
        .collect()
}

/// 白名单执行器：只派发 `Tool::ALL` 中的工具，其它工具名在进入之前就被解析掉。
pub fn dispatch(ctx: &AgentContext, tool: Tool, args: &Value) -> ToolOutput {
    match tool {
        Tool::ListSnapshots => super::ops::list_snapshots(ctx, args),
        Tool::OpenScan => super::ops::open_scan(ctx, args),
        Tool::ScanSummary => super::ops::scan_summary(ctx, args),
        Tool::BrowseChildren => super::ops::browse_children(ctx, args),
        Tool::FindFiles => super::ops::find_files(ctx, args),
        Tool::FindByPath => super::ops::find_by_path(ctx, args),
        Tool::InspectNode => super::ops::inspect_node(ctx, args),
        Tool::BasketView => super::ops::basket_view(ctx, args),
        Tool::CompareGrowth => super::ops::compare_growth(ctx, args),
        Tool::BasketAdd => super::ops::basket_add(ctx, args),
    }
}
