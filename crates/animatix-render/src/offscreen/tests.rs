use super::*;

// Shared with `tests/offscreen_render.rs` so the two suites cannot drift.
#[path = "../../tests/common/mod.rs"]
mod common;
use self::common::{build, build_checked};

/// One renderer, or `None` after applying the suite's GPU skip policy.
fn new_renderer() -> Option<OffscreenRenderer> {
    match OffscreenRenderer::new() {
        Ok(renderer) => Some(renderer),
        Err(_) => {
            crate::testing::skip_if_no_gpu();
            None
        },
    }
}

const FRAME: SceneDimensions = SceneDimensions {
    width: 400,
    height: 300,
};

fn render_frame(
    renderer: &mut OffscreenRenderer,
    timeline: &Timeline,
    time: f64,
    dims: SceneDimensions,
) -> RenderedFrame {
    renderer.render_timeline(timeline, time, dims).expect("render should succeed")
}

fn px(frame: &RenderedFrame, x: usize, y: usize) -> [u8; 4] {
    let base = (y * frame.width as usize + x) * 4;
    [
        frame.rgba[base],
        frame.rgba[base + 1],
        frame.rgba[base + 2],
        frame.rgba[base + 3],
    ]
}

fn is_red(frame: &RenderedFrame, x: usize, y: usize) -> bool {
    let p = px(frame, x, y);
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

#[test]
fn imported_glb_preserves_nearest_and_linear_in_both_depth_modes() {
    use animatix::scene::Draw;
    use animatix::timeline::{BuildOptions, SpatialDepthMode, assets::AssetCache};
    use std::sync::Arc;

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "dual-filter.glb",
            include_bytes!("../../tests/fixtures/dual-filter.glb"),
        )
        .unwrap();
    let report = Timeline::build_with_options(
        &common::parse(
            r#"
config { canvas_size:(480,260) }
#0s
stage: Space3D, at:(240,130), view:"front" {
    sample: Mesh3D, source:"dual-filter.glb", unit_scale:98, shade:"flat"
}
"#,
        ),
        &Default::default(),
        BuildOptions::default().with_asset_cache(Arc::new(assets)),
    );
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    let dims = SceneDimensions {
        width: 480,
        height: 260,
    };
    for spatial_depth in [SpatialDepthMode::Gpu, SpatialDepthMode::Reference] {
        let (pixels, program) = renderer
            .render_timeline_observable(
                &report.output,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })),
            spatial_depth == SpatialDepthMode::Gpu,
        );
        assert_eq!(px(&pixels, 98, 130), [255, 0, 0, 255]);
        assert_eq!(px(&pixels, 147, 130), [0, 0, 255, 255]);
        for x in [333, 382] {
            let [r, g, b, a] = px(&pixels, x, 130);
            assert!(
                r > 40 && b > 40 && g == 0 && a == 255,
                "{spatial_depth:?}: {r}, {g}, {b}, {a}"
            );
        }
    }
}

#[test]
fn imported_glb_selects_distinct_min_and_mag_filters_in_both_depth_modes() {
    use animatix::scene::Draw;
    use animatix::timeline::{BuildOptions, SpatialDepthMode, assets::AssetCache};
    use std::sync::Arc;

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "mixed-filter.glb",
            include_bytes!("../../tests/fixtures/mixed-filter.glb"),
        )
        .unwrap();
    let report = Timeline::build_with_options(
        &common::parse(
            r#"
config { canvas_size:(600,210) }
#0s
stage: Space3D, at:(300,105), view:"front" {
    sample: Mesh3D, source:"mixed-filter.glb", unit_scale:100, shade:"flat"
}
"#,
        ),
        &Default::default(),
        BuildOptions::default().with_asset_cache(Arc::new(assets)),
    );
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    // At 1x (200 px wide) the 512-texel texture is minified in both 1x GPU MSAA
    // and 2x CPU reference; at 3x (600 px wide) it is magnified in both modes.
    for (width, height, half_spacing, minified) in [
        (600usize, 210usize, 120, true),
        (1800, 630, 360, false),
        (600, 210, 120, true),
    ] {
        let dims = SceneDimensions {
            width: width as u32,
            height: height as u32,
        };
        for spatial_depth in [SpatialDepthMode::Gpu, SpatialDepthMode::Reference] {
            let (pixels, program) = renderer
                .render_canvas_observable(
                    &report.output,
                    0.,
                    dims,
                    DebugRenderOptions {
                        spatial_depth,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(
                program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })),
                spatial_depth == SpatialDepthMode::Gpu,
            );
            // Both quads use the same stripes and magnification filter. Their
            // left/right colors only diverge when the left uses nearest minification.
            let center = width / 2;
            let y = height / 2;
            let difference: u32 = (center - 50..center + 50)
                .map(|x| {
                    let left = px(&pixels, x - half_spacing, y);
                    let right = px(&pixels, x + half_spacing, y);
                    u32::from(left[0].abs_diff(right[0]))
                })
                .sum();
            let bounds = if minified { 800..25_501 } else { 0..200 };
            assert!(bounds.contains(&difference), "{spatial_depth:?}, width {width}: {difference}");
        }
    }
}

#[test]
fn imported_mesh_renders_textures_and_depth_on_the_gpu() {
    use animatix::scene::{Draw, SpatialShape};
    use animatix::timeline::{BuildOptions, SpatialDepthMode, assets::AssetCache};
    use std::sync::Arc;

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "avocado.glb",
            include_bytes!("../../../animatix/tests/fixtures/assets/avocado.glb"),
        )
        .unwrap();
    assets
        .insert_image_bytes(
            "contours.png",
            include_bytes!("../../../animatix/tests/fixtures/assets/contours.png"),
        )
        .unwrap();
    let source = r#"
#0s
stage: Space3D, at:(80,124), view:"back" {
    fruit: Mesh3D, source:"avocado.glb", texture:"contours.png", unit_scale:1600, shade:"flat"
    probe: Sphere, xyz:(0,28,53), radius:10, color:hex_color("0022ff"), shade:"flat"
    cylinder: Cylinder, xyz:(-52,-30,12), radius:4, height:8, opacity:0
}
#1s
probe.xyz = (0,-28,53)
stage.view = ortho(azimuth_deg:168,pitch_deg:0)
#2s
cylinder.opacity = 0.5
"#;
    let report = Timeline::build_with_options(
        &common::parse(source),
        &Default::default(),
        BuildOptions::default().with_asset_cache(Arc::new(assets)),
    );
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    let timeline = report.output;
    let dims = SceneDimensions {
        width: 160,
        height: 144,
    };
    let mut initial = None;
    for time in [0., 1., 0., 2.] {
        let reference_options = DebugRenderOptions {
            spatial_depth: SpatialDepthMode::Reference,
            ..Default::default()
        };
        let (reference, program) = renderer
            .render_timeline_observable(&timeline, time, dims, reference_options)
            .unwrap();
        assert!(!program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })));
        let (fast, program) = renderer
            .render_timeline_observable(&timeline, time, dims, DebugRenderOptions::default())
            .unwrap();
        let spatial = program.scene.draws().iter().any(|draw| {
            matches!(draw, Draw::Spatial { layer, .. } if layer.patches.iter().any(|patch| {
                matches!(&patch.shape, SpatialShape::Mesh { texture: Some(_), .. })
            }))
        });
        assert!(spatial, "translucent cylinders stay on the GPU spatial path");
        if time == 2. {
            assert_eq!(px(&fast, 80, 71), [0, 34, 255, 255]);
            continue;
        }
        if time > 0. {
            assert_eq!(px(&fast, 80, 71), [0, 34, 255, 255]);
        } else {
            let sample = px(&fast, 80, 71);
            assert!(sample[0] > sample[2], "front of avocado should hide the rear probe");
            if let Some(prior) = &initial {
                assert_eq!(prior, &fast.rgba, "seeking must restore the same textured frame");
            } else {
                initial = Some(fast.rgba.clone());
            }
        }
        let different = fast
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.rgba.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 16))
            .count();
        assert!(
            different < (dims.width * dims.height / 20) as usize,
            "{different} pixels differ at {time}s"
        );
    }
}

#[test]
fn sectioned_mesh_and_box_cap_stay_on_gpu_and_match_reference_across_orbit() {
    use animatix::scene::{Draw, SpatialShape};
    use animatix::timeline::{BuildOptions, SpatialDepthMode, assets::AssetCache};
    use std::sync::Arc;

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "avocado.glb",
            include_bytes!("../../../animatix/tests/fixtures/assets/avocado.glb"),
        )
        .unwrap();
    assets
        .insert_image_bytes(
            "contours.png",
            include_bytes!("../../../animatix/tests/fixtures/assets/contours.png"),
        )
        .unwrap();
    let source = r#"
config { canvas_size:(240,180) }
#0s
stage: Space3D, at:(120,90), view:ortho(azimuth_deg:270,pitch_deg:0),
    light_dir:(0.3,-1,0.9), shadows:false, section_normal:(1,0,0), section_offset:0 {
    base: Box3D, xyz:(0,0,-7), size:(179,118,10), color:hex_color("374d5a")
    model: Mesh3D, source:"avocado.glb", texture:"contours.png", unit_scale:2900
}
#1s
stage.view = ortho(azimuth_deg:159,pitch_deg:12) [0.8s, ease:ease_in_out]
"#;
    let report = Timeline::build_with_options(
        &common::parse(source),
        &Default::default(),
        BuildOptions::default().with_asset_cache(Arc::new(assets)),
    );
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    let timeline = report.output;
    let dims = SceneDimensions {
        width: 240,
        height: 180,
    };
    for time in [0., 1.35, 1.8, 0.] {
        let (reference, reference_program) = renderer
            .render_timeline_observable(
                &timeline,
                time,
                dims,
                DebugRenderOptions {
                    spatial_depth: SpatialDepthMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            !reference_program
                .scene
                .draws()
                .iter()
                .any(|draw| { matches!(draw, Draw::Spatial { .. }) })
        );

        let (fast, program) = renderer
            .render_timeline_observable(&timeline, time, dims, DebugRenderOptions::default())
            .unwrap();
        let layer = program.scene.draws().iter().find_map(|draw| match draw {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        });
        let patches = layer.expect("sectioned opaque geometry should use the GPU layer");
        assert!(patches.patches.iter().any(|patch| {
            !patch.section_planes.is_empty() && matches!(&patch.shape, SpatialShape::Face)
        }));
        assert!(patches.patches.iter().any(|patch| {
            !patch.section_planes.is_empty()
                && matches!(
                    &patch.shape,
                    SpatialShape::Mesh {
                        texture: Some(_),
                        ..
                    }
                )
        }));
        assert!(
            patches.patches.iter().any(|patch| {
                !patch.section_planes.is_empty()
                    && matches!(&patch.shape, SpatialShape::Mesh { texture: None, .. })
            }),
            "the intersected box should contribute a GPU cap mesh"
        );

        let different = fast
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reference.rgba.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 16))
            .count();
        assert!(
            different < (dims.width * dims.height / 20) as usize,
            "{different} pixels differ at {time}s"
        );
    }
}

#[test]
fn canvas_export_scales_edge_content_and_letterboxes_transitions() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (400, 300) }
#0s
edge: Rect, at: (360, 260), size: (36, 28), color: red
"#,
    );
    let fitted = SceneDimensions {
        width: 200,
        height: 150,
    };
    let portrait = SceneDimensions {
        width: 200,
        height: 350,
    };
    let options = DebugRenderOptions::default();
    let frame = renderer.render_canvas(&timeline, 0.0, fitted, options).unwrap();
    assert!(is_red(&frame, 180, 130));
    let frame = renderer.render_canvas(&timeline, 0.0, portrait, options).unwrap();
    assert!(is_red(&frame, 180, 230));
    assert_eq!(px(&frame, 180, 320), [0, 0, 0, 255]);
    let transition = renderer
        .render_canvas_transition(
            &timeline,
            0.0,
            &timeline,
            0.0,
            0.5,
            "fade".into(),
            animatix::easing::Easing::Linear,
            portrait,
            options,
        )
        .unwrap();
    assert_eq!(frame.rgba, transition.rgba);
}

#[test]
fn fitted_export_resamples_cached_model_geometry_at_the_output_density() {
    use animatix::timeline::SpatialDepthMode;

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (100, 80) }
#0s
view: Space3D, at:(50,40), view:"front", light_dir:(0,1,1) {
  body: Box3D, size:(30,12,22), color:red {
    @front { mark: Rect, at:(8, 0), size:(3,3), color:white }
  }
}
"#,
    );
    let sample = |renderer: &mut OffscreenRenderer, width, height| {
        let output = SceneDimensions { width, height };
        let options = DebugRenderOptions {
            spatial_depth: SpatialDepthMode::Reference,
            ..Default::default()
        };
        let (frame, program) =
            renderer.render_canvas_observable(&timeline, 0., output, options).unwrap();
        assert!(is_red(&frame, width as usize / 2, height as usize / 2));
        program
            .scene
            .draws()
            .iter()
            .map(|draw| match draw {
                animatix::scene::Draw::Fill { brush, .. }
                | animatix::scene::Draw::FillRect { brush, .. } => brush
                    .as_image()
                    .map_or(0, |image| image.image.width as usize * image.image.height as usize),
                _ => 0,
            })
            .sum::<usize>()
    };
    let original = sample(&mut renderer, 100, 80);
    // The wider target still fits the 100x80 canvas at exactly 2x.
    let large = sample(&mut renderer, 240, 160);
    assert!(original > 0 && large >= original * 3, "{original} -> {large}");
    assert_eq!(sample(&mut renderer, 100, 80), original);
}

fn clip_geometry_warnings(source: &str) -> Vec<String> {
    let timeline = build(source);
    let _ = timeline.evaluate(0.5, FRAME);
    timeline.runtime_diagnostics().iter().map(|d| d.message.clone()).collect()
}

fn assert_clip_geometry_warning(source: &str, context: &str) {
    let warnings = clip_geometry_warnings(source);
    assert!(
        warnings.iter().any(|m| m.contains("provides no clip geometry")),
        "expected a clip-geometry warning {context}, got {warnings:?}"
    );
}

mod readback_reuse_tests {
    use super::*;

    use super::common::solid_rect_timeline;

    /// The readback buffer is parked and reused. The second
    /// render from the same renderer walks the reuse path — its pixels must
    /// be byte-identical to a fresh renderer's (no stale-buffer bleed, no
    /// unzeroed padding), and its `Arc` must share the renderer's parked
    /// buffer while the caller holds it (the fallback only fires when a
    /// consumer keeps the previous frame alive).
    #[test]
    fn readback_reuse_is_pixel_identical_to_fresh_renderer() {
        let Some(mut reused) = new_renderer() else {
            return;
        };
        let Some(mut fresh) = new_renderer() else {
            return;
        };
        let timeline = solid_rect_timeline();
        let dims = SceneDimensions {
            width: 320,
            height: 240,
        };

        // Frame 1 primes the parked buffer; frame 2 takes the reuse path.
        let _ = reused.render_timeline(&timeline, 0.0, dims).expect("frame 1");
        let second = reused.render_timeline(&timeline, 0.0, dims).expect("frame 2");
        let reference = fresh.render_timeline(&timeline, 0.0, dims).expect("reference");

        // The reuse path actually ran: frame 2's buffer IS the parked one.
        let parked = reused.readback_pool.last().expect("parked buffer");
        assert!(
            std::sync::Arc::ptr_eq(parked, &second.rgba),
            "frame 2 should share the renderer's parked readback buffer"
        );
        assert_eq!(second.rgba.len(), reference.rgba.len());
        assert!(
            second.rgba.as_ref() == reference.rgba.as_ref(),
            "reused-readback frame diverged from a fresh renderer's output"
        );
    }

    /// The parked buffer must not be handed to two callers at once: holding
    /// the previous frame alive forces the next readback onto a fresh
    /// allocation (never a shared mutation).
    #[test]
    fn held_frame_forces_fresh_allocation_not_shared_mutation() {
        let Some(mut renderer) = new_renderer() else {
            return;
        };
        let timeline = solid_rect_timeline();
        let dims = SceneDimensions {
            width: 160,
            height: 120,
        };

        let held = renderer.render_timeline(&timeline, 0.0, dims).expect("frame 1");
        let next = renderer.render_timeline(&timeline, 0.0, dims).expect("frame 2");
        assert!(
            !std::sync::Arc::ptr_eq(&held.rgba, &next.rgba),
            "a held frame must force a new buffer, not share the parked one"
        );
        // And the held frame's pixels are untouched by the second render.
        let mid = ((60 * held.width + 80) * 4) as usize;
        assert!(held.rgba[mid] > 200, "held frame was clobbered by the next render");
    }

    /// The pipelined begin/wait pair must produce pixels identical to
    /// the blocking path, across the rotating buffer pair (frame A in slot 0,
    /// frame B in slot 1, frame C back in slot 0 after A was unmapped).
    #[test]
    fn pipelined_frames_match_blocking_path() {
        let Some(mut pipelined) = new_renderer() else {
            return;
        };
        let Some(mut blocking) = new_renderer() else {
            return;
        };
        let timeline = solid_rect_timeline();
        let dims = SceneDimensions {
            width: 200,
            height: 160,
        };

        // Three in-flight frames exercise the slot rotation.
        let begin = |renderer: &mut OffscreenRenderer| {
            renderer
                .begin_frame_with_debug(&timeline, 0.0, dims, DebugRenderOptions::default())
                .expect("begin")
        };
        let pending_a = begin(&mut pipelined);
        let pending_b = begin(&mut pipelined);
        let frame_a = pipelined.wait_frame(pending_a).expect("wait a");
        let pending_c = begin(&mut pipelined);
        let frame_b = pipelined.wait_frame(pending_b).expect("wait b");
        let frame_c = pipelined.wait_frame(pending_c).expect("wait c");

        let reference = blocking.render_timeline(&timeline, 0.0, dims).expect("blocking");
        for (name, frame) in [("a", &frame_a), ("b", &frame_b), ("c", &frame_c)] {
            assert_eq!(frame.rgba.as_ref(), reference.rgba.as_ref(), "frame {name} diverged");
        }
    }
}

mod frame_gpu_tests {
    use super::common::solid_rect_timeline;
    use super::*;

    #[test]
    fn export_readback_stays_opaque_after_resize() {
        let Some(mut renderer) = new_renderer() else {
            return;
        };
        let timeline = solid_rect_timeline();
        for dimensions in [
            SceneDimensions {
                width: 160,
                height: 120,
            },
            SceneDimensions {
                width: 200,
                height: 144,
            },
        ] {
            let frame = render_frame(&mut renderer, &timeline, 0.0, dimensions);
            assert_eq!(px(&frame, 50, 50), [255, 255, 255, 255], "white rect center");
            let far_corner = (dimensions.width as usize - 1, dimensions.height as usize - 1);
            assert_eq!(px(&frame, far_corner.0, far_corner.1), [0, 0, 0, 255], "black backing");
        }
    }

    #[test]
    fn pipelined_readback_matches_blocking_export() {
        let Some(mut renderer) = new_renderer() else {
            return;
        };
        let timeline = solid_rect_timeline();
        let dimensions = SceneDimensions {
            width: 200,
            height: 160,
        };
        let pending_a = renderer
            .begin_frame_with_debug(&timeline, 0.0, dimensions, DebugRenderOptions::default())
            .expect("begin A");
        let pending_b = renderer
            .begin_frame_with_debug(&timeline, 0.0, dimensions, DebugRenderOptions::default())
            .expect("begin B");
        let frame_a = renderer.wait_frame(pending_a).expect("wait A");
        let frame_b = renderer.wait_frame(pending_b).expect("wait B");
        let blocking = render_frame(&mut renderer, &timeline, 0.0, dimensions);
        assert_eq!(frame_a.rgba.as_ref(), blocking.rgba.as_ref());
        assert_eq!(frame_b.rgba.as_ref(), blocking.rgba.as_ref());
    }

    #[test]
    fn records_and_renders_filter_draws() {
        let Some(mut renderer) = new_renderer() else {
            return;
        };
        let timeline = build_checked(
            r#"
config { canvas_size: (160, 120) }
#0s
fx: Filter {
  soft: Blur, radius: 6
  box: Rect, size: (80, 80), color: (1, 0, 0, 1)
}
"#,
        );
        let frame = render_frame(
            &mut renderer,
            &timeline,
            0.0,
            SceneDimensions {
                width: 160,
                height: 120,
            },
        );
        assert!(px(&frame, 80, 60)[0] > 0, "filtered center should contain ink");
    }
}

#[test]
fn offscreen_renderer_can_be_initialized() {
    // `new()` succeeds with an adapter and errors cleanly without one; either
    // way it must not panic.
    let _ = OffscreenRenderer::new();
}

#[test]
fn offscreen_renderer_with_zero_dimensions_fails_gracefully() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let result = renderer.render_timeline(
        &Timeline::new(),
        0.0,
        SceneDimensions {
            width: 0,
            height: 0,
        },
    );
    assert!(result.is_err(), "zero dimensions should error");
    assert!(result.unwrap_err().contains("greater than zero"), "should give clear error");
}

#[test]
fn filter_scope_renders_across_plain_frames_and_transition_sides() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let plain = common::solid_rect_timeline();
    let filtered = build_checked(
        r#"
config { canvas_size: (400, 300) }
#0s
fx: Filter {
  soft: Blur, radius: 6
  box: Rect, size: (100, 100), color: (1, 0, 0, 1)
}
"#,
    );

    let plain_frame = render_frame(&mut renderer, &plain, 0.0, FRAME);

    let filtered_frame = render_frame(&mut renderer, &filtered, 0.0, FRAME);

    let plain_after_filter = render_frame(&mut renderer, &plain, 0.0, FRAME);

    assert_eq!(plain_after_filter.rgba.as_ref(), plain_frame.rgba.as_ref());

    let to_filter = renderer
        .render_transition(
            &plain,
            0.0,
            &filtered,
            0.0,
            1.0,
            "fade".to_string(),
            animatix::easing::Easing::Linear,
            FRAME,
            DebugRenderOptions::default(),
        )
        .expect("plain to Filter transition");

    assert_eq!(to_filter.rgba.as_ref(), filtered_frame.rgba.as_ref());

    let from_filter = renderer
        .render_transition(
            &filtered,
            0.0,
            &plain,
            0.0,
            0.0,
            "fade".to_string(),
            animatix::easing::Easing::Linear,
            FRAME,
            DebugRenderOptions::default(),
        )
        .expect("Filter to plain transition");

    assert_eq!(from_filter.rgba.as_ref(), filtered_frame.rgba.as_ref());

    let resized = SceneDimensions {
        width: 320,
        height: 240,
    };
    let _ = render_frame(&mut renderer, &plain, 0.0, resized);

    let filtered_resized = render_frame(&mut renderer, &filtered, 0.0, resized);

    let resized_transition = renderer
        .render_transition(
            &plain,
            0.0,
            &filtered,
            0.0,
            1.0,
            "fade".to_string(),
            animatix::easing::Easing::Linear,
            resized,
            DebugRenderOptions::default(),
        )
        .expect("resized plain to Filter transition");

    assert_eq!(resized_transition.rgba.as_ref(), filtered_resized.rgba.as_ref());
}

/// Derived region of interest: a `Filter` with no authored `bounds` must
/// still keep its content — the region is derived from the content bounds
/// recorded during the sub-scene evaluation and padded by the chain's
/// support. (Regression guard for the derived-ROI crop: a bug here would
/// clip or blank the filtered content.)
#[test]
fn derived_effect_region_preserves_content() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build(
        r#"
config { canvas_size: (400, 300) }

#0s
fx: Filter {
  soft: Blur, radius: 4
  box: Rect, size: (120, 120), color: (1, 1, 1, 1), at: (0, 0)
}
"#,
    );
    let frame = render_frame(&mut renderer, &timeline, 0.0, FRAME);

    // The offscreen target composites over an opaque black backdrop, so
    // assertions run on luminance. Rect centre: white.
    let center = px(&frame, 200, 150);
    assert!(center[0] > 200, "rect centre must stay white: {center:?}");
    // On the rect edge column: blur mixes content with the backdrop
    // (premultiplied alpha softens twice), so expect mid luminance.
    let spill = px(&frame, 260, 150);
    assert!(
        spill[0] > 20 && spill[0] < 200,
        "expected blurred edge luminance, got {spill:?}"
    );
    // Well outside the content + support: untouched backdrop.
    let far = px(&frame, 60, 40);
    assert!(
        far[0] + far[1] + far[2] < 20,
        "content must not leak outside the derived region: {far:?}"
    );
}

/// Authored `bounds:` on a Filter scopes effect processing and composites
/// the result back at the region origin.
#[test]
fn authored_effect_bounds_region_renders_at_origin() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build(
        r#"
config { canvas_size: (400, 300) }

#0s
fx: Filter, bounds: (100, 60, 200, 180) {
  soft: Blur, radius: 4
  box: Rect, size: (120, 120), color: (1, 1, 1, 1), at: (0, 0)
}
"#,
    );
    let frame = render_frame(&mut renderer, &timeline, 0.0, FRAME);

    // The rect (140..260, 90..210) sits inside the authored region
    // (100..300, 60..240). The backdrop is opaque black: check luminance.
    let center = px(&frame, 200, 150);
    assert!(center[0] > 200, "rect centre must stay white: {center:?}");
    let far = px(&frame, 40, 30);
    assert!(
        far[0] + far[1] + far[2] < 20,
        "content must not leak outside the authored region: {far:?}"
    );
}

/// A Mask must clip its children to the mask's own rect AT THE MASK'S
/// POSITION. (Regression: the clip layer was pushed with the identity
/// transform, pinning the clip at the scene origin — children of any mask
/// not at the top-left corner were clipped away entirely, so Mask +
/// Image rendered nothing.)
#[test]
fn mask_clips_children_at_mask_position() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build(
        r#"
config { canvas_size: (400, 300) }

#0s
m: Mask, size: (200, 150), at: (300, 150) {
  big: Rect, size: (400, 300), color: (1, 0, 0, 1)
}
"#,
    );
    let frame = render_frame(&mut renderer, &timeline, 0.5, FRAME);

    // Inside the mask rect (mask spans 200..400 x 75..225): the oversized
    // child rect shows through, clipped to red.
    assert!(is_red(&frame, 300, 150), "mask interior should show the red child");
    // Outside the mask rect: background, NOT the oversized child.
    assert!(
        !is_red(&frame, 60, 150),
        "child must be clipped to the mask rect, found red outside at {:?}",
        px(&frame, 60, 150)
    );
}

/// A `clip_shape` child defines the clip geometry (ellipse here) and is
/// not rendered itself: an oversized red child shows only inside the
/// ellipse, and the mask-rect corners outside the ellipse stay background.
#[test]
fn mask_clip_shape_ellipse_defines_clip_region() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build(
        r#"
config { canvas_size: (400, 300) }

m: Mask, size: (200, 150), at: (300, 150) {
  clip_shape: Ellipse, size: (100, 100)
  big: Rect, size: (400, 300), color: (1, 0, 0, 1)
}

#0s
fade_in(target: m, duration: 1ms)
"#,
    );
    let frame = render_frame(&mut renderer, &timeline, 0.5, FRAME);

    // Mask center: inside the ellipse → red child visible.
    assert!(is_red(&frame, 300, 150), "ellipse center should show the red child");
    // Mask-rect corner (inside the mask size, outside the ellipse):
    // clipped away → background, and the clip_shape itself must NOT paint.
    assert!(!is_red(&frame, 215, 85), "outside the ellipse must stay background");
    // Far outside the mask entirely.
    assert!(!is_red(&frame, 60, 150), "far outside the mask must stay background");
}

/// A non-Rect/Ellipse `clip_shape` (Polygon here) must define the actual
/// clip geometry. Before the `Primitive::clip_path` capability this
/// silently fell back to a rectangular clip, so a diamond mask rendered as
/// a rectangle. The clip child must also not paint itself.
#[test]
fn mask_clip_shape_polygon_defines_clip_region() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build(
        r#"
config { canvas_size: (400, 300) }

m: Mask, size: (100, 75), at: (200, 150) {
  clip_shape: Polygon, points: {(0, -50), (50, 0), (0, 50), (-50, 0)}, color: theme.color.ok
  big: Rect, size: (400, 300), color: (1, 0, 0, 1)
}

#0s
fade_in(target: m, duration: 1ms)
"#,
    );
    let frame = render_frame(&mut renderer, &timeline, 0.5, FRAME);

    // Diamond center → red child visible.
    assert!(is_red(&frame, 200, 150), "diamond center should show the red child");
    // Inside the mask box but outside the diamond (|dx| + |dy| > 50):
    // clipped away — a rectangular fallback would show red here.
    assert!(!is_red(&frame, 235, 178), "outside the diamond must stay background");
    assert!(!is_red(&frame, 60, 150), "far outside the mask must stay background");
}

/// A `clip_shape` whose primitive has no clip geometry warns instead of
/// silently clipping with a rectangle.
#[test]
fn mask_clip_shape_without_geometry_warns() {
    assert_clip_geometry_warning(
        r#"
config { canvas_size: (400, 300) }

m: Mask, size: (100, 75), at: (200, 150) {
  clip_shape: Group
  big: Rect, size: (400, 300), color: (1, 0, 0, 1)
}

#0s
fade_in(target: m, duration: 1ms)
"#,
        "for a container clip_shape",
    );
}

/// Plot geometry is not a clip provider (it is time-varying and
/// `stroke_progress`-trimmed), so a plot `clip_shape` warns and falls back
/// to a rectangular clip instead of clipping to a moving partial curve.
#[test]
fn mask_clip_shape_plot_falls_back_with_warning() {
    assert_clip_geometry_warning(
        r#"
config { canvas_size: (400, 300) }

m: Mask, size: (100, 75), at: (200, 150) {
  clip_shape: PlotCurve, kind: "cartesian", func: (x) => x
  big: Rect, size: (400, 300), color: (1, 0, 0, 1)
}

#0s
fade_in(target: m, duration: 1ms)
"#,
        "for a plot clip_shape",
    );
}

#[test]
fn hosted_bar_chart_paints_bars_across_the_full_graph_axis() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };

    // Regression: hosted plots used to occupy only the central half of the
    // Graph axis (the `{graph}_size` env key was seeded half but consumed
    // as full). Bars must visibly paint from the left third to the right
    // third of the axis box, not cluster in the middle. (The geometry-level
    // assertion `hosted_bar_chart_spans_graph_axis` only checks the env/
    // paths; this one checks the rasterized frame.)
    let timeline = build(
        r#"
config { canvas_size: (800, 400) }

#0s
g: Graph, size: (600, 300), at: (400, 200), x_domain: (0, 4), y_domain: (0, 100) {
  bars: BarChart,
    data: {("A", 80), ("B", 60), ("C", 85), ("D", 90)},
    bar_colors: {(1, 0.5, 0.2, 1), (1, 0.5, 0.2, 1), (1, 0.5, 0.2, 1), (1, 0.5, 0.2, 1)}
}
"#,
    );
    let frame = render_frame(
        &mut renderer,
        &timeline,
        0.5,
        SceneDimensions {
            width: 800,
            height: 400,
        },
    );

    // Scan a horizontal strip through the upper-middle of the bars. The
    // Graph spans ~x 100..700; with values 60-90 of a 0..100 domain every
    // bar paints at screen y=330 here. Ancestral "central half" behavior
    // would leave bars within ~250..550 only (see also the vertical-overhang
    // note in probe 008 — a separate hosted-BarChart baseline issue).
    let is_bar = |c: [u8; 4]| c[0] > 150 && c[1] < 180 && c[2] < 130;
    let (mut min_x, mut max_x) = (usize::MAX, 0usize);
    for x in 110..690usize {
        if is_bar(px(&frame, x, 330)) {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
        }
    }
    assert!(
        min_x < 280 && max_x > 520,
        "bars should span the full axis (left third to right third), got min_x={min_x} max_x={max_x}"
    );
}

#[test]
fn offscreen_renderer_ensure_targets_is_idempotent() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dimensions = SceneDimensions {
        width: 200,
        height: 200,
    };

    // First render may fail on some GPU configs; we just verify no panic
    let timeline = Timeline::new();
    let first = renderer.render_timeline(&timeline, 0.0, dimensions);
    let second = renderer.render_timeline(&timeline, 1.0, dimensions);
    // Both should either succeed or fail consistently
    if first.is_ok() {
        assert!(second.is_ok(), "second render should also succeed");
    }
}

/// Regression: a scope whose chain runs under a
/// *derived* region used to composite stale ping-pong texels from the
/// previous scope into the frame (an opaque garbage rectangle around the
/// moving content, found with a `MotionBlur` card flying over a backdrop).
/// The backdrop must survive intact inside another scope's region.
#[test]
fn region_composite_does_not_leak_stale_pixels() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (640, 360) }

sheet: Rect, size: (640, 360), color: (1, 1, 1, 1), anchor: scene.center
control: Rect, at: (40, 40), size: (32, 32), color: (0, 0, 1, 1)

card: Filter, anchor: scene.center, offset: (-150, 0) {
  swipe: MotionBlur, length: 20, angle: 0
  plate: Rect, size: (140, 90), color: (1, 0.2, 0.2, 1)
}

#0s
fade_in(target: sheet, duration: 100ms)
fade_in(target: control, duration: 100ms)
fade_in(target: card, duration: 100ms)

#0.5s
card.offset = (0, 0) [1s, ease: linear]
card.swipe.length = 20 [0.5s, ease: linear]

#2s
card.swipe.enabled = false
"#,
    );

    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    // Deliberately keep the first readback alive while reusing the renderer.
    let first = render_frame(&mut renderer, &timeline, 0.25, dims);

    // Mid-flight: the card centre is at (245, 180) (offset halfway from
    // -150 to 0) and its derived region spans (155, 115)-(335, 245).
    let frame = render_frame(
        &mut renderer,
        &timeline,
        1.0,
        SceneDimensions {
            width: 640,
            height: 360,
        },
    );

    // Inside the card's region but outside the card and its smear: the
    // white backdrop must survive the region composite untouched. The
    // leak pasted opaque garbage here.
    let backdrop = px(&frame, 165, 125);
    assert!(
        backdrop[0] > 200,
        "backdrop inside another scope's region must not be overwritten: {backdrop:?}"
    );

    // The card plate itself stays red at its mid-flight position.
    let plate = px(&frame, 245, 180);
    assert!(
        plate[0] > 200 && plate[1] < 120,
        "moving plate must render red at its mid-flight position: {plate:?}"
    );

    // Each ROI is a separate contract, not a whole-frame average: a large
    // white backdrop must not hide a small stale patch or damaged control.
    // Stay several pixels from AA edges; the 3/255 tolerance is for UNORM
    // rounding, not permission to blur or recolor unfiltered content.
    let uniform_roi = |frame: &RenderedFrame,
                       bounds: (usize, usize, usize, usize),
                       expected: [u8; 4],
                       label: &str|
     -> Result<(), String> {
        for y in bounds.1..bounds.3 {
            for x in bounds.0..bounds.2 {
                let got = px(frame, x, y);
                if got.iter().zip(expected).any(|(&a, b)| a.abs_diff(b) > 3) {
                    return Err(format!("{label} at ({x}, {y}): {got:?}, expected {expected:?}"));
                }
            }
        }
        Ok(())
    };
    let control = |f: &RenderedFrame| {
        uniform_roi(f, (28, 28, 52, 52), [0, 0, 255, 255], "unfiltered control")
    };
    let cleared =
        |f: &RenderedFrame| uniform_roi(f, (150, 160, 190, 200), [255; 4], "old position clears");
    let late = render_frame(&mut renderer, &timeline, 1.75, dims);
    for f in [&first, &frame, &late] {
        control(f).unwrap();
        uniform_roi(f, (22, 22, 24, 56), [255; 4], "control outer edge").unwrap();
        uniform_roi(f, (155, 120, 175, 130), [255; 4], "scope guard").unwrap();
    }
    assert!(is_red(&first, 170, 180), "first position must contain the card");
    assert!(is_red(&late, 320, 180), "new position must contain the card");
    cleared(&late).unwrap();

    // Disabled chain returns to direct rendering on the same instance. A
    // fresh renderer supplies an independent state reference, not the only
    // correctness oracle (both could otherwise make the same rendering bug).
    let plain = render_frame(&mut renderer, &timeline, 2.25, dims);
    let Some(mut fresh) = new_renderer() else {
        return;
    };
    let reference = render_frame(&mut fresh, &timeline, 2.25, dims);
    control(&plain).unwrap();
    cleared(&plain).unwrap();
    assert!(is_red(&plain, 320, 180), "disabled effect must retain the card");
    uniform_roi(&plain, (394, 160, 402, 200), [255; 4], "disabled smear clears").unwrap();
    assert!(
        plain.rgba.iter().zip(reference.rgba.iter()).all(|(&a, &b)| a.abs_diff(b) <= 1),
        "filtered -> disabled must match fresh disabled rendering"
    );
    assert!(timeline.runtime_diagnostics().is_empty());

    // Targeted faults use genuine GPU pixels and cost no further GPU frames.
    // Reinsert an old-frame patch: the *old-position* contract must reject it.
    let mut stale = late.clone();
    let bytes = std::sync::Arc::make_mut(&mut stale.rgba);
    for y in 160..200 {
        let row = (y * 640 + 150) * 4;
        bytes[row..row + 40 * 4].copy_from_slice(&first.rgba[row..row + 40 * 4]);
    }
    assert!(cleared(&stale).unwrap_err().starts_with("old position clears"));
    // Pollute only the unfiltered control, leaving every other ROI intact.
    let mut leaked = late.clone();
    let bytes = std::sync::Arc::make_mut(&mut leaked.rgba);
    let index = (32 * 640 + 32) * 4;
    bytes[index..index + 4].copy_from_slice(&px(&first, 170, 180));
    assert!(control(&leaked).unwrap_err().starts_with("unfiltered control"));
}

#[test]
fn isolated_group_opacity_composites_the_overlap_once() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (400, 300) }
#0s
scene.background_color = black
normal: Group, at: (180, 60), opacity: 0.5 {
  normal_left: Rect, at: (-40, 0), size: (140, 60), color: white
  normal_right: Rect, at: (40, 0), size: (140, 60), color: white
}
isolated: Group, at: (180, 145), size: (1, 1), opacity: 0.5, isolate_opacity: true {
  isolated_left: Rect, at: (-40, 0), size: (140, 60), color: white
  isolated_right: Rect, at: (40, 0), size: (140, 60), color: white
}
outer: Group, at: (180, 235), opacity: 0.5, isolate_opacity: true {
  inner: Group, opacity: 0.5, isolate_opacity: true {
    inner_left: Rect, at: (-40, 0), size: (140, 60), color: white
    inner_right: Rect, at: (40, 0), size: (140, 60), color: white
  }
}
"#,
    );
    let frame = renderer
        .render_canvas(&timeline, 0.0, FRAME, DebugRenderOptions::default())
        .expect("offscreen canvas output");
    for (x, y, expected) in [
        (100, 60, 128),
        (180, 60, 192),
        (100, 145, 128),
        (180, 145, 128),
        (100, 235, 64),
        (180, 235, 64),
    ] {
        let actual = px(&frame, x, y);
        assert!(
            actual[..3].iter().all(|&channel| channel.abs_diff(expected) <= 1),
            "pixel ({x}, {y}): got {actual:?}, expected {expected} in each RGB channel"
        );
    }
}

#[test]
fn oblique_minified_textured_mesh_uses_mipmaps_to_suppress_aliasing() {
    use animatix::timeline::{BuildOptions, SpatialDepthMode, assets::AssetCache};
    use std::io::Cursor;
    use std::sync::Arc;

    let Some(mut renderer) = new_renderer() else {
        return;
    };

    // Synthesize a 256x256 1-texel high-frequency black/white checkerboard PNG.
    // Without mipmaps, minifying this onto an oblique 3D quad produces severe
    // 0/255 moire aliasing; with trilinear + anisotropic mipmaps, interior
    // pixels converge smoothly to ~128 mid-gray.
    let mut img = image::RgbaImage::new(256, 256);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let v = if (x + y) % 2 == 0 { 0u8 } else { 255u8 };
        *pixel = image::Rgba([v, v, v, 255]);
    }
    let mut png_bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .expect("encode checkerboard png");

    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "dual-filter.glb",
            include_bytes!("../../tests/fixtures/dual-filter.glb"),
        )
        .unwrap();
    assets.insert_image_bytes("checker256.png", &png_bytes).unwrap();

    let report = Timeline::build_with_options(
        &common::parse(
            r#"
config { canvas_size:(320,200) }
#0s
scene.background_color = hex_color("000080")
stage: Space3D, at:(160,100), view:ortho(azimuth_deg:28,pitch_deg:58) {
    sample: Mesh3D, source:"dual-filter.glb", texture:"checker256.png", unit_scale:36, shade:"flat"
}
"#,
        ),
        &Default::default(),
        BuildOptions::default().with_asset_cache(Arc::new(assets)),
    );
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);

    let dims = SceneDimensions {
        width: 320,
        height: 200,
    };
    let frame = renderer
        .render_canvas(
            &report.output,
            0.0,
            dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Gpu,
                ..Default::default()
            },
        )
        .expect("render oblique checkerboard mesh");

    // Collect interior mesh pixels (excluding dark-blue background [0, 0, 128]
    // and antialiased silhouette edges where blue diverges from red/green).
    let mut interior_luma = Vec::new();
    for y in 40..160 {
        for x in 40..280 {
            let [r, g, b, a] = px(&frame, x, y);
            if a == 255 && r.abs_diff(g) <= 2 && r.abs_diff(b) <= 2 {
                interior_luma.push(r);
            }
        }
    }
    assert!(
        interior_luma.len() >= 100,
        "expected >= 100 interior mesh pixels, got {}",
        interior_luma.len()
    );
    let mean =
        interior_luma.iter().map(|&v| f64::from(v)).sum::<f64>() / interior_luma.len() as f64;
    let max_dev = interior_luma
        .iter()
        .map(|&v| (f64::from(v) - mean).abs())
        .fold(0.0f64, f64::max);
    assert!(
        (110.0..=146.0).contains(&mean),
        "expected mipmapped checkerboard mean near 128, got {mean:.2} (n={})",
        interior_luma.len()
    );
    assert!(
        max_dev < 20.0,
        "expected smooth mipmapped interior without moire speckles, got max_dev={max_dev:.2} around mean={mean:.2}"
    );
}
