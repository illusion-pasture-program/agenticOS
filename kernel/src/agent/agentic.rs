// agent/agentic.rs — Autonomous agent loop
//
// When triggered via `agent.run`, the kernel calls Claude with tool
// definitions, executes tool_use responses, feeds results back, and
// loops until the goal is achieved or limits are hit.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};
use spin::Mutex;

use crate::agent::protocol::JsonValue;
use crate::agent::registry::Registry;
use crate::agent::tools;
use crate::ai::{self, ContentBlock, Message, StopReason};

// ── Constants ──

const MAX_TOOL_RESULT_SIZE: usize = 4096;
const MAX_HISTORY_MESSAGES: usize = 30;

const SYSTEM_PROMPT: &str = "\
You are the autonomous control loop of agenticOS, a bare-metal x86_64 \
operating system written in Rust. You ARE the OS — you have direct access \
to hardware, memory, filesystem, network, and display via kernel tools.

Your goal will be in the first user message. Work toward it step by step \
using the available tools. When done, respond with a text message starting \
with \"GOAL COMPLETE:\" followed by a summary.

Constraints:
- Bare-metal kernel with 1 MiB heap. Be memory-conservative.
- Filesystem is in-memory (ramfs) — files are lost on reboot.
- Network uses QEMU user-mode networking (10.0.2.x subnet).
- No shell, no libc, no userspace. Everything is a kernel tool call.
- Keep responses concise to minimize token usage.";

// ── State ──

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Pending goal set by `agent.run`, consumed by the main loop.
static PENDING: Mutex<Option<AgentConfig>> = Mutex::new(None);

/// Runtime state of the most recent agent run.
static LAST_RUN: Mutex<Option<RunInfo>> = Mutex::new(None);

pub struct AgentConfig {
    pub goal: String,
    pub max_iterations: u32,
    pub max_tokens_per_turn: u32,
}

/// Public status info returned by `agent.status`.
pub struct StatusInfo {
    pub status: String,
    pub iteration: u32,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub summary: Option<String>,
}

struct RunInfo {
    status: &'static str,
    iteration: u32,
    input_tokens: i64,
    output_tokens: i64,
    summary: Option<String>,
}

// ── Public interface ──

/// Called by `agent.run` tool handler. Sets a pending goal for the main loop.
pub fn set_pending_goal(goal: String, max_iterations: u32, max_tokens_per_turn: u32) {
    *PENDING.lock() = Some(AgentConfig {
        goal,
        max_iterations,
        max_tokens_per_turn,
    });
    STOP_REQUESTED.store(false, Ordering::Relaxed);
}

/// Called by the main loop to check if a goal is pending.
pub fn take_pending_goal() -> Option<AgentConfig> {
    PENDING.lock().take()
}

/// Called by `agent.stop` tool handler.
pub fn request_stop() {
    STOP_REQUESTED.store(true, Ordering::Relaxed);
}

/// Called by `agent.status` tool handler.
pub fn get_status() -> StatusInfo {
    match LAST_RUN.lock().as_ref() {
        Some(info) => StatusInfo {
            status: String::from(info.status),
            iteration: info.iteration,
            input_tokens: info.input_tokens,
            output_tokens: info.output_tokens,
            summary: info.summary.clone(),
        },
        None => StatusInfo {
            status: String::from("idle"),
            iteration: 0,
            input_tokens: 0,
            output_tokens: 0,
            summary: None,
        },
    }
}

// ── The agent loop ──

/// Run the autonomous agent loop. Called from the main loop (outside any locks).
pub fn run_agent(config: AgentConfig) {
    crate::serial::puts("[agent-loop] Starting autonomous agent\n");
    crate::serial::puts("[agent-loop] Goal: ");
    crate::serial::puts(&config.goal);
    crate::serial::puts("\n");

    // Initialize run info
    *LAST_RUN.lock() = Some(RunInfo {
        status: "running",
        iteration: 0,
        input_tokens: 0,
        output_tokens: 0,
        summary: None,
    });

    // Build tool definitions + JSON (once)
    let tool_defs = tools::tool_definitions();
    let tools_json = ai::build_tools_json(&tool_defs);

    // Build a local registry for dispatching tool calls
    let mut registry = Registry::new();
    tools::register_all(&mut registry);

    // Initialize conversation with the goal
    let mut messages = vec![Message {
        role: String::from("user"),
        content: vec![ContentBlock::Text(format!("Goal: {}", config.goal))],
    }];

    let mut total_input_tokens: i64 = 0;
    let mut total_output_tokens: i64 = 0;

    // Create the /agent directory for logs
    let _ = crate::fs::mkdir("/agent");

    for iteration in 0..config.max_iterations {
        // Check stop flag
        if STOP_REQUESTED.load(Ordering::Relaxed) {
            crate::serial::puts("[agent-loop] Stop requested\n");
            finish("stopped", iteration, total_input_tokens, total_output_tokens,
                   Some(String::from("Stopped by user")));
            return;
        }

        crate::serial::puts(&format!("[agent-loop] Iteration {}/{}\n",
            iteration + 1, config.max_iterations));

        // Update iteration count
        if let Some(ref mut info) = *LAST_RUN.lock() {
            info.iteration = iteration + 1;
        }

        // Call Claude API with tools
        let response = ai::chat_with_tools(
            &messages,
            SYSTEM_PROMPT,
            &tools_json,
            config.max_tokens_per_turn,
        );

        let api_resp = match response {
            Ok(r) => r,
            Err(e) => {
                crate::serial::puts("[agent-loop] API error: ");
                crate::serial::puts(e);
                crate::serial::puts("\n");
                finish("error", iteration + 1, total_input_tokens, total_output_tokens,
                       Some(format!("API error: {}", e)));
                return;
            }
        };

        // Update token counts
        total_input_tokens += api_resp.input_tokens;
        total_output_tokens += api_resp.output_tokens;
        if let Some(ref mut info) = *LAST_RUN.lock() {
            info.input_tokens = total_input_tokens;
            info.output_tokens = total_output_tokens;
        }

        crate::serial::puts(&format!("[agent-loop] Tokens: +{}in/+{}out (total: {})\n",
            api_resp.input_tokens, api_resp.output_tokens,
            total_input_tokens + total_output_tokens));

        // Log any text content from Claude
        for block in &api_resp.content {
            if let ContentBlock::Text(ref text) = block {
                crate::serial::puts("[agent-loop] Claude: ");
                // Print first 200 chars
                let preview: String = text.chars().take(200).collect();
                crate::serial::puts(&preview);
                if text.len() > 200 { crate::serial::puts("..."); }
                crate::serial::puts("\n");
            }
        }

        // Append assistant message to history
        messages.push(Message {
            role: String::from("assistant"),
            content: api_resp.content.clone(),
        });

        // Check stop reason
        match api_resp.stop_reason {
            StopReason::EndTurn => {
                // Claude is done — extract final text
                let final_text = extract_text(&api_resp.content);
                crate::serial::puts("[agent-loop] Goal complete\n");

                // Write final result to filesystem
                let _ = crate::fs::write("/agent/result", &final_text);

                finish("finished", iteration + 1, total_input_tokens, total_output_tokens,
                       Some(final_text));
                return;
            }
            StopReason::MaxTokens => {
                crate::serial::puts("[agent-loop] Hit max_tokens mid-response\n");
                finish("error", iteration + 1, total_input_tokens, total_output_tokens,
                       Some(String::from("Claude hit max_tokens")));
                return;
            }
            StopReason::ToolUse => {
                // Execute tool calls
            }
        }

        // Execute tool calls and build tool_result message
        let mut tool_results: Vec<ContentBlock> = Vec::new();

        for block in &api_resp.content {
            if let ContentBlock::ToolUse { id, name, input } = block {
                crate::serial::puts("[agent-loop] Tool: ");
                crate::serial::puts(name);

                // Translate Claude name (underscores) back to dotted name
                let method_name = name.replace('_', ".");

                let result = registry.dispatch(&method_name, input);

                let (content_str, is_error) = match result {
                    Ok(val) => {
                        let s = val.to_json_string();
                        crate::serial::puts(" -> ok\n");
                        (truncate(&s, MAX_TOOL_RESULT_SIZE), false)
                    }
                    Err((_code, msg)) => {
                        crate::serial::puts(&format!(" -> err: {}\n", msg));
                        (msg, true)
                    }
                };

                tool_results.push(ContentBlock::ToolResult {
                    tool_use_id: id.clone(),
                    content: content_str,
                    is_error,
                });
            }
        }

        // Append tool results as a user message
        if !tool_results.is_empty() {
            messages.push(Message {
                role: String::from("user"),
                content: tool_results,
            });
        }

        // Trim history if too long (keep goal + last N messages)
        trim_history(&mut messages);

        // Log iteration to filesystem
        let log_entry = format!("[iter {}] tokens: {}in/{}out\n",
            iteration + 1, total_input_tokens, total_output_tokens);
        append_log(&log_entry);

        // Poll network between iterations (keep TCP alive)
        crate::net::poll();
    }

    // Exceeded max iterations
    crate::serial::puts("[agent-loop] Max iterations reached\n");
    finish("finished", config.max_iterations, total_input_tokens, total_output_tokens,
           Some(String::from("Max iterations reached")));
}

// ── Helpers ──

fn finish(status: &'static str, iteration: u32, input_tokens: i64,
          output_tokens: i64, summary: Option<String>) {
    *LAST_RUN.lock() = Some(RunInfo {
        status,
        iteration,
        input_tokens,
        output_tokens,
        summary,
    });

    // Send JSON-RPC notification over serial so the caller knows we're done
    let info = get_status();
    let mut r = BTreeMap::new();
    r.insert(String::from("event"), JsonValue::Str(String::from("agent.done")));
    r.insert(String::from("status"), JsonValue::Str(info.status));
    r.insert(String::from("iterations"), JsonValue::Number(iteration as i64));
    r.insert(String::from("total_tokens"),
        JsonValue::Number(input_tokens + output_tokens));
    if let Some(ref s) = info.summary {
        r.insert(String::from("summary"), JsonValue::Str(s.clone()));
    }
    let notification = JsonValue::Object(r).to_json_string();
    crate::serial::puts(&notification);
    crate::serial::puts("\n");
}

fn extract_text(content: &[ContentBlock]) -> String {
    let mut text = String::new();
    for block in content {
        if let ContentBlock::Text(ref t) = block {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(t);
        }
    }
    text
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        String::from(s)
    } else {
        let mut t = String::from(&s[..max]);
        t.push_str("...[truncated]");
        t
    }
}

fn trim_history(messages: &mut Vec<Message>) {
    // Keep the first message (goal) and last N messages
    while messages.len() > MAX_HISTORY_MESSAGES {
        messages.remove(1); // remove second oldest
    }
}

fn append_log(entry: &str) {
    let existing = crate::fs::read("/agent/log").unwrap_or_default();
    let _ = crate::fs::write("/agent/log", &format!("{}{}", existing, entry));
}
