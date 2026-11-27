//! OpenAI 兼容 `/chat/completions` 调用（tools function calling，docs/agent-plan.md §6）。
//!
//! 一个 `turn` 就是一轮：带 tools 发请求，返回文本与工具调用意图；真正执行工具是调用方的事。

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// LLM 调用错误。
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    /// endpoint 不是 http(s)。
    #[error("bad endpoint: {0}")]
    BadEndpoint(String),
    /// HTTP 状态或网络错误。
    #[error("http: {0}")]
    Http(String),
    /// 返回体解析失败。
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// 读取返回体失败。
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// 返回体没有可选的 answer。
    #[error("empty response")]
    Empty,
}

/// 一次工具调用意图。
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ToolCall {
    /// 回填给模型的调用 id。
    pub id: String,
    /// 工具名。
    pub name: String,
    /// 参数对象。
    pub arguments: Value,
}

/// 一轮问答的结果。
#[derive(Clone, Debug)]
pub struct LlmTurn {
    /// 模型文本。
    pub text: String,
    /// 工具调用意图（已按白名单之外的名字也原样返回，由调用方拦截）。
    pub calls: Vec<ToolCall>,
    /// 原样的 `tool_calls` 数组，回填 assistant 消息时用。
    pub raw_calls: Value,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Answer,
}

#[derive(Deserialize)]
struct Answer {
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<RawCall>,
}

#[derive(Deserialize)]
struct RawCall {
    id: String,
    function: RawFunction,
}

#[derive(Deserialize)]
struct RawFunction {
    name: String,
    arguments: String,
}

/// 校验 endpoint 必须是 http(s)，避免把密钥发给本地文件或别的协议。
pub fn check_endpoint(url: &str) -> Result<(), LlmError> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(())
    } else {
        Err(LlmError::BadEndpoint(url.into()))
    }
}

/// 发一轮请求（同步阻塞，调用方应放在 `compute::blocking` 里）。
pub fn turn(
    endpoint: &str,
    key: &str,
    model: &str,
    messages: &[Value],
    tools: &[Value],
) -> Result<LlmTurn, LlmError> {
    check_endpoint(endpoint)?;
    let body = json!({
        "model": model,
        "messages": messages,
        "tools": tools,
        "tool_choice": "auto",
    });
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(120)))
        .timeout_per_read(Some(Duration::from_secs(120)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build();
    let mut response = agent
        .post(endpoint)
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| LlmError::Http(e.to_string()))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| LlmError::Http(e.to_string()))?;
    if status != 200 {
        return Err(LlmError::Http(format!("HTTP {status}: {text}")));
    }
    let parsed: ChatResponse = serde_json::from_str(&text)?;
    let answer = parsed.choices.into_iter().next().ok_or(LlmError::Empty)?.message;
    let calls: Vec<ToolCall> = answer
        .tool_calls
        .iter()
        .map(|c| ToolCall {
            id: c.id.clone(),
            name: c.function.name.clone(),
            arguments: serde_json::from_str(&c.function.arguments).unwrap_or_else(|_| json!({})),
        })
        .collect();
    let raw_calls = if calls.is_empty() {
        Value::Null
    } else {
        json!(answer.tool_calls.iter().map(|c| json!({
            "id": c.id,
            "type": "function",
            "function": {"name": c.function.name, "arguments": c.function.arguments},
        })).collect::<Vec<_>>())
    };
    Ok(LlmTurn {
        text: answer.content.unwrap_or_default(),
        calls,
        raw_calls,
    })
}
