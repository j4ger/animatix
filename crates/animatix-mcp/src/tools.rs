//! MCP Tool & Resource definitions (JSON Schemas and safety annotations).

use serde_json::json;

use crate::protocol::{ResourceDefinition, ToolAnnotations, ToolDefinition};
use crate::spec::{SPEC_TOPICS, topic_slugs};

/// Return the 7 Phase 1 MCP tool definitions with JSON Schemas and safety annotations.
pub fn tool_definitions() -> Vec<ToolDefinition> {
    let topics: Vec<serde_json::Value> = topic_slugs().into_iter().map(Into::into).collect();

    vec![
        ToolDefinition {
            name: "get_studio_state".into(),
            description: "Inspect the current workspace state: mode (headless or studio), workspace root, discovered `.amx` files, active file, playhead time, and selection.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
            annotations: ToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "check_scene".into(),
            description: "Compile, typecheck, and semantically analyze an `.amx` file (zero-GPU). Returns structured diagnostics, scene duration, dimensions, and actors. Optionally runs static fast-tier layout/visibility audit.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to the `.amx` file relative to the workspace root."
                    },
                    "include_audit": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true, also run the zero-GPU fast-tier static audit."
                    }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "apply_patch".into(),
            description: "Apply exact search/replace hunks to an `.amx` file with compile-before-commit validation and narration-anchor protection. Rejects disk write if compilation produces errors (unless `allow_diagnostics: true`).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to an existing `.amx` file inside the workspace."
                    },
                    "hunks": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "search": { "type": "string", "description": "Exact text to replace." },
                                "replace": { "type": "string", "description": "Replacement text." },
                                "replace_all": { "type": "boolean", "default": false }
                            },
                            "required": ["search", "replace"],
                            "additionalProperties": false
                        }
                    },
                    "allow_diagnostics": {
                        "type": "boolean",
                        "default": false,
                        "description": "Allow committing to disk even if compilation produces Error diagnostics."
                    },
                    "allow_drop_narration": {
                        "type": "boolean",
                        "default": false,
                        "description": "Explicitly allow edits that remove narration anchors or break `///` narration paragraph fingerprints."
                    }
                },
                "required": ["path", "hunks"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: false,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "replace_scene".into(),
            description: "Create a new `.amx` file or replace an entire `.amx` scene with compile-before-commit validation and narration-anchor protection.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to the target `.amx` file inside the workspace."
                    },
                    "code": {
                        "type": "string",
                        "description": "Complete `.amx` source code."
                    },
                    "allow_diagnostics": {
                        "type": "boolean",
                        "default": false,
                        "description": "Allow committing to disk even if compilation produces Error diagnostics."
                    },
                    "allow_drop_narration": {
                        "type": "boolean",
                        "default": false,
                        "description": "Explicitly allow overwriting an existing file in a way that drops or invalidates narration anchors."
                    }
                },
                "required": ["path", "code"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: true,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "inspect_visual".into(),
            description: "Render an `.amx` scene offscreen as either a single frame (`mode: \"frame\"`) or a labeled contact-sheet storyboard (`mode: \"storyboard\"`). Returns an inline base64 image plus metadata.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to the `.amx` file inside the workspace."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["frame", "storyboard"],
                        "default": "frame",
                        "description": "Single frame render or multi-frame storyboard contact sheet."
                    },
                    "time_sec": {
                        "type": "number",
                        "minimum": 0.0,
                        "description": "Timestamp in seconds for `mode: \"frame\"` (defaults to 0.0)."
                    },
                    "times": {
                        "type": "array",
                        "items": { "type": "number", "minimum": 0.0 },
                        "maxItems": 9,
                        "description": "Explicit timestamps for `mode: \"storyboard\"` (optional; defaults to evenly spaced frames)."
                    },
                    "count": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 9,
                        "default": 4,
                        "description": "Number of evenly spaced frames for `mode: \"storyboard\"` when `times` is omitted."
                    },
                    "max_width": {
                        "type": "integer",
                        "minimum": 128,
                        "maximum": 1024,
                        "default": 768,
                        "description": "Maximum output image width in pixels (capped at 1024)."
                    },
                    "format": {
                        "type": "string",
                        "enum": ["jpeg", "png"],
                        "default": "jpeg",
                        "description": "Image encoding format (`jpeg` default q=85 for compact payloads, or lossless `png`)."
                    },
                    "output_path": {
                        "type": "string",
                        "description": "Optional workspace-relative path to also save the rendered image file."
                    }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "seek_preview".into(),
            description: "Request the connected Studio preview to seek to a timestamp (in headless mode, returns `applied: false` with a clear status message).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "time_sec": {
                        "type": "number",
                        "minimum": 0.0,
                        "description": "Target playhead timestamp in seconds."
                    }
                },
                "required": ["time_sec"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "lookup_spec".into(),
            description: "Read the binary-embedded Animatix DSL specification cheatsheets (always in sync with the installed version).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "topic": {
                        "type": "string",
                        "enum": topics,
                        "description": "Specification topic slug to retrieve."
                    },
                    "filter": {
                        "type": "string",
                        "description": "Optional case-insensitive keyword filter to narrow large specs (e.g. `opacity`, `spring`, `Card`)."
                    }
                },
                "required": ["topic"],
                "additionalProperties": false
            }),
            annotations: ToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
    ]
}

/// Return all MCP resource definitions exposed via `resources/list`.
pub fn resource_definitions() -> Vec<ResourceDefinition> {
    let mut resources: Vec<ResourceDefinition> = SPEC_TOPICS
        .iter()
        .map(|topic| ResourceDefinition {
            uri: format!("animatix://spec/{}", topic.slug),
            name: topic.title.into(),
            description: topic.description.into(),
            mime_type: "text/markdown".into(),
        })
        .collect();

    resources.push(ResourceDefinition {
        uri: "animatix://studio/state".into(),
        name: "Animatix Studio State".into(),
        description: "Live workspace and preview state snapshot in JSON format.".into(),
        mime_type: "application/json".into(),
    });

    resources
}
