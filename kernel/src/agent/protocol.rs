// agent/protocol.rs — JSON-RPC 2.0 protocol types and minimal JSON parser
//
// This module provides:
//   - JsonValue: a simple JSON value enum
//   - RpcRequest: a parsed JSON-RPC 2.0 request
//   - Manual JSON parser (no serde, no_std compatible)
//   - Response/error formatting helpers

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::format;

// ────────────────────────────────────────────────────────────────
// JSON Value
// ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(i64),
    Str(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    /// Top-level entry point: parse a JSON value from a string.
    pub fn parse(input: &str) -> Result<JsonValue, &'static str> {
        let input = input.trim();
        let (val, rest) = parse_value(input)?;
        let rest = rest.trim();
        if !rest.is_empty() {
            return Err("trailing characters after JSON value");
        }
        Ok(val)
    }

    /// Convenience: try to get this value as a string slice.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Convenience: try to get this value as an i64.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Convenience: try to get this value as a bool.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Convenience: try to get this value as an object.
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(m) => Some(m),
            _ => None,
        }
    }

    /// Convenience: try to get this value as an array.
    pub fn as_array(&self) -> Option<&Vec<JsonValue>> {
        match self {
            JsonValue::Array(a) => Some(a),
            _ => None,
        }
    }

    /// Serialize this JsonValue back into a JSON string.
    pub fn to_json_string(&self) -> String {
        match self {
            JsonValue::Null => String::from("null"),
            JsonValue::Bool(true) => String::from("true"),
            JsonValue::Bool(false) => String::from("false"),
            JsonValue::Number(n) => format!("{}", n),
            JsonValue::Str(s) => {
                let mut out = String::with_capacity(s.len() + 2);
                out.push('"');
                for c in s.chars() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        c => out.push(c),
                    }
                }
                out.push('"');
                out
            }
            JsonValue::Array(arr) => {
                let mut out = String::from("[");
                for (i, v) in arr.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&v.to_json_string());
                }
                out.push(']');
                out
            }
            JsonValue::Object(map) => {
                let mut out = String::from("{");
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    // Key is always a string
                    out.push('"');
                    for c in k.chars() {
                        match c {
                            '"' => out.push_str("\\\""),
                            '\\' => out.push_str("\\\\"),
                            c => out.push(c),
                        }
                    }
                    out.push_str("\":");
                    out.push_str(&v.to_json_string());
                }
                out.push('}');
                out
            }
        }
    }
}

// ────────────────────────────────────────────────────────────────
// RPC Request
// ────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct RpcRequest {
    pub method: String,
    pub params: BTreeMap<String, JsonValue>,
    pub id: i64,
}

impl RpcRequest {
    /// Parse a JSON-RPC 2.0 request from a JSON string.
    /// Expected shape: {"jsonrpc":"2.0","method":"...","params":{...},"id":N}
    pub fn from_json(input: &str) -> Result<RpcRequest, (i64, &'static str)> {
        let val = JsonValue::parse(input).map_err(|e| (-1, e))?;

        let obj = match val {
            JsonValue::Object(m) => m,
            _ => return Err((-1, "request must be a JSON object")),
        };

        // Extract "id" (default to 0 if missing, to allow returning an error)
        let id = match obj.get("id") {
            Some(JsonValue::Number(n)) => *n,
            Some(_) => return Err((0, "id must be a number")),
            None => 0,
        };

        // Validate jsonrpc field
        match obj.get("jsonrpc") {
            Some(JsonValue::Str(v)) if v == "2.0" => {}
            _ => return Err((id, "missing or invalid jsonrpc field")),
        }

        // Extract method
        let method = match obj.get("method") {
            Some(JsonValue::Str(m)) => m.clone(),
            _ => return Err((id, "missing or invalid method field")),
        };

        // Extract params (default to empty object)
        let params = match obj.get("params") {
            Some(JsonValue::Object(p)) => p.clone(),
            Some(JsonValue::Null) | None => BTreeMap::new(),
            _ => return Err((id, "params must be an object or null")),
        };

        Ok(RpcRequest { method, params, id })
    }
}

// ────────────────────────────────────────────────────────────────
// Response Formatting
// ────────────────────────────────────────────────────────────────

/// Format a successful JSON-RPC 2.0 response.
pub fn format_response(id: i64, result: &JsonValue) -> String {
    let mut out = String::from("{\"jsonrpc\":\"2.0\",\"result\":");
    out.push_str(&result.to_json_string());
    out.push_str(",\"id\":");
    out.push_str(&format!("{}", id));
    out.push('}');
    out
}

/// Format a JSON-RPC 2.0 error response.
pub fn format_error(id: i64, code: i64, message: &str) -> String {
    let mut out = String::from("{\"jsonrpc\":\"2.0\",\"error\":{\"code\":");
    out.push_str(&format!("{}", code));
    out.push_str(",\"message\":");
    // Escape the message string
    out.push('"');
    for c in message.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out.push_str("},\"id\":");
    out.push_str(&format!("{}", id));
    out.push('}');
    out
}

// ────────────────────────────────────────────────────────────────
// Manual JSON Parser
// ────────────────────────────────────────────────────────────────

/// Skip whitespace at the beginning of a slice, returning the remainder.
fn skip_ws(input: &str) -> &str {
    let start = input
        .find(|c: char| !c.is_ascii_whitespace())
        .unwrap_or(input.len());
    &input[start..]
}

/// Parse any JSON value, returning the value and the remaining unparsed input.
fn parse_value(input: &str) -> Result<(JsonValue, &str), &'static str> {
    let input = skip_ws(input);
    if input.is_empty() {
        return Err("unexpected end of input");
    }

    match input.as_bytes()[0] {
        b'"' => parse_string(input).map(|(s, r)| (JsonValue::Str(s), r)),
        b'{' => parse_object(input),
        b'[' => parse_array(input),
        b't' | b'f' => parse_bool(input),
        b'n' => parse_null(input),
        b'-' | b'0'..=b'9' => parse_number(input),
        _ => Err("unexpected character in JSON"),
    }
}

/// Parse a JSON string value (the leading `"` must be present).
///
/// Returns the parsed string content and a slice of the remaining unparsed input.
fn parse_string(input: &str) -> Result<(String, &str), &'static str> {
    if !input.starts_with('"') {
        return Err("expected opening quote");
    }
    let after_quote = &input[1..]; // skip opening quote
    let bytes = after_quote.as_bytes();
    let mut result = String::new();
    let mut i: usize = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                // Found unescaped closing quote. Everything after it is the rest.
                return Ok((result, &after_quote[i + 1..]));
            }
            b'\\' => {
                // Escape sequence
                i += 1;
                if i >= bytes.len() {
                    return Err("unterminated escape sequence");
                }
                match bytes[i] {
                    b'"' => result.push('"'),
                    b'\\' => result.push('\\'),
                    b'/' => result.push('/'),
                    b'n' => result.push('\n'),
                    b'r' => result.push('\r'),
                    b't' => result.push('\t'),
                    b'b' => result.push('\u{0008}'),
                    b'f' => result.push('\u{000C}'),
                    b'u' => {
                        // Parse 4 hex digits
                        if i + 4 >= bytes.len() {
                            return Err("incomplete unicode escape");
                        }
                        let mut code: u32 = 0;
                        for _ in 0..4 {
                            i += 1;
                            let c = bytes[i];
                            let digit = match c {
                                b'0'..=b'9' => (c - b'0') as u32,
                                b'a'..=b'f' => (c - b'a' + 10) as u32,
                                b'A'..=b'F' => (c - b'A' + 10) as u32,
                                _ => return Err("invalid unicode escape digit"),
                            };
                            code = code * 16 + digit;
                        }
                        match char::from_u32(code) {
                            Some(c) => result.push(c),
                            None => return Err("invalid unicode codepoint"),
                        }
                    }
                    _ => return Err("invalid escape sequence"),
                }
                i += 1;
            }
            _ => {
                // Regular ASCII character. Since we're in a no_std kernel,
                // we only handle the ASCII subset for simplicity.
                result.push(bytes[i] as char);
                i += 1;
            }
        }
    }

    Err("unterminated string")
}

/// Parse a JSON number (integers only for simplicity).
fn parse_number(input: &str) -> Result<(JsonValue, &str), &'static str> {
    let bytes = input.as_bytes();
    let mut i = 0;

    // Optional leading minus
    if i < bytes.len() && bytes[i] == b'-' {
        i += 1;
    }

    // Digits
    if i >= bytes.len() || !bytes[i].is_ascii_digit() {
        return Err("expected digit in number");
    }

    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }

    // Skip over fractional part if present (we'll truncate to integer)
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }

    // Skip over exponent if present
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }

    let num_str = &input[..i];
    // Parse as i64 (for floats, we truncate)
    let value: i64 = if num_str.contains('.') || num_str.contains('e') || num_str.contains('E') {
        // Simple approach: parse integer part only
        let int_part = num_str.split('.').next().unwrap_or(num_str);
        int_part.parse::<i64>().map_err(|_| "invalid number")?
    } else {
        num_str.parse::<i64>().map_err(|_| "invalid number")?
    };

    Ok((JsonValue::Number(value), &input[i..]))
}

/// Parse a JSON boolean.
fn parse_bool(input: &str) -> Result<(JsonValue, &str), &'static str> {
    if input.starts_with("true") {
        Ok((JsonValue::Bool(true), &input[4..]))
    } else if input.starts_with("false") {
        Ok((JsonValue::Bool(false), &input[5..]))
    } else {
        Err("expected 'true' or 'false'")
    }
}

/// Parse a JSON null.
fn parse_null(input: &str) -> Result<(JsonValue, &str), &'static str> {
    if input.starts_with("null") {
        Ok((JsonValue::Null, &input[4..]))
    } else {
        Err("expected 'null'")
    }
}

/// Parse a JSON object: `{ "key": value, ... }`
fn parse_object(input: &str) -> Result<(JsonValue, &str), &'static str> {
    if !input.starts_with('{') {
        return Err("expected '{'");
    }
    let mut rest = skip_ws(&input[1..]);
    let mut map = BTreeMap::new();

    // Empty object
    if rest.starts_with('}') {
        return Ok((JsonValue::Object(map), &rest[1..]));
    }

    loop {
        // Parse key
        let rest_trimmed = skip_ws(rest);
        let (key, after_key) = parse_string(rest_trimmed)?;
        let after_key = skip_ws(after_key);

        // Expect ':'
        if !after_key.starts_with(':') {
            return Err("expected ':' after object key");
        }
        let after_colon = skip_ws(&after_key[1..]);

        // Parse value
        let (value, after_value) = parse_value(after_colon)?;
        map.insert(key, value);

        let after_value = skip_ws(after_value);

        if after_value.starts_with(',') {
            rest = skip_ws(&after_value[1..]);
            continue;
        } else if after_value.starts_with('}') {
            return Ok((JsonValue::Object(map), &after_value[1..]));
        } else {
            return Err("expected ',' or '}' in object");
        }
    }
}

/// Parse a JSON array: `[ value, ... ]`
fn parse_array(input: &str) -> Result<(JsonValue, &str), &'static str> {
    if !input.starts_with('[') {
        return Err("expected '['");
    }
    let mut rest = skip_ws(&input[1..]);
    let mut arr = Vec::new();

    // Empty array
    if rest.starts_with(']') {
        return Ok((JsonValue::Array(arr), &rest[1..]));
    }

    loop {
        let (value, after_value) = parse_value(rest)?;
        arr.push(value);

        let after_value = skip_ws(after_value);

        if after_value.starts_with(',') {
            rest = skip_ws(&after_value[1..]);
            continue;
        } else if after_value.starts_with(']') {
            return Ok((JsonValue::Array(arr), &after_value[1..]));
        } else {
            return Err("expected ',' or ']' in array");
        }
    }
}
