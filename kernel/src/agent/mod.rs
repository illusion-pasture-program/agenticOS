// agent/mod.rs — Agent protocol server (JSON-RPC 2.0 over serial)
//
// The agent module provides the kernel's external API surface. An AI agent
// connects over serial (COM1), sends JSON-RPC 2.0 requests (one per line),
// and receives JSON-RPC 2.0 responses.
//
// Usage from the kernel main loop:
//   agent::init();
//   loop { agent::poll(); hlt(); }
//
// `poll()` is non-blocking: it reads whatever bytes are available on the
// serial port, buffers them, and processes complete lines.

pub mod protocol;
pub mod registry;
pub mod tools;
pub mod agentic;

use alloc::string::String;
use spin::Mutex;

use self::protocol::{format_error, format_response, RpcRequest};
use self::registry::Registry;

/// Maximum line length we'll accept (to prevent unbounded allocation from
/// a misbehaving sender). 64 KiB should be generous for any single request.
const MAX_LINE_LEN: usize = 64 * 1024;

/// Global agent state, protected by a spinlock.
static STATE: Mutex<Option<AgentState>> = Mutex::new(None);

/// Internal state for the agent protocol server.
struct AgentState {
    /// Bytes buffered so far for the current line.
    line_buf: String,
    /// The tool registry.
    registry: Registry,
}

/// Initialize the agent protocol server.
///
/// This sets up the tool registry with all built-in tools and prepares
/// the line buffer. Call this once during boot, after the heap is ready.
pub fn init() {
    let mut reg = Registry::new();
    tools::register_all(&mut reg);

    *STATE.lock() = Some(AgentState {
        line_buf: String::with_capacity(256),
        registry: reg,
    });

    crate::serial::puts("[agent] Protocol server initialized\n");
}

/// Poll for serial input and process any complete JSON-RPC requests.
///
/// This function is **non-blocking**: it reads whatever bytes are
/// currently available on the serial port (via `try_read()`), appends
/// them to an internal line buffer, and whenever a newline (`\n`) is
/// encountered it parses and dispatches the buffered line as a JSON-RPC
/// request.
///
/// Call this from the kernel's main loop (e.g. after each `hlt`).
pub fn poll() {
    // Try to acquire the lock. If someone else holds it, just return
    // (non-blocking). This can happen if an interrupt fires during poll.
    let mut guard = match STATE.try_lock() {
        Some(g) => g,
        None => return,
    };

    let state = match guard.as_mut() {
        Some(s) => s,
        None => return, // not yet initialized
    };

    // Read as many bytes as are available right now (non-blocking).
    loop {
        let byte = match crate::serial::try_read() {
            Some(b) => b,
            None => break, // no more data available
        };

        // Ignore carriage returns; we delimit on '\n' only.
        if byte == b'\r' {
            continue;
        }

        if byte == b'\n' {
            // We have a complete line. Process it.
            if !state.line_buf.is_empty() {
                let line = core::mem::replace(
                    &mut state.line_buf,
                    String::with_capacity(256),
                );
                process_line(&state.registry, &line);
            }
            continue;
        }

        // Guard against extremely long lines.
        if state.line_buf.len() >= MAX_LINE_LEN {
            // Discard the buffer and send an error.
            state.line_buf.clear();
            let resp = format_error(0, -32600, "request too large");
            send_response(&resp);
            continue;
        }

        // Buffer the byte (only accept valid ASCII/UTF-8).
        if byte.is_ascii() {
            state.line_buf.push(byte as char);
        }
        // Non-ASCII bytes are silently dropped (JSON-RPC is ASCII/UTF-8
        // and our manual parser handles the ASCII subset).
    }
}

/// Process a single complete line as a JSON-RPC 2.0 request.
fn process_line(registry: &Registry, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }

    // Parse the JSON-RPC request
    let request = match RpcRequest::from_json(line) {
        Ok(req) => req,
        Err((id, msg)) => {
            let resp = format_error(id, -32700, msg);
            send_response(&resp);
            return;
        }
    };

    // Dispatch to the tool registry
    match registry.dispatch(&request.method, &request.params) {
        Ok(result) => {
            let resp = format_response(request.id, &result);
            send_response(&resp);
        }
        Err((code, message)) => {
            let resp = format_error(request.id, code, &message);
            send_response(&resp);
        }
    }
}

/// Send a JSON-RPC response over serial, terminated by a newline.
fn send_response(json: &str) {
    crate::serial::puts(json);
    crate::serial::puts("\n");
}
