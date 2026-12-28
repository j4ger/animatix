use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use animatix::scene::{
    CompositePlacement, Draw, FaceArtwork, SampledDraw, Scene, SpatialLayer, SpatialPatch,
    SpatialShape,
};
use animatix::timeline::effects::{
    EffectChain, EffectId, EffectInstance, EffectParamValue, EffectParams, EffectRegion,
    PendingBackdrop,
};
use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use kurbo::{Affine, Rect};
use peniko::{Color, Fill};

use super::canvas::CanvasMapping;
use super::frame_dedup::FrameFingerprint;
use super::{
    DEFAULT_READBACK_RING_SLOTS, MAX_READBACK_RING_SLOTS, MIN_READBACK_RING_SLOTS,
    OffscreenRenderer,
};

fn build_timeline(source: &str) -> Timeline {
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.expect("AST"), &HashMap::new());
    assert!(report.diagnostics.is_empty(), "build diagnostics: {:?}", report.diagnostics);
    report.output
}

fn mapping(w: u32, h: u32) -> CanvasMapping {
    let dims = SceneDimensions {
        width: w,
        height: h,
    };
    CanvasMapping::new(dims, dims)
}

fn rect_scene(x: f64, color: Color) -> Scene {
    let mut scene = Scene::new();
    scene.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        color,
        None,
        Rect::new(x, 10.0, x + 40.0, 50.0),
    );
    scene
}

fn sample_effect_chain(time_ms: f32) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new("Blur"),
            enabled: true,
            params: EffectParams {
                values: vec![EffectParamValue::F32(4.0)],
            },
        }],
        time_ms,
        point_centers: Vec::new(),
    }
}

fn dynamic_texture_scene() -> Scene {
    let mut scene = Scene::new();
    scene.draw_texture(7, Rect::new(0.0, 0.0, 32.0, 32.0), 1.0, Affine::IDENTITY);
    scene
}

// ── Fingerprint unit tests (driver-free) ────────────────────────────────────

#[test]
fn fingerprint_is_deterministic_and_sensitive_to_scene_and_mapping() {
    let map_a = mapping(160, 120);
    let map_b = mapping(320, 240);
    let scene_a = rect_scene(10.0, Color::from_rgba8(255, 0, 0, 255));
    let scene_b = rect_scene(11.0, Color::from_rgba8(255, 0, 0, 255));
    let scene_c = rect_scene(10.0, Color::from_rgba8(0, 255, 0, 255));

    let fp1 = FrameFingerprint::compute(map_a, &scene_a).expect("eligible");
    let fp2 = FrameFingerprint::compute(map_a, &scene_a).expect("eligible");
    assert_eq!(fp1, fp2, "identical mapping and scene must hash identically");

    assert_ne!(
        fp1,
        FrameFingerprint::compute(map_b, &scene_a).expect("eligible"),
        "mapping change must alter fingerprint"
    );
    assert_ne!(
        fp1,
        FrameFingerprint::compute(map_a, &scene_b).expect("eligible"),
        "geometry change must alter fingerprint"
    );
    assert_ne!(
        fp1,
        FrameFingerprint::compute(map_a, &scene_c).expect("eligible"),
        "color change must alter fingerprint"
    );

    // Canonical -0.0 == +0.0 handling.
    let pos_zero = rect_scene(0.0, Color::WHITE);
    let neg_zero = rect_scene(-0.0, Color::WHITE);
    assert_eq!(
        FrameFingerprint::compute(map_a, &pos_zero),
        FrameFingerprint::compute(map_a, &neg_zero),
        "-0.0 and +0.0 must canonicalize to the same fingerprint"
    );

    // NaN floats are conservatively marked ineligible.
    let nan_scene = rect_scene(f64::NAN, Color::WHITE);
    assert_eq!(
        FrameFingerprint::compute(map_a, &nan_scene),
        None,
        "NaN coordinates must be rejected as ineligible"
    );
}

#[test]
fn fingerprint_rejects_dynamic_textures_including_nested_and_tracks_static_revisions() {
    let map = mapping(128, 128);

    // Top-level dynamic texture.
    assert_eq!(
        FrameFingerprint::compute(map, &dynamic_texture_scene()),
        None,
        "top-level dynamic texture must be ineligible"
    );

    // Static texture with revision is eligible and sensitive to revision changes.
    let mut rev1 = Scene::new();
    rev1.draw_static_texture(7, Rect::new(0.0, 0.0, 32.0, 32.0), 1.0, Affine::IDENTITY, 1);
    let mut rev2 = Scene::new();
    rev2.draw_static_texture(7, Rect::new(0.0, 0.0, 32.0, 32.0), 1.0, Affine::IDENTITY, 2);
    let fp_rev1 = FrameFingerprint::compute(map, &rev1).expect("static revision 1");
    let fp_rev2 = FrameFingerprint::compute(map, &rev2).expect("static revision 2");
    assert_ne!(fp_rev1, fp_rev2, "static texture revision change must alter fingerprint");

    // Nested inside Draw::Filter.
    let mut nested_filter = Scene::new();
    nested_filter.push_filter(
        dynamic_texture_scene(),
        None,
        sample_effect_chain(0.0),
        1.0,
        CompositePlacement::Inline,
    );
    assert_eq!(
        FrameFingerprint::compute(map, &nested_filter),
        None,
        "dynamic texture inside Filter must be ineligible"
    );

    // Nested inside Draw::Backdrop.
    let mut nested_backdrop = Scene::new();
    let region = EffectRegion {
        origin: [0.0, 0.0],
        size: SceneDimensions {
            width: 64,
            height: 64,
        },
    };
    nested_backdrop.push_backdrop(
        PendingBackdrop {
            region,
            clip: region,
            chain: sample_effect_chain(0.0),
            corner_radius: 4.0,
            alpha: 1.0,
            masks: Vec::new(),
        },
        dynamic_texture_scene(),
    );
    assert_eq!(
        FrameFingerprint::compute(map, &nested_backdrop),
        None,
        "dynamic texture inside Backdrop must be ineligible"
    );

    // Nested inside Draw::Sampled.
    let nested_sampled = Draw::Sampled(Box::new(SampledDraw {
        scene: dynamic_texture_scene(),
        alternative: None,
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        extent: [64, 64],
        transform: Affine::IDENTITY,
    }));
    assert_eq!(
        FrameFingerprint::compute_for_draw(map, &nested_sampled),
        None,
        "dynamic texture inside Sampled must be ineligible"
    );

    // Nested inside Draw::Spatial FaceArtwork.
    let nested_spatial = Draw::Spatial {
        layer: Arc::new(SpatialLayer {
            bounds: Rect::new(0.0, 0.0, 64.0, 64.0),
            size: [64, 64],
            quality: 1.0,
            inverse_distance: 0.0,
            patches: vec![SpatialPatch {
                corners: [[0.0; 3]; 4],
                color: [1.0; 4],
                shape: SpatialShape::Face,
                section_planes: Vec::new(),
                clip_positions: [[0.0; 3]; 4],
                artwork: Some(FaceArtwork {
                    scene: dynamic_texture_scene(),
                    bounds: Rect::new(0.0, 0.0, 32.0, 32.0),
                    size: [32, 32],
                }),
                translucent: None,
                face_shadow: None,
            }],
            shadows: None,
            lighting: animatix::scene::SpatialLightingPreset::Default,
            point_lights: Default::default(),
            fog: Default::default(),
            dof: Default::default(),
            npr: Default::default(),
        }),
        transform: Affine::IDENTITY,
    };
    assert_eq!(
        FrameFingerprint::compute_for_draw(map, &nested_spatial),
        None,
        "dynamic texture inside Spatial face artwork must be ineligible"
    );
}

fn grain_effect_chain(time_ms: f32, amount: f32, animated: bool) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new("Grain"),
            enabled: true,
            params: EffectParams {
                values: vec![
                    EffectParamValue::F32(amount),
                    EffectParamValue::F32(0.0),
                    EffectParamValue::Bool(false),
                    EffectParamValue::Bool(animated),
                    EffectParamValue::F32(1.0),
                ],
            },
        }],
        time_ms,
        point_centers: Vec::new(),
    }
}

#[test]
fn fingerprint_is_sensitive_to_effect_chain_time_ms() {
    let map = mapping(128, 128);
    let child = rect_scene(5.0, Color::WHITE);

    let filter_scene = |chain: EffectChain| {
        let mut s = Scene::new();
        s.push_filter(child.clone(), None, chain, 1.0, CompositePlacement::Inline);
        s
    };

    // Static Blur ignores time_ms.
    let fp_blur_0 =
        FrameFingerprint::compute(map, &filter_scene(sample_effect_chain(0.0))).expect("eligible");
    let fp_blur_1 = FrameFingerprint::compute(map, &filter_scene(sample_effect_chain(1000.0)))
        .expect("eligible");
    assert_eq!(fp_blur_0, fp_blur_1, "static Blur must ignore EffectChain.time_ms");

    // Static Grain (animated: false) ignores time_ms.
    let fp_static_grain_0 =
        FrameFingerprint::compute(map, &filter_scene(grain_effect_chain(0.0, 0.2, false)))
            .expect("eligible");
    let fp_static_grain_1 =
        FrameFingerprint::compute(map, &filter_scene(grain_effect_chain(1000.0, 0.2, false)))
            .expect("eligible");
    assert_eq!(
        fp_static_grain_0, fp_static_grain_1,
        "static Grain (animated: false) must ignore EffectChain.time_ms"
    );

    // Animated Grain matches within the same 60fps bucket and differs across frames.
    let fp_grain_f0_a =
        FrameFingerprint::compute(map, &filter_scene(grain_effect_chain(0.0, 0.2, true)))
            .expect("eligible");
    let fp_grain_f0_b =
        FrameFingerprint::compute(map, &filter_scene(grain_effect_chain(10.0, 0.2, true)))
            .expect("eligible");
    let fp_grain_f1 =
        FrameFingerprint::compute(map, &filter_scene(grain_effect_chain(16.667, 0.2, true)))
            .expect("eligible");
    assert_eq!(
        fp_grain_f0_a, fp_grain_f0_b,
        "animated Grain within the same 60fps frame bucket must match"
    );
    assert_ne!(
        fp_grain_f0_a, fp_grain_f1,
        "animated Grain across different 60fps frame buckets must differ"
    );
}

// ── Ring capacity, cycling & noop defaults ──────────────────────────────────

#[test]
fn noop_renderer_defaults_and_ring_slot_clamping() {
    let mut renderer = OffscreenRenderer::new_noop(64, 64).expect("noop renderer");
    assert_eq!(renderer.readback_ring_slots(), DEFAULT_READBACK_RING_SLOTS);
    assert!(!renderer.static_frame_dedup_enabled());
    assert_eq!(renderer.readback_ring_in_flight(), 0);

    renderer.set_readback_ring_slots(0);
    assert_eq!(renderer.readback_ring_slots(), MIN_READBACK_RING_SLOTS);
    renderer.set_readback_ring_slots(99);
    assert_eq!(renderer.readback_ring_slots(), MAX_READBACK_RING_SLOTS);
    renderer.set_readback_ring_slots(3);
    assert_eq!(renderer.readback_ring_slots(), 3);
}

// ── GPU integration tests (gracefully skipped without GPU adapter) ──────────

fn animated_and_hold_timeline() -> Timeline {
    build_timeline(
        r#"
config { canvas_size: (160, 120) }
#0s
box: Rect, size: (40, 40), at: (40, 60), color: (0.9, 0.2, 0.2, 1)
#0.5s
box.at = (120, 60) [0.5s]
box.color = (0.2, 0.6, 0.95, 1) [0.5s]
"#,
    )
}

#[test]
fn three_slot_ring_cycles_fifo_and_enforces_capacity() {
    let Ok(mut renderer) = OffscreenRenderer::new() else {
        return;
    };
    assert_eq!(renderer.readback_ring_slots(), 3);
    assert!(!renderer.static_frame_dedup_enabled());

    let timeline = animated_and_hold_timeline();
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let opts = DebugRenderOptions::default();

    let p0 = renderer.begin_frame_with_debug(&timeline, 0.0, dims, opts).expect("slot 0");
    let p1 = renderer.begin_frame_with_debug(&timeline, 0.6, dims, opts).expect("slot 1");
    let p2 = renderer.begin_frame_with_debug(&timeline, 0.9, dims, opts).expect("slot 2");

    assert_eq!(p0.gpu_slot_index(), Some(0));
    assert_eq!(p1.gpu_slot_index(), Some(1));
    assert_eq!(p2.gpu_slot_index(), Some(2));
    assert_eq!(renderer.readback_ring_in_flight(), 3);

    // 4th concurrent GPU frame must fail cleanly while all 3 slots are occupied.
    let overflow = renderer.begin_frame_with_debug(&timeline, 1.0, dims, opts);
    assert!(overflow.is_err(), "exceeding ring capacity should return an error");
    assert_eq!(renderer.readback_ring_in_flight(), 3);

    // Completing slot 0 frees slot 0 for reuse.
    let _f0 = renderer.wait_frame(p0).expect("wait 0");
    assert_eq!(renderer.readback_ring_in_flight(), 2);

    let p3 = renderer
        .begin_frame_with_debug(&timeline, 1.0, dims, opts)
        .expect("slot 0 reused");
    assert_eq!(p3.gpu_slot_index(), Some(0));
    assert_eq!(renderer.readback_ring_in_flight(), 3);

    let _f1 = renderer.wait_frame(p1).expect("wait 1");
    let _f2 = renderer.wait_frame(p2).expect("wait 2");
    let _f3 = renderer.wait_frame(p3).expect("wait 3");
    assert_eq!(renderer.readback_ring_in_flight(), 0);
}

#[test]
fn three_slot_async_ring_matches_one_slot_sync_pixel_exact() {
    let Ok(mut async_renderer) = OffscreenRenderer::new() else {
        return;
    };
    let Ok(mut sync_renderer) = OffscreenRenderer::new() else {
        return;
    };
    async_renderer.set_readback_ring_slots(3);
    sync_renderer.set_readback_ring_slots(1);

    let timeline = animated_and_hold_timeline();
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let opts = DebugRenderOptions::default();
    let times: Vec<f64> = (0..9).map(|i| f64::from(i) * 0.15).collect();

    let mut in_flight = VecDeque::new();
    let mut async_frames = Vec::with_capacity(times.len());
    for &t in &times {
        in_flight.push_back(
            async_renderer
                .begin_frame_with_debug(&timeline, t, dims, opts)
                .expect("async begin"),
        );
        if in_flight.len() == async_renderer.readback_ring_slots() {
            let pending = in_flight.pop_front().expect("queued");
            async_frames.push(async_renderer.wait_frame(pending).expect("async wait"));
        }
    }
    while let Some(pending) = in_flight.pop_front() {
        async_frames.push(async_renderer.wait_frame(pending).expect("async drain"));
    }

    for (idx, (&t, async_frame)) in times.iter().zip(&async_frames).enumerate() {
        let sync_frame = sync_renderer
            .render_timeline_with_debug(&timeline, t, dims, opts)
            .expect("sync render");
        assert_eq!(
            async_frame.rgba.as_ref(),
            sync_frame.rgba.as_ref(),
            "frame {idx} at t={t:.2}s diverged between 3-slot async and 1-slot sync"
        );
    }
}

#[test]
fn dropping_pending_frames_unmaps_and_releases_ring_slots_cleanly() {
    let Ok(mut renderer) = OffscreenRenderer::new() else {
        return;
    };
    let timeline = animated_and_hold_timeline();
    let dims = SceneDimensions {
        width: 128,
        height: 96,
    };
    let opts = DebugRenderOptions::default();

    {
        let p0 = renderer.begin_frame_with_debug(&timeline, 0.0, dims, opts).expect("p0");
        let p1 = renderer.begin_frame_with_debug(&timeline, 0.7, dims, opts).expect("p1");
        let p2 = renderer.begin_frame_with_debug(&timeline, 1.0, dims, opts).expect("p2");
        assert_eq!(renderer.readback_ring_in_flight(), 3);
        drop(p0);
        drop(p1);
        drop(p2);
    }

    assert_eq!(renderer.readback_ring_in_flight(), 0);
    renderer.drain_readback_ring();

    // Renderer must remain fully usable after abandoning all slots.
    let recovered = renderer
        .render_timeline_with_debug(&timeline, 1.0, dims, opts)
        .expect("render after drop");
    let Ok(mut reference) = OffscreenRenderer::new() else {
        return;
    };
    let expected = reference
        .render_timeline_with_debug(&timeline, 1.0, dims, opts)
        .expect("reference render");
    assert_eq!(recovered.rgba.as_ref(), expected.rgba.as_ref());
}

#[test]
fn static_frame_dedup_skips_gpu_on_holds_with_pixel_exact_parity() {
    let Ok(mut dedup_renderer) = OffscreenRenderer::new_strict() else {
        return;
    };
    let Ok(mut ref_renderer) = OffscreenRenderer::new() else {
        return;
    };
    assert!(
        dedup_renderer.static_frame_dedup_enabled(),
        "new_strict() must enable static-frame dedup by default"
    );
    assert!(
        !ref_renderer.static_frame_dedup_enabled(),
        "new() must keep static-frame dedup disabled by default"
    );

    let timeline = animated_and_hold_timeline();
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let opts = DebugRenderOptions::default();

    // Queue 4 consecutive hold frames (0.0s, 0.1s, 0.2s, 0.3s) in a pipeline
    // before waiting: only the first should consume a GPU ring slot.
    let p0 = dedup_renderer.begin_frame_with_debug(&timeline, 0.0, dims, opts).expect("p0");
    let p1 = dedup_renderer.begin_frame_with_debug(&timeline, 0.1, dims, opts).expect("p1");
    let p2 = dedup_renderer.begin_frame_with_debug(&timeline, 0.2, dims, opts).expect("p2");
    let p3 = dedup_renderer.begin_frame_with_debug(&timeline, 0.3, dims, opts).expect("p3");

    assert!(!p0.is_reused(), "first frame must render on GPU");
    assert!(p1.is_reused(), "second hold frame must short-circuit");
    assert!(p2.is_reused(), "third hold frame must short-circuit");
    assert!(p3.is_reused(), "fourth hold frame must short-circuit");
    assert_eq!(dedup_renderer.readback_ring_in_flight(), 1);
    assert_eq!(dedup_renderer.static_frame_dedup_hits(), 3);

    let f0 = dedup_renderer.wait_frame(p0).expect("wait 0");
    let f1 = dedup_renderer.wait_frame(p1).expect("wait 1");
    let f2 = dedup_renderer.wait_frame(p2).expect("wait 2");
    let f3 = dedup_renderer.wait_frame(p3).expect("wait 3");

    assert!(Arc::ptr_eq(&f0.rgba, &f1.rgba), "dedup hit must resolve via Arc::clone");
    assert!(Arc::ptr_eq(&f0.rgba, &f2.rgba));
    assert!(Arc::ptr_eq(&f0.rgba, &f3.rgba));

    // Moving frame at t=0.8s must miss dedup and render freshly.
    let p_move = dedup_renderer.begin_frame_with_debug(&timeline, 0.8, dims, opts).expect("move");
    assert!(!p_move.is_reused(), "moving frame must not dedup");
    let f_move = dedup_renderer.wait_frame(p_move).expect("wait move");

    let ref_hold = ref_renderer
        .render_timeline_with_debug(&timeline, 0.2, dims, opts)
        .expect("ref hold");
    let ref_move = ref_renderer
        .render_timeline_with_debug(&timeline, 0.8, dims, opts)
        .expect("ref move");
    assert_eq!(f2.rgba.as_ref(), ref_hold.rgba.as_ref());
    assert_eq!(f_move.rgba.as_ref(), ref_move.rgba.as_ref());
}

#[cfg(feature = "raster-encode")]
#[test]
fn pipelined_frame_sequence_export_matches_single_slot_sync_parity() {
    use crate::frame_sequence::{
        EndpointPolicy, FpsRate, FrameFormat, FrameNamingPattern, FrameSequenceConfig,
        OverwritePolicy, pipelined::export_timeline_with_renderer,
    };

    let Ok(mut pipelined_renderer) = OffscreenRenderer::new_strict() else {
        return;
    };
    let Ok(mut sync_renderer) = OffscreenRenderer::new() else {
        return;
    };
    pipelined_renderer.set_readback_ring_slots(3);
    sync_renderer.set_readback_ring_slots(1);
    sync_renderer.set_static_frame_dedup(false);

    let timeline = animated_and_hold_timeline();
    let dir_pipelined = tempfile::tempdir().expect("pipelined dir");
    let dir_sync = tempfile::tempdir().expect("sync dir");

    let make_cfg = |dir: &std::path::Path| FrameSequenceConfig {
        output_dir: dir.to_path_buf(),
        width: 160,
        height: 120,
        format: FrameFormat::Png,
        fps: FpsRate::integer(10).expect("fps"),
        start_s: 0.0,
        end_s: 1.0,
        endpoint_policy: EndpointPolicy::HalfOpen,
        pattern: FrameNamingPattern::default(),
        overwrite: OverwritePolicy::Replace,
        max_retries: 1,
        write_manifest: true,
        grayscale: false,
        transparent: false,
        debug_options: DebugRenderOptions::default(),
    };

    let report_pipelined = export_timeline_with_renderer(
        &mut pipelined_renderer,
        &timeline,
        &make_cfg(dir_pipelined.path()),
        None,
    )
    .expect("pipelined export");
    let report_sync = export_timeline_with_renderer(
        &mut sync_renderer,
        &timeline,
        &make_cfg(dir_sync.path()),
        None,
    )
    .expect("sync export");

    assert_eq!(report_pipelined.total_frames, 10);
    assert_eq!(report_pipelined.rendered_frames, 10);
    assert_eq!(report_pipelined.total_frames, report_sync.total_frames);
    assert!(
        pipelined_renderer.static_frame_dedup_hits() >= 3,
        "hold region (0.0s..0.5s) should trigger static-frame dedup hits"
    );

    // Consecutive hold PNGs (frames 0 and 1) should be byte-identical due to encoded-byte cache.
    let hold_0 = std::fs::read(&report_pipelined.files[0]).expect("read hold 0");
    let hold_1 = std::fs::read(&report_pipelined.files[1]).expect("read hold 1");
    assert_eq!(hold_0, hold_1, "cached hold PNG bytes should match identically");

    // Every exported PNG must match the 1-slot sync export pixel-for-pixel.
    for (idx, (p_path, s_path)) in report_pipelined.files.iter().zip(&report_sync.files).enumerate()
    {
        let p_bytes = std::fs::read(p_path).expect("read pipelined png");
        let s_bytes = std::fs::read(s_path).expect("read sync png");
        assert_eq!(
            p_bytes, s_bytes,
            "exported PNG frame {idx} diverged between pipelined 3-slot and sync 1-slot"
        );
    }
}
