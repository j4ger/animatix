use super::helpers::*;

#[test]
fn blurred_rect_is_allowlisted_for_retained_prefix_and_suffix_candidates() {
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(14, 20, 32, 255));
    let card = blurred_card_draws(
        Rect::new(16.0, 16.0, 72.0, 56.0),
        Color::from_rgba8(0, 0, 0, 110),
        Color::from_rgba8(32, 44, 66, 255),
    );
    let hud = blurred_card_draws(
        Rect::new(84.0, 64.0, 140.0, 104.0),
        Color::from_rgba8(0, 0, 0, 128),
        Color::from_rgba8(24, 34, 52, 240),
    );

    let mut draws = vec![bg];
    draws.extend(card.iter().cloned());
    draws.push(spatial_quad_draw());
    draws.extend(hud.iter().cloned());

    let prefix_len = prefix_candidate_len(&draws);
    assert_eq!(prefix_len, 1 + card.len());
    assert!(prefix_has_nontrivial_work(&draws[..prefix_len]));

    let suffix_len = suffix_candidate_len(&draws, prefix_len.max(1));
    assert_eq!(suffix_len, hud.len());
    assert!(suffix_has_nontrivial_work(&draws[draws.len() - suffix_len..]));
}

#[test]
fn blurred_rect_prefix_and_suffix_retain_and_match_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained blurred rect"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);

    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(16, 22, 36, 255));
    let card = blurred_card_draws(
        Rect::new(12.0, 14.0, 68.0, 54.0),
        Color::from_rgba8(0, 0, 0, 120),
        Color::from_rgba8(34, 48, 72, 255),
    );
    let hud = blurred_card_draws(
        Rect::new(86.0, 68.0, 148.0, 108.0),
        Color::from_rgba8(0, 0, 0, 130),
        Color::from_rgba8(28, 40, 60, 235),
    );

    for step in 0..3u32 {
        let mut draws = vec![bg.clone()];
        draws.extend(card.iter().cloned());
        draws.push(spatial_quad_draw());
        // Vary a small middle 2D indicator on step 1 to verify suffix cache stays valid.
        if step == 1 {
            draws.push(solid_rect_draw(
                Rect::new(40.0, 30.0, 52.0, 42.0),
                Color::from_rgba8(255, 200, 80, 255),
            ));
        }
        draws.extend(hud.iter().cloned());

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
            .expect("blurred rect retained frame");
        queue.submit([encoder.finish()]);

        if step >= 1 {
            assert!(
                frame.retained.cached.is_some(),
                "blurred rect prefix should be cached on step {step}"
            );
            assert!(
                frame.suffix.cached.is_some(),
                "blurred rect suffix should be cached on step {step}"
            );
        }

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
            .expect("reference blurred rect frame");
        let got = readback_view(&device, &queue, &dst);
        let want = readback_view(&device, &queue, &expected);
        if step == 0 {
            assert_eq!(got, want, "cold frame must match direct rasterization bit-for-bit");
        } else {
            // Prefix copy is bit-for-bit exact; semi-transparent BlurredRect suffix composited
            // through an 8-bit Rgba8Unorm intermediate can differ by at most 1 LSB (1/255).
            let mut max_diff = 0u8;
            for (i, (g, w)) in
                got.as_chunks::<4>().0.iter().zip(want.as_chunks::<4>().0.iter()).enumerate()
            {
                let d = (0..4).map(|c| g[c].abs_diff(w[c])).max().unwrap();
                max_diff = max_diff.max(d);
                let x = i % WIDTH as usize;
                let y = i / WIDTH as usize;
                if x < 68 && y < 54 {
                    assert_eq!(
                        g, w,
                        "step {step} prefix blurred card pixel ({x}, {y}) must match bit-for-bit"
                    );
                }
            }
            assert!(
                max_diff <= 1,
                "step {step} blurred suffix max channel diff {max_diff} exceeded 1 LSB"
            );
        }
    }
}

#[test]
fn draw_eq_uses_arc_ptr_shortcut_for_glyphs() {
    let shared_run = synthetic_glyph_run(300, Color::WHITE);
    let deep_equal_run = Arc::new((*shared_run).clone());
    let mut mutated_inner = (*shared_run).clone();
    mutated_inner.color = Color::BLACK;
    let mutated_run = Arc::new(mutated_inner);

    let a = Draw::Glyphs(Arc::clone(&shared_run));
    let b = Draw::Glyphs(Arc::clone(&shared_run));
    let c = Draw::Glyphs(deep_equal_run);
    let d = Draw::Glyphs(mutated_run);

    assert!(draw_eq(&a, &b));
    assert!(draw_eq(&a, &c));
    assert!(!draw_eq(&a, &d));

    let mut prefix = RetainedPrefix::default();
    assert_eq!(prefix.common(std::slice::from_ref(&a), 1), 0);
    assert_eq!(prefix.common(std::slice::from_ref(&b), 1), 1);
    assert_eq!(prefix.common(std::slice::from_ref(&d), 1), 0);
}

#[test]
fn static_texture_allowed_and_dynamic_texture_rejected_in_retained_candidates() {
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(20, 30, 45, 255));
    let static_tex_v1 = Draw::Texture {
        id: 7,
        rect: Rect::new(10.0, 10.0, 90.0, 70.0),
        opacity: 1.0,
        transform: Affine::IDENTITY,
        static_revision: Some(1),
    };
    let static_tex_v2 = Draw::Texture {
        id: 7,
        rect: Rect::new(10.0, 10.0, 90.0, 70.0),
        opacity: 1.0,
        transform: Affine::IDENTITY,
        static_revision: Some(2),
    };
    let dynamic_tex = Draw::Texture {
        id: 8,
        rect: Rect::new(10.0, 10.0, 90.0, 70.0),
        opacity: 1.0,
        transform: Affine::IDENTITY,
        static_revision: None,
    };
    let blurred = Draw::BlurredRect {
        clip: Arc::new(Rect::new(0.0, 0.0, 64.0, 64.0).to_path(0.1)),
        transform: Affine::IDENTITY,
        rect: Rect::new(8.0, 8.0, 56.0, 56.0),
        color: Color::from_rgba8(80, 160, 255, 200),
        corner: 8.0,
        std_dev: 4.0,
    };

    assert_eq!(prefix_candidate_len(&[bg.clone(), static_tex_v1.clone(), blurred.clone()]), 3);
    assert_eq!(prefix_candidate_len(&[bg.clone(), dynamic_tex.clone(), blurred.clone()]), 1);

    assert_eq!(
        suffix_candidate_len(&[bg.clone(), static_tex_v1.clone(), blurred.clone()], 1),
        2
    );
    assert_eq!(suffix_candidate_len(&[bg.clone(), dynamic_tex.clone(), blurred.clone()], 1), 1);
    assert_eq!(suffix_candidate_len(&[bg.clone(), blurred.clone(), dynamic_tex.clone()], 1), 0);

    assert!(draw_work_units(&static_tex_v1) > 0);
    assert!(draw_work_units(&blurred) > 0);
    assert_eq!(draw_work_units(&dynamic_tex), 0);

    assert!(prefix_has_nontrivial_work(&[bg.clone(), static_tex_v1.clone()]));
    assert!(prefix_has_nontrivial_work(std::slice::from_ref(&blurred)));
    assert!(!prefix_has_nontrivial_work(std::slice::from_ref(&dynamic_tex)));

    assert!(suffix_has_nontrivial_work(&[bg, static_tex_v1.clone()]));
    assert!(suffix_has_nontrivial_work(std::slice::from_ref(&blurred)));
    assert!(!suffix_has_nontrivial_work(std::slice::from_ref(&dynamic_tex)));

    assert!(draw_eq(&static_tex_v1, &static_tex_v1));
    assert!(!draw_eq(&static_tex_v1, &static_tex_v2));
}

#[test]
fn retained_prefix_and_suffix_with_blurred_rect_match_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained blurred rect"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);

    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(18, 24, 38, 255));
    let prefix_glow = Draw::BlurredRect {
        clip: Arc::new(Rect::new(4.0, 4.0, 92.0, 92.0).to_path(0.1)),
        transform: Affine::IDENTITY,
        rect: Rect::new(16.0, 16.0, 80.0, 80.0),
        color: Color::from_rgba8(64, 150, 240, 200),
        corner: 10.0,
        std_dev: 5.0,
    };
    let suffix_glow = Draw::BlurredRect {
        clip: Arc::new(Rect::new(68.0, 36.0, 152.0, 112.0).to_path(0.1)),
        transform: Affine::IDENTITY,
        rect: Rect::new(80.0, 48.0, 140.0, 100.0),
        color: Color::from_rgba8(240, 120, 80, 180),
        corner: 8.0,
        std_dev: 4.0,
    };

    for step in 0..3u32 {
        let x = 24.0 + f64::from(step) * 18.0;
        let moving = solid_rect_draw(
            Rect::new(x, 36.0, x + 28.0, 76.0),
            Color::from_rgba8(250, 220, 90, 255),
        );
        let draws = [bg.clone(), prefix_glow.clone(), moving, suffix_glow.clone()];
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
            .expect("blurred rect retained frame");
        queue.submit([encoder.finish()]);

        if step >= 1 {
            assert!(
                frame.retained.cached.is_some(),
                "blurred rect prefix should be cached on step {step}"
            );
            assert!(
                frame.suffix.cached.is_some(),
                "blurred rect suffix should be cached on step {step}"
            );
        }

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
            .expect("reference blurred rect");
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} blurred rect retained pixels must match direct rasterization"
        );
    }
}

#[test]
#[ignore = "microbenchmark for Arc<GlyphRun> clone + draw_eq shortcut"]
fn bench_glyph_run_arc_clone_and_draw_eq() {
    use std::hint::black_box;
    use std::time::Instant;

    const ITERATIONS: usize = 10_000;
    const GLYPHS: usize = 300;
    let run = synthetic_glyph_run(GLYPHS, Color::WHITE);
    let draw_arc = Draw::Glyphs(Arc::clone(&run));
    let frame_arc = vec![draw_arc.clone()];

    // Measure Arc<GlyphRun> clone + draw_eq with Arc::ptr_eq fast path
    let t0 = Instant::now();
    let mut arc_matches = 0usize;
    for _ in 0..ITERATIONS {
        let cloned = black_box(&frame_arc).clone();
        if draw_eq(black_box(&frame_arc[0]), black_box(&cloned[0])) {
            arc_matches += 1;
        }
    }
    let arc_elapsed = t0.elapsed();

    // Measure baseline: deep GlyphRun clone + deep PartialEq comparison (old Box<GlyphRun> cost)
    let t1 = Instant::now();
    let mut deep_matches = 0usize;
    for _ in 0..ITERATIONS {
        let deep_cloned = Vec::from([Draw::Glyphs(Arc::new((**black_box(&run)).clone()))]);
        let (Draw::Glyphs(a), Draw::Glyphs(b)) =
            (black_box(&frame_arc[0]), black_box(&deep_cloned[0]))
        else {
            unreachable!()
        };
        if **a == **b {
            deep_matches += 1;
        }
    }
    let deep_elapsed = t1.elapsed();

    assert_eq!(arc_matches, ITERATIONS);
    assert_eq!(deep_matches, ITERATIONS);
    let speedup = deep_elapsed.as_secs_f64() / arc_elapsed.as_secs_f64().max(1e-12);
    eprintln!(
        "GlyphRun({GLYPHS} glyphs) x {ITERATIONS} iterations:
  Arc clone + ptr_eq draw_eq: {:?} ({:.2} ns/iter)
  Deep clone + deep eq (Box baseline): {:?} ({:.2} ns/iter)
  Speedup: {:.1}x",
        arc_elapsed,
        arc_elapsed.as_nanos() as f64 / ITERATIONS as f64,
        deep_elapsed,
        deep_elapsed.as_nanos() as f64 / ITERATIONS as f64,
        speedup,
    );
}
