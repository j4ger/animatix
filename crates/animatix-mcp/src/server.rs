//! Pure-sync JSON-RPC 2.0 MCP server loop and request dispatcher.

use std::io::{BufRead, Write};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::protocol::{
    CallToolResult, JsonRpcRequest, JsonRpcResponse, ResourceContents, error_codes,
    is_valid_request_id, negotiate_protocol_version,
};
use crate::spec::find_topic;
use crate::tools::{resource_definitions, tool_definitions};

/// Backend error distinguishing JSON-RPC protocol errors from tool-level errors.
#[derive(Debug, Clone)]
pub enum BackendError {
    /// Invalid tool arguments (`-32602`).
    InvalidParams(String),
    /// Domain/execution error surfaced as `CallToolResult { isError: true }`.
    ToolError(String),
    /// Structured JSON domain error surfaced as `CallToolResult { isError: true }`.
    ToolErrorJson(Value),
}

/// Pluggable execution backend for `McpServer` (headless CLI in Phase 1, Studio bridge in Phase 2).
pub trait McpBackend {
    /// Server implementation version string advertised during `initialize`.
    fn server_version(&self) -> &str;

    /// Return current studio/workspace state as JSON.
    fn get_studio_state(&mut self) -> Result<Value, BackendError>;

    /// Return the active live Studio document `(path, source, is_dirty)` if available.
    fn get_active_source(&mut self) -> Result<Option<(String, String, bool)>, BackendError> {
        Ok(None)
    }

    /// Compile and analyze an `.amx` scene file.
    fn check_scene(&mut self, args: Value) -> Result<CallToolResult, BackendError>;

    /// Apply exact search/replace patch hunks with compile-before-commit validation.
    fn apply_patch(&mut self, args: Value) -> Result<CallToolResult, BackendError>;

    /// Create or replace an `.amx` scene with compile-before-commit validation.
    fn replace_scene(&mut self, args: Value) -> Result<CallToolResult, BackendError>;

    /// Render a single frame or storyboard contact sheet offscreen.
    fn inspect_visual(&mut self, args: Value) -> Result<CallToolResult, BackendError>;

    /// Seek preview playhead (no-op with `applied: false` in headless mode).
    fn seek_preview(&mut self, args: Value) -> Result<CallToolResult, BackendError>;
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LookupSpecArgs {
    #[serde(default = "default_spec_topic")]
    topic: String,
    #[serde(default)]
    filter: Option<String>,
}

fn default_spec_topic() -> String {
    "syntax-card".into()
}

/// Synchronous Model Context Protocol server over line-delimited JSON-RPC 2.0.
pub struct McpServer<B: McpBackend> {
    backend: B,
    init_requested: bool,
    initialized: bool,
}

impl<B: McpBackend> McpServer<B> {
    /// Create a new MCP server wrapping `backend`.
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            init_requested: false,
            initialized: false,
        }
    }

    /// Access the underlying backend (useful for tests).
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// Run the blocking line-delimited JSON-RPC 2.0 stdio loop until EOF.
    pub fn run_stdio<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> std::io::Result<()> {
        let mut line = String::new();
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line)?;
            if bytes == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(response) = self.handle_line(trimmed) {
                let encoded = serde_json::to_string(&response)
                    .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
                writer.write_all(encoded.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    /// Handle a single raw JSON-RPC line. Returns `None` for notifications (requests without `id`).
    pub fn handle_line(&mut self, line: &str) -> Option<JsonRpcResponse> {
        let raw_value: Value = match serde_json::from_str(line) {
            Ok(val) => val,
            Err(err) => {
                return Some(JsonRpcResponse::err(
                    Value::Null,
                    error_codes::PARSE_ERROR,
                    format!("JSON parse error: {err}"),
                    None,
                ));
            },
        };

        if !raw_value.is_object() {
            return Some(JsonRpcResponse::err(
                Value::Null,
                error_codes::INVALID_REQUEST,
                "JSON-RPC request must be a JSON object (batch arrays are not supported)",
                None,
            ));
        }

        let request: JsonRpcRequest = match serde_json::from_value(raw_value) {
            Ok(req) => req,
            Err(err) => {
                return Some(JsonRpcResponse::err(
                    Value::Null,
                    error_codes::INVALID_REQUEST,
                    format!("invalid JSON-RPC request: {err}"),
                    None,
                ));
            },
        };

        if request.jsonrpc != "2.0" {
            return request.id.map(|id| {
                JsonRpcResponse::err(
                    if is_valid_request_id(&id) {
                        id
                    } else {
                        Value::Null
                    },
                    error_codes::INVALID_REQUEST,
                    "unsupported jsonrpc version; expected \"2.0\"",
                    None,
                )
            });
        }

        // Notifications omit `id` and MUST NOT receive a response.
        let Some(id) = request.id else {
            if request.method == "notifications/initialized" && self.init_requested {
                self.initialized = true;
            }
            return None;
        };

        // Explicit `"id": null` or non-scalar `id` is invalid per JSON-RPC 2.0.
        if !is_valid_request_id(&id) {
            return Some(JsonRpcResponse::err(
                Value::Null,
                error_codes::INVALID_REQUEST,
                "JSON-RPC `id` must be a string or number (not null, boolean, array, or object)",
                None,
            ));
        }

        let response = self.dispatch_request(id, &request.method, request.params);
        Some(response)
    }

    fn dispatch_request(
        &mut self,
        id: Value,
        method: &str,
        params: Option<Value>,
    ) -> JsonRpcResponse {
        if !self.init_requested && !matches!(method, "initialize" | "ping") {
            return JsonRpcResponse::err(
                id,
                error_codes::INVALID_REQUEST,
                format!("server not initialized; call `initialize` before `{method}`"),
                None,
            );
        }

        match method {
            "initialize" => self.handle_initialize(id, params),
            "ping" => JsonRpcResponse::ok(id, json!({})),
            "tools/list" => JsonRpcResponse::ok(id, json!({ "tools": tool_definitions() })),
            "tools/call" => self.handle_tools_call(id, params),
            "resources/list" => {
                JsonRpcResponse::ok(id, json!({ "resources": resource_definitions() }))
            },
            "resources/read" => self.handle_resources_read(id, params),
            other => JsonRpcResponse::err(
                id,
                error_codes::METHOD_NOT_FOUND,
                format!("method not found: {other}"),
                None,
            ),
        }
    }

    fn handle_initialize(&mut self, id: Value, params: Option<Value>) -> JsonRpcResponse {
        let requested_version =
            params.as_ref().and_then(|p| p.get("protocolVersion")).and_then(Value::as_str);
        let negotiated = negotiate_protocol_version(requested_version);
        self.init_requested = true;

        JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": "animatix-mcp",
                    "version": self.backend.server_version()
                },
                "instructions": "Call `lookup_spec()` once (defaults to `syntax-card`, which covers most scenes) before writing Animatix DSL; avoid fetching all spec topics up front—only query another topic with a targeted `filter` if you need an unfamiliar actor/property or hit a compile error. Write directly with `replace_scene` or `apply_patch` (both compile-check and auto-audit on commit), then verify with `inspect_visual`."
            }),
        )
    }

    fn handle_tools_call(&mut self, id: Value, params: Option<Value>) -> JsonRpcResponse {
        let Some(params) = params else {
            return JsonRpcResponse::err(
                id,
                error_codes::INVALID_PARAMS,
                "missing params for tools/call",
                None,
            );
        };
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return JsonRpcResponse::err(
                id,
                error_codes::INVALID_PARAMS,
                "missing string field `name` in tools/call params",
                None,
            );
        };
        let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

        let outcome = match name {
            "get_studio_state" => validate_empty_object(&arguments)
                .and_then(|()| self.backend.get_studio_state())
                .and_then(|value| {
                    CallToolResult::json(&value).map_err(|err| {
                        BackendError::ToolError(format!("serialization error: {err}"))
                    })
                }),
            "check_scene" => self.backend.check_scene(arguments),
            "apply_patch" => self.backend.apply_patch(arguments),
            "replace_scene" => self.backend.replace_scene(arguments),
            "inspect_visual" => self.backend.inspect_visual(arguments),
            "seek_preview" => self.backend.seek_preview(arguments),
            "lookup_spec" => handle_lookup_spec(arguments),
            unknown => {
                return JsonRpcResponse::err(
                    id,
                    error_codes::INVALID_PARAMS,
                    format!("unknown tool: {unknown}"),
                    None,
                );
            },
        };

        match outcome {
            Ok(result) => {
                JsonRpcResponse::ok(id, serde_json::to_value(result).unwrap_or(json!({})))
            },
            Err(BackendError::InvalidParams(msg)) => {
                JsonRpcResponse::err(id, error_codes::INVALID_PARAMS, msg, None)
            },
            Err(BackendError::ToolError(msg)) => {
                let res = CallToolResult::error_text(msg);
                JsonRpcResponse::ok(id, serde_json::to_value(res).unwrap_or(json!({})))
            },
            Err(BackendError::ToolErrorJson(val)) => {
                let res = CallToolResult::error_json(&val)
                    .unwrap_or_else(|_| CallToolResult::error_text(val.to_string()));
                JsonRpcResponse::ok(id, serde_json::to_value(res).unwrap_or(json!({})))
            },
        }
    }

    fn handle_resources_read(&mut self, id: Value, params: Option<Value>) -> JsonRpcResponse {
        let Some(uri) = params.as_ref().and_then(|p| p.get("uri")).and_then(Value::as_str) else {
            return JsonRpcResponse::err(
                id,
                error_codes::INVALID_PARAMS,
                "missing string field `uri` in resources/read params",
                None,
            );
        };

        if let Some(slug) = uri.strip_prefix("animatix://spec/") {
            let Some(topic) = find_topic(slug) else {
                return JsonRpcResponse::err(
                    id,
                    error_codes::RESOURCE_NOT_FOUND,
                    format!("resource not found: {uri}"),
                    None,
                );
            };
            let item = ResourceContents {
                uri: uri.to_string(),
                mime_type: "text/markdown".into(),
                text: topic.content.to_string(),
            };
            return JsonRpcResponse::ok(id, json!({ "contents": [item] }));
        }

        if uri == "animatix://studio/state" {
            return match self.backend.get_studio_state() {
                Ok(state) => {
                    let text = serde_json::to_string_pretty(&state).unwrap_or_else(|_| "{}".into());
                    let item = ResourceContents {
                        uri: uri.to_string(),
                        mime_type: "application/json".into(),
                        text,
                    };
                    JsonRpcResponse::ok(id, json!({ "contents": [item] }))
                },
                Err(err) => JsonRpcResponse::err(
                    id,
                    error_codes::INTERNAL_ERROR,
                    format!("failed to read studio state: {err:?}"),
                    None,
                ),
            };
        }

        if uri == "animatix://studio/active-source" {
            return match self.backend.get_active_source() {
                Ok(Some((_path, source, _is_dirty))) => {
                    let item = ResourceContents {
                        uri: uri.to_string(),
                        mime_type: "text/plain".into(),
                        text: source,
                    };
                    JsonRpcResponse::ok(id, json!({ "contents": [item] }))
                },
                Ok(None) => JsonRpcResponse::err(
                    id,
                    error_codes::RESOURCE_NOT_FOUND,
                    "no active Live Studio document available",
                    None,
                ),
                Err(err) => JsonRpcResponse::err(
                    id,
                    error_codes::INTERNAL_ERROR,
                    format!("failed to read active studio source: {err:?}"),
                    None,
                ),
            };
        }

        JsonRpcResponse::err(
            id,
            error_codes::RESOURCE_NOT_FOUND,
            format!("resource not found: {uri}"),
            None,
        )
    }
}

fn validate_empty_object(arguments: &Value) -> Result<(), BackendError> {
    match arguments.as_object() {
        Some(map) if map.is_empty() => Ok(()),
        _ => Err(BackendError::InvalidParams(
            "`get_studio_state` does not accept any parameters".into(),
        )),
    }
}

fn handle_lookup_spec(arguments: Value) -> Result<CallToolResult, BackendError> {
    let args: LookupSpecArgs = serde_json::from_value(arguments)
        .map_err(|err| BackendError::InvalidParams(format!("invalid arguments: {err}")))?;
    match crate::spec::lookup_spec_mcp(&args.topic, args.filter.as_deref()) {
        Ok(text) => Ok(CallToolResult::text(text)),
        Err(msg) => Err(BackendError::ToolError(msg)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct DummyBackend;

    impl McpBackend for DummyBackend {
        fn server_version(&self) -> &str {
            "0.1.0-test"
        }

        fn get_studio_state(&mut self) -> Result<Value, BackendError> {
            Ok(json!({ "mode": "headless", "files": [] }))
        }

        fn get_active_source(&mut self) -> Result<Option<(String, String, bool)>, BackendError> {
            Ok(Some((
                "demo.amx".into(),
                "#0s
a: Circle(10)
"
                .into(),
                true,
            )))
        }

        fn check_scene(&mut self, _args: Value) -> Result<CallToolResult, BackendError> {
            Ok(CallToolResult::text("ok"))
        }

        fn apply_patch(&mut self, _args: Value) -> Result<CallToolResult, BackendError> {
            Ok(CallToolResult::text("patched"))
        }

        fn replace_scene(&mut self, _args: Value) -> Result<CallToolResult, BackendError> {
            Ok(CallToolResult::text("replaced"))
        }

        fn inspect_visual(&mut self, _args: Value) -> Result<CallToolResult, BackendError> {
            Ok(CallToolResult::text("rendered"))
        }

        fn seek_preview(&mut self, _args: Value) -> Result<CallToolResult, BackendError> {
            Ok(CallToolResult::json(&json!({ "applied": false })).unwrap())
        }
    }

    #[test]
    fn full_stdio_handshake_tools_and_resources() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":0,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            "\n",
            r#"[]"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"lookup_spec","arguments":{"topic":"syntax-card"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"method":"resources/read","params":{"uri":"animatix://spec/syntax-card"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":55,"method":"resources/read","params":{"uri":"animatix://studio/active-source"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":"animatix://spec/missing"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":7,"method":"unknown/method"}"#,
            "\n",
            "not valid json\n"
        );

        let mut server = McpServer::new(DummyBackend);
        let mut output = Vec::new();
        server.run_stdio(Cursor::new(input.as_bytes()), &mut output).unwrap();

        let text = String::from_utf8(output).unwrap();
        let responses: Vec<JsonRpcResponse> = text
            .lines()
            .map(|l| serde_json::from_str(l).expect("valid JSON-RPC response line"))
            .collect();

        // 11 responses total (notification produces no response).
        assert_eq!(responses.len(), 12);
        assert_eq!(responses[0].error.as_ref().unwrap().code, error_codes::INVALID_REQUEST); // pre-init
        assert_eq!(responses[1].error.as_ref().unwrap().code, error_codes::INVALID_REQUEST); // id: null
        assert_eq!(responses[2].error.as_ref().unwrap().code, error_codes::INVALID_REQUEST); // batch array
        assert_eq!(responses[3].result.as_ref().unwrap()["protocolVersion"], "2025-03-26");
        assert!(responses[4].result.is_some()); // ping
        assert_eq!(responses[5].result.as_ref().unwrap()["tools"].as_array().unwrap().len(), 7);
        assert_eq!(responses[6].result.as_ref().unwrap()["isError"], false);
        assert!(
            responses[7].result.as_ref().unwrap()["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Animatix DSL Syntax Card")
        );
        assert!(
            responses[8].result.as_ref().unwrap()["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Circle(10)")
        );
        assert_eq!(responses[9].error.as_ref().unwrap().code, error_codes::RESOURCE_NOT_FOUND);
        assert_eq!(responses[10].error.as_ref().unwrap().code, error_codes::METHOD_NOT_FOUND);
        assert_eq!(responses[11].error.as_ref().unwrap().code, error_codes::PARSE_ERROR);
    }
}
