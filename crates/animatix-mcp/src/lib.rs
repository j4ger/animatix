//! Pure-sync Model Context Protocol (MCP) server core for Animatix.
//!
//! This crate intentionally has zero `tokio` and zero UI (`egui`) dependencies:
//! - [`protocol`]: JSON-RPC 2.0 and MCP `2025-03-26` / `2024-11-05` wire types.
//! - [`path_guard`]: Strict canonical workspace path sandbox.
//! - [`patch`]: Exact `search`/`replace` multi-hunk patch engine.
//! - [`spec`]: Compile-time embedded Animatix DSL cheatsheets (synced by `xtask`).
//! - [`tools`]: Tool schemas, safety annotations, and resource descriptors.
//! - [`server`]: Blocking stdio JSON-RPC 2.0 dispatcher and [`McpBackend`] trait.
//! - [`bridge`]: Local Studio Bridge IPC protocol, discovery records, and auth primitives.

pub mod bridge;
pub mod patch;
pub mod path_guard;
pub mod protocol;
pub mod server;
pub mod spec;
pub mod tools;

pub use bridge::{
    BRIDGE_DIR_ENV, BRIDGE_PROTOCOL_VERSION, BridgeAuthAck, BridgeAuthFrame, BridgeRequest,
    BridgeResponse, BridgeTransport, DiscoveryRecord, MAX_BRIDGE_AUTH_BYTES,
    MAX_BRIDGE_REQUEST_BYTES, MAX_BRIDGE_RESPONSE_BYTES, SavePolicy, SelectActorTarget,
    bridge_dir_path, constant_time_eq, ensure_bridge_dir, ensure_secure_dir,
    generate_session_token, is_process_alive, list_discovery_records, now_epoch_ms,
    read_bounded_line, read_bounded_line_with_deadline, remove_discovery_record, unix_socket_path,
    write_discovery_record,
};
pub use patch::{PatchError, PatchHunk, PatchOutcome, apply_hunks, normalize_lf};
pub use path_guard::{PathGuardError, WorkspacePathGuard};
pub use protocol::{
    CallToolResult, ContentBlock, JsonRpcError, JsonRpcRequest, JsonRpcResponse,
    PROTOCOL_VERSION_FALLBACK, PROTOCOL_VERSION_LATEST, ResourceContents, ResourceDefinition,
    ToolAnnotations, ToolDefinition, error_codes,
};
pub use server::{BackendError, McpBackend, McpServer};
pub use spec::{
    MAX_SPEC_RESPONSE_BYTES, SPEC_TOPICS, SpecSurface, SpecTopic, find_topic, lookup_spec_mcp,
    query_spec, query_spec_cli,
};
pub use tools::{resource_definitions, tool_definitions};
