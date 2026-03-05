// agent/tools.rs — Built-in OS tools exposed over the agent protocol
//
// Each function matches the `ToolHandler` signature:
//   fn(&BTreeMap<String, JsonValue>) -> Result<JsonValue, (i64, String)>

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::protocol::JsonValue;
use super::registry::{Registry, ToolDef};

/// Register all built-in tools with the registry.
pub fn register_all(registry: &mut Registry) {
    // System
    registry.register("system.info", system_info);
    registry.register("system.capabilities", system_capabilities);
    // Memory
    registry.register("memory.stats", memory_stats);
    // Display
    registry.register("display.write", display_write);
    registry.register("display.clear", display_clear);
    // Serial
    registry.register("serial.echo", serial_echo);
    // Filesystem
    registry.register("fs.list", fs_list);
    registry.register("fs.read", fs_read);
    registry.register("fs.write", fs_write);
    registry.register("fs.delete", fs_delete);
    registry.register("fs.mkdir", fs_mkdir);
    registry.register("fs.stat", fs_stat);
    // Networking
    registry.register("net.info", net_info);
    registry.register("net.tcp_connect", net_tcp_connect);
    registry.register("net.tcp_send", net_tcp_send);
    registry.register("net.tcp_recv", net_tcp_recv);
    registry.register("net.tcp_close", net_tcp_close);
    registry.register("net.http_get", net_http_get);
    // AI
    registry.register("ai.configure", ai_configure);
    registry.register("ai.chat", ai_chat);
    // Agent loop
    registry.register("agent.run", agent_run);
    registry.register("agent.status", agent_status);
    registry.register("agent.stop", agent_stop);
}

// ────────────────────────────────────────────────────────────────
// system.info
// ────────────────────────────────────────────────────────────────

fn system_info(
    _params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let mut r = BTreeMap::new();
    r.insert(String::from("name"), JsonValue::Str(String::from("agenticOS")));
    r.insert(String::from("version"), JsonValue::Str(String::from("0.1.0")));
    r.insert(String::from("arch"), JsonValue::Str(String::from("x86_64")));
    r.insert(String::from("uptime_ms"), JsonValue::Number(0));
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// system.capabilities
// ────────────────────────────────────────────────────────────────

fn system_capabilities(
    _params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let tools = vec![
        "system.info", "system.capabilities", "memory.stats",
        "display.write", "display.clear", "serial.echo",
        "fs.list", "fs.read", "fs.write", "fs.delete", "fs.mkdir", "fs.stat",
        "net.info", "net.tcp_connect", "net.tcp_send", "net.tcp_recv",
        "net.tcp_close", "net.http_get",
        "ai.configure", "ai.chat",
        "agent.run", "agent.status", "agent.stop",
    ];
    let arr: Vec<JsonValue> = tools.iter().map(|t| JsonValue::Str(String::from(*t))).collect();
    let mut r = BTreeMap::new();
    r.insert(String::from("tools"), JsonValue::Array(arr));
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// memory.stats
// ────────────────────────────────────────────────────────────────

fn memory_stats(
    _params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let (used, free, total) = crate::memory::heap_stats();
    let mut r = BTreeMap::new();
    r.insert(String::from("heap_used"), JsonValue::Number(used as i64));
    r.insert(String::from("heap_free"), JsonValue::Number(free as i64));
    r.insert(String::from("heap_total"), JsonValue::Number(total as i64));
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// display.write / display.clear
// ────────────────────────────────────────────────────────────────

fn display_write(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let text = match params.get("text") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: text"))),
    };
    crate::framebuffer::puts(text);
    let mut r = BTreeMap::new();
    r.insert(String::from("ok"), JsonValue::Bool(true));
    r.insert(String::from("chars_written"), JsonValue::Number(text.len() as i64));
    Ok(JsonValue::Object(r))
}

fn display_clear(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let r_c = params.get("r").and_then(|v| v.as_i64()).unwrap_or(0x00) as u8;
    let g_c = params.get("g").and_then(|v| v.as_i64()).unwrap_or(0x10) as u8;
    let b_c = params.get("b").and_then(|v| v.as_i64()).unwrap_or(0x30) as u8;
    crate::framebuffer::clear(r_c, g_c, b_c);
    let mut r = BTreeMap::new();
    r.insert(String::from("ok"), JsonValue::Bool(true));
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// serial.echo
// ────────────────────────────────────────────────────────────────

fn serial_echo(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let text = match params.get("text") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: text"))),
    };
    crate::serial::puts(text);
    let mut r = BTreeMap::new();
    r.insert(String::from("ok"), JsonValue::Bool(true));
    r.insert(String::from("echoed"), JsonValue::Str(String::from(text)));
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// fs.list — list directory contents
// ────────────────────────────────────────────────────────────────

fn fs_list(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let path = match params.get("path") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => "/",
    };
    match crate::fs::list(path) {
        Ok(entries) => {
            let arr: Vec<JsonValue> = entries.into_iter().map(JsonValue::Str).collect();
            let mut r = BTreeMap::new();
            r.insert(String::from("entries"), JsonValue::Array(arr));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// fs.read — read file contents
// ────────────────────────────────────────────────────────────────

fn fs_read(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let path = match params.get("path") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: path"))),
    };
    match crate::fs::read(path) {
        Ok(content) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("content"), JsonValue::Str(content));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// fs.write — write/create a file
// ────────────────────────────────────────────────────────────────

fn fs_write(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let path = match params.get("path") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: path"))),
    };
    let data = match params.get("data") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: data"))),
    };
    match crate::fs::write(path, data) {
        Ok(bytes) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("ok"), JsonValue::Bool(true));
            r.insert(String::from("bytes_written"), JsonValue::Number(bytes as i64));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// fs.delete — delete a file or empty directory
// ────────────────────────────────────────────────────────────────

fn fs_delete(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let path = match params.get("path") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: path"))),
    };
    match crate::fs::delete(path) {
        Ok(()) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("ok"), JsonValue::Bool(true));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// fs.mkdir — create a directory
// ────────────────────────────────────────────────────────────────

fn fs_mkdir(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let path = match params.get("path") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: path"))),
    };
    match crate::fs::mkdir(path) {
        Ok(()) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("ok"), JsonValue::Bool(true));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// fs.stat — file/directory metadata
// ────────────────────────────────────────────────────────────────

fn fs_stat(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let path = match params.get("path") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: path"))),
    };
    match crate::fs::stat(path) {
        Ok(stat) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("name"), JsonValue::Str(stat.name));
            r.insert(String::from("is_dir"), JsonValue::Bool(stat.is_dir));
            r.insert(String::from("size"), JsonValue::Number(stat.size as i64));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// net.info — network interface information
// ────────────────────────────────────────────────────────────────

fn net_info(
    _params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    match crate::net::net_info() {
        Some(info) => {
            let mac_str = format!(
                "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                info.mac[0], info.mac[1], info.mac[2],
                info.mac[3], info.mac[4], info.mac[5],
            );
            let ip_str = format!(
                "{}.{}.{}.{}",
                info.ip[0], info.ip[1], info.ip[2], info.ip[3],
            );
            let gw_str = format!(
                "{}.{}.{}.{}",
                info.gateway[0], info.gateway[1], info.gateway[2], info.gateway[3],
            );
            let dns_str = format!(
                "{}.{}.{}.{}",
                info.dns[0], info.dns[1], info.dns[2], info.dns[3],
            );

            let mut r = BTreeMap::new();
            r.insert(String::from("mac"), JsonValue::Str(mac_str));
            r.insert(String::from("ip"), JsonValue::Str(ip_str));
            r.insert(String::from("gateway"), JsonValue::Str(gw_str));
            r.insert(String::from("dns"), JsonValue::Str(dns_str));
            r.insert(String::from("status"), JsonValue::Str(String::from(info.status)));
            Ok(JsonValue::Object(r))
        }
        None => {
            let mut r = BTreeMap::new();
            r.insert(String::from("status"), JsonValue::Str(String::from("down")));
            r.insert(String::from("error"), JsonValue::Str(String::from("network not available")));
            Ok(JsonValue::Object(r))
        }
    }
}

// ────────────────────────────────────────────────────────────────
// net.tcp_connect — open a TCP connection
// ────────────────────────────────────────────────────────────────

fn net_tcp_connect(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let addr = match params.get("addr") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: addr"))),
    };
    let port = match params.get("port") {
        Some(JsonValue::Number(n)) => *n as u16,
        _ => return Err((-32602, String::from("missing param: port"))),
    };

    match crate::net::tcp_connect(addr, port) {
        Ok(handle) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("ok"), JsonValue::Bool(true));
            r.insert(String::from("handle"), JsonValue::Number(handle as i64));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// net.tcp_send — send data on a TCP connection
// ────────────────────────────────────────────────────────────────

fn net_tcp_send(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let handle = match params.get("handle") {
        Some(JsonValue::Number(n)) => *n as usize,
        _ => return Err((-32602, String::from("missing param: handle"))),
    };
    let data = match params.get("data") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: data"))),
    };

    match crate::net::tcp_send(handle, data.as_bytes()) {
        Ok(sent) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("ok"), JsonValue::Bool(true));
            r.insert(String::from("bytes_sent"), JsonValue::Number(sent as i64));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// net.tcp_recv — receive data from a TCP connection
// ────────────────────────────────────────────────────────────────

fn net_tcp_recv(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let handle = match params.get("handle") {
        Some(JsonValue::Number(n)) => *n as usize,
        _ => return Err((-32602, String::from("missing param: handle"))),
    };

    match crate::net::tcp_recv(handle) {
        Ok(data) => {
            // Try to interpret as UTF-8 string; fall back to lossy conversion.
            let text = match String::from_utf8(data.clone()) {
                Ok(s) => s,
                Err(_) => String::from_utf8_lossy(&data).into_owned(),
            };
            let mut r = BTreeMap::new();
            r.insert(String::from("data"), JsonValue::Str(text));
            r.insert(String::from("bytes_received"), JsonValue::Number(data.len() as i64));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// net.tcp_close — close a TCP connection
// ────────────────────────────────────────────────────────────────

fn net_tcp_close(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let handle = match params.get("handle") {
        Some(JsonValue::Number(n)) => *n as usize,
        _ => return Err((-32602, String::from("missing param: handle"))),
    };

    match crate::net::tcp_close(handle) {
        Ok(()) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("ok"), JsonValue::Bool(true));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// net.http_get — perform an HTTP GET request
// ────────────────────────────────────────────────────────────────

fn net_http_get(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    // Accept either {url} or {host, port, path}.
    if let Some(JsonValue::Str(url)) = params.get("url") {
        // Simple URL parsing: expect "http://host:port/path" or "http://host/path".
        let url = url.as_str();
        let stripped = if let Some(s) = url.strip_prefix("http://") {
            s
        } else {
            return Err((-32602, String::from("url must start with http://")));
        };

        // Split host:port from path.
        let (host_port, path) = match stripped.find('/') {
            Some(idx) => (&stripped[..idx], &stripped[idx..]),
            None => (stripped, "/"),
        };

        let (host, port) = match host_port.find(':') {
            Some(idx) => {
                let h = &host_port[..idx];
                let p: u16 = host_port[idx + 1..].parse().map_err(|_| {
                    (-32602, String::from("invalid port in url"))
                })?;
                (h, p)
            }
            None => (host_port, 80u16),
        };

        match crate::net::http_get(host, port, path) {
            Ok(body) => {
                let mut r = BTreeMap::new();
                r.insert(String::from("ok"), JsonValue::Bool(true));
                r.insert(String::from("body"), JsonValue::Str(body));
                Ok(JsonValue::Object(r))
            }
            Err(e) => Err((-32000, String::from(e))),
        }
    } else {
        // Use host, port, path params.
        let host = match params.get("host") {
            Some(JsonValue::Str(s)) => s.as_str(),
            _ => return Err((-32602, String::from("missing param: host (or url)"))),
        };
        let port = match params.get("port") {
            Some(JsonValue::Number(n)) => *n as u16,
            _ => 80,
        };
        let path = match params.get("path") {
            Some(JsonValue::Str(s)) => s.as_str(),
            _ => "/",
        };

        match crate::net::http_get(host, port, path) {
            Ok(body) => {
                let mut r = BTreeMap::new();
                r.insert(String::from("ok"), JsonValue::Bool(true));
                r.insert(String::from("body"), JsonValue::Str(body));
                Ok(JsonValue::Object(r))
            }
            Err(e) => Err((-32000, String::from(e))),
        }
    }
}

// ────────────────────────────────────────────────────────────────
// ai.configure — configure the AI subsystem with an API key
// ────────────────────────────────────────────────────────────────

fn ai_configure(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let api_key = match params.get("api_key") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: api_key"))),
    };

    let model = params.get("model").and_then(|v| v.as_str());

    crate::ai::configure(api_key, model);

    let mut r = BTreeMap::new();
    r.insert(String::from("ok"), JsonValue::Bool(true));
    r.insert(
        String::from("model"),
        JsonValue::Str(String::from(model.unwrap_or("claude-sonnet-4-20250514"))),
    );
    r.insert(
        String::from("tls"),
        JsonValue::Str(String::from(crate::net::tls::status())),
    );
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// ai.chat — send a prompt to Claude and get a response
// ────────────────────────────────────────────────────────────────

fn ai_chat(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let prompt = match params.get("prompt") {
        Some(JsonValue::Str(s)) => s.as_str(),
        _ => return Err((-32602, String::from("missing param: prompt"))),
    };

    let max_tokens = params.get("max_tokens").and_then(|v| v.as_i64()).map(|n| n as u32);

    match crate::ai::chat_with_options(prompt, max_tokens) {
        Ok(response) => {
            let mut r = BTreeMap::new();
            r.insert(String::from("ok"), JsonValue::Bool(true));
            r.insert(String::from("response"), JsonValue::Str(response));
            Ok(JsonValue::Object(r))
        }
        Err(e) => Err((-32000, String::from(e))),
    }
}

// ────────────────────────────────────────────────────────────────
// agent.run — start an autonomous agent loop
// ────────────────────────────────────────────────────────────────

fn agent_run(
    params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let goal = match params.get("goal") {
        Some(JsonValue::Str(s)) => s.clone(),
        _ => return Err((-32602, String::from("missing param: goal"))),
    };

    let max_iterations = params.get("max_iterations")
        .and_then(|v| v.as_i64())
        .unwrap_or(20) as u32;

    let max_tokens_per_turn = params.get("max_tokens")
        .and_then(|v| v.as_i64())
        .unwrap_or(4096) as u32;

    super::agentic::set_pending_goal(
        goal,
        max_iterations,
        max_tokens_per_turn,
    );

    let mut r = BTreeMap::new();
    r.insert(String::from("ok"), JsonValue::Bool(true));
    r.insert(String::from("status"), JsonValue::Str(String::from("started")));
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// agent.status — check agent loop state
// ────────────────────────────────────────────────────────────────

fn agent_status(
    _params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    let info = super::agentic::get_status();
    let mut r = BTreeMap::new();
    r.insert(String::from("status"), JsonValue::Str(info.status));
    r.insert(String::from("iteration"), JsonValue::Number(info.iteration as i64));
    r.insert(String::from("input_tokens"), JsonValue::Number(info.input_tokens));
    r.insert(String::from("output_tokens"), JsonValue::Number(info.output_tokens));
    if let Some(summary) = info.summary {
        r.insert(String::from("summary"), JsonValue::Str(summary));
    }
    Ok(JsonValue::Object(r))
}

// ────────────────────────────────────────────────────────────────
// agent.stop — request graceful stop of the agent loop
// ────────────────────────────────────────────────────────────────

fn agent_stop(
    _params: &BTreeMap<String, JsonValue>,
) -> Result<JsonValue, (i64, String)> {
    super::agentic::request_stop();
    let mut r = BTreeMap::new();
    r.insert(String::from("ok"), JsonValue::Bool(true));
    r.insert(String::from("message"), JsonValue::Str(String::from(
        "Stop requested. Takes effect after current API call."
    )));
    Ok(JsonValue::Object(r))
}

// ════════════════════════════════════════════════════════════════
// Tool definitions for Claude's tool_use API
// ════════════════════════════════════════════════════════════════

/// Return metadata for all tools that Claude is allowed to call
/// during an autonomous agent loop.
///
/// Excludes: agent.run, agent.status, agent.stop, ai.chat, ai.configure
/// (to prevent recursion).
pub fn tool_definitions() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "system.info",
            description: "Get OS name, version, and architecture",
            parameters: &[],
        },
        ToolDef {
            name: "system.capabilities",
            description: "List all available tools/methods",
            parameters: &[],
        },
        ToolDef {
            name: "memory.stats",
            description: "Get heap memory usage (used, free, total bytes)",
            parameters: &[],
        },
        ToolDef {
            name: "display.write",
            description: "Write text to the framebuffer display",
            parameters: &[("text", "string", true)],
        },
        ToolDef {
            name: "display.clear",
            description: "Clear the display with an optional RGB color",
            parameters: &[("r", "integer", false), ("g", "integer", false), ("b", "integer", false)],
        },
        ToolDef {
            name: "serial.echo",
            description: "Echo text to the serial console (COM1)",
            parameters: &[("text", "string", true)],
        },
        ToolDef {
            name: "fs.list",
            description: "List entries in a directory",
            parameters: &[("path", "string", false)],
        },
        ToolDef {
            name: "fs.read",
            description: "Read the contents of a file",
            parameters: &[("path", "string", true)],
        },
        ToolDef {
            name: "fs.write",
            description: "Write data to a file (creates if needed)",
            parameters: &[("path", "string", true), ("data", "string", true)],
        },
        ToolDef {
            name: "fs.delete",
            description: "Delete a file or empty directory",
            parameters: &[("path", "string", true)],
        },
        ToolDef {
            name: "fs.mkdir",
            description: "Create a directory",
            parameters: &[("path", "string", true)],
        },
        ToolDef {
            name: "fs.stat",
            description: "Get file/directory metadata (name, is_dir, size)",
            parameters: &[("path", "string", true)],
        },
        ToolDef {
            name: "net.info",
            description: "Get network interface info (IP, MAC, gateway, DNS)",
            parameters: &[],
        },
        ToolDef {
            name: "net.http_get",
            description: "Perform an HTTP GET request",
            parameters: &[("url", "string", true)],
        },
    ]
}
