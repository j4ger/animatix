//! `cargo xtask sync-docs`: generate or verify Markdown reference tables
//! (`docs/properties.md`, `docs/primitives.md`), structured Web API reference
//! (`web/app/src/generated/api-reference.json`), and LLM stdlib cheatsheet
//! (`.agents/skills/animatix-scene/references/stdlib-cheatsheet.md`) from Rust descriptors.

mod properties;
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

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("tools/xtask crate sits under workspace root")
        .to_path_buf()
}

fn execute_in(root: &Path, check: bool) -> Result<SyncOutcome, SyncError> {
    let groups = properties::load_validated_groups().map_err(|message| SyncError { message })?;

    let properties_path = root.join(PROPERTIES_DOC_PATH);
    let primitives_path = root.join(PRIMITIVES_DOC_PATH);
    let web_ref_path = root.join(WEB_REFERENCE_JSON_PATH);
    let stdlib_path = root.join(STDLIB_CHEATSHEET_PATH);

    let properties_existing = fs::read_to_string(&properties_path).map_err(|err| SyncError {
        message: format!("cannot read {}: {err}", properties_path.display()),
    })?;
    let properties_rendered = properties::render_tables(&properties_existing, &groups)
        .map_err(|message| SyncError { message })?;

    let primitives_existing = fs::read_to_string(&primitives_path).map_err(|err| SyncError {
        message: format!("cannot read {}: {err}", primitives_path.display()),
    })?;
    let primitives_rendered = properties::render_spatial_table(&primitives_existing)
        .map_err(|message| SyncError { message })?;

    let web_ref_rendered = web_reference::render_web_reference_json(&groups)
        .map_err(|message| SyncError { message })?;
    let web_ref_existing = match fs::read_to_string(&web_ref_path) {
        Ok(content) => Some(content),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(SyncError {
                message: format!("cannot read {}: {err}", web_ref_path.display()),
            });
        },
    };

    let stdlib_rendered = stdlib::render_stdlib_cheatsheet();
    let stdlib_existing = match fs::read_to_string(&stdlib_path) {
        Ok(content) => Some(content),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            return Err(SyncError {
                message: format!("cannot read {}: {err}", stdlib_path.display()),
            });
        },
    };

    let mut stale = Vec::new();
    if properties_rendered != properties_existing {
        stale.push(PROPERTIES_DOC_PATH);
    }
    if primitives_rendered != primitives_existing {
        stale.push(PRIMITIVES_DOC_PATH);
    }
    if web_ref_existing.as_deref() != Some(web_ref_rendered.as_str()) {
        stale.push(WEB_REFERENCE_JSON_PATH);
    }
    if stdlib_existing.as_deref() != Some(stdlib_rendered.as_str()) {
        stale.push(STDLIB_CHEATSHEET_PATH);
    }

    if check {
        if stale.is_empty() {
            return Ok(SyncOutcome::Synced {
                message: format!(
                    "Generated docs are up to date ({PROPERTIES_DOC_PATH}, {PRIMITIVES_DOC_PATH}, {WEB_REFERENCE_JSON_PATH}, {STDLIB_CHEATSHEET_PATH})"
                ),
            });
        }
        return Ok(SyncOutcome::Drifted {
            message: format!(
                "Generated reference docs are out of date ({}); run `cargo xtask sync-docs --write`",
                stale.join(", ")
            ),
        });
    }

    if properties_rendered != properties_existing {
        fs::write(&properties_path, &properties_rendered).map_err(|err| SyncError {
            message: format!("cannot write {}: {err}", properties_path.display()),
        })?;
    }
    if primitives_rendered != primitives_existing {
        fs::write(&primitives_path, &primitives_rendered).map_err(|err| SyncError {
            message: format!("cannot write {}: {err}", primitives_path.display()),
        })?;
    }
    if web_ref_existing.as_deref() != Some(web_ref_rendered.as_str()) {
        if let Some(parent) = web_ref_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| SyncError {
                message: format!("cannot create directory {}: {err}", parent.display()),
            })?;
        }
        fs::write(&web_ref_path, &web_ref_rendered).map_err(|err| SyncError {
            message: format!("cannot write {}: {err}", web_ref_path.display()),
        })?;
    }
    if stdlib_existing.as_deref() != Some(stdlib_rendered.as_str()) {
        if let Some(parent) = stdlib_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| SyncError {
                message: format!("cannot create directory {}: {err}", parent.display()),
            })?;
        }
        fs::write(&stdlib_path, &stdlib_rendered).map_err(|err| SyncError {
            message: format!("cannot write {}: {err}", stdlib_path.display()),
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
        assert!(table.contains("| `source` | `Str` | `String` | — | ✓ | `Audio`"));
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
}
