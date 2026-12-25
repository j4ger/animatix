//! `cargo xtask sync-docs`: generate or verify Markdown reference tables
//! (`docs/properties.md`, `docs/primitives.md`), structured Web API reference
//! (`web/app/src/generated/api-reference.json`), LLM stdlib cheatsheet
//! (`.agents/skills/animatix-scene/references/stdlib-cheatsheet.md`), and
//! marker-bounded skill reference blocks from Rust descriptors.

mod cheatsheets;
mod mcp_spec;
mod properties;
mod skills;
mod stdlib;
mod web_reference;

use std::fs;
use std::path::{Path, PathBuf};

use clap::Args as ClapArgs;
use tracing::error;

const PROPERTIES_DOC_PATH: &str = "docs/properties.md";
const PRIMITIVES_DOC_PATH: &str = "docs/primitives.md";
const WEB_REFERENCE_JSON_PATH: &str = "web/app/src/generated/api-reference.json";
const STDLIB_CHEATSHEET_PATH: &str =
    ".agents/skills/animatix-scene/references/stdlib-cheatsheet.md";
const ACTORS_CHEATSHEET_PATH: &str =
    ".agents/skills/animatix-scene/references/actors-cheatsheet.md";
const EFFECTS_CHEATSHEET_PATH: &str =
    ".agents/skills/animatix-scene/references/effects-cheatsheet.md";
const PROPERTIES_CHEATSHEET_PATH: &str =
    ".agents/skills/animatix-scene/references/properties-cheatsheet.md";
const SKILL_ENGINE_ESSENTIALS_PATH: &str =
    ".agents/skills/animatix-scene/references/engine-essentials.md";
const SKILL_COLORS_PATH: &str = ".agents/skills/animatix-scene/references/colors.md";
const SKILL_COMPONENTS_CHEATSHEET_PATH: &str =
    ".agents/skills/animatix-scene/references/components-cheatsheet.md";
const MCP_SPEC_SYNTAX_CARD_PATH: &str = "crates/animatix-mcp/spec/syntax-card.md";
const MCP_SPEC_ACTORS_PATH: &str = "crates/animatix-mcp/spec/actors.md";
const MCP_SPEC_PROPERTIES_PATH: &str = "crates/animatix-mcp/spec/properties.md";
const MCP_SPEC_STDLIB_PATH: &str = "crates/animatix-mcp/spec/stdlib.md";
const MCP_SPEC_EFFECTS_PATH: &str = "crates/animatix-mcp/spec/effects.md";
const MCP_SPEC_COMPONENTS_PATH: &str = "crates/animatix-mcp/spec/components.md";
const MCP_SPEC_ENGINE_PATH: &str = "crates/animatix-mcp/spec/engine.md";
const MCP_SPEC_COLORS_PATH: &str = "crates/animatix-mcp/spec/colors.md";

/// CLI argument bundle for `cargo xtask sync-docs`.
#[derive(ClapArgs, Debug)]
pub struct SyncDocsArgs {
    /// Check whether all generated documentation outputs are up to date without writing
    #[arg(long, conflicts_with = "write")]
    pub check: bool,

    /// Write updated generated documentation outputs (default when no flag is passed)
    #[arg(long, conflicts_with = "check")]
    pub write: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum SyncOutcome {
    Synced { message: String },
    Drifted { message: String },
}

#[derive(Debug, PartialEq, Eq)]
struct SyncError {
    message: String,
}

struct SyncTarget {
    rel_path: &'static str,
    abs_path: PathBuf,
    existing: Option<String>,
    rendered: String,
}

impl SyncTarget {
    fn is_stale(&self) -> bool {
        self.existing.as_deref() != Some(self.rendered.as_str())
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("tools/xtask crate sits under workspace root")
        .to_path_buf()
}

fn read_required(root: &Path, rel_path: &'static str) -> Result<(PathBuf, String), SyncError> {
    let abs_path = root.join(rel_path);
    let content = fs::read_to_string(&abs_path).map_err(|err| SyncError {
        message: format!("cannot read {}: {err}", abs_path.display()),
    })?;
    Ok((abs_path, content))
}

fn read_optional(
    root: &Path,
    rel_path: &'static str,
) -> Result<(PathBuf, Option<String>), SyncError> {
    let abs_path = root.join(rel_path);
    let content = match fs::read_to_string(&abs_path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(SyncError {
                message: format!("cannot read {}: {err}", abs_path.display()),
            });
        },
    };
    Ok((abs_path, content))
}

fn build_targets(root: &Path) -> Result<Vec<SyncTarget>, SyncError> {
    let groups = properties::load_validated_groups().map_err(|message| SyncError { message })?;

    let (properties_path, properties_existing) = read_required(root, PROPERTIES_DOC_PATH)?;
    let properties_rendered = properties::render_tables(&properties_existing, &groups)
        .map_err(|message| SyncError { message })?;

    let (primitives_path, primitives_existing) = read_required(root, PRIMITIVES_DOC_PATH)?;
    let primitives_rendered = properties::render_spatial_table(&primitives_existing)
        .map_err(|message| SyncError { message })?;

    let (web_ref_path, web_ref_existing) = read_optional(root, WEB_REFERENCE_JSON_PATH)?;
    let web_ref_rendered = web_reference::render_web_reference_json(&groups)
        .map_err(|message| SyncError { message })?;

    let (stdlib_path, stdlib_existing) = read_optional(root, STDLIB_CHEATSHEET_PATH)?;
    let stdlib_rendered = stdlib::render_stdlib_cheatsheet();

    let (actors_path, actors_existing) = read_optional(root, ACTORS_CHEATSHEET_PATH)?;
    let actors_rendered = cheatsheets::render_actors_cheatsheet(&groups);

    let (effects_path, effects_existing) = read_optional(root, EFFECTS_CHEATSHEET_PATH)?;
    let effects_rendered = cheatsheets::render_effects_cheatsheet(&groups);

    let (props_cs_path, props_cs_existing) = read_optional(root, PROPERTIES_CHEATSHEET_PATH)?;
    let props_cs_rendered = cheatsheets::render_properties_cheatsheet(&groups);

    let (essentials_path, essentials_existing) = read_required(root, SKILL_ENGINE_ESSENTIALS_PATH)?;
    let essentials_rendered = skills::render_engine_essentials(&essentials_existing)
        .map_err(|message| SyncError { message })?;

    let (colors_path, colors_existing) = read_required(root, SKILL_COLORS_PATH)?;
    let colors_rendered =
        skills::render_colors(&colors_existing).map_err(|message| SyncError { message })?;

    let (components_path, components_existing) =
        read_required(root, SKILL_COMPONENTS_CHEATSHEET_PATH)?;
    let components_rendered = skills::render_components_cheatsheet(&components_existing)
        .map_err(|message| SyncError { message })?;

    let (mcp_syntax_path, mcp_syntax_existing) = read_optional(root, MCP_SPEC_SYNTAX_CARD_PATH)?;
    let mcp_syntax_rendered = mcp_spec::render_syntax_card(&groups);
    let (mcp_actors_path, mcp_actors_existing) = read_optional(root, MCP_SPEC_ACTORS_PATH)?;
    let (mcp_props_path, mcp_props_existing) = read_optional(root, MCP_SPEC_PROPERTIES_PATH)?;
    let (mcp_stdlib_path, mcp_stdlib_existing) = read_optional(root, MCP_SPEC_STDLIB_PATH)?;
    let (mcp_effects_path, mcp_effects_existing) = read_optional(root, MCP_SPEC_EFFECTS_PATH)?;
    let (mcp_components_path, mcp_components_existing) =
        read_optional(root, MCP_SPEC_COMPONENTS_PATH)?;
    let (mcp_engine_path, mcp_engine_existing) = read_optional(root, MCP_SPEC_ENGINE_PATH)?;
    let (mcp_colors_path, mcp_colors_existing) = read_optional(root, MCP_SPEC_COLORS_PATH)?;

    Ok(vec![
        SyncTarget {
            rel_path: PROPERTIES_DOC_PATH,
            abs_path: properties_path,
            existing: Some(properties_existing),
            rendered: properties_rendered,
        },
        SyncTarget {
            rel_path: PRIMITIVES_DOC_PATH,
            abs_path: primitives_path,
            existing: Some(primitives_existing),
            rendered: primitives_rendered,
        },
        SyncTarget {
            rel_path: WEB_REFERENCE_JSON_PATH,
            abs_path: web_ref_path,
            existing: web_ref_existing,
            rendered: web_ref_rendered,
        },
        SyncTarget {
            rel_path: STDLIB_CHEATSHEET_PATH,
            abs_path: stdlib_path,
            existing: stdlib_existing,
            rendered: stdlib_rendered.clone(),
        },
        SyncTarget {
            rel_path: ACTORS_CHEATSHEET_PATH,
            abs_path: actors_path,
            existing: actors_existing,
            rendered: actors_rendered.clone(),
        },
        SyncTarget {
            rel_path: EFFECTS_CHEATSHEET_PATH,
            abs_path: effects_path,
            existing: effects_existing,
            rendered: effects_rendered.clone(),
        },
        SyncTarget {
            rel_path: PROPERTIES_CHEATSHEET_PATH,
            abs_path: props_cs_path,
            existing: props_cs_existing,
            rendered: props_cs_rendered.clone(),
        },
        SyncTarget {
            rel_path: SKILL_ENGINE_ESSENTIALS_PATH,
            abs_path: essentials_path,
            existing: Some(essentials_existing),
            rendered: essentials_rendered.clone(),
        },
        SyncTarget {
            rel_path: SKILL_COLORS_PATH,
            abs_path: colors_path,
            existing: Some(colors_existing),
            rendered: colors_rendered.clone(),
        },
        SyncTarget {
            rel_path: SKILL_COMPONENTS_CHEATSHEET_PATH,
            abs_path: components_path,
            existing: Some(components_existing),
            rendered: components_rendered.clone(),
        },
        SyncTarget {
            rel_path: MCP_SPEC_SYNTAX_CARD_PATH,
            abs_path: mcp_syntax_path,
            existing: mcp_syntax_existing,
            rendered: mcp_syntax_rendered,
        },
        SyncTarget {
            rel_path: MCP_SPEC_ACTORS_PATH,
            abs_path: mcp_actors_path,
            existing: mcp_actors_existing,
            rendered: actors_rendered.clone(),
        },
        SyncTarget {
            rel_path: MCP_SPEC_PROPERTIES_PATH,
            abs_path: mcp_props_path,
            existing: mcp_props_existing,
            rendered: props_cs_rendered.clone(),
        },
        SyncTarget {
            rel_path: MCP_SPEC_STDLIB_PATH,
            abs_path: mcp_stdlib_path,
            existing: mcp_stdlib_existing,
            rendered: stdlib_rendered.clone(),
        },
        SyncTarget {
            rel_path: MCP_SPEC_EFFECTS_PATH,
            abs_path: mcp_effects_path,
            existing: mcp_effects_existing,
            rendered: effects_rendered.clone(),
        },
        SyncTarget {
            rel_path: MCP_SPEC_COMPONENTS_PATH,
            abs_path: mcp_components_path,
            existing: mcp_components_existing,
            rendered: components_rendered,
        },
        SyncTarget {
            rel_path: MCP_SPEC_ENGINE_PATH,
            abs_path: mcp_engine_path,
            existing: mcp_engine_existing,
            rendered: essentials_rendered.clone(),
        },
        SyncTarget {
            rel_path: MCP_SPEC_COLORS_PATH,
            abs_path: mcp_colors_path,
            existing: mcp_colors_existing,
            rendered: colors_rendered.clone(),
        },
    ])
}

fn execute_in(root: &Path, check: bool) -> Result<SyncOutcome, SyncError> {
    let targets = build_targets(root)?;
    let stale: Vec<&str> = targets.iter().filter(|t| t.is_stale()).map(|t| t.rel_path).collect();

    if check {
        if stale.is_empty() {
            let paths: Vec<&str> = targets.iter().map(|t| t.rel_path).collect();
            return Ok(SyncOutcome::Synced {
                message: format!("Generated docs are up to date ({})", paths.join(", ")),
            });
        }
        return Ok(SyncOutcome::Drifted {
            message: format!(
                "Generated reference docs are out of date ({}); run `cargo xtask sync-docs --write`",
                stale.join(", ")
            ),
        });
    }

    for target in targets.iter().filter(|t| t.is_stale()) {
        if let Some(parent) = target.abs_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| SyncError {
                message: format!("cannot create directory {}: {err}", parent.display()),
            })?;
        }
        fs::write(&target.abs_path, &target.rendered).map_err(|err| SyncError {
            message: format!("cannot write {}: {err}", target.abs_path.display()),
        })?;
    }

    let summary = if stale.is_empty() {
        "Generated docs already up to date".to_owned()
    } else {
        format!("Updated generated docs: {}", stale.join(", "))
    };
    Ok(SyncOutcome::Synced { message: summary })
}

/// Run `cargo xtask sync-docs` and own its process exit code.
pub fn run(args: SyncDocsArgs) {
    let root = workspace_root();
    match execute_in(&root, args.check) {
        Ok(SyncOutcome::Synced { message }) => {
            println!("{message}");
            std::process::exit(0);
        },
        Ok(SyncOutcome::Drifted { message }) => {
            error!("{message}");
            std::process::exit(1);
        },
        Err(err) => {
            error!("{}", err.message);
            std::process::exit(2);
        },
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use animatix::timeline::PropertySchema;
    use animatix_syntax::schema::{PropertySpec, property_specs};

    use super::properties::{
        Group, ResolvedPropertyGroup, index_runtime_schema, index_specs, render_group_table,
        render_tables, resolve_group_rows, validate_group_coverage,
    };
    use super::web_reference::render_web_reference_json;
    use super::*;

    fn inputs() -> (Vec<PropertySpec>, HashMap<&'static str, &'static PropertySchema>) {
        let specs = property_specs();
        let runtime_by_name = index_runtime_schema().expect("unique runtime property names");
        (specs, runtime_by_name)
    }

    fn message(result: Result<(), String>) -> String {
        result.expect_err("expected validation error")
    }

    #[test]
    fn separates_box_dimensions_from_canvas_size() {
        let (spec_rows, runtime) = inputs();
        let specs = index_specs(&spec_rows).unwrap();
        let group = Group {
            id: "geometry".into(),
            properties: vec!["size".into()],
        };
        let rows = resolve_group_rows(&group, &specs, &runtime).unwrap();
        let table = render_group_table(&rows);
        let mut lines = table.lines().filter(|line| line.starts_with("| `size`"));
        let canvas = lines.next().unwrap();
        assert!(canvas.contains("`Vec2` | `Vec2`") && canvas.contains("`Rect`"));
        assert!(!canvas.contains("`Box3D`"));
        assert_eq!(lines.next(), Some("| `size` | `Vec3` | `Vec3` | ✓ | ✓ | `Box3D` |"));
        assert!(lines.next().is_none());
    }

    #[test]
    fn snapshot_source_is_a_declaration_only_actor_reference() {
        let (spec_rows, runtime) = inputs();
        let specs = index_specs(&spec_rows).unwrap();
        let group = Group {
            id: "media".into(),
            properties: vec!["source".into()],
        };
        let rows = resolve_group_rows(&group, &specs, &runtime).unwrap();
        let table = render_group_table(&rows);
        assert!(
            table.contains("| `source` | `Actor(Actor)` | `BuildTimeOnly` | — | — | `Snapshot` |")
        );
        assert!(table.contains("| `source` | `Str` | `String` | — | ✓ | `Image`, `Svg`, `Audio`"));
    }

    #[test]
    fn documents_mesh_declaration_properties_without_runtime_bindings() {
        let (spec_rows, mut runtime) = inputs();
        let specs = index_specs(&spec_rows).unwrap();
        let group = Group {
            id: "mesh-assets".into(),
            properties: vec!["texture".into(), "unit_scale".into()],
        };
        let rows = resolve_group_rows(&group, &specs, &runtime).unwrap();
        let table = render_group_table(&rows);
        assert!(table.contains("| `texture` | `Str` | `BuildTimeOnly` | — | — | `Mesh3D` |"));
        assert!(table.contains("| `unit_scale` | `Num` | `BuildTimeOnly` | — | — | `Mesh3D` |"));

        runtime.remove("legend");
        let group = Group {
            id: "legend".into(),
            properties: vec!["legend".into()],
        };
        assert!(
            message(validate_group_coverage(&[group], &specs, &runtime))
                .contains("property `legend` has no runtime binding")
        );
    }

    #[test]
    fn rejects_a_missing_table_marker() {
        let (spec_rows, runtime) = inputs();
        let specs = index_specs(&spec_rows).expect("unique property names");
        let group = Group {
            id: "legend".to_owned(),
            properties: vec!["legend".to_owned()],
        };
        let resolved = ResolvedPropertyGroup {
            id: group.id.clone(),
            rows: resolve_group_rows(&group, &specs, &runtime).unwrap(),
        };
        let error =
            render_tables("prose only", &[resolved]).expect_err("missing marker pair must fail");
        assert!(error.contains("marker pair"));
    }

    #[test]
    fn rejects_orphaned_generated_table_markers() {
        let (spec_rows, runtime) = inputs();
        let specs = index_specs(&spec_rows).expect("unique property names");
        let group = Group {
            id: "legend".to_owned(),
            properties: vec!["legend".to_owned()],
        };
        let resolved = ResolvedPropertyGroup {
            id: group.id.clone(),
            rows: resolve_group_rows(&group, &specs, &runtime).unwrap(),
        };
        let doc = concat!(
            "<!-- generated-property-table:legend:start -->\n",
            "table\n",
            "<!-- generated-property-table:legend:end -->\n",
            "<!-- generated-property-table:orphan:start -->\n",
            "stale table\n",
            "<!-- generated-property-table:orphan:end -->\n"
        );
        let error =
            render_tables(doc, &[resolved]).expect_err("unconfigured generated regions must fail");
        assert!(error.contains("marker pair"));
    }

    #[test]
    fn rejects_duplicate_and_unknown_group_properties() {
        let (spec_rows, runtime) = inputs();
        let specs = index_specs(&spec_rows).expect("unique property names");
        let duplicate = vec![
            Group {
                id: "first".to_owned(),
                properties: vec!["legend".to_owned()],
            },
            Group {
                id: "second".to_owned(),
                properties: vec!["legend".to_owned()],
            },
        ];
        assert!(
            message(validate_group_coverage(&duplicate, &specs, &runtime))
                .contains("more than one group")
        );

        let unknown = vec![Group {
            id: "unknown".to_owned(),
            properties: vec!["not_a_property".to_owned()],
        }];
        assert!(
            message(validate_group_coverage(&unknown, &specs, &runtime))
                .contains("unknown property")
        );
    }

    #[test]
    fn escapes_type_pipes_and_preserves_prose_around_tables() {
        let (spec_rows, runtime) = inputs();
        let specs = index_specs(&spec_rows).expect("unique property names");
        let group = Group {
            id: "legend".to_owned(),
            properties: vec!["legend".to_owned()],
        };
        let resolved = ResolvedPropertyGroup {
            id: group.id.clone(),
            rows: resolve_group_rows(&group, &specs, &runtime).unwrap(),
        };
        let doc = concat!(
            "Intro prose.\n",
            "<!-- generated-property-table:legend:start -->\n",
            "old table\n",
            "<!-- generated-property-table:legend:end -->\n",
            "Outro prose.\n"
        );
        let rendered = render_tables(doc, &[resolved]).expect("render table");
        assert!(rendered.starts_with("Intro prose.\n"));
        assert!(rendered.ends_with("Outro prose.\n"));
        assert!(rendered.contains("Bool \\| Str"), "type pipes must be escaped in Markdown");
    }

    #[test]
    fn web_reference_json_is_deterministic_and_populated() {
        let groups = properties::load_validated_groups().expect("load groups");
        let first = render_web_reference_json(&groups).expect("render json");
        let second = render_web_reference_json(&groups).expect("render json again");
        assert_eq!(first, second);

        let parsed: serde_json::Value = serde_json::from_str(&first).expect("valid JSON");
        assert_eq!(parsed["schema_version"], 1);
        assert!(parsed["actors"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(parsed["aliases"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(parsed["effects"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(parsed["callables"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(parsed["property_groups"].as_array().is_some_and(|a| !a.is_empty()));
    }

    #[test]
    fn workspace_generated_docs_are_in_sync() {
        let root = workspace_root();
        assert!(
            matches!(execute_in(&root, true), Ok(SyncOutcome::Synced { .. })),
            "generated docs are out of sync; run `cargo xtask sync-docs --write`"
        );
    }

    #[test]
    fn llm_cheatsheets_cover_actors_effects_and_properties_deterministically() {
        let groups = properties::load_validated_groups().expect("load groups");
        let actors = cheatsheets::render_actors_cheatsheet(&groups);
        let effects = cheatsheets::render_effects_cheatsheet(&groups);
        let props = cheatsheets::render_properties_cheatsheet(&groups);

        assert_eq!(actors, cheatsheets::render_actors_cheatsheet(&groups));
        assert_eq!(effects, cheatsheets::render_effects_cheatsheet(&groups));
        assert_eq!(props, cheatsheets::render_properties_cheatsheet(&groups));

        assert!(
            actors.contains("`Mask`")
                && actors.contains("`invert`")
                && actors.contains("`keep_clip`")
        );
        assert!(effects.contains("`Blur`") && effects.contains("`BackdropBlur`"));
        assert!(
            props.contains("`overflow`")
                && props.contains("`invert`")
                && props.contains("`keep_clip`")
        );
    }
}
