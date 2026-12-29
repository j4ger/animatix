//! MCP Tool & Resource definitions (JSON Schemas and safety annotations).

use serde_json::json;

use crate::protocol::{ResourceDefinition, ToolAnnotations, ToolDefinition};
use crate::spec::{SPEC_TOPICS, topic_slugs};

/// Return the 7 MCP tool definitions with JSON Schemas and safety annotations.
pub fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        get_studio_state_tool(),
        check_scene_tool(),
        apply_patch_tool(),
        replace_scene_tool(),
        inspect_visual_tool(),
        seek_preview_tool(),
        lookup_spec_tool(),
    ]
}

fn get_studio_state_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_studio_state".into(),
        description: "Inspect the current workspace state: mode (`studio_live` or `headless`), workspace root, discovered `.amx` files (default hidden/build dirs excluded and merged with `.gitignore`), active file, dirty status, playhead time, canvas selection, diagnostics, and modal status.".into(),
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
    }
}

fn check_scene_tool() -> ToolDefinition {
    ToolDefinition {
        name: "check_scene".into(),
        description: "Compile, typecheck, and run zero-GPU static layout/visibility audit (`audit.brief`) on an `.amx` file, returning diagnostics, `source_sha256`, and prioritized audit findings by default. In `studio_live` mode, omitting `path` checks the active live editor buffer (including unsaved edits); set `include_source: true` to also return the exact checked source text.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the `.amx` file relative to the workspace root (optional in `studio_live` mode to check the active buffer)."
                },
                "entry_path": {
                    "type": "string",
                    "description": "Optional entry `.amx` file to compile and audit in full context (useful after editing an imported component or library module; returns `source_sha256` for `entry_path` alongside `target_path` and `target_source_sha256` for `path`)."
                },
                "include_audit": {
                    "type": "boolean",
                    "default": true,
                    "description": "Run the zero-GPU fast-tier static audit and return a bounded brief report with prioritized anchors and `next_action` (defaults to `true`; pass `false` for compile-only checks)."
                },
                "include_source": {
                    "type": "boolean",
                    "default": false,
                    "description": "When true, include the exact checked `.amx` source text (including unsaved Live Studio buffer edits) in the response."
                },
                "scene": {
                    "type": "string",
                    "description": "Optional scene name to scope static audit checks in multi-scene compositions."
                },
                "candidates": {
                    "type": "boolean",
                    "default": false,
                    "description": "When `include_audit` is true, also surface candidate-tier Info findings (`overlap.*`, `spatial.clearance`, `connector.border-clearance`, `keyframe.redundant`, `beat.static*`) and 3D penetration/coplanar-face checks. High-signal Info findings (`entrance.orphan-text`, `text.small-at-display`, `text.low-opacity`, `actor.clipped`, `plot.empty-path`, `layout.marker-unused`) surface by default."
                },
                "policy": {
                    "type": "string",
                    "enum": ["default", "site", "shorts"],
                    "default": "default",
                    "description": "Static audit policy profile (`default`, `site`, or portrait `shorts` safe-area checks)."
                },
                "times": {
                    "type": "array",
                    "items": { "type": "number", "minimum": 0.0 },
                    "maxItems": 16,
                    "description": "Optional exact timestamps in seconds to evaluate instead of the automatic sample grid."
                },
                "display_width": {
                    "type": "integer",
                    "minimum": 128,
                    "maximum": 3840,
                    "description": "Optional target display width in pixels to check readable text height at that viewport width."
                },
                "include_layout": {
                    "type": "boolean",
                    "default": false,
                    "description": "When true, include per-sample visible actor screen bounds, centers, sizes, and declaration line numbers (`layout`)."
                }
            },
            "additionalProperties": false
        }),
        annotations: ToolAnnotations {
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
    }
}

fn apply_patch_tool() -> ToolDefinition {
    ToolDefinition {
        name: "apply_patch".into(),
        description: "Apply exact search/replace hunks to an `.amx` file with compile-before-commit validation, narration-anchor protection, and automatic zero-GPU `audit.brief` + `source_sha256` on commit (no extra `check_scene` call needed). In `studio_live` mode for the active file, commits atomically to the live buffer with single-step Ctrl+Z undo, TimelineDiff auto-seek, and `save_policy` disk sync.".into(),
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
                    "description": "Allow committing even if compilation produces Error diagnostics."
                },
                "allow_drop_narration": {
                    "type": "boolean",
                    "default": false,
                    "description": "Explicitly allow edits that remove narration anchors or break `///` narration paragraph fingerprints."
                },
                "save_policy": {
                    "type": "string",
                    "enum": ["auto_if_clean", "buffer_only", "save"],
                    "default": "auto_if_clean",
                    "description": "Disk persistence policy in `studio_live` mode (default: save automatically if the buffer was clean before the patch)."
                },
                "auto_seek": {
                    "type": "boolean",
                    "default": true,
                    "description": "In `studio_live` mode, automatically seek the playhead to the earliest changed keyframe."
                },
                "expected_sha256": {
                    "type": "string",
                    "description": "Optional SHA-256 hex digest from a prior `check_scene` or edit response (`target_source_sha256` when `check_scene` used `entry_path`); rejects the write with `STALE_SOURCE` if the file or live Studio buffer changed."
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
    }
}

fn replace_scene_tool() -> ToolDefinition {
    ToolDefinition {
        name: "replace_scene".into(),
        description: "Create a new `.amx` file or replace an entire `.amx` scene with compile-before-commit validation, narration-anchor protection, and automatic zero-GPU `audit.brief` + `source_sha256` on commit (no extra `check_scene` call needed). In `studio_live` mode for the active file, commits atomically into the live editor with single-step Ctrl+Z undo.".into(),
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
                    "description": "Allow committing even if compilation produces Error diagnostics."
                },
                "allow_drop_narration": {
                    "type": "boolean",
                    "default": false,
                    "description": "Explicitly allow overwriting an existing file in a way that drops or invalidates narration anchors."
                },
                "save_policy": {
                    "type": "string",
                    "enum": ["auto_if_clean", "buffer_only", "save"],
                    "default": "auto_if_clean",
                    "description": "Disk persistence policy in `studio_live` mode."
                },
                "auto_seek": {
                    "type": "boolean",
                    "default": true,
                    "description": "In `studio_live` mode, automatically seek the playhead to the earliest changed keyframe."
                },
                "expected_sha256": {
                    "type": "string",
                    "description": "Optional SHA-256 hex digest from a prior `check_scene` or edit response (`target_source_sha256` when `check_scene` used `entry_path`); rejects the write with `STALE_SOURCE` if the file or live Studio buffer changed."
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
    }
}

fn inspect_visual_tool() -> ToolDefinition {
    ToolDefinition {
        name: "inspect_visual".into(),
        description: "Render an `.amx` scene offscreen as either a single frame (`mode: \"frame\"`) or a labeled contact-sheet storyboard (`mode: \"storyboard\"`). In `studio_live` mode, renders the active live buffer (including unsaved edits) when `path` is omitted or matches the active file.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the `.amx` file inside the workspace (optional in `studio_live` mode to render the active buffer)."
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
                    "description": "Explicit timestamps for `mode: \"storyboard\"` (optional; omit to auto-sample semantic chapter beats via `count`)."
                },
                "count": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 9,
                    "default": 4,
                    "description": "Maximum number of frames for `mode: \"storyboard\"` when `times` is omitted (multi-scene targets sample per-chapter `rest` frames at `count = chapters` and paired `mid + rest` motion/resting beats at `count = 2 * chapters`, falling back to evenly spaced frames)."
                },
                "max_width": {
                    "type": "integer",
                    "minimum": 128,
                    "maximum": 1920,
                    "default": 768,
                    "description": "Maximum output image width in pixels (default 768, capped at 1920 for full-resolution delivery checks)."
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
                },
                "include_layout": {
                    "type": "boolean",
                    "default": false,
                    "description": "When true, include zero-GPU visible actor screen bounds, centers, sizes, and source lines (`layout`) for the rendered timestamp(s)."
                }
            },
            "additionalProperties": false
        }),
        annotations: ToolAnnotations {
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
    }
}

fn seek_preview_tool() -> ToolDefinition {
    ToolDefinition {
        name: "seek_preview".into(),
        description: "Move the connected Live Studio preview playhead, switch active scene, or select an actor target (in headless mode, returns `applied: false`).".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "time_sec": {
                    "type": "number",
                    "minimum": 0.0,
                    "description": "Target playhead timestamp in seconds."
                },
                "scene": {
                    "type": "string",
                    "description": "Optional scene name to switch to in multi-scene compositions."
                },
                "select_actor": {
                    "type": "object",
                    "properties": {
                        "scene": { "type": "string", "description": "Optional scene name for multi-scene compositions." },
                        "label": { "type": "string", "description": "Actor label to highlight in the Studio canvas." }
                    },
                    "required": ["label"],
                    "additionalProperties": false
                }
            },
            "additionalProperties": false
        }),
        annotations: ToolAnnotations {
            read_only_hint: false,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
    }
}

fn lookup_spec_tool() -> ToolDefinition {
    let topic_list = topic_slugs().join(", ");
    ToolDefinition {
        name: "lookup_spec".into(),
        description: "Read or search the binary-embedded Animatix DSL specification cheatsheets (always in sync with the installed version). Start with default `syntax-card` once—it covers most scenes. Query other topics (`actors`, `properties`, `stdlib`, `effects`, `components`, `engine`, `colors`), `std/*` modules (`std/fx`, `std/layout`, `std/diagram`, `std/media`), or direct symbol names with a targeted `filter` (`|` OR alternation and multi-keyword supported, definition-ranked across topics) on demand; avoid dumping all topics up front.".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "topic": {
                    "type": "string",
                    "default": "syntax-card",
                    "description": format!("Specification topic slug ({topic_list}), `std/*` module (`std/fx`, `std/layout`, `std/diagram`, `std/media`), or direct symbol query (defaults to `syntax-card`).")
                },
                "filter": {
                    "type": "string",
                    "description": "Optional case-insensitive keyword filter (supports `a | b` OR alternation and space/comma-separated keywords like `shadow, opacity` or `fade_in`; automatically searches across topics if not found in `topic`)."
                }
            },
            "additionalProperties": false
        }),
        annotations: ToolAnnotations {
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: false,
        },
    }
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

    resources.push(ResourceDefinition {
        uri: "animatix://studio/active-source".into(),
        name: "Animatix Studio Active Source".into(),
        description: "Current in-memory `.amx` source code of the active Live Studio document (including unsaved edits).".into(),
        mime_type: "text/plain".into(),
    });

    resources
}
