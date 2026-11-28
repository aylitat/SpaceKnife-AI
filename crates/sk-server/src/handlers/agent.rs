//! `agent.ask` / `agent.cancel`：调用用户自己的 LLM，工具调用走白名单执行器（docs/agent-plan.md §6）。
//!
//! 权限：只有 `basket_add` 是写工具；`basket.execute` 等删除操作从未注册，模型幻觉出来也会被拦截。

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use serde_json::{json, Value};
use sk_core::agent::{self, AgentContext};
use sk_protocol::EmptyResult;
use sk_protocol::agent::{
    AgentAskParams, AgentAskResult, AgentCancelParams, AgentChunkEvent, AgentExportParams,
    AgentExportResult, AgentHasKeyResult, AgentSetKeyParams, ProposalItem,
};
use sk_protocol::methods::{
    AgentAsk, AgentCancel, AgentChunk, AgentClearKey, AgentExport, AgentHasKey, AgentSetKey,
};

use crate::app::Server;
use crate::rpc::{Call, Router, RpcError, RpcResult};
use crate::topics::TopicRegistry;

/// 最多工具轮次，防止模型无限循环。
const MAX_ROUNDS: usize = 8;

/// 系统提示词：明确 AI 的权限边界。
const SYSTEM_PROMPT: &str = "你是 SpaceKnife 的磁盘清理助手。只能使用提供的工具查询扫描结果并解释理由。\
唯一允许的写操作是 basket_add（把内容放入删除篮暂存）。绝对不要尝试删除文件、清空删除篮或移除篮中内容；\
没有相关工具，也不要声称已经删除。回答用简体中文，给出路径、大小、类别与来自 insights 的理由。\
cleanup=safe 表示可安全清理；tool/review/keep 只解释理由、不要入篮。command 字段只展示给用户，不要执行。\
\n\n列清单类问题（如“C 盘里哪些软件目录”）：逐一说明每一项是什么软件/用途，不要只罗列路径或只讲一部分就归纳成笼统结论；\
不确定某个目录属于哪个软件时，先用 inspect_node 或 find_files 展开看看里面的内容、文件名和扩展名再判断，不要凭目录名猜测。\
\n追问具体某一项（如“某软件占用很大，具体是什么内容”）：这是要求你钻进那个路径继续分析，必须调用 inspect_node / find_files 等工具\
展开该文件夹下一层或几层，按子目录/文件类别说明占用构成（例如缓存、日志、历史安装包、模型文件等），给出各部分大小；\
禁止对这类追问只重复返回和上一轮一样的候选卡片，那不是用户想要的回答。";

/// request_id → 取消通知的发送端。
static CANCELS: LazyLock<Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 把 `inspect_node` 的结果转成提案；其它工具结果忽略。
fn collect(result: &Value, proposals: &mut Vec<ProposalItem>) {
    if result.get("class_id").is_none() {
        return;
    }
    let path = result["path"].as_str().unwrap_or("");
    if proposals.iter().any(|p| p.path == path) {
        return;
    }
    let insight = result.get("insight").and_then(Value::as_object);
    let field = |k: &str| -> String {
        insight
            .and_then(|i| i.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let cleanup = field("cleanup");
    let confidence = match cleanup.as_str() {
        "safe" => "高",
        "tool" => "中",
        _ => "不建议",
    }
    .to_owned();
    proposals.push(ProposalItem {
        node: result["id"].as_u64().and_then(|n| u32::try_from(n).ok()),
        generation: None,
        path: path.to_owned(),
        name: result["name"].as_str().unwrap_or("").to_owned(),
        size: result["size"].as_i64().unwrap_or(0),
        alloc: result["alloc"].as_i64().unwrap_or(0),
        class_id: result["class_id"].as_str().unwrap_or("other").to_owned(),
        class_name: result["class_name"].as_str().unwrap_or("").to_owned(),
        tag: result.get("tag").and_then(Value::as_str).map(str::to_owned),
        reason: field("reason"),
        note: field("note"),
        cleanup,
        command: field("command"),
        confidence,
        staged: false,
        refuse_reason: None,
    });
}

/// 在一轮里执行工具调用，并把结果回填给模型。
fn run_agent(
    server: Arc<Server>,
    ctx: AgentContext,
    endpoint: String,
    key: String,
    model: String,
    question: String,
    history: Vec<sk_protocol::agent::AgentHistoryMessage>,
    request_id: String,
    mut cancel: tokio::sync::oneshot::Receiver<()>,
) -> RpcResult<AgentAskResult> {
    let mut messages = vec![json!({"role": "system", "content": SYSTEM_PROMPT})];
    // 历史轮次只取最近 20 条，且只接受 user/assistant 两种角色。
    let skip = history.len().saturating_sub(20);
    for h in history.into_iter().skip(skip) {
        if (h.role == "user" || h.role == "assistant") && !h.text.is_empty() {
            messages.push(json!({"role": h.role, "content": h.text}));
        }
    }
    messages.push(json!({"role": "user", "content": question}));
    let tools = agent::schemas();
    let mut proposals: Vec<ProposalItem> = Vec::new();
    let mut text = String::new();

    for _ in 0..MAX_ROUNDS {
        if cancel.try_recv().is_ok() {
            return Err(RpcError::cancelled());
        }
        // 真流式：每收到一段文本就回传累积文本，前端边生成边显示。
        let turn = agent::llm::turn_stream(
            &endpoint,
            &key,
            &model,
            &messages,
            &tools,
            |partial| {
                server.broadcast::<AgentChunk>(
                    &AgentChunkEvent {
                        request_id: request_id.clone(),
                        text: partial.to_owned(),
                        done: false,
                    },
                    None,
                );
            },
        )
        .map_err(|e| RpcError::internal(format!("LLM: {e}")))?;
        text = turn.text.clone();
        if turn.calls.is_empty() {
            break;
        }
        if !turn.raw_calls.is_null() {
            messages.push(json!({
                "role": "assistant", "content": turn.text, "tool_calls": turn.raw_calls
            }));
        }
        for call_tool in turn.calls {
            let result = match agent::Tool::parse(&call_tool.name) {
                Some(tool) => agent::dispatch(&ctx, tool, &call_tool.arguments)
                    .unwrap_or_else(|e| json!({"error": e.to_string()})),
                None => json!({"error": format!("unknown tool: {}", call_tool.name)}),
            };
            collect(&result, &mut proposals);
            messages.push(json!({
                "role": "tool", "tool_call_id": call_tool.id, "content": result.to_string()
            }));
        }
    }

    server.broadcast::<AgentChunk>(
        &AgentChunkEvent {
            request_id: request_id.clone(),
            text: text.clone(),
            done: true,
        },
        None,
    );
    for p in &mut proposals {
        p.staged = ctx.basket().contains(&p.path).is_some();
    }
    let staged = proposals.iter().filter(|p| p.staged).count() as i64;
    let freeable: i64 = ctx.basket().freeable().values().sum();
    Ok(AgentAskResult {
        text,
        proposals,
        staged,
        freeable,
    })
}

/// 处理一次提问。
async fn ask(call: Call, p: AgentAskParams) -> RpcResult<AgentAskResult> {
    let st = call.server.settings.clone();
    if !st.get_bool("agent.enabled") {
        return Err(RpcError::invalid_request("AI 助手未启用"));
    }
    let endpoint = st.get_str("agent.endpoint");
    let model = st.get_str("agent.model");
    let key = agent::credentials::read_key()
        .ok_or_else(|| RpcError::invalid_request("未填写 API 密钥"))?;
    agent::llm::check_endpoint(&endpoint).map_err(|e| RpcError::invalid_params(e.to_string()))?;

    let request_id = format!("{:?}", call.id);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    CANCELS.lock().insert(request_id.clone(), tx);

    let ctx = AgentContext::with_basket(call.server.ops.basket.clone());
    let history = p.history;
    let mut question = p.text;
    // 把当前已打开的扫描挂到上下文，并把 scan_id 告诉模型；否则模型只能去 list_snapshots 盲找。
    if let Some(id) = p.scan_id.as_deref().filter(|s| !s.is_empty())
        && let Some(handle) = call.server.scans.lookup(id)
    {
        ctx.attach_scan(id, handle.store.clone(), Vec::new());
        question.push_str(&format!(
            "\n（当前已打开扫描 scan_id: {id}，直接用它调用 scan_summary / browse_children / find_files 等工具，无需 list_snapshots 或 open_scan）"
        ));
    }
    if let Some(node) = p.node {
        question.push_str(&format!("\n（当前选中节点 id: {node}）"));
    }

    let server = call.server.clone();
    let request_key = request_id.clone();
    let result = crate::compute::blocking(move || {
        run_agent(
            server, ctx, endpoint, key, model, question, history, request_id, rx,
        )
    })
    .await;
    CANCELS.lock().remove(&request_key);
    let answer = result??;
    // AI 可能通过 basket_add 改动了删除篮：广播 basket.changed，删除篮页面才会刷新。
    call.server.ops.broadcast(&call.server).await?;
    Ok(answer)
}

/// 取消一次提问。
fn cancel(_call: Call, p: AgentCancelParams) -> RpcResult<EmptyResult> {
    if let Some((_, tx)) = CANCELS.lock().remove_entry(&p.request_id) {
        let _ = tx.send(());
    }
    Ok(EmptyResult {})
}

/// 把提案列表写成 CSV / JSON / HTML 报告（文件写入放阻塞线程）。
fn export(_call: Call, p: AgentExportParams) -> RpcResult<AgentExportResult> {
    let path = std::path::PathBuf::from(&p.path);
    let bytes = agent::export::write_proposals(&p.proposals, &p.format, &path)
        .map_err(|e| RpcError::internal(format!("导出失败: {e}")))?;
    Ok(AgentExportResult {
        path: p.path,
        bytes: bytes as i64,
    })
}

/// 保存 API 密钥（写入放阻塞线程；密钥不回传、不进设置文档）。
fn set_key(_call: Call, p: AgentSetKeyParams) -> RpcResult<EmptyResult> {
    agent::credentials::write_key(&p.key)
        .map_err(|e| RpcError::internal(format!("保存密钥失败: {e}")))?;
    Ok(EmptyResult {})
}

/// 是否已配置密钥（只回布尔值）。
fn has_key(_call: Call, _: sk_protocol::Empty) -> RpcResult<AgentHasKeyResult> {
    Ok(AgentHasKeyResult {
        has_key: agent::credentials::read_key().is_some(),
    })
}

/// 清除密钥。
fn clear_key(_call: Call, _: sk_protocol::Empty) -> RpcResult<EmptyResult> {
    agent::credentials::clear_key()
        .map_err(|e| RpcError::internal(format!("清除密钥失败: {e}")))?;
    Ok(EmptyResult {})
}

/// 注册方法。
pub fn install(r: &mut Router, _t: &mut TopicRegistry) {
    r.add::<AgentAsk, _, _>(|call, p| async move { ask(call, p).await });
    r.add::<AgentCancel, _, _>(|call, p| async move { cancel(call, p) });
    r.add::<AgentExport, _, _>(|call, p| async move {
        crate::compute::blocking(move || export(call, p)).await?
    });
    r.add::<AgentSetKey, _, _>(|call, p| async move {
        crate::compute::blocking(move || set_key(call, p)).await?
    });
    r.add::<AgentHasKey, _, _>(|call, p| async move { has_key(call, p) });
    r.add::<AgentClearKey, _, _>(|call, p| async move {
        crate::compute::blocking(move || clear_key(call, p)).await?
    });
}
