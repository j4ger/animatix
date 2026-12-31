use std::collections::HashSet;

use super::*;

/// The "LLM Generation Checklist" in `docs/spec.md` lists the supported
/// primitives by hand; this test pins that list to the catalog so the
/// author-facing name list cannot drift when cards are added or removed.
#[test]
fn spec_llm_checklist_primitives_match_catalog() {
    let spec = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/spec.md"));
    let line = spec
        .lines()
        .find(|l| l.starts_with("- Use supported primitives only:"))
        .expect("docs/spec.md must carry the LLM checklist primitive line");
    let documented: HashSet<&str> = line.split('`').skip(1).step_by(2).collect();
    let catalog: HashSet<&str> = CATALOG.iter().map(|info| &*info.type_name).collect();
    let missing: Vec<&&str> = catalog.difference(&documented).collect();
    let extra: Vec<&&str> = documented.difference(&catalog).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "docs/spec.md LLM checklist out of sync with CATALOG: missing {missing:?}, extra {extra:?}"
    );
}
/// `connector` is the catalog datum that keeps Connector out of the
/// `Primitive::build` dispatch: its declaration properties are written into
/// the connector geometry lanes by the generic actor body. Exactly one card
/// may set it, so a new annotation primitive cannot silently inherit the
/// inline path (or lose Connector's) without this failing first.
#[test]
fn exactly_one_card_declares_connector_geometry() {
    let flagged: Vec<&str> = CATALOG
        .iter()
        .filter(|info| info.is_connector())
        .map(|info| &*info.type_name)
        .collect();
    assert_eq!(
        flagged,
        vec!["Connector"],
        "the connector-geometry card set changed; update `try_dispatch_prior` and the \
             generic body's connector block together"
    );
}

/// Every plot card declares its `PlotKind`, and no non-plot card does. The
/// plot builder reads this instead of comparing type-name strings, so a new
/// plot primitive that forgets `plot_kind(...)` would silently fall through
/// to the `Curve` path.
#[test]
fn plot_cards_declare_their_plot_kind() {
    use crate::caps::PlotKind;
    let mut declared: Vec<(&str, PlotKind)> = CATALOG
        .iter()
        .filter_map(|info| info.plot().map(|kind| (&*info.type_name, kind)))
        .collect();
    declared.sort_by_key(|(name, _)| *name);
    assert_eq!(
        declared,
        vec![
            ("BarChart", PlotKind::BarChart),
            ("ContourSet", PlotKind::ContourSet),
            ("Heatmap", PlotKind::Heatmap),
            ("NumberPlane", PlotKind::NumberPlane),
            ("PlotCurve", PlotKind::Curve),
            ("ScatterPlot", PlotKind::ScatterPlot),
            ("VectorField", PlotKind::VectorField),
        ],
        "the plot-family catalog data drifted from the seven plot primitives"
    );
    // `Graph` is a plot *host*, not a family member.
    assert!(
        CATALOG
            .iter()
            .find(|i| &*i.type_name == "Graph")
            .is_some_and(|i| i.plot().is_none()),
        "Graph hosts plot children and must not declare a PlotKind"
    );
}

#[test]
fn none_is_all_false() {
    assert_eq!(PrimitiveCapabilities::NONE, PrimitiveCapabilities::default());
}

#[test]
fn shape_caps_use_only_their_named_fields() {
    assert_eq!(
        SHAPE_CAPS,
        PrimitiveCapabilities {
            vector_paths: true,
            is_shape: true,
            has_visual_content: true,
            direct_decl_eval: true,
            ..PrimitiveCapabilities::NONE
        }
    );
}

#[test]
fn positional_keys_and_value_prop_match_schema() {
    assert_eq!(positional_keys_for_type("Text"), Some(&["text"][..]));
    assert_eq!(value_prop_for_type("Text"), Some("text"));
    assert_eq!(positional_keys_for_type("Math"), Some(&["text"][..]));
    assert_eq!(value_prop_for_type("Math"), Some("text"));
    assert_eq!(positional_keys_for_type("Code"), Some(&["text"][..]));
    assert_eq!(value_prop_for_type("Code"), Some("text"));
    assert_eq!(positional_keys_for_type("Counter"), Some(&["value"][..]));
    assert_eq!(value_prop_for_type("Counter"), Some("value"));
    assert_eq!(positional_keys_for_type("Image"), Some(&["source"][..]));
    assert_eq!(value_prop_for_type("Image"), Some("source"));
    assert_eq!(positional_keys_for_type("Svg"), Some(&["source"][..]));
    assert_eq!(value_prop_for_type("Svg"), Some("source"));
    assert_eq!(positional_keys_for_type("Line"), Some(&["from", "to"][..]));
    assert_eq!(value_prop_for_type("Line"), None);
    assert_eq!(positional_keys_for_type("Arrow"), Some(&["from", "to"][..]));
    assert_eq!(value_prop_for_type("Arrow"), None);
    assert_eq!(positional_keys_for_type("Rect"), Some(&["size"][..]));
    assert_eq!(value_prop_for_type("Rect"), None);
    assert_eq!(positional_keys_for_type("Ellipse"), Some(&["size"][..]));
    assert_eq!(value_prop_for_type("Ellipse"), None);
    assert_eq!(positional_keys_for_type("Tube"), Some(&["func", "domain"][..]));
    assert_eq!(value_prop_for_type("Tube"), None);
    assert_eq!(positional_keys_for_type("PlotCurve"), Some(&["func", "domain"][..]));
    assert_eq!(value_prop_for_type("PlotCurve"), None);
    assert_eq!(positional_keys_for_type("Group"), Some(&[][..]));
    assert_eq!(value_prop_for_type("Group"), None);
}

#[test]
fn circle_alias_and_property_aliases_resolve_cleanly() {
    assert_eq!(canonical_actor_type("Circle"), "Ellipse");
    assert_eq!(canonical_actor_type("Rect"), "Rect");
    assert_eq!(positional_keys_for_type("Circle"), Some(&["radius"][..]));
    assert_eq!(value_prop_for_type("Circle"), None);
    assert_eq!(catalog_lookup("Circle").map(|info| &*info.type_name), Some("Ellipse"));
    assert_eq!(caps_for_type("Circle"), caps_for_type("Ellipse"));
    assert!(!CATALOG.iter().any(|info| &*info.type_name == "Circle"));

    assert_eq!(canonical_property_alias("Image", "src"), "source");
    assert_eq!(canonical_property_alias("Image", "source"), "source");
    assert_eq!(canonical_property_alias("Svg", "src"), "source");
    assert_eq!(canonical_property_alias("Svg", "source"), "source");
    assert_eq!(canonical_property_alias("Video", "source"), "source");
    assert_eq!(canonical_property_alias("Text", "src"), "src");
    assert_eq!(canonical_property_alias("Rect", "extent"), "size");
    assert_eq!(canonical_property_alias("Ellipse", "extent"), "size");
    assert_eq!(canonical_property_alias("Circle", "extent"), "size");

    assert_eq!(canonical_actor_type("Cone"), "Cylinder");
    assert_eq!(positional_keys_for_type("Cone"), Some(&["radius", "height"][..]));
    assert_eq!(catalog_lookup("Cone").map(|info| &*info.type_name), Some("Cylinder"));
    assert_eq!(caps_for_type("Cone"), caps_for_type("Cylinder"));
    assert!(!CATALOG.iter().any(|info| &*info.type_name == "Cone"));
    assert_eq!(canonical_property_alias("Text", "extent"), "extent");
}

#[test]
fn primitive_taxonomy_helpers_match_catalog() {
    let catalog_shapes: Vec<(&str, ShapeKind)> = CATALOG
        .iter()
        .filter_map(|info| info.shape().map(|kind| (info.type_name.as_ref(), kind)))
        .collect();
    let helper_shapes: Vec<(&str, ShapeKind)> =
        ShapeKind::ALL.iter().map(|&kind| (kind.as_str(), kind)).collect();
    assert_eq!(catalog_shapes, helper_shapes);
    for &kind in &ShapeKind::ALL {
        assert_eq!(ShapeKind::from_type_name(kind.as_str()), Some(kind));
    }
    assert_eq!(ShapeKind::from_type_name("Group"), None);

    let catalog_layout_containers: Vec<&str> = CATALOG
        .iter()
        .filter(|info| {
            info.capabilities.layout_container
                && info.child_processing == ChildProcessingKind::Generic
        })
        .map(|info| info.type_name.as_ref())
        .collect();
    assert_eq!(catalog_layout_containers, crate::caps::LAYOUT_CONTAINER_TYPES);

    let catalog_model_strokes: Vec<&str> = CATALOG
        .iter()
        .filter(|info| info.spatial.model_stroke())
        .map(|info| info.type_name.as_ref())
        .collect();
    assert_eq!(catalog_model_strokes, ["Line", "Arrow", "PlotCurve", "ScatterPlot"]);
}

/// Every entry in `info.own_properties` across `CATALOG` must be a valid,
/// unique registered property name in `PROPERTY_DESCRIPTORS`.
#[test]
fn own_properties_are_valid_and_unique_descriptors() {
    for info in CATALOG {
        let mut seen = HashSet::new();
        for &prop in info.own_properties {
            assert!(
                seen.insert(prop),
                "catalog card `{}` lists own_property `{prop}` more than once",
                info.type_name
            );
            assert!(
                crate::property::descriptor(prop).is_some(),
                "catalog card `{}` declares unknown own_property `{prop}`",
                info.type_name
            );
        }
    }
}

/// Every `Applicable::PrimitiveOwned` descriptor must be claimed by at least
/// one `CATALOG` card's `own_properties`, and `applies_to` must resolve it.
#[test]
fn primitive_owned_descriptors_are_claimed_by_catalog() {
    use crate::caps::Applicable;
    let mut claimed: HashSet<&str> = HashSet::new();
    for info in CATALOG {
        for &prop in info.own_properties {
            claimed.insert(prop);
        }
    }
    for desc in crate::property::PROPERTY_DESCRIPTORS {
        if matches!(desc.applicable, Applicable::PrimitiveOwned) {
            assert!(
                claimed.contains(desc.name),
                "descriptor `{}` is Applicable::PrimitiveOwned but no CATALOG card claims it",
                desc.name
            );
        }
    }
    // Spot-check end-to-end resolution through `applies_to`.
    let counter_caps = caps_for_type("Counter").expect("Counter caps");
    let rect_caps = caps_for_type("Rect").expect("Rect caps");
    let decimals = crate::property::descriptor("decimals").expect("decimals descriptor");
    assert!(decimals.applies_to(&counter_caps, "Counter"));
    assert!(!decimals.applies_to(&rect_caps, "Rect"));
}

/// `PrimitiveArchetype` accessors and `caps_from_info` agree across `CATALOG`.
#[test]
fn archetype_accessors_match_caps_projection() {
    for info in CATALOG {
        let caps = caps_from_info(info);
        assert_eq!(caps.shape, info.shape(), "shape mismatch on {}", info.type_name);
        assert_eq!(caps.text, info.text(), "text mismatch on {}", info.type_name);
        assert_eq!(caps.plot, info.plot(), "plot mismatch on {}", info.type_name);
        assert_eq!(caps.media, info.media(), "media mismatch on {}", info.type_name);
        assert_eq!(caps.spatial, info.spatial, "spatial mismatch on {}", info.type_name);
        assert_eq!(caps.connector, info.is_connector(), "connector mismatch on {}", info.type_name);
        if info.is_stroke_path() {
            assert!(caps.stroke_path, "stroke_path lost on {}", info.type_name);
        }
    }
}
