//! Agent 协议的请求、结果与提案类型（docs/agent-plan.md §5）。
//!
//! 工具调用本身走后端内部；这一层只暴露「提问」「取消」「流式片段」和给前端渲染的提案结构。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::validate::{self as v, Validate, ValidationResult};

/// AI 给出的一条预删除提案（原因与类别来自 insights 规则与文件分类表）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProposalItem {
    /// 节点编号（前端手动入篮用）。
    #[serde(default)]
    pub node: Option<u32>,
    /// 节点编号所属的树代次（入篮时校验）。
    #[serde(default)]
    pub generation: Option<u64>,
    /// 完整路径。
    pub path: String,
    /// 显示名。
    pub name: String,
    /// 逻辑字节数。
    pub size: i64,
    /// 占用字节数。
    pub alloc: i64,
    /// 文件类别 id（video / image / …）。
    pub class_id: String,
    /// 文件类别显示名。
    pub class_name: String,
    /// 已有标签（红 / 黄 / 绿 / 蓝）。
    #[serde(default)]
    pub tag: Option<String>,
    /// insights 规则的完整理由。
    #[serde(default)]
    pub reason: String,
    /// 短注，例如「游戏更新」。
    #[serde(default)]
    pub note: String,
    /// safe / tool / review / keep。
    pub cleanup: String,
    /// 规则给的清理命令；只展示，永不执行。
    #[serde(default)]
    pub command: String,
    /// 高 / 中 / 不建议。
    pub confidence: String,
    /// 是否已放入删除篮。
    pub staged: bool,
    /// 入篮被拒绝的原因（受保护路径等）。
    #[serde(default)]
    pub refuse_reason: Option<String>,
}

/// 向 Agent 提问。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentAskParams {
    /// 用户的问题。
    pub text: String,
    /// 当前聚焦的扫描（可选）。
    #[serde(default)]
    pub scan_id: Option<String>,
    /// 当前选中的节点（可选）。
    #[serde(default)]
    pub node: Option<u32>,
    /// 之前的对话轮次（按时间顺序），让模型理解「这些」等指代。
    #[serde(default)]
    pub history: Vec<AgentHistoryMessage>,
}

/// 一条历史对话消息。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentHistoryMessage {
    /// `user` 或 `assistant`。
    pub role: String,
    /// 消息文本。
    pub text: String,
}

impl Validate for AgentAskParams {
    fn validate(&self) -> ValidationResult {
        v::str_len("text", &self.text, 1, 8000)
    }
}

/// 一次提问的完整结果。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentAskResult {
    /// AI 的最终文本答复。
    pub text: String,
    /// 提案列表。
    pub proposals: Vec<ProposalItem>,
    /// 本次放入删除篮的项数。
    pub staged: i64,
    /// 这些项可释放的字节数。
    pub freeable: i64,
}

/// 取消一个正在进行的提问。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentCancelParams {
    /// `agent.ask` 的请求 id（由调用方关联）。
    pub request_id: String,
}

impl Validate for AgentCancelParams {
    fn validate(&self) -> ValidationResult {
        v::str_len("request_id", &self.request_id, 1, 64)
    }
}

/// 流式文本片段；`done` 为真表示本次回答结束。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentChunkEvent {
    /// 与请求关联的 id。
    pub request_id: String,
    /// 本次累积的文本（不是增量）。
    pub text: String,
    /// 是否结束。
    pub done: bool,
}

/// 导出提案报告：把前端已收集的提案写成 CSV / JSON 文件。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentExportParams {
    /// 要导出的提案。
    pub proposals: Vec<ProposalItem>,
    /// 格式：`csv` 或 `json`。
    pub format: String,
    /// 目标文件路径（由前端的文件对话框选定）。
    pub path: String,
}

impl Validate for AgentExportParams {
    fn validate(&self) -> ValidationResult {
        v::list_len("proposals", &self.proposals, 0, 100_000)?;
        v::str_len("path", &self.path, 1, 4096)
    }
}

/// 提案报告的导出结果。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentExportResult {
    /// 实际写入的文件路径。
    pub path: String,
    /// 写入的字节数。
    pub bytes: i64,
}

/// 设置 LLM API 密钥：写入后端私有文件，不进 `settings.json`、不回传前端。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentSetKeyParams {
    /// 密钥明文（仅在写入请求里出现一次）。
    pub key: String,
}

impl Validate for AgentSetKeyParams {
    fn validate(&self) -> ValidationResult {
        v::str_len("key", &self.key, 1, 4096)
    }
}

/// 是否已配置密钥（只回布尔值，绝不回传密钥本身）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentHasKeyResult {
    pub has_key: bool,
}
