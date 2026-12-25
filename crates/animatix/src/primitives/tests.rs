//! Unit tests for the primitive trait, built-in registry wiring and text
//! evaluation.

use super::*;
use crate::timeline::{DEFAULT_WHITE, Value, VelloPath};

#[test]
fn all_primitives_have_unique_type_names() {
    let mut seen = std::collections::HashSet::new();
    for entry in BUILT_INS.iter() {
        let name = entry.behavior.type_name();
        assert!(seen.insert(name), "Duplicate type_name: {:?}", name);
    }
}

#[test]
fn size_override_is_authored_in_full_extents() {
    // Shape state stores half-extents, so the frame override has to halve
    // exactly like the declaration path does.
    let mut overrides = std::collections::HashMap::new();
    overrides.insert("size".to_string(), Value::Vec2([100.0, 60.0]));
    assert_eq!(
        resolve_half_size(
            [50.0, 50.0],
            Some(crate::timeline::modifiers::NodeOverrides::from_map(&overrides))
        ),
        [50.0, 30.0]
    );
}

#[test]
fn radius_overrides_replace_one_axis_of_the_size_override() {
    // `radius_x`/`radius_y` are half-size components, so they apply on top
    // of a `size` box without the halving, and each touches only its axis.
    let mut overrides = std::collections::HashMap::new();
    overrides.insert("size".to_string(), Value::Vec2([100.0, 100.0]));
    overrides.insert("radius_x".to_string(), Value::Num(20.0));
    assert_eq!(
        resolve_half_size(
            [70.0, 70.0],
            Some(crate::timeline::modifiers::NodeOverrides::from_map(&overrides))
        ),
        [20.0, 50.0]
    );

    // Without a `size` override the keyframed half-size survives on the
    // axis no radius touched.
    let mut only_y = std::collections::HashMap::new();
    only_y.insert("radius_y".to_string(), Value::Num(25.0));
    assert_eq!(
        resolve_half_size(
            [50.0, 50.0],
            Some(crate::timeline::modifiers::NodeOverrides::from_map(&only_y))
        ),
        [50.0, 25.0]
    );
}

#[test]
fn half_size_falls_back_to_the_track_without_usable_overrides() {
    // No overrides at all, and a wrongly-typed `size`, both keep the
    // keyframed value rather than collapsing the shape to zero.
    assert_eq!(resolve_half_size([40.0, 30.0], None), [40.0, 30.0]);
    let mut bad = std::collections::HashMap::new();
    bad.insert("size".to_string(), Value::Num(100.0));
    assert_eq!(
        resolve_half_size(
            [40.0, 30.0],
            Some(crate::timeline::modifiers::NodeOverrides::from_map(&bad))
        ),
        [40.0, 30.0]
    );
}

#[test]
fn typed_color_override_reaches_shape_style_and_strings_are_ignored() {
    let mut overrides = std::collections::HashMap::new();
    overrides.insert("color".to_string(), Value::Color([1.0, 45.0 / 255.0, 85.0 / 255.0, 1.0]));
    overrides.insert("stroke".to_string(), Value::Str("#30d158".to_string()));
    let caps = animatix_core::builtins::caps_for_type("Line").unwrap_or_default();
    let style_tracks = crate::timeline::StyleTracks::default();
    let style = sample_shape_style(
        &style_tracks,
        caps,
        0,
        Some(crate::timeline::modifiers::NodeOverrides::from_map(&overrides)),
    );
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    assert!(
        near(style.color, [1.0, 45.0 / 255.0, 85.0 / 255.0, 1.0]),
        "hex override: {:?}",
        style.color
    );
    assert!(
        near(style.stroke_color, DEFAULT_WHITE),
        "non-color override must not clobber: {:?}",
        style.stroke_color
    );
}

#[test]
fn image_display_transform_maps_pixels_to_display_box() {
    // Map the four corners of the texture rect (drawn by Vello at its pixel
    // size, 1 px = 1 unit) through the transform and check the bbox.
    let corners = |t: &kurbo::Affine, w: f64, h: f64| -> (f64, f64) {
        let xs = [
            (*t * kurbo::Point::new(0.0, 0.0)).x,
            (*t * kurbo::Point::new(w, 0.0)).x,
            (*t * kurbo::Point::new(0.0, h)).x,
            (*t * kurbo::Point::new(w, h)).x,
        ];
        let ys = [
            (*t * kurbo::Point::new(0.0, 0.0)).y,
            (*t * kurbo::Point::new(w, 0.0)).y,
            (*t * kurbo::Point::new(0.0, h)).y,
            (*t * kurbo::Point::new(w, h)).y,
        ];
        let c = |v: &[f64]| {
            v.iter().cloned().fold(f64::NAN, f64::max) - v.iter().cloned().fold(f64::NAN, f64::min)
        };
        (c(&xs), c(&ys))
    };
    // A 24×24 texture in a 240×160 actor box must scale by (240/24, 160/24):
    // the drawn quad then covers exactly the actor box (0..240 × 0..160).
    let t = image_display_transform([240.0, 160.0], [24.0, 24.0], [0.0, 0.0]);
    let (w, h) = corners(&t, 24.0, 24.0);
    assert!((w - 240.0).abs() < 0.001, "width {w}");
    assert!((h - 160.0).abs() < 0.001, "height {h}");

    // Plugin-style command: a 24×24 texture with an explicit 72×72 display
    // box stamps the texture over the full box (scale 3×3).
    let t = image_display_transform([72.0, 72.0], [24.0, 24.0], [0.0, 0.0]);
    let (w, h) = corners(&t, 24.0, 24.0);
    assert!((w - 72.0).abs() < 0.001);
    assert!((h - 72.0).abs() < 0.001);

    // Offset shifts the box in local space before the actor transform.
    let t = image_display_transform([100.0, 100.0], [1.0, 1.0], [30.0, 40.0]);
    let p = t * kurbo::Point::new(0.0, 0.0);
    assert!((p.x - 30.0).abs() < 0.001);
    assert!((p.y - 40.0).abs() < 0.001);

    // Zero / degenerate texture sizes degrade to a 1×1 guard instead of NaN.
    let t = image_display_transform([100.0, 100.0], [0.0, 0.0], [0.0, 0.0]);
    assert!(t.as_coeffs().iter().all(|c| c.is_finite()));
}

#[test]
fn image_fitted_transform_handles_contain_cover_fill_and_crop() {
    use crate::primitives::commands::{ImageFit, image_fitted_transform};

    // 200x100 source in a 100x100 box:
    // Contain: scale = min(100/200, 100/100) = 0.5 -> drawn 100x50 centered at y=+25.
    let contain = image_fitted_transform(
        [100.0, 100.0],
        [200.0, 100.0],
        [0.0, 0.0],
        ImageFit::Contain,
        [0.0, 0.0, 1.0, 1.0],
    );
    let p0 = contain * kurbo::Point::new(0.0, 0.0);
    let p1 = contain * kurbo::Point::new(200.0, 100.0);
    assert!((p0.x - 0.0).abs() < 1e-4 && (p0.y - 25.0).abs() < 1e-4, "p0={p0:?}");
    assert!((p1.x - 100.0).abs() < 1e-4 && (p1.y - 75.0).abs() < 1e-4, "p1={p1:?}");

    // Cover: scale = max(100/200, 100/100) = 1.0 -> drawn 200x100 centered at x=-50.
    let cover = image_fitted_transform(
        [100.0, 100.0],
        [200.0, 100.0],
        [0.0, 0.0],
        ImageFit::Cover,
        [0.0, 0.0, 1.0, 1.0],
    );
    let p0 = cover * kurbo::Point::new(0.0, 0.0);
    let p1 = cover * kurbo::Point::new(200.0, 100.0);
    assert!((p0.x - -50.0).abs() < 1e-4 && (p0.y - 0.0).abs() < 1e-4, "p0={p0:?}");
    assert!((p1.x - 150.0).abs() < 1e-4 && (p1.y - 100.0).abs() < 1e-4, "p1={p1:?}");

    // Crop right half (0.5, 0.0, 0.5, 1.0) of 200x100 = 100x100 region mapped to 100x100 box.
    let cropped = image_fitted_transform(
        [100.0, 100.0],
        [200.0, 100.0],
        [0.0, 0.0],
        ImageFit::Fill,
        [0.5, 0.0, 0.5, 1.0],
    );
    let p0 = cropped * kurbo::Point::new(100.0, 0.0);
    let p1 = cropped * kurbo::Point::new(200.0, 100.0);
    assert!((p0.x - 0.0).abs() < 1e-4 && (p0.y - 0.0).abs() < 1e-4, "p0={p0:?}");
    assert!((p1.x - 100.0).abs() < 1e-4 && (p1.y - 100.0).abs() < 1e-4, "p1={p1:?}");
}

#[test]
fn primitive_registry_roundtrips() {
    let registry = PrimitiveRegistry::new();
    for entry in BUILT_INS.iter() {
        let ty = entry.behavior.type_name();
        let found = registry.find(ty);
        assert!(found.is_some(), "PrimitiveRegistry::find({:?}) returned None", ty);
        assert_eq!(found.unwrap().type_name(), ty);
    }
}

#[test]
fn child_processing_capabilities_cover_special_containers() {
    assert_eq!(
        animatix_core::builtins::catalog_lookup("Filter")
            .expect("Filter built-in")
            .child_processing,
        ChildProcessing::Filter
    );
    assert_eq!(
        animatix_core::builtins::catalog_lookup("Mask")
            .expect("Mask built-in")
            .child_processing,
        ChildProcessing::Mask
    );
    assert_eq!(
        animatix_core::builtins::catalog_lookup("Row")
            .expect("Row built-in")
            .child_processing,
        ChildProcessing::Generic
    );
}

#[test]
fn registry_matches_primitives() {
    // Each BUILT_INS row pairs a behaviour with the catalog card it
    // references by symbol, so positional drift is impossible; this test
    // pins the remaining failure mode — a name mismatch or a set drift
    // (card added without a behaviour, or vice versa). Catalog order is
    // presentation-only, while BUILT_INS row order defines behavior IDs.
    for entry in BUILT_INS.iter() {
        assert_eq!(
            &*entry.info.type_name,
            entry.behavior.type_name(),
            "BUILT_INS row pairs a behaviour with the wrong catalog card"
        );
    }
    let catalog_names: std::collections::HashSet<&str> =
        primitive_catalog().iter().map(|info| &*info.type_name).collect();
    assert_eq!(
        catalog_names.len(),
        primitive_catalog().len(),
        "duplicate type_name in the built-in catalog"
    );
    let behavior_names: std::collections::HashSet<&str> =
        BUILT_INS.iter().map(|entry| entry.behavior.type_name()).collect();
    assert_eq!(catalog_names, behavior_names, "catalog and BUILT_INS drifted apart");
    #[cfg(feature = "svg")]
    {
        assert_eq!(
            BUILT_INS.len(),
            primitive_catalog().len(),
            "BUILT_INS and CATALOG must have a 1-to-1 card count"
        );
        for &card in primitive_catalog() {
            let matches = BUILT_INS.iter().filter(|b| std::ptr::eq(b.info, card)).count();
            assert_eq!(
                matches, 1,
                "CATALOG card `{}` must be paired with exactly one BUILT_INS row",
                card.type_name
            );
        }
    }
}

#[test]
fn clip_bezpath_concatenates_every_path_and_command() {
    use kurbo::Shape;
    // A multi-path shape must contribute all its geometry to the clip; the
    // earlier default dropped everything but the first path.
    let rect_path = |x: f64| VelloPath {
        path: std::sync::Arc::new(kurbo::Rect::new(x, 0.0, x + 10.0, 10.0).into_path(1e-3)),
        ..VelloPath::default()
    };
    let one = clip_bezpath_from_commands(&[RenderCommand::Paths {
        paths: vec![rect_path(0.0)],
    }])
    .expect("one path");
    let two_commands = clip_bezpath_from_commands(&[
        RenderCommand::Paths {
            paths: vec![rect_path(0.0)],
        },
        RenderCommand::Paths {
            paths: vec![rect_path(20.0)],
        },
    ])
    .expect("two commands");
    let two_paths_one_command = clip_bezpath_from_commands(&[RenderCommand::Paths {
        paths: vec![rect_path(0.0), rect_path(20.0)],
    }])
    .expect("two paths");

    assert_eq!(two_commands.elements().len(), one.elements().len() * 2);
    assert_eq!(two_paths_one_command.elements().len(), one.elements().len() * 2);
    assert!(clip_bezpath_from_commands(&[]).is_none());
}

#[test]
fn every_catalog_row_derives_caps() {
    for info in animatix_core::builtins::CATALOG {
        let caps = animatix_core::builtins::caps_from_info(info);
        let _ = caps; // derivation must be total over built-ins
    }
}

#[test]
fn runtime_text_content_crossfade_compiles_both_endpoints() {
    use crate::easing::Easing;
    use crate::renderer::text::{FontContext, TextCompiler, TextKind};
    use crate::timeline::animation_track::TextTracks;
    use crate::timeline::property_track::PropertyTrack;
    use crate::timeline::{EntityId, SceneDimensions};

    let style_tracks = crate::timeline::animation_track::StyleTracks::default();
    let mut content = PropertyTrack::new("Hello".to_string());
    content.add_keyframe(0, "Hello".to_string(), Easing::Linear);
    content.add_keyframe(1000, "Hello".to_string(), Easing::Linear);
    content.add_keyframe(2000, "World".to_string(), Easing::Linear);
    let text = TextTracks {
        text_content: Some(content),
        font_size: Some(PropertyTrack::new(48.0)),
        ..Default::default()
    };

    let font_ctx = FontContext::new();
    let mut text_compiler = TextCompiler::new();
    let asset_cache = crate::timeline::assets::AssetCache::new();
    let shape = crate::timeline::animation_track::ShapeTracks::default();
    let geometry = crate::timeline::animation_track::GeometryTracks::default();
    let property_plan = crate::timeline::plan::PropertyPlan::default();
    let ctx = EvaluateCtx {
        id: EntityId(0),
        label: "label",
        time_ms: 1500,
        time_s: 1.5,
        local_transform: kurbo::Affine::IDENTITY,
        opacity: 1.0,
        scene_dimensions: SceneDimensions {
            width: 640,
            height: 480,
        },
        background_color: [0.0; 4],
        overrides: None,
        vector_paths: &[],
        asset_cache: &asset_cache,
        highlight: None,
        shape: Some(&shape),
        geometry: &geometry,
        style: &style_tracks,
        text: Some(&text),
        property_plan: &property_plan,
        caps: animatix_core::builtins::caps_for_type("Rect").unwrap_or_default(),
        world: None,

        payload: None,
        target_resolver: None,
        legend: None,
        shape_bounds_hint: std::cell::Cell::new(None),
    };
    let mut text_ctx = TextCompileCtx {
        text_compiler: &mut text_compiler,
        font_context: &font_ctx,
    };
    let (paths, _) =
        evaluate_text_paths(&ctx, &mut text_ctx, TextKind::Text, 48.0).expect("compile text");
    assert!(paths.len() > 5, "Expected both endpoint glyph sets, got {}", paths.len());
    assert!(
        paths.iter().all(|p| p.opacity > 0.0 && p.opacity < 1.0),
        "Expected midpoint cross-fade opacities"
    );
}

/// A frame-time `.text` write recompiles glyph paths; those paths must be what
/// the renderer draws, not the declaration's precompiled hardware glyph run.
/// Before the fix `RenderCommand::Text` carried that stale run and the draw
/// path preferred it over the frame paths, so offline frames showed the
/// declared string.
#[test]
fn runtime_text_override_drops_declared_hardware_layout() {
    use crate::timeline::{DebugRenderOptions, SceneDimensions};

    let source = r#"
config { theme: "paper", canvas_size: (400, 200) }

#0s
counter: Text, text: "DECLAREDTEXT", font_size: 64, at: (200, 100)

always {
  counter.text = format("{:.0}", 100 * t)
}
"#;
    let timeline = crate::test_support::build(source).output;

    let program = timeline.evaluate_program_with_debug(
        0.5,
        SceneDimensions {
            width: 400,
            height: 200,
        },
        DebugRenderOptions::default(),
        &mut None,
    );
    let item = program
        .items
        .iter()
        .find(|item| item.label == "counter")
        .expect("counter text item");
    let (paths, hardware_layout) = item
        .commands
        .iter()
        .find_map(|command| match command {
            RenderCommand::Text {
                paths,
                hardware_layout,
                ..
            } => Some((paths, hardware_layout)),
            _ => None,
        })
        .expect("counter Text command");

    // "50" at t=0.5 — two glyphs, not the twelve in "DECLAREDTEXT". The path
    // count also proves the frame-time string reached the draw command.
    assert!(
        paths.len() <= 3,
        "expected the frame-time string's glyphs, got {} paths",
        paths.len()
    );
    assert!(
        hardware_layout.is_none(),
        "frame-time text must not reuse the declared hardware glyph layout"
    );
}
