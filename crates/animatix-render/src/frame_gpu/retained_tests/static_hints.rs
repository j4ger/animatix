use super::helpers::*;

#[test]
fn plain_2d_scene_with_trivial_suffix_skips_suffix_allocation() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix trivial"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(20, 30, 45, 255));
    let badge_a = solid_rect_draw(Rect::new(8.0, 8.0, 28.0, 20.0), Color::WHITE);
    let badge_b = solid_rect_draw(Rect::new(32.0, 8.0, 52.0, 20.0), Color::WHITE);

    for step in 0..3u32 {
        let x = 16.0 + f64::from(step) * 20.0;
        let moving = solid_rect_draw(
            Rect::new(x, 48.0, x + 24.0, 72.0),
            Color::from_rgba8(240, 120, 40, 255),
        );
        let draws = [bg.clone(), moving, badge_a.clone(), badge_b.clone()];
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("trivial suffix frame");
        queue.submit([encoder.finish()]);

        assert!(
            frame.suffix.cached.is_none(),
            "trivial 2D suffix must not allocate a retained texture on step {step}"
        );
        assert!(
            frame.suffix.previous.is_empty(),
            "trivial 2D suffix must not retain previous draws on step {step}"
        );

        reference
            .render_draws(
                &draws,
                &expected,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .expect("reference trivial suffix");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} trivial suffix pixels must match direct rasterization"
        );
    }
}

#[test]
fn suffix_inside_outer_clip_around_spatial_skips_caching_and_matches_direct_raster() {
    let Some((device, queue)) = pollster::block_on(crate::test_support::create_headless_device(
        "retained suffix outer clip",
    )) else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(18, 26, 40, 255));
    let clip = Arc::new(Rect::new(20.0, 12.0, 120.0, 108.0).to_path(0.1));
    let hud = hud_overlay_draws(Color::from_rgba8(72, 196, 232, 255));

    for step in 0..3u32 {
        let mut draws = vec![
            bg.clone(),
            Draw::Push {
                clip: Arc::clone(&clip),
                fill: Fill::NonZero,
                transform: Affine::IDENTITY,
                blend: None,
                alpha: 1.0,
            },
            spatial_quad_draw(),
        ];
        draws.extend(hud.iter().cloned());
        draws.push(Draw::Pop);
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("outer clip frame");
        queue.submit([encoder.finish()]);

        assert!(
            frame.suffix.cached.is_none(),
            "suffix enclosed by an outer Push across Spatial must not be cached on step {step}"
        );
        reference
            .render_draws(
                &draws,
                &expected,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .expect("reference outer clip");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} outer clip pixels must match direct rasterization"
        );
    }
}

#[test]
fn hinted_prefix_and_suffix_warm_up_on_frame_0_and_hit_in_o1_without_previous() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained hint warmup"))
    else {
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, 160, 120);
    let expected = target(&device, 160, 120);

    let prefix_hint = StaticSpanHint {
        len: 10,
        signature: 0xAAAA_0001,
    };
    let suffix_hint = StaticSpanHint {
        len: 10,
        signature: 0xBBBB_0001,
    };

    for step in 0..4u32 {
        let scene = build_hinted_test_scene(
            Color::from_rgba8(60, 110, 190, 255),
            10.0 + f64::from(step) * 24.0,
            Color::from_rgba8(220, 230, 245, 220),
            Some(prefix_hint),
            Some(suffix_hint),
        );
        frame.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();

        // Both prefix and suffix warm up immediately on frame 0 and never populate `previous`.
        let cached_prefix =
            frame.retained.cached.as_ref().expect("hinted prefix must warm up on frame 0");
        assert_eq!(cached_prefix.len, 10);
        assert_eq!(cached_prefix.hint, Some(prefix_hint));
        assert!(
            frame.retained.previous.is_empty(),
            "hinted prefix O(1) path must not clone draws into previous on step {step}"
        );

        let cached_suffix =
            frame.suffix.cached.as_ref().expect("hinted suffix must warm up on frame 0");
        assert_eq!(cached_suffix.len, 10);
        assert_eq!(cached_suffix.hint, Some(suffix_hint));
        assert!(
            frame.suffix.previous.is_empty(),
            "hinted suffix O(1) path must not clone draws into previous on step {step}"
        );

        reference
            .render_draws(
                scene.draws(),
                &expected,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .unwrap();
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "hinted step {step} must match direct rasterization pixel-for-pixel"
        );
    }
}

#[test]
fn hinted_prefix_and_suffix_invalidate_on_signature_change_and_match_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained hint invalidate"))
    else {
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, 160, 120);
    let expected = target(&device, 160, 120);

    let prefix_v1 = StaticSpanHint {
        len: 10,
        signature: 0x1111_0001,
    };
    let suffix_v1 = StaticSpanHint {
        len: 10,
        signature: 0x2222_0001,
    };
    let scene_v1 = build_hinted_test_scene(
        Color::from_rgba8(60, 110, 190, 255),
        20.0,
        Color::from_rgba8(220, 230, 245, 220),
        Some(prefix_v1),
        Some(suffix_v1),
    );
    frame.render_frame_into(&scene_v1, &dst, Affine::IDENTITY).unwrap();
    assert_eq!(frame.retained.cached.as_ref().unwrap().hint, Some(prefix_v1));
    assert_eq!(frame.suffix.cached.as_ref().unwrap().hint, Some(suffix_v1));

    // Edit prefix and suffix colors with updated signatures; cache must invalidate immediately.
    let prefix_v2 = StaticSpanHint {
        len: 10,
        signature: 0x1111_0002,
    };
    let suffix_v2 = StaticSpanHint {
        len: 10,
        signature: 0x2222_0002,
    };
    let scene_v2 = build_hinted_test_scene(
        Color::from_rgba8(40, 190, 90, 255),
        60.0,
        Color::from_rgba8(250, 210, 60, 230),
        Some(prefix_v2),
        Some(suffix_v2),
    );
    frame.render_frame_into(&scene_v2, &dst, Affine::IDENTITY).unwrap();
    assert_eq!(frame.retained.cached.as_ref().unwrap().hint, Some(prefix_v2));
    assert_eq!(frame.suffix.cached.as_ref().unwrap().hint, Some(suffix_v2));

    reference
        .render_draws(
            scene_v2.draws(),
            &expected,
            Affine::IDENTITY,
            None,
            TargetInit::Clear(ClearSettings::Viewport {
                color: Color::BLACK,
            }),
        )
        .unwrap();
    assert_eq!(
        readback_view(&device, &queue, &dst),
        readback_view(&device, &queue, &expected),
        "invalidated hinted frame must match direct rasterization pixel-for-pixel"
    );
}

#[test]
fn benchmark_retained_hint_vs_draw_eq_matching_and_warmup() {
    use std::hint::black_box;
    use std::time::Instant;

    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained hint bench"))
    else {
        return;
    };

    // Realistic scene: 120-draw static prefix + 4-draw animated middle + 80-draw static suffix.
    let make_scene = |step: u32, with_hints: bool| -> Scene {
        let mut scene = Scene::new();
        scene.fill_rect(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(16, 20, 30, 255),
            None,
            Rect::new(0.0, 0.0, 320.0, 180.0),
        );
        for i in 0..119u32 {
            let x = f64::from((i % 20) * 15 + 4);
            let y = f64::from((i / 20) * 14 + 4);
            let mut path = BezPath::new();
            path.move_to((x, y));
            path.line_to((x + 10.0, y + 2.0));
            path.line_to((x + 8.0, y + 10.0));
            path.line_to((x + 1.0, y + 9.0));
            path.close_path();
            scene.fill_path(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(50, 90, 160, 255),
                None,
                Arc::new(path),
            );
        }
        for m in 0..4u32 {
            let mx = 20.0 + f64::from((step * 7 + m * 35) % 240);
            scene.fill_rect(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(240, 120, 40, 255),
                None,
                Rect::new(mx, 90.0, mx + 24.0, 114.0),
            );
        }
        for i in 0..80u32 {
            let x = f64::from((i % 20) * 15 + 4);
            let y = 124.0 + f64::from((i / 20) * 12);
            let mut path = BezPath::new();
            path.move_to((x, y));
            path.line_to((x + 11.0, y));
            path.line_to((x + 11.0, y + 8.0));
            path.line_to((x, y + 8.0));
            path.close_path();
            scene.fill_path(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(210, 220, 235, 200),
                None,
                Arc::new(path),
            );
        }
        if with_hints {
            scene.set_static_prefix(Some(StaticSpanHint {
                len: 120,
                signature: 0xDEAD_BEEF_0001,
            }));
            scene.set_static_suffix(Some(StaticSpanHint {
                len: 80,
                signature: 0xDEAD_BEEF_0002,
            }));
        }
        scene
    };

    // 1. Verify cold-frame warm-up frames (unhinted = 2 frames, hinted = 1 frame).
    let dst = target(&device, 320, 180);
    let mut unhinted_gpu = FrameGpu::new(&device, &queue);
    let mut unhinted_warmup_frames = 0u32;
    for step in 0..4u32 {
        let scene = make_scene(step, false);
        unhinted_gpu.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();
        if unhinted_warmup_frames == 0
            && unhinted_gpu.retained.cached.is_some()
            && unhinted_gpu.suffix.cached.is_some()
        {
            unhinted_warmup_frames = step + 1;
        }
    }
    let mut hinted_gpu = FrameGpu::new(&device, &queue);
    let mut hinted_warmup_frames = 0u32;
    for step in 0..4u32 {
        let scene = make_scene(step, true);
        hinted_gpu.render_frame_into(&scene, &dst, Affine::IDENTITY).unwrap();
        if hinted_warmup_frames == 0
            && hinted_gpu.retained.cached.is_some()
            && hinted_gpu.suffix.cached.is_some()
        {
            hinted_warmup_frames = step + 1;
        }
    }
    assert_eq!(unhinted_warmup_frames, 2, "unhinted fallback warms up on frame 1 (2 frames)");
    assert_eq!(hinted_warmup_frames, 1, "hinted path warms up immediately on frame 0 (1 frame)");

    // 2. Measure pure per-frame CPU matching/cloning cost (O(N) draw_eq vs O(1) hint hit).
    // Simulate realistic per-frame re-evaluated scenes (distinct Arc<BezPath> allocations as in
    // uncached scenes, plus shared Arcs) over 1000 steady-state frames.
    let iters = 1000u32;
    let scenes_unhinted: Vec<Scene> = (0..16).map(|s| make_scene(s, false)).collect();
    let scenes_hinted: Vec<Scene> = (0..16).map(|s| make_scene(s, true)).collect();

    // Warm up RetainedPrefix + RetainedSuffix previous buffers for unhinted matching.
    let mut prefix_matcher = RetainedPrefix::default();
    let mut suffix_matcher = RetainedSuffix::default();
    let warm_draws = scenes_unhinted[0].draws();
    let _ = prefix_matcher.common(warm_draws, prefix_candidate_len(warm_draws));
    let _ = suffix_matcher
        .common(&warm_draws[warm_draws.len() - suffix_candidate_len(warm_draws, 1)..]);

    let t0 = Instant::now();
    let mut acc_unhinted = 0usize;
    for i in 0..iters {
        let draws = black_box(scenes_unhinted[(i as usize) % scenes_unhinted.len()].draws());
        let cand_p = prefix_candidate_len(draws);
        let common_p = if prefix_has_nontrivial_work(&draws[..cand_p]) {
            balanced_prefix_len(draws, prefix_matcher.common(draws, cand_p))
        } else {
            0
        };
        let cand_s = suffix_candidate_len(draws, common_p.max(1));
        let start_s = draws.len() - cand_s;
        let common_s = if suffix_has_nontrivial_work(&draws[start_s..]) {
            balanced_suffix_len(&draws[start_s..], suffix_matcher.common(&draws[start_s..]))
        } else {
            0
        };
        let balanced = has_balanced_layer_stack(&draws[..draws.len() - common_s]);
        acc_unhinted = acc_unhinted.wrapping_add(common_p + common_s + usize::from(balanced));
    }
    let unhinted_elapsed = t0.elapsed();

    let t1 = Instant::now();
    let mut acc_hinted = 0usize;
    for i in 0..iters {
        let scene = black_box(&scenes_hinted[(i as usize) % scenes_hinted.len()]);
        let draws = scene.draws();
        let flags = scene.flags();
        let p = hinted_gpu.try_hinted_prefix(
            draws,
            flags,
            scene.static_prefix(),
            false,
            Affine::IDENTITY,
            Color::BLACK,
            (320, 180),
        );
        let p_len = p.as_ref().map_or(0, |plan| plan.count);
        let s_hint = scene.static_suffix();
        let s_hit = hinted_gpu.suffix.cached.as_ref().is_some_and(|cache| {
            cache.hint == s_hint
                && cache.raster == Affine::IDENTITY
                && cache.extent == (320, 180)
                && cache.len <= draws.len().saturating_sub(p_len.max(1))
                && has_balanced_layer_stack(&draws[p_len..draws.len() - cache.len])
        });
        acc_hinted = acc_hinted.wrapping_add(p_len + usize::from(s_hit));
    }
    let hinted_elapsed = t1.elapsed();
    black_box((acc_unhinted, acc_hinted));

    let unhinted_us = unhinted_elapsed.as_secs_f64() * 1e6 / f64::from(iters);
    let hinted_us = hinted_elapsed.as_secs_f64() * 1e6 / f64::from(iters);
    let speedup = unhinted_us / hinted_us.max(1e-9);
    println!(
        "[BENCH retained hints (120 prefix + 4 dynamic + 80 suffix, {iters} iters)]          warmup_frames: unhinted={unhinted_warmup_frames} vs hinted={hinted_warmup_frames} |          matching+clone CPU/frame: unhinted={unhinted_us:.2}us vs hinted={hinted_us:.3}us ({speedup:.1}x faster)"
    );
    assert!(hinted_us < unhinted_us, "O(1) hinted matching must be faster than O(N) draw_eq");
}
