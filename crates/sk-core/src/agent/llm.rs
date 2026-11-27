//! OpenAI 兼容 `/chat/completions` 调用（tools function calling，docs/agent-plan.md §6）。
//!
//! `turn` 是一次性返回；`turn_stream` 走 SSE（`stream: true`）逐块解析，边收文本边回调，
//! 工具调用的参数分片按 index 累积。真正执行工具是调用方的事。

use std::io::BufRead;
use std::time::Duration;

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
#[derive(Clone, Debug, Serialize, Deserialize)]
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

// ---------------------------------------------------------------------- SSE 事件形状

#[derive(Deserialize)]
struct StreamEvent {
    choices: Vec<StreamChoice>,
}

#[derive(Deserialize)]
struct StreamChoice {
    delta: StreamDelta,
}

#[derive(Deserialize, Default)]
struct StreamDelta {
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<StreamToolCall>,
}

#[derive(Deserialize)]
struct StreamToolCall {
    /// 同一轮多个工具调用的分片归属。
    index: usize,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<StreamFunction>,
}

#[derive(Deserialize, Default)]
struct StreamFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

/// 累积中的单个工具调用分片。
#[derive(Default)]
struct AccCall {
    id: String,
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

/// 把用户填的 base URL 补成完整的 chat/completions 地址。
///
/// 用户常只填 `https://api.deepseek.com` 或 `https://api.openai.com/v1`；
/// 若路径还没到 `/chat/completions` 就自动补上，已带则不重复。
pub fn chat_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}/chat/completions")
    }
}

/// 构造带超时、系统证书与平台代理的 ureq Agent（复用更新检查的口径）。
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(120)))
        .timeout_per_read(Some(Duration::from_secs(120)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// 把已累积的文本与工具分片整理成回填 assistant 消息用的 `tool_calls` 数组。
fn raw_calls_of(calls: &[ToolCall]) -> Value {
    if calls.is_empty() {
        return Value::Null;
    }
    json!(calls
        .iter()
        .map(|c| json!({
            "id": c.id,
            "type": "function",
            "function": {"name": c.name, "arguments": c.arguments.to_string()},
        }))
        .collect::<Vec<_>>())
}

/// 发一轮请求，一次性读取返回（同步阻塞，调用方应放在 `compute::blocking` 里）。
pub fn turn(
    endpoint: &str,
    key: &str,
    model: &str,
    messages: &[Value],
    tools: &[Value],
) -> Result<LlmTurn, LlmError> {
    check_endpoint(endpoint)?;
    let url = chat_url(endpoint);
    let body = json!({
        "model": model,
        "messages": messages,
        "tools": tools,
        "tool_choice": "auto",
    });
    let mut response = agent()
        .post(&url)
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

/// 发一轮 SSE 流式请求（同步阻塞，调用方放在 `compute::blocking` 里）。
///
/// 每收到一段文本增量就追加到 `text` 并用**累积文本**调用 `on_text`；工具调用的
/// `id`/`name`/`arguments` 分片按 `index` 累积，流结束后统一解析成 `ToolCall`。
pub fn turn_stream<F: FnMut(&str)>(
    endpoint: &str,
    key: &str,
    model: &str,
    messages: &[Value],
    tools: &[Value],
    mut on_text: F,
) -> Result<LlmTurn, LlmError> {
    check_endpoint(endpoint)?;
    let url = chat_url(endpoint);
    let body = json!({
        "model": model,
        "messages": messages,
        "tools": tools,
        "tool_choice": "auto",
        "stream": true,
    });
    let mut response = agent()
        .post(&url)
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| LlmError::Http(e.to_string()))?;
    let status = response.status().as_u16();
    if status != 200 {
        let err = response
            .body_mut()
            .read_to_string()
            .map_err(|e| LlmError::Http(e.to_string()))?;
        return Err(LlmError::Http(format!("HTTP {status}: {err}")));
    }

    let mut text = String::new();
    let mut acc: Vec<AccCall> = Vec::new();
    let reader = response.body_mut().as_reader();
    for line in std::io::BufReader::new(reader).lines() {
        let line = line?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            if data == "[DONE]" {
                break;
            }
            continue;
        }
        let event: StreamEvent = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(_) => continue, // 忽略注释行与不完整帧
        };
        let Some(choice) = event.choices.into_iter().next() else {
            continue;
        };
        let delta = choice.delta;
        if let Some(piece) = delta.content
            && !piece.is_empty()
        {
            text.push_str(&piece);
            on_text(&text);
        }
        for fragment in delta.tool_calls {
            while acc.len() <= fragment.index {
                acc.push(AccCall::default());
            }
            let slot = &mut acc[fragment.index];
            if let Some(id) = fragment.id {
                slot.id.push_str(&id);
            }
            if let Some(function) = fragment.function {
                if let Some(name) = function.name {
                    slot.name.push_str(&name);
                }
                if let Some(arguments) = function.arguments {
                    slot.arguments.push_str(&arguments);
                }
            }
        }
    }

    let calls: Vec<ToolCall> = acc
        .into_iter()
        .map(|c| ToolCall {
            id: c.id,
            name: c.name,
            arguments: serde_json::from_str(&c.arguments).unwrap_or_else(|_| json!({})),
        })
        .collect();
    let raw_calls = raw_calls_of(&calls);
    Ok(LlmTurn {
        text,
        calls,
        raw_calls,
    })
}
