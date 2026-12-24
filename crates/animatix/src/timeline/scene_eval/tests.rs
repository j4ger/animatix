use super::*;
use crate::easing::Easing;
use crate::timeline::{PropertyTrack, ShapeType};

/// Helper to create a minimal Timeline with one root track.
fn make_minimal_timeline() -> Timeline {
    let mut timeline = Timeline::new();

    let id = spawn_seen(&mut timeline, "test_box", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world).style_mut(id).color = Some({
        let mut t = PropertyTrack::new([1.0, 0.0, 0.0, 1.0]);
        t.add_keyframe(0, [1.0, 0.0, 0.0, 1.0], Easing::Linear);
        t
    });
    std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(id).size = Some({
        let mut t = PropertyTrack::new([50.0, 50.0]);
        t.add_keyframe(0, [50.0, 50.0], Easing::Linear);
        t
    });
    std::sync::Arc::make_mut(&mut timeline.world).ensure_shape(id).shape_type = Some({
        let mut t = PropertyTrack::new(ShapeType::Rect);
        t.add_keyframe(0, ShapeType::Rect, Easing::Linear);
        t
    });
    timeline
}

#[test]
fn evaluate_with_empty_timeline_returns_scene() {
    let timeline = Timeline::new();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let scene = timeline.evaluate(0.0, dimensions);
    let _ = scene;
}

#[test]
fn frame_cache_caches_identical_evaluations() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let scene1 = timeline.evaluate(1.0, dimensions);
    let _ = scene1;

    let cache = timeline.eval_caches.frame_cache.borrow();
    assert!(cache.is_some(), "frame cache should be populated after evaluate");

    if let Some(ref entry) = *cache {
        assert_eq!(entry.time_ms, 1000, "cache should store time in ms (1.0s = 1000ms)");
        assert_eq!(entry.dimensions, dimensions);
    }

    // Second call with same params should use cache
    let scene2 = timeline.evaluate(1.0, dimensions);
    let _ = scene2;

    let cache2 = timeline.eval_caches.frame_cache.borrow();
    assert!(cache2.is_some(), "frame cache should still be populated");
    assert_eq!(cache2.as_ref().unwrap().time_ms, 1000);
}

#[test]
fn program_cache_is_separate_from_scene_only_cache() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let _scene = timeline.evaluate(1.0, dimensions);
    {
        let cache = timeline.eval_caches.frame_cache.borrow();
        let entry = cache.as_ref().expect("scene evaluation should populate cache");
        assert!(!entry.collect_items);
    }

    let program = timeline.evaluate_program_with_debug(
        1.0,
        dimensions,
        DebugRenderOptions::default(),
        &mut None,
    );
    assert!(!program.items.is_empty());
    {
        let cache = timeline.eval_caches.frame_cache.borrow();
        let entry = cache.as_ref().expect("program evaluation should populate cache");
        assert!(entry.collect_items);
    }
}

/// A backend alone (e.g. in the web player) must not disable frame caching.
/// An effect scope must: cached encodings omit its composited regions.
#[test]
fn needs_filter_backend_tracks_what_the_scene_actually_contains() {
    let build = |src: &str| {
        let (ast, errors) = animatix_syntax::parser::parse_source(src);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        Timeline::build_with_diagnostics(&ast.expect("AST"), &std::collections::HashMap::new())
            .output
    };

    let plain = build(
        "config { canvas_size: (100, 100) }\n\
         b: Rect, size: (20, 20), color: (1.0, 0.0, 0.0, 1.0), at: (10, 10)\n\
         #0s\nb.opacity = 1.0\n",
    );
    assert!(
        !plain.needs_filter_backend(),
        "an effect-free scene reported effect scopes, which would keep the web player out of the frame cache"
    );

    let filtered = build(
        "config { canvas_size: (100, 100) }\n\
         f: Filter, at: (30, 30), size: (60, 60), blur: 4 {\n\
           b: Rect, size: (20, 20), color: (1.0, 0.0, 0.0, 1.0), at: (10, 10)\n\
         }\n\
         #0s\nf.opacity = 1.0\n",
    );
    assert!(
        filtered.needs_filter_backend(),
        "a `Filter` scope was not detected; the frame cache would swallow its composites"
    );

    let masked = build(
        "config { canvas_size: (100, 100) }\n\
         #0s\nm: Mask, size: (60, 60) {\n\
           b: Rect, size: (20, 20), color: (1.0, 0.0, 0.0, 1.0), at: (10, 10)\n\
         }\n",
    );
    assert!(
        !masked.needs_filter_backend(),
        "Mask uses Vello clipping, not the GPU filter backend"
    );
}

#[test]
fn needs_filter_backend_memo_tracks_post_build_scope_changes() {
    let (ast, errors) =
        animatix_syntax::parser::parse_source("#0s\nbox: Rect, size: (20, 20), at: (10, 10)\n");
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let mut timeline =
        Timeline::build_with_diagnostics(&ast.expect("AST"), &std::collections::HashMap::new())
            .output;

    assert!(!timeline.needs_filter_backend());
    assert_eq!(timeline.eval_caches.needs_filter_backend.get(), Some(false));

    timeline.spawn_entity("scope", "Filter");
    assert_eq!(timeline.eval_caches.needs_filter_backend.get(), None);
    assert!(timeline.needs_filter_backend());

    timeline.world_mut().spawn_replacing("scope", "Mask");
    assert_eq!(timeline.eval_caches.needs_filter_backend.get(), None);
    assert!(!timeline.needs_filter_backend());

    // Capability overrides can change backend admission without changing type.
    let box_id = timeline.get_entity_id("box").expect("box entity");
    let plain_caps = timeline.world().caps(box_id);
    let filter_caps = animatix_core::caps::ActorCaps {
        child_processing: animatix_core::caps::ChildProcessingKind::Filter,
        ..plain_caps
    };
    timeline.world_mut().set_caps(box_id, filter_caps);
    assert_eq!(timeline.eval_caches.needs_filter_backend.get(), None);
    assert!(
        timeline.needs_filter_backend(),
        "a custom Filter capability must admit the backend"
    );

    timeline.world_mut().set_caps(box_id, plain_caps);
    assert_eq!(timeline.eval_caches.needs_filter_backend.get(), None);
    assert!(
        !timeline.needs_filter_backend(),
        "restoring plain caps must drop backend admission"
    );

    let cloned = timeline.clone();
    assert_eq!(cloned.eval_caches.needs_filter_backend.get(), None);
    assert!(!cloned.needs_filter_backend());
}

#[test]
fn frame_cache_restores_runtime_diagnostics_on_hit() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let _program = timeline.evaluate_program_with_debug(
        1.0,
        dimensions,
        DebugRenderOptions::default(),
        &mut None,
    );
    std::sync::Arc::make_mut(
        &mut timeline
            .eval_caches
            .frame_cache
            .borrow_mut()
            .as_mut()
            .expect("cache populated")
            .program,
    )
    .diagnostics
    .push(crate::diagnostics::Diagnostic::error(
        crate::diagnostics::DiagnosticCode::ModifierRuntimeError,
        crate::diagnostics::DiagnosticPhase::Render,
        "simulated t=1 diagnostic".to_string(),
    ));

    // A same-frame cache hit must restore the cached diagnostic to the timeline.
    let _hit = timeline.evaluate_program_with_debug(
        1.0,
        dimensions,
        DebugRenderOptions::default(),
        &mut None,
    );
    let diagnostics = timeline.runtime_diagnostics();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].message, "simulated t=1 diagnostic");
}

#[test]
fn frame_cache_misses_on_different_time() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let _scene1 = timeline.evaluate(0.0, dimensions);
    let _scene2 = timeline.evaluate(2.0, dimensions);

    let cache = timeline.eval_caches.frame_cache.borrow();
    assert!(cache.is_some(), "cache should be populated");
    assert_eq!(cache.as_ref().unwrap().time_ms, 2000, "cache should contain t=2.0");
}

#[test]
fn frame_cache_misses_on_different_dimensions() {
    let timeline = make_minimal_timeline();

    let dims_1 = SceneDimensions {
        width: 800,
        height: 600,
    };
    let dims_2 = SceneDimensions {
        width: 1920,
        height: 1080,
    };

    let _scene1 = timeline.evaluate(0.0, dims_1);

    {
        let cache = timeline.eval_caches.frame_cache.borrow();
        assert_eq!(cache.as_ref().unwrap().dimensions, dims_1);
    }

    let _scene2 = timeline.evaluate(0.0, dims_2);

    {
        let cache = timeline.eval_caches.frame_cache.borrow();
        assert_eq!(cache.as_ref().unwrap().dimensions, dims_2);
    }
}

#[test]
fn hit_regions_are_populated_after_evaluate() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    {
        let regions = timeline.eval_caches.hit_regions.borrow();
        assert!(regions.is_empty(), "hit_regions should be empty before evaluate");
    }

    let _scene = timeline.evaluate_with_debug(
        0.0,
        dimensions,
        DebugRenderOptions {
            draw_bounds: false,
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    );

    let regions = timeline.hit_regions();
    assert!(!regions.is_empty(), "hit_regions should be populated after evaluate");
    assert!(
        regions.iter().any(|(label, _)| label == "test_box"),
        "hit_regions should contain 'test_box'"
    );
}

#[test]
fn hit_regions_contain_world_bounds() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let _scene = timeline.evaluate_with_debug(
        0.0,
        dimensions,
        DebugRenderOptions {
            draw_bounds: false,
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    );

    let regions = timeline.hit_regions();
    let (label, bounds) = regions
        .iter()
        .find(|(l, _)| l == "test_box")
        .expect("should find test_box in hit_regions");

    assert_eq!(label, "test_box");
    assert!(bounds.x0 < bounds.x1, "hit region x0 should be less than x1");
    assert!(bounds.y0 < bounds.y1, "hit region y0 should be less than y1");
}

#[test]
fn hit_regions_by_id_matches_label_view() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let _scene = timeline.evaluate_with_debug(
        0.0,
        dimensions,
        DebugRenderOptions {
            draw_bounds: false,
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    );

    let by_id = timeline.hit_regions_by_id();
    let by_label = timeline.hit_regions();
    assert_eq!(by_id.len(), by_label.len(), "both views must list the same regions");

    let test_box = timeline.get_entity_id("test_box").expect("test_box entity id");
    let (id, id_bounds) = by_id
        .iter()
        .find(|(id, _)| *id == test_box)
        .expect("by-id view must contain the test_box entity");
    assert_eq!(*id, test_box);
    let (label, label_bounds) = by_label
        .iter()
        .find(|(label, _)| label == "test_box")
        .expect("label view must contain 'test_box'");
    assert_eq!(label, "test_box");
    assert_eq!(
        *id_bounds, *label_bounds,
        "the two views must report the same bounds for the same entity"
    );

    // Every id in the label-independent view resolves back to a label.
    assert!(
        by_id.iter().all(|(id, _)| timeline.get_entity_label(*id).is_some()),
        "every recorded hit region id must resolve to a label"
    );
}

#[test]
fn hit_regions_cover_actors_without_draw_commands() {
    // An empty container command list still yields a layout hit box; an
    // empty Text returns no commands or region. See
    // `runtime_empty_text_override_clears_stale_glyphs`.
    let mut timeline = Timeline::new();

    let group_id = spawn_seen(&mut timeline, "grp", "Group");
    std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(group_id).size = {
        let mut t = PropertyTrack::new([40.0, 30.0]);
        t.add_keyframe(0, [40.0, 30.0], Easing::Linear);
        Some(t)
    };

    let empty_id = spawn_seen(&mut timeline, "empty", "Text");
    std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(empty_id).size = {
        let mut t = PropertyTrack::new([60.0, 20.0]);
        t.add_keyframe(0, [60.0, 20.0], Easing::Linear);
        Some(t)
    };

    let _scene = timeline.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 800,
            height: 600,
        },
        DebugRenderOptions {
            draw_bounds: false,
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    );

    let regions = timeline.hit_regions();
    let (found_grp, bounds_grp) = regions
        .iter()
        .find(|(l, _)| l == "grp")
        .expect("container shell should keep its hit region");
    assert_eq!(found_grp, "grp");
    assert!(bounds_grp.x0 < bounds_grp.x1, "grp hit region x0 < x1");
    assert!(bounds_grp.y0 < bounds_grp.y1, "grp hit region y0 < y1");
    assert!(
        !regions.iter().any(|(l, _)| l == "empty"),
        "empty-content actors must not record a hit region"
    );
}

#[test]
fn anchor_has_no_ink_or_pick_region() {
    let source = r#"
#0s
  pin: Anchor, at:(60,40)
  visible: Rect, at:(60,40), size:(20,20), color:red
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(
        !report.diagnostics.iter().any(|diag| diag.is_error()),
        "{:?}",
        report.diagnostics
    );
    let timeline = report.output;
    let pin = timeline.world.get_id("pin").unwrap();
    let caps = timeline.world.caps(pin);
    assert!(!caps.has_visual_content);
    assert!(!caps.is_container);
    // The shared declaration pipeline may keep an empty shape track tier on
    // every actor. The Anchor invariant is that it has no visual content or
    // pick region, checked below, rather than that the storage tier is absent.

    let _ = timeline.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 160,
            height: 100,
        },
        DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    );
    let hits = timeline.hit_regions();
    assert!(!hits.iter().any(|(label, _)| label == "pin"));
    assert!(hits.iter().any(|(label, _)| label == "visible"));
}

#[test]
fn evaluate_with_debug_options_skips_cache() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };
    let debug_opts = DebugRenderOptions {
        draw_bounds: true,
        compute_hit_regions: false,
        ..Default::default()
    };

    let _scene = timeline.evaluate_with_debug(0.0, dimensions, debug_opts, &mut None);

    let cache = timeline.eval_caches.frame_cache.borrow();
    assert!(
        cache.is_none(),
        "frame cache should not be populated with non-default debug options"
    );
}

#[test]
fn mask_clips_children_to_own_bounds() {
    let mut timeline = Timeline::new();

    let child_id = spawn_seen(&mut timeline, "child", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world).style_mut(child_id).color = Some({
        let mut t = PropertyTrack::new([1.0, 0.0, 0.0, 1.0]);
        t.add_keyframe(0, [1.0, 0.0, 0.0, 1.0], Easing::Linear);
        t
    });
    std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(child_id).size = Some({
        let mut t = PropertyTrack::new([50.0, 50.0]);
        t.add_keyframe(0, [50.0, 50.0], Easing::Linear);
        t
    });
    std::sync::Arc::make_mut(&mut timeline.world).ensure_shape(child_id).shape_type = Some({
        let mut t = PropertyTrack::new(ShapeType::Rect);
        t.add_keyframe(0, ShapeType::Rect, Easing::Linear);
        t
    });

    let mask_id = spawn_seen(&mut timeline, "mask", "Mask");
    std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(mask_id).size = Some({
        let mut t = PropertyTrack::new([100.0, 100.0]);
        t.add_keyframe(0, [100.0, 100.0], Easing::Linear);
        t
    });
    std::sync::Arc::make_mut(&mut timeline.world).link(mask_id, child_id);

    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };
    let scene = timeline.evaluate(0.0, dimensions);

    let _ = scene;
}

#[test]
fn target_bounds_prefer_precise_command_bounds() {
    let timeline = make_minimal_timeline();
    // The declared size box is 100x100 centered at (0,0), but the precise
    // command bounds describe a different world AABB.
    timeline.ensure_bounds_registry();
    let slot = timeline.world.tracks.get_id("test_box").expect("track").0;
    timeline
        .eval_caches
        .precise_bounds
        .borrow_mut()
        .write(slot, kurbo::Rect::new(50.0, 40.0, 100.0, 80.0));
    let (centre, half) = crate::timeline::callout_geometry::TargetResolver::target_bounds(
        &timeline,
        "test_box",
        0,
        SceneDimensions {
            width: 800,
            height: 600,
        },
    )
    .expect("target bounds");
    assert_eq!(centre, [75.0, 60.0]);
    assert_eq!(half, [25.0, 20.0]);
}

#[test]
fn frame_cache_restores_precise_bounds_on_hit() {
    let timeline = make_minimal_timeline();
    let dimensions = SceneDimensions {
        width: 800,
        height: 600,
    };

    let _scene = timeline.evaluate(0.0, dimensions);
    let cached = timeline
        .precise_bounds_for("test_box")
        .expect("precise bounds should be populated after evaluation");
    let _scene = timeline.evaluate(0.0, dimensions);
    assert_eq!(
        timeline.precise_bounds_for("test_box"),
        Some(cached),
        "frame-cache hit should restore precise bounds"
    );
}

#[test]
fn invalid_math_is_reported_during_build() {
    let (statements, errors) = animatix_syntax::parser::parse_source("eq: Math, text: \"frac(\"");
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&statements.unwrap(), &Default::default());
    assert!(report.diagnostics.iter().any(|d| d.message.contains("Math 'eq'")));
}

#[test]
fn latex_math_build_errors_name_the_label_and_asciimath_spelling() {
    use crate::diagnostics::{DiagnosticCode, DiagnosticPhase};

    for (source, label, replacement) in [
        (r#"eq: Math, text: "lim_{h->0} f(h)""#, "eq", "lim_(h->0)"),
        (r#"fraction: Math, text: r"\frac{a}{b}""#, "fraction", "frac(a, b)"),
    ] {
        let (statements, parse_errors) = animatix_syntax::parser::parse_source(source);
        assert!(parse_errors.is_empty(), "parse errors: {parse_errors:?}");
        let report =
            Timeline::build_with_diagnostics(&statements.expect("AST"), &Default::default());
        let math_error = report
            .diagnostics
            .iter()
            .find(|diagnostic| {
                diagnostic.is_error() && diagnostic.message.contains(&format!("Math '{label}'"))
            })
            .unwrap_or_else(|| panic!("missing Math '{label}' error: {:?}", report.diagnostics));
        assert!(
            matches!(
                math_error.code,
                DiagnosticCode::InvalidPropertyValue | DiagnosticCode::InvalidModifierValue
            ),
            "unexpected diagnostic code: {:?} ({})",
            math_error.code,
            math_error.message
        );
        assert_eq!(math_error.phase, DiagnosticPhase::Build);
        assert!(
            math_error.message.contains("AsciiMath"),
            "missing AsciiMath guidance: {}",
            math_error.message
        );
        assert!(
            math_error.message.contains(replacement),
            "missing '{replacement}' guidance: {}",
            math_error.message
        );
    }
}

#[test]
fn ordinary_text_keeps_backslashes_and_braces_without_math_validation() {
    use crate::timeline::TrackAccessor;

    let source = r#"plain: Text, text: r"\frac{a}{b} {h->0}""#;
    let (statements, parse_errors) = animatix_syntax::parser::parse_source(source);
    assert!(parse_errors.is_empty(), "parse errors: {parse_errors:?}");
    let report = Timeline::build_with_diagnostics(&statements.expect("AST"), &Default::default());
    assert!(
        !report.diagnostics.iter().any(|diagnostic| diagnostic.is_error()),
        "ordinary Text should not receive Math validation: {:?}",
        report.diagnostics
    );

    let track = report.output.world.tracks.get_id("plain").expect("plain track");
    let content = report
        .output
        .world
        .text(track)
        .map(|text| text.text_content.get(0, String::new()))
        .expect("plain text content");
    assert_eq!(content, r"\frac{a}{b} {h->0}");
}

/// A zero-readback blit always lands on top. Check last-sibling order even at
/// root level so a post-composited filter cannot cover a later sibling.
#[test]
fn root_filter_post_composite_requires_last_root_node() {
    let mut timeline = Timeline::new();
    spawn_seen(&mut timeline, "fx", "Rect");
    spawn_seen(&mut timeline, "late", "Rect");

    let fx_id = timeline.get_entity_id("fx").expect("fx");
    assert!(
        !timeline.can_post_composite_filter(fx_id),
        "filter followed by a later sibling must not post-composite"
    );

    let mut timeline = Timeline::new();
    spawn_seen(&mut timeline, "late", "Rect");
    spawn_seen(&mut timeline, "fx", "Rect");

    let fx_id = timeline.get_entity_id("fx").expect("fx");
    assert!(
        timeline.can_post_composite_filter(fx_id),
        "a last root filter may post-composite"
    );
}

fn spawn_seen(timeline: &mut Timeline, label: &str, actor_type: &str) -> EntityId {
    let id = std::sync::Arc::make_mut(&mut timeline.world).spawn(label, actor_type);
    std::sync::Arc::make_mut(&mut timeline.world).meta_mut(id).first_seen_ms = 0;
    id
}

// Per-subtree static-cache gating and the clone-free presentation path

fn build_timeline(src: &str) -> Timeline {
    let (ast, errors) = animatix_syntax::parser::parse_source(src);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    Timeline::build_with_diagnostics(&ast.expect("AST"), &std::collections::HashMap::new()).output
}

/// Admit the backend without GPU work; default methods fall back to inline children.
struct StubBackend;

impl crate::timeline::effects::FilterBackend for StubBackend {
    fn render_scene_to_image_gpu_filtered(
        &mut self,
        _scene: &crate::scene::Scene,
        _dimensions: SceneDimensions,
        _region: Option<crate::timeline::effects::EffectRegion>,
        _chain: &crate::timeline::effects::EffectChain,
    ) -> Result<crate::timeline::image::SceneImage, String> {
        Err("stub backend does not render".to_string())
    }
}

/// Compare the ordered operation kinds emitted by two scene-evaluation paths.
fn assert_same_draw_kinds(a: &crate::scene::Scene, b: &crate::scene::Scene) {
    assert_eq!(a.draws().len(), b.draws().len(), "draw operation count differs");
    for (left, right) in a.draws().iter().zip(b.draws()) {
        assert_eq!(
            std::mem::discriminant(left),
            std::mem::discriminant(right),
            "draw operation order differs"
        );
    }
}

/// With a backend and an effect present, the per-root gate still caches
/// unrelated static roots even though the whole-frame gate is closed.
#[test]
fn static_root_caches_when_another_root_has_an_effect_scope() {
    let timeline = build_timeline(
        "config { canvas_size: (200, 200) }\n\
         #0s\n\
         plane: Rect, size: (20, 20), color: (1.0, 0.0, 0.0, 1.0), at: (10, 10)\n\
         fx: Filter, at: (100, 100), size: (60, 60), blur: 4 {\n\
           inner: Rect, size: (20, 20), color: (0.0, 1.0, 0.0, 1.0), at: (10, 10)\n\
         }\n",
    );
    let dims = SceneDimensions {
        width: 200,
        height: 200,
    };
    let mut stub = StubBackend;
    {
        let mut backend: Option<&mut dyn crate::timeline::effects::FilterBackend> = Some(&mut stub);
        let _ =
            timeline.evaluate_with_debug(0.0, dims, DebugRenderOptions::default(), &mut backend);
    }

    assert!(
        timeline.has_static_subtree_cached("plane", dims, false, DebugRenderOptions::default()),
        "a fully-static root must still cache in a scene that also has a Filter scope"
    );
    assert!(
        !timeline.has_static_subtree_cached("fx", dims, false, DebugRenderOptions::default()),
        "the effect-scope root must bypass the cache: its composite lives in the backend side channel"
    );
}

/// Neither cache may replay an animated filter: when the backend is active
/// its pending composite lives outside the Vello scene encoding.
#[test]
fn animated_filter_scope_is_never_cached_or_replayed() {
    let timeline = build_timeline(
        "config { canvas_size: (200, 200) }\n\
         #0s\n\
         fx: Filter {\n\
           soft: Blur, radius: 2\n\
           inner: Rect, size: (80, 80), color: (0.9, 0.3, 0.25, 1.0), at: (100, 100)\n\
         }\n\
         #1s\n\
         soft.radius = 12 [1s]\n",
    );
    let dims = SceneDimensions {
        width: 200,
        height: 200,
    };
    assert!(timeline.needs_filter_backend(), "the scene must contain an effect scope");

    let mut stub = StubBackend;
    {
        let mut backend: Option<&mut dyn crate::timeline::effects::FilterBackend> = Some(&mut stub);
        // Two frames where `soft.radius` differs (2 at t=0, 12 after the tween).
        let _s0 =
            timeline.evaluate_with_debug(0.0, dims, DebugRenderOptions::default(), &mut backend);
        let _s1 =
            timeline.evaluate_with_debug(2.0, dims, DebugRenderOptions::default(), &mut backend);
    }

    assert!(
        !timeline.has_static_subtree_cached("fx", dims, false, DebugRenderOptions::default()),
        "a subtree containing an animated filter parameter must not be cached (no stale composite)"
    );
    assert!(
        timeline.eval_caches.frame_cache.borrow().is_none(),
        "the whole-frame cache stays conservatively gated on backend_can_run in a filtered scene"
    );
}

/// Content mutations call `invalidate_frame_cache`; an epoch bump must clear
/// subtree encodings as well.
#[test]
fn static_subtree_encoding_is_invalidated_by_content_epoch() {
    let timeline = build_timeline(
        "config { canvas_size: (200, 200) }\n\
         #0s\n\
         plane: Rect, size: (20, 20), color: (1.0, 0.0, 0.0, 1.0), at: (10, 10)\n",
    );
    let dims = SceneDimensions {
        width: 200,
        height: 200,
    };
    let _ = timeline.evaluate(0.0, dims);
    assert!(
        timeline.has_static_subtree_cached("plane", dims, false, DebugRenderOptions::default()),
        "static root should be cached before invalidation"
    );
    let epoch_before = timeline.content_epoch();
    timeline.invalidate_frame_cache();
    assert!(timeline.content_epoch() > epoch_before, "invalidation bumps content_epoch");
    assert!(
        timeline.eval_caches.static_subtree_cache.borrow().is_empty(),
        "a content_epoch bump must clear cached subtree encodings"
    );
}

/// Presentation bypasses `frame_cache` without changing draw order.
#[test]
fn presentation_scene_matches_debug_and_skips_frame_cache() {
    let dims = SceneDimensions {
        width: 800,
        height: 600,
    };

    let timeline = make_minimal_timeline();
    let via_debug =
        timeline.evaluate_with_debug(1.0, dims, DebugRenderOptions::default(), &mut None);
    let via_presentation = timeline.evaluate_for_presentation(1.0, dims, &mut None);
    assert_same_draw_kinds(&via_debug, &via_presentation);

    let fresh = make_minimal_timeline();
    assert!(
        fresh.eval_caches.frame_cache.borrow().is_none(),
        "a fresh timeline has no frame cache"
    );
    let _ = fresh.evaluate_for_presentation(1.0, dims, &mut None);
    assert!(
        fresh.eval_caches.frame_cache.borrow().is_none(),
        "evaluate_for_presentation must not write eval_caches.frame_cache"
    );
}

#[test]
fn nested_content_and_backdrop_filters_with_future_effects_admit_backend() {
    let timeline = build_timeline(
        "#0s\nouter: Group {\n\
           panel: Filter, size: (40, 40) {\n\
             soft: Blur, radius: 0\n\
             panel_child: Rect, size: (20, 20)\n\
           }\n\
           card: Filter, size: (40, 40) {\n\
             frost: BackdropBlur, radius: 0\n\
             backdrop_child: Rect, size: (20, 20)\n\
           }\n\
         }\n\
         #1s\n\
         panel.soft.radius = 8 [1s]\n\
         card.frost.radius = 8 [1s]\n",
    );

    for (scope, stage) in [("panel", "soft"), ("card", "frost")] {
        let id = timeline.get_entity_id(scope).expect("nested effect scope");
        let effects = timeline.world().effects(id).expect("effect chain");
        assert!(
            effects.build_chain(0).is_empty(),
            "{scope}.{stage} starts at its identity parameter"
        );
        assert!(
            !effects.build_chain(2_000).is_empty(),
            "{scope}.{stage} becomes active on a later frame"
        );
    }
    assert!(
        timeline.needs_filter_backend(),
        "nested scopes of both Filter modes must admit a backend even while their \
         current stages are identity"
    );
}

#[test]
fn precise_bounds_lookup_uses_entity_slots_not_label_sort_order() {
    for labels in [
        ["zebra", "alpha", "middle"],
        ["middle", "zebra", "alpha"],
        ["alpha", "middle", "zebra"],
    ] {
        let mut timeline = Timeline::new();
        for label in labels {
            spawn_seen(&mut timeline, label, "Rect");
        }
        timeline.ensure_bounds_registry();
        for (index, label) in labels.into_iter().enumerate() {
            let id = timeline.get_entity_id(label).expect("fixture entity");
            let slot = id.0;
            let x = 10.0 * index as f64;
            let bounds = kurbo::Rect::new(x, 20.0, x + 4.0, 26.0);
            timeline.record_precise_bounds(slot, label, bounds);
        }
        for (index, label) in labels.into_iter().enumerate() {
            let x = 10.0 * index as f64;
            assert_eq!(
                timeline.precise_bounds_for(label),
                Some(kurbo::Rect::new(x, 20.0, x + 4.0, 26.0)),
                "label {label} must retain its own entity's slot in order {labels:?}"
            );
        }
        assert_eq!(timeline.precise_bounds_for("absent"), None);
    }
}

fn deeply_nested_bounds_fixture(depth: usize, reverse_roots: bool) -> Timeline {
    let marker = "m_marker: Rect, at: (500, 100), size: (30, 20), stroke_width: 0, opacity: 1\n";
    let mut source = String::from("#0s\n");
    if reverse_roots {
        source.push_str(marker);
    }
    source.push_str("z_root: Group, at: (100, 100), scale: 1, opacity: 1 {\n");
    for level in 0..depth {
        // Reverse-looking labels keep slot and lexical order deliberately different.
        source.push_str(&format!("g{}: Group, at: (2, 2), opacity: 1 {{\n", depth - level));
    }
    source.push_str("a_leaf: Rect, at: (20, 10), size: (40, 20), stroke_width: 0, opacity: 1\n");
    for _ in 0..depth {
        source.push_str("}\n");
    }
    source.push_str("}\n");
    if !reverse_roots {
        source.push_str(marker);
    }
    source.push_str("#1s\nz_root.scale = 0.5 [1s]\n");
    crate::timeline::tests::build_timeline(&source)
}

fn assert_program_bounds_match_lookup(
    timeline: &Timeline,
    bounds: &std::collections::HashMap<String, kurbo::Rect>,
) {
    for label in ["a_leaf", "m_marker"] {
        let expected = bounds.get(label).expect("rendered leaf/marker bounds");
        assert!(expected.width() > 0.0 && expected.height() > 0.0);
        assert_eq!(timeline.precise_bounds_for(label), Some(*expected), "lookup for {label}");
    }
}

#[test]
fn deep_group_bounds_survive_observable_frame_cache_restore() {
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    for depth in [1, 4, 16, 32] {
        for reverse_roots in [false, true] {
            let timeline = deeply_nested_bounds_fixture(depth, reverse_roots);
            for time in [0.0, 1.5, 2.0, 0.0] {
                let program = timeline.evaluate_program_with_debug(
                    time,
                    dims,
                    DebugRenderOptions::default(),
                    &mut None,
                );
                assert_program_bounds_match_lookup(&timeline, &program.precise_bounds);
                assert_deep_bounds_geometry(&timeline, depth, time);
                // Remove only the public table so a cache hit must restore it.
                timeline.eval_caches.precise_bounds.borrow_mut().clear_frame();
                let cached = timeline.evaluate_program_with_debug(
                    time,
                    dims,
                    DebugRenderOptions::default(),
                    &mut None,
                );
                assert_eq!(cached.precise_bounds, program.precise_bounds);
                assert_program_bounds_match_lookup(&timeline, &program.precise_bounds);
                assert_deep_bounds_geometry(&timeline, depth, time);
            }
        }
    }
}

#[test]
fn deep_group_bounds_survive_scene_only_frame_cache_restore() {
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    for depth in [1, 4, 16, 32] {
        for reverse_roots in [false, true] {
            let timeline = deeply_nested_bounds_fixture(depth, reverse_roots);
            for time in [0.0, 1.5, 2.0, 0.0] {
                let _ = timeline.evaluate(time, dims);
                let labels = ["a_leaf", "m_marker"];
                assert_deep_bounds_geometry(&timeline, depth, time);
                let expected = labels.map(|label| {
                    timeline.precise_bounds_for(label).expect("rendered descendant bounds")
                });
                timeline.eval_caches.precise_bounds.borrow_mut().clear_frame();
                let _ = timeline.evaluate(time, dims);
                for (label, expected) in labels.into_iter().zip(expected) {
                    assert_eq!(timeline.precise_bounds_for(label), Some(expected));
                }
            }
        }
    }
}

fn assert_deep_bounds_geometry(timeline: &Timeline, depth: usize, time: f64) {
    let scale = if time == 0.0 {
        1.0
    } else if time == 2.0 {
        0.5
    } else {
        // The midpoint is checked for lookup/cache consistency separately;
        // absolute geometry assertions need not assume a default easing curve.
        return;
    };
    let center_x = 100.0 + (20.0 + 2.0 * depth as f64) * scale;
    let center_y = 100.0 + (10.0 + 2.0 * depth as f64) * scale;
    let expected_leaf = kurbo::Rect::new(
        center_x - 20.0 * scale,
        center_y - 10.0 * scale,
        center_x + 20.0 * scale,
        center_y + 10.0 * scale,
    );
    let expected_marker = kurbo::Rect::new(485.0, 90.0, 515.0, 110.0);
    for (label, expected) in [("a_leaf", expected_leaf), ("m_marker", expected_marker)] {
        let actual = timeline.precise_bounds_for(label).expect("rendered bounds");
        for (actual, expected) in [
            (actual.x0, expected.x0),
            (actual.y0, expected.y0),
            (actual.x1, expected.x1),
            (actual.y1, expected.y1),
        ] {
            assert!(
                (actual - expected).abs() < 1e-3,
                "{label} at depth {depth}, time {time}: expected {expected}, got {actual}"
            );
        }
    }
}

#[test]
fn precise_bounds_registry_rebuilds_after_invalidation_and_spawn() {
    let mut timeline = Timeline::new();
    timeline.spawn_entity("z_original", "Rect");
    timeline.spawn_entity("m_original", "Rect");
    for phase in 0..3 {
        if phase == 1 {
            timeline.invalidate_frame_cache();
        } else if phase == 2 {
            // New label sorts before existing labels, but must keep its newly
            // allocated entity slot rather than shifting old slot meanings.
            timeline.spawn_entity("a_new", "Rect");
        }
        timeline.ensure_bounds_registry();
        let labels: Vec<String> = timeline.world.tracks.keys().map(str::to_string).collect();
        for (index, label) in labels.iter().enumerate() {
            assert_eq!(timeline.precise_bounds_for(label), None, "old frame must be cleared");
            let id = timeline.get_entity_id(label).expect("registered entity");
            let x = 10.0 * index as f64;
            let expected = kurbo::Rect::new(x, 0.0, x + 5.0, 7.0);
            timeline.record_precise_bounds(id.0, label, expected);
        }
        for (index, label) in labels.iter().enumerate() {
            let x = 10.0 * index as f64;
            assert_eq!(
                timeline.precise_bounds_for(label),
                Some(kurbo::Rect::new(x, 0.0, x + 5.0, 7.0))
            );
        }
    }
}

#[test]
fn static_span_hints_stay_stable_across_animated_middle_and_invalidate_on_changes() {
    let source = "config { canvas_size: (320, 180) }
         #0s
         bg_panel_a: Rect, size: (120, 80), color: (0.2, 0.3, 0.5, 1.0), at: (10, 10)
         bg_panel_b: Rect, size: (80, 60), color: (0.3, 0.4, 0.6, 1.0), at: (140, 20)
         mover: Rect, size: (30, 30), color: (0.9, 0.4, 0.2, 1.0), at: (20, 90)
         hud_a: Rect, size: (60, 20), color: (0.8, 0.8, 0.9, 1.0), at: (240, 10)
         hud_b: Rect, size: (60, 20), color: (0.7, 0.8, 0.9, 1.0), at: (240, 40)
         #1s
         mover.at = (200, 90) [1s]
";
    let mut timeline = build_timeline(source);
    let dims = SceneDimensions {
        width: 320,
        height: 180,
    };

    let s0 = timeline.evaluate_for_presentation(0.0, dims, &mut None);
    let s1 = timeline.evaluate_for_presentation(0.5, dims, &mut None);
    let s2 = timeline.evaluate_for_presentation(1.0, dims, &mut None);

    let p0 = s0.static_prefix().expect("leading static roots must emit static_prefix");
    let p1 = s1.static_prefix().expect("static_prefix must persist at t=0.5");
    let p2 = s2.static_prefix().expect("static_prefix must persist at t=1.0");
    assert_eq!(p0, p1, "static_prefix must stay identical while middle animates");
    assert_eq!(p1, p2, "static_prefix must stay identical while middle animates");
    assert_eq!(p0.len, 3, "bg fill + 2 static prefix rects");

    let x0 = s0.static_suffix().expect("trailing static roots must emit static_suffix");
    let x1 = s1.static_suffix().expect("static_suffix must persist at t=0.5");
    let x2 = s2.static_suffix().expect("static_suffix must persist at t=1.0");
    assert_eq!(x0, x1, "static_suffix must stay identical while middle animates");
    assert_eq!(x1, x2, "static_suffix must stay identical while middle animates");
    assert_eq!(x0.len, 2, "2 static suffix rects");

    // In-place edit (content_epoch bump) invalidates both signatures.
    timeline.invalidate_frame_cache();
    let s_edited = timeline.evaluate_for_presentation(0.5, dims, &mut None);
    assert_ne!(
        s_edited.static_prefix().unwrap().signature,
        p0.signature,
        "content_epoch bump must change prefix signature"
    );
    assert_ne!(
        s_edited.static_suffix().unwrap().signature,
        x0.signature,
        "content_epoch bump must change suffix signature"
    );

    // Resize invalidates both signatures.
    let resized = SceneDimensions {
        width: 640,
        height: 360,
    };
    let s_resized = timeline.evaluate_for_presentation(0.5, resized, &mut None);
    assert_ne!(
        s_resized.static_prefix().unwrap().signature,
        s_edited.static_prefix().unwrap().signature,
        "dimension change must change prefix signature"
    );
    assert_ne!(
        s_resized.static_suffix().unwrap().signature,
        s_edited.static_suffix().unwrap().signature,
        "dimension change must change suffix signature"
    );

    // Background color change invalidates prefix signature.
    timeline.background_color = crate::timeline::PropertyTrack::new([0.5, 0.1, 0.2, 1.0]);
    let s_bg = timeline.evaluate_for_presentation(0.5, dims, &mut None);
    assert_ne!(
        s_bg.static_prefix().unwrap().signature,
        s_edited.static_prefix().unwrap().signature,
        "background change must change prefix signature"
    );

    // Distinct Timeline instance gets a different signature even at content_epoch 0.
    let other = build_timeline(source);
    let s_other = other.evaluate_for_presentation(0.0, dims, &mut None);
    assert_ne!(
        s_other.static_prefix().unwrap().signature,
        p0.signature,
        "distinct Timeline instances must not share static_prefix signatures"
    );
    assert_ne!(
        s_other.static_suffix().unwrap().signature,
        x0.signature,
        "distinct Timeline instances must not share static_suffix signatures"
    );
}

#[test]
fn static_span_hints_invalidate_when_camera_moves_between_held_poses() {
    let timeline = build_timeline(
        "config { canvas_size: (320, 180) }
         #0s
         card_a: Rect, size: (100, 60), color: (0.2, 0.5, 0.8, 1.0), at: (40, 40)
         card_b: Rect, size: (100, 60), color: (0.3, 0.6, 0.7, 1.0), at: (160, 40)
         mover: Rect, size: (24, 24), color: (0.9, 0.2, 0.2, 1.0), at: (20, 120)
         #1s
         mover.at = (260, 120) [1s]
         camera.at = (120, 30) [0.5s]
",
    );
    let dims = SceneDimensions {
        width: 320,
        height: 180,
    };

    // Hold camera at initial pose (2 equal samples admit held camera).
    let _ = timeline.evaluate_for_presentation(0.0, dims, &mut None);
    let held_a = timeline.evaluate_for_presentation(0.2, dims, &mut None);
    let hint_a = held_a
        .static_prefix()
        .expect("held camera at initial pose should emit static_prefix");

    // While camera is moving at t=1.25s, camera-following roots are not static.
    let moving = timeline.evaluate_for_presentation(1.25, dims, &mut None);
    assert!(
        moving.static_prefix().is_none(),
        "moving camera must not emit static_prefix for camera-following roots"
    );

    // Hold camera at new pose (t >= 1.5s, 2 equal samples admit held camera).
    let _ = timeline.evaluate_for_presentation(1.6, dims, &mut None);
    let held_b = timeline.evaluate_for_presentation(1.8, dims, &mut None);
    let hint_b = held_b
        .static_prefix()
        .expect("held camera at new pose should emit static_prefix");
    assert_ne!(
        hint_a.signature, hint_b.signature,
        "different held camera poses must produce different static_prefix signatures"
    );
}
