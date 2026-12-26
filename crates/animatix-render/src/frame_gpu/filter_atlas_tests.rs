//! Unit and `NoopHarness` counter tests for Track 2 disjoint sibling
//! `Draw::Filter` ROI atlas coalescing.

use std::sync::Arc;

use animatix::scene::{CompositePlacement, Draw, FilterDraw, Scene};
use animatix::timeline::SceneDimensions;
use animatix::timeline::effects::{
    EffectChain, EffectId, EffectInstance, EffectParamValue, EffectParams, EffectRegion,
    PendingBackdrop, PointSample,
};
use kurbo::{Affine, Rect};
use peniko::{Color, Fill};

use super::PixelRect;
use super::filter_atlas::{
    MAX_ATLAS_DIM, MAX_ATLAS_PIXELS, MAX_DISTINCT_CHAIN_PASSES, PackInput, chain_guard_band_px,
    chain_pass_count, is_chain_atlas_eligible, is_scene_atlas_eligible, pack_shelf_atlas,
    pixel_rects_disjoint, plan_filter_run,
};
use crate::noop_bench::NoopHarness;

fn blur_chain(radius: f32) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new("Blur"),
            enabled: true,
            params: EffectParams {
                values: vec![EffectParamValue::F32(radius)],
            },
        }],
        time_ms: 0.0,
        ..Default::default()
    }
}

fn color_grade_chain(brightness: f32) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new("ColorGrade"),
            enabled: true,
            params: EffectParams {
                values: vec![
                    EffectParamValue::F32(brightness),
                    EffectParamValue::F32(1.0),
                    EffectParamValue::F32(1.0),
                    EffectParamValue::F32(0.0),
                    EffectParamValue::F32(0.0),
                    EffectParamValue::F32(0.0),
                ],
            },
        }],
        time_ms: 0.0,
        ..Default::default()
    }
}

fn drop_shadow_chain(ox: f32, oy: f32, softness: f32) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new("DropShadow"),
            enabled: true,
            params: EffectParams {
                values: vec![
                    EffectParamValue::Vec2([ox, oy]),
                    EffectParamValue::F32(softness),
                    EffectParamValue::Vec4([0.0, 0.0, 0.0, 0.7]),
                ],
            },
        }],
        time_ms: 0.0,
        ..Default::default()
    }
}

fn simple_effect_chain(id: &str) -> EffectChain {
    EffectChain {
        instances: vec![EffectInstance {
            id: EffectId::new(id),
            enabled: true,
            params: EffectParams {
                values: vec![EffectParamValue::F32(0.5)],
            },
        }],
        time_ms: 0.0,
        ..Default::default()
    }
}

fn solid_rect_scene(rect: Rect, color: Color) -> Scene {
    let mut scene = Scene::new();
    scene.fill_rect(Fill::NonZero, Affine::IDENTITY, color, None, rect);
    scene
}

fn filter_draw(
    origin: [f32; 2],
    size: [u32; 2],
    chain: EffectChain,
    placement: CompositePlacement,
    color: Color,
) -> Draw {
    let rect = Rect::from_origin_size(
        (f64::from(origin[0]) + 4.0, f64::from(origin[1]) + 4.0),
        ((f64::from(size[0]) - 8.0).max(2.0), (f64::from(size[1]) - 8.0).max(2.0)),
    );
    Draw::Filter(Box::new(FilterDraw {
        scene: solid_rect_scene(rect, color),
        region: Some(EffectRegion {
            origin,
            size: SceneDimensions {
                width: size[0],
                height: size[1],
            },
        }),
        chain,
        opacity: 1.0,
        placement,
    }))
}

#[test]
fn shelf_packer_is_deterministic_height_sorted_and_64px_quantized() {
    let inputs = [
        PackInput {
            content_width: 120,
            content_height: 80,
            guard: 10,
        },
        PackInput {
            content_width: 90,
            content_height: 150,
            guard: 10,
        },
        PackInput {
            content_width: 110,
            content_height: 60,
            guard: 1,
        },
        PackInput {
            content_width: 140,
            content_height: 100,
            guard: 8,
        },
    ];
    let packed = pack_shelf_atlas(&inputs, MAX_ATLAS_DIM, MAX_ATLAS_PIXELS)
        .expect("inputs fit within atlas budget");
    let packed_again =
        pack_shelf_atlas(&inputs, MAX_ATLAS_DIM, MAX_ATLAS_PIXELS).expect("deterministic repeat");
    assert_eq!(packed, packed_again);
    assert_eq!(packed.width % 64, 0);
    assert_eq!(packed.height % 64, 0);
    assert_eq!(packed.tiles.len(), inputs.len());

    // Tallest cell (index 1: 150 + 20 = 170) is placed on the first shelf at y == 0.
    assert_eq!(packed.tiles[1].cell_y, 0);

    // Every cell is inside atlas bounds, content is inset by guard, and cells are pairwise disjoint.
    for (i, (tile, input)) in packed.tiles.iter().zip(&inputs).enumerate() {
        assert_eq!(tile.content_x, tile.cell_x + input.guard);
        assert_eq!(tile.content_y, tile.cell_y + input.guard);
        assert_eq!(tile.cell_width, input.content_width + 2 * input.guard);
        assert_eq!(tile.cell_height, input.content_height + 2 * input.guard);
        assert!(tile.cell_x + tile.cell_width <= packed.width);
        assert!(tile.cell_y + tile.cell_height <= packed.height);
        let rect_i = PixelRect {
            x: tile.cell_x,
            y: tile.cell_y,
            width: tile.cell_width,
            height: tile.cell_height,
        };
        for other in &packed.tiles[i + 1..] {
            let rect_j = PixelRect {
                x: other.cell_x,
                y: other.cell_y,
                width: other.cell_width,
                height: other.cell_height,
            };
            assert!(
                pixel_rects_disjoint(rect_i, rect_j),
                "packed cells overlap: {rect_i:?} vs {rect_j:?}"
            );
        }
    }
}

#[test]
fn shelf_packer_enforces_dim_and_pixel_budgets() {
    // Single tile exceeding MAX_ATLAS_DIM fails.
    assert!(
        pack_shelf_atlas(
            &[PackInput {
                content_width: 4090,
                content_height: 64,
                guard: 8,
            }],
            MAX_ATLAS_DIM,
            MAX_ATLAS_PIXELS,
        )
        .is_none()
    );

    // Four 1500x1500 tiles exceed 8 MP pixel budget.
    let huge = vec![
        PackInput {
            content_width: 1500,
            content_height: 1500,
            guard: 4,
        };
        4
    ];
    assert!(pack_shelf_atlas(&huge, MAX_ATLAS_DIM, MAX_ATLAS_PIXELS).is_none());
}

#[test]
fn guard_band_isolates_zero_support_and_spatial_support_chains() {
    assert_eq!(chain_guard_band_px(&EffectChain::default(), 1.0), 1);
    assert_eq!(chain_guard_band_px(&color_grade_chain(1.2), 1.0), 1);
    assert_eq!(chain_guard_band_px(&blur_chain(8.0), 1.0), 10);
    assert_eq!(chain_guard_band_px(&blur_chain(8.0), 0.5), 6);

    // Combined Blur(6) + DropShadow(offset=(4,3) -> 5, softness=5 -> support=10) = 16 -> guard 18.
    let mut combined = blur_chain(6.0);
    combined.instances.extend(drop_shadow_chain(4.0, 3.0, 5.0).instances);
    let guard = chain_guard_band_px(&combined, 1.0);
    assert!(guard >= 18, "expected combined guard >= 18, got {guard}");

    // Verify adjacent packed tiles have >= 2 * guard separation between their content rects
    // and >= guard clearance from all atlas borders.
    let inputs = [
        PackInput {
            content_width: 100,
            content_height: 100,
            guard,
        },
        PackInput {
            content_width: 100,
            content_height: 100,
            guard,
        },
    ];
    let packed = pack_shelf_atlas(&inputs, MAX_ATLAS_DIM, MAX_ATLAS_PIXELS).expect("fits");
    let a = packed.tiles[0];
    let b = packed.tiles[1];
    assert!(a.content_x >= guard && a.content_y >= guard);
    assert!(a.content_x + a.content_width + guard <= packed.width);
    assert!(a.content_y + a.content_height + guard <= packed.height);
    let dx = if a.content_x < b.content_x {
        b.content_x.saturating_sub(a.content_x + a.content_width)
    } else {
        a.content_x.saturating_sub(b.content_x + b.content_width)
    };
    let dy = if a.content_y < b.content_y {
        b.content_y.saturating_sub(a.content_y + a.content_height)
    } else {
        a.content_y.saturating_sub(b.content_y + b.content_height)
    };
    assert!(
        dx.max(dy) >= 2 * guard,
        "content separation ({dx}, {dy}) smaller than 2*guard ({})",
        2 * guard
    );
}

#[test]
fn atlas_eligibility_agrees_with_effect_translation_invariance() {
    assert!(!animatix_core::builtins::EFFECTS.is_empty());
    for builtin in animatix_core::builtins::EFFECTS {
        let chain = EffectChain {
            instances: vec![EffectInstance {
                id: EffectId::new(builtin.type_name()),
                enabled: true,
                params: EffectParams {
                    values: builtin.params().iter().map(|spec| spec.identity).collect(),
                },
            }],
            time_ms: 0.0,
            ..Default::default()
        };
        assert_eq!(
            is_chain_atlas_eligible(&chain),
            builtin.is_translation_invariant(),
            "atlas eligibility drifted from Effect::is_translation_invariant() for {}",
            builtin.type_name()
        );
    }
}

#[test]
fn disjointness_and_fallback_conditions() {
    let a = PixelRect {
        x: 0,
        y: 0,
        width: 100,
        height: 100,
    };
    let touching = PixelRect {
        x: 100,
        y: 0,
        width: 100,
        height: 100,
    };
    let overlapping = PixelRect {
        x: 99,
        y: 50,
        width: 100,
        height: 100,
    };
    assert!(pixel_rects_disjoint(a, touching));
    assert!(!pixel_rects_disjoint(a, overlapping));

    // Coordinate-dependent effects are rejected.
    for coord_dep in [
        "Vignette",
        "Grain",
        "Pixelate",
        "Shimmer",
        "LensDistortion",
        "ChromaticAberration",
        "Atmosphere",
        "Wave",
    ] {
        assert!(
            !is_chain_atlas_eligible(&simple_effect_chain(coord_dep)),
            "{coord_dep} must not be atlas-eligible"
        );
    }

    // Translation-invariant effects are accepted.
    for invariant in [
        "Blur",
        "Bloom",
        "DropShadow",
        "ColorGrade",
        "Duotone",
        "Levels",
        "Posterize",
        "Edge",
        "Sharpen",
        "MotionBlur",
        "Outline",
        "ChromaKey",
    ] {
        assert!(
            is_chain_atlas_eligible(&simple_effect_chain(invariant)),
            "{invariant} should be atlas-eligible"
        );
    }

    // Non-empty point_centers is rejected.
    let mut with_points = blur_chain(4.0);
    with_points.point_centers.push((0, 0, PointSample::default()));
    assert!(!is_chain_atlas_eligible(&with_points));

    // Scene with nested Filter / Texture flags is rejected.
    let mut textured = Scene::new();
    textured.draw_texture(1, Rect::new(0.0, 0.0, 32.0, 32.0), 1.0, Affine::IDENTITY);
    assert!(!is_scene_atlas_eligible(&textured));

    let canvas = SceneDimensions {
        width: 1280,
        height: 720,
    };

    // Single scope falls back.
    let single = [filter_draw(
        [10.0, 10.0],
        [80, 80],
        blur_chain(4.0),
        CompositePlacement::AfterScene,
        Color::WHITE,
    )];
    let single_refs: Vec<&Draw> = single.iter().collect();
    assert!(
        plan_filter_run(&single_refs, false, Affine::IDENTITY, canvas, 1280, 720, 4096).is_none()
    );

    // Overlapping pair falls back.
    let overlap = [
        filter_draw(
            [10.0, 10.0],
            [100, 100],
            blur_chain(4.0),
            CompositePlacement::AfterScene,
            Color::WHITE,
        ),
        filter_draw(
            [80.0, 10.0],
            [100, 100],
            blur_chain(4.0),
            CompositePlacement::AfterScene,
            Color::WHITE,
        ),
    ];
    let overlap_refs: Vec<&Draw> = overlap.iter().collect();
    assert!(
        plan_filter_run(&overlap_refs, false, Affine::IDENTITY, canvas, 1280, 720, 4096).is_none()
    );

    // Draw::Backdrop acts as a barrier splitting two disjoint runs.
    let backdrop = Draw::Backdrop(Box::new(animatix::scene::BackdropDraw {
        backdrop: PendingBackdrop {
            region: EffectRegion {
                origin: [500.0, 500.0],
                size: SceneDimensions {
                    width: 100,
                    height: 100,
                },
            },
            clip: EffectRegion {
                origin: [500.0, 500.0],
                size: SceneDimensions {
                    width: 100,
                    height: 100,
                },
            },
            chain: blur_chain(4.0),
            corner_radius: 0.0,
            alpha: 1.0,
            masks: Vec::new(),
        },
        children: Scene::new(),
    }));
    let with_barrier = [
        filter_draw(
            [10.0, 10.0],
            [80, 80],
            blur_chain(4.0),
            CompositePlacement::AfterScene,
            Color::WHITE,
        ),
        filter_draw(
            [120.0, 10.0],
            [80, 80],
            blur_chain(4.0),
            CompositePlacement::AfterScene,
            Color::WHITE,
        ),
        backdrop,
        filter_draw(
            [240.0, 10.0],
            [80, 80],
            blur_chain(4.0),
            CompositePlacement::AfterScene,
            Color::WHITE,
        ),
    ];
    let barrier_refs: Vec<&Draw> = with_barrier.iter().collect();
    let plan = plan_filter_run(&barrier_refs, false, Affine::IDENTITY, canvas, 1280, 720, 4096)
        .expect("prefix before backdrop coalesces");
    assert_eq!(plan.consumed, 2);
    assert_eq!(plan.tiles.len(), 2);

    // Distinct-chain pass budget caps run at MAX_DISTINCT_CHAIN_PASSES (32).
    // Each unique Blur(r) takes 2 passes, so at most 16 distinct Blur chains fit in one run.
    let many_distinct: Vec<Draw> = (0..20)
        .map(|i| {
            let x = ((i % 10) * 110 + 10) as f32;
            let y = ((i / 10) * 110 + 10) as f32;
            filter_draw(
                [x, y],
                [80, 80],
                blur_chain(2.0 + i as f32),
                CompositePlacement::AfterScene,
                Color::WHITE,
            )
        })
        .collect();
    let distinct_refs: Vec<&Draw> = many_distinct.iter().collect();
    let capped = plan_filter_run(&distinct_refs, false, Affine::IDENTITY, canvas, 1280, 720, 4096)
        .expect("capped prefix coalesces");
    assert_eq!(chain_pass_count(&blur_chain(2.0)), 2);
    assert_eq!(capped.distinct_chains, MAX_DISTINCT_CHAIN_PASSES / 2);
    assert_eq!(capped.tiles.len(), MAX_DISTINCT_CHAIN_PASSES / 2);
}

fn build_grid_filter_scene(
    count: usize,
    placement: CompositePlacement,
    chain_for: impl Fn(usize) -> EffectChain,
    x_offset: f32,
) -> Scene {
    let mut scene = Scene::new();
    scene.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::from_rgba8(18, 22, 32, 255),
        None,
        Rect::new(0.0, 0.0, 1280.0, 720.0),
    );
    for i in 0..count {
        let col = (i % 4) as f32;
        let row = (i / 4) as f32;
        let x = 40.0 + col * 280.0 + x_offset;
        let y = 40.0 + row * 240.0;
        let color = Color::from_rgba8(
            (60 + (i * 23) % 180) as u8,
            (90 + (i * 37) % 150) as u8,
            (180 + (i * 17) % 70) as u8,
            255,
        );
        let Draw::Filter(f) = filter_draw([x, y], [180, 120], chain_for(i), placement, color)
        else {
            unreachable!()
        };
        scene.push_filter(f.scene, f.region, f.chain, f.opacity, f.placement);
    }
    scene
}

#[test]
fn noop_deferred_disjoint_same_chain_coalesces_and_zero_transients() {
    let mut harness = NoopHarness::new(1280, 720).expect("NOOP harness");
    let frame1 =
        build_grid_filter_scene(8, CompositePlacement::AfterScene, |_| blur_chain(6.0), 0.0);
    let frame2 =
        build_grid_filter_scene(8, CompositePlacement::AfterScene, |_| blur_chain(6.0), 8.0);

    let _warmup = harness.dry_run_scene(&frame1).expect("warmup frame");
    let steady = harness.dry_run_scene(&frame2).expect("steady-state frame");

    // Without coalescing: 8 filter scopes -> 8+ Vello passes, 16 effect passes, 9 submits.
    // With coalescing: 1 atlas Vello pass (+ at most 1 base pass), 2 effect passes, <= 2 submits.
    assert!(
        steady.vello_passes <= 2,
        "expected <= 2 vello_passes for 8 disjoint filters, got {}",
        steady.vello_passes
    );
    assert_eq!(
        steady.effect_passes, 2,
        "expected 2 effect_passes (1 shared Blur H+V), got {}",
        steady.effect_passes
    );
    assert!(
        steady.queue_submits <= 2,
        "expected <= 2 queue_submits, got {}",
        steady.queue_submits
    );
    assert_eq!(
        steady.transient_gpu_objects, 0,
        "steady-state animated atlas frame must allocate 0 transient GPU objects"
    );
}

#[test]
fn noop_deferred_disjoint_multi_chain_scissored_and_zero_transients() {
    let mut harness = NoopHarness::new(1280, 720).expect("NOOP harness");
    let chain_for = |i: usize| {
        if i.is_multiple_of(2) {
            blur_chain(6.0)
        } else {
            blur_chain(12.0)
        }
    };
    let frame1 = build_grid_filter_scene(6, CompositePlacement::AfterScene, chain_for, 0.0);
    let frame2 = build_grid_filter_scene(6, CompositePlacement::AfterScene, chain_for, 6.0);

    let _warmup = harness.dry_run_scene(&frame1).expect("warmup frame");
    let steady = harness.dry_run_scene(&frame2).expect("steady-state frame");

    // 6 tiles across 2 distinct Blur chains -> 1 atlas Vello pass, 4 scissored effect passes (2 per chain).
    assert!(
        steady.vello_passes <= 2,
        "expected <= 2 vello_passes, got {}",
        steady.vello_passes
    );
    assert_eq!(
        steady.effect_passes, 4,
        "expected 4 effect_passes (2 distinct Blur chains), got {}",
        steady.effect_passes
    );
    assert!(
        steady.queue_submits <= 2,
        "expected <= 2 queue_submits, got {}",
        steady.queue_submits
    );
    assert_eq!(
        steady.transient_gpu_objects, 0,
        "multi-chain steady-state frame must allocate 0 transient GPU objects"
    );
}

#[test]
fn noop_inline_disjoint_run_coalesces_and_zero_transients() {
    let mut harness = NoopHarness::new(1280, 720).expect("NOOP harness");
    let frame1 = build_grid_filter_scene(6, CompositePlacement::Inline, |_| blur_chain(6.0), 0.0);
    let frame2 = build_grid_filter_scene(6, CompositePlacement::Inline, |_| blur_chain(6.0), 5.0);

    let _warmup = harness.dry_run_scene(&frame1).expect("warmup frame");
    let steady = harness.dry_run_scene(&frame2).expect("steady-state frame");

    // 1 atlas Vello pass + 1 main base Vello pass = 2 (vs 7 without coalescing).
    // 1 shared Blur chain = 2 effect passes (vs 12 without coalescing).
    assert_eq!(
        steady.vello_passes, 2,
        "expected 2 vello_passes for 6 inline filters + base, got {}",
        steady.vello_passes
    );
    assert_eq!(
        steady.effect_passes, 2,
        "expected 2 effect_passes for 6 inline filters, got {}",
        steady.effect_passes
    );
    assert_eq!(
        steady.queue_submits, 2,
        "expected 2 queue_submits for 6 inline filters + base, got {}",
        steady.queue_submits
    );
    assert_eq!(
        steady.transient_gpu_objects, 0,
        "inline coalesced steady-state frame must allocate 0 transient GPU objects"
    );
}

#[test]
fn noop_overlapping_and_coord_dependent_fall_back_to_per_scope() {
    let mut harness = NoopHarness::new(1280, 720).expect("NOOP harness");

    // 4 overlapping Blur scopes must fall back to per-scope execution (4 * 2 = 8 effect passes).
    let mut overlapping = Scene::new();
    overlapping.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::BLACK,
        None,
        Rect::new(0.0, 0.0, 1280.0, 720.0),
    );
    for i in 0..4 {
        let Draw::Filter(f) = filter_draw(
            [100.0 + (i as f32) * 20.0, 100.0],
            [160, 120],
            blur_chain(6.0),
            CompositePlacement::AfterScene,
            Color::WHITE,
        ) else {
            unreachable!()
        };
        overlapping.push_filter(f.scene, f.region, f.chain, f.opacity, f.placement);
    }
    let overlap_counters = harness.dry_run_scene(&overlapping).expect("overlapping frame");
    assert_eq!(overlap_counters.effect_passes, 8);
    assert!(overlap_counters.vello_passes >= 4);

    // 4 disjoint Vignette scopes must fall back to per-scope execution.
    let vignette_scene = build_grid_filter_scene(
        4,
        CompositePlacement::AfterScene,
        |_| simple_effect_chain("Vignette"),
        0.0,
    );
    let vignette_counters =
        harness.dry_run_scene(&vignette_scene).expect("vignette fallback frame");
    assert!(
        vignette_counters.vello_passes >= 4,
        "coordinate-dependent Vignette scopes must not coalesce into 1 Vello pass, got {}",
        vignette_counters.vello_passes
    );
}

#[test]
fn noop_unused_push_pop_unbalanced_scene_rejected() {
    let mut bad = Scene::new();
    bad.push_clip_path(Fill::NonZero, Affine::IDENTITY, Arc::new(kurbo::BezPath::new()));
    bad.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::WHITE,
        None,
        Rect::new(0.0, 0.0, 10.0, 10.0),
    );
    assert!(!is_scene_atlas_eligible(&bad));
}

#[test]
fn headless_gpu_atlas_matches_per_scope_and_isolates_guard_band_bleed() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("filter-atlas-pixels"))
    else {
        return;
    };
    let (w, h) = (320u32, 160u32);
    let mut gpu = super::FrameGpu::new(&device, &queue);
    let dst = super::target(&device, w, h);

    // Two adjacent disjoint tiles (touching at x == 160): bright red on left, bright blue on right,
    // both with Blur(radius=8) so any missing guard band would bleed red<->blue across the seam.
    let mut scene = Scene::new();
    scene.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::BLACK,
        None,
        Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
    );
    let Draw::Filter(left) = filter_draw(
        [10.0, 20.0],
        [150, 120],
        blur_chain(8.0),
        CompositePlacement::AfterScene,
        Color::from_rgba8(255, 0, 0, 255),
    ) else {
        unreachable!()
    };
    let Draw::Filter(right) = filter_draw(
        [160.0, 20.0],
        [150, 120],
        blur_chain(8.0),
        CompositePlacement::AfterScene,
        Color::from_rgba8(0, 0, 255, 255),
    ) else {
        unreachable!()
    };
    scene.push_filter(left.scene, left.region, left.chain, left.opacity, left.placement);
    scene.push_filter(right.scene, right.region, right.chain, right.opacity, right.placement);

    gpu.render_frame_into(&scene, &dst, Affine::IDENTITY).expect("coalesced render");
    let pixels = readback_rgba(&device, &queue, &dst);

    // Sample near the inner edge of each tile (x=154 in red tile, x=166 in blue tile, y=80).
    let px = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * w + x) * 4) as usize;
        [
            pixels[idx],
            pixels[idx + 1],
            pixels[idx + 2],
            pixels[idx + 3],
        ]
    };
    let red_center = px(85, 80);
    let red_seam = px(155, 80);
    let blue_seam = px(165, 80);
    let blue_center = px(235, 80);

    assert!(red_center[0] > 200 && red_center[2] == 0, "red center: {red_center:?}");
    assert!(red_seam[0] > 40 && red_seam[2] == 0, "blue bled into red tile: {red_seam:?}");
    assert!(blue_seam[2] > 40 && blue_seam[0] == 0, "red bled into blue tile: {blue_seam:?}");
    assert!(blue_center[2] > 200 && blue_center[0] == 0, "blue center: {blue_center:?}");

    // Also verify multi-chain scissored atlas (Blur on left, ColorGrade on right).
    let mut multi = Scene::new();
    multi.fill_rect(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::BLACK,
        None,
        Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
    );
    let Draw::Filter(m_left) = filter_draw(
        [10.0, 20.0],
        [140, 120],
        blur_chain(6.0),
        CompositePlacement::AfterScene,
        Color::from_rgba8(240, 40, 40, 255),
    ) else {
        unreachable!()
    };
    let Draw::Filter(m_right) = filter_draw(
        [170.0, 20.0],
        [140, 120],
        color_grade_chain(0.5),
        CompositePlacement::AfterScene,
        Color::from_rgba8(40, 200, 80, 255),
    ) else {
        unreachable!()
    };
    multi.push_filter(m_left.scene, m_left.region, m_left.chain, m_left.opacity, m_left.placement);
    multi.push_filter(
        m_right.scene,
        m_right.region,
        m_right.chain,
        m_right.opacity,
        m_right.placement,
    );

    gpu.render_frame_into(&multi, &dst, Affine::IDENTITY)
        .expect("multi-chain scissored render");
    let multi_px = readback_rgba(&device, &queue, &dst);
    let mpx = |x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * w + x) * 4) as usize;
        [
            multi_px[idx],
            multi_px[idx + 1],
            multi_px[idx + 2],
            multi_px[idx + 3],
        ]
    };
    let left_px = mpx(80, 80);
    let right_px = mpx(240, 80);
    assert!(left_px[0] > 180 && left_px[1] < 80, "blurred left tile: {left_px:?}");
    // ColorGrade brightness 0.5 dims green (200 -> ~100).
    assert!(
        right_px[1] > 60 && right_px[1] < 140 && right_px[0] < 40,
        "color-graded right tile: {right_px:?}"
    );
}

fn readback_rgba(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) -> Vec<u8> {
    let (width, height) = (view.texture().width(), view.texture().height());
    let padded = (width * 4).next_multiple_of(256);
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("filter atlas test readback"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        view.texture().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height as usize {
        let start = row * padded as usize;
        out.extend_from_slice(&mapped[start..start + (width * 4) as usize]);
    }
    out
}
