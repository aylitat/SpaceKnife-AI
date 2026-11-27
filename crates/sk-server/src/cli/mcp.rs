//! MCP stdio server（docs/agent-plan.md §6）：把 `sk_core::agent` 的 8 个工具暴露给外部 AI 客户端。
//!
//! stdin 一行一条 JSON-RPC，stdout 只写 JSON-RPC；日志一律走 stderr。权限与面板一致：
//! 工具注册表里没有 `basket.execute`，AI 只能把内容放入删除篮。

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};
use sk_core::agent::{self, AgentContext};

/// MCP 协议版本（2024-11-05 的 tools 子集）。
const PROTOCOL_VERSION: &str = "2024-11-05";

/// 工具错误作为 `isError` 结果返回，不关闭连接。
fn tool_error(message: &str) -> Value {
    json!({"content": [{"type": "text", "text": message}], "isError": true})
}

/// 把内部工具 schema 转成 MCP `tools/list` 的形状（`parameters` → `inputSchema`）。
fn tool_list() -> Vec<Value> {
    agent::schemas()
        .into_iter()
        .map(|mut schema| {
            if let Some(obj) = schema.as_object_mut()
                && let Some(params) = obj.remove("parameters")
            {
                obj.insert("inputSchema".into(), params);
            }
            schema
        })
        .collect()
}

/// 执行一个工具调用。
fn call_tool(ctx: &AgentContext, params: Option<&Value>) -> Value {
    let Some(params) = params else {
        return tool_error("missing params");
    };
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let Some(tool) = agent::Tool::parse(name) else {
        return tool_error(&format!("unknown tool: {name}"));
    };
    match agent::dispatch(ctx, tool, &args) {
        Ok(value) => json!({"content": [{"type": "text", "text": value.to_string()}]}),
        Err(e) => tool_error(&e.to_string()),
    }
}

/// 处理一条消息；通知（没有 id）返回 None。
fn handle(ctx: &AgentContext, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => Some(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "spaceknife", "version": env!("CARGO_PKG_VERSION")},
        })),
        "ping" => Some(json!({})),
        "tools/list" => Some(json!({"tools": tool_list()})),
        "tools/call" => Some(call_tool(ctx, msg.get("params"))),
        "notifications/initialized" | "notifications/cancelled" => None,
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id.unwrap_or(Value::Null),
                "error": {"code": -32601, "message": format!("method not found: {method}")},
            }));
        }
    };
    result.map(|r| {
        json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "result": r,
        })
    })
}

/// 主循环：每条 stdin 行一条请求，逐条写回响应；退出码总是 0。
pub fn serve() -> i32 {
    let ctx = AgentContext::new();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let resp = json!({
                    "jsonrpc": "2.0", "id": Value::Null,
                    "error": {"code": -32700, "message": e.to_string()},
                });
                let _ = writeln!(out, "{}", resp);
                let _ = out.flush();
                continue;
            }
        };
        if let Some(resp) = handle(&ctx, &msg) {
            let _ = writeln!(out, "{}", serde_json::to_string(&resp).unwrap_or_default());
            let _ = out.flush();
        }
    }
    0
}
