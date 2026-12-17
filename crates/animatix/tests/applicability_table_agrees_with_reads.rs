//! The `Applicable` table must agree with what the primitives actually read.
//!
//! Rows drive the inspector, plan slot filter and `inapplicable-property` lint.
//! Omitting a reader can hide a working property (e.g. `Legend.font_size`).
//!
//! This check covers `Actors` and `ShapeKinds` (expanded through the built-in
//! catalog), not general capability predicates such as `TextLike`. It scans
//! each primitive's own source for name literals followed by `=>` or `==`;
//! shared helpers and typed reads are not attributed to a primitive.

use std::collections::BTreeMap;
use std::path::Path;

/// Explicit actor types by property (both `Applicable::Actors` and catalog `own_properties`).
fn actor_rows() -> BTreeMap<String, Vec<String>> {
    let mut rows: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for desc in animatix_core::property::PROPERTY_DESCRIPTORS {
        if let animatix_core::caps::Applicable::Actors(actors) = desc.applicable {
            rows.insert(desc.name.to_string(), actors.iter().map(|s| s.to_string()).collect());
        }
    }
    for info in animatix_core::builtins::CATALOG {
        let Some(ty) = info.static_type_name() else {
            continue;
        };
        for &prop in info.own_properties {
            let entry = rows.entry(prop.to_string()).or_default();
            if !entry.iter().any(|existing| existing == ty) {
                entry.push(ty.to_string());
            }
        }
    }
    rows
}

/// Actor types by property, expanded from `ShapeKinds` via catalog `caps.shape`.
fn shape_kind_rows() -> BTreeMap<String, Vec<String>> {
    let mut rows = BTreeMap::new();
    for desc in animatix_core::property::PROPERTY_DESCRIPTORS {
        if let animatix_core::caps::Applicable::ShapeKinds(kinds) = desc.applicable {
            let mut types: Vec<String> = animatix_core::builtins::CATALOG
                .iter()
                .filter_map(|info| {
                    let ty = info.static_type_name()?;
                    let caps = animatix_core::builtins::caps_from_info(info);
                    caps.shape.is_some_and(|shape| kinds.contains(&shape)).then(|| ty.to_string())
                })
                .collect();
            types.sort();
            rows.insert(desc.name.to_string(), types);
        }
    }
    rows
}

/// Raw source scan: `"name" =>` arms and comparisons with the literal before `==`.
/// Not a Rust lexer; a matching expression in a comment can count.
fn read_properties(source: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let Some(close) = source[i + 1..].find('"') else {
            break;
        };
        let word = &source[i + 1..i + 1 + close];
        i = i + close + 2;
        if word.is_empty() || !word.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            continue;
        }
        let tail = source[i..].trim_start();
        if tail.starts_with("=>") || tail.starts_with("==") {
            names.push(word.to_string());
        }
    }
    names.sort();
    names.dedup();
    names
}

#[test]
fn bar_chart_gap_is_applicable_to_bar_chart() {
    // BarChart reads gap in the plot builder, outside the primitive scan.
    // Leaving it out of the row hid its working spacing control in the inspector.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let rows = actor_rows();
    let gap_types = rows
        .get("gap")
        .expect("the table has no `gap` row — the row was renamed or removed");
    assert!(
        gap_types.iter().any(|ty| ty == "BarChart"),
        "`BarChart` reads `gap` as the bar spacing but the row lists {gap_types:?}"
    );

    let plot_rs = std::fs::read_to_string(manifest.join("src/timeline/build/plot/bars.rs"))
        .expect("plot builder");
    assert!(
        read_properties(&plot_rs).iter().any(|name| name == "gap"),
        "the plot builder no longer reads `gap` — drop this test with the read"
    );
}

#[test]
fn every_actor_row_covers_the_type_that_reads_it() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut rows = actor_rows();
    let shape_rows = shape_kind_rows();
    assert!(
        !shape_rows.is_empty(),
        "expected at least one `ShapeKinds` row, got {:?}",
        shape_rows.keys().collect::<Vec<_>>()
    );
    for (property, types) in &shape_rows {
        assert!(
            !types.is_empty(),
            "`{property}` is declared for a shape kind no catalog actor has"
        );
    }
    rows.extend(shape_rows);
    assert!(
        rows.len() >= 39,
        "expected to parse the Actors- and ShapeKinds-shaped rows, got {} — the parser and the \
         table have drifted",
        rows.len()
    );

    let dir = manifest.join("src/primitives");
    let mut disagreements: Vec<String> = Vec::new();
    let mut audited = 0;
    for entry in std::fs::read_dir(&dir).expect("primitives directory") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("primitive source");
        // A file can declare helper structs before the primitive itself, so
        // scan every `pub struct` and take the one named `…Primitive`.
        let Some(ty) = source
            .split("pub struct ")
            .skip(1)
            .filter_map(|rest| rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next())
            .find_map(|name| name.strip_suffix("Primitive"))
            .map(str::to_string)
        else {
            continue;
        };
        let ty = ty.as_str();
        audited += 1;
        for prop in read_properties(&source) {
            if let Some(types) = rows.get(&prop)
                && !types.iter().any(|declared| declared == ty)
            {
                disagreements.push(format!(
                    "{}: {ty} reads \"{prop}\" but the row lists {:?}",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                    types
                ));
            }
        }
    }

    assert!(
        audited >= 20,
        "only {audited} primitives were audited — the file convention changed"
    );
    assert!(
        disagreements.is_empty(),
        "the applicability table disagrees with the primitives:\n{}",
        disagreements.join("\n")
    );
}

/// Exemptions to the literal scan: typed lanes, renamed tags, or a deferred
/// property with a diagnostic. Each exemption names its reader or warning.
const READ_WITHOUT_A_NAME_STRING: &[(&str, &str)] = &[
    (
        "ascent",
        "Applicable::Never; written and read as the `Ascent` lane by font metrics",
    ),
    (
        "descent",
        "Applicable::Never; written and read as the `Descent` lane by font metrics",
    ),
    ("char_progress", "read as `world.text(id).char_progress` (typewriter reveal)"),
    (
        "min_width",
        "read as the Taffy `constraints.min_width` the layout builder fills",
    ),
    (
        "min_height",
        "read as the Taffy `constraints.min_height` the layout builder fills",
    ),
    (
        "max_height",
        "read as the Taffy `constraints.max_height` the layout builder fills",
    ),
    ("standoff", "read as `track.geometry.callout_standoff`"),
    ("to_offset", "read as `track.geometry.callout_to_offset`"),
    ("bounds", "binding tag is `filter_bounds`, read as `Tagged(\"filter_bounds\")`"),
    ("place", "binding tag is `callout_place`, read as `Tagged(\"callout_place\")`"),
    (
        "perspective",
        "deferred: focal length for the planned 2.5D perspective tilt (roadmap); no consumer \
         yet, so `build/actor.rs` warns `unimplemented-property` when it is authored",
    ),
];

/// Check the inverse of actor applicability: bound names should have readers.
/// A quoted name anywhere in the scanned engine/text sources counts; comments
/// and unrelated strings can match. This catches distinct dead bindings such as
/// the old `max_lines`, not all unused properties. See
/// [`READ_WITHOUT_A_NAME_STRING`] for typed or deferred exceptions.
#[test]
fn every_bound_property_has_a_reader() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest.parent().expect("crates/ directory");

    let mut sources: Vec<String> = Vec::new();
    for root in [manifest.join("src"), workspace.join("animatix-text/src")] {
        collect_rust_sources(&root, &mut sources);
    }
    assert!(sources.len() > 50, "expected to scan the engine sources, got {}", sources.len());

    let mut unread: Vec<&str> = Vec::new();
    for schema in animatix::timeline::PROPERTY_REGISTRY.iter() {
        let name = schema.name;
        if READ_WITHOUT_A_NAME_STRING.iter().any(|(exempt, _)| *exempt == name) {
            continue;
        }
        let needle = format!("\"{name}\"");
        if !sources.iter().any(|src| src.contains(&needle)) {
            unread.push(name);
        }
    }

    assert!(
        unread.is_empty(),
        "these bound properties have no reader in the engine, so authoring them does nothing:\n  \
         {}\n\
         Either give each one a real consumer, remove its binding, or add it to \
         READ_WITHOUT_A_NAME_STRING with the typed field that reads it.",
        unread.join("\n  ")
    );
}

/// Collect `.rs` sources under `dir`, skipping test modules and the binding table
/// itself (a binding mentioning its own name must not count as a reader).
fn collect_rust_sources(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("tests") {
                continue;
            }
            collect_rust_sources(&path, out);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some("property_registry.rs") {
            continue;
        }
        if let Ok(source) = std::fs::read_to_string(&path) {
            out.push(source);
        }
    }
}

/// Record the consumer of every universal property: the applicability lint
/// accepts these on every actor, including extensions, so the build or frame
/// path must apply them without individual primitives reading each name.
fn universal_applier(property: &str) -> Option<&'static str> {
    Some(match property {
        // Frame path: the transform/visibility pipeline samples these once per
        // node, so every primitive gets them without reading anything.
        "opacity" => "frame path: `evaluate_node_transform` / `RenderOutputs` global opacity",
        "position" => "frame path: `evaluate_node_transform` position resolution",
        "rotation" => "frame path: `evaluate_node_transform` rotation",
        "elevation" => "frame path: `evaluate_node_transform` 2D elevation",
        "scale" => "frame path: `evaluate_node_transform` scale",
        "shift" => "frame path: `evaluate_node_transform` motion offset",
        "transform" => "frame path: `evaluate_node_transform` matrix",
        "rotate_x" | "rotate_y" => "frame path: 2.5D orthographic tilt",
        "at" => "frame path: `evaluate_node_transform` anchor resolution",
        "solo" => "frame path: `resolve_solo_state` draw gate",
        "blend" => "frame path: `track_blend_mode` layer selection",
        "legend" => "frame path: legend label/contrast sampling",
        "idle" => "build: `build/post.rs` idle-program attachment",
        "shared_id" => "build: `Timeline::shared_id_actors` grouping",

        // Build path: consumed while the declaration is processed.
        "anchor" => "build: `build/actor/extensions.rs` anchor resolution",
        "contact_shadow" => {
            "build: `set_contact_shadow` links a caster and receiver for the frame path"
        },
        "offset" => "build: `build/actor/extensions.rs` offset application",
        "camera_follow" => "build: `build/entry/impl_mod.rs` camera participant set",
        "parallax" => "build: `build/actor/helpers.rs` camera parallax factor",
        "above" | "below" | "left_of" | "right_of" => {
            "build: `resolve_declaration_position_binding` binds the edge, \
             `finalize_relative_bindings` resolves the reference"
        },

        // Declared for the planned 2.5D tilt; `unimplemented-property` warns.
        "perspective" => "deferred: focal length, warns when authored",
        _ => return None,
    })
}

/// Every `Applicable::Everything` row must say which stage applies it.
#[test]
fn every_universal_property_declares_its_applier() {
    let mut unclassified: Vec<&str> = Vec::new();
    for desc in animatix_core::property::PROPERTY_DESCRIPTORS {
        if !matches!(desc.applicable, animatix_core::caps::Applicable::Everything) {
            continue;
        }
        // The `PROPERTY_DESCRIPTORS` table also carries a self-test property.
        if desc.name.starts_with("test_") {
            continue;
        }
        if universal_applier(desc.name).is_none() {
            unclassified.push(desc.name);
        }
    }
    assert!(
        unclassified.is_empty(),
        "these `Applicable::Everything` properties do not say which stage applies them:\n  {}\n\
         The `Everything` rows can never be caught by the `inapplicable-property` lint, so a \
         universal declaration that nothing applies reads as \"works everywhere\" in the \
         inspector and silently does nothing. Add each to `universal_applier` with the stage \
         that consumes it, or narrow its `Applicable` row.",
        unclassified.join("\n  ")
    );
}
