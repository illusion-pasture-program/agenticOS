// ai.rs — Claude API client for agenticOS
//
// Provides the AI subsystem: single-turn chat (chat/chat_with_options)
// and multi-turn tool_use API (chat_with_tools) for the autonomous
// agent loop. Uses native TLS 1.3 to api.anthropic.com:443.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use spin::Mutex;

use crate::agent::protocol::JsonValue;
use crate::agent::registry::ToolDef;

// ── API configuration ──
const API_HOST: &str = "api.anthropic.com";
const API_PORT: u16 = 443;
const API_PATH: &str = "/v1/messages";

// ── Default model ──
const DEFAULT_MODEL: &str = "claude-sonnet-4-20250514";
const DEFAULT_MAX_TOKENS: u32 = 1024;

// ── Global state ──
static AI_CONFIG: Mutex<Option<AiConfig>> = Mutex::new(None);

struct AiConfig {
    api_key: String,
    model: String,
    max_tokens: u32,
}

// ════════════════════════════════════════════════════════════════
// Tool-use API types
// ════════════════════════════════════════════════════════════════

/// A content block in a Claude message (text, tool_use, or tool_result).
#[derive(Clone)]
pub enum ContentBlock {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        input: BTreeMap<String, JsonValue>,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
}

/// A message in the conversation history.
#[derive(Clone)]
pub struct Message {
    pub role: String,
    pub content: Vec<ContentBlock>,
}

/// Why Claude stopped generating.
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
}

/// Parsed response from the Messages API.
pub struct ApiResponse {
    pub content: Vec<ContentBlock>,
    pub stop_reason: StopReason,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

// ════════════════════════════════════════════════════════════════
// Init / configure (unchanged)
// ════════════════════════════════════════════════════════════════

pub fn init() {
    crate::serial::puts("[ai] AI subsystem initializing...\n");
    crate::net::tls::init();
    crate::serial::puts("[ai] AI subsystem ready (unconfigured — call ai.configure to set API key)\n");
}

pub fn configure(api_key: &str, model: Option<&str>) {
    let model_name = model.unwrap_or(DEFAULT_MODEL);

    *AI_CONFIG.lock() = Some(AiConfig {
        api_key: String::from(api_key),
        model: String::from(model_name),
        max_tokens: DEFAULT_MAX_TOKENS,
    });

    crate::serial::puts("[ai] Configured: model=");
    crate::serial::puts(model_name);
    crate::serial::puts(", key=");
    let key_preview: String = api_key.chars().take(12).collect();
    crate::serial::puts(&key_preview);
    crate::serial::puts("...\n");
}

// ════════════════════════════════════════════════════════════════
// Simple chat (unchanged — used by ai.chat tool)
// ════════════════════════════════════════════════════════════════

pub fn chat(prompt: &str) -> Result<String, &'static str> {
    chat_with_options(prompt, None)
}

pub fn chat_with_options(prompt: &str, max_tokens: Option<u32>) -> Result<String, &'static str> {
    let guard = AI_CONFIG.lock();
    let config = guard.as_ref().ok_or("ai: not configured (call ai.configure first)")?;

    let tokens = max_tokens.unwrap_or(config.max_tokens);
    let escaped_prompt = json_escape(prompt);
    let body = format!(
        "{{\"model\":\"{}\",\"max_tokens\":{},\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
        config.model, tokens, escaped_prompt
    );

    crate::serial::puts("[ai] Sending request via native TLS (");
    crate::serial::puts(&format!("{} bytes", body.len()));
    crate::serial::puts(")...\n");

    let api_key = config.api_key.clone();
    drop(guard);

    let response_str = crate::net::tls::https_post(
        API_HOST, API_PORT, API_PATH,
        &[
            ("Content-Type", "application/json"),
            ("x-api-key", &api_key),
            ("anthropic-version", "2023-06-01"),
            ("User-Agent", "agenticOS/0.1"),
        ],
        body.as_bytes(),
    )?;

    let body_str = extract_http_body(&response_str)?;

    if let Some(status) = extract_http_status(&response_str) {
        if status >= 400 {
            crate::serial::puts("[ai] API error, status=");
            crate::serial::puts(&format!("{}\n", status));
            return Err("ai: API returned an error");
        }
    }

    extract_content_text(body_str)
}

// ════════════════════════════════════════════════════════════════
// Multi-turn tool_use API (new — used by the agent loop)
// ════════════════════════════════════════════════════════════════

/// Build the `tools` JSON array from tool definitions.
pub fn build_tools_json(defs: &[ToolDef]) -> JsonValue {
    let mut tools = Vec::new();

    for def in defs {
        let mut tool = BTreeMap::new();
        // Claude tool names must match [a-zA-Z0-9_-]{1,64}
        let claude_name = def.name.replace('.', "_");
        tool.insert(String::from("name"), JsonValue::Str(claude_name));
        tool.insert(String::from("description"), JsonValue::Str(String::from(def.description)));

        // Build input_schema
        let mut schema = BTreeMap::new();
        schema.insert(String::from("type"), JsonValue::Str(String::from("object")));

        let mut properties = BTreeMap::new();
        let mut required = Vec::new();

        for &(pname, ptype, preq) in def.parameters {
            let mut prop = BTreeMap::new();
            prop.insert(String::from("type"), JsonValue::Str(String::from(ptype)));
            properties.insert(String::from(pname), JsonValue::Object(prop));
            if preq {
                required.push(JsonValue::Str(String::from(pname)));
            }
        }

        schema.insert(String::from("properties"), JsonValue::Object(properties));
        if !required.is_empty() {
            schema.insert(String::from("required"), JsonValue::Array(required));
        }

        tool.insert(String::from("input_schema"), JsonValue::Object(schema));
        tools.push(JsonValue::Object(tool));
    }

    JsonValue::Array(tools)
}

/// Call Claude with tool definitions and multi-turn message history.
pub fn chat_with_tools(
    messages: &[Message],
    system_prompt: &str,
    tools_json: &JsonValue,
    max_tokens: u32,
) -> Result<ApiResponse, &'static str> {
    let guard = AI_CONFIG.lock();
    let config = guard.as_ref().ok_or("ai: not configured")?;

    let body = build_request_body(
        &config.model, max_tokens, system_prompt, tools_json, messages,
    );

    crate::serial::puts("[ai] Tool API request (");
    crate::serial::puts(&format!("{} bytes)...\n", body.len()));

    let api_key = config.api_key.clone();
    drop(guard);

    let response_str = crate::net::tls::https_post(
        API_HOST, API_PORT, API_PATH,
        &[
            ("Content-Type", "application/json"),
            ("x-api-key", &api_key),
            ("anthropic-version", "2023-06-01"),
            ("User-Agent", "agenticOS/0.1"),
        ],
        body.as_bytes(),
    )?;

    let body_str = extract_http_body(&response_str)?;

    if let Some(status) = extract_http_status(&response_str) {
        if status >= 400 {
            crate::serial::puts("[ai] API error ");
            crate::serial::puts(&format!("{}: ", status));
            // Log first 200 chars of body
            let preview: String = body_str.chars().take(200).collect();
            crate::serial::puts(&preview);
            crate::serial::puts("\n");
            return Err("ai: API returned an error");
        }
    }

    parse_api_response(body_str)
}

/// Build the full JSON request body for the tool_use API.
fn build_request_body(
    model: &str,
    max_tokens: u32,
    system_prompt: &str,
    tools_json: &JsonValue,
    messages: &[Message],
) -> String {
    let mut body = BTreeMap::new();
    body.insert(String::from("model"), JsonValue::Str(String::from(model)));
    body.insert(String::from("max_tokens"), JsonValue::Number(max_tokens as i64));
    body.insert(String::from("system"), JsonValue::Str(String::from(system_prompt)));
    body.insert(String::from("tools"), tools_json.clone());

    let mut msgs = Vec::new();
    for msg in messages {
        let mut msg_obj = BTreeMap::new();
        msg_obj.insert(String::from("role"), JsonValue::Str(msg.role.clone()));

        // Single text block → use string shorthand
        if msg.content.len() == 1 {
            if let ContentBlock::Text(ref t) = msg.content[0] {
                msg_obj.insert(String::from("content"), JsonValue::Str(t.clone()));
                msgs.push(JsonValue::Object(msg_obj));
                continue;
            }
        }

        // Multiple blocks → serialize as array
        let blocks: Vec<JsonValue> = msg.content.iter().map(serialize_content_block).collect();
        msg_obj.insert(String::from("content"), JsonValue::Array(blocks));
        msgs.push(JsonValue::Object(msg_obj));
    }

    body.insert(String::from("messages"), JsonValue::Array(msgs));
    JsonValue::Object(body).to_json_string()
}

/// Serialize a ContentBlock to a JsonValue.
fn serialize_content_block(block: &ContentBlock) -> JsonValue {
    let mut obj = BTreeMap::new();
    match block {
        ContentBlock::Text(text) => {
            obj.insert(String::from("type"), JsonValue::Str(String::from("text")));
            obj.insert(String::from("text"), JsonValue::Str(text.clone()));
        }
        ContentBlock::ToolUse { id, name, input } => {
            obj.insert(String::from("type"), JsonValue::Str(String::from("tool_use")));
            obj.insert(String::from("id"), JsonValue::Str(id.clone()));
            obj.insert(String::from("name"), JsonValue::Str(name.clone()));
            obj.insert(String::from("input"), JsonValue::Object(input.clone()));
        }
        ContentBlock::ToolResult { tool_use_id, content, is_error } => {
            obj.insert(String::from("type"), JsonValue::Str(String::from("tool_result")));
            obj.insert(String::from("tool_use_id"), JsonValue::Str(tool_use_id.clone()));
            obj.insert(String::from("content"), JsonValue::Str(content.clone()));
            if *is_error {
                obj.insert(String::from("is_error"), JsonValue::Bool(true));
            }
        }
    }
    JsonValue::Object(obj)
}

/// Parse a full API response including tool_use content blocks.
fn parse_api_response(json_body: &str) -> Result<ApiResponse, &'static str> {
    let val = JsonValue::parse(json_body).map_err(|_| "ai: failed to parse response JSON")?;
    let obj = val.as_object().ok_or("ai: response is not a JSON object")?;

    // Check for API error
    if obj.get("error").is_some() {
        return Err("ai: API returned an error");
    }

    // Parse stop_reason
    let stop_reason = match obj.get("stop_reason").and_then(|v| v.as_str()) {
        Some("end_turn") => StopReason::EndTurn,
        Some("tool_use") => StopReason::ToolUse,
        Some("max_tokens") => StopReason::MaxTokens,
        _ => StopReason::EndTurn, // default
    };

    // Parse content blocks
    let content_arr = obj.get("content")
        .and_then(|v| v.as_array())
        .ok_or("ai: response missing content array")?;

    let mut blocks = Vec::new();
    for item in content_arr {
        let item_obj = match item.as_object() {
            Some(o) => o,
            None => continue,
        };
        let block_type = match item_obj.get("type").and_then(|v| v.as_str()) {
            Some(t) => t,
            None => continue,
        };

        match block_type {
            "text" => {
                if let Some(text) = item_obj.get("text").and_then(|v| v.as_str()) {
                    blocks.push(ContentBlock::Text(String::from(text)));
                }
            }
            "tool_use" => {
                let id = item_obj.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let name = item_obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let input = item_obj.get("input")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                blocks.push(ContentBlock::ToolUse {
                    id: String::from(id),
                    name: String::from(name),
                    input,
                });
            }
            _ => {} // ignore unknown block types
        }
    }

    // Parse usage
    let usage = obj.get("usage").and_then(|v| v.as_object());
    let input_tokens = usage.and_then(|u| u.get("input_tokens")).and_then(|v| v.as_i64()).unwrap_or(0);
    let output_tokens = usage.and_then(|u| u.get("output_tokens")).and_then(|v| v.as_i64()).unwrap_or(0);

    Ok(ApiResponse {
        content: blocks,
        stop_reason,
        input_tokens,
        output_tokens,
    })
}

// ════════════════════════════════════════════════════════════════
// Helpers (shared)
// ════════════════════════════════════════════════════════════════

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0C' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

fn extract_http_status(response: &str) -> Option<u16> {
    let first_line = response.lines().next()?;
    let parts: alloc::vec::Vec<&str> = first_line.split_whitespace().collect();
    if parts.len() >= 2 {
        parts[1].parse::<u16>().ok()
    } else {
        None
    }
}

fn extract_http_body(response: &str) -> Result<&str, &'static str> {
    match response.find("\r\n\r\n") {
        Some(pos) => Ok(&response[pos + 4..]),
        None => Err("ai: malformed HTTP response (no header/body separator)"),
    }
}

fn extract_content_text(json_body: &str) -> Result<String, &'static str> {
    let val = JsonValue::parse(json_body).map_err(|_| "ai: failed to parse response JSON")?;
    let obj = val.as_object().ok_or("ai: response is not a JSON object")?;

    if obj.get("error").is_some() {
        return Err("ai: API returned an error");
    }

    let content = obj.get("content").ok_or("ai: response missing 'content' field")?;
    let content_arr = content.as_array().ok_or("ai: 'content' is not an array")?;

    for item in content_arr {
        if let Some(item_obj) = item.as_object() {
            let is_text = item_obj.get("type")
                .and_then(|t| t.as_str())
                .map(|t| t == "text")
                .unwrap_or(false);
            if is_text {
                if let Some(text) = item_obj.get("text").and_then(|v| v.as_str()) {
                    return Ok(String::from(text));
                }
            }
        }
    }

    Err("ai: no text content in response")
}
