// agent/registry.rs — Tool registry: maps method names to handler functions
//
// Each tool is a function that receives a params map and returns either
// a successful JsonValue or an (error_code, message) tuple.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::protocol::JsonValue;

/// Signature for a tool handler function.
///
/// Receives the `params` object from the JSON-RPC request and returns
/// either a result `JsonValue` or an `(error_code, error_message)` pair.
pub type ToolHandler = fn(&BTreeMap<String, JsonValue>) -> Result<JsonValue, (i64, String)>;

/// Metadata for a tool, used to generate Claude API tool definitions.
pub struct ToolDef {
    /// Dotted method name (e.g. "fs.write").
    pub name: &'static str,
    /// Human-readable description of the tool.
    pub description: &'static str,
    /// Parameters: (name, json_type, required).
    pub parameters: &'static [(&'static str, &'static str, bool)],
}

/// The tool registry. Holds a map from dotted method names to handler functions.
pub struct Registry {
    tools: BTreeMap<String, ToolHandler>,
}

impl Registry {
    /// Create a new, empty registry.
    pub fn new() -> Self {
        Registry {
            tools: BTreeMap::new(),
        }
    }

    /// Register a tool under the given method name (e.g. "system.info").
    pub fn register(&mut self, name: &str, handler: ToolHandler) {
        self.tools.insert(String::from(name), handler);
    }

    /// Dispatch a method call to the appropriate handler.
    ///
    /// Returns `Err((-32601, "Method not found"))` if the method is not registered.
    pub fn dispatch(
        &self,
        method: &str,
        params: &BTreeMap<String, JsonValue>,
    ) -> Result<JsonValue, (i64, String)> {
        match self.tools.get(method) {
            Some(handler) => handler(params),
            None => Err((-32601, String::from("Method not found"))),
        }
    }

    /// Return a sorted list of all registered tool names.
    pub fn list_tools(&self) -> Vec<String> {
        self.tools.keys().cloned().collect()
    }
}
